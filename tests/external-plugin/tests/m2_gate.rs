//! End-to-end M2 gate suite run from outside the workspace against the public SDK,
//! external `@example/island-box` island component, live design-system replacement,
//! debug hot reload, typed Todo 10k virtualized list + IME + navigation fixture, and
//! debug-only inspection.
//!
//! Zero `thread::sleep`, `Instant::now`, or `SystemTime::now`.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use example_chip::{
    Chips, FakeService, PlayerPlugin, SubmitBehavior, WorkPlugin, components as chip_components,
};
use perigee_builtins::{Components, components};
use perigee_core::{
    Admission, BatchSink, EngineBuilder, EngineConfig, EngineHandle, InspectError, Limits, Manual,
    MountEvent, MountId, MountKind, MountRequest, Observer as MountObserver, Refused, ReloadError,
    ReloadState, Renderer, SelectDesignError, SinkError,
};
use perigee_luau::LuauFactory;
use perigee_pack::{BundleSnapshot, PackSource, bundle};
use perigee_sdk::{
    BundleProvider, BundleRequest, GrantSet, Plugin, PluginError, ProviderError, Registrar,
    RegistryError, SDK_VERSION,
};
use perigee_test::{FakeMeasurer, ManualClock, Mirror};
use perigee_types::env::{ControlMetrics, Metrics};
use perigee_types::error::{FaultCode, Phase};
use perigee_types::pack::{Candidate, PackKind, PackManifest};
use perigee_types::schema::{ComponentSpec, Kind, Name, Platform, PropSet, ProviderSpec};
use perigee_types::text::{MeasureError, TextMetrics, TextPort, TextRequest};
use perigee_types::wire::{
    Ack, Control, ControlKind, EnvUpdate, Event, IslandReport, NodeRecord, Target, ToEngine,
    ToRenderer,
};
use perigee_types::{
    AttachmentId, Env, EnvRev, EventId, MeasureRev, PropValue, Rev, SurfaceId, Value, Version,
    VersionRange,
};

const TODO_LUAU: &str = include_str!("../../extension-host/todo/todo.luau");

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

#[derive(Default)]
struct RecordingTextPort {
    inner: FakeMeasurer,
    requests: Mutex<Vec<TextRequest>>,
}

impl RecordingTextPort {
    fn take_selections(&self) -> Vec<u64> {
        lock(&self.requests)
            .drain(..)
            .map(|req| req.content.key.selection)
            .collect()
    }
}

impl TextPort for RecordingTextPort {
    fn measure(&self, request: &TextRequest) -> Result<TextMetrics, MeasureError> {
        lock(&self.requests).push(request.clone());
        self.inner.measure(request)
    }
}

fn provider_for(spec: &ComponentSpec, design: &str, suffix: &str) -> ProviderSpec {
    ProviderSpec {
        id: format!("{}.{suffix}", spec.name).into(),
        design: design.to_owned().into(),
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
    }
}

fn default_renderer(include_external: bool) -> Renderer {
    let mut specs = components::components();
    if include_external {
        specs.extend(chip_components::components());
    }
    Renderer {
        controls: specs
            .iter()
            .map(|spec| provider_for(spec, "@test/design-a", "a"))
            .collect(),
        design: Some("@test/design-a".into()),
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
    required_modules: &[&str],
    api_range: &str,
) -> Candidate {
    let range = |text: &str| text.parse().expect("valid version range");
    let manifest = PackManifest {
        id: id.to_owned(),
        version: Version::new(1, 0),
        kind: PackKind::Code,
        entry: Some("main.luau".to_owned()),
        api: range(api_range),
        sdk: range("0.1..1.0"),
        std: range("0.1..1.0"),
        components: BTreeMap::new(),
        platform_components: Default::default(),
        optional_components: Default::default(),
        modules: required_modules
            .iter()
            .map(|name| ((*name).to_owned(), range("1.0..2.0")))
            .collect(),
        optional: BTreeMap::new(),
        grants: if required_modules.contains(&"@example/work") {
            vec!["session".to_owned()]
        } else {
            vec![]
        },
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
    mount: MountId,
    target: Target,
    mirror: Mirror,
    rev: Rev,
    env_rev: EnvRev,
    sink: Arc<Sink>,
    seq: u64,
    snapshots_seen: usize,
    batches_seen: usize,
}

impl Client {
    fn new(handle: EngineHandle, sink: Arc<Sink>, mount: MountId) -> Self {
        Self {
            handle,
            mount,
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
            snapshots_seen: 0,
            batches_seen: 0,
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

    fn find_text(&self, exact: &str) -> Option<NodeRecord> {
        self.records().into_iter().find(|node| {
            matches!(
                node.props.get(&components::text::TEXT),
                Some(PropValue::Str(text)) if text == exact
            )
        })
    }

    fn find_island(&self) -> Option<NodeRecord> {
        self.records().into_iter().find(|node| {
            node.props.contains_key(&chip_components::island_box::TEXT)
                && node.measure_rev.is_some()
        })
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

    fn try_send_island_report(
        &self,
        node: perigee_types::NodeId,
        env_rev: EnvRev,
        measure_rev: MeasureRev,
        seq: u64,
        width_px: i32,
        height_px: i32,
    ) -> Result<(), Refused> {
        self.handle.send(ToEngine::IslandReport(IslandReport {
            target: self.target,
            node,
            env_rev,
            measure_rev,
            seq,
            width_px,
            height_px,
        }))
    }

    fn send_island_report(
        &self,
        node: perigee_types::NodeId,
        env_rev: EnvRev,
        measure_rev: MeasureRev,
        seq: u64,
        width_px: i32,
        height_px: i32,
    ) {
        self.try_send_island_report(node, env_rev, measure_rev, seq, width_px, height_px)
            .expect("island report");
    }
}

fn show(
    engine: &mut Manual,
    sink: &Arc<Sink>,
    bundle: &Arc<BundleSnapshot>,
    surface: u32,
    input: Option<Value>,
) -> Client {
    let mount = engine
        .handle
        .mount_with_grants(
            MountRequest {
                surface: SurfaceId(surface),
                kind: MountKind::Ui,
                bundle: bundle.clone(),
                env: default_env(),
                input,
            },
            GrantSet::from_iter(["session"]),
        )
        .expect("mount");
    let mut client = Client::new(engine.handle.clone(), sink.clone(), mount);
    client.attach(default_env());
    engine.settle();
    client.publish();
    engine.settle();
    client
}

// ---------------------------------------------------------------------------
// 1. External Island Component: async sizing, paint-only stability,
//    stale/invalid rejection, and oscillation retry bound
// ---------------------------------------------------------------------------

#[test]
fn m2_external_island_async_sizing_and_oscillation_bound() {
    let clock = Arc::new(ManualClock::new());
    let sink = Arc::new(Sink::default());
    let events = Arc::new(MountEvents::default());
    let offer = Offer::default();

    let mut engine = EngineBuilder::new(EngineConfig {
        admission: Admission::new(Limits::default()).expect("limits"),
        platform: Platform::Android,
        renderer: Some(default_renderer(true)),
        debug: true,
    })
    .vm_factory(LuauFactory::new())
    .plugin(Components)
    .plugin(Chips)
    .plugin(PlayerPlugin::default())
    .plugin(offer.clone())
    .provider("@test/offer")
    .text_port(Arc::new(FakeMeasurer::default()))
    .batch_sink(sink.clone())
    .observer(events.clone())
    .clock(clock)
    .build()
    .expect("engine")
    .manual();

    let src = r#"--!strict
local ui = require("@perigee/std")
local chips = require("@example/chips")

return function()
    local highlighted, set_highlighted = ui.signal(false)
    local pressed, set_pressed = ui.signal(0)
    return ui.View({
        chips.IslandBox({
            text = "External Island",
            style = { align_self = "start" },
            accent = function(): ui.Color
                return if highlighted() then ui.critical.fill else ui.accent.fill
            end,
            version_tag = 1,
            on_press = function()
                set_pressed(pressed() + 1)
            end,
        }),
        ui.Text({ text = "BelowIsland" }),
        ui.Button({
            label = "RepaintAccent",
            on_press = function()
                set_highlighted(not highlighted())
            end,
        }),
        ui.Text({ text = function() return `pressed={pressed()}` end }),
    })
end
"#;

    offer.set(make_bundle(
        "island-screen",
        &[("main.luau", src)],
        &[],
        "0.1..1.0",
    ));
    let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");
    let mut client = show(&mut engine, &sink, &bundle, 1, None);

    // 1. Initial estimate (120x48) from island_box.json and initial measure_rev present.
    let island = client.find_island().expect("island node present");
    let initial_measure_rev = island.measure_rev.expect("island carries measure_rev");
    assert_eq!((island.rect.w, island.rect.h), (120, 48));
    let sibling_before = client.find_text("BelowIsland").expect("sibling");
    assert_eq!(sibling_before.rect.y, 48);

    // 2. Valid ToEngine::IslandReport triggers relayout and moves sibling below new height.
    client.send_island_report(island.id, client.env_rev, initial_measure_rev, 1, 220, 96);
    engine.settle();
    assert!(
        client.publish() > 0,
        "valid island report must emit layout update"
    );
    let island_after = client.find_island().expect("island");
    assert_eq!((island_after.rect.w, island_after.rect.h), (220, 96));
    assert_eq!(island_after.measure_rev, Some(initial_measure_rev));
    let sibling_after = client.find_text("BelowIsland").expect("sibling");
    assert_eq!(
        sibling_after.rect.y, 96,
        "sibling moved below reported island height"
    );

    // 3. Paint-only `accent` update preserves measure_rev and reported size without relayout drift.
    client.press("RepaintAccent");
    engine.settle();
    client.publish();
    let island_painted = client.find_island().expect("island after accent change");
    assert_eq!(island_painted.measure_rev, Some(initial_measure_rev));
    assert_eq!((island_painted.rect.w, island_painted.rect.h), (220, 96));
    assert_eq!(
        client.find_text("BelowIsland").expect("sibling").rect.y,
        96,
        "paint-only accent change preserves reported size and sibling layout"
    );

    // 4. Reject stale env_rev, stale measure_rev, reordered/duplicate seq, and negative dims.
    let rev_before_rejects = client.rev;
    client.send_island_report(
        island.id,
        EnvRev(client.env_rev.0 + 99),
        initial_measure_rev,
        2,
        300,
        140,
    );
    client.send_island_report(
        island.id,
        client.env_rev,
        MeasureRev(initial_measure_rev.0 + 5),
        2,
        300,
        140,
    );
    client.send_island_report(island.id, client.env_rev, initial_measure_rev, 1, 300, 140); // duplicate seq
    client.send_island_report(island.id, client.env_rev, initial_measure_rev, 0, 300, 140); // reordered seq
    assert!(matches!(
        client.try_send_island_report(island.id, client.env_rev, initial_measure_rev, 2, -10, 80),
        Err(Refused::Invalid(_))
    ));
    assert!(matches!(
        client.try_send_island_report(island.id, client.env_rev, initial_measure_rev, 3, 180, -20),
        Err(Refused::Invalid(_))
    ));
    engine.settle();
    assert_eq!(
        client.publish(),
        0,
        "invalid/stale reports must not trigger relayout"
    );
    assert_eq!(client.rev, rev_before_rejects);
    let island_unchanged = client.find_island().expect("island");
    assert_eq!(
        (island_unchanged.rect.w, island_unchanged.rect.h),
        (220, 96)
    );

    // 5. Oscillating reports hit the bounded retry cap (MAX_ISLAND_RELAYOUTS = 4) and enter
    //    layout recovery instead of looping infinitely.
    let _ = events.take(client.mount);
    let mut seq = 10u64;
    let mut relayout_batches = 0usize;
    for step in 0..8 {
        seq += 1;
        let height = if step % 2 == 0 { 110 } else { 150 };
        client.send_island_report(
            island.id,
            client.env_rev,
            initial_measure_rev,
            seq,
            220,
            height,
        );
        engine.settle();
        relayout_batches += client.publish();
    }
    assert!(
        relayout_batches <= 4,
        "oscillation must be bounded at retry cap, saw {relayout_batches} relayout batches"
    );
    let mount_events = events.take(client.mount);
    assert!(
        mount_events.iter().any(|ev| matches!(
            ev,
            MountEvent::Blocked { fault, .. }
                if fault.code == FaultCode::Unavailable && fault.phase == Phase::Layout
        )),
        "expected Blocked layout recovery on oscillation, got: {mount_events:?}"
    );

    // Further oscillating reports after recovery do not trigger additional relayouts.
    client.send_island_report(
        island.id,
        client.env_rev,
        initial_measure_rev,
        seq + 1,
        220,
        190,
    );
    engine.settle();
    assert_eq!(
        client.publish(),
        0,
        "oscillating surface stays bounded in recovery"
    );
}

// ---------------------------------------------------------------------------
// 2. Live design-system replacement, cache isolation, and invalid rejection
// ---------------------------------------------------------------------------

#[test]
fn m2_live_design_system_replacement_and_rejection() {
    let clock = Arc::new(ManualClock::new());
    let sink = Arc::new(Sink::default());
    let events = Arc::new(MountEvents::default());
    let text_port = Arc::new(RecordingTextPort::default());
    let offer = Offer::default();

    let mut specs = components::components();
    specs.extend(chip_components::components());

    let mut controls = Vec::new();
    for spec in &specs {
        controls.push(provider_for(spec, "@test/design-a", "a"));
        controls.push(provider_for(spec, "@test/design-b", "b"));
    }
    // Incompatible provider: a display-only label offered as an editor (`@perigee/text-input`
    // missing required behaviors) plus a button provider with a mismatched fingerprint.
    let text_input_spec = components::text_input::spec();
    let mut bad_editor = provider_for(&text_input_spec, "@test/broken", "label-only");
    bad_editor.behaviors.clear();
    controls.push(bad_editor.clone());

    let button_spec = components::button::spec();
    let mut bad_fingerprint_button = provider_for(&button_spec, "@test/broken", "bad-fp");
    bad_fingerprint_button.fingerprint ^= 0xDEAD;
    controls.push(bad_fingerprint_button.clone());

    let mut engine = EngineBuilder::new(EngineConfig {
        admission: Admission::new(Limits::default()).expect("limits"),
        platform: Platform::Android,
        renderer: Some(Renderer {
            controls,
            design: Some("@test/design-a".into()),
            overrides: BTreeMap::new(),
        }),
        debug: true,
    })
    .vm_factory(LuauFactory::new())
    .plugin(Components)
    .plugin(Chips)
    .plugin(PlayerPlugin::default())
    .plugin(offer.clone())
    .provider("@test/offer")
    .text_port(text_port.clone())
    .batch_sink(sink.clone())
    .observer(events)
    .clock(clock)
    .build()
    .expect("engine")
    .manual();

    let src = r#"--!strict
local ui = require("@perigee/std")

return function()
    local edits, set_edits = ui.signal(0)
    local draft, set_draft = ui.signal("initial")
    return ui.View({
        ui.Text({ text = function() return `edits={edits()};draft={draft()}` end }),
        ui.Button({
            label = "AcceptEdit",
            on_press = function()
                local next_n = edits() + 1
                set_edits(next_n)
                set_draft(`accepted-{next_n}`)
            end,
        }),
    })
end
"#;

    offer.set(make_bundle(
        "design-swap",
        &[("main.luau", src)],
        &[],
        "0.1..1.0",
    ));
    let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");
    let mut client = show(&mut engine, &sink, &bundle, 1, None);
    let initial_mount = client.mount;

    // Record initial MetricsKey::selection used during layout on @test/design-a.
    let initial_selections = text_port.take_selections();
    assert!(!initial_selections.is_empty());
    let selection_a = initial_selections[0];

    // Mutate Luau state before swapping designs.
    client.press("AcceptEdit");
    engine.settle();
    client.publish();
    assert!(
        client
            .texts()
            .iter()
            .any(|t| t == "edits=1;draft=accepted-1")
    );

    // Reject invalid selection: display-only label offered as `@perigee/text-input` editor.
    let bad_editor_overrides: BTreeMap<Name, Name> = BTreeMap::from([(
        Name::from(components::text_input::NAME),
        bad_editor.id.clone(),
    )]);
    let err = engine
        .handle
        .select_design(SurfaceId(1), Some("@test/design-a"), &bad_editor_overrides)
        .expect_err("label missing editor behaviors must be rejected");
    assert!(matches!(
        err,
        SelectDesignError::Registry(RegistryError::IncompatibleControl { .. })
    ));

    // Reject invalid selection: mismatched fingerprint on `@perigee/button`.
    let bad_fp_overrides: BTreeMap<Name, Name> = BTreeMap::from([(
        Name::from(components::button::NAME),
        bad_fingerprint_button.id.clone(),
    )]);
    let fp_err = engine
        .handle
        .select_design(SurfaceId(1), Some("@test/design-a"), &bad_fp_overrides)
        .expect_err("mismatched fingerprint must be rejected");
    assert!(matches!(
        fp_err,
        SelectDesignError::Registry(RegistryError::IncompatibleControl { .. })
    ));

    // Rejected selections must NOT disturb the live surface, snapshot count, or Luau state.
    engine.settle();
    assert_eq!(client.publish(), 0);
    assert!(
        client
            .texts()
            .iter()
            .any(|t| t == "edits=1;draft=accepted-1")
    );
    let before_inspect = engine.handle.inspect(SurfaceId(1)).expect("inspect");
    assert_eq!(before_inspect.design.as_deref(), Some("@test/design-a"));

    // Valid live design switch to `@test/design-b` (same ControlMetrics sizes).
    let snapshots_before = client.snapshots_seen;
    let _ = text_port.take_selections();
    let next_selection = engine
        .handle
        .select_design(SurfaceId(1), Some("@test/design-b"), &BTreeMap::new())
        .expect("compatible design-b accepted");
    assert_ne!(next_selection.id(), selection_a);

    engine.settle();
    assert!(client.publish() > 0, "design switch emits fresh snapshot");
    assert_eq!(client.snapshots_seen, snapshots_before + 1);
    assert_eq!(
        client.mount, initial_mount,
        "live mount survives design swap"
    );

    // MetricsKey::selection changed even though control sizes matched -> cache isolated.
    let selections_after = text_port.take_selections();
    assert!(
        selections_after
            .iter()
            .any(|&sel| sel == next_selection.id() && sel != selection_a),
        "expected text measurement under new MetricsKey::selection {}, got {selections_after:?}",
        next_selection.id()
    );

    // Accepted Luau state survived the live swap and continues taking edits.
    assert!(
        client
            .texts()
            .iter()
            .any(|t| t == "edits=1;draft=accepted-1")
    );
    client.press("AcceptEdit");
    engine.settle();
    client.publish();
    assert!(
        client
            .texts()
            .iter()
            .any(|t| t == "edits=2;draft=accepted-2")
    );

    let after_inspect = engine.handle.inspect(SurfaceId(1)).expect("inspect");
    assert_eq!(after_inspect.mount_gen, initial_mount.mount_gen);
    assert_eq!(after_inspect.design.as_deref(), Some("@test/design-b"));
    assert_eq!(after_inspect.selection_id, next_selection.id());
}

// ---------------------------------------------------------------------------
// 3. Hot reload: broken syntax/import/manifest/over-budget rejection,
//    stale marker, fresh VM on valid reload, task/stream retirement & route fallback
// ---------------------------------------------------------------------------

#[test]
fn m2_hot_reload_rejection_stale_marker_and_memory_budget() {
    // Part A: Memory budget enforcement (ui_contexts = 1 leaves no shadow slot for hot reload).
    {
        let clock = Arc::new(ManualClock::new());
        let sink = Arc::new(Sink::default());
        let events = Arc::new(MountEvents::default());
        let offer = Offer::default();

        let tight = Limits {
            ui_contexts: 1,
            ..Limits::default()
        };
        let mut engine = EngineBuilder::new(EngineConfig {
            admission: Admission::new(tight).expect("limits"),
            platform: Platform::Android,
            renderer: Some(default_renderer(true)),
            debug: true,
        })
        .vm_factory(LuauFactory::new())
        .plugin(Components)
        .plugin(Chips)
        .plugin(PlayerPlugin::default())
        .plugin(offer.clone())
        .provider("@test/offer")
        .text_port(Arc::new(FakeMeasurer::default()))
        .batch_sink(sink.clone())
        .observer(events)
        .clock(clock)
        .build()
        .expect("engine")
        .manual();

        let v1 = r#"--!strict
local ui = require("@perigee/std")
return function()
    local n, set_n = ui.signal(1)
    return ui.View({
        ui.Text({ text = function() return `v1:{n()}` end }),
        ui.Button({ label = "Bump", on_press = function() set_n(n() + 1) end }),
    })
end
"#;
        let v2 = r#"--!strict
local ui = require("@perigee/std")
return function()
    return ui.Text({ text = "v2" })
end
"#;
        offer.set(make_bundle(
            "budget-v1",
            &[("main.luau", v1)],
            &[],
            "0.1..1.0",
        ));
        let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");
        let mut client = show(&mut engine, &sink, &bundle, 1, None);
        assert_eq!(engine.handle.reload_state(), ReloadState::Fresh);

        let err = engine
            .handle
            .reload_candidate(make_bundle(
                "budget-v2",
                &[("main.luau", v2)],
                &[],
                "0.1..1.0",
            ))
            .expect_err("over-budget reload must be refused");
        assert_eq!(err, ReloadError::OverBudget);
        assert_eq!(engine.handle.reload_state(), ReloadState::Stale);

        // Active screen remains live and interactive!
        client.press("Bump");
        engine.settle();
        client.publish();
        assert!(client.texts().iter().any(|t| t == "v1:2"));
    }

    // Part B: Broken syntax, broken import, incompatible manifest -> Stale + live screen preserved;
    // then valid reload -> Fresh VM, fresh local state, old tasks/streams retired, removed route fallback.
    let clock = Arc::new(ManualClock::new());
    let service = Arc::new(FakeService::new());
    service.push_submit_behavior(SubmitBehavior::Defer);
    let sink = Arc::new(Sink::default());
    let events = Arc::new(MountEvents::default());
    let offer = Offer::default();

    let mut engine = EngineBuilder::new(EngineConfig {
        admission: Admission::new(Limits::default()).expect("limits"),
        platform: Platform::Android,
        renderer: Some(default_renderer(true)),
        debug: true,
    })
    .vm_factory(LuauFactory::new())
    .plugin(Components)
    .plugin(Chips)
    .plugin(PlayerPlugin::default())
    .plugin(WorkPlugin::new(service.clone()))
    .allow_grants("reload-v1", ["session"])
    .allow_grants("reload-v2", ["session"])
    .plugin(offer.clone())
    .provider("@test/offer")
    .text_port(Arc::new(FakeMeasurer::default()))
    .batch_sink(sink.clone())
    .observer(events.clone())
    .clock(clock)
    .build()
    .expect("engine")
    .manual();

    let v1_src = r#"--!strict
local ui = require("@perigee/std")
local work = require("@example/work")

return function(input: () -> any)
    local count, set_count = ui.signal(0)
    local stream = work.status({ topic = "reload-topic" })
    local stack = ui.nav.create_stack({
        routes = { list = true, legacy = true },
        initial = "list",
        restore = input(),
    })
    local pending_status, set_pending_status = ui.signal("idle")

    return ui.View({
        ui.Text({
            text = function()
                return `v1;count={count()};route={stack.top().route};stream={stream.value() or "none"};task={pending_status()}`
            end,
        }),
        ui.Button({
            label = "Inc",
            on_press = function()
                set_count(count() + 1)
            end,
        }),
        ui.Button({
            label = "StartWork",
            on_press = function()
                set_pending_status("running")
                ui.spawn(function()
                    local res = ui.await(work.submit({ op_id = "op-reload", payload = "p" }))
                    set_pending_status(res.status)
                end)
            end,
        }),
    })
end
"#;

    // Seed input with a saved navigation snapshot pointing to the `"legacy"` route.
    let saved_nav_input = Value::record([
        ("version", Value::Number(1.0)),
        (
            "entries",
            Value::List(vec![
                Value::record([("route", Value::Str("list".to_owned()))]),
                Value::record([("route", Value::Str("legacy".to_owned()))]),
            ]),
        ),
    ]);

    offer.set(make_bundle(
        "reload-v1",
        &[("main.luau", v1_src)],
        &["@example/work"],
        "0.1..1.0",
    ));
    let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");
    let mut client = show(&mut engine, &sink, &bundle, 1, Some(saved_nav_input));
    assert_eq!(engine.handle.reload_state(), ReloadState::Fresh);
    assert!(
        client
            .texts()
            .iter()
            .any(|t| t.contains("v1;count=0;route=legacy")),
        "v1 should restore legacy route: {:?}",
        client.texts()
    );

    // Mutate local state and start an in-flight deferred task + live stream in v1.
    client.press("Inc");
    client.press("Inc");
    client.press("StartWork");
    engine.settle();
    client.publish();
    assert!(
        client
            .texts()
            .iter()
            .any(|t| t.contains("v1;count=2;route=legacy") && t.contains("task=running"))
    );
    let mut deferred = service
        .take_deferred()
        .expect("v1 deferred task registered in FakeService");
    assert_eq!(engine.handle.stream_stats().active_streams, 1);

    // 1. Broken syntax candidate -> rejected on shadow mount, marked Stale, v1 stays alive!
    let _ = events.take(client.mount);
    let _ = engine
        .handle
        .reload_candidate(make_bundle(
            "reload-bad-syntax",
            &[("main.luau", "return function( broken syntax !!!")],
            &[],
            "0.1..1.0",
        ))
        .expect("passes pack verify before shadow VM compile");
    engine.settle();
    assert_eq!(engine.handle.reload_state(), ReloadState::Stale);
    assert_eq!(
        engine
            .handle
            .inspect(SurfaceId(1))
            .expect("inspect")
            .reload_state,
        ReloadState::Stale
    );
    assert!(
        events
            .take(client.mount)
            .iter()
            .any(|ev| matches!(ev, MountEvent::Warning(_)))
    );
    // v1 still handles input with preserved count!
    client.press("Inc");
    engine.settle();
    client.publish();
    assert!(client.texts().iter().any(|t| t.contains("v1;count=3")));

    // 2. Broken import candidate -> rejected on shadow mount, stays Stale, v1 stays alive!
    let _ = engine
        .handle
        .reload_candidate(make_bundle(
            "reload-bad-import",
            &[(
                "main.luau",
                "local ui = require('@perigee/std')\nlocal nope = require('@missing/module')\nreturn function() return ui.Text({ text = tostring(nope) }) end\n",
            )],
            &[],
            "0.1..1.0",
        ))
        .expect("passes pack verify before shadow VM require");
    engine.settle();
    assert_eq!(engine.handle.reload_state(), ReloadState::Stale);
    assert!(client.texts().iter().any(|t| t.contains("v1;count=3")));

    // 3. Incompatible manifest candidate -> refused synchronously with ReloadError::Pack, Stale!
    let pack_err = engine
        .handle
        .reload_candidate(make_bundle(
            "reload-bad-manifest",
            &[("main.luau", "local ui = require('@perigee/std')\nreturn function() return ui.Text({ text = 'x' }) end")],
            &[],
            "99.0..100.0",
        ))
        .expect_err("incompatible api range refused");
    assert!(matches!(pack_err, ReloadError::Pack(_)));
    assert_eq!(engine.handle.reload_state(), ReloadState::Stale);
    assert!(client.texts().iter().any(|t| t.contains("v1;count=3")));

    // 4. Valid v2 candidate (removed `"legacy"` route; fresh local state counter starts at 0).
    let v2_src = r#"--!strict
local ui = require("@perigee/std")

return function(input: () -> any)
    local count, set_count = ui.signal(0)
    local stack = ui.nav.create_stack({
        routes = { list = true, detail = true },
        initial = "list",
        restore = input(),
    })
    return ui.View({
        ui.Text({
            text = function()
                return `v2;count={count()};route={stack.top().route}`
            end,
        }),
        ui.Button({
            label = "IncV2",
            on_press = function()
                set_count(count() + 1)
            end,
        }),
    })
end
"#;
    let snapshots_before = client.snapshots_seen;
    engine
        .handle
        .reload_candidate(make_bundle(
            "reload-v2",
            &[("main.luau", v2_src)],
            &[],
            "0.1..1.0",
        ))
        .expect("valid v2 reload accepted");
    engine.settle();
    assert!(
        client.publish() > 0,
        "valid reload publishes fresh snapshot"
    );
    assert_eq!(client.snapshots_seen, snapshots_before + 1);
    assert_eq!(engine.handle.reload_state(), ReloadState::Fresh);
    assert_eq!(
        engine
            .handle
            .inspect(SurfaceId(1))
            .expect("inspect")
            .reload_state,
        ReloadState::Fresh
    );

    // Fresh VM with fresh local state (count = 0) AND removed `"legacy"` route fell back to `"list"`!
    assert!(
        client.texts().iter().any(|t| t == "v2;count=0;route=list"),
        "expected fresh v2 state and fallback to list, got {:?}",
        client.texts()
    );

    // Old stream and old task from v1 were retired on reload!
    assert_eq!(
        engine.handle.stream_stats().active_streams,
        0,
        "old v1 stream must be retired on reload"
    );
    assert!(
        deferred.cancel.is_cancelled(),
        "old v1 deferred task cancel flag must fire on reload"
    );
    // Delivering late completion to retired v1 task does not disturb v2.
    let _ = deferred.deliver_confirmed();
    engine.settle();
    client.press("IncV2");
    engine.settle();
    client.publish();
    assert!(client.texts().iter().any(|t| t == "v2;count=1;route=list"));
}

// ---------------------------------------------------------------------------
// 4. Typed Todo fixture: 10k virtualized list, IME + emoji UTF-16 + edit 41/42,
//    two detail route instances, cancelled predictive back, removed-route fallback,
//    and debug-only inspection (available in debug, Unavailable in release)
// ---------------------------------------------------------------------------

#[test]
fn m2_todo_10k_virtualized_list_ime_navigation_and_inspector() {
    // Part A: Debug mode (`debug: true`)
    {
        let clock = Arc::new(ManualClock::new());
        let sink = Arc::new(Sink::default());
        let events = Arc::new(MountEvents::default());
        let offer = Offer::default();

        let mut engine = EngineBuilder::new(EngineConfig {
            admission: Admission::new(Limits::default()).expect("limits"),
            platform: Platform::Android,
            renderer: Some(default_renderer(true)),
            debug: true,
        })
        .vm_factory(LuauFactory::new())
        .plugin(Components)
        .plugin(Chips)
        .plugin(PlayerPlugin::default())
        .plugin(offer.clone())
        .provider("@test/offer")
        .text_port(Arc::new(FakeMeasurer::default()))
        .batch_sink(sink.clone())
        .observer(events)
        .clock(clock)
        .build()
        .expect("engine")
        .manual();

        offer.set(make_bundle(
            "todo-debug",
            &[("main.luau", TODO_LUAU)],
            &[],
            "0.1..1.0",
        ));
        let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");
        let mut client = show(&mut engine, &sink, &bundle, 1, None);

        let find_prefix = |client: &Client, prefix: &str| -> String {
            client
                .texts()
                .into_iter()
                .find(|t| t.starts_with(prefix))
                .unwrap_or_else(|| {
                    panic!("no text starting with `{prefix}` in {:?}", client.texts())
                })
        };

        // 1. 10,000-row virtualized list: initial bounded window & anchor.
        let list_init = find_prefix(&client, "count=");
        assert!(list_init.contains("count=10000;"), "{list_init}");
        assert!(list_init.contains("anchor=todo-1@0;"), "{list_init}");
        let mounted_count: usize = list_init
            .split("mounted=")
            .nth(1)
            .and_then(|s| s.split(';').next())
            .and_then(|n| n.parse().ok())
            .expect("mounted count");
        assert!(
            mounted_count > 0 && mounted_count <= 24,
            "10k list must stay bounded in window: {mounted_count}"
        );

        // Scroll to middle (~row 5001), prepend 5 rows (anchor preserved!), focus & scroll away
        // (focused row pinned + recycled cell binding_gen advances!), then bump metrics_gen.
        client.press("ScrollMid");
        engine.settle();
        client.publish();
        let list_mid = find_prefix(&client, "count=");
        assert!(list_mid.contains("anchor=todo-5001@0;"), "{list_mid}");
        assert!(list_mid.contains("vtop=240000;"), "{list_mid}");

        client.press("PrependRows");
        engine.settle();
        client.publish();
        let list_prepended = find_prefix(&client, "count=");
        assert!(list_prepended.contains("count=10005;"), "{list_prepended}");
        assert!(
            list_prepended.contains("anchor=todo-5001@0;"),
            "{list_prepended}"
        );
        assert!(list_prepended.contains("vtop=240240;"), "{list_prepended}");
        assert!(
            list_prepended.contains("prepended:same_anchor=yes;delta=240"),
            "{list_prepended}"
        );

        client.press("FocusAndScrollAway");
        engine.settle();
        client.publish();
        let list_focused = find_prefix(&client, "count=");
        assert!(list_focused.contains("pinned=yes;"), "{list_focused}");
        let rgen_part = list_focused
            .split("rgen=")
            .nth(1)
            .and_then(|s| s.split(';').next())
            .expect("rgen");
        let (new_gen, old_gen): (u64, u64) = {
            let mut parts = rgen_part.split('>');
            (
                parts.next().unwrap().parse().unwrap(),
                parts.next().unwrap().parse().unwrap(),
            )
        };
        assert!(
            new_gen > old_gen,
            "recycled cell must advance binding_gen: {list_focused}"
        );

        client.press("BumpMetrics");
        engine.settle();
        client.publish();
        let list_metrics = find_prefix(&client, "count=");
        assert!(list_metrics.contains("mgen=2;"), "{list_metrics}");
        assert!(
            list_metrics.contains("metrics_bumped:same_anchor=yes"),
            "{list_metrics}"
        );

        // 2. Japanese IME + emoji UTF-16 deletion + delayed clear for edit 41 preserving edit 42.
        client.press("RunImeAndEmoji");
        engine.settle();
        client.publish();
        let ime = find_prefix(&client, "text=");
        assert!(
            ime.contains("text=Hello 日本語!;seq=42;composing=no;"),
            "{ime}"
        );
        assert!(ime.contains("emoji=11;"), "{ime}");
        assert!(ime.contains("del=applied:Hello !;"), "{ime}");
        assert!(ime.contains("def=deferred;"), "{ime}");
        assert!(ime.contains("commit=stale;"), "{ime}");
        assert!(ime.contains("stale41=stale"), "{ime}");

        // 3. Navigation: two "detail" route instances with independent drafts, blocked back,
        //    cancelled predictive back, committed predictive back, removed-route fallback,
        //    tabs, and sheet inheriting outer `ui.Theme` logical scope.
        client.press("OpenDetailA");
        engine.settle();
        client.publish();
        let nav_a = find_prefix(&client, "tab=");
        assert!(nav_a.contains("route=detail;id=todo-10;"), "{nav_a}");
        assert!(nav_a.contains("depth=2;draft=Draft-A;"), "{nav_a}");

        client.press("OpenDetailB");
        engine.settle();
        client.publish();
        let nav_b = find_prefix(&client, "tab=");
        assert!(nav_b.contains("route=detail;id=todo-20;"), "{nav_b}");
        assert!(nav_b.contains("depth=3;draft=Draft-B;"), "{nav_b}");
        assert!(nav_b.contains("distinct=yes"), "{nav_b}");

        client.press("TryBackBlocked");
        engine.settle();
        client.publish();
        let nav_blocked = find_prefix(&client, "tab=");
        assert!(
            nav_blocked.contains("depth=3;draft=Draft-B;blocked=1;"),
            "{nav_blocked}"
        );

        client.press("CancelPredictiveBack");
        engine.settle();
        client.publish();
        let nav_cancelled = find_prefix(&client, "tab=");
        assert!(
            nav_cancelled.contains("depth=3;draft=Draft-B;"),
            "{nav_cancelled}"
        );
        assert!(nav_cancelled.contains("pending=none;"), "{nav_cancelled}");
        assert!(
            nav_cancelled.contains("log=cancel:ok:ok"),
            "{nav_cancelled}"
        );

        client.press("CommitPredictiveBack");
        engine.settle();
        client.publish();
        let nav_committed = find_prefix(&client, "tab=");
        assert!(
            nav_committed.contains("route=detail;id=todo-10;"),
            "{nav_committed}"
        );
        assert!(
            nav_committed.contains("depth=2;draft=Draft-A;"),
            "{nav_committed}"
        );
        assert!(nav_committed.contains("disposed=1;"), "{nav_committed}");
        assert!(
            nav_committed.contains("log=commit:ok:ok"),
            "{nav_committed}"
        );

        client.press("RestoreRemovedRoute");
        engine.settle();
        client.publish();
        let nav_restored = find_prefix(&client, "tab=");
        assert!(nav_restored.contains("route=list;"), "{nav_restored}");
        assert!(nav_restored.contains("depth=1;"), "{nav_restored}");
        assert!(
            nav_restored.contains("log=restore_removed:fallback"),
            "{nav_restored}"
        );

        client.press("ToggleSheet");
        engine.settle();
        client.publish();
        assert!(
            client.texts().iter().any(|t| t == "SheetScopeContent"),
            "open sheet renders content inside outer Theme scope"
        );

        // 4. Debug inspector (`ui.debug_inspect()` + `EngineHandle::inspect`) in debug mode.
        client.press("RunInspect");
        engine.settle();
        client.publish();
        let inspected_lua = find_prefix(&client, "inspect:");
        assert!(inspected_lua.contains("binding=yes;"), "{inspected_lua}");
        assert!(inspected_lua.contains("layer=2;"), "{inspected_lua}");
        assert!(inspected_lua.contains("role=accent;"), "{inspected_lua}");
        assert!(
            inspected_lua.contains("scope=override:1;"),
            "{inspected_lua}"
        );
        assert!(
            inspected_lua.contains("sheet_scope=override:1"),
            "{inspected_lua}"
        );

        let engine_inspect = engine
            .handle
            .inspect(SurfaceId(1))
            .expect("debug engine exposes safe structural inspection");
        assert_eq!(engine_inspect.surface, SurfaceId(1));
        assert_eq!(engine_inspect.reload_state, ReloadState::Fresh);
        assert!(!engine_inspect.nodes.is_empty());
        assert!(!engine_inspect.providers.is_empty());
        // Structural metadata only: prop summaries contain id/name/kind, never raw user text.
        let debug_dump = format!("{engine_inspect:?}");
        assert!(
            !debug_dump.contains("Hello 日本語!") && !debug_dump.contains("Draft-A"),
            "engine inspection must never expose private prop values: {debug_dump}"
        );
    }

    // Part B: Release mode (`debug: false`) -> inspector and hot reload unavailable, zero overhead.
    {
        let clock = Arc::new(ManualClock::new());
        let sink = Arc::new(Sink::default());
        let events = Arc::new(MountEvents::default());
        let offer = Offer::default();

        let mut engine = EngineBuilder::new(EngineConfig {
            admission: Admission::new(Limits::default()).expect("limits"),
            platform: Platform::Android,
            renderer: Some(default_renderer(true)),
            debug: false,
        })
        .vm_factory(LuauFactory::new())
        .plugin(Components)
        .plugin(Chips)
        .plugin(PlayerPlugin::default())
        .plugin(offer.clone())
        .provider("@test/offer")
        .text_port(Arc::new(FakeMeasurer::default()))
        .batch_sink(sink.clone())
        .observer(events)
        .clock(clock)
        .build()
        .expect("engine")
        .manual();

        offer.set(make_bundle(
            "todo-release",
            &[("main.luau", TODO_LUAU)],
            &[],
            "0.1..1.0",
        ));
        let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");
        let mut client = show(&mut engine, &sink, &bundle, 1, None);

        assert_eq!(
            engine.handle.inspect(SurfaceId(1)),
            Err(InspectError::Unavailable),
            "EngineHandle::inspect must return Unavailable in release mode"
        );
        assert!(matches!(
            engine.handle.reload_candidate(make_bundle(
                "todo-rel-2",
                &[("main.luau", TODO_LUAU)],
                &[],
                "0.1..1.0",
            )),
            Err(ReloadError::Unavailable(_))
        ));

        client.press("RunInspect");
        engine.settle();
        client.publish();
        assert!(
            client.texts().iter().any(|t| t == "inspect:unavailable"),
            "ui.debug_inspect() must return nil in release mode, got {:?}",
            client.texts()
        );
    }
}
