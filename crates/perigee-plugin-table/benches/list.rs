//! One row of 10,000 changes on a screen that shows the first 100 that pass a filter, in order.
//! The time is the whole engine work, from the change to the batch for the renderer.
//!
//! `cargo bench -p perigee-plugin-table --bench list`

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use perigee_builtins::{BundledAssets, Components, components};
use perigee_core::{
    Admission, BatchSink, EngineBuilder, EngineConfig, Limits, Manual, MountEvent, MountId,
    MountKind, MountRequest, Observer, Renderer, SinkError,
};
use perigee_luau::LuauFactory;
use perigee_pack::{PackSource, bundle};
use perigee_plugin_table::TablePlugin;
use perigee_test::{FakeMeasurer, ManualClock};
use perigee_types::env::Metrics;
use perigee_types::pack::{PackKind, PackManifest};
use perigee_types::schema::{Kind, Platform, ProviderSpec};
use perigee_types::wire::{Ack, Control, ControlKind, EnvUpdate, Target, ToEngine, ToRenderer};
use perigee_types::{AttachmentId, Env, EnvRev, Rev, SurfaceId, Value, Version};

const ROWS: usize = 10_000;
const EDITS: usize = 200;

const SHARED: &str = r#"
local ui = require("@perigee/std")
local rows = table.create(ROWS)
for i = 1, ROWS do
    local k = (i * 7919) % 100003
    rows[i] = { id = i, title = `Card {k}`, body = `Some longer body text, number {k}.`, due = k, done = k % 3 == 0 }
end
local function list(each)
    return ui.View({
        ui.For({
            each = each,
            key = function(row) return row.id end,
            render = function(row)
                return ui.View({
                    ui.Text({ text = function() return row().title end }),
                    ui.Text({ text = function() return row().body end }),
                    ui.Text({ text = function() return `Due {row().due}` end }),
                })
            end,
        }),
    })
end
"#;

const LUAU: &str = r#"
return function(input)
    local all, set_all = ui.signal(rows)
    ui.effect(function()
        local edit = input()
        if edit then
            local next = table.clone(ui.untrack(all))
            next[edit.id] = table.clone(next[edit.id])
            next[edit.id].title = edit.title
            set_all(next)
        end
    end)
    return list(function()
        local out = {}
        for _, row in all() do
            if not row.done then table.insert(out, row) end
        end
        table.sort(out, function(a, b) return a.due < b.due end)
        return table.move(out, 1, 100, 1, table.create(100))
    end)
end
"#;

const TABLE: &str = r#"
local tables = require("@perigee/table")
return function(input)
    local t = tables.create({ key = "id", fields = {
        id = "number", title = "string", body = "string", due = "number", done = "boolean",
    } })
    for from = 1, ROWS, 1000 do
        t:upsert({ rows = table.move(rows, from, from + 999, 1, {}) })
    end
    local state = t:watch()
    ui.effect(function()
        local edit = input()
        if edit then t:upsert({ rows = { { id = edit.id, title = edit.title } } }) end
    end)
    return list(function()
        state.value()
        return t:query({
            where = { { field = "done", op = "eq", value = false } },
            sort = { { field = "due" } },
            limit = 100,
        }).rows
    end)
end
"#;

#[derive(Default)]
struct Sink(Mutex<Vec<Vec<u8>>>);

impl BatchSink for Sink {
    fn deliver(&self, _: Target, message: Vec<u8>) -> Result<(), SinkError> {
        self.0.lock().expect("sink").push(message);
        Ok(())
    }
}

struct Faults;

impl Observer for Faults {
    fn notify(&self, _: MountId, event: MountEvent) {
        if let MountEvent::Failed { fault, .. } = event {
            panic!("{fault}");
        }
    }
}

fn renderer() -> Renderer {
    let specs = components::components();
    let controls = specs.iter().map(|spec| ProviderSpec {
        id: format!("{}.test", spec.name).into(),
        design: "@test/design".into(),
        component: spec.name.clone(),
        fingerprint: spec.fingerprint,
        behaviors: spec.behaviors.clone(),
        variants: (spec.variants.iter())
            .filter_map(|it| spec.props.iter().find(|prop| prop.id == it.prop))
            .filter_map(|prop| match &prop.kind {
                Kind::Choice(names) => Some(names.clone()),
                _ => None,
            })
            .flatten()
            .collect(),
    });
    Renderer {
        controls: controls.collect(),
        design: Some("@test/design".into()),
        overrides: BTreeMap::new(),
    }
}

fn env() -> Env {
    Env {
        viewport_px: (1080, 2400),
        metrics: Arc::new(Metrics::default()),
        ..Env::default()
    }
}

fn pack(script: &str) -> Vec<u8> {
    let range = |text: &str| text.parse().expect("a range");
    let names = |names: &[&str]| {
        (names.iter())
            .map(|name| ((*name).to_owned(), range("1.0..2.0")))
            .collect::<BTreeMap<_, _>>()
    };
    let manifest = PackManifest {
        id: "app".to_owned(),
        version: Version::new(1, 0),
        kind: PackKind::Code,
        entry: Some("main.luau".to_owned()),
        api: range("0.1..1.0"),
        sdk: range("0.1..1.0"),
        std: range("0.1..1.0"),
        components: names(&["@perigee/view", "@perigee/text"]),
        platform_components: Default::default(),
        optional_components: Default::default(),
        modules: names(&["@perigee/table"]),
        optional: BTreeMap::new(),
        grants: vec![],
        codegen: Default::default(),
        files: vec![],
    };
    let source = format!("{SHARED}{script}").replace("ROWS", &ROWS.to_string());
    let files = vec![("main.luau".to_owned(), source.into_bytes())];
    bundle("app", vec![PackSource { manifest, files }]).encode()
}

/// Answers like a renderer. Returns how many nodes or changes came.
fn acknowledge(sink: &Sink, engine: &mut Manual, target: Target) -> usize {
    let messages = std::mem::take(&mut *sink.0.lock().expect("sink"));
    let mut size = 0;
    for message in messages {
        let rev = match ToRenderer::decode(&message).expect("a message") {
            ToRenderer::Snapshot(snapshot) => {
                size += snapshot.nodes.len();
                snapshot.rev
            }
            ToRenderer::Batch(batch) => {
                size += batch.ops.len();
                batch.rev
            }
        };
        (engine.handle.send(ToEngine::Ack(Ack { target, rev }))).expect("ack");
    }
    engine.settle();
    size
}

#[expect(
    clippy::disallowed_methods,
    reason = "a benchmark measures real time, not the engine's clock"
)]
fn measure(name: &str, script: &str) {
    let sink = Arc::new(Sink::default());
    let limits = Limits {
        ui_heap_bytes: 64 << 20,
        host_heap_bytes: 128 << 20,
        ..Limits::default()
    };
    let mut engine = EngineBuilder::new(EngineConfig {
        admission: Admission::new(limits).expect("limits"),
        platform: Platform::Android,
        renderer: Some(renderer()),
        debug: false,
    })
    .vm_factory(LuauFactory::new())
    .text_port(Arc::new(FakeMeasurer::default()))
    .batch_sink(sink.clone())
    .observer(Arc::new(Faults))
    .clock(Arc::new(ManualClock::new()))
    .plugin(Components)
    .plugin(BundledAssets::new(pack(script)))
    .plugin(TablePlugin::default())
    .provider(BundledAssets::PROVIDER)
    .build()
    .expect("engine")
    .manual();
    let bundle = (engine.handle.load_bundle(&BTreeMap::new())).expect("bundle");
    let request = MountRequest {
        surface: SurfaceId(1),
        kind: MountKind::Ui,
        bundle,
        env: env(),
        input: None,
    };
    let mount = engine.handle.mount(request).expect("mount");
    let target = Target {
        surface: mount.surface,
        mount_gen: mount.mount_gen,
        attachment: AttachmentId(1),
    };
    let attach = Control {
        target,
        kind: ControlKind::Attach,
        seen: Rev(0),
    };
    (engine.handle.send(ToEngine::Control(attach))).expect("attach");
    let env = EnvUpdate {
        target,
        env_rev: EnvRev(1),
        env: env(),
    };
    engine.handle.send(ToEngine::Env(env)).expect("env");
    engine.settle();

    // Rows on the page, found the way the scripts find them.
    let mut shown: Vec<_> = (1..=ROWS)
        .map(|id| ((id * 7919) % 100_003, id))
        .filter(|(due, _)| due % 3 != 0)
        .collect();
    shown.sort_unstable();
    assert!(acknowledge(&sink, &mut engine, target) >= 400, "no list");
    let mut ops = 0;
    let mut times = Vec::with_capacity(EDITS);
    for edit in 0..EDITS {
        let input = Value::record([
            ("id", Value::Number(shown[edit * 7 % 100].1 as f64)),
            ("title", Value::Str(format!("Edit {edit}"))),
        ]);
        let since = Instant::now();
        engine.handle.update_input(mount, input).expect("input");
        engine.settle();
        times.push(since.elapsed());
        ops += acknowledge(&sink, &mut engine, target);
    }
    times.sort_unstable();
    let median = times[EDITS / 2].as_secs_f64() * 1e6;
    println!(
        "{name:32} {median:9.1} µs   {:.1} ops",
        ops as f64 / EDITS as f64
    );
}

fn main() {
    println!("one edit, {ROWS} rows, 100 shown");
    measure("rows in Luau", LUAU);
    measure("rows in a table", TABLE);
}
