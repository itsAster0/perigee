//! End-to-end gate tests for `@tracker/repo` and the real Course & Attendance Tracker pack
//! (`samples/tracker/lua/`) against `LuauFactory`, `Engine`, and `GrantPolicy`.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use perigee_builtins::{Components, components};
use perigee_core::{
    Admission, BatchSink, EngineBuilder, EngineConfig, EngineHandle, GrantPolicy, GrantSet, Limits,
    Manual, MountEvent, MountId, MountKind, MountRequest, Observer as MountObserver, Renderer,
    SinkError,
};
use perigee_luau::LuauFactory;
use perigee_pack::{BundleSnapshot, PackSource, bundle};
use perigee_sdk::{
    BundleProvider, BundleRequest, Plugin, PluginError, ProviderError, Registrar, SDK_VERSION,
};
use perigee_test::{FakeMeasurer, ManualClock, Mirror};
use perigee_types::env::{ControlMetrics, Metrics};
use perigee_types::error::FaultCode;
use perigee_types::pack::{Candidate, PackKind, PackManifest};
use perigee_types::schema::{ComponentSpec, Kind, Platform, PropSet, ProviderSpec};
use perigee_types::shared;
use perigee_types::wire::{
    Ack, Control, ControlKind, EnvUpdate, Event, NodeRecord, Target, ToEngine, ToRenderer,
};
use perigee_types::{
    AttachmentId, ComponentId, Env, EnvRev, EventId, ModuleFault, PropId, PropValue, Rev,
    SessionGen, SurfaceId, Value, Version, VersionRange,
};
use tracker_repo::{
    MAX_RETAINED_GRANT_CHANGES, MAX_RETAINED_RELEASED_SESSIONS, MAX_RETAINED_SESSION_CHANGES,
    MAX_RETAINED_WRITES_PER_ACCOUNT, TrackerRepoPlugin, TrackerRepoState,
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

fn default_renderer() -> Renderer {
    let specs = components::components();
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
        min_height: 48.0,
        ..ControlMetrics::default()
    };
    let mut controls = BTreeMap::new();
    for name in [
        "button.filled",
        "button.tonal",
        "button.outlined",
        "button.plain",
    ] {
        controls.insert(name.to_owned(), button);
    }
    controls.insert(
        "switch".to_owned(),
        ControlMetrics {
            min_width: 52.0,
            min_height: 32.0,
            ..ControlMetrics::default()
        },
    );
    controls.insert(
        "tabs.bar".to_owned(),
        ControlMetrics {
            min_height: 80.0,
            ..ControlMetrics::default()
        },
    );
    controls.insert(
        "screen.bar".to_owned(),
        ControlMetrics {
            min_height: 64.0,
            ..ControlMetrics::default()
        },
    );
    controls.insert(
        "screen.bar.large_title".to_owned(),
        ControlMetrics {
            min_height: 152.0,
            ..ControlMetrics::default()
        },
    );
    Env {
        viewport_px: (400, 840),
        metrics: Arc::new(Metrics {
            generation: 1,
            controls,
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
        version: Version::new(0, 1),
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

fn load_real_tracker_bundle() -> Candidate {
    let lua_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../lua");
    let names = [
        "main.luau",
        "overview.luau",
        "detail.luau",
        "account.luau",
        "types.luau",
    ];
    let sources: Vec<(String, String)> = names
        .iter()
        .map(|name| {
            let path = lua_dir.join(name);
            let src = std::fs::read_to_string(&path)
                .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()));
            ((*name).to_owned(), src)
        })
        .collect();
    let borrowed: Vec<(&str, &str)> = sources
        .iter()
        .map(|(name, src)| (name.as_str(), src.as_str()))
        .collect();
    make_bundle(
        "@tracker/app",
        &borrowed,
        &[("@tracker/repo", "0.1..1.0")],
        &["tracker.read", "tracker.write"],
    )
}

struct Client {
    handle: EngineHandle,
    target: Target,
    mirror: Mirror,
    rev: Rev,
    env_rev: EnvRev,
    sink: Arc<Sink>,
    seq: u64,
    kinds: BTreeMap<String, ComponentId>,
}

impl Client {
    fn new(handle: EngineHandle, sink: Arc<Sink>, mount: MountId) -> Self {
        let kinds = handle
            .components()
            .enumerate()
            .map(|(idx, (name, _))| (name.to_owned(), ComponentId((idx + 1) as u16)))
            .collect();
        Self {
            handle,
            target: Target {
                surface: mount.surface,
                mount_gen: mount.mount_gen,
                attachment: AttachmentId(0),
            },
            mirror: Mirror::default(),
            rev: Rev(0),
            env_rev: EnvRev(0),
            sink,
            seq: 0,
            kinds,
        }
    }

    fn kind_id(&self, name: &str) -> ComponentId {
        *self
            .kinds
            .get(name)
            .unwrap_or_else(|| panic!("component `{name}` not registered"))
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
                }
                ToRenderer::Batch(batch) => {
                    assert_eq!(batch.base_rev, self.rev, "no revision gap");
                    self.mirror.apply(&batch.ops);
                    self.rev = batch.rev;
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

    fn find_button(&self, label: &str) -> Option<NodeRecord> {
        let button_kind = self.kind_id(components::button::NAME);
        self.records().into_iter().find(|node| {
            node.kind == button_kind
                && matches!(
                    node.props.get(&components::button::LABEL),
                    Some(PropValue::Str(text)) if text == label
                )
        })
    }

    fn find_by_a11y_label(&self, contains: &str) -> Option<NodeRecord> {
        self.records().into_iter().find(|node| {
            matches!(
                node.props.get(&shared::id::A11Y_LABEL),
                Some(PropValue::Str(text)) if text.contains(contains)
            )
        })
    }

    fn find_component(&self, name: &str) -> Option<NodeRecord> {
        let kind = self.kind_id(name);
        self.records().into_iter().find(|node| node.kind == kind)
    }

    fn send_event(&mut self, node: &NodeRecord, event_id: EventId, payload: PropSet) {
        self.seq += 1;
        let event = Event {
            target: self.target,
            node: node.id,
            binding_gen: node.binding_gen,
            observed_rev: self.rev,
            name: event_id,
            seq: self.seq,
            payload,
        };
        self.handle
            .send(ToEngine::Event(event))
            .expect("send event");
    }

    fn press(&mut self, label: &str) {
        let node = self
            .find_button(label)
            .unwrap_or_else(|| panic!("no button `{label}` in {:?}", self.texts()));
        self.send_event(&node, components::button::ON_PRESS, PropSet::new());
    }
}

struct Harness {
    engine: Manual,
    offer: Offer,
    sink: Arc<Sink>,
    events: Arc<MountEvents>,
    repo_state: TrackerRepoState,
}

impl Harness {
    fn new(policy: GrantPolicy) -> Self {
        let clock = Arc::new(ManualClock::new());
        let sink = Arc::new(Sink::default());
        let events = Arc::new(MountEvents::default());
        let offer = Offer::default();
        let repo_state = TrackerRepoState::new();

        let engine = EngineBuilder::new(EngineConfig {
            admission: Admission::new(Limits::default()).expect("limits"),
            platform: Platform::Android,
            renderer: Some(default_renderer()),
            debug: true,
        })
        .grant_policy(policy)
        .vm_factory(LuauFactory::new())
        .plugin(Components)
        .plugin(TrackerRepoPlugin::new(repo_state.clone()))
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
            repo_state,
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
        input: Option<Value>,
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
                    input,
                },
                session,
                grants,
            )
            .expect("mount");
        let mut client = Client::new(self.engine.handle.clone(), self.sink.clone(), mount);
        client.attach(default_env());
        self.engine.settle();
        let evs = self.events.take(mount);
        for ev in &evs {
            if let MountEvent::Failed { fault, .. } = ev {
                panic!("mount failed unexpectedly: {fault:?} (all events: {evs:?})");
            }
        }
        client.publish();
        self.engine.settle();
        client
    }

    fn settle_until(&mut self, client: &mut Client, predicate: impl Fn(&Client) -> bool) {
        for _ in 0..50_000 {
            self.engine.settle();
            client.publish();
            self.engine.settle();
            if predicate(client) {
                return;
            }
            std::thread::yield_now();
        }
        panic!("condition not reached; current texts: {:?}", client.texts());
    }
}

// ---------------------------------------------------------------------------
// 1. Deny-by-default and read-only grant enforcement
// ---------------------------------------------------------------------------

#[test]
fn deny_by_default_and_read_only_grant_enforcement() {
    let require_src = r#"--!strict
local ui = require("@perigee/std")
local repo = require("@tracker/repo")

return function()
    local session = repo.open_session({ account_id = "student-a" })
    local stream = repo.courses({ session = session })
    local write_err, set_write_err = ui.signal("idle")

    return ui.View({
        ui.Text({
            text = function(): string
                local snap = stream.value()
                if snap == nil then return "empty" end
                return `loaded:{snap.account}:{snap.total_courses}:{snap.below_target}`
            end,
        }),
        ui.Text({
            text = function(): string
                return `write:{write_err()}`
            end,
        }),
        ui.Button({
            label = "TryWrite",
            on_press = function()
                ui.spawn(function()
                    local ok, err = pcall(function()
                        return ui.await(repo.mark_attendance({
                            session = session,
                            course_id = "cs204",
                            delta_attended = 1,
                            delta_held = 1,
                            op_id = "readonly-attempt-1",
                        }))
                    end)
                    if ok then
                        set_write_err("unexpected_ok")
                    else
                        set_write_err(`denied:{tostring(err)}`)
                    end
                end)
            end,
        }),
    })
end
"#;

    // 1a. Host policy deny_all fails require("@tracker/repo") with Denied.
    {
        let mut h = Harness::new(GrantPolicy::deny_all());
        let bundle = h.load(make_bundle(
            "@tracker/app",
            &[("main.luau", require_src)],
            &[("@tracker/repo", "0.1..1.0")],
            &["tracker.read", "tracker.write"],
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
                GrantSet::from_iter(["tracker.read", "tracker.write"]),
            )
            .expect("mount");
        h.engine.settle();
        let evs = h.events.take(mount);
        assert!(
            evs.iter().any(
                |e| matches!(e, MountEvent::Failed { fault, .. } if fault.code == FaultCode::Denied)
            ),
            "deny_all policy must deny require(@tracker/repo): {evs:?}"
        );
    }

    // 1b. Policy allows tracker.read, user grants empty -> Denied.
    {
        let policy = GrantPolicy::deny_all().allow("@tracker/app", ["tracker.read"]);
        let mut h = Harness::new(policy);
        let bundle = h.load(make_bundle(
            "@tracker/app",
            &[("main.luau", require_src)],
            &[("@tracker/repo", "0.1..1.0")],
            &["tracker.read"],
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
            "missing user grant must deny require(@tracker/repo): {evs:?}"
        );
    }

    // 1c. Read-only grants allow viewing courses while mark_attendance fails with Denied.
    {
        let policy =
            GrantPolicy::deny_all().allow("@tracker/app", ["tracker.read", "tracker.write"]);
        let mut h = Harness::new(policy);
        let bundle = h.load(make_bundle(
            "@tracker/app",
            &[("main.luau", require_src)],
            &[("@tracker/repo", "0.1..1.0")],
            &["tracker.read", "tracker.write"],
        ));
        let mut client = h.mount_attached(
            &bundle,
            1,
            SessionGen(1),
            GrantSet::from_iter(["tracker.read"]),
            None,
        );
        assert!(
            client.texts().iter().any(|t| t == "loaded:student-a:8:2"),
            "read-only grants must load 8 courses (2 below 75%): {:?}",
            client.texts()
        );
        client.press("TryWrite");
        h.settle_until(&mut client, |c| {
            c.texts().iter().any(|t| t.starts_with("write:denied:"))
        });
        assert_eq!(h.repo_state.total_writes_applied("student-a"), 0);
    }
}

// ---------------------------------------------------------------------------
// 2. Offline refresh preserves authorized cached courses as stale
// ---------------------------------------------------------------------------

#[test]
fn offline_refresh_preserves_cached_courses_as_stale() {
    let src = r#"--!strict
local ui = require("@perigee/std")
local repo = require("@tracker/repo")

return function()
    local session = repo.open_session({ account_id = "student-a" })
    local stream = repo.courses({ session = session })
    local last_reply, set_last_reply = ui.signal("none")

    return ui.View({
        ui.Text({
            text = function(): string
                local snap = stream.value()
                if snap == nil then return "empty" end
                return `state:{snap.status}:gen={snap.query_gen}:count={#snap.courses}:below={snap.below_target}`
            end,
        }),
        ui.Text({
            text = function(): string
                return `reply:{last_reply()}`
            end,
        }),
        ui.Button({
            label = "RefreshOffline",
            on_press = function()
                ui.spawn(function()
                    local res = ui.await(repo.refresh({
                        session = session,
                        simulate_offline = true,
                    }))
                    set_last_reply(`{res.status}:{res.query_gen}`)
                end)
            end,
        }),
        ui.Button({
            label = "RefreshOnline",
            on_press = function()
                ui.spawn(function()
                    local res = ui.await(repo.refresh({
                        session = session,
                        simulate_offline = false,
                    }))
                    set_last_reply(`{res.status}:{res.query_gen}`)
                end)
            end,
        }),
    })
end
"#;

    let policy = GrantPolicy::deny_all().allow("@tracker/app", ["tracker.read"]);
    let mut h = Harness::new(policy);
    let bundle = h.load(make_bundle(
        "@tracker/app",
        &[("main.luau", src)],
        &[("@tracker/repo", "0.1..1.0")],
        &["tracker.read"],
    ));
    let mut client = h.mount_attached(
        &bundle,
        1,
        SessionGen(1),
        GrantSet::from_iter(["tracker.read"]),
        None,
    );
    assert!(
        client
            .texts()
            .iter()
            .any(|t| t == "state:ready:gen=1:count=8:below=2"),
        "initial stream should be ready with 8 courses: {:?}",
        client.texts()
    );

    client.press("RefreshOffline");
    h.settle_until(&mut client, |c| {
        c.texts()
            .iter()
            .any(|t| t == "state:stale:gen=2:count=8:below=2")
            && c.texts().iter().any(|t| t == "reply:offline_cached:2")
    });

    client.press("RefreshOnline");
    h.settle_until(&mut client, |c| {
        c.texts()
            .iter()
            .any(|t| t == "state:ready:gen=3:count=8:below=2")
            && c.texts().iter().any(|t| t == "reply:refreshed:3")
    });
}

// ---------------------------------------------------------------------------
// 3. Confirmed writes, op_id dedup, Catch reset non-replay, and reconcile_write
// ---------------------------------------------------------------------------

#[test]
fn confirmed_write_deduplication_catch_reset_and_reconcile_unknown() {
    let src = r#"--!strict
local ui = require("@perigee/std")
local repo = require("@tracker/repo")

return function()
    local session = repo.open_session({ account_id = "student-a" })
    local stream = repo.courses({ session = session })
    local crash_panel, set_crash_panel = ui.signal(false)
    local log, set_log = ui.signal("init")
    local invalid_err, set_invalid_err = ui.signal("none")

    return ui.View({
        ui.Text({
            text = function(): string
                local snap = stream.value()
                if snap == nil then return "empty" end
                for _, c in snap.courses do
                    if c.id == "cs204" then
                        return `cs204:{c.attended}/{c.held}:{c.percent}%:v{c.version}:gen={snap.query_gen}`
                    end
                end
                return "missing"
            end,
        }),
        ui.Text({ text = function() return `log:{log()}` end }),
        ui.Text({ text = function() return `invalid:{invalid_err()}` end }),
        ui.Catch({
            render = function(): ui.Node
                return ui.View({
                    ui.Text({
                        text = function(): string
                            if crash_panel() then
                                error("synthetic panel crash after write")
                            end
                            return "panel:ok"
                        end,
                    }),
                    ui.Button({
                        label = "WriteOp1",
                        on_press = function()
                            ui.spawn(function()
                                local res = ui.await(repo.mark_attendance({
                                    session = session,
                                    course_id = "cs204",
                                    delta_attended = 1,
                                    delta_held = 1,
                                    op_id = "op-confirm-1",
                                }))
                                set_log(`op1:{res.outcome}:v{res.version}`)
                            end)
                        end,
                    }),
                    ui.Button({
                        label = "CrashPanel",
                        on_press = function()
                            set_crash_panel(true)
                        end,
                    }),
                })
            end,
            fallback = function(fault, reset)
                return ui.View({
                    ui.Text({ text = `panel:caught:{fault.code}` }),
                    ui.Button({
                        label = "ResetPanel",
                        on_press = function()
                            set_crash_panel(false)
                            reset()
                        end,
                    }),
                })
            end,
        }),
        ui.Button({
            label = "WriteUnknownOp2",
            on_press = function()
                ui.spawn(function()
                    local res = ui.await(repo.mark_attendance({
                        session = session,
                        course_id = "cs204",
                        delta_attended = 2,
                        delta_held = 2,
                        op_id = "op-unknown-2",
                        simulate_unknown = true,
                    }))
                    set_log(`op2:{res.outcome}:v{res.version}`)
                end)
            end,
        }),
        ui.Button({
            label = "ReconcileOp2",
            on_press = function()
                ui.spawn(function()
                    local res = ui.await(repo.reconcile_write({
                        session = session,
                        op_id = "op-unknown-2",
                    }))
                    set_log(`reconciled:{res.op_id}:{res.outcome}`)
                end)
            end,
        }),
        ui.Button({
            label = "ReconcileMissing",
            on_press = function()
                ui.spawn(function()
                    local res = ui.await(repo.reconcile_write({
                        session = session,
                        op_id = "op-never-sent",
                    }))
                    set_log(`reconciled:{res.op_id}:{res.outcome}`)
                end)
            end,
        }),
        ui.Button({
            label = "BadDelta",
            on_press = function()
                ui.spawn(function()
                    local ok = pcall(function()
                        return ui.await(repo.mark_attendance({
                            session = session,
                            course_id = "cs204",
                            delta_attended = 2,
                            delta_held = 1,
                            op_id = "op-invalid",
                        }))
                    end)
                    set_invalid_err(if ok then "unexpected_ok" else "rejected")
                end)
            end,
        }),
    })
end
"#;

    let policy = GrantPolicy::deny_all().allow("@tracker/app", ["tracker.read", "tracker.write"]);
    let mut h = Harness::new(policy);
    let bundle = h.load(make_bundle(
        "@tracker/app",
        &[("main.luau", src)],
        &[("@tracker/repo", "0.1..1.0")],
        &["tracker.read", "tracker.write"],
    ));
    let mut client = h.mount_attached(
        &bundle,
        1,
        SessionGen(1),
        GrantSet::from_iter(["tracker.read", "tracker.write"]),
        None,
    );
    assert!(
        client
            .texts()
            .iter()
            .any(|t| t == "cs204:14/20:70%:v1:gen=1")
    );

    // Invalid delta (delta_held < delta_attended) rejected.
    client.press("BadDelta");
    h.settle_until(&mut client, |c| {
        c.texts().iter().any(|t| t == "invalid:rejected")
    });
    assert_eq!(h.repo_state.total_writes_applied("student-a"), 0);

    // First write commits once and updates stream live.
    client.press("WriteOp1");
    h.settle_until(&mut client, |c| {
        c.texts().iter().any(|t| t == "log:op1:confirmed:v2")
            && c.texts().iter().any(|t| t == "cs204:15/21:71%:v2:gen=2")
    });
    assert_eq!(h.repo_state.total_writes_applied("student-a"), 1);

    // Crash panel inside Catch, reset it, and retry the same op_id: NEVER double-applied!
    client.press("CrashPanel");
    h.settle_until(&mut client, |c| {
        c.texts().iter().any(|t| t.starts_with("panel:caught:"))
    });
    client.press("ResetPanel");
    h.settle_until(&mut client, |c| c.texts().iter().any(|t| t == "panel:ok"));
    client.press("WriteOp1");
    h.settle_until(&mut client, |c| {
        c.texts().iter().any(|t| t == "log:op1:confirmed:v2")
    });
    assert_eq!(
        h.repo_state.total_writes_applied("student-a"),
        1,
        "op_id deduplication and Catch reset must never repeat a committed write"
    );
    let cs204 = h
        .repo_state
        .course_state("student-a", "cs204")
        .expect("cs204 exists");
    assert_eq!((cs204.attended, cs204.held, cs204.version), (15, 21, 2));

    // Uncertain write returns unknown; reconcile_write confirms it and pushes updated snapshot.
    client.press("WriteUnknownOp2");
    h.settle_until(&mut client, |c| {
        c.texts().iter().any(|t| t == "log:op2:unknown:v3")
    });
    assert_eq!(h.repo_state.total_writes_applied("student-a"), 2);

    client.press("ReconcileOp2");
    h.settle_until(&mut client, |c| {
        c.texts()
            .iter()
            .any(|t| t == "log:reconciled:op-unknown-2:confirmed")
            && c.texts().iter().any(|t| t == "cs204:17/23:73%:v3:gen=3")
    });

    // Reconciling an operation that was never sent returns not_sent.
    client.press("ReconcileMissing");
    h.settle_until(&mut client, |c| {
        c.texts()
            .iter()
            .any(|t| t == "log:reconciled:op-never-sent:not_sent")
    });
}

// ---------------------------------------------------------------------------
// 4. Account switch & retire_session purges old handles/streams cleanly
// ---------------------------------------------------------------------------

#[test]
fn account_switch_and_retire_session_purges_handles_cleanly() {
    let policy = GrantPolicy::deny_all().allow("@tracker/app", ["tracker.read", "tracker.write"]);
    let mut h = Harness::new(policy);
    let bundle = h.load(load_real_tracker_bundle());
    let grants = GrantSet::from_iter(["tracker.read", "tracker.write"]);

    // Session 1: student-a (8 courses, 2 below 75%).
    let client_a1 = h.mount_attached(
        &bundle,
        1,
        SessionGen(1),
        grants.clone(),
        Some(Value::record([("account", Value::Str("student-a".into()))])),
    );
    assert!(
        client_a1
            .texts()
            .iter()
            .any(|t| t.contains("8 courses · 2 below 75%")),
        "student-a overview expected: {:?}",
        client_a1.texts()
    );
    assert!(
        client_a1.texts().iter().any(|t| t.contains("CS 101")),
        "student-a should see CS 101"
    );
    let snaps_a1 = h.repo_state.for_account("student-a");
    assert_eq!(snaps_a1.len(), 1);
    assert!(!snaps_a1[0].released);
    assert_eq!(snaps_a1[0].live_streams, 1);

    // Retire Session 1 before switching to student-b.
    h.engine
        .handle
        .retire_session(SessionGen(1))
        .expect("retire session 1");
    h.engine.settle();

    let snaps_a1_after = h.repo_state.for_account("student-a");
    assert_eq!(snaps_a1_after.len(), 1);
    assert!(snaps_a1_after[0].released);
    assert_eq!(snaps_a1_after[0].released_count, 1);
    assert_eq!(snaps_a1_after[0].live_streams, 0);

    // Session 2: student-b (6 different courses, 1 below 75%).
    let client_b = h.mount_attached(
        &bundle,
        1,
        SessionGen(2),
        grants.clone(),
        Some(Value::record([("account", Value::Str("student-b".into()))])),
    );
    assert!(
        client_b
            .texts()
            .iter()
            .any(|t| t.contains("6 courses · 1 below 75%")),
        "student-b overview expected: {:?}",
        client_b.texts()
    );
    assert!(
        client_b.texts().iter().any(|t| t.contains("BI 101")),
        "student-b should see BI 101"
    );
    assert!(
        !client_b.texts().iter().any(|t| t.contains("CS 101")),
        "student-a courses must never leak into student-b"
    );

    // Retire Session 2 and sign back into student-a on Session 3.
    h.engine
        .handle
        .retire_session(SessionGen(2))
        .expect("retire session 2");
    h.engine.settle();
    let snaps_b_after = h.repo_state.for_account("student-b");
    assert_eq!(snaps_b_after.len(), 1);
    assert!(snaps_b_after[0].released);
    assert_eq!(snaps_b_after[0].released_count, 1);
    assert_eq!(snaps_b_after[0].live_streams, 0);

    let client_a2 = h.mount_attached(
        &bundle,
        1,
        SessionGen(3),
        grants,
        Some(Value::record([("account", Value::Str("student-a".into()))])),
    );
    assert!(
        client_a2
            .texts()
            .iter()
            .any(|t| t.contains("8 courses · 2 below 75%")),
        "re-signing into student-a must mount cleanly: {:?}",
        client_a2.texts()
    );
    let snaps_a_total = h.repo_state.for_account("student-a");
    assert_eq!(snaps_a_total.len(), 2);
    assert!(snaps_a_total[0].released && snaps_a_total[0].released_count == 1);
    assert!(!snaps_a_total[1].released && snaps_a_total[1].live_streams == 1);
}

// ---------------------------------------------------------------------------
// 5. Mid-session revoke_grant("tracker.read") closes streams & releases handles once
// ---------------------------------------------------------------------------

#[test]
fn mid_session_revoke_read_grant_closes_streams_and_releases_handles_once() {
    let policy = GrantPolicy::deny_all().allow("@tracker/app", ["tracker.read", "tracker.write"]);
    let mut h = Harness::new(policy);
    let bundle = h.load(load_real_tracker_bundle());
    let mut client = h.mount_attached(
        &bundle,
        1,
        SessionGen(1),
        GrantSet::from_iter(["tracker.read", "tracker.write"]),
        None,
    );
    assert!(
        client
            .texts()
            .iter()
            .any(|t| t.contains("8 courses · 2 below 75%"))
    );

    h.engine
        .handle
        .revoke_grant("tracker.read")
        .expect("revoke tracker.read");
    h.engine.settle();

    let snaps = h.repo_state.for_account("student-a");
    assert_eq!(snaps.len(), 1);
    assert!(
        snaps[0].released,
        "session handle must be released on revoke"
    );
    assert_eq!(
        snaps[0].released_count, 1,
        "handle release must run exact-once"
    );
    assert_eq!(
        snaps[0].live_streams, 0,
        "live streams must be closed immediately on revoke"
    );
    assert!(!h.repo_state.grant_changes().is_empty());

    // Revoking again is idempotent and never increments released_count beyond 1.
    h.engine
        .handle
        .revoke_grant("tracker.read")
        .expect("second revoke");
    h.engine.settle();
    let snaps_again = h.repo_state.for_account("student-a");
    assert_eq!(snaps_again[0].released_count, 1);

    // Next interaction/turn detects missing tracker.read and transitions UI to safe fallback.
    client.press("Refresh");
    h.settle_until(&mut client, |c| {
        c.texts()
            .iter()
            .any(|t| t.contains("Attendance access unavailable"))
    });
    assert!(!client.texts().iter().any(|t| t.contains("CS 101")));
}

// ---------------------------------------------------------------------------
// 6. Real samples/tracker/lua headless end-to-end replay
// ---------------------------------------------------------------------------

#[test]
fn real_tracker_pack_headless_end_to_end_replay() {
    let policy = GrantPolicy::deny_all().allow("@tracker/app", ["tracker.read", "tracker.write"]);
    let mut h = Harness::new(policy);
    let bundle = h.load(load_real_tracker_bundle());
    let mut client = h.mount_attached(
        &bundle,
        1,
        SessionGen(1),
        GrantSet::from_iter(["tracker.read", "tracker.write"]),
        None,
    );

    // 1. Verify overview heading, summary, live announcement, and a11y props.
    let records = client.records();
    assert!(
        records.iter().any(|n| {
            matches!(n.props.get(&components::text::TEXT), Some(PropValue::Str(t)) if t == "Course Attendance")
                && matches!(n.props.get(&shared::id::A11Y_ROLE), Some(PropValue::Choice(3)))
        }),
        "Course Attendance heading must carry a11y role=heading"
    );
    assert!(
        records.iter().any(|n| {
            matches!(
                n.props.get(&shared::id::A11Y_LIVE),
                Some(PropValue::Choice(1))
            )
        }),
        "overview status region must carry a11y live=polite"
    );
    assert!(
        client.find_by_a11y_label("Filter courses").is_some(),
        "search TextInput must carry a11y label `Filter courses`"
    );
    assert!(
        client
            .find_by_a11y_label(
                "CS 204 Algorithms & Data Structures, 70% attendance, 14 of 20 classes"
            )
            .is_some(),
        "course row must carry full accessible label"
    );

    // 2. Toggle "Below 75% only" switch -> narrows visible courses to 2 (CS 204, EE 215).
    let switch_node = client
        .find_component(components::switch::NAME)
        .expect("below 75% switch present");
    let mut switch_payload = PropSet::new();
    switch_payload.insert(PropId(1), PropValue::Bool(true));
    client.send_event(&switch_node, components::switch::ON_CHANGE, switch_payload);
    h.settle_until(&mut client, |c| {
        let texts = c.texts();
        texts.iter().any(|t| t.contains("CS 204"))
            && texts.iter().any(|t| t.contains("EE 215"))
            && !texts.iter().any(|t| t.contains("CS 101"))
    });

    // 3. Filter via search TextInput -> narrows to CS 204 only.
    let search_node = client
        .find_by_a11y_label("Filter courses")
        .expect("search input");
    let mut edit_payload = PropSet::new();
    edit_payload.insert(PropId(1), PropValue::Str("Algorithms".into()));
    edit_payload.insert(PropId(2), PropValue::Int(1));
    edit_payload.insert(PropId(3), PropValue::Int(10));
    edit_payload.insert(PropId(4), PropValue::Int(10));
    client.send_event(&search_node, components::text_input::ON_EDIT, edit_payload);
    h.settle_until(&mut client, |c| {
        let texts = c.texts();
        texts.iter().any(|t| t.contains("CS 204")) && !texts.iter().any(|t| t.contains("EE 215"))
    });

    // 4. Tap CS 204 row -> navigate stack to detail screen.
    let row_node = client
        .find_by_a11y_label("CS 204 Algorithms & Data Structures")
        .expect("CS 204 course row");
    client.send_event(&row_node, components::view::ON_PRESS, PropSet::new());
    h.settle_until(&mut client, |c| {
        c.texts()
            .iter()
            .any(|t| t == "CS 204 · Algorithms & Data Structures")
    });

    // 5. Mark attendance (+ Attended) -> updates live stats to 15 of 21 classes (v2) & confirmed.
    client.press("+ Attended");
    h.settle_until(&mut client, |c| {
        c.texts().iter().any(|t| t.contains("15 of 21 classes"))
            && c.texts().iter().any(|t| t.contains("[confirmed]"))
    });
    assert_eq!(h.repo_state.total_writes_applied("student-a"), 1);

    // 6. Open note editor Sheet -> initially can_dismiss == true; editing sets can_dismiss == false.
    client.press("Edit note");
    h.settle_until(&mut client, |c| {
        c.find_component(components::sheet::NAME).is_some_and(|s| {
            matches!(
                s.props.get(&components::sheet::OPEN),
                Some(PropValue::Bool(true))
            ) && matches!(
                s.props.get(&components::sheet::CAN_DISMISS),
                Some(PropValue::Bool(true))
            )
        })
    });

    let note_input = client
        .find_by_a11y_label("Course note")
        .expect("sheet note TextInput");
    let mut note_payload = PropSet::new();
    note_payload.insert(PropId(1), PropValue::Str("Bring graph cheat sheet".into()));
    note_payload.insert(PropId(2), PropValue::Int(2));
    note_payload.insert(PropId(3), PropValue::Int(23));
    note_payload.insert(PropId(4), PropValue::Int(23));
    client.send_event(&note_input, components::text_input::ON_EDIT, note_payload);
    h.settle_until(&mut client, |c| {
        c.find_component(components::sheet::NAME).is_some_and(|s| {
            matches!(
                s.props.get(&components::sheet::CAN_DISMISS),
                Some(PropValue::Bool(false))
            )
        })
    });

    // 7. Blocked dismiss emits warning banner and keeps sheet open.
    let sheet_node = client
        .find_component(components::sheet::NAME)
        .expect("sheet");
    client.send_event(
        &sheet_node,
        components::sheet::ON_BACK_BLOCKED,
        PropSet::new(),
    );
    h.settle_until(&mut client, |c| {
        c.texts().iter().any(|t| t.contains("Unsaved note changes"))
    });

    // 8. Save note closes sheet and persists updated note on detail screen.
    client.press("Save note");
    h.settle_until(&mut client, |c| {
        c.texts()
            .iter()
            .any(|t| t == "Note: Bring graph cheat sheet")
            && c.find_component(components::sheet::NAME).is_some_and(|s| {
                matches!(
                    s.props.get(&components::sheet::OPEN),
                    Some(PropValue::Bool(false))
                )
            })
    });

    // 9. Switch to Account tab via Tabs.on_select and verify grant status.
    let tabs_node = client.find_component(components::tabs::NAME).expect("tabs");
    let mut tab_payload = PropSet::new();
    tab_payload.insert(PropId(1), PropValue::Str("Account".into()));
    client.send_event(&tabs_node, components::tabs::ON_SELECT, tab_payload);
    h.settle_until(&mut client, |c| {
        c.texts().iter().any(|t| t == "Active account: student-a")
            && c.texts().iter().any(|t| t == "tracker.read: granted")
            && c.texts().iter().any(|t| t == "tracker.write: granted")
    });
}

// ---------------------------------------------------------------------------
// 7. Write identity survives A -> B -> A remount & duplicate op_id checks payload
// ---------------------------------------------------------------------------

#[test]
fn write_identity_survives_remount_and_rejects_mismatched_payload_reuse() {
    let policy = GrantPolicy::deny_all().allow("@tracker/app", ["tracker.read", "tracker.write"]);
    let mut h = Harness::new(policy);
    let real_bundle = h.load(load_real_tracker_bundle());
    let grants = GrantSet::from_iter(["tracker.read", "tracker.write"]);

    // Mount student-a (Session 1), open CS 204, and record + Attended.
    let mut client_a1 = h.mount_attached(
        &real_bundle,
        1,
        SessionGen(1),
        grants.clone(),
        Some(Value::record([("account", Value::Str("student-a".into()))])),
    );
    let row_a1 = client_a1
        .find_by_a11y_label("CS 204 Algorithms & Data Structures")
        .expect("CS 204 row");
    client_a1.send_event(&row_a1, components::view::ON_PRESS, PropSet::new());
    h.settle_until(&mut client_a1, |c| {
        c.texts()
            .iter()
            .any(|t| t == "CS 204 · Algorithms & Data Structures")
    });
    client_a1.press("+ Attended");
    h.settle_until(&mut client_a1, |c| {
        c.texts().iter().any(|t| t.contains("15 of 21 classes"))
            && c.texts().iter().any(|t| t.contains("[confirmed]"))
    });
    assert_eq!(h.repo_state.total_writes_applied("student-a"), 1);

    // Switch A -> B -> A via session retirement and fresh mounts.
    h.engine
        .handle
        .retire_session(SessionGen(1))
        .expect("retire session 1");
    h.engine.settle();

    let client_b = h.mount_attached(
        &real_bundle,
        1,
        SessionGen(2),
        grants.clone(),
        Some(Value::record([("account", Value::Str("student-b".into()))])),
    );
    assert!(client_b.texts().iter().any(|t| t.contains("BI 101")));

    h.engine
        .handle
        .retire_session(SessionGen(2))
        .expect("retire session 2");
    h.engine.settle();

    let mut client_a2 = h.mount_attached(
        &real_bundle,
        1,
        SessionGen(3),
        grants.clone(),
        Some(Value::record([("account", Value::Str("student-a".into()))])),
    );
    let row_a2 = client_a2
        .find_by_a11y_label("CS 204 Algorithms & Data Structures")
        .expect("CS 204 row after remount");
    client_a2.send_event(&row_a2, components::view::ON_PRESS, PropSet::new());
    h.settle_until(&mut client_a2, |c| {
        c.texts()
            .iter()
            .any(|t| t == "CS 204 · Algorithms & Data Structures")
    });

    // Record + Missed on the same course after remount: MUST be a distinct second write!
    client_a2.press("+ Missed");
    h.settle_until(&mut client_a2, |c| {
        c.texts().iter().any(|t| t.contains("15 of 22 classes"))
            && c.texts().iter().any(|t| t.contains("[confirmed]"))
    });
    assert_eq!(
        h.repo_state.total_writes_applied("student-a"),
        2,
        "remounting A -> B -> A must produce distinct write IDs"
    );
    let cs204 = h
        .repo_state
        .course_state("student-a", "cs204")
        .expect("cs204");
    assert_eq!((cs204.attended, cs204.held, cs204.version), (15, 22, 3));

    // Direct repository check: reusing an op_id with a different payload must be rejected,
    // while retrying with the exact same payload remains idempotent.
    let conflict_src = r#"--!strict
local ui = require("@perigee/std")
local repo = require("@tracker/repo")

return function()
    local session = repo.open_session({ account_id = "student-a" })
    local status, set_status = ui.signal("idle")

    return ui.View({
        ui.Text({ text = status }),
        ui.Button({
            label = "RunConflictCheck",
            on_press = function()
                ui.spawn(function()
                    local first = ui.await(repo.mark_attendance({
                        session = session,
                        course_id = "cs101",
                        delta_attended = 1,
                        delta_held = 1,
                        op_id = "dup-op-1",
                    }))
                    local retry = ui.await(repo.mark_attendance({
                        session = session,
                        course_id = "cs101",
                        delta_attended = 1,
                        delta_held = 1,
                        op_id = "dup-op-1",
                    }))
                    local diff_delta_ok, diff_delta_err = pcall(function()
                        return ui.await(repo.mark_attendance({
                            session = session,
                            course_id = "cs101",
                            delta_attended = 0,
                            delta_held = 1,
                            op_id = "dup-op-1",
                        }))
                    end)
                    local diff_course_ok = pcall(function()
                        return ui.await(repo.mark_attendance({
                            session = session,
                            course_id = "cs204",
                            delta_attended = 1,
                            delta_held = 1,
                            op_id = "dup-op-1",
                        }))
                    end)
                    local diff_note_ok = pcall(function()
                        return ui.await(repo.mark_attendance({
                            session = session,
                            course_id = "cs101",
                            delta_attended = 1,
                            delta_held = 1,
                            note = "altered note",
                            op_id = "dup-op-1",
                        }))
                    end)
                    local code = if type(diff_delta_err) == "table" and type((diff_delta_err :: any).code) == "string"
                        then (diff_delta_err :: any).code
                        else "unknown"
                    set_status(`done:{first.outcome}:{retry.outcome}:{tostring(diff_delta_ok)}:{code}:{tostring(diff_course_ok)}:{tostring(diff_note_ok)}`)
                end)
            end,
        }),
    })
end
"#;
    let conflict_bundle = h.load(make_bundle(
        "@tracker/app",
        &[("main.luau", conflict_src)],
        &[("@tracker/repo", "0.1..1.0")],
        &["tracker.read", "tracker.write"],
    ));
    let mut client_c = h.mount_attached(&conflict_bundle, 2, SessionGen(4), grants, None);
    client_c.press("RunConflictCheck");
    h.settle_until(&mut client_c, |c| {
        c.texts().iter().any(|t| t.starts_with("done:"))
    });
    assert!(
        client_c
            .texts()
            .iter()
            .any(|t| t == "done:confirmed:confirmed:false:invalid_argument:false:false"),
        "duplicate op_id with mismatched payload must fail with invalid_argument: {:?}",
        client_c.texts()
    );
    assert_eq!(h.repo_state.total_writes_applied("student-a"), 3);
}

// ---------------------------------------------------------------------------
// 8. Read revocation with note sheet visible closes sheet and clears draft
// ---------------------------------------------------------------------------

#[test]
fn read_grant_revocation_closes_open_note_sheet_and_clears_draft() {
    let policy = GrantPolicy::deny_all().allow("@tracker/app", ["tracker.read", "tracker.write"]);
    let mut h = Harness::new(policy);
    let bundle = h.load(load_real_tracker_bundle());
    let mut client = h.mount_attached(
        &bundle,
        1,
        SessionGen(1),
        GrantSet::from_iter(["tracker.read", "tracker.write"]),
        None,
    );

    // Navigate to CS 204 detail and open the note editor Sheet.
    let row = client
        .find_by_a11y_label("CS 204 Algorithms & Data Structures")
        .expect("CS 204 row");
    client.send_event(&row, components::view::ON_PRESS, PropSet::new());
    h.settle_until(&mut client, |c| {
        c.texts()
            .iter()
            .any(|t| t == "CS 204 · Algorithms & Data Structures")
    });

    client.press("Edit note");
    h.settle_until(&mut client, |c| {
        c.find_component(components::sheet::NAME).is_some_and(|s| {
            matches!(
                s.props.get(&components::sheet::OPEN),
                Some(PropValue::Bool(true))
            )
        })
    });

    // Type an unsaved draft note so can_dismiss becomes false.
    let note_input = client
        .find_by_a11y_label("Course note")
        .expect("sheet note TextInput");
    let mut note_payload = PropSet::new();
    note_payload.insert(
        PropId(1),
        PropValue::Str("Private unsaved note draft".into()),
    );
    note_payload.insert(PropId(2), PropValue::Int(2));
    note_payload.insert(PropId(3), PropValue::Int(26));
    note_payload.insert(PropId(4), PropValue::Int(26));
    client.send_event(&note_input, components::text_input::ON_EDIT, note_payload);
    h.settle_until(&mut client, |c| {
        c.find_component(components::sheet::NAME).is_some_and(|s| {
            matches!(
                s.props.get(&components::sheet::CAN_DISMISS),
                Some(PropValue::Bool(false))
            )
        }) && c.find_by_a11y_label("Course note").is_some_and(|n| {
            matches!(
                n.props.get(&components::text_input::VALUE),
                Some(PropValue::Str(v)) if v == "Private unsaved note draft"
            )
        })
    });

    // Revoke tracker.read while the sheet is visible and notify the surface via grant_rev input
    // (the same sequence TrackerHostController performs on grant revocation).
    let mount = MountId {
        surface: client.target.surface,
        mount_gen: client.target.mount_gen,
    };
    h.engine
        .handle
        .revoke_grant("tracker.read")
        .expect("revoke tracker.read");
    h.engine
        .handle
        .update_input(
            mount,
            Value::record([
                ("account", Value::Str("student-a".into())),
                ("grant_rev", Value::Number(1.0)),
            ]),
        )
        .expect("update_input grant_rev");
    h.settle_until(&mut client, |c| {
        c.find_component(components::sheet::NAME).is_some_and(|s| {
            matches!(
                s.props.get(&components::sheet::OPEN),
                Some(PropValue::Bool(false))
            ) && matches!(
                s.props.get(&components::sheet::CAN_DISMISS),
                Some(PropValue::Bool(true))
            )
        }) && c.find_by_a11y_label("Course note").is_some_and(|n| {
            matches!(
                n.props.get(&components::text_input::VALUE),
                Some(PropValue::Str(v)) if v.is_empty()
            )
        }) && c
            .texts()
            .iter()
            .any(|t| t.contains("Attendance access unavailable"))
    });
    assert!(
        !client
            .texts()
            .iter()
            .any(|t| t.contains("Private unsaved note draft") || t.contains("CS 204")),
        "revoked course data and note draft must not remain visible: {:?}",
        client.texts()
    );
}

// ---------------------------------------------------------------------------
// 9. Stack mounts multiple Screen children for system and predictive Back
// ---------------------------------------------------------------------------

#[test]
fn stack_mounts_multiple_screens_for_system_and_predictive_back() {
    let policy = GrantPolicy::deny_all().allow("@tracker/app", ["tracker.read", "tracker.write"]);
    let mut h = Harness::new(policy);
    let bundle = h.load(load_real_tracker_bundle());
    let mut client = h.mount_attached(
        &bundle,
        1,
        SessionGen(1),
        GrantSet::from_iter(["tracker.read", "tracker.write"]),
        None,
    );

    let screen_kind = client.kind_id(components::screen::NAME);
    let stack_children = |c: &Client| -> (NodeRecord, Vec<NodeRecord>) {
        let stack = c
            .find_component(components::stack::NAME)
            .expect("stack present");
        let screens: Vec<NodeRecord> = c
            .records()
            .into_iter()
            .filter(|n| n.parent == Some(stack.id) && n.kind == screen_kind)
            .collect();
        (stack, screens)
    };

    // Initially on overview: Stack has 1 Screen child.
    let (stack_init, screens_init) = stack_children(&client);
    assert_eq!(screens_init.len(), 1, "initial stack should have 1 screen");
    assert_eq!(
        stack_init.props.get(&components::stack::ACTIVE_ID),
        screens_init[0].props.get(&components::screen::ROUTE_ID)
    );

    // Open CS 204 detail: Stack MUST mount both overview and detail screens (2 children)
    // so Compose/View/UIKit enable system Back and predictive Back!
    let row = client
        .find_by_a11y_label("CS 204 Algorithms & Data Structures")
        .expect("CS 204 row");
    client.send_event(&row, components::view::ON_PRESS, PropSet::new());
    h.settle_until(&mut client, |c| {
        let (_, screens) = stack_children(c);
        screens.len() == 2
            && c.texts()
                .iter()
                .any(|t| t == "CS 204 · Algorithms & Data Structures")
    });

    let (stack_detail, screens_detail) = stack_children(&client);
    assert_eq!(screens_detail.len(), 2);
    assert_eq!(
        stack_detail.props.get(&components::stack::ACTIVE_ID),
        screens_detail[1].props.get(&components::screen::ROUTE_ID),
        "active_id must match the top detail screen route_id"
    );
    assert!(matches!(
        stack_detail.props.get(&components::stack::CAN_DISMISS),
        Some(PropValue::Bool(true))
    ));
    for screen in &screens_detail {
        assert_eq!(
            (screen.rect.w, screen.rect.h),
            (stack_detail.rect.w, stack_detail.rect.h),
            "mounted stack screens must fill full Stack bounds, not split height"
        );
    }

    // Cancelled predictive Back gesture: begin(1) -> pending_token=1 -> cancel(1) -> stays on detail.
    let mut begin_cancel = PropSet::new();
    begin_cancel.insert(PropId(1), PropValue::Int(1));
    begin_cancel.insert(PropId(2), PropValue::Choice(0)); // begin
    client.send_event(
        &stack_detail,
        components::stack::ON_TRANSITION,
        begin_cancel,
    );
    h.settle_until(&mut client, |c| {
        let (stack, screens) = stack_children(c);
        screens.len() == 2
            && matches!(
                stack.props.get(&components::stack::PENDING_TOKEN),
                Some(PropValue::Int(1))
            )
    });

    let (stack_pending, _) = stack_children(&client);
    let mut cancel_payload = PropSet::new();
    cancel_payload.insert(PropId(1), PropValue::Int(1));
    cancel_payload.insert(PropId(2), PropValue::Choice(2)); // cancel
    client.send_event(
        &stack_pending,
        components::stack::ON_TRANSITION,
        cancel_payload,
    );
    h.settle_until(&mut client, |c| {
        let (stack, screens) = stack_children(c);
        screens.len() == 2
            && matches!(
                stack.props.get(&components::stack::PENDING_TOKEN),
                Some(PropValue::Int(0))
            )
            && c.texts()
                .iter()
                .any(|t| t == "CS 204 · Algorithms & Data Structures")
    });

    // Committed system Back gesture: begin(2) -> commit(2) -> pops back to overview (1 child).
    let (stack_before_commit, _) = stack_children(&client);
    let mut begin_commit = PropSet::new();
    begin_commit.insert(PropId(1), PropValue::Int(2));
    begin_commit.insert(PropId(2), PropValue::Choice(0)); // begin
    client.send_event(
        &stack_before_commit,
        components::stack::ON_TRANSITION,
        begin_commit,
    );
    h.settle_until(&mut client, |c| {
        let (stack, _) = stack_children(c);
        matches!(
            stack.props.get(&components::stack::PENDING_TOKEN),
            Some(PropValue::Int(2))
        )
    });

    let (stack_committing, _) = stack_children(&client);
    let mut commit_payload = PropSet::new();
    commit_payload.insert(PropId(1), PropValue::Int(2));
    commit_payload.insert(PropId(2), PropValue::Choice(1)); // commit
    client.send_event(
        &stack_committing,
        components::stack::ON_TRANSITION,
        commit_payload,
    );
    h.settle_until(&mut client, |c| {
        let (stack, screens) = stack_children(c);
        screens.len() == 1
            && stack.props.get(&components::stack::ACTIVE_ID)
                == screens[0].props.get(&components::screen::ROUTE_ID)
            && matches!(
                stack.props.get(&components::stack::PENDING_TOKEN),
                Some(PropValue::Int(0))
            )
    });
    assert!(
        client.find_button("+ Attended").is_none() && client.find_button("Back").is_none(),
        "detail screen must unmount after Back commit"
    );
}

// ---------------------------------------------------------------------------
// 10. Bounded storage evicts settled records without losing pending reconciliation
// ---------------------------------------------------------------------------

#[test]
fn bounded_storage_evicts_settled_records_without_losing_pending_reconciliation() {
    let src = r#"--!strict
local ui = require("@perigee/std")
local repo = require("@tracker/repo")

return function()
    local session = repo.open_session({ account_id = "student-a" })
    local status, set_status = ui.signal("idle")

    return ui.View({
        ui.Text({ text = status }),
        ui.Button({
            label = "FloodWrites",
            on_press = function()
                ui.spawn(function()
                    local pending = ui.await(repo.mark_attendance({
                        session = session,
                        course_id = "cs101",
                        delta_attended = 1,
                        delta_held = 1,
                        op_id = "op-pending-keep",
                        simulate_unknown = true,
                    }))
                    for i = 1, 100 do
                        ui.await(repo.mark_attendance({
                            session = session,
                            course_id = "cs101",
                            delta_attended = 0,
                            delta_held = 1,
                            op_id = `op-settled-{i}`,
                        }))
                    end
                    local old_settled = ui.await(repo.reconcile_write({
                        session = session,
                        op_id = "op-settled-1",
                    }))
                    local recent_settled = ui.await(repo.reconcile_write({
                        session = session,
                        op_id = "op-settled-100",
                    }))
                    local kept_pending = ui.await(repo.reconcile_write({
                        session = session,
                        op_id = "op-pending-keep",
                    }))
                    set_status(`done:{pending.outcome}:{old_settled.outcome}:{recent_settled.outcome}:{kept_pending.outcome}`)
                end)
            end,
        }),
    })
end
"#;

    let policy = GrantPolicy::deny_all().allow("@tracker/app", ["tracker.read", "tracker.write"]);
    let mut h = Harness::new(policy);
    let bundle = h.load(make_bundle(
        "@tracker/app",
        &[("main.luau", src)],
        &[("@tracker/repo", "0.1..1.0")],
        &["tracker.read", "tracker.write"],
    ));
    let grants = GrantSet::from_iter(["tracker.read", "tracker.write"]);
    let mut client = h.mount_attached(&bundle, 1, SessionGen(1), grants.clone(), None);

    client.press("FloodWrites");
    h.settle_until(&mut client, |c| {
        c.texts().iter().any(|t| t.starts_with("done:"))
    });
    assert!(
        client
            .texts()
            .iter()
            .any(|t| t == "done:unknown:not_sent:confirmed:confirmed"),
        "oldest settled write must evict while pending reconciliation survives: {:?}",
        client.texts()
    );

    assert!(
        h.repo_state.retained_write_count("student-a") <= MAX_RETAINED_WRITES_PER_ACCOUNT,
        "retained writes must be bounded, got {}",
        h.repo_state.retained_write_count("student-a")
    );
    assert_eq!(
        h.repo_state.pending_reconciliation_count("student-a"),
        0,
        "reconciling pending write clears pending flag"
    );

    // Churn sessions and grant changes to verify bounded history retention.
    let churn_src = r#"--!strict
local ui = require("@perigee/std")
local repo = require("@tracker/repo")
return function()
    local s = repo.open_session({ account_id = "student-a" })
    ui.on_cleanup(function()
        pcall(function() repo.close_session({ session = s }) end)
    end)
    return ui.View({ ui.Text({ text = "ok" }) })
end
"#;
    let churn_bundle = h.load(make_bundle(
        "@tracker/app",
        &[("main.luau", churn_src)],
        &[("@tracker/repo", "0.1..1.0")],
        &["tracker.read", "tracker.write"],
    ));
    for i in 2..=90u64 {
        let _ = h.mount_attached(&churn_bundle, 2, SessionGen(i), grants.clone(), None);
        h.engine
            .handle
            .set_surface_grants(SurfaceId(2), GrantSet::from_iter(["tracker.read"]))
            .expect("set surface grants");
        h.engine
            .handle
            .set_surface_grants(SurfaceId(2), grants.clone())
            .expect("restore surface grants");
        h.engine
            .handle
            .retire_session(SessionGen(i))
            .expect("retire churn session");
        h.engine.settle();
    }
    assert!(
        h.repo_state.retained_session_count() <= MAX_RETAINED_RELEASED_SESSIONS + 1,
        "released sessions must be bounded (1 live + cap), got {}",
        h.repo_state.retained_session_count()
    );
    assert!(
        h.repo_state.session_snapshots().len() <= MAX_RETAINED_RELEASED_SESSIONS + 1,
        "session snapshots must be bounded, got {}",
        h.repo_state.session_snapshots().len()
    );
    assert!(
        h.repo_state.grant_changes().len() <= MAX_RETAINED_GRANT_CHANGES,
        "grant change history must be bounded, got {}",
        h.repo_state.grant_changes().len()
    );
    assert!(
        h.repo_state.session_changes().len() <= MAX_RETAINED_SESSION_CHANGES,
        "session change history must be bounded, got {}",
        h.repo_state.session_changes().len()
    );
}

// ---------------------------------------------------------------------------
// 11. Uncertain post-dispatch failure requires reconciliation before next write
// ---------------------------------------------------------------------------

#[test]
fn uncertain_post_dispatch_failure_requires_reconciliation_before_second_write() {
    let policy = GrantPolicy::deny_all().allow("@tracker/app", ["tracker.read", "tracker.write"]);
    let mut h = Harness::new(policy);
    let bundle = h.load(load_real_tracker_bundle());
    let mut client = h.mount_attached(
        &bundle,
        1,
        SessionGen(1),
        GrantSet::from_iter(["tracker.read", "tracker.write"]),
        None,
    );

    // Navigate to CS 204 detail screen.
    let row = client
        .find_by_a11y_label("CS 204 Algorithms & Data Structures")
        .expect("CS 204 row");
    client.send_event(&row, components::view::ON_PRESS, PropSet::new());
    h.settle_until(&mut client, |c| {
        c.texts()
            .iter()
            .any(|t| t == "CS 204 · Algorithms & Data Structures")
    });

    // Case A: Write commits in the repository, then fails post-dispatch with Unavailable.
    h.repo_state
        .fail_next_write_after_commit(ModuleFault::unavailable(
            "transport interrupted after commit",
        ));
    client.press("+ Attended");
    h.settle_until(&mut client, |c| {
        c.texts().iter().any(|t| t.contains("[unknown]")) && c.find_button("Check status").is_some()
    });
    assert!(
        !client.texts().iter().any(|t| t.contains("[rejected]")),
        "post-dispatch failure must map to unknown, not rejected: {:?}",
        client.texts()
    );
    assert_eq!(h.repo_state.total_writes_applied("student-a"), 1);
    assert_eq!(h.repo_state.pending_reconciliation_count("student-a"), 1);

    // All write triggers must be disabled until reconciled.
    for label in ["+ Attended", "+ Missed", "Edit note"] {
        let btn = client
            .find_button(label)
            .unwrap_or_else(|| panic!("missing button `{label}`"));
        assert!(
            matches!(
                btn.props.get(&components::button::DISABLED),
                Some(PropValue::Bool(true))
            ),
            "button `{label}` must be disabled while an uncertain write awaits reconciliation"
        );
    }

    // Even if a press event arrives for + Missed while uncertain, it must NOT start a second write.
    client.press("+ Missed");
    h.engine.settle();
    client.publish();
    h.engine.settle();
    assert_eq!(
        h.repo_state.total_writes_applied("student-a"),
        1,
        "second write must be blocked until original operation is reconciled"
    );
    assert!(client.texts().iter().any(|t| t.contains("[unknown]")));

    // Reconcile the original operation -> confirms v2 and re-enables writes.
    client.press("Check status");
    h.settle_until(&mut client, |c| {
        c.texts().iter().any(|t| t.contains("[confirmed]"))
            && c.texts().iter().any(|t| t.contains("15 of 21 classes"))
            && c.find_button("+ Missed").is_some_and(|b| {
                !matches!(
                    b.props.get(&components::button::DISABLED),
                    Some(PropValue::Bool(true))
                )
            })
    });
    assert_eq!(h.repo_state.pending_reconciliation_count("student-a"), 0);

    // Now a second write (+ Missed) succeeds cleanly.
    client.press("+ Missed");
    h.settle_until(&mut client, |c| {
        c.texts().iter().any(|t| t.contains("15 of 22 classes"))
            && c.texts().iter().any(|t| t.contains("[confirmed]"))
    });
    assert_eq!(h.repo_state.total_writes_applied("student-a"), 2);

    // Case B: Post-dispatch deadline BEFORE commit -> maps to unknown, reconciles as not_sent,
    // then unblocks subsequent writes.
    h.repo_state
        .fail_next_write_before_commit(ModuleFault::deadline("write timed out before commit"));
    client.press("+ Attended");
    h.settle_until(&mut client, |c| {
        c.texts().iter().any(|t| t.contains("[unknown]")) && c.find_button("Check status").is_some()
    });
    assert_eq!(h.repo_state.total_writes_applied("student-a"), 2);

    client.press("Check status");
    h.settle_until(&mut client, |c| {
        c.texts().iter().any(|t| t.contains("[not_sent]"))
            && c.find_button("+ Attended").is_some_and(|b| {
                !matches!(
                    b.props.get(&components::button::DISABLED),
                    Some(PropValue::Bool(true))
                )
            })
    });

    client.press("+ Attended");
    h.settle_until(&mut client, |c| {
        c.texts().iter().any(|t| t.contains("16 of 23 classes"))
            && c.texts().iter().any(|t| t.contains("[confirmed]"))
    });
    assert_eq!(h.repo_state.total_writes_applied("student-a"), 3);
}

// ---------------------------------------------------------------------------
// 12. Pending reconciliation cap rejects unreconciled floods and recovers
// ---------------------------------------------------------------------------

#[test]
fn pending_reconciliation_cap_bounds_unreconciled_writes() {
    let cap = MAX_RETAINED_WRITES_PER_ACCOUNT;
    let src = format!(
        r#"--!strict
local ui = require("@perigee/std")
local repo = require("@tracker/repo")

return function()
    local session = repo.open_session({{ account_id = "student-a" }})
    local status, set_status = ui.signal("idle")

    return ui.View({{
        ui.Text({{ text = status }}),
        ui.Button({{
            label = "FillPending",
            on_press = function()
                ui.spawn(function()
                    for i = 1, {cap} do
                        ui.await(repo.mark_attendance({{
                            session = session,
                            course_id = "cs101",
                            delta_attended = 0,
                            delta_held = 1,
                            op_id = `pending-{{i}}`,
                            simulate_unknown = true,
                        }}))
                    end
                    local overflow_ok, overflow_err = pcall(function()
                        return ui.await(repo.mark_attendance({{
                            session = session,
                            course_id = "cs101",
                            delta_attended = 0,
                            delta_held = 1,
                            op_id = "pending-overflow",
                        }}))
                    end)
                    local code = if type(overflow_err) == "table" and type((overflow_err :: any).code) == "string"
                        then (overflow_err :: any).code
                        else "none"
                    local rec = ui.await(repo.reconcile_write({{
                        session = session,
                        op_id = "pending-1",
                    }}))
                    local after = ui.await(repo.mark_attendance({{
                        session = session,
                        course_id = "cs101",
                        delta_attended = 0,
                        delta_held = 1,
                        op_id = "after-reconcile",
                    }}))
                    set_status(`done:{{tostring(overflow_ok)}}:{{code}}:{{rec.outcome}}:{{after.outcome}}`)
                end)
            end,
        }}),
    }})
end
"#
    );

    let policy = GrantPolicy::deny_all().allow("@tracker/app", ["tracker.read", "tracker.write"]);
    let mut h = Harness::new(policy);
    let bundle = h.load(make_bundle(
        "@tracker/app",
        &[("main.luau", &src)],
        &[("@tracker/repo", "0.1..1.0")],
        &["tracker.read", "tracker.write"],
    ));
    let mut client = h.mount_attached(
        &bundle,
        1,
        SessionGen(1),
        GrantSet::from_iter(["tracker.read", "tracker.write"]),
        None,
    );

    client.press("FillPending");
    h.settle_until(&mut client, |c| {
        c.texts().iter().any(|t| t.starts_with("done:"))
    });
    assert!(
        client
            .texts()
            .iter()
            .any(|t| t == "done:false:limit:confirmed:confirmed"),
        "unreconciled flood must reject with limit and recover once reconciled: {:?}",
        client.texts()
    );
    assert_eq!(
        h.repo_state.retained_write_count("student-a"),
        MAX_RETAINED_WRITES_PER_ACCOUNT
    );
}
