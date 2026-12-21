//! End-to-end M1.5 gate suite run from outside the workspace against the public SDK,
//! generated module bindings, real Luau VM (`LuauFactory`), `WorkPlugin`, and `AndroidOnlyPlugin`.
//!
//! Zero `thread::sleep`, `Instant::now`, or `SystemTime::now`.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use example_chip::modules::Update as StreamUpdate;
use example_chip::{
    ANDROID_EVENTS_MODULE, AndroidOnlyPlugin, Chips, CounterGate, FakeService, PlayerPlugin,
    SubmitBehavior, WorkLatch, WorkPlugin, components as chip_components,
};
use perigee_builtins::{Components, components};
use perigee_core::{
    Admission, BatchSink, BuildError, EngineBuilder, EngineConfig, EngineHandle, HeadlessRequest,
    Limits, LoadError, Manual, MountEvent, MountId, MountKind, MountRequest,
    Observer as MountObserver, Refused, Renderer, SinkError,
};
use perigee_luau::LuauFactory;
use perigee_pack::{BundleSnapshot, PackError, PackSource, bundle};
use perigee_sdk::{
    BundleProvider, BundleRequest, Call, ContextScope, DeliveryClosed, GrantSet, LifecycleEvent,
    Module, ModuleFactory, Observer as SdkObserver, PendingWork, Plugin, PluginError,
    ProviderError, Registrar, RegistryBuilder, RegistryError, Reply, SDK_VERSION, StreamSendError,
};
use perigee_test::{FakeMeasurer, ManualClock, Mirror};
use perigee_types::env::{ControlMetrics, Metrics};
use perigee_types::error::FaultCode;
use perigee_types::pack::{Candidate, PackKind, PackManifest};
use perigee_types::schema::{ComponentSpec, Kind, Platform, PropSet, ProviderSpec};
use perigee_types::wire::{
    Ack, Control, ControlKind, EnvUpdate, Event, NodeRecord, Target, ToEngine, ToRenderer,
};
use perigee_types::{
    AttachmentId, Env, EnvRev, EventId, Fault, HostEvent, ModuleFault, ModuleLimits, ModuleOpSpec,
    ModuleSpec, OpId, OpMode, PropValue, Rev, SessionGen, SurfaceId, Value, Version, VersionRange,
};

const SAVE_PANEL_LUAU: &str = include_str!("../../extension-host/lua/save_panel.luau");
const LIVE_STATUS_LUAU: &str = include_str!("../../extension-host/lua/live_status.luau");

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
        "@example/test-observer"
    }

    fn on_fault(&self, fault: Fault) {
        lock(&self.faults).push(fault);
    }

    fn on_lifecycle(&self, event: LifecycleEvent) {
        lock(&self.lifecycle).push(event);
    }
}

struct ObserverPlugin(Arc<dyn SdkObserver>, &'static str);

impl Plugin for ObserverPlugin {
    fn id(&self) -> &str {
        self.1
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar<'_>) -> Result<(), PluginError> {
        registrar.observer(self.0.clone());
        Ok(())
    }
}

struct FailingObserver {
    calls: Arc<AtomicUsize>,
}

impl SdkObserver for FailingObserver {
    fn id(&self) -> &str {
        "@example/failing-observer"
    }

    fn on_fault(&self, _fault: Fault) {
        self.calls.fetch_add(1, Ordering::AcqRel);
        panic!("observer panic with SECRET_TOKEN_99999");
    }

    fn on_lifecycle(&self, _event: LifecycleEvent) {
        self.calls.fetch_add(1, Ordering::AcqRel);
        panic!("lifecycle observer panic");
    }
}

fn controls_with(include_chip: bool) -> Renderer {
    let mut specs = components::components();
    if include_chip {
        specs.extend(chip_components::components());
    }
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

fn env_with_viewport(width: i32, height: i32) -> Env {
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
        viewport_px: (width, height),
        metrics: Arc::new(Metrics {
            generation: 1,
            controls: names.map(|name| (name.to_owned(), button)).into(),
        }),
        ..Env::default()
    }
}

fn default_env() -> Env {
    env_with_viewport(400, 800)
}

fn make_bundle(
    id: &str,
    files: &[(&str, &str)],
    required_modules: &[&str],
    optional_modules: &[&str],
) -> Candidate {
    let range = |text: &str| text.parse().expect("valid version range");
    let mut manifest = PackManifest {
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
        modules: required_modules
            .iter()
            .map(|name| ((*name).to_owned(), range("1.0..2.0")))
            .collect(),
        optional: optional_modules
            .iter()
            .map(|name| ((*name).to_owned(), range("1.0..2.0")))
            .collect(),
        grants: if required_modules.contains(&"@example/work")
            || optional_modules.contains(&"@example/work")
        {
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
    manifest.files.clear();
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

    fn find_by_label(&self, label: &str) -> Option<NodeRecord> {
        self.records().into_iter().find(|node| {
            matches!(
                node.props.get(&components::button::LABEL),
                Some(PropValue::Str(text)) if text == label
            )
        })
    }

    fn press_event(&mut self, node: &NodeRecord) -> Event {
        self.seq += 1;
        Event {
            target: self.target,
            node: node.id,
            binding_gen: node.binding_gen,
            observed_rev: self.rev,
            name: EventId(1),
            seq: self.seq,
            payload: PropSet::new(),
        }
    }

    fn press(&mut self, label: &str) {
        let node = self
            .find_by_label(label)
            .unwrap_or_else(|| panic!("no button labeled `{label}` in {:?}", self.texts()));
        let event = self.press_event(&node);
        self.handle.send(ToEngine::Event(event)).expect("press");
    }
}

fn show(
    engine: &mut Manual,
    sink: &Arc<Sink>,
    bundle: &Arc<BundleSnapshot>,
    surface: u32,
) -> Client {
    let mount = engine
        .handle
        .mount_with_grants(
            MountRequest {
                surface: SurfaceId(surface),
                kind: MountKind::Ui,
                bundle: bundle.clone(),
                env: default_env(),
                input: None,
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

fn settle_until(engine: &mut Manual, client: &mut Client, predicate: impl Fn(&Client) -> bool) {
    for _ in 0..50_000 {
        engine.settle();
        client.publish();
        engine.settle();
        if predicate(client) {
            return;
        }
        std::thread::yield_now();
    }
    panic!("condition not reached; current texts: {:?}", client.texts());
}

// ---------------------------------------------------------------------------
// Synthetic helper plugins for negative / multi-plugin tests (public SDK only)
// ---------------------------------------------------------------------------

struct WrongModePlugin;

impl Plugin for WrongModePlugin {
    fn id(&self) -> &str {
        "@example/wrong-mode"
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar<'_>) -> Result<(), PluginError> {
        registrar.module(Arc::new(WrongModeFactory::new()));
        registrar.script(
            r#"--!strict
local std = require("@perigee/std")
return table.freeze({
    bad = function(): any
        return std.call_sync("@example/wrong-mode", 1, {})
    end,
    secret_fail = function(): any
        return std.call_sync("@example/wrong-mode", 2, {})
    end,
})
"#,
        );
        Ok(())
    }
}

struct WrongModeFactory(ModuleSpec);

impl WrongModeFactory {
    fn new() -> Self {
        Self(ModuleSpec {
            name: "@example/wrong-mode".into(),
            version: Version::new(1, 0),
            doc: String::new(),
            platforms: vec![],
            grants: vec![],
            ops: vec![
                ModuleOpSpec::new(1, "bad", OpMode::Sync),
                ModuleOpSpec::new(2, "secret_fail", OpMode::Sync),
            ],
            limits: ModuleLimits::default(),
        })
    }
}

impl ModuleFactory for WrongModeFactory {
    fn spec(&self) -> &ModuleSpec {
        &self.0
    }

    fn open(&self, _scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(WrongModeInstance))
    }
}

struct WrongModeInstance;

impl Module for WrongModeInstance {
    fn call(&mut self, _cx: &mut Call<'_>, op: OpId, _args: Value) -> Result<Reply, ModuleFault> {
        match op.0 {
            1 => Ok(Reply::Pending(PendingWork::worker(|_| Ok(Value::Null)))),
            2 => Err(ModuleFault::internal("leaked SECRET_TOKEN_99999 detail")),
            _ => Err(ModuleFault::invalid_argument("unknown op")),
        }
    }
}

struct AuxiliaryWorkerPlugin {
    id: &'static str,
    latch: WorkLatch,
    started: CounterGate,
    exited: CounterGate,
}

impl AuxiliaryWorkerPlugin {
    fn new(id: &'static str, latch: WorkLatch) -> Self {
        Self {
            id,
            latch,
            started: CounterGate::default(),
            exited: CounterGate::default(),
        }
    }
}

impl Plugin for AuxiliaryWorkerPlugin {
    fn id(&self) -> &str {
        self.id
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar<'_>) -> Result<(), PluginError> {
        let name = self.id;
        registrar.module(Arc::new(AuxWorkerFactory {
            spec: ModuleSpec {
                name: name.into(),
                version: Version::new(1, 0),
                doc: String::new(),
                platforms: vec![],
                grants: vec![],
                ops: vec![ModuleOpSpec::new(1, "hold", OpMode::Async)],
                limits: ModuleLimits::default(),
            },
            latch: self.latch.clone(),
            started: self.started.clone(),
            exited: self.exited.clone(),
        }));
        let script = format!(
            r#"--!strict
local std = require("@perigee/std")
return table.freeze({{
    hold = function(tag: string): std.Pending<string>
        return std.call_async("{name}", 1, {{ tag = tag }}) :: any
    end,
}})
"#
        );
        registrar.script(&script);
        Ok(())
    }
}

struct AuxWorkerFactory {
    spec: ModuleSpec,
    latch: WorkLatch,
    started: CounterGate,
    exited: CounterGate,
}

impl ModuleFactory for AuxWorkerFactory {
    fn spec(&self) -> &ModuleSpec {
        &self.spec
    }

    fn open(&self, _scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(AuxWorkerModule {
            latch: self.latch.clone(),
            started: self.started.clone(),
            exited: self.exited.clone(),
        }))
    }
}

struct AuxWorkerModule {
    latch: WorkLatch,
    started: CounterGate,
    exited: CounterGate,
}

impl Module for AuxWorkerModule {
    fn call(&mut self, _cx: &mut Call<'_>, _op: OpId, args: Value) -> Result<Reply, ModuleFault> {
        let latch = self.latch.clone();
        let started = self.started.clone();
        let exited = self.exited.clone();
        Ok(Reply::Pending(PendingWork::worker(move |_cancel| {
            started.inc();
            struct OnExit(CounterGate);
            impl Drop for OnExit {
                fn drop(&mut self) {
                    self.0.inc();
                }
            }
            let _guard = OnExit(exited);
            latch.wait();
            Ok(args)
        })))
    }
}

// ---------------------------------------------------------------------------
// Task 18 Test 1: Bounded values, per-context isolation, undeclared import,
// wrong reply mode, sync echo, async worker, and deferred service behaviors
// ---------------------------------------------------------------------------

#[test]
fn task18_bounded_values_isolation_undeclared_wrong_mode_and_deferred_lifecycle() {
    let clock = Arc::new(ManualClock::new());
    let service = Arc::new(FakeService::new());
    let sink = Arc::new(Sink::default());
    let events = Arc::new(MountEvents::default());
    let offer = Offer::default();

    let tight_limits = ModuleLimits {
        max_arg_bytes: 256,
        max_result_bytes: 512,
        ..ModuleLimits::default()
    };

    let mut engine = EngineBuilder::new(EngineConfig {
        admission: Admission::new(Limits::default()).expect("limits"),
        platform: Platform::Android,
        renderer: Some(controls_with(true)),
        debug: true,
    })
    .vm_factory(LuauFactory::new())
    .plugin(Components)
    .plugin(Chips)
    .plugin(PlayerPlugin::default())
    .plugin(WorkPlugin::new(service.clone()).with_limits(tight_limits))
    .allow_grants("work-bounds", ["session"])
    .plugin(WrongModePlugin)
    .plugin(offer.clone())
    .provider("@test/offer")
    .text_port(Arc::new(FakeMeasurer::default()))
    .batch_sink(sink.clone())
    .observer(events.clone())
    .clock(clock.clone())
    .build()
    .expect("engine")
    .manual();

    // 1. Undeclared import is refused with Denied.
    offer.set(make_bundle(
        "undeclared",
        &[(
            "main.luau",
            r#"--!strict
local ui = require("@perigee/std")
local work = require("@example/work")
return function()
    return ui.Text({ text = work.echo({ text = "nope" }) })
end
"#,
        )],
        &[],
        &[],
    ));
    let undeclared_bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");
    let bad_mount = engine
        .handle
        .mount(MountRequest {
            surface: SurfaceId(99),
            kind: MountKind::Ui,
            bundle: undeclared_bundle,
            env: default_env(),
            input: None,
        })
        .expect("mount");
    engine.settle();
    let bad_events = events.take(bad_mount);
    assert!(
        bad_events.iter().any(|ev| matches!(
            ev,
            MountEvent::Failed { fault, .. } if fault.code == FaultCode::Denied
        )),
        "expected Denied fault for undeclared import, got: {bad_events:?}"
    );

    // 2. Bounded values (depth, bytes, entries, cycles, non-finite), wrong reply mode,
    //    per-context isolation, sync echo, worker compute, and deferred submit behaviors.
    let main_src = r#"--!strict
local ui = require("@perigee/std")
local work = require("@example/work")
local wrong = require("@example/wrong-mode")

local function safe_code(fn: () -> any): string
    local ok, err = pcall(fn)
    if ok then
        return "ok:" .. tostring(err)
    end
    if type(err) == "table" and type((err :: any).code) == "string" then
        return "err:" .. (err :: any).code
    end
    return "err:unknown"
end

return function()
    local status, set_status = ui.signal("init")
    local async_log, set_async_log = ui.signal("")

    -- Bounded value checks
    local deep: any = { v = 1 }
    for _ = 1, 40 do
        deep = { next = deep }
    end
    local depth_res = safe_code(function()
        return ui.call_sync("@example/work", 1, deep)
    end)

    local bytes_res = safe_code(function()
        return work.echo({ text = string.rep("a", 400) })
    end)

    local many: { [string]: number } = {}
    for i = 1, 2000 do
        many["k" .. tostring(i)] = i
    end
    local entries_res = safe_code(function()
        return ui.call_sync("@example/work", 1, many)
    end)

    local cyclic: any = {}
    cyclic.self = cyclic
    local cycle_res = safe_code(function()
        return ui.call_sync("@example/work", 1, cyclic)
    end)

    local nan_res = safe_code(function()
        return ui.call_sync("@example/work", 1, { n = 0 / 0 })
    end)

    local inf_res = safe_code(function()
        return ui.call_sync("@example/work", 1, { n = math.huge })
    end)

    local wrong_mode_res = safe_code(function()
        return wrong.bad()
    end)

    local huge_result_res = safe_code(function()
        return work.echo({ text = "__huge__" })
    end)

    local inst1 = work.echo({ text = "__instance__" })
    local inst2 = work.echo({ text = "__instance__" })
    local echoed = work.echo({ text = "hello" })

    set_status(table.concat({
        depth_res,
        bytes_res,
        entries_res,
        cycle_res,
        nan_res,
        inf_res,
        wrong_mode_res,
        huge_result_res,
        inst1,
        inst2,
        echoed,
    }, "|"))

    local function append_log(entry: string)
        local prev = async_log()
        set_async_log(if prev == "" then entry else prev .. ";" .. entry)
    end

    return ui.View({
        ui.Text({ text = status }),
        ui.Text({ text = async_log }),
        ui.Button({
            label = "RunCompute",
            on_press = function()
                ui.spawn(function()
                    local res = ui.await(work.compute({ input = "42" }))
                    append_log("compute=" .. res)
                end)
            end,
        }),
        ui.Button({
            label = "RunDeferred",
            on_press = function()
                ui.spawn(function()
                    local ok, out = pcall(function()
                        return ui.await(work.submit({ op_id = "op-def", payload = "p" }))
                    end)
                    if ok then
                        local rec = out :: work.SubmitResult
                        append_log("submit=" .. rec.status .. ":" .. rec.op_id)
                    else
                        local code = if type(out) == "table" and type((out :: any).code) == "string"
                            then (out :: any).code
                            else "err"
                        append_log("submit_err=" .. code)
                    end
                end)
            end,
        }),
    })
end
"#;

    offer.set(make_bundle(
        "work-bounds",
        &[("main.luau", main_src)],
        &["@example/work", "@example/wrong-mode"],
        &[],
    ));
    let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");

    let mut c1 = show(&mut engine, &sink, &bundle, 1);
    let c2 = show(&mut engine, &sink, &bundle, 2);

    // Per-context isolation: two mounts opened two distinct instances.
    assert_eq!(service.opened_count(), 2);
    let t1 = c1.texts()[0].clone();
    let t2 = c2.texts()[0].clone();
    let p1: Vec<&str> = t1.split('|').collect();
    let p2: Vec<&str> = t2.split('|').collect();
    assert_eq!(p1[0], "err:invalid_argument", "depth rejected");
    assert_eq!(p1[1], "err:limit", "bytes rejected");
    assert_eq!(p1[2], "err:limit", "entries rejected");
    assert_eq!(p1[3], "err:invalid_argument", "cycle rejected");
    assert_eq!(p1[4], "err:invalid_argument", "NaN rejected");
    assert_eq!(p1[5], "err:invalid_argument", "Inf rejected");
    assert_eq!(p1[6], "err:internal", "wrong reply mode rejected");
    assert_eq!(p1[7], "err:limit", "oversized result rejected");
    assert_eq!(p1[10], "hello", "sync echo works");
    // Distinct per-context instances & independent counters (`__huge__` was call #1).
    assert!(p1[8].ends_with("#2") && p1[9].ends_with("#3"), "{p1:?}");
    assert!(p2[8].ends_with("#2") && p2[9].ends_with("#3"), "{p2:?}");
    assert_ne!(p1[8], p2[8], "mounts must have separate module instances");

    // Async worker compute.
    c1.press("RunCompute");
    settle_until(&mut engine, &mut c1, |c| {
        c.texts()[1].contains("compute=computed:42")
    });

    // Deferred submit: (a) refuse submission (no send counted, zero leaked capacity).
    service.push_submit_behavior(SubmitBehavior::Refuse(ModuleFault::unavailable("busy")));
    c1.press("RunDeferred");
    engine.settle();
    c1.publish();
    assert!(c1.texts()[1].contains("submit_err=unavailable"));
    assert_eq!(service.actual_sends(), 0);

    // (b) inline completion.
    service.push_submit_behavior(SubmitBehavior::InlineAccept);
    c1.press("RunDeferred");
    settle_until(&mut engine, &mut c1, |c| {
        c.texts()[1].contains("submit=confirmed:op-def")
    });
    assert_eq!(service.actual_sends(), 1);

    // (c) timeout racing late success: timeout resolves caller, late deliver returns DeliveryClosed,
    //     slot stays charged until ExitGuard drops, and zero worker threads are parked on I/O!
    service.push_submit_behavior(SubmitBehavior::Defer);
    c1.press("RunDeferred");
    engine.settle();
    let mut deferred = service.take_deferred().expect("deferred call");
    assert_eq!(engine.handle.worker_stats().active_deferred, 1);
    assert_eq!(engine.handle.plugin_worker_used("@example/work"), 1);
    assert_eq!(engine.handle.worker_stats().worker_slots.used, 0);
    clock.advance(31_000);
    settle_until(&mut engine, &mut c1, |c| {
        c.texts()[1].contains("submit_err=deadline")
    });
    // Running external job's slot MUST remain charged until exit_guard drops.
    assert_eq!(engine.handle.worker_stats().active_deferred, 1);
    assert_eq!(engine.handle.plugin_worker_used("@example/work"), 1);
    assert_eq!(deferred.deliver_confirmed(), Err(DeliveryClosed));
    deferred.finish_exit();
    engine.settle();
    assert_eq!(engine.handle.worker_stats().active_deferred, 0);
    assert_eq!(engine.handle.plugin_worker_used("@example/work"), 0);

    // (d) dropped responder without delivering resolves caller cleanly.
    service.push_submit_behavior(SubmitBehavior::Defer);
    c1.press("RunDeferred");
    engine.settle();
    let mut dropped_call = service.take_deferred().expect("deferred call");
    dropped_call.drop_responder();
    dropped_call.finish_exit();
    settle_until(&mut engine, &mut c1, |c| {
        c.texts()[1].matches("submit_err=").count() >= 3
    });
    assert_eq!(engine.handle.worker_stats().active_deferred, 0);

    // (e) stop service mid-call terminates held call cleanly.
    service.push_submit_behavior(SubmitBehavior::Defer);
    c1.press("RunDeferred");
    engine.settle();
    assert_eq!(service.deferred_len(), 1);
    service.stop();
    settle_until(&mut engine, &mut c1, |c| {
        c.texts()[1].matches("submit_err=unavailable").count() >= 2
    });
    assert_eq!(engine.handle.worker_stats().active_deferred, 0);
    assert_eq!(engine.handle.plugin_worker_used("@example/work"), 0);

    engine.handle.dispose(c1.mount).expect("dispose c1");
    engine.handle.dispose(c2.mount).expect("dispose c2");
    engine.settle();
}

// ---------------------------------------------------------------------------
// Task 18 Test 2: Save panel reducer replay + full fault/reconciliation scenario
// ---------------------------------------------------------------------------

#[test]
fn task18_save_panel_reducer_and_fault_reconciliation() {
    let clock = Arc::new(ManualClock::new());
    let service = Arc::new(FakeService::new());
    let sink = Arc::new(Sink::default());
    let events = Arc::new(MountEvents::default());
    let offer = Offer::default();

    let mut engine = EngineBuilder::new(EngineConfig {
        admission: Admission::new(Limits::default()).expect("limits"),
        platform: Platform::Android,
        renderer: Some(controls_with(false)),
        debug: true,
    })
    .vm_factory(LuauFactory::new())
    .plugin(Components)
    .plugin(WorkPlugin::new(service.clone()))
    .allow_grants("save-panel-app", ["session"])
    .plugin(offer.clone())
    .provider("@test/offer")
    .text_port(Arc::new(FakeMeasurer::default()))
    .batch_sink(sink.clone())
    .observer(events.clone())
    .clock(clock.clone())
    .build()
    .expect("engine")
    .manual();

    let main_src = r#"--!strict
local ui = require("@perigee/std")
local work = require("@example/work")
local sp = require("./save_panel")

return function(input: () -> any)
    -- Part A: Pure reducer + fake runner + manual clock shared retry budget.
    local fake_commands: { sp.Command } = {}
    local seq = 0
    local panel_a = sp.new_save_panel(function(cmd, _dispatch)
        table.insert(fake_commands, cmd)
    end, function()
        seq += 1
        return "fake-" .. tostring(seq)
    end)

    -- Double tap emits exactly 1 command.
    panel_a.save(17, 8, "v1")
    local op1 = panel_a.pending_op() :: string
    panel_a.save(17, 8, "v1")
    assert(#fake_commands == 1, "double tap must emit 1 command")
    assert(ui.untrack(panel_a.status) == "saving")

    -- Stale reply from old op ID is ignored.
    panel_a.dispatch({ kind = "result", op = "old-op", outcome = "confirmed" })
    assert(ui.untrack(panel_a.status) == "saving")

    -- Refused dispatch (not_sent) allows retry.
    panel_a.dispatch({ kind = "result", op = op1, outcome = "not_sent", code = "offline" })
    assert(ui.untrack(panel_a.status) == "not_sent")
    panel_a.save(17, 8, "v1")
    local op2 = panel_a.pending_op() :: string
    assert(#fake_commands == 2)

    -- Rejected dispatch also allows retry.
    panel_a.dispatch({ kind = "result", op = op2, outcome = "rejected", code = "conflict" })
    assert(ui.untrack(panel_a.status) == "rejected")
    panel_a.save(17, 8, "v1")
    local op3 = panel_a.pending_op() :: string
    assert(#fake_commands == 3)

    -- Timeout -> unknown; blocks duplicate save; offers Check status; stale read cannot prove non-submission.
    panel_a.dispatch({ kind = "result", op = op3, outcome = "unknown" })
    assert(ui.untrack(panel_a.status) == "unknown")
    assert(ui.untrack(panel_a.can_check_status) == true)
    panel_a.save(17, 8, "v1")
    assert(#fake_commands == 3, "unknown must block duplicate save")
    panel_a.check_status()
    assert(#fake_commands == 4 and fake_commands[4].kind == "check_status")
    panel_a.dispatch({ kind = "reconcile", op = op3, status = "not_found", authoritative = false })
    assert(ui.untrack(panel_a.status) == "unknown", "stale read cannot prove non-submission")
    panel_a.check_status()
    panel_a.dispatch({ kind = "reconcile", op = op3, status = "confirmed", authoritative = true })
    assert(ui.untrack(panel_a.status) == "confirmed" and ui.untrack(panel_a.saved) == true)

    -- Shared retry budget across reconnect, renewal and route fallback (driven by manual clock via input).
    local now_ms = 0
    local budget = sp.new_retry_budget(3, 10_000, function() return now_ms end)
    assert(budget.consume("reconnect") == true)
    assert(budget.consume("renewal") == true)
    assert(budget.consume("route_fallback") == true)
    assert(budget.consume("reconnect") == false, "shared budget must be exhausted across reasons")
    assert(budget.remaining() == 0)
    now_ms = 10_001
    assert(budget.remaining() == 3)
    assert(budget.consume("route_fallback") == true)

    -- Part B: Live UI workflow against `@example/work` with fault boundary, reset, rotate, reauth & reconcile.
    local live_seq = 0
    local command_count = 0
    local crash_panel, set_crash_panel = ui.signal(false)

    local live_panel = sp.new_save_panel(function(cmd, dispatch)
        command_count += 1
        if cmd.kind == "submit" then
            ui.spawn(function()
                local ok, res = pcall(function()
                    return ui.await(work.submit({ op_id = cmd.op, payload = cmd.payload }))
                end)
                if ok then
                    dispatch({ kind = "result", op = cmd.op, outcome = "confirmed" })
                else
                    local code = if type(res) == "table" and type((res :: any).code) == "string"
                        then (res :: any).code
                        else "internal"
                    if code == "deadline" or code == "timeout" then
                        dispatch({ kind = "result", op = cmd.op, outcome = "unknown", code = code })
                    elseif code == "unavailable" then
                        dispatch({ kind = "result", op = cmd.op, outcome = "not_sent", code = code })
                    else
                        dispatch({ kind = "result", op = cmd.op, outcome = "rejected", code = code })
                    end
                end
            end)
        elseif cmd.kind == "check_status" then
            ui.spawn(function()
                local status = ui.await(work.compute({ input = "check:" .. cmd.op }))
                if status == "confirmed" then
                    dispatch({ kind = "reconcile", op = cmd.op, status = "confirmed", authoritative = true })
                else
                    dispatch({ kind = "reconcile", op = cmd.op, status = "not_found", authoritative = true })
                end
            end)
        end
    end, function()
        live_seq += 1
        return "op-" .. tostring(live_seq)
    end)

    ui.effect(function()
        local msg = input()
        if msg == "crash" then
            set_crash_panel(true)
        end
    end)

    return ui.View({
        ui.Text({ text = function()
            return `status={live_panel.status()} cmds={command_count} check={live_panel.can_check_status()}`
        end }),
        ui.Button({
            label = "Save",
            on_press = function()
                live_panel.save(17, 8, "card:17")
            end,
        }),
        ui.Button({
            label = "CheckStatus",
            on_press = function()
                live_panel.check_status()
            end,
        }),
        ui.Catch({
            render = function()
                return ui.Text({
                    text = function()
                        if crash_panel() then
                            error("result panel exploded")
                        end
                        return "panel-ok:" .. live_panel.status()
                    end,
                })
            end,
            fallback = function(_fault, reset)
                return ui.View({
                    ui.Text({ text = "panel-fallback" }),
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
    })
end
"#;

    offer.set(make_bundle(
        "save-panel-app",
        &[
            ("main.luau", main_src),
            ("save_panel.luau", SAVE_PANEL_LUAU),
        ],
        &["@example/work"],
        &[],
    ));
    let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");

    // Service accepts submission, records it as committed, and loses the response.
    service.push_submit_behavior(SubmitBehavior::AcceptAndLoseResponse);

    let mut client = show(&mut engine, &sink, &bundle, 1);
    assert!(
        !client.texts().is_empty(),
        "mount failed: {:?}",
        events.take(client.mount)
    );
    assert!(client.texts()[0].contains("status=idle cmds=0"));

    // Double-tap Save -> only 1 command and 1 actual send!
    client.press("Save");
    client.press("Save");
    engine.settle();
    client.publish();
    assert!(client.texts()[0].contains("status=saving cmds=1"));
    assert_eq!(service.actual_sends(), 1);
    assert!(service.is_committed("op-1"));
    let mut lost_call = service.take_deferred().expect("held deferred submit");

    // Advance clock past timeout -> response lost -> panel moves to `unknown` + offers Check status!
    clock.advance(31_000);
    settle_until(&mut engine, &mut client, |c| {
        c.texts()[0].contains("status=unknown cmds=1 check=true")
    });
    lost_call.finish_exit();

    // Throw in result panel -> Catch fallback appears.
    engine
        .handle
        .update_input(client.mount, Value::Str("crash".to_owned()))
        .expect("input");
    settle_until(&mut engine, &mut client, |c| {
        c.texts().iter().any(|t| t == "panel-fallback")
    });

    // Reset panel -> usable UI returns; still `unknown` and zero duplicate sends!
    client.press("ResetPanel");
    settle_until(&mut engine, &mut client, |c| {
        c.texts().iter().any(|t| t == "panel-ok:unknown")
    });
    assert_eq!(service.actual_sends(), 1);

    // Rotate renderer (new attachment + rotated viewport).
    client.attach(env_with_viewport(800, 400));
    engine.settle();
    assert!(client.publish() >= 1);
    engine.settle();
    assert!(client.texts().iter().any(|t| t == "panel-ok:unknown"));

    // Reauthenticate (replace session generation).
    engine
        .handle
        .replace_session(SessionGen(2))
        .expect("reauth");
    engine.settle();

    // Reconcile by operation ID via CheckStatus -> transitions to confirmed with ZERO extra sends!
    client.press("CheckStatus");
    settle_until(&mut engine, &mut client, |c| {
        c.texts()[0].contains("status=confirmed")
            && c.texts().iter().any(|t| t == "panel-ok:confirmed")
    });
    assert_eq!(
        service.actual_sends(),
        1,
        "reconciliation must never issue a second write"
    );

    engine.handle.dispose(client.mount).expect("dispose");
    engine.settle();
    assert_eq!(engine.handle.worker_stats().active_jobs, 0);
}

// ---------------------------------------------------------------------------
// Task 18 Test 3: Latch-held saturation (2/plugin, 4/pool), timeout while
// running, worker panic retirement, shared session + independent search worker
// ---------------------------------------------------------------------------

#[test]
fn task18_saturation_timeout_panic_and_shared_session_isolation() {
    let clock = Arc::new(ManualClock::new());
    let service = Arc::new(FakeService::new());
    let work_latch = WorkLatch::new();
    service.set_worker_latch(Some(work_latch.clone()));

    let latch_b = WorkLatch::new();
    let plugin_b = AuxiliaryWorkerPlugin::new("@example/work-b", latch_b.clone());
    let b_started = plugin_b.started.clone();
    let b_exited = plugin_b.exited.clone();

    let latch_c = WorkLatch::new();
    let plugin_c = AuxiliaryWorkerPlugin::new("@example/work-c", latch_c.clone());

    let sink = Arc::new(Sink::default());
    let events = Arc::new(MountEvents::default());
    let offer = Offer::default();

    let mut engine = EngineBuilder::new(EngineConfig {
        admission: Admission::new(Limits::default()).expect("limits"),
        platform: Platform::Android,
        renderer: Some(controls_with(false)),
        debug: true,
    })
    .vm_factory(LuauFactory::new())
    .plugin(Components)
    .plugin(WorkPlugin::new(service.clone()))
    .allow_grants("sat-app", ["session"])
    .plugin(plugin_b)
    .plugin(plugin_c)
    .plugin(offer.clone())
    .provider("@test/offer")
    .text_port(Arc::new(FakeMeasurer::default()))
    .batch_sink(sink.clone())
    .observer(events.clone())
    .clock(clock.clone())
    .build()
    .expect("engine")
    .manual();

    let main_src = r#"--!strict
local ui = require("@perigee/std")
local work = require("@example/work")
local work_b = require("@example/work-b")
local work_c = require("@example/work-c")

return function()
    local taps, set_taps = ui.signal(0)
    local log, set_log = ui.signal("")

    local function push(item: string)
        local prev = log()
        set_log(if prev == "" then item else prev .. "," .. item)
    end

    local function run_checked(tag: string, make: () -> ui.Pending<any>)
        ui.spawn(function()
            local ok, res = pcall(function()
                return ui.await(make())
            end)
            if ok then
                push(tag .. "=ok:" .. tostring(res))
            else
                local code = if type(res) == "table" and type((res :: any).code) == "string"
                    then (res :: any).code
                    else "err"
                push(tag .. "=err:" .. code)
            end
        end)
    end

    return ui.View({
        ui.Text({ text = function() return "taps:" .. tostring(taps()) end }),
        ui.Text({ text = log }),
        ui.Button({
            label = "TapUI",
            on_press = function() set_taps(taps() + 1) end,
        }),
        ui.Button({
            label = "Saturate",
            on_press = function()
                run_checked("a1", function() return work.compute({ input = "hold:1" }) end)
                run_checked("a2", function() return work.compute({ input = "hold:2" }) end)
                run_checked("a3", function() return work.compute({ input = "hold:3" }) end)
                run_checked("b1", function() return work_b.hold("1") end)
                run_checked("b2", function() return work_b.hold("2") end)
                run_checked("c1", function() return work_c.hold("1") end)
            end,
        }),
        ui.Button({
            label = "PanicWorker",
            on_press = function()
                run_checked("p", function() return work.compute({ input = "panic" }) end)
            end,
        }),
        ui.Button({
            label = "AfterPanic",
            on_press = function()
                run_checked("after_a", function() return work.compute({ input = "ok" }) end)
                run_checked("after_b", function() return work_b.hold("ok") end)
            end,
        }),
        ui.Button({
            label = "Search",
            on_press = function()
                run_checked("search", function() return work.compute({ input = "hold:search" }) end)
            end,
        }),
        ui.Button({
            label = "SessionSubmit",
            on_press = function()
                run_checked("sess", function() return work.submit({ op_id = "s-1", payload = "hello" }) end)
            end,
        }),
    })
end
"#;

    offer.set(make_bundle(
        "sat-app",
        &[("main.luau", main_src)],
        &["@example/work", "@example/work-b", "@example/work-c"],
        &[],
    ));
    let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");

    let mut c1 = show(&mut engine, &sink, &bundle, 1);
    let c2 = show(&mut engine, &sink, &bundle, 2);

    // Saturate: 2 per plugin (`@example/work`), 2 on `@example/work-b` => 4 across pool;
    // a3 (3rd on work) and c1 (5th across pool) refused immediately with `limit`.
    c1.press("Saturate");
    engine.settle();
    c1.publish();
    service.worker_started().wait_at_least(2);
    b_started.wait_at_least(2);

    assert_eq!(engine.handle.plugin_worker_used("@example/work"), 2);
    assert_eq!(engine.handle.plugin_worker_used("@example/work-b"), 2);
    assert_eq!(engine.handle.plugin_worker_used("@example/work-c"), 0);
    assert_eq!(engine.handle.worker_stats().worker_slots.used, 4);
    assert!(c1.texts()[1].contains("a3=err:limit"));
    assert!(c1.texts()[1].contains("c1=err:limit"));

    // While all 4 worker slots are held, UI actions AND disposing mount 2 still progress!
    c1.press("TapUI");
    engine.handle.dispose(c2.mount).expect("dispose c2");
    engine.settle();
    c1.publish();
    assert_eq!(c1.texts()[0], "taps:1");
    assert_eq!(engine.handle.usage().ui_contexts.used, 1);

    // Expire waiting callers while workers are STILL blocked on latches.
    clock.advance(31_000);
    settle_until(&mut engine, &mut c1, |c| {
        c.texts()[1].contains("a1=err:deadline") && c.texts()[1].contains("b1=err:deadline")
    });
    // Slots remain charged until the running jobs actually exit!
    assert_eq!(engine.handle.worker_stats().worker_slots.used, 4);

    // Release latches -> workers exit -> accounting returns to baseline 0!
    work_latch.release();
    latch_b.release();
    service.worker_exited().wait_at_least(2);
    b_exited.wait_at_least(2);
    for _ in 0..10_000 {
        engine.settle();
        if engine.handle.worker_stats().worker_slots.used == 0 {
            break;
        }
        std::thread::yield_now();
    }
    assert_eq!(engine.handle.worker_stats().worker_slots.used, 0);
    assert_eq!(engine.handle.worker_stats().active_jobs, 0);

    // Shared session across two mounts + independent search worker continuing across
    // rotation, close of mount 2, and session replacement before a late reply.
    let search_latch = WorkLatch::new();
    service.set_worker_latch(Some(search_latch.clone()));
    let mut c3 = show(&mut engine, &sink, &bundle, 3);
    service.push_submit_behavior(SubmitBehavior::Defer);

    c1.press("Search");
    c3.press("SessionSubmit");
    engine.settle();
    service.worker_started().wait_at_least(3);
    let mut late_submit = service.take_deferred().expect("session submit");
    assert_eq!(service.actual_sends(), 1);

    // Rotate mount 1, close mount 3, and replace session before late reply.
    c1.attach(env_with_viewport(800, 400));
    engine.handle.dispose(c3.mount).expect("close mount 3");
    engine
        .handle
        .replace_session(SessionGen(2))
        .expect("replace session");
    engine.settle();
    c1.publish();

    // Late reply from retired session is rejected cleanly.
    assert_eq!(late_submit.deliver_confirmed(), Err(DeliveryClosed));
    late_submit.finish_exit();

    // Independent search worker (no session grant) continues and delivers its result!
    search_latch.release();
    settle_until(&mut engine, &mut c1, |c| {
        c.texts()[1].contains("search=ok:computed:hold:search")
    });
    assert_eq!(service.actual_sends(), 1, "zero duplicate sends");
    assert!(service.session_changes().contains(&SessionGen(2)));

    // Worker panic retirement: panic is caught, panicking plugin & thread are retired,
    // subsequent calls on the retired plugin fail cleanly, while another plugin keeps working!
    c1.press("PanicWorker");
    settle_until(&mut engine, &mut c1, |c| {
        c.texts()[1].contains("p=err:internal")
    });
    assert!(engine.handle.worker_stats().panicked_workers >= 1);
    assert!(engine.handle.worker_stats().retired_plugins >= 1);
    assert_eq!(engine.handle.worker_stats().active_jobs, 0);

    c1.press("AfterPanic");
    settle_until(&mut engine, &mut c1, |c| {
        c.texts()[1].contains("after_a=err:unavailable") && c.texts()[1].contains("after_b=ok:")
    });
    assert_eq!(engine.handle.worker_stats().active_jobs, 0);

    engine.handle.dispose(c1.mount).expect("dispose c1");
    engine.settle();
}

// ---------------------------------------------------------------------------
// Task 19 Test 1: Live label consumer parity between real external Rust plugin
// and plain Luau fake source (zero casts, identical output & cleanup)
// ---------------------------------------------------------------------------

#[test]
fn task19_live_label_real_plugin_and_fake_source_parity() {
    let clock = Arc::new(ManualClock::new());
    let service = Arc::new(FakeService::new());
    service.set_initial_state("alerts", 1, "boot");

    let sink = Arc::new(Sink::default());
    let events = Arc::new(MountEvents::default());
    let offer = Offer::default();

    let mut engine = EngineBuilder::new(EngineConfig {
        admission: Admission::new(Limits::default()).expect("limits"),
        platform: Platform::Android,
        renderer: Some(controls_with(false)),
        debug: true,
    })
    .vm_factory(LuauFactory::new())
    .plugin(Components)
    .plugin(WorkPlugin::new(service.clone()))
    .allow_grants("live-parity", ["session"])
    .plugin(offer.clone())
    .provider("@test/offer")
    .text_port(Arc::new(FakeMeasurer::default()))
    .batch_sink(sink.clone())
    .observer(events.clone())
    .clock(clock)
    .build()
    .expect("engine")
    .manual();

    let main_src = r#"--!strict
local ui = require("@perigee/std")
local live = require("./live_status")

return function(input: () -> any)
    local fake_node, fake_ctrl = live.with_fake_source("alerts", "boot")
    local real_node = live.with_real_plugin("alerts")

    ui.effect(function()
        local cmd = input()
        if cmd == "step1" then
            fake_ctrl.push_state("alerts", 2, "live-1")
        elseif cmd == "step2" then
            fake_ctrl.push_error("alerts", { code = "unavailable", phase = "subscription", incident = "fake-1" })
        elseif cmd == "step3" then
            fake_ctrl.push_state("alerts", 3, "live-2")
        elseif cmd == "step4" then
            fake_ctrl.close_state("alerts", nil)
        end
    end)

    return ui.View({
        real_node,
        fake_node,
    })
end
"#;

    offer.set(make_bundle(
        "live-parity",
        &[
            ("main.luau", main_src),
            ("live_status.luau", LIVE_STATUS_LUAU),
        ],
        &["@example/work"],
        &[],
    ));
    let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");

    let mut client = show(&mut engine, &sink, &bundle, 1);
    assert_eq!(client.texts(), ["boot", "boot"]);

    let stream = service.streams_for("alerts").pop().expect("real stream");

    // Step 1: live update
    stream
        .sender
        .try_send(StreamUpdate::Snapshot {
            version: 2,
            value: "live-1".to_owned(),
        })
        .expect("send");
    engine
        .handle
        .update_input(client.mount, Value::Str("step1".to_owned()))
        .expect("step1");
    engine.settle();
    client.publish();
    assert_eq!(client.texts(), ["live-1", "live-1"]);

    // Step 2: recoverable refresh error keeps last good value visible!
    stream
        .sender
        .try_send(StreamUpdate::RefreshError(ModuleFault::unavailable(
            "offline",
        )))
        .expect("send");
    engine
        .handle
        .update_input(client.mount, Value::Str("step2".to_owned()))
        .expect("step2");
    engine.settle();
    client.publish();
    assert_eq!(
        client.texts(),
        ["error:unavailable:live-1", "error:unavailable:live-1"]
    );

    // Step 3: recovery clears error and shows newest snapshot
    stream
        .sender
        .try_send(StreamUpdate::Snapshot {
            version: 3,
            value: "live-2".to_owned(),
        })
        .expect("send");
    engine
        .handle
        .update_input(client.mount, Value::Str("step3".to_owned()))
        .expect("step3");
    engine.settle();
    client.publish();
    assert_eq!(client.texts(), ["live-2", "live-2"]);

    // Step 4: clean close
    stream
        .sender
        .try_send(StreamUpdate::Closed(None))
        .expect("send");
    engine
        .handle
        .update_input(client.mount, Value::Str("step4".to_owned()))
        .expect("step4");
    engine.settle();
    client.publish();
    assert_eq!(client.texts(), ["closed:live-2", "closed:live-2"]);

    engine.handle.dispose(client.mount).expect("dispose");
    engine.settle();
    assert_eq!(engine.handle.stream_stats().active_streams, 0);
}

// ---------------------------------------------------------------------------
// Task 19 Test 2: 10,000 coalesced snapshots, patch base-version gap resync,
// 100 identical ordered items, overflow termination, and consumer throw
// ---------------------------------------------------------------------------

#[test]
fn task19_coalescing_ordered_delivery_overflow_patch_gap_and_consumer_throw() {
    let clock = Arc::new(ManualClock::new());
    let service = Arc::new(FakeService::new());
    service.set_initial_state("feed", 1, "init");
    service.set_race_on_connect("feed", 2, "raced-2");

    let sink = Arc::new(Sink::default());
    let events = Arc::new(MountEvents::default());
    let offer = Offer::default();

    let mut engine = EngineBuilder::new(EngineConfig {
        admission: Admission::new(Limits::default()).expect("limits"),
        platform: Platform::Android,
        renderer: Some(controls_with(false)),
        debug: true,
    })
    .vm_factory(LuauFactory::new())
    .plugin(Components)
    .plugin(WorkPlugin::new(service.clone()))
    .allow_grants("streams-app", ["session"])
    .plugin(offer.clone())
    .provider("@test/offer")
    .text_port(Arc::new(FakeMeasurer::default()))
    .batch_sink(sink.clone())
    .observer(events.clone())
    .clock(clock.clone())
    .build()
    .expect("engine")
    .manual();

    let main_src = r#"--!strict
local ui = require("@perigee/std")
local work = require("@example/work")

return function()
    local state_stream = work.status({ topic = "feed" })
    local count, set_count = ui.signal(0)
    local last, set_last = ui.signal("")
    local ordered_closed, set_ordered_closed = ui.signal("open")

    work.events({ topic = "ordered-ok" }, function(item: string)
        set_count(count() + 1)
        set_last(item)
    end, {
        on_close = function(fault: work.Fault?)
            set_ordered_closed(if fault then "err:" .. fault.code else "clean")
        end,
    })

    return ui.View({
        ui.Text({ text = function()
            return `state={state_stream.value() or "none"}@{tostring(state_stream.version())}`
        end }),
        ui.Text({ text = function()
            return `ordered={count()}:{last()}:{ordered_closed()}`
        end }),
        ui.Catch({
            render = function()
                local seen, set_seen = ui.signal(0)
                work.events({ topic = "ordered-throw" }, function(item: string)
                    set_seen(seen() + 1)
                    if item == "boom" then
                        error("consumer boom")
                    end
                end)
                return ui.Text({ text = function() return "throw-ok:" .. tostring(seen()) end })
            end,
            fallback = function(fault, _reset)
                return ui.Text({ text = "throw-caught:" .. fault.code })
            end,
        }),
    })
end
"#;

    offer.set(make_bundle(
        "streams-app",
        &[("main.luau", main_src)],
        &["@example/work"],
        &[],
    ));
    let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");

    let mut client = show(&mut engine, &sink, &bundle, 1);
    // Initial registration raced with version 2 snapshot inside connect -> converged to v2!
    assert_eq!(client.texts()[0], "state=raced-2@2");

    let feed = service.streams_for("feed").pop().expect("feed stream");
    let ordered_ok = service
        .streams_for("ordered-ok")
        .pop()
        .expect("ordered-ok stream");
    let ordered_throw = service
        .streams_for("ordered-throw")
        .pop()
        .expect("ordered-throw stream");

    // 1. Pause reader through 10,000 complete snapshots -> converges to newest!
    for v in 3..=10_002u64 {
        feed.sender
            .try_send(StreamUpdate::Snapshot {
                version: v,
                value: format!("snap-{v}"),
            })
            .expect("state snapshot coalesces without full error");
    }
    engine.settle();
    client.publish();
    assert_eq!(client.texts()[0], "state=snap-10002@10002");

    // 2. Patch with mismatched base version triggers snapshot resync request!
    feed.sender
        .try_send(StreamUpdate::Patch {
            base: 10_000,
            version: 10_003,
            value: "stale-patch".to_owned(),
        })
        .expect("send gap patch");
    engine.settle();
    client.publish();
    assert_eq!(client.texts()[0], "state=snap-10002@10002");
    assert_eq!(feed.snapshot_request_count(), 1);
    assert!(feed.sender.take_snapshot_request());
    feed.sender
        .try_send(StreamUpdate::Snapshot {
            version: 10_004,
            value: "resynced".to_owned(),
        })
        .expect("resync");
    engine.settle();
    client.publish();
    assert_eq!(client.texts()[0], "state=resynced@10004");

    // 3. Send 100 identical ordered items in one turn -> all 100 delivered in order!
    for _ in 0..100 {
        ordered_ok
            .sender
            .try_send(StreamUpdate::Item("ping".to_owned()))
            .expect("capacity 128 accepts 100 items");
    }
    engine.settle();
    client.publish();
    assert_eq!(client.texts()[1], "ordered=100:ping:open");

    // 4. Overflow beyond capacity (128): first 128 fit, 129th returns Full and closes stream visibly!
    for _ in 0..128 {
        ordered_ok
            .sender
            .try_send(StreamUpdate::Item("fill".to_owned()))
            .expect("fits");
    }
    assert_eq!(
        ordered_ok
            .sender
            .try_send(StreamUpdate::Item("overflow".to_owned())),
        Err(StreamSendError::Full)
    );
    assert!(ordered_ok.sender.is_closed());
    engine.settle();
    client.publish();
    assert_eq!(client.texts()[1], "ordered=228:fill:err:limit");

    // 5. Throw in ordered consumer -> visible Catch termination, producer cancelled once, no replay!
    ordered_throw
        .sender
        .try_send(StreamUpdate::Item("boom".to_owned()))
        .expect("send boom");
    engine.settle();
    client.publish();
    assert_eq!(client.texts()[2], "throw-caught:script");
    assert_eq!(ordered_throw.cancel_count(), 1);
    assert!(ordered_throw.sender.is_closed());
    assert_eq!(
        ordered_throw
            .sender
            .try_send(StreamUpdate::Item("after".to_owned())),
        Err(StreamSendError::Closed)
    );

    engine.handle.dispose(client.mount).expect("dispose");
    engine.settle();
    assert_eq!(feed.cancel_count(), 1);
    assert_eq!(engine.handle.stream_stats().active_streams, 0);
}

// ---------------------------------------------------------------------------
// Task 19 Test 3: Recycled `For` cell, disconnect racing late reply, failing
// observer + duplicate fault flood + private data redaction, 1,000 cycles
// ---------------------------------------------------------------------------

#[test]
fn task19_recycled_cell_disconnect_race_redaction_and_1000_mount_cycles() {
    let clock = Arc::new(ManualClock::new());
    let service = Arc::new(FakeService::new());
    service.set_initial_state("row-A", 1, "A-v1");
    service.set_initial_state("row-B", 1, "B-v1");

    let failing_calls = Arc::new(AtomicUsize::new(0));
    let failing_obs = Arc::new(FailingObserver {
        calls: failing_calls.clone(),
    });
    let recording_obs = Arc::new(RecordingSdkObserver::default());
    let sink = Arc::new(Sink::default());
    let events = Arc::new(MountEvents::default());
    let offer = Offer::default();

    let mut engine = EngineBuilder::new(EngineConfig {
        admission: Admission::new(Limits::default()).expect("limits"),
        platform: Platform::Android,
        renderer: Some(controls_with(false)),
        debug: true,
    })
    .vm_factory(LuauFactory::new())
    .plugin(Components)
    .plugin(WorkPlugin::new(service.clone()))
    .allow_grants("recycle-app", ["session"])
    .plugin(WrongModePlugin)
    .plugin(ObserverPlugin(failing_obs, "@example/fail-obs-plugin"))
    .plugin(ObserverPlugin(
        recording_obs.clone(),
        "@example/rec-obs-plugin",
    ))
    .plugin(offer.clone())
    .provider("@test/offer")
    .text_port(Arc::new(FakeMeasurer::default()))
    .batch_sink(sink.clone())
    .observer(events.clone())
    .clock(clock.clone())
    .build()
    .expect("engine")
    .manual();

    let main_src = r#"--!strict
local ui = require("@perigee/std")
local work = require("@example/work")
local wrong = require("@example/wrong-mode")

return function()
    local rows, set_rows = ui.signal({ "row-A" })
    local last_clicked, set_last_clicked = ui.signal("none")
    local flood_trigger, set_flood_trigger = ui.signal(0)

    return ui.View({
        ui.Text({ text = function() return "clicked:" .. last_clicked() end }),
        ui.For({
            each = rows,
            key = function(id: string) return id end,
            render = function(item)
                local topic = item()
                local stream = work.status({ topic = topic })
                return ui.Button({
                    label = function() return topic .. ":" .. (stream.value() or "") end,
                    on_press = function() set_last_clicked(topic) end,
                })
            end,
        }),
        ui.Button({
            label = "SwitchRow",
            on_press = function() set_rows({ "row-B" }) end,
        }),
        ui.Catch({
            render = function()
                return ui.Text({
                    text = function()
                        if flood_trigger() > 0 then
                            wrong.secret_fail()
                        end
                        return "secret-panel-ok"
                    end,
                })
            end,
            fallback = function(fault, reset)
                return ui.View({
                    ui.Text({ text = `fallback:{fault.code}:{fault.phase}:{fault.incident}` }),
                    ui.Button({
                        label = "Recover",
                        on_press = function()
                            set_flood_trigger(0)
                            reset()
                        end,
                    }),
                })
            end,
        }),
        ui.Button({
            label = "FloodFault",
            on_press = function()
                -- Trigger duplicate faults carrying synthetic private data in detail.
                for _ = 1, 20 do
                    pcall(function() wrong.secret_fail() end)
                end
                set_flood_trigger(flood_trigger() + 1)
            end,
        }),
    })
end
"#;

    offer.set(make_bundle(
        "recycle-app",
        &[("main.luau", main_src)],
        &["@example/work", "@example/wrong-mode"],
        &[],
    ));
    let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");
    let mut client = show(&mut engine, &sink, &bundle, 1);

    let row_a_node = client.find_by_label("row-A:A-v1").expect("row A button");
    let stale_event_for_a = client.press_event(&row_a_node);
    let stream_a = service.streams_for("row-A").pop().expect("stream A");

    // Switch identity from row-A to row-B -> row-A stream disconnected once!
    client.press("SwitchRow");
    engine.settle();
    client.publish();
    assert_eq!(stream_a.cancel_count(), 1);
    assert!(client.find_by_label("row-B:B-v1").is_some());

    // Old event targeting row-A's retired node/binding_gen CANNOT affect row-B!
    client
        .handle
        .send(ToEngine::Event(stale_event_for_a))
        .expect("send stale");
    // Late reply racing disconnect on row-A is rejected cleanly!
    assert_eq!(
        stream_a.sender.try_send(StreamUpdate::Snapshot {
            version: 9,
            value: "late-A".to_owned(),
        }),
        Err(StreamSendError::Closed)
    );
    engine.settle();
    client.publish();
    assert_eq!(client.texts()[0], "clicked:none");

    // Failing observer + duplicate fault flood + synthetic private data redaction.
    client.press("FloodFault");
    settle_until(&mut engine, &mut client, |c| {
        c.texts().iter().any(|t| t.starts_with("fallback:"))
    });
    // Failing observer panicked but was contained; engine kept running & recovered.
    assert!(engine.handle.observer_stats().observer_panics >= 1);
    assert!(failing_calls.load(Ordering::Acquire) >= 1);
    // Private string MUST NEVER appear in fallback text, incident IDs, or mount events!
    for text in client.texts() {
        assert!(
            !text.contains("SECRET_TOKEN_99999"),
            "private data leaked into UI text: {text}"
        );
    }
    for ev in events.take(client.mount) {
        let rendered = format!("{ev:?}");
        assert!(
            !rendered.contains("SECRET_TOKEN_99999"),
            "private data leaked into mount event: {rendered}"
        );
    }
    client.press("Recover");
    settle_until(&mut engine, &mut client, |c| {
        c.texts().iter().any(|t| t == "secret-panel-ok")
    });

    engine.handle.dispose(client.mount).expect("dispose");
    engine.settle();

    // 1,000 headless mount/dispose cycles on a clean engine -> zero leaked streams or jobs!
    let cycle_service = Arc::new(FakeService::new());
    let cycle_offer = Offer::default();
    let mut cycle_engine = EngineBuilder::new(EngineConfig {
        admission: Admission::new(Limits::default()).expect("limits"),
        platform: Platform::Android,
        renderer: None,
        debug: true,
    })
    .vm_factory(LuauFactory::new())
    .plugin(Components)
    .plugin(WorkPlugin::new(cycle_service.clone()))
    .allow_grants("cycle-app", ["session"])
    .plugin(cycle_offer.clone())
    .provider("@test/offer")
    .text_port(Arc::new(FakeMeasurer::default()))
    .batch_sink(Arc::new(Sink::default()))
    .observer(Arc::new(MountEvents::default()))
    .clock(clock)
    .build()
    .expect("cycle engine")
    .manual();

    let cycle_src = r#"--!strict
local ui = require("@perigee/std")
local work = require("@example/work")

return function()
    local _stream = work.status({ topic = "cycle" })
    ui.spawn(function()
        local _ = work.submit({ op_id = "cy", payload = "p" })
    end)
    return ui.Show({
        when = function() return false end,
        render = function() return ui.View({}) end,
    })
end
"#;
    cycle_offer.set(make_bundle(
        "cycle-app",
        &[("main.luau", cycle_src)],
        &["@example/work"],
        &[],
    ));
    let cycle_bundle = cycle_engine
        .handle
        .load_bundle(&BTreeMap::new())
        .expect("bundle");
    for _ in 0..1_000 {
        let id = cycle_engine
            .handle
            .start_headless(
                HeadlessRequest::new(cycle_bundle.clone(), default_env()).grant("session"),
            )
            .expect("start headless");
        cycle_engine.settle();
        cycle_engine.handle.dispose_headless(id).expect("dispose");
        cycle_engine.settle();
    }
    let cycle_streams = cycle_service.streams_for("cycle");
    assert_eq!(cycle_streams.len(), 1_000);
    assert!(
        cycle_streams
            .iter()
            .all(|handle| handle.cancel_count() == 1),
        "every stream must disconnect exactly once"
    );
    assert_eq!(cycle_engine.handle.stream_stats().active_streams, 0);
    assert_eq!(cycle_engine.handle.worker_stats().active_jobs, 0);
    assert_eq!(cycle_engine.handle.usage().headless_contexts.used, 0);
}

// ---------------------------------------------------------------------------
// Task 20 Test 1: Android-only plugin with/without it, missing & conflicting
// requirements, optional fallback on unsupported target vs required rejection
// ---------------------------------------------------------------------------

#[test]
fn task20_android_only_plugin_requirements_and_optional_fallback() {
    let offer = Offer::default();

    // 1. Missing unaccepted requirement on Android is rejected at registry build time.
    let missing = RegistryBuilder::new(Platform::Android)
        .plugin(Arc::new(Components))
        .plugin(Arc::new(offer.clone()))
        .plugin(Arc::new(AndroidOnlyPlugin::new()))
        .bundles_from("@test/offer")
        .build()
        .expect_err("unaccepted receiver requirement must fail");
    assert!(matches!(
        missing,
        RegistryError::MissingRequirement { ref plugin, .. } if plugin == ANDROID_EVENTS_MODULE
    ));

    // 2. Conflicting receiver requirement from another plugin is rejected.
    let conflict = RegistryBuilder::new(Platform::Android)
        .plugin(Arc::new(Components))
        .plugin(Arc::new(offer.clone()))
        .plugin(Arc::new(AndroidOnlyPlugin::new()))
        .plugin(Arc::new(AndroidOnlyPlugin::conflicting_receiver(
            "@example/conflict",
            "other-value",
        )))
        .accept_requirement(AndroidOnlyPlugin::receiver_requirement())
        .bundles_from("@test/offer")
        .build()
        .expect_err("conflicting requirement must fail");
    assert!(matches!(
        conflict,
        RegistryError::ConflictingRequirement { .. }
    ));

    // 3. EngineBuilder with AndroidOnlyPlugin + accepted requirement on Android works!
    let optional_src = r#"--!strict
local ui = require("@perigee/std")

return function()
    local label = "fallback"
    if ui.has_module("@example/android-events") then
        local events = require("@example/android-events")
        label = events.ping({ tag = "ok" })
    end
    return ui.Text({ text = label })
end
"#;
    let required_src = r#"--!strict
local ui = require("@perigee/std")
local events = require("@example/android-events")
return function()
    return ui.Text({ text = events.ping({ tag = "req" }) })
end
"#;

    let build_for = |platform: Platform, include_android_plugin: bool| {
        let sink = Arc::new(Sink::default());
        let events = Arc::new(MountEvents::default());
        let clock = Arc::new(ManualClock::new());
        let local_offer = Offer::default();
        let mut builder = EngineBuilder::new(EngineConfig {
            admission: Admission::new(Limits::default()).expect("limits"),
            platform,
            renderer: Some(controls_with(false)),
            debug: true,
        })
        .vm_factory(LuauFactory::new())
        .plugin(Components)
        .plugin(local_offer.clone())
        .provider("@test/offer")
        .text_port(Arc::new(FakeMeasurer::default()))
        .batch_sink(sink.clone())
        .observer(events)
        .clock(clock);

        if include_android_plugin {
            builder = builder.plugin(AndroidOnlyPlugin::new());
            if platform == Platform::Android {
                builder = builder.accept_requirement(AndroidOnlyPlugin::receiver_requirement());
            }
        }
        (builder.build(), local_offer, sink)
    };

    // (a) Android WITH AndroidOnlyPlugin -> optional & required both run native module.
    let (res, offer_a, sink_a) = build_for(Platform::Android, true);
    let mut eng_a = res.expect("android engine with plugin").manual();
    offer_a.set(make_bundle(
        "opt-pack",
        &[("main.luau", optional_src)],
        &[],
        &[ANDROID_EVENTS_MODULE],
    ));
    let opt_bundle = eng_a.handle.load_bundle(&BTreeMap::new()).expect("opt");
    let client_a = show(&mut eng_a, &sink_a, &opt_bundle, 1);
    assert_eq!(client_a.texts(), ["android:ok"]);
    eng_a.handle.dispose(client_a.mount).expect("dispose");
    eng_a.settle();

    // (b) Unsupported target (Platform::Ios) WITH AndroidOnlyPlugin ->
    //     optional import falls back cleanly, while required import blocks activation!
    let (res, offer_ios, sink_ios) = build_for(Platform::Ios, true);
    let mut eng_ios = res.expect("ios engine ignores android-only reqs").manual();
    offer_ios.set(make_bundle(
        "opt-pack",
        &[("main.luau", optional_src)],
        &[],
        &[ANDROID_EVENTS_MODULE],
    ));
    let ios_opt_bundle = eng_ios
        .handle
        .load_bundle(&BTreeMap::new())
        .expect("opt on ios");
    let client_ios = show(&mut eng_ios, &sink_ios, &ios_opt_bundle, 1);
    assert_eq!(client_ios.texts(), ["fallback"]);
    eng_ios.handle.dispose(client_ios.mount).expect("dispose");
    eng_ios.settle();

    offer_ios.set(make_bundle(
        "req-pack",
        &[("main.luau", required_src)],
        &[ANDROID_EVENTS_MODULE],
        &[],
    ));
    let ios_req_err = eng_ios
        .handle
        .load_bundle(&BTreeMap::new())
        .expect_err("required android module must block activation on iOS");
    assert!(matches!(
        ios_req_err,
        LoadError::Pack(PackError::Incompatible { ref needs, found: None, .. })
            if needs == ANDROID_EVENTS_MODULE
    ));

    // (c) Android WITHOUT AndroidOnlyPlugin -> optional falls back, required blocks activation.
    let (res, offer_no, sink_no) = build_for(Platform::Android, false);
    let mut eng_no = res.expect("android engine without plugin").manual();
    offer_no.set(make_bundle(
        "opt-pack",
        &[("main.luau", optional_src)],
        &[],
        &[ANDROID_EVENTS_MODULE],
    ));
    let no_opt = eng_no.handle.load_bundle(&BTreeMap::new()).expect("opt");
    let client_no = show(&mut eng_no, &sink_no, &no_opt, 1);
    assert_eq!(client_no.texts(), ["fallback"]);
    eng_no.handle.dispose(client_no.mount).expect("dispose");
    eng_no.settle();

    offer_no.set(make_bundle(
        "req-pack",
        &[("main.luau", required_src)],
        &[ANDROID_EVENTS_MODULE],
        &[],
    ));
    assert!(matches!(
        eng_no.handle.load_bundle(&BTreeMap::new()),
        Err(LoadError::Pack(PackError::Incompatible { .. }))
    ));

    // Also verify EngineBuilder surfaces RegistryError::MissingRequirement when unaccepted.
    let err = EngineBuilder::new(EngineConfig {
        admission: Admission::new(Limits::default()).expect("limits"),
        platform: Platform::Android,
        renderer: None,
        debug: true,
    })
    .vm_factory(LuauFactory::new())
    .plugin(Components)
    .plugin(AndroidOnlyPlugin::new())
    .plugin(offer)
    .provider("@test/offer")
    .text_port(Arc::new(FakeMeasurer::default()))
    .batch_sink(Arc::new(Sink::default()))
    .observer(Arc::new(MountEvents::default()))
    .clock(Arc::new(ManualClock::new()))
    .build()
    .err()
    .expect("missing req");
    assert!(matches!(
        err,
        BuildError::Registry(RegistryError::MissingRequirement { .. })
    ));
}

// ---------------------------------------------------------------------------
// Task 20 Test 2: Headless Lua subscription receiving typed HostEvents with
// no renderer, cancellation, deadline, missing consumer, queue limits, stale
// drop after restart, UI-only Unavailable, UI health & fault isolation, and
// concurrent UI + headless contexts hitting shared host_heap_bytes ceiling
// ---------------------------------------------------------------------------

#[test]
fn task20_headless_host_events_isolation_and_shared_heap_ceiling() {
    let clock = Arc::new(ManualClock::new());
    let service = Arc::new(FakeService::new());
    let sdk_obs = Arc::new(RecordingSdkObserver::default());
    let sink = Arc::new(Sink::default());
    let mount_events = Arc::new(MountEvents::default());
    let offer = Offer::default();

    // Part A: Pure headless engine with NO renderer (`renderer: None`).
    let headless_limits = Limits {
        surface_messages: 4,
        ..Limits::default()
    };
    let mut headless_engine = EngineBuilder::new(EngineConfig {
        admission: Admission::new(headless_limits).expect("limits"),
        platform: Platform::Android,
        renderer: None,
        debug: true,
    })
    .vm_factory(LuauFactory::new())
    .plugin(Components)
    .plugin(WorkPlugin::new(service.clone()))
    .allow_grants("headless-pack", ["session"])
    .plugin(ObserverPlugin(sdk_obs.clone(), "@example/headless-obs"))
    .plugin(offer.clone())
    .provider("@test/offer")
    .text_port(Arc::new(FakeMeasurer::default()))
    .batch_sink(sink.clone())
    .observer(mount_events.clone())
    .clock(clock.clone())
    .build()
    .expect("headless engine")
    .manual();

    let headless_src = r#"--!strict
local ui = require("@perigee/std")
local work = require("@example/work")

return function(input: () -> any)
    local _stream = work.status({ topic = "bg" })
    ui.effect(function()
        local msg = input()
        if type(msg) == "table" and msg.channel == "app.events" then
            local payload = msg.payload
            if type(payload) == "table" and type(payload.op) == "string" then
                work.submit({ op_id = payload.op, payload = tostring(payload.tag or "") })
            end
        elseif msg == "try_ui" then
            -- Must fail with FaultCode::Unavailable in headless context!
            ui.View({})
        elseif msg == "crash" then
            error("headless script failure")
        end
    end)
    return ui.Show({
        when = function() return false end,
        render = function() return ui.View({}) end,
    })
end
"#;

    offer.set(make_bundle(
        "headless-pack",
        &[("main.luau", headless_src)],
        &["@example/work"],
        &[],
    ));
    let bundle = headless_engine
        .handle
        .load_bundle(&BTreeMap::new())
        .expect("bundle");

    // 1. Missing consumer -> dropped_no_consumer increments.
    headless_engine
        .handle
        .send_host_event(HostEvent::new(
            "app.events",
            Value::Str("nobody".to_owned()),
        ))
        .expect("enqueue");
    headless_engine.settle();
    assert_eq!(
        headless_engine
            .handle
            .host_event_stats()
            .dropped_no_consumer,
        1
    );

    // 2. Typed HostEvent routed to live headless Lua subscription with no renderer!
    let h1 = headless_engine
        .handle
        .start_headless(
            HeadlessRequest::new(bundle.clone(), default_env())
                .grant("session")
                .channel("app.events")
                .deadline_ms(5_000),
        )
        .expect("start h1");
    headless_engine.settle();

    headless_engine
        .handle
        .send_host_event(HostEvent::new(
            "app.events",
            Value::record([
                ("op", Value::Str("bg-1".to_owned())),
                ("tag", Value::Str("hello".to_owned())),
            ]),
        ))
        .expect("send event");
    headless_engine.settle();
    assert_eq!(headless_engine.handle.host_event_stats().delivered, 1);
    assert!(service.is_committed("bg-1"));

    // 3. Queue limit (surface_messages == 4): 5th queued event refused with Refused::Full.
    for i in 0..4 {
        headless_engine
            .handle
            .send_host_event(HostEvent::new("other", Value::Number(i as f64)))
            .expect("fits in queue");
    }
    assert_eq!(
        headless_engine
            .handle
            .send_host_event(HostEvent::new("other", Value::Number(99.0))),
        Err(Refused::Full)
    );
    headless_engine.settle();

    // 4. Cancellation tears down headless context & its streams cleanly.
    headless_engine.handle.cancel_headless(h1).expect("cancel");
    headless_engine.settle();
    assert_eq!(headless_engine.handle.usage().headless_contexts.used, 0);
    assert_eq!(headless_engine.handle.stream_stats().active_streams, 0);

    // 5. Deadline expiry terminates headless context cleanly.
    let _h2 = headless_engine
        .handle
        .start_headless(
            HeadlessRequest::new(bundle.clone(), default_env())
                .grant("session")
                .deadline_ms(1_000),
        )
        .expect("start h2");
    headless_engine.settle();
    assert_eq!(headless_engine.handle.usage().headless_contexts.used, 1);
    clock.advance(1_001);
    headless_engine.settle();
    assert_eq!(headless_engine.handle.usage().headless_contexts.used, 0);

    // 6. Stale event queued BEFORE context restart is dropped, not delivered to new context!
    headless_engine
        .handle
        .send_host_event(HostEvent::new(
            "app.events",
            Value::record([("op", Value::Str("stale-op".to_owned()))]),
        ))
        .expect("enqueue stale");
    let h3 = headless_engine
        .handle
        .start_headless(
            HeadlessRequest::new(bundle.clone(), default_env())
                .grant("session")
                .channel("app.events"),
        )
        .expect("start h3");
    headless_engine.settle();
    assert!(!service.is_committed("stale-op"));
    assert!(headless_engine.handle.host_event_stats().dropped_stale >= 1);
    headless_engine
        .handle
        .dispose_headless(h3)
        .expect("dispose h3");
    headless_engine.settle();

    // 7. UI-only operation in headless Lua fails with FaultCode::Unavailable!
    let _h_ui = headless_engine
        .handle
        .start_headless(
            HeadlessRequest::new(bundle.clone(), default_env())
                .grant("session")
                .input(Value::Str("try_ui".to_owned())),
        )
        .expect("start h_ui");
    headless_engine.settle();
    assert!(
        lock(&sdk_obs.lifecycle).iter().any(|ev| matches!(
            ev,
            LifecycleEvent::HeadlessFailed { fault, .. } if fault.code == FaultCode::Unavailable
        )),
        "UI op in headless Lua must fail with Unavailable: {:?}",
        lock(&sdk_obs.lifecycle)
    );

    // Part B: Concurrent UI + headless contexts sharing host_heap_bytes ceiling,
    // headless completion never marking UI mount healthy, and headless failure never entering UI Catch!
    let k = 1024 * 1024;
    let tight_shared = Limits {
        host_heap_bytes: 16 * k,
        ui_contexts: 2,
        headless_contexts: 2,
        ui_heap_bytes: 8 * k,
        headless_heap_bytes: 8 * k,
        ..Limits::default()
    };
    let shared_obs = Arc::new(RecordingSdkObserver::default());
    let shared_sink = Arc::new(Sink::default());
    let shared_mount_events = Arc::new(MountEvents::default());
    let shared_offer = Offer::default();

    let mut shared_engine = EngineBuilder::new(EngineConfig {
        admission: Admission::new(tight_shared).expect("tight shared limits"),
        platform: Platform::Android,
        renderer: Some(controls_with(false)),
        debug: true,
    })
    .vm_factory(LuauFactory::new())
    .plugin(Components)
    .plugin(WorkPlugin::new(service.clone()))
    .allow_grants("hl-pack", ["session"])
    .plugin(ObserverPlugin(shared_obs.clone(), "@example/shared-obs"))
    .plugin(shared_offer.clone())
    .provider("@test/offer")
    .text_port(Arc::new(FakeMeasurer::default()))
    .batch_sink(shared_sink.clone())
    .observer(shared_mount_events.clone())
    .clock(clock)
    .build()
    .expect("shared engine")
    .manual();

    let ui_src = r#"--!strict
local ui = require("@perigee/std")
return function()
    return ui.Catch({
        render = function() return ui.Text({ text = "ui-healthy" }) end,
        fallback = function(_fault, _reset) return ui.Text({ text = "ui-caught" }) end,
    })
end
"#;
    shared_offer.set(make_bundle("ui-pack", &[("main.luau", ui_src)], &[], &[]));
    let ui_bundle = shared_engine
        .handle
        .load_bundle(&BTreeMap::new())
        .expect("ui bundle");
    shared_offer.set(make_bundle(
        "hl-pack",
        &[("main.luau", headless_src)],
        &["@example/work"],
        &[],
    ));
    let hl_bundle = shared_engine
        .handle
        .load_bundle(&BTreeMap::new())
        .expect("hl bundle");

    // Mount UI (8 MiB, not yet attached/acked so NOT healthy yet).
    let ui_mount = shared_engine
        .handle
        .mount(MountRequest {
            surface: SurfaceId(1),
            kind: MountKind::Ui,
            bundle: ui_bundle.clone(),
            env: default_env(),
            input: None,
        })
        .expect("ui mount");
    shared_engine.settle();
    assert_eq!(shared_engine.handle.usage().heap_bytes.used, 8 * k);

    // Start headless (8 MiB) -> hits exact 16 MiB shared ceiling!
    let hl_run = shared_engine
        .handle
        .start_headless(
            HeadlessRequest::new(hl_bundle.clone(), default_env())
                .grant("session")
                .channel("app.events"),
        )
        .expect("hl mount");
    shared_engine.settle();
    assert_eq!(shared_engine.handle.usage().heap_bytes.used, 16 * k);
    assert_eq!(shared_engine.handle.usage().heap_bytes.peak, 16 * k);

    // Third context (UI or headless) is refused cleanly with Refused::Full!
    assert_eq!(
        shared_engine
            .handle
            .start_headless(HeadlessRequest::new(hl_bundle.clone(), default_env())),
        Err(Refused::Full)
    );
    assert_eq!(
        shared_engine.handle.mount(MountRequest {
            surface: SurfaceId(2),
            kind: MountKind::Ui,
            bundle: ui_bundle,
            env: default_env(),
            input: None,
        }),
        Err(Refused::Full)
    );

    // Completing headless work NEVER marks the unattached UI mount healthy.
    shared_engine
        .handle
        .send_host_event(HostEvent::new(
            "app.events",
            Value::record([("op", Value::Str("bg-2".to_owned()))]),
        ))
        .expect("send");
    shared_engine.settle();
    shared_engine
        .handle
        .dispose_headless(hl_run)
        .expect("dispose hl");
    shared_engine.settle();
    assert!(
        !lock(&shared_obs.lifecycle)
            .iter()
            .any(|ev| matches!(ev, LifecycleEvent::MountHealthy { .. })),
        "headless completion must never mark UI mount healthy"
    );

    // Now attach UI so we can inspect its Catch boundary, then crash a headless context.
    let mut ui_client = Client::new(shared_engine.handle.clone(), shared_sink, ui_mount);
    ui_client.attach(default_env());
    shared_engine.settle();
    ui_client.publish();
    shared_engine.settle();
    assert_eq!(ui_client.texts(), ["ui-healthy"]);

    let _hl_crash = shared_engine
        .handle
        .start_headless(
            HeadlessRequest::new(hl_bundle, default_env())
                .grant("session")
                .input(Value::Str("crash".to_owned())),
        )
        .expect("hl crash");
    shared_engine.settle();
    ui_client.publish();
    assert!(
        lock(&shared_obs.lifecycle)
            .iter()
            .any(|ev| matches!(ev, LifecycleEvent::HeadlessFailed { .. })),
        "headless failure must be reported to host"
    );
    assert_eq!(
        ui_client.texts(),
        ["ui-healthy"],
        "headless failure must never enter UI boundary"
    );

    shared_engine.handle.dispose(ui_mount).expect("dispose ui");
    shared_engine.settle();
    assert_eq!(shared_engine.handle.usage().heap_bytes.used, 0);
}
