//! End-to-end tests for `@perigee/std` timers (`ui.sleep`, `ui.clock`), `ui.insets()`,
//! and opt-in edge-to-edge root layout (`ui.Screen({ edge_to_edge = true })`).

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use perigee_builtins::{BundledAssets, Components, components};
use perigee_core::{
    Admission, BatchSink, EngineBuilder, EngineConfig, GrantPolicy, GrantSet, Limits, Manual,
    MountEvent, MountId, MountKind, MountRequest, Observer as MountObserver, Renderer, SinkError,
};
use perigee_luau::LuauFactory;
use perigee_pack::{PackSource, bundle};
use perigee_sdk::SDK_VERSION;
use perigee_test::{FakeMeasurer, ManualClock};
use perigee_types::env::{ControlMetrics, Metrics};
use perigee_types::geometry::Edges;
use perigee_types::pack::{PackKind, PackManifest};
use perigee_types::schema::{ComponentSpec, Kind, Platform, ProviderSpec};
use perigee_types::wire::{Ack, Control, ControlKind, EnvUpdate, Op, Target, ToEngine, ToRenderer};
use perigee_types::{
    AttachmentId, Env, EnvRev, NodeId, PropValue, PxRect, Rev, SurfaceId, Version, VersionRange,
};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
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

struct NoopObserver;

impl MountObserver for NoopObserver {
    fn notify(&self, _mount: MountId, event: MountEvent) {
        if let MountEvent::Failed { fault, diagnostic } = event {
            eprintln!("MOUNT FAULT: {fault:?} diagnostic={diagnostic:?}");
        }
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

fn env_with_insets() -> Env {
    Env {
        viewport_px: (800, 1600),
        insets_px: Edges {
            start: 10,
            top: 80,
            end: 20,
            bottom: 60,
        },
        density: 2.0,
        metrics: Arc::new(Metrics {
            generation: 1,
            controls: BTreeMap::from([
                (
                    "image".to_owned(),
                    ControlMetrics {
                        min_width: 48.0,
                        min_height: 48.0,
                        ..ControlMetrics::default()
                    },
                ),
                (
                    "progress".to_owned(),
                    ControlMetrics {
                        min_width: 40.0,
                        min_height: 40.0,
                        ..ControlMetrics::default()
                    },
                ),
                (
                    "button.filled".to_owned(),
                    ControlMetrics {
                        min_width: 58.0,
                        min_height: 40.0,
                        ..ControlMetrics::default()
                    },
                ),
                (
                    "icon".to_owned(),
                    ControlMetrics {
                        min_width: 24.0,
                        min_height: 24.0,
                        ..ControlMetrics::default()
                    },
                ),
                (
                    "tabs.bar".to_owned(),
                    ControlMetrics {
                        inset: Edges {
                            start: 0.0,
                            top: 0.0,
                            end: 0.0,
                            bottom: 56.0,
                        },
                        min_width: 0.0,
                        min_height: 56.0,
                    },
                ),
            ]),
        }),
        ..Env::default()
    }
}

fn build_pack(source: &str) -> Vec<u8> {
    let manifest = PackManifest {
        id: "@test/app".to_owned(),
        version: Version::new(1, 0),
        kind: PackKind::Code,
        entry: Some("main.luau".to_owned()),
        api: "0.1..1.0".parse().expect("range"),
        sdk: VersionRange::compatible(SDK_VERSION),
        std: "0.1..1.0".parse().expect("range"),
        components: BTreeMap::from([
            (
                "@perigee/view".to_owned(),
                VersionRange::compatible(Version::new(1, 0)),
            ),
            (
                "@perigee/text".to_owned(),
                VersionRange::compatible(Version::new(1, 0)),
            ),
            (
                "@perigee/screen".to_owned(),
                VersionRange::compatible(Version::new(1, 0)),
            ),
            (
                "@perigee/progress".to_owned(),
                VersionRange::compatible(Version::new(1, 0)),
            ),
            (
                "@perigee/scroll".to_owned(),
                VersionRange::compatible(Version::new(1, 0)),
            ),
            (
                "@perigee/pager".to_owned(),
                VersionRange::compatible(Version::new(1, 0)),
            ),
            (
                "@perigee/button".to_owned(),
                VersionRange::compatible(Version::new(1, 0)),
            ),
            (
                "@perigee/icon".to_owned(),
                VersionRange::compatible(Version::new(1, 0)),
            ),
            (
                "@perigee/tabs".to_owned(),
                VersionRange::compatible(Version::new(1, 0)),
            ),
        ]),
        modules: BTreeMap::new(),
        optional: BTreeMap::new(),
        grants: vec![],
        files: vec![],
    };
    let files = vec![("main.luau".to_owned(), source.as_bytes().to_vec())];
    bundle("@test/app", vec![PackSource { manifest, files }]).encode()
}

fn collect_latest_text_and_root_rect(
    manual: &Manual,
    target: Target,
    messages: Vec<ToRenderer>,
    latest_text: &mut String,
    root_rect: &mut Option<PxRect>,
) {
    let mut last_rev = None;
    for msg in messages {
        match msg {
            ToRenderer::Snapshot(snap) => {
                last_rev = Some(snap.rev);
                for node in snap.nodes {
                    if node.parent.is_none() {
                        *root_rect = Some(node.rect);
                    }
                    if let Some(PropValue::Str(s)) = node.props.get(&components::text::TEXT) {
                        *latest_text = s.to_string();
                    }
                }
            }
            ToRenderer::Batch(batch) => {
                last_rev = Some(batch.rev);
                for op in batch.ops {
                    match op {
                        Op::Set { props, .. } => {
                            if let Some(PropValue::Str(s)) = props.get(&components::text::TEXT) {
                                *latest_text = s.to_string();
                            }
                        }
                        Op::Place {
                            id: NodeId(1),
                            rect,
                            ..
                        } => {
                            *root_rect = Some(rect);
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    if let Some(rev) = last_rev {
        manual
            .handle
            .send(ToEngine::Ack(Ack { target, rev }))
            .expect("ack");
    }
}

#[test]
fn ui_sleep_and_clock_tick_deterministically_and_pause_while_detached() {
    let clock = Arc::new(ManualClock::new());
    let sink = Arc::new(Sink::default());

    let source = r#"
local ui = require("@perigee/std")

return function()
    local slept, set_slept = ui.signal("waiting")
    local tick = ui.clock(1000)

    ui.spawn(function()
        local wake_ms = ui.await(ui.sleep(250))
        set_slept("woke:" .. tostring(wake_ms))
    end)

    return ui.View({
        ui.Text({
            text = function()
                return slept() .. "|tick:" .. tostring(tick())
            end,
        }),
    })
end
"#;

    let engine = EngineBuilder::new(EngineConfig {
        admission: Admission::new(Limits::default()).expect("limits"),
        platform: Platform::Android,
        renderer: Some(default_renderer()),
        debug: false,
    })
    .grant_policy(GrantPolicy::deny_all())
    .vm_factory(LuauFactory::new())
    .text_port(Arc::new(FakeMeasurer::default()))
    .batch_sink(sink.clone())
    .observer(Arc::new(NoopObserver))
    .clock(clock.clone())
    .plugin(Components)
    .plugin(BundledAssets::new(build_pack(source)))
    .provider(BundledAssets::PROVIDER)
    .build()
    .expect("build engine");

    let mut manual: Manual = engine.manual();
    let loaded = manual
        .handle
        .load_bundle(&BTreeMap::new())
        .expect("load bundle");
    let mount = manual
        .handle
        .mount_with_grants(
            MountRequest {
                surface: SurfaceId(1),
                kind: MountKind::Ui,
                bundle: loaded,
                env: env_with_insets(),
                input: None,
            },
            GrantSet::default(),
        )
        .expect("mount");
    let target = Target {
        surface: mount.surface,
        mount_gen: mount.mount_gen,
        attachment: AttachmentId(1),
    };
    manual
        .handle
        .send(ToEngine::Control(Control {
            target,
            kind: ControlKind::Attach,
            seen: Rev(0),
        }))
        .expect("attach");
    manual
        .handle
        .send(ToEngine::Env(EnvUpdate {
            target,
            env_rev: EnvRev(1),
            env: env_with_insets(),
        }))
        .expect("env");
    manual.settle();

    let mut text = String::new();
    let mut root_rect = None;
    collect_latest_text_and_root_rect(
        &manual,
        target,
        sink.take(target),
        &mut text,
        &mut root_rect,
    );
    // ManualClock starts at 1_767_225_600_000 (2026-01-01T00:00:00Z).
    assert_eq!(text, "waiting|tick:1767225600000");

    // Advance 250ms: ui.sleep(250) fires, ui.clock(1000) has not ticked yet.
    clock.advance(250);
    manual.settle();
    collect_latest_text_and_root_rect(
        &manual,
        target,
        sink.take(target),
        &mut text,
        &mut root_rect,
    );
    assert_eq!(text, "woke:1767225600250|tick:1767225600000");

    // Advance another 750ms (total 1000ms): ui.clock(1000) fires on the second boundary.
    clock.advance(750);
    manual.settle();
    collect_latest_text_and_root_rect(
        &manual,
        target,
        sink.take(target),
        &mut text,
        &mut root_rect,
    );
    assert_eq!(text, "woke:1767225600250|tick:1767225601000");

    // Detach (background): advancing clock does NOT tick ui.clock while detached.
    manual
        .handle
        .send(ToEngine::Control(Control {
            target,
            kind: ControlKind::Detach,
            seen: Rev(0),
        }))
        .expect("detach");
    manual.settle();
    clock.advance(5_000);
    manual.settle();

    // Re-attach (foreground): overdue ui.clock catches up immediately to 1_767_225_606_000.
    let target2 = Target {
        surface: mount.surface,
        mount_gen: mount.mount_gen,
        attachment: AttachmentId(2),
    };
    manual
        .handle
        .send(ToEngine::Control(Control {
            target: target2,
            kind: ControlKind::Attach,
            seen: Rev(0),
        }))
        .expect("reattach");
    manual
        .handle
        .send(ToEngine::Env(EnvUpdate {
            target: target2,
            env_rev: EnvRev(2),
            env: env_with_insets(),
        }))
        .expect("env2");
    manual.settle();
    collect_latest_text_and_root_rect(
        &manual,
        target2,
        sink.take(target2),
        &mut text,
        &mut root_rect,
    );
    assert_eq!(text, "woke:1767225600250|tick:1767225606000");
}

#[test]
fn edge_to_edge_screen_spans_full_viewport_and_exposes_logical_insets() {
    let sink = Arc::new(Sink::default());
    let source = r#"
local ui = require("@perigee/std")

return function()
    return ui.Screen({
        edge_to_edge = true,
        style = { grow = 1, width = "100%", height = "100%" },
        ui.Text({
            text = function()
                local ins = ui.insets()
                return string.format(
                    "insets=%.0f,%.0f,%.0f,%.0f|vp=%.0fx%.0f",
                    ins.top,
                    ins.bottom,
                    ins.start,
                    ins["end"],
                    ui.env.viewport_width(),
                    ui.env.viewport_height()
                )
            end,
        }),
    })
end
"#;

    let engine = EngineBuilder::new(EngineConfig {
        admission: Admission::new(Limits::default()).expect("limits"),
        platform: Platform::Android,
        renderer: Some(default_renderer()),
        debug: false,
    })
    .grant_policy(GrantPolicy::deny_all())
    .vm_factory(LuauFactory::new())
    .text_port(Arc::new(FakeMeasurer::default()))
    .batch_sink(sink.clone())
    .observer(Arc::new(NoopObserver))
    .clock(Arc::new(ManualClock::new()))
    .plugin(Components)
    .plugin(BundledAssets::new(build_pack(source)))
    .provider(BundledAssets::PROVIDER)
    .build()
    .expect("build engine");

    let mut manual: Manual = engine.manual();
    let loaded = manual
        .handle
        .load_bundle(&BTreeMap::new())
        .expect("load bundle");
    let mount = manual
        .handle
        .mount_with_grants(
            MountRequest {
                surface: SurfaceId(1),
                kind: MountKind::Ui,
                bundle: loaded,
                env: env_with_insets(),
                input: None,
            },
            GrantSet::default(),
        )
        .expect("mount");
    let target = Target {
        surface: mount.surface,
        mount_gen: mount.mount_gen,
        attachment: AttachmentId(1),
    };
    manual
        .handle
        .send(ToEngine::Control(Control {
            target,
            kind: ControlKind::Attach,
            seen: Rev(0),
        }))
        .expect("attach");
    manual
        .handle
        .send(ToEngine::Env(EnvUpdate {
            target,
            env_rev: EnvRev(1),
            env: env_with_insets(),
        }))
        .expect("env");
    manual.settle();

    let mut text = String::new();
    let mut root_rect = None;
    collect_latest_text_and_root_rect(
        &manual,
        target,
        sink.take(target),
        &mut text,
        &mut root_rect,
    );
    // Insets in px were top=80, bottom=60, start=10, end=20 at density=2.0 -> 40,30,5,10 dp.
    assert_eq!(text, "insets=40,30,5,10|vp=400x800");
    // Root Screen spans the full 800x1600 viewport starting at (0, 0), NOT inset by (10, 80).
    assert_eq!(
        root_rect,
        Some(PxRect {
            x: 0,
            y: 0,
            w: 800,
            h: 1600
        })
    );
}

#[test]
fn batch2_styling_primitives_negative_margins_text_opacity_and_pager_mount_cleanly() {
    let sink = Arc::new(Sink::default());
    let source = r##"
local ui = require("@perigee/std")

return function()
    local page, set_page = ui.signal(0)
    return ui.View({
        style = {
            direction = "column",
            grow = 1,
            radius_top = 22,
            radius_bottom = 6,
            border_width = 1,
            border_style = "dashed",
            border_dash = 6,
            border_gap = 4,
        },
        a11y = { role = "tablist" },
        ui.View({
            style = { width = 10, height = 10, margin_start = -2 },
            a11y = { role = "tab", selected = true },
        }),
        ui.Text({
            text = "Faded",
            style = { opacity = 0.75 },
        }),
        ui.Progress({
            value = 0.6,
            variant = "circular",
            track_color = ui.surface_high.fill,
            stroke_width = 3.5,
        }),
        ui.Scroll({
            sticky_indices = "0",
            on_scroll = function(_e) end,
            ui.Text({ text = "Sticky" }),
        }),
        ui.Pager({
            page = page,
            page_spacing = 12,
            on_page = function(e) set_page(e.page) end,
            ui.Text({ text = "Page 0" }),
            ui.Text({ text = "Page 1" }),
        }),
    })
end
"##;

    let engine = EngineBuilder::new(EngineConfig {
        admission: Admission::new(Limits::default()).expect("limits"),
        platform: Platform::Android,
        renderer: Some(default_renderer()),
        debug: false,
    })
    .grant_policy(GrantPolicy::deny_all())
    .vm_factory(LuauFactory::new())
    .text_port(Arc::new(FakeMeasurer::default()))
    .batch_sink(sink.clone())
    .observer(Arc::new(NoopObserver))
    .clock(Arc::new(ManualClock::new()))
    .plugin(Components)
    .plugin(BundledAssets::new(build_pack(source)))
    .provider(BundledAssets::PROVIDER)
    .build()
    .expect("build engine");

    let mut manual: Manual = engine.manual();
    let loaded = manual
        .handle
        .load_bundle(&BTreeMap::new())
        .expect("load bundle");
    let mount = manual
        .handle
        .mount_with_grants(
            MountRequest {
                surface: SurfaceId(1),
                kind: MountKind::Ui,
                bundle: loaded,
                env: env_with_insets(),
                input: None,
            },
            GrantSet::default(),
        )
        .expect("mount");
    let target = Target {
        surface: mount.surface,
        mount_gen: mount.mount_gen,
        attachment: AttachmentId(1),
    };
    manual
        .handle
        .send(ToEngine::Control(Control {
            target,
            kind: ControlKind::Attach,
            seen: Rev(0),
        }))
        .expect("attach");
    manual
        .handle
        .send(ToEngine::Env(EnvUpdate {
            target,
            env_rev: EnvRev(1),
            env: env_with_insets(),
        }))
        .expect("env");
    manual.settle();

    let messages = sink.take(target);
    let snap = messages
        .into_iter()
        .find_map(|m| match m {
            ToRenderer::Snapshot(s) => Some(s),
            _ => None,
        })
        .expect("expected initial snapshot without Luau/layout faults");
    // Root + child view + text + progress + scroll + sticky text + pager + 2 pages = 9 nodes.
    assert_eq!(snap.nodes.len(), 9);
    // Child view with margin_start = -2 (-4px) inside parent with border_width = 1 (+2px) sits at x = -2px.
    assert_eq!(snap.nodes[1].rect.x, -2);
}

#[test]
fn debug_for_churn_stays_bounded_under_ui_heap_limit() {
    let sink = Arc::new(Sink::default());
    let faulted = Arc::new(Mutex::new(Option::<String>::None));

    struct CaptureObserver(Arc<Mutex<Option<String>>>);
    impl MountObserver for CaptureObserver {
        fn notify(&self, _mount: MountId, event: MountEvent) {
            if let MountEvent::Failed { fault, diagnostic } = event {
                *lock(&self.0) = Some(format!("{fault:?} / {diagnostic:?}"));
            }
        }
    }

    let source = r#"
local ui = require("@perigee/std")

return function()
    local n, set_n = ui.signal(0)
    return ui.View({
        ui.Button({
            label = "Next",
            on_press = function()
                set_n(n() + 1)
            end,
        }),
        ui.Text({
            text = function()
                return "round:" .. tostring(n())
            end,
        }),
        ui.For({
            each = function() return { n() } end,
            key = function(k) return k end,
            render = function()
                local kids = {}
                for i = 1, 40 do
                    kids[i] = ui.Text({ text = tostring(i) })
                end
                return ui.View(kids)
            end,
        }),
    })
end
"#;

    let engine = EngineBuilder::new(EngineConfig {
        admission: Admission::new(Limits::default()).expect("limits"),
        platform: Platform::Android,
        renderer: Some(default_renderer()),
        debug: true,
    })
    .grant_policy(GrantPolicy::deny_all())
    .vm_factory(LuauFactory::new())
    .text_port(Arc::new(FakeMeasurer::default()))
    .batch_sink(sink.clone())
    .observer(Arc::new(CaptureObserver(faulted.clone())))
    .clock(Arc::new(ManualClock::new()))
    .plugin(Components)
    .plugin(BundledAssets::new(build_pack(source)))
    .provider(BundledAssets::PROVIDER)
    .build()
    .expect("build engine");

    let mut manual: Manual = engine.manual();
    let loaded = manual
        .handle
        .load_bundle(&BTreeMap::new())
        .expect("load bundle");
    let mount = manual
        .handle
        .mount_with_grants(
            MountRequest {
                surface: SurfaceId(1),
                kind: MountKind::Ui,
                bundle: loaded,
                env: env_with_insets(),
                input: None,
            },
            GrantSet::default(),
        )
        .expect("mount");
    let target = Target {
        surface: mount.surface,
        mount_gen: mount.mount_gen,
        attachment: AttachmentId(1),
    };
    manual
        .handle
        .send(ToEngine::Control(Control {
            target,
            kind: ControlKind::Attach,
            seen: Rev(0),
        }))
        .expect("attach");
    manual
        .handle
        .send(ToEngine::Env(EnvUpdate {
            target,
            env_rev: EnvRev(1),
            env: env_with_insets(),
        }))
        .expect("env");
    manual.settle();

    // Find the Button node id and its binding generation from the initial snapshot.
    let mut button_id = None;
    let mut button_gen = perigee_types::BindingGen(0);
    let mut last_rev = Rev(0);
    for msg in sink.take(target) {
        if let ToRenderer::Snapshot(snap) = msg {
            last_rev = snap.rev;
            for node in snap.nodes {
                if node.events.0 != 0 {
                    button_id = Some(node.id);
                    button_gen = node.binding_gen;
                }
            }
        }
    }
    let button_id = button_id.expect("button node id");
    manual
        .handle
        .send(ToEngine::Ack(Ack {
            target,
            rev: last_rev,
        }))
        .expect("ack");
    manual.settle();

    // Churn 120 rounds under debug = true (repro faulted around ~30 rounds before the fix).
    let mut latest_round = String::new();
    for seq in 1..=120u64 {
        manual
            .handle
            .send(ToEngine::Event(perigee_types::wire::Event {
                target,
                node: button_id,
                binding_gen: button_gen,
                observed_rev: last_rev,
                seq,
                name: components::button::ON_PRESS,
                payload: BTreeMap::new(),
            }))
            .expect("send press");
        manual.settle();
        for msg in sink.take(target) {
            match msg {
                ToRenderer::Snapshot(s) => {
                    last_rev = s.rev;
                    for node in s.nodes {
                        if let Some(PropValue::Str(text)) = node.props.get(&components::text::TEXT)
                            && text.starts_with("round:")
                        {
                            latest_round = text.to_string();
                        }
                    }
                }
                ToRenderer::Batch(b) => {
                    last_rev = b.rev;
                    for op in b.ops {
                        if let Op::Set { props, .. } = op
                            && let Some(PropValue::Str(s)) = props.get(&components::text::TEXT)
                            && s.starts_with("round:")
                        {
                            latest_round = s.to_string();
                        }
                    }
                }
            }
        }
        manual
            .handle
            .send(ToEngine::Ack(Ack {
                target,
                rev: last_rev,
            }))
            .expect("ack");
        if let Some(err) = lock(&faulted).clone() {
            panic!("debug For churn faulted on round {seq}: {err}");
        }
    }
    assert_eq!(latest_round, "round:120");
}

#[test]
fn icon_size_drives_layout_and_text_tabular_nums_reaches_text_port() {
    use perigee_types::text::{MeasureError, TextMetrics, TextPort, TextRequest};

    struct RecordingMeasurer {
        inner: FakeMeasurer,
        seen: Mutex<Vec<(String, bool)>>,
    }
    impl TextPort for RecordingMeasurer {
        fn measure(&self, request: &TextRequest) -> Result<TextMetrics, MeasureError> {
            let plain: String = request
                .content
                .spans
                .iter()
                .map(|s| s.text.as_str())
                .collect();
            lock(&self.seen).push((plain, request.content.style.tabular_nums));
            self.inner.measure(request)
        }
    }

    let measurer = Arc::new(RecordingMeasurer {
        inner: FakeMeasurer::default(),
        seen: Mutex::new(Vec::new()),
    });
    let sink = Arc::new(Sink::default());
    let source = r#"
local ui = require("@perigee/std")

return function()
    return ui.View({
        style = { direction = "column" },
        ui.View({
            style = { direction = "row" },
            ui.Icon({ name = "clock", size = 44 }),
            ui.Text({ text = "34/39", size = 14, tabular_nums = true }),
        }),
        ui.View({
            style = { direction = "row", align = "center" },
            ui.Icon({ name = "clock", size = 12 }),
            ui.Text({ text = "plain", size = 14 }),
        }),
    })
end
"#;

    let engine = EngineBuilder::new(EngineConfig {
        admission: Admission::new(Limits::default()).expect("limits"),
        platform: Platform::Android,
        renderer: Some(default_renderer()),
        debug: false,
    })
    .grant_policy(GrantPolicy::deny_all())
    .vm_factory(LuauFactory::new())
    .text_port(measurer.clone())
    .batch_sink(sink.clone())
    .observer(Arc::new(NoopObserver))
    .clock(Arc::new(ManualClock::new()))
    .plugin(Components)
    .plugin(BundledAssets::new(build_pack(source)))
    .provider(BundledAssets::PROVIDER)
    .build()
    .expect("build engine");

    let mut manual: Manual = engine.manual();
    let loaded = manual
        .handle
        .load_bundle(&BTreeMap::new())
        .expect("load bundle");
    let mount = manual
        .handle
        .mount_with_grants(
            MountRequest {
                surface: SurfaceId(1),
                kind: MountKind::Ui,
                bundle: loaded,
                env: env_with_insets(),
                input: None,
            },
            GrantSet::default(),
        )
        .expect("mount");
    let target = Target {
        surface: mount.surface,
        mount_gen: mount.mount_gen,
        attachment: AttachmentId(1),
    };
    manual
        .handle
        .send(ToEngine::Control(Control {
            target,
            kind: ControlKind::Attach,
            seen: Rev(0),
        }))
        .expect("attach");
    manual
        .handle
        .send(ToEngine::Env(EnvUpdate {
            target,
            env_rev: EnvRev(1),
            env: env_with_insets(),
        }))
        .expect("env");
    manual.settle();

    let snap = sink
        .take(target)
        .into_iter()
        .find_map(|m| match m {
            ToRenderer::Snapshot(s) => Some(s),
            _ => None,
        })
        .expect("expected snapshot");
    // Root(0), Row1(1), Icon44(2), Text1(3), Row2(4), Icon12(5), Text2(6).
    assert_eq!(snap.nodes.len(), 7);
    // At density 2.0: size=44 -> 88x88px, size=12 -> 24x24px, sibling Text starts at x=88 and x=24.
    assert_eq!((snap.nodes[2].rect.w, snap.nodes[2].rect.h), (88, 88));
    assert_eq!(snap.nodes[3].rect.x, 88);
    assert_eq!((snap.nodes[5].rect.w, snap.nodes[5].rect.h), (24, 24));
    assert_eq!(snap.nodes[6].rect.x, 24);

    let seen = lock(&measurer.seen);
    assert!(
        seen.iter().any(|(text, tnum)| text == "34/39" && *tnum),
        "expected tabular_nums=true in TextPort request for 34/39, got {seen:?}"
    );
    assert!(
        seen.iter().any(|(text, tnum)| text == "plain" && !*tnum),
        "expected tabular_nums=false in TextPort request for plain, got {seen:?}"
    );
}

#[test]
fn tabs_bar_visible_hides_chrome_without_unmounting_scroll_content() {
    let sink = Arc::new(Sink::default());
    let source = r#"
local ui = require("@perigee/std")

return function()
    local bar_visible, set_bar_visible = ui.signal(true)
    return ui.Tabs({
        labels = "A|B",
        selected = "A",
        bar_visible = bar_visible,
        style = { grow = 1, width = "100%", height = "100%" },
        ui.Scroll({
            style = { grow = 1, width = "100%" },
            on_scroll = function(_e) end,
            ui.View({
                style = { height = 2000 },
                ui.Button({
                    label = "ToggleBar",
                    on_press = function()
                        set_bar_visible(not bar_visible())
                    end,
                }),
            }),
        }),
    })
end
"#;

    let engine = EngineBuilder::new(EngineConfig {
        admission: Admission::new(Limits::default()).expect("limits"),
        platform: Platform::Android,
        renderer: Some(default_renderer()),
        debug: false,
    })
    .grant_policy(GrantPolicy::deny_all())
    .vm_factory(LuauFactory::new())
    .text_port(Arc::new(FakeMeasurer::default()))
    .batch_sink(sink.clone())
    .observer(Arc::new(NoopObserver))
    .clock(Arc::new(ManualClock::new()))
    .plugin(Components)
    .plugin(BundledAssets::new(build_pack(source)))
    .provider(BundledAssets::PROVIDER)
    .build()
    .expect("build engine");

    let mut manual: Manual = engine.manual();
    let loaded = manual
        .handle
        .load_bundle(&BTreeMap::new())
        .expect("load bundle");
    let mount = manual
        .handle
        .mount_with_grants(
            MountRequest {
                surface: SurfaceId(1),
                kind: MountKind::Ui,
                bundle: loaded,
                env: env_with_insets(),
                input: None,
            },
            GrantSet::default(),
        )
        .expect("mount");
    let target = Target {
        surface: mount.surface,
        mount_gen: mount.mount_gen,
        attachment: AttachmentId(1),
    };
    manual
        .handle
        .send(ToEngine::Control(Control {
            target,
            kind: ControlKind::Attach,
            seen: Rev(0),
        }))
        .expect("attach");
    manual
        .handle
        .send(ToEngine::Env(EnvUpdate {
            target,
            env_rev: EnvRev(1),
            env: env_with_insets(),
        }))
        .expect("env");
    manual.settle();

    let snap = sink
        .take(target)
        .into_iter()
        .find_map(|m| match m {
            ToRenderer::Snapshot(s) => Some(s),
            _ => None,
        })
        .expect("initial snapshot");
    let tabs_id = snap.nodes[0].id;
    let scroll_id = snap.nodes[1].id;
    let initial_tabs_h = snap.nodes[0].rect.h;
    let initial_scroll_h = snap.nodes[1].rect.h;
    // With tabs.bar bottom inset = 56dp (112px at density 2.0), Scroll sits 112px shorter than Tabs.
    assert_eq!(initial_tabs_h - initial_scroll_h, 112);
    let button = snap
        .nodes
        .iter()
        .find(|n| n.events.contains(components::button::ON_PRESS))
        .expect("toggle button");
    let (button_id, button_gen) = (button.id, button.binding_gen);

    manual
        .handle
        .send(ToEngine::Ack(Ack {
            target,
            rev: snap.rev,
        }))
        .expect("ack");
    manual.settle();

    // Press ToggleBar -> bar_visible becomes false.
    manual
        .handle
        .send(ToEngine::Event(perigee_types::wire::Event {
            target,
            node: button_id,
            binding_gen: button_gen,
            observed_rev: snap.rev,
            seq: 1,
            name: components::button::ON_PRESS,
            payload: BTreeMap::new(),
        }))
        .expect("press toggle");
    manual.settle();

    let batch = sink
        .take(target)
        .into_iter()
        .find_map(|m| match m {
            ToRenderer::Batch(b) => Some(b),
            _ => None,
        })
        .expect("expected incremental batch, not remount");

    // Verify no nodes were destroyed/recreated, bar_visible=false was set on Tabs, and Scroll expanded by 112px.
    assert!(
        !batch
            .ops
            .iter()
            .any(|op| matches!(op, Op::Create { .. } | Op::Remove { .. })),
        "toggling bar_visible must never unmount/recreate content: {:?}",
        batch.ops
    );
    assert!(batch.ops.iter().any(|op| {
        matches!(
            op,
            Op::Set { id, props }
                if *id == tabs_id && props.get(&components::tabs::BAR_VISIBLE) == Some(&PropValue::Bool(false))
        )
    }));
    let new_scroll_rect = batch
        .ops
        .iter()
        .find_map(|op| match op {
            Op::Place { id, rect, .. } if *id == scroll_id => Some(*rect),
            _ => None,
        })
        .expect("expected updated scroll rect");
    assert_eq!(new_scroll_rect.h, initial_tabs_h);
}
