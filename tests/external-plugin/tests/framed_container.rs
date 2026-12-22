//! Outside-workspace plugin test verifying that third-party framed containers declare
//! delimited chrome activation through the public schema and SDK without any metric-name
//! special case in the layout engine.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use perigee_builtins::{Components, components};
use perigee_core::{
    Admission, BatchSink, EngineBuilder, EngineConfig, EngineHandle, Limits, Manual, MountEvent,
    MountId, MountKind, MountRequest, Observer as MountObserver, Renderer, SinkError,
};
use perigee_luau::LuauFactory;
use perigee_pack::{BundleSnapshot, PackSource, bundle};
use perigee_sdk::{
    BundleProvider, BundleRequest, GrantSet, Plugin, PluginError, ProviderError, Registrar,
    RegistryBuilder, RegistryError, SDK_VERSION,
};
use perigee_test::{FakeMeasurer, ManualClock, Mirror};
use perigee_types::env::{ControlMetrics, Metrics};
use perigee_types::geometry::Edges;
use perigee_types::pack::{Candidate, PackKind, PackManifest};
use perigee_types::schema::{
    A11yRole, A11ySpec, ChildRule, ComponentSpec, ContainerFrame, FrameWhen, Kind, Measure,
    Platform, PropSet, PropSpec, ProviderSpec,
};
use perigee_types::shared::Group;
use perigee_types::wire::{
    Ack, Control, ControlKind, EnvUpdate, Event, NodeRecord, Target, ToEngine, ToRenderer,
};
use perigee_types::{
    AttachmentId, Env, EnvRev, EventId, PropId, PropValue, PxRect, Rev, SurfaceId, Version,
    VersionRange,
};

const SEGMENTED_BAR_NAME: &str = "@example/segmented-bar";
const SEGMENTED_BAR_METRIC: &str = "segmented.bar";
const SEGMENTED_BAR_ITEMS: PropId = PropId(1);
const SEGMENTED_BAR_FP: u64 = 0x1122_3344_5566_7788;

const PLAIN_TABS_METRIC_NAME: &str = "@example/plain-tabs-metric";
const PLAIN_TABS_METRIC_TITLE: PropId = PropId(1);
const PLAIN_TABS_METRIC_FP: u64 = 0x2233_4455_6677_8899;

const SEGMENTED_LUAU: &str = r#"--!strict
local component = require("@perigee/component")

export type SegmentedBarProps = {
	read items: component.Value<string>?,
	read style: component.Value<{ read grow: number? }>?,
	[number]: component.Child,
}

export type PlainTabsMetricProps = {
	read title: component.Value<string>?,
	read style: component.Value<{ read grow: number? }>?,
	[number]: component.Child,
}

return table.freeze({
	SegmentedBar = component.define({
		name = "@example/segmented-bar",
		fingerprint = "1122334455667788",
		children = "many",
		props = {
			items = { 1 },
		},
		required = {},
		style = {
			grow = { 33030 },
		},
		a11y = {},
		events = {},
	}) :: (SegmentedBarProps) -> component.Node,
	PlainTabsMetric = component.define({
		name = "@example/plain-tabs-metric",
		fingerprint = "2233445566778899",
		children = "many",
		props = {
			title = { 1 },
		},
		required = {},
		style = {
			grow = { 33030 },
		},
		a11y = {},
		events = {},
	}) :: (PlainTabsMetricProps) -> component.Node,
})
"#;

fn segmented_bar_spec() -> ComponentSpec {
    ComponentSpec {
        name: SEGMENTED_BAR_NAME.into(),
        version: Version::new(1, 0),
        fingerprint: SEGMENTED_BAR_FP,
        groups: vec![Group::Container, Group::Item],
        props: vec![
            PropSpec::new(SEGMENTED_BAR_ITEMS.0, "items", Kind::Str)
                .default(PropValue::Str("".into())),
        ],
        events: vec![],
        children: ChildRule::Many,
        measure: Measure::FramedContainer(ContainerFrame {
            metric: SEGMENTED_BAR_METRIC.into(),
            when: Some(FrameWhen::Delimited {
                prop: SEGMENTED_BAR_ITEMS,
                delimiters: vec![";".into(), "/".into()],
            }),
            by: None,
            edge_to_edge: None,
            visible: None,
            refine: None,
            over: None,
        }),
        a11y: A11ySpec {
            role: A11yRole::None,
            name_from: None,
        },
        platforms: vec![Platform::Android, Platform::Ios],
        behaviors: vec!["segmented".into()],
        variants: None,
        grants: vec![],
    }
}

fn plain_tabs_metric_spec() -> ComponentSpec {
    ComponentSpec {
        name: PLAIN_TABS_METRIC_NAME.into(),
        version: Version::new(1, 0),
        fingerprint: PLAIN_TABS_METRIC_FP,
        groups: vec![Group::Container, Group::Item],
        props: vec![
            PropSpec::new(PLAIN_TABS_METRIC_TITLE.0, "title", Kind::Str)
                .default(PropValue::Str("".into())),
        ],
        events: vec![],
        children: ChildRule::Many,
        measure: Measure::FramedContainer(ContainerFrame {
            metric: "tabs.bar".into(),
            when: Some(FrameWhen::Present(PLAIN_TABS_METRIC_TITLE)),
            by: None,
            edge_to_edge: None,
            visible: None,
            refine: None,
            over: None,
        }),
        a11y: A11ySpec {
            role: A11yRole::None,
            name_from: None,
        },
        platforms: vec![Platform::Android, Platform::Ios],
        behaviors: vec!["plain_bar".into()],
        variants: None,
        grants: vec![],
    }
}

struct SegmentedPlugin;

impl Plugin for SegmentedPlugin {
    fn id(&self) -> &str {
        "@example/segmented"
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar<'_>) -> Result<(), PluginError> {
        registrar.component(segmented_bar_spec());
        registrar.component(plain_tabs_metric_spec());
        registrar.script(SEGMENTED_LUAU);
        Ok(())
    }
}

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
struct NoopObserver;

impl MountObserver for NoopObserver {
    fn notify(&self, _mount: MountId, _event: MountEvent) {}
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

fn provider_for(spec: &ComponentSpec) -> ProviderSpec {
    ProviderSpec {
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
    }
}

fn renderer_with_segmented() -> Renderer {
    let mut specs = components::components();
    specs.push(segmented_bar_spec());
    specs.push(plain_tabs_metric_spec());
    Renderer {
        controls: specs.iter().map(provider_for).collect(),
        design: Some("@test/design".into()),
        overrides: BTreeMap::new(),
    }
}

fn env_with_metrics(include_segmented: bool) -> Env {
    let button = ControlMetrics {
        min_width: 58.0,
        min_height: 40.0,
        ..ControlMetrics::default()
    };
    let mut controls: BTreeMap<String, ControlMetrics> = [
        "button.filled",
        "button.tonal",
        "button.outlined",
        "button.plain",
    ]
    .into_iter()
    .map(|name| (name.to_owned(), button))
    .collect();
    controls.insert(
        "tabs.bar".to_owned(),
        ControlMetrics {
            inset: Edges {
                start: 0.0,
                top: 0.0,
                end: 0.0,
                bottom: 80.0,
            },
            min_width: 0.0,
            min_height: 80.0,
        },
    );
    if include_segmented {
        controls.insert(
            SEGMENTED_BAR_METRIC.to_owned(),
            ControlMetrics {
                inset: Edges {
                    start: 0.0,
                    top: 52.0,
                    end: 0.0,
                    bottom: 0.0,
                },
                min_width: 0.0,
                min_height: 52.0,
            },
        );
    }
    Env {
        viewport_px: (360, 640),
        density: 1.0,
        metrics: Arc::new(Metrics {
            generation: 1,
            controls,
        }),
        ..Env::default()
    }
}

fn make_bundle(id: &str, src: &str) -> Candidate {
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
        modules: BTreeMap::new(),
        optional: BTreeMap::new(),
        grants: vec![],
        codegen: Default::default(),
        files: vec![],
    };
    bundle(
        id,
        vec![PackSource {
            manifest,
            files: vec![("main.luau".to_owned(), src.as_bytes().to_vec())],
        }],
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
}

impl Client {
    fn mount_and_attach(
        engine: &mut Manual,
        sink: &Arc<Sink>,
        bundle: &Arc<BundleSnapshot>,
        surface: u32,
        env: Env,
    ) -> Self {
        let mount: MountId = engine
            .handle
            .mount_with_grants(
                MountRequest {
                    surface: SurfaceId(surface),
                    kind: MountKind::Ui,
                    bundle: bundle.clone(),
                    env: env.clone(),
                    input: None,
                },
                GrantSet::default(),
            )
            .expect("mount");
        let mut client = Self {
            handle: engine.handle.clone(),
            target: Target {
                surface: mount.surface,
                mount_gen: mount.mount_gen,
                attachment: AttachmentId(1),
            },
            mirror: Mirror::default(),
            rev: Rev(0),
            env_rev: EnvRev(1),
            sink: sink.clone(),
            seq: 0,
        };
        client
            .handle
            .send(ToEngine::Control(Control {
                target: client.target,
                kind: ControlKind::Attach,
                seen: client.rev,
            }))
            .expect("attach");
        client
            .handle
            .send(ToEngine::Env(EnvUpdate {
                target: client.target,
                env_rev: client.env_rev,
                env,
            }))
            .expect("env");
        engine.settle();
        client.publish();
        engine.settle();
        client
    }

    fn publish(&mut self) -> usize {
        let messages = self.sink.take(self.target);
        let count = messages.len();
        for message in messages {
            match message {
                ToRenderer::Snapshot(snapshot) => {
                    self.mirror = Mirror::from_snapshot(&snapshot.nodes);
                    self.rev = snapshot.rev;
                }
                ToRenderer::Batch(batch) => {
                    assert_eq!(batch.base_rev, self.rev);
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

    fn find_button(&self, label: &str) -> NodeRecord {
        self.mirror
            .records()
            .into_iter()
            .find(|node| {
                matches!(
                    node.props.get(&components::button::LABEL),
                    Some(PropValue::Str(text)) if text == label
                )
            })
            .unwrap_or_else(|| panic!("missing button `{label}`"))
    }

    fn find_text(&self, exact: &str) -> NodeRecord {
        self.mirror
            .records()
            .into_iter()
            .find(|node| {
                matches!(
                    node.props.get(&components::text::TEXT),
                    Some(PropValue::Str(text)) if text == exact
                )
            })
            .unwrap_or_else(|| panic!("missing text `{exact}`"))
    }

    fn parent_rect_of_text(&self, exact: &str) -> PxRect {
        let text = self.find_text(exact);
        self.mirror
            .records()
            .into_iter()
            .find(|node| Some(node.id) == text.parent)
            .unwrap_or_else(|| panic!("missing parent view for `{exact}`"))
            .rect
    }

    fn press(&mut self, engine: &mut Manual, label: &str) {
        let button = self.find_button(label);
        self.seq += 1;
        self.handle
            .send(ToEngine::Event(Event {
                target: self.target,
                node: button.id,
                binding_gen: button.binding_gen,
                observed_rev: self.rev,
                name: EventId(1),
                seq: self.seq,
                payload: PropSet::new(),
            }))
            .expect("press");
        engine.settle();
        self.publish();
        engine.settle();
    }
}

#[test]
fn outside_plugin_delimited_framed_container_end_to_end() {
    let offer = Offer::default();

    // 1. SDK registry collects and checks the outside container's declared metric.
    let registry = RegistryBuilder::new(Platform::Android)
        .plugin(Arc::new(SegmentedPlugin))
        .plugin(Arc::new(offer.clone()))
        .bundles_from("@test/offer")
        .renderer(Renderer {
            controls: vec![
                provider_for(&segmented_bar_spec()),
                provider_for(&plain_tabs_metric_spec()),
            ],
            design: Some("@test/design".into()),
            overrides: BTreeMap::new(),
        })
        .build()
        .expect("registry");
    let selection = registry.selection().expect("selection");
    let required = selection.required_metrics(registry.components());
    assert!(required.contains(SEGMENTED_BAR_METRIC));
    assert!(required.contains("tabs.bar"));

    let missing_env = env_with_metrics(false);
    let err = selection
        .check_metrics(registry.components(), &missing_env.metrics)
        .expect_err("missing segmented.bar must fail check_metrics");
    assert!(
        matches!(err, RegistryError::MissingMetric { ref metric, .. } if metric == SEGMENTED_BAR_METRIC),
        "unexpected error: {err:?}"
    );
    let full_env = env_with_metrics(true);
    selection
        .check_metrics(registry.components(), &full_env.metrics)
        .expect("complete metrics pass");

    // 2. End-to-end Luau + engine + layout for `@example/segmented-bar`.
    let clock = Arc::new(ManualClock::new());
    let sink = Arc::new(Sink::default());
    let mut engine = EngineBuilder::new(EngineConfig {
        admission: Admission::new(Limits::default()).expect("limits"),
        platform: Platform::Android,
        renderer: Some(renderer_with_segmented()),
        debug: true,
    })
    .vm_factory(LuauFactory::new())
    .plugin(Components)
    .plugin(SegmentedPlugin)
    .plugin(offer.clone())
    .provider("@test/offer")
    .text_port(Arc::new(FakeMeasurer::default()))
    .batch_sink(sink.clone())
    .observer(Arc::new(NoopObserver))
    .clock(clock)
    .build()
    .expect("engine")
    .manual();

    let src = r#"--!strict
local ui = require("@perigee/std")
local segmented = require("@example/segmented")

return function()
    local items, set_items = ui.signal(" ; ; ")
    return segmented.SegmentedBar({
        items = items,
        ui.View({
            style = { grow = 1 },
            ui.Text({ text = "Body" }),
            ui.Button({
                label = "SetSlashesOnly",
                on_press = function() set_items(" / / ") end,
            }),
            ui.Button({
                label = "SetTwoItems",
                on_press = function() set_items("Overview ; Details") end,
            }),
            ui.Button({
                label = "SetSlashItems",
                on_press = function() set_items("One / Two") end,
            }),
            ui.Button({
                label = "SetPrecedenceItem",
                on_press = function() set_items("/;/") end,
            }),
            ui.Button({
                label = "Clear",
                on_press = function() set_items(";;;") end,
            }),
        }),
    })
end
"#;

    offer.set(make_bundle("segmented-screen", src));
    let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");
    let mut client = Client::mount_and_attach(&mut engine, &sink, &bundle, 1, full_env.clone());

    let full = PxRect {
        x: 0,
        y: 0,
        w: 360,
        h: 640,
    };
    let with_bar = PxRect {
        x: 0,
        y: 52,
        w: 360,
        h: 588,
    };

    // Initial `" ; ; "` has only delimiters and whitespace -> no 52dp top inset.
    assert_eq!(client.parent_rect_of_text("Body"), full);

    // `" / / "` also reserves no top inset.
    client.press(&mut engine, "SetSlashesOnly");
    assert_eq!(client.parent_rect_of_text("Body"), full);

    // `"Overview ; Details"` reserves the 52dp top inset.
    client.press(&mut engine, "SetTwoItems");
    assert_eq!(client.parent_rect_of_text("Body"), with_bar);

    // `"One / Two"` falls back to `/` delimiter and reserves the 52dp top inset.
    client.press(&mut engine, "SetSlashItems");
    assert_eq!(client.parent_rect_of_text("Body"), with_bar);

    // `"/;/"` picks `;` over `/` (delimiters in priority order), yielding two `"/"` items.
    client.press(&mut engine, "SetPrecedenceItem");
    assert_eq!(client.parent_rect_of_text("Body"), with_bar);

    // `";;;"` clears the chrome inset back to 0.
    client.press(&mut engine, "Clear");
    assert_eq!(client.parent_rect_of_text("Body"), full);

    // 3. Outside component with metric `"tabs.bar"` and `FrameWhen::Present` does NOT get
    //    special-cased delimited parsing: `"|||"` is non-blank so it reserves the 80dp bar.
    let plain_src = r#"--!strict
local ui = require("@perigee/std")
local segmented = require("@example/segmented")

return function()
    return segmented.PlainTabsMetric({
        title = "|||",
        ui.View({
            style = { grow = 1 },
            ui.Text({ text = "PlainBody" }),
        }),
    })
end
"#;
    offer.set(make_bundle("plain-tabs-metric-screen", plain_src));
    let plain_bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");
    let plain_client = Client::mount_and_attach(&mut engine, &sink, &plain_bundle, 2, full_env);
    assert_eq!(
        plain_client.parent_rect_of_text("PlainBody"),
        PxRect {
            x: 0,
            y: 0,
            w: 360,
            h: 560,
        },
        "`FrameWhen::Present` with metric `tabs.bar` must treat `|||` as active"
    );
}
