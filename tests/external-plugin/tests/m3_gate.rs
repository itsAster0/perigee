//! End-to-end M3 gate suite run from outside the workspace against the public SDK,
//! generated bindings (`@example/player` + `@example/player-view` + `@example/work`),
//! real Luau VM (`LuauFactory`), `GrantPolicy`, sealed handles, attachment leases,
//! headless OS permission revocation, and session retirement.
//!
//! Zero `thread::sleep`, `Instant::now`, or `SystemTime::now`.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use example_chip::{
    Chips, FakeService, PlayerControllerState, PlayerPlugin, SubmitBehavior, WorkPlugin,
    components as chip_components,
};
use perigee_builtins::{Components, components};
use perigee_core::{
    Admission, BatchSink, EngineBuilder, EngineConfig, EngineHandle, GrantPolicy, GrantSet,
    HeadlessRequest, Limits, Manual, MountEvent, MountId, MountKind, MountRequest,
    Observer as MountObserver, Refused, Renderer, SinkError,
};
use perigee_luau::LuauFactory;
use perigee_pack::{BundleSnapshot, PackSource, bundle};
use perigee_sdk::{
    BundleProvider, BundleRequest, DeliveryClosed, LifecycleEvent, Observer as SdkObserver, Plugin,
    PluginError, ProviderError, Registrar, SDK_VERSION,
};
use perigee_test::{FakeMeasurer, ManualClock, Mirror};
use perigee_types::env::{ControlMetrics, Metrics};
use perigee_types::error::FaultCode;
use perigee_types::pack::{Candidate, PackKind, PackManifest};
use perigee_types::schema::{ComponentSpec, Kind, Platform, PropSet, ProviderSpec};
use perigee_types::wire::{
    Ack, Control, ControlKind, EnvUpdate, Event, NodeRecord, Op, Target, ToEngine, ToRenderer,
};
use perigee_types::{
    AttachmentId, ComponentId, Env, EnvRev, EventId, Fault, PropValue, Rev, SessionGen, SurfaceId,
    Value, Version, VersionRange, handle_kind_hash,
};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone, Default)]
struct Offer(Arc<Mutex<Option<Candidate>>>);

impl Offer {
    fn set(&self, candidate: Candidate) {
        *lock(&self.0) = Some(candidate);
    }
}

impl BundleProvider for Offer {
    fn id(&self) -> &str {
        "@test/offer"
    }

    fn resolve(&self, _request: &BundleRequest<'_>) -> Result<Candidate, ProviderError> {
        lock(&self.0)
            .clone()
            .ok_or_else(|| ProviderError::Unavailable("nothing offered".to_owned()))
    }
}

impl Plugin for Offer {
    fn id(&self) -> &str {
        "@test/offer"
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar<'_>) -> Result<(), PluginError> {
        registrar.bundle_provider(Arc::new(self.clone()));
        Ok(())
    }
}

#[derive(Default)]
struct Sink {
    messages: Mutex<Vec<(Target, Vec<u8>)>>,
}

impl BatchSink for Sink {
    fn deliver(&self, target: Target, message: Vec<u8>) -> Result<(), SinkError> {
        lock(&self.messages).push((target, message));
        Ok(())
    }
}

impl Sink {
    fn take(&self, target: Target) -> Vec<ToRenderer> {
        let mut messages = lock(&self.messages);
        let (mine, others): (Vec<_>, Vec<_>) =
            messages.drain(..).partition(|(to, _)| *to == target);
        *messages = others;
        mine.into_iter()
            .map(|(_, bytes)| ToRenderer::decode(&bytes).expect("valid wire message"))
            .collect()
    }
}

#[derive(Default)]
struct MountEvents(Mutex<Vec<(MountId, MountEvent)>>);

impl MountObserver for MountEvents {
    fn notify(&self, mount: MountId, event: MountEvent) {
        lock(&self.0).push((mount, event));
    }
}

impl MountEvents {
    fn take(&self, mount: MountId) -> Vec<MountEvent> {
        let mut all = lock(&self.0);
        let (mine, others): (Vec<_>, Vec<_>) = all.drain(..).partition(|(id, _)| *id == mount);
        *all = others;
        mine.into_iter().map(|(_, ev)| ev).collect()
    }
}

#[derive(Clone, Default)]
struct RecordingSdkObserver {
    faults: Arc<Mutex<Vec<Fault>>>,
    lifecycle: Arc<Mutex<Vec<LifecycleEvent>>>,
}

impl SdkObserver for RecordingSdkObserver {
    fn id(&self) -> &str {
        "@example/m3-observer"
    }

    fn on_fault(&self, fault: Fault) {
        lock(&self.faults).push(fault);
    }

    fn on_lifecycle(&self, event: LifecycleEvent) {
        lock(&self.lifecycle).push(event);
    }
}

struct ObserverPlugin(Arc<dyn SdkObserver>);

impl Plugin for ObserverPlugin {
    fn id(&self) -> &str {
        "@example/m3-observer"
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar<'_>) -> Result<(), PluginError> {
        registrar.observer(self.0.clone());
        Ok(())
    }
}

fn default_renderer() -> Renderer {
    let mut specs = components::components();
    specs.extend(chip_components::components());
    let control = |spec: &ComponentSpec| ProviderSpec {
        id: format!("{}.test", spec.name).into(),
        design: "@test/design".into(),
        component: spec.name.clone(),
        fingerprint: spec.fingerprint,
        behaviors: spec.behaviors.clone(),
        variants: match &spec.variants {
            Some(variants) => {
                let prop = spec.props.iter().find(|prop| prop.id == variants.prop);
                match prop.map(|prop| &prop.kind) {
                    Some(Kind::Choice(names)) => names.clone(),
                    _ => vec![],
                }
            }
            None => vec![],
        },
    };
    Renderer {
        controls: specs.iter().map(control).collect(),
        design: Some("@test/design".into()),
        overrides: BTreeMap::new(),
    }
}

fn default_env() -> Env {
    let button = ControlMetrics {
        min_width: 58.0,
        min_height: 40.0,
        ..ControlMetrics::default()
    };
    let names = [
        "button.filled",
        "button.tonal",
        "button.outlined",
        "button.plain",
    ];
    Env {
        viewport_px: (400, 800),
        metrics: Arc::new(Metrics {
            generation: 1,
            controls: names.map(|name| (name.to_owned(), button)).into(),
        }),
        ..Env::default()
    }
}

fn make_bundle(
    id: &str,
    files: &[(&str, &str)],
    modules: &[(&str, &str)],
    grants: &[&str],
) -> Candidate {
    let range = |text: &str| text.parse().expect("valid version range");
    let manifest = PackManifest {
        id: id.to_owned(),
        version: Version::new(1, 0),
        kind: PackKind::Code,
        entry: Some("main.luau".to_owned()),
        api: range("0.1..1.0"),
        sdk: range("0.1..1.0"),
        std: range("0.1..1.0"),
        components: BTreeMap::new(),
        platform_components: Default::default(),
        optional_components: Default::default(),
        modules: modules
            .iter()
            .map(|(name, ver)| ((*name).to_owned(), range(ver)))
            .collect(),
        optional: BTreeMap::new(),
        grants: grants.iter().map(|g| (*g).to_owned()).collect(),
        codegen: Default::default(),
        files: vec![],
    };
    let owned_files: Vec<(String, Vec<u8>)> = files
        .iter()
        .map(|(path, src)| ((*path).to_owned(), src.as_bytes().to_vec()))
        .collect();
    bundle(
        id,
        vec![PackSource {
            manifest,
            files: owned_files,
        }],
    )
}

struct Client {
    handle: EngineHandle,
    target: Target,
    player_view_kind: ComponentId,
    mirror: Mirror,
    rev: Rev,
    env_rev: EnvRev,
    sink: Arc<Sink>,
    seq: u64,
    snapshots_seen: usize,
    batches_seen: usize,
    ops_seen: Vec<Op>,
}

impl Client {
    fn new(handle: EngineHandle, sink: Arc<Sink>, mount: MountId) -> Self {
        let player_view_kind = handle
            .components()
            .enumerate()
            .find_map(|(idx, (name, _))| {
                (name == chip_components::player_view::NAME)
                    .then_some(ComponentId((idx + 1) as u16))
            })
            .expect("@example/player-view registered");
        Self {
            handle,
            target: Target {
                surface: mount.surface,
                mount_gen: mount.mount_gen,
                attachment: AttachmentId(0),
            },
            player_view_kind,
            mirror: Mirror::default(),
            rev: Rev(0),
            env_rev: EnvRev(0),
            sink,
            seq: 0,
            snapshots_seen: 0,
            batches_seen: 0,
            ops_seen: Vec::new(),
        }
    }

    fn attach(&mut self, env: Env) {
        self.target.attachment.0 += 1;
        self.rev = Rev(0);
        self.seq = 0;
        self.mirror = Mirror::default();
        self.handle
            .send(ToEngine::Control(Control {
                target: self.target,
                kind: ControlKind::Attach,
                seen: self.rev,
            }))
            .expect("attach");
        self.set_env(env);
    }

    fn detach(&mut self) {
        self.handle
            .send(ToEngine::Control(Control {
                target: self.target,
                kind: ControlKind::Detach,
                seen: self.rev,
            }))
            .expect("detach");
    }

    fn set_env(&mut self, env: Env) {
        self.env_rev.0 += 1;
        self.handle
            .send(ToEngine::Env(EnvUpdate {
                target: self.target,
                env_rev: self.env_rev,
                env,
            }))
            .expect("env");
    }

    fn publish(&mut self) -> usize {
        let messages = self.sink.take(self.target);
        let count = messages.len();
        for message in messages {
            match message {
                ToRenderer::Snapshot(snapshot) => {
                    assert!(snapshot.rev > self.rev);
                    self.mirror = Mirror::from_snapshot(&snapshot.nodes);
                    self.rev = snapshot.rev;
                    self.snapshots_seen += 1;
                }
                ToRenderer::Batch(batch) => {
                    assert_eq!(batch.base_rev, self.rev, "no revision gap");
                    self.ops_seen.extend(batch.ops.clone());
                    self.mirror.apply(&batch.ops);
                    self.rev = batch.rev;
                    self.batches_seen += 1;
                }
            }
        }
        if count > 0 {
            self.handle
                .send(ToEngine::Ack(Ack {
                    target: self.target,
                    rev: self.rev,
                }))
                .expect("ack");
        }
        count
    }

    fn records(&self) -> Vec<NodeRecord> {
        self.mirror.records()
    }

    fn texts(&self) -> Vec<String> {
        self.records()
            .into_iter()
            .filter_map(|node| match node.props.get(&components::text::TEXT) {
                Some(PropValue::Str(text)) => Some(text.to_string()),
                _ => None,
            })
            .collect()
    }

    fn find_by_label(&self, label: &str) -> Option<NodeRecord> {
        self.records().into_iter().find(|node| {
            matches!(
                node.props.get(&components::button::LABEL),
                Some(PropValue::Str(text)) if text == label
            )
        })
    }

    fn find_player_views(&self) -> Vec<NodeRecord> {
        self.records()
            .into_iter()
            .filter(|node| node.kind == self.player_view_kind)
            .collect()
    }

    fn press(&mut self, label: &str) {
        let node = self
            .find_by_label(label)
            .unwrap_or_else(|| panic!("no button labeled `{label}` in {:?}", self.texts()));
        self.seq += 1;
        let event = Event {
            target: self.target,
            node: node.id,
            binding_gen: node.binding_gen,
            observed_rev: self.rev,
            name: EventId(1),
            seq: self.seq,
            payload: PropSet::new(),
        };
        self.handle.send(ToEngine::Event(event)).expect("press");
    }
}

struct Harness {
    engine: Manual,
    offer: Offer,
    sink: Arc<Sink>,
    events: Arc<MountEvents>,
    sdk_obs: Arc<RecordingSdkObserver>,
    player_state: PlayerControllerState,
    work_service: Arc<FakeService>,
}

impl Harness {
    fn new(policy: GrantPolicy, renderer: Option<Renderer>) -> Self {
        let clock = Arc::new(ManualClock::new());
        let sink = Arc::new(Sink::default());
        let events = Arc::new(MountEvents::default());
        let sdk_obs = Arc::new(RecordingSdkObserver::default());
        let offer = Offer::default();
        let player_state = PlayerControllerState::new();
        let work_service = Arc::new(FakeService::new());

        let engine = EngineBuilder::new(EngineConfig {
            admission: Admission::new(Limits::default()).expect("limits"),
            platform: Platform::Android,
            renderer,
            debug: true,
        })
        .grant_policy(policy)
        .vm_factory(LuauFactory::new())
        .plugin(Components)
        .plugin(Chips)
        .plugin(PlayerPlugin::new(player_state.clone()))
        .plugin(WorkPlugin::new(work_service.clone()))
        .plugin(ObserverPlugin(sdk_obs.clone()))
        .plugin(offer.clone())
        .provider("@test/offer")
        .text_port(Arc::new(FakeMeasurer::default()))
        .batch_sink(sink.clone())
        .observer(events.clone())
        .clock(clock)
        .build()
        .expect("engine")
        .manual();

        Self {
            engine,
            offer,
            sink,
            events,
            sdk_obs,
            player_state,
            work_service,
        }
    }

    fn load(&self, candidate: Candidate) -> Arc<BundleSnapshot> {
        self.offer.set(candidate);
        self.engine
            .handle
            .load_bundle(&BTreeMap::new())
            .expect("bundle")
    }

    fn mount_attached(
        &mut self,
        bundle: &Arc<BundleSnapshot>,
        surface: u32,
        session: SessionGen,
        grants: GrantSet,
    ) -> Client {
        let mount = self
            .engine
            .handle
            .mount_in_session(
                MountRequest {
                    surface: SurfaceId(surface),
                    kind: MountKind::Ui,
                    bundle: bundle.clone(),
                    env: default_env(),
                    input: None,
                },
                session,
                grants,
            )
            .expect("mount");
        let mut client = Client::new(self.engine.handle.clone(), self.sink.clone(), mount);
        client.attach(default_env());
        self.engine.settle();
        client.publish();
        self.engine.settle();
        client
    }
}

// ---------------------------------------------------------------------------
// 1. Grants enforced at require, call, and component create (3-way intersection)
// ---------------------------------------------------------------------------

#[test]
fn grants_enforced_at_require_call_and_component_create() {
    let require_src = r#"--!strict
local ui = require("@perigee/std")
local chips = require("@example/chips")
local player = require("@example/player")

return function()
    local h = player.open()
    return ui.View({
        chips.PlayerView({ controller = h, label = "MainPlayer" }),
        ui.Text({ text = "player-ready" }),
    })
end
"#;

    let component_only_src = r#"--!strict
local ui = require("@perigee/std")
local chips = require("@example/chips")

return function()
    return ui.View({
        chips.PlayerView({ label = "NoGrantView" }),
    })
end
"#;

    // 1. Deny by default: pack declares player.control, user grants player.control,
    //    but host policy denies all -> require("@example/player") denied!
    {
        let mut h = Harness::new(GrantPolicy::deny_all(), Some(default_renderer()));
        let bundle = h.load(make_bundle(
            "player-pack",
            &[("main.luau", require_src)],
            &[("@example/player", "0.1..1.0")],
            &["player.control"],
        ));
        let mount = h
            .engine
            .handle
            .mount_with_grants(
                MountRequest {
                    surface: SurfaceId(1),
                    kind: MountKind::Ui,
                    bundle,
                    env: default_env(),
                    input: None,
                },
                GrantSet::from_iter(["player.control"]),
            )
            .expect("mount");
        h.engine.settle();
        let evs = h.events.take(mount);
        assert!(
            evs.iter().any(
                |e| matches!(e, MountEvent::Failed { fault, .. } if fault.code == FaultCode::Denied)
            ),
            "policy deny_all must fail with Denied: {evs:?}"
        );
    }

    // 2. Policy allows player.control, pack declares player.control, user grants empty -> Denied!
    {
        let policy = GrantPolicy::deny_all().allow("player-pack", ["player.control"]);
        let mut h = Harness::new(policy, Some(default_renderer()));
        let bundle = h.load(make_bundle(
            "player-pack",
            &[("main.luau", require_src)],
            &[("@example/player", "0.1..1.0")],
            &["player.control"],
        ));
        let mount = h
            .engine
            .handle
            .mount(MountRequest {
                surface: SurfaceId(1),
                kind: MountKind::Ui,
                bundle,
                env: default_env(),
                input: None,
            })
            .expect("mount");
        h.engine.settle();
        let evs = h.events.take(mount);
        assert!(
            evs.iter().any(
                |e| matches!(e, MountEvent::Failed { fault, .. } if fault.code == FaultCode::Denied)
            ),
            "missing user grant must fail with Denied: {evs:?}"
        );
    }

    // 3. 3-way intersection: policy & user grant player.control, pack manifest omits it -> Denied!
    {
        let policy = GrantPolicy::deny_all().allow("undeclared-grant-pack", ["player.control"]);
        let mut h = Harness::new(policy, Some(default_renderer()));
        let bundle = h.load(make_bundle(
            "undeclared-grant-pack",
            &[("main.luau", require_src)],
            &[("@example/player", "0.1..1.0")],
            &[],
        ));
        let mount = h
            .engine
            .handle
            .mount_with_grants(
                MountRequest {
                    surface: SurfaceId(1),
                    kind: MountKind::Ui,
                    bundle,
                    env: default_env(),
                    input: None,
                },
                GrantSet::from_iter(["player.control"]),
            )
            .expect("mount");
        h.engine.settle();
        let evs = h.events.take(mount);
        assert!(
            evs.iter().any(
                |e| matches!(e, MountEvent::Failed { fault, .. } if fault.code == FaultCode::Denied)
            ),
            "missing manifest grant must fail with Denied: {evs:?}"
        );
    }

    // 4. Component create denied when player.control grant is absent (without importing @example/player).
    {
        let policy = GrantPolicy::deny_all().allow("view-only-pack", ["player.control"]);
        let mut h = Harness::new(policy, Some(default_renderer()));
        let bundle = h.load(make_bundle(
            "view-only-pack",
            &[("main.luau", component_only_src)],
            &[],
            &["player.control"],
        ));
        let mount = h
            .engine
            .handle
            .mount(MountRequest {
                surface: SurfaceId(1),
                kind: MountKind::Ui,
                bundle,
                env: default_env(),
                input: None,
            })
            .expect("mount");
        h.engine.settle();
        let evs = h.events.take(mount);
        assert!(
            evs.iter().any(
                |e| matches!(e, MountEvent::Failed { fault, .. } if fault.code == FaultCode::Denied)
            ),
            "PlayerView creation without player.control must fail with Denied: {evs:?}"
        );
    }

    // 5. Succeeds once manifest ∩ policy ∩ user includes player.control.
    {
        let policy = GrantPolicy::deny_all().allow("player-pack", ["player.control"]);
        let mut h = Harness::new(policy, Some(default_renderer()));
        let bundle = h.load(make_bundle(
            "player-pack",
            &[("main.luau", require_src)],
            &[("@example/player", "0.1..1.0")],
            &["player.control"],
        ));
        let client = h.mount_attached(
            &bundle,
            1,
            SessionGen(1),
            GrantSet::from_iter(["player.control"]),
        );
        assert!(
            client.texts().iter().any(|t| t == "player-ready"),
            "granted pack must render cleanly: {:?}",
            client.texts()
        );
        let views = client.find_player_views();
        assert_eq!(views.len(), 1);
        assert!(matches!(
            views[0].props.get(&chip_components::player_view::CONTROLLER),
            Some(PropValue::Handle(lease)) if lease.lease_id.0 > 0 && lease.attachment == AttachmentId(1)
        ));
    }
}

// ---------------------------------------------------------------------------
// 2. Sealed handle opacity and owner ancestry enforcement
// ---------------------------------------------------------------------------

#[test]
fn sealed_handle_opacity_and_owner_ancestry() {
    let policy = GrantPolicy::deny_all().allow("opacity-pack", ["player.control"]);
    let mut h = Harness::new(policy, Some(default_renderer()));

    let src = r#"--!strict
local ui = require("@perigee/std")
local chips = require("@example/chips")
local player = require("@example/player")

return function()
    local parent_h = player.open()

    local ok_tostring = pcall(function() return tostring(parent_h) end)
    local ok_index = pcall(function() return (parent_h :: any).slot end)
    local ok_concat = pcall(function() return (parent_h :: any) .. "" end)
    local ok_eq = (parent_h == parent_h)

    -- Passing a handle to a non-handle string prop must fail inside Catch.
    local bad_prop_caught, set_bad_prop_caught = ui.signal(false)
    local leaked_child, set_leaked_child = ui.signal(nil :: player.Handle_example_player_session?)
    local show_child, set_show_child = ui.signal(true)
    local ancestor_caught, set_ancestor_caught = ui.signal(false)

    return ui.View({
        ui.Text({
            text = `opaque:tostring={ok_tostring};index={ok_index};concat={ok_concat};eq={ok_eq}`,
        }),
        -- Passing a handle to a non-handle prop must fail.
        ui.Catch({
            render = function()
                return ui.Text({ text = parent_h :: any })
            end,
            fallback = function(fault)
                set_bad_prop_caught(true)
                return ui.Text({ text = `non_handle_rejected:{fault.code}` })
            end,
        }),
        -- Ancestor-owned handle bound inside a descendant Show scope succeeds!
        ui.Show({
            when = function() return true end,
            render = function()
                return chips.PlayerView({ controller = parent_h, label = "AncestorOk" })
            end,
        }),
        -- Child scope opens a child-owned handle and exposes it to parent signal.
        ui.Show({
            when = show_child,
            render = function()
                local child_h = player.open()
                set_leaked_child(child_h)
                return ui.Text({ text = "child-open" })
            end,
        }),
        -- Parent-owned PlayerView attempting to bind child-owned handle must be rejected!
        ui.Catch({
            render = function()
                return chips.PlayerView({
                    controller = leaked_child :: any,
                    label = "IllegalParentView",
                })
            end,
            fallback = function(fault)
                set_ancestor_caught(true)
                return ui.Text({ text = `ancestry_rejected:{fault.code}` })
            end,
        }),
        ui.Text({
            text = function()
                return `flags:bad_prop={bad_prop_caught()};ancestry={ancestor_caught()}`
            end,
        }),
        ui.Button({
            label = "HideChild",
            on_press = function() set_show_child(false) end,
        }),
    })
end
"#;

    let bundle = h.load(make_bundle(
        "opacity-pack",
        &[("main.luau", src)],
        &[("@example/player", "0.1..1.0")],
        &["player.control"],
    ));
    let client = h.mount_attached(
        &bundle,
        1,
        SessionGen(1),
        GrantSet::from_iter(["player.control"]),
    );
    let texts = client.texts();
    assert!(
        texts
            .iter()
            .any(|t| t == "opaque:tostring=false;index=false;concat=false;eq=true"),
        "handle must be opaque to tostring/index/concat while supporting ==: {texts:?}"
    );
    assert!(
        texts.iter().any(|t| t.starts_with("non_handle_rejected:")),
        "passing handle to non-handle prop must fail: {texts:?}"
    );
    assert!(
        texts.iter().any(|t| t.starts_with("ancestry_rejected:")),
        "binding child-owned handle to parent-owned view must be rejected: {texts:?}"
    );

    // Ancestor-owned handle bound inside child Show has an authorized lease; child-owned handle
    // has ZERO authorized leases because the parent-owned view binding was rejected!
    let views = client.find_player_views();
    assert_eq!(
        views.len(),
        1,
        "only the valid AncestorOk view should exist"
    );
    assert_eq!(
        views[0].props.get(&chip_components::player_view::LABEL),
        Some(&PropValue::Str("AncestorOk".into()))
    );
    assert!(matches!(
        views[0].props.get(&chip_components::player_view::CONTROLLER),
        Some(PropValue::Handle(lease)) if lease.lease_id.0 > 0
    ));

    let snaps = h.player_state.snapshots();
    assert_eq!(snaps.len(), 2, "parent handle and child handle both opened");
    assert_eq!(
        snaps[0].active_leases.len(),
        1,
        "parent handle authorized on descendant view"
    );
    assert_eq!(
        snaps[1].active_leases.len(),
        0,
        "child handle must never authorize a lease on parent view"
    );
}

/// The plugin publishes its methods with `receiver` in its descriptor and nothing else.
#[test]
fn published_methods_follow_the_rules_of_the_calls_behind_them() {
    let policy = GrantPolicy::deny_all().allow("method-pack", ["player.control"]);
    let mut h = Harness::new(policy, Some(default_renderer()));
    let src = r#"--!strict
local ui = require("@perigee/std")
local chips = require("@example/chips")
local player = require("@example/player")

return function()
    local session = player.open()
    local status = session:status()
    local note, set_note = ui.signal("open")

    local function try(name: string, fn: () -> any): () -> ()
        return function()
            local ok, result: any = pcall(fn)
            local fault = if type(result) == "table" then result.code else "opaque"
            set_note(`{name}={if ok then "ok" else fault}`)
        end
    end

    return ui.View({
        chips.PlayerView({ controller = session, label = "MethodView" }),
        ui.Button({ label = "Seek", on_press = try("seek", function()
            assert(session:seek({ position_ms = 40 }).position_ms == 40)
            assert(session:play().command_count == 2)
            return player.seek({ session = session, position_ms = 90 })
        end) }),
        ui.Button({ label = "Negative", on_press = try("negative", function()
            return session:seek({ position_ms = -1 })
        end) }),
        ui.Button({ label = "Unknown", on_press = try("unknown", function()
            return (session :: any):rewind()
        end) }),
        ui.Button({ label = "Unpublished", on_press = try("unpublished", function()
            return (session :: any).open
        end) }),
        ui.Button({ label = "Close", on_press = try("close", function()
            return session:close()
        end) }),
        ui.Text({ text = note }),
        ui.Text({
            text = function()
                local now = status.value()
                return if now then `at={now.position_ms}` else "at=none"
            end,
        }),
    })
end
"#;
    let bundle = h.load(make_bundle(
        "method-pack",
        &[("main.luau", src)],
        &[("@example/player", "0.1..1.0")],
        &["player.control"],
    ));
    let mount = |h: &mut Harness, surface| {
        h.mount_attached(
            &bundle,
            surface,
            SessionGen(1),
            GrantSet::from_iter(["player.control"]),
        )
    };
    let press = |h: &mut Harness, client: &mut Client, label: &str, expected: &str| {
        client.press(label);
        for _ in 0..4 {
            h.engine.settle();
            client.publish();
        }
        let texts = client.texts();
        assert!(texts.iter().any(|text| text == expected), "{texts:?}");
    };

    let mut client = mount(&mut h, 1);
    press(&mut h, &mut client, "Seek", "seek=ok");
    let state = h.player_state.latest().expect("a session");
    assert_eq!((state.position_ms, state.command_count), (90, 3));
    assert!(client.texts().iter().any(|text| text == "at=90"));
    press(&mut h, &mut client, "Negative", "negative=invalid_argument");
    press(&mut h, &mut client, "Unknown", "unknown=opaque");
    press(&mut h, &mut client, "Unpublished", "unpublished=opaque");
    press(&mut h, &mut client, "Close", "close=ok");
    press(&mut h, &mut client, "Seek", "seek=stale_handle");
    let state = h.player_state.latest().expect("a session");
    assert_eq!((state.command_count, state.released_count), (3, 1));

    // A method needs the same grant as the call.
    let mut client = mount(&mut h, 2);
    (h.engine.handle.revoke_grant("player.control")).expect("revoke");
    h.engine.settle();
    client.publish();
    press(&mut h, &mut client, "Seek", "seek=denied");
    let state = h.player_state.latest().expect("a session");
    assert_eq!((state.command_count, state.released_count), (0, 1));
}

// ---------------------------------------------------------------------------
// 3. Controller binding, rotation, and snapshot never replays commands
// ---------------------------------------------------------------------------

#[test]
fn controller_binding_rotation_and_snapshot_never_replays_commands() {
    let policy = GrantPolicy::deny_all().allow("rotate-pack", ["player.control"]);
    let mut h = Harness::new(policy, Some(default_renderer()));

    let src = r#"--!strict
local ui = require("@perigee/std")
local chips = require("@example/chips")
local player = require("@example/player")

return function(input: () -> any)
    local h = player.open()
    local status = player.status({ session = h })
    local last_cmd, set_last_cmd = ui.signal("none")

    local function run_play()
        local ok, res = pcall(function()
            return player.play({ session = h })
        end)
        if ok then
            set_last_cmd(`play:ok:{res.command_count}:{res.playing}:{res.position_ms}`)
        else
            set_last_cmd(`play:err:{(res :: any).code or "unknown"}`)
        end
    end

    local function run_seek()
        local ok, res = pcall(function()
            return player.seek({ session = h, position_ms = 4200 })
        end)
        if ok then
            set_last_cmd(`seek:ok:{res.command_count}:{res.playing}:{res.position_ms}`)
        else
            set_last_cmd(`seek:err:{(res :: any).code or "unknown"}`)
        end
    end

    ui.effect(function()
        local cmd = input()
        if cmd == "play" then
            run_play()
        elseif cmd == "seek" then
            run_seek()
        end
    end)

    return ui.View({
        chips.PlayerView({ controller = h, label = "RotateView" }),
        ui.Button({ label = "Play", on_press = run_play }),
        ui.Button({ label = "Seek", on_press = run_seek }),
        ui.Text({
            text = function()
                local s = status.value()
                local st = if s then `att={s.attached};play={s.playing};pos={s.position_ms}` else "none"
                return `cmd={last_cmd()}|status={st}`
            end,
        }),
    })
end
"#;

    let bundle = h.load(make_bundle(
        "rotate-pack",
        &[("main.luau", src)],
        &[("@example/player", "0.1..1.0")],
        &["player.control"],
    ));

    // Mount WITHOUT attaching yet -> view is detached -> play(h) must return Unavailable!
    let mount = h
        .engine
        .handle
        .mount_in_session(
            MountRequest {
                surface: SurfaceId(1),
                kind: MountKind::Ui,
                bundle,
                env: default_env(),
                input: Some(Value::Str("play".to_owned())),
            },
            SessionGen(1),
            GrantSet::from_iter(["player.control"]),
        )
        .expect("mount");
    h.engine.settle();

    let snap_detached = h.player_state.latest().expect("handle created");
    assert!(snap_detached.active_leases.is_empty());
    assert_eq!(snap_detached.command_count, 0);
    assert!(!snap_detached.playing);

    // Attach(1): provider authorizes lease on attachment 1 and Snapshot carries HandleLease!
    let mut client = Client::new(h.engine.handle.clone(), h.sink.clone(), mount);
    client.attach(default_env());
    h.engine.settle();
    client.publish();
    h.engine.settle();
    client.publish();

    assert!(
        client
            .texts()
            .iter()
            .any(|t| t.contains("cmd=play:err:unavailable")),
        "play before attach must return Unavailable: {:?}",
        client.texts()
    );

    let views1 = client.find_player_views();
    assert_eq!(views1.len(), 1);
    let lease1 = match views1[0]
        .props
        .get(&chip_components::player_view::CONTROLLER)
    {
        Some(PropValue::Handle(lease)) => *lease,
        other => panic!("expected HandleLease prop, got {other:?}"),
    };
    assert_eq!(lease1.attachment, AttachmentId(1));
    assert!(lease1.lease_id.0 > 0);
    assert_eq!(
        lease1.kind_hash,
        handle_kind_hash("@example/player", "session")
    );

    // Play and Seek(4200) succeed -> command_count == 2.
    client.press("Play");
    h.engine.settle();
    client.publish();
    client.press("Seek");
    h.engine.settle();
    client.publish();

    let snap_playing = h.player_state.latest().expect("handle");
    assert!(snap_playing.playing);
    assert_eq!(snap_playing.position_ms, 4200);
    assert_eq!(snap_playing.command_count, 2);
    assert_eq!(snap_playing.released_count, 0);
    assert_eq!(snap_playing.lease_authorizations, 1);
    assert!(
        client
            .texts()
            .iter()
            .any(|t| t.contains("cmd=seek:ok:2:true:4200|status=att=true;play=true;pos=4200")),
        "unexpected state: {:?}",
        client.texts()
    );

    // Simulate rotation: Detach(1) -> old lease revoked, controller stays live, play returns Unavailable!
    client.detach();
    h.engine.settle();
    let snap_after_detach = h.player_state.latest().expect("handle");
    assert!(snap_after_detach.active_leases.is_empty());
    assert_eq!(snap_after_detach.lease_revocations, 1);
    assert_eq!(snap_after_detach.released_count, 0);
    assert_eq!(snap_after_detach.command_count, 2);

    // Trigger play while detached via input update: must fail with Unavailable and keep command_count == 2!
    h.engine
        .handle
        .update_input(mount, Value::Str("play".to_owned()))
        .expect("input");
    h.engine.settle();
    assert_eq!(h.player_state.latest().expect("handle").command_count, 2);

    // Attach(2): fresh lease authorized on attachment 2, Snapshot carries new HandleLease,
    // controller stays live, and command_count stays 2 (snapshot never replays commands!).
    let rotated_env = Env {
        viewport_px: (800, 400),
        ..default_env()
    };
    client.attach(rotated_env);
    h.engine.settle();
    client.publish();
    h.engine.settle();
    client.publish();

    let views2 = client.find_player_views();
    assert_eq!(views2.len(), 1);
    let lease2 = match views2[0]
        .props
        .get(&chip_components::player_view::CONTROLLER)
    {
        Some(PropValue::Handle(lease)) => *lease,
        other => panic!("expected HandleLease on attachment 2, got {other:?}"),
    };
    assert_eq!(lease2.attachment, AttachmentId(2));
    assert_ne!(lease2.lease_id, lease1.lease_id);
    assert_eq!(lease2.generation, lease1.generation);

    let snap_rotated = h.player_state.latest().expect("handle");
    assert_eq!(snap_rotated.lease_authorizations, 2);
    assert_eq!(snap_rotated.lease_revocations, 1);
    assert_eq!(snap_rotated.released_count, 0);
    assert!(snap_rotated.playing);
    assert_eq!(snap_rotated.position_ms, 4200);
    assert_eq!(
        snap_rotated.command_count, 2,
        "snapshot replay on rotation must never repeat commands"
    );
}

// ---------------------------------------------------------------------------
// 4. Owner disposal, explicit close, and runtime grant revocation cleanup once
// ---------------------------------------------------------------------------

#[test]
fn owner_disposal_close_and_grant_revocation_cleanup_once() {
    // Part A: Show hides branch -> child owner disposed -> lease revoked, stream closed, released_count == 1!
    {
        let policy = GrantPolicy::deny_all().allow("dispose-pack", ["player.control"]);
        let mut h = Harness::new(policy, Some(default_renderer()));
        let src = r#"--!strict
local ui = require("@perigee/std")
local chips = require("@example/chips")
local player = require("@example/player")

return function()
    local shown, set_shown = ui.signal(true)
    return ui.View({
        ui.Show({
            when = shown,
            render = function()
                local session = player.open()
                local st = player.status({ session = session })
                return ui.View({
                    chips.PlayerView({ controller = session, label = "BranchView" }),
                    ui.Text({
                        text = function()
                            local v = st.value()
                            return if v then `branch:att={v.attached}` else "branch:none"
                        end,
                    }),
                })
            end,
        }),
        ui.Button({ label = "Hide", on_press = function() set_shown(false) end }),
    })
end
"#;
        let bundle = h.load(make_bundle(
            "dispose-pack",
            &[("main.luau", src)],
            &[("@example/player", "0.1..1.0")],
            &["player.control"],
        ));
        let mut client = h.mount_attached(
            &bundle,
            1,
            SessionGen(1),
            GrantSet::from_iter(["player.control"]),
        );
        let before = h.player_state.latest().expect("handle");
        assert_eq!(before.active_leases.len(), 1);
        assert_eq!(before.live_streams, 1);
        assert_eq!(before.released_count, 0);

        client.press("Hide");
        h.engine.settle();
        client.publish();

        let after = h.player_state.latest().expect("handle");
        assert!(after.active_leases.is_empty());
        assert_eq!(after.live_streams, 0);
        assert!(after.stream_cancels >= 1);
        assert_eq!(after.released_count, 1, "controller released exactly once");
        assert_eq!(h.engine.handle.handle_stats().live, 0);
        assert_eq!(h.engine.handle.handle_stats().active_leases, 0);
    }

    // Part B: Explicit player.close(h) -> lease revoked, Op::Reset emitted on PlayerView controller prop,
    //         released_count == 1, subsequent play(h) fails with StaleHandle!
    {
        let policy = GrantPolicy::deny_all().allow("close-pack", ["player.control"]);
        let mut h = Harness::new(policy, Some(default_renderer()));
        let src = r#"--!strict
local ui = require("@perigee/std")
local chips = require("@example/chips")
local player = require("@example/player")

return function()
    local session = player.open()
    local note, set_note = ui.signal("open")
    return ui.View({
        chips.PlayerView({ controller = session, label = "CloseView" }),
        ui.Button({
            label = "Close",
            on_press = function()
                local closed = player.close({ session = session })
                set_note(`closed={closed}`)
            end,
        }),
        ui.Button({
            label = "PlayAfterClose",
            on_press = function()
                local ok, err = pcall(function()
                    return player.play({ session = session })
                end)
                set_note(if ok then "unexpected_ok" else `play_err={(err :: any).code}`)
            end,
        }),
        ui.Text({ text = note }),
    })
end
"#;
        let bundle = h.load(make_bundle(
            "close-pack",
            &[("main.luau", src)],
            &[("@example/player", "0.1..1.0")],
            &["player.control"],
        ));
        let mut client = h.mount_attached(
            &bundle,
            1,
            SessionGen(1),
            GrantSet::from_iter(["player.control"]),
        );
        let view_id = client.find_player_views()[0].id;
        client.ops_seen.clear();

        client.press("Close");
        h.engine.settle();
        client.publish();

        assert!(
            client.ops_seen.iter().any(|op| matches!(
                op,
                Op::Reset { id, prop } if *id == view_id && *prop == chip_components::player_view::CONTROLLER
            )),
            "explicit close must emit Op::Reset on PlayerView controller prop: {:?}",
            client.ops_seen
        );
        let after_close = h.player_state.latest().expect("handle");
        assert!(after_close.active_leases.is_empty());
        assert_eq!(after_close.released_count, 1);

        client.press("PlayAfterClose");
        h.engine.settle();
        client.publish();
        assert!(
            client.texts().iter().any(|t| t == "play_err=stale_handle"),
            "play after close must fail with stale_handle: {:?}",
            client.texts()
        );
        assert_eq!(
            h.player_state.latest().expect("handle").released_count,
            1,
            "release must remain exactly once"
        );
    }

    // Part C: Runtime engine.revoke_grant("player.control") -> active handle & lease retired,
    //         Op::Reset emitted on PlayerView, status stream closed, released_count == 1!
    {
        let policy = GrantPolicy::deny_all().allow("revoke-pack", ["player.control"]);
        let mut h = Harness::new(policy, Some(default_renderer()));
        let src = r#"--!strict
local ui = require("@perigee/std")
local chips = require("@example/chips")
local player = require("@example/player")

return function()
    local session = player.open()
    local st = player.status({ session = session })
    local note, set_note = ui.signal("active")
    return ui.View({
        chips.PlayerView({ controller = session, label = "RevokeView" }),
        ui.Button({
            label = "PlayAfterRevoke",
            on_press = function()
                local ok, err = pcall(function()
                    return player.play({ session = session })
                end)
                set_note(if ok then "unexpected_ok" else `after_revoke={(err :: any).code}`)
            end,
        }),
        ui.Text({
            text = function()
                local v = st.value()
                return `note={note()};att={if v then tostring(v.attached) else "nil"}`
            end,
        }),
    })
end
"#;
        let bundle = h.load(make_bundle(
            "revoke-pack",
            &[("main.luau", src)],
            &[("@example/player", "0.1..1.0")],
            &["player.control"],
        ));
        let mut client = h.mount_attached(
            &bundle,
            1,
            SessionGen(1),
            GrantSet::from_iter(["player.control"]),
        );
        let view_id = client.find_player_views()[0].id;
        client.ops_seen.clear();

        h.engine
            .handle
            .revoke_grant("player.control")
            .expect("revoke grant");
        h.engine.settle();
        client.publish();

        assert!(
            client.ops_seen.iter().any(|op| matches!(
                op,
                Op::Remove { id } if *id == view_id
            )),
            "revoking the component grant must remove PlayerView: {:?}",
            client.ops_seen
        );
        let after_revoke = h.player_state.latest().expect("handle");
        assert!(after_revoke.active_leases.is_empty());
        assert_eq!(after_revoke.live_streams, 0);
        assert_eq!(after_revoke.released_count, 1);
        assert_eq!(h.engine.handle.handle_stats().live, 0);
        assert_eq!(h.engine.handle.handle_stats().active_leases, 0);
        assert!(
            lock(&h.sdk_obs.lifecycle)
                .iter()
                .any(|ev| matches!(ev, LifecycleEvent::GrantRevoked { .. })),
            "GrantRevoked lifecycle event must be emitted"
        );
        assert!(
            !h.player_state.grant_changes().is_empty(),
            "module on_grants_changed must be notified"
        );

        client.press("PlayAfterRevoke");
        h.engine.settle();
        client.publish();
        assert!(
            client
                .texts()
                .iter()
                .any(|t| t.contains("after_revoke=denied")),
            "play after grant revocation must fail with denied: {:?}",
            client.texts()
        );
        assert_eq!(h.player_state.latest().expect("handle").released_count, 1);
    }
}

// ---------------------------------------------------------------------------
// 5. Headless OS permission denial and mid-flight revocation
// ---------------------------------------------------------------------------

#[test]
fn headless_os_permission_denial_and_mid_flight_revocation() {
    let policy = GrantPolicy::deny_all().allow("hl-perm-pack", ["session", "player.control"]);
    let mut h = Harness::new(policy, None);

    // Part A: Headless context requesting a granted op fails with Denied when permission is absent at start.
    let denied_src = r#"--!strict
local ui = require("@perigee/std")
local player = require("@example/player")

return function()
    local _h = player.open()
    return ui.Show({
        when = function() return false end,
        render = function() return ui.View({}) end,
    })
end
"#;
    let denied_bundle = h.load(make_bundle(
        "hl-perm-pack",
        &[("main.luau", denied_src)],
        &[("@example/player", "0.1..1.0")],
        &["player.control"],
    ));
    let _hl_denied = h
        .engine
        .handle
        .start_headless(HeadlessRequest::new(denied_bundle, default_env()))
        .expect("start headless");
    h.engine.settle();
    assert!(
        lock(&h.sdk_obs.lifecycle).iter().any(|ev| matches!(
            ev,
            LifecycleEvent::HeadlessFailed { fault, .. } if fault.code == FaultCode::Denied
        )),
        "headless context without OS permission/grant must fail with Denied: {:?}",
        lock(&h.sdk_obs.lifecycle)
    );
    assert_eq!(h.player_state.total_handles(), 0);

    // Part B: Headless context running a deferred @example/work job with grant "session".
    // When grant is revoked mid-flight, cancel flag triggers, late completion is dropped without
    // touching VM, and headless context cleans up!
    h.work_service.push_submit_behavior(SubmitBehavior::Defer);
    let deferred_src = r#"--!strict
local ui = require("@perigee/std")
local work = require("@example/work")

return function()
    ui.spawn(function()
        local _res = ui.await(work.submit({ op_id = "hl-job-1", payload = "sync" }))
        -- If late delivery ever entered Luau after revocation, this error would surface.
        error("late completion must never enter Luau after grant revocation")
    end)
    return ui.Show({
        when = function() return false end,
        render = function() return ui.View({}) end,
    })
end
"#;
    let deferred_bundle = h.load(make_bundle(
        "hl-perm-pack",
        &[("main.luau", deferred_src)],
        &[("@example/work", "1.0..2.0")],
        &["session"],
    ));

    lock(&h.sdk_obs.faults).clear();
    let hl_id = h
        .engine
        .handle
        .start_headless(HeadlessRequest::new(deferred_bundle, default_env()).grant("session"))
        .expect("start headless with session grant");
    h.engine.settle();

    let mut deferred = h
        .work_service
        .take_deferred()
        .expect("deferred job started");
    assert!(!deferred.cancel.is_cancelled());

    // Revoke OS permission/grant mid-flight!
    h.engine
        .handle
        .revoke_headless_grant(hl_id, "session")
        .expect("revoke headless grant");
    h.engine.settle();

    assert!(
        deferred.cancel.is_cancelled(),
        "mid-flight grant revocation must trigger job cancel flag"
    );
    assert_eq!(
        deferred.deliver_confirmed(),
        Err(DeliveryClosed),
        "late completion after mid-flight revocation must be dropped"
    );
    deferred.finish_exit();
    h.engine.settle();

    assert!(
        lock(&h.sdk_obs.faults).is_empty(),
        "late completion must not enter Luau or fault: {:?}",
        lock(&h.sdk_obs.faults)
    );
    h.engine
        .handle
        .dispose_headless(hl_id)
        .expect("dispose headless");
    h.engine.settle();
    assert_eq!(h.engine.handle.usage().headless_contexts.used, 0);
}

// ---------------------------------------------------------------------------
// 6. Trust isolation across sessions and session retirement
// ---------------------------------------------------------------------------

#[test]
fn trust_isolation_and_session_retirement() {
    let policy = GrantPolicy::deny_all().allow("session-pack", ["player.control"]);
    let mut h = Harness::new(policy, Some(default_renderer()));

    let src = r#"--!strict
local ui = require("@perigee/std")
local chips = require("@example/chips")
local player = require("@example/player")

return function()
    local session = player.open()
    local note, set_note = ui.signal("ready")
    return ui.View({
        chips.PlayerView({ controller = session, label = "SessionPlayer" }),
        ui.Button({
            label = "Play",
            on_press = function()
                local res = player.play({ session = session })
                set_note(`cmds={res.command_count};pos={res.position_ms}`)
            end,
        }),
        ui.Button({
            label = "Seek",
            on_press = function()
                local res = player.seek({ session = session, position_ms = 900 })
                set_note(`cmds={res.command_count};pos={res.position_ms}`)
            end,
        }),
        ui.Text({ text = note }),
    })
end
"#;

    let bundle = h.load(make_bundle(
        "session-pack",
        &[("main.luau", src)],
        &[("@example/player", "0.1..1.0")],
        &["player.control"],
    ));

    // Session 1 has player.control grant.
    let mut s1 = h.mount_attached(
        &bundle,
        1,
        SessionGen(1),
        GrantSet::from_iter(["player.control"]),
    );
    s1.press("Play");
    h.engine.settle();
    s1.publish();
    assert!(s1.texts().iter().any(|t| t == "cmds=1;pos=0"));

    // Session 2 without grants does NOT inherit Session 1's grants (Denied!).
    let s2_denied = h
        .engine
        .handle
        .mount_in_session(
            MountRequest {
                surface: SurfaceId(2),
                kind: MountKind::Ui,
                bundle: bundle.clone(),
                env: default_env(),
                input: None,
            },
            SessionGen(2),
            GrantSet::new(),
        )
        .expect("mount s2 without grants");
    h.engine.settle();
    assert!(
        h.events.take(s2_denied).iter().any(
            |e| matches!(e, MountEvent::Failed { fault, .. } if fault.code == FaultCode::Denied)
        ),
        "Session 2 without grants must not inherit Session 1 grants"
    );

    // Mount Session 2 with its own player.control grant -> gets its own isolated handle.
    let mut s2 = h.mount_attached(
        &bundle,
        2,
        SessionGen(2),
        GrantSet::from_iter(["player.control"]),
    );
    let snaps_before = h.player_state.snapshots();
    assert_eq!(snaps_before.len(), 2);
    assert_ne!(
        snaps_before[0].context, snaps_before[1].context,
        "sessions must run in separate isolated contexts"
    );
    let s1_ctx = snaps_before[0].context;
    let s2_ctx = snaps_before[1].context;

    // Retire Session 1 -> tears down Session 1's surface/handles/leases, leaves Session 2 untouched!
    h.engine
        .handle
        .retire_session(SessionGen(1))
        .expect("retire session 1");
    h.engine.settle();

    assert!(
        lock(&h.sdk_obs.lifecycle).iter().any(|ev| matches!(
            ev,
            LifecycleEvent::SessionRetired { session } if *session == SessionGen(1)
        )),
        "SessionRetired event must fire for SessionGen(1)"
    );
    let s1_after = &h.player_state.for_context(s1_ctx)[0];
    assert!(s1_after.released);
    assert_eq!(s1_after.released_count, 1);
    assert!(s1_after.active_leases.is_empty());

    let s2_after = &h.player_state.for_context(s2_ctx)[0];
    assert!(!s2_after.released, "Session 2 handle must remain live");
    assert_eq!(s2_after.released_count, 0);
    assert_eq!(s2_after.active_leases.len(), 1);

    // Session 2 continues operating cleanly after Session 1 retirement.
    s2.press("Seek");
    h.engine.settle();
    s2.publish();
    assert!(
        s2.texts().iter().any(|t| t == "cmds=1;pos=900"),
        "Session 2 must continue operating unaffected: {:?}",
        s2.texts()
    );

    // Mounting again on retired SessionGen(1) is rejected with Refused::Retired.
    assert_eq!(
        h.engine.handle.mount_in_session(
            MountRequest {
                surface: SurfaceId(1),
                kind: MountKind::Ui,
                bundle: bundle.clone(),
                env: default_env(),
                input: None,
            },
            SessionGen(1),
            GrantSet::from_iter(["player.control"]),
        ),
        Err(Refused::Retired)
    );

    // Fresh mount on new SessionGen(3) succeeds with a clean isolated handle!
    let mut s3 = h.mount_attached(
        &bundle,
        1,
        SessionGen(3),
        GrantSet::from_iter(["player.control"]),
    );
    s3.press("Play");
    h.engine.settle();
    s3.publish();
    assert!(
        s3.texts().iter().any(|t| t == "cmds=1;pos=0"),
        "fresh mount on SessionGen(3) must succeed cleanly: {:?}",
        s3.texts()
    );
    assert_eq!(h.player_state.total_handles(), 3);
}
