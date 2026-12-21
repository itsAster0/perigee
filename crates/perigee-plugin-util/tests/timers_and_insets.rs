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
    fn notify(&self, _mount: MountId, _event: MountEvent) {}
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
            controls: BTreeMap::from([(
                "image".to_owned(),
                ControlMetrics {
                    min_width: 48.0,
                    min_height: 48.0,
                    ..ControlMetrics::default()
                },
            )]),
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
