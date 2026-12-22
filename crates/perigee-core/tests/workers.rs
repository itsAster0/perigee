//! Deterministic tests for module dispatch, bounded worker pool, deferred work, panics and
//! session retirement. Zero sleeps or wall-clock reads.

#![forbid(unsafe_code)]

mod common;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use common::*;
use perigee_builtins::Components;
use perigee_core::*;
use perigee_sdk::limits::Limits;
use perigee_sdk::{
    Call, CancelFlag, ContextScope, DeliveryClosed, ExitGuard, LifecycleEvent, Module,
    ModuleFactory, Observer as SdkObserver, PendingWork, Plugin, PluginError, Registrar, Reply,
    Responder, SDK_VERSION, current_call,
};
use perigee_test::{FakeFactory, ManualClock, Script};
use perigee_types::error::{FaultCode, Phase};
use perigee_types::schema::Platform;
use perigee_types::{
    Clock, Fault, ModuleFault, ModuleLimits, ModuleOpSpec, ModuleSpec, OpId, OpMode, OwnerId,
    SessionGen, SurfaceId, TaskId, Value, Version, VersionRange,
};
use perigee_vm::{Host, HostError, ModuleCallOutcome, ScriptInput, VmConfig, VmFault};

#[derive(Clone, Default)]
struct Latch {
    state: Arc<(Mutex<bool>, Condvar)>,
}

impl Latch {
    fn release(&self) {
        let (lock, cv) = &*self.state;
        *lock.lock().expect("latch") = true;
        cv.notify_all();
    }

    fn wait(&self) {
        let (lock, cv) = &*self.state;
        let mut ready = lock.lock().expect("latch");
        while !*ready {
            ready = cv.wait(ready).expect("latch");
        }
    }
}

#[derive(Clone, Default)]
struct CounterWait {
    state: Arc<(Mutex<usize>, Condvar)>,
}

impl CounterWait {
    fn inc(&self) {
        let (lock, cv) = &*self.state;
        *lock.lock().expect("counter") += 1;
        cv.notify_all();
    }

    fn wait_at_least(&self, target: usize) {
        let (lock, cv) = &*self.state;
        let mut value = lock.lock().expect("counter");
        while *value < target {
            value = cv.wait(value).expect("counter");
        }
    }
}

#[derive(Clone, Default)]
struct RecordingSdkObserver {
    faults: Arc<Mutex<Vec<Fault>>>,
    lifecycle: Arc<Mutex<Vec<LifecycleEvent>>>,
}

impl SdkObserver for RecordingSdkObserver {
    fn id(&self) -> &str {
        "@test/sdk-observer"
    }

    fn on_fault(&self, fault: Fault) {
        self.faults.lock().expect("faults").push(fault);
    }

    fn on_lifecycle(&self, event: LifecycleEvent) {
        self.lifecycle.lock().expect("lifecycle").push(event);
    }
}

struct SdkObserverPlugin(Arc<RecordingSdkObserver>);

impl Plugin for SdkObserverPlugin {
    fn id(&self) -> &str {
        "@test/sdk-observer-plugin"
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar<'_>) -> Result<(), PluginError> {
        registrar.observer(self.0.clone());
        Ok(())
    }
}

type OutcomeList = Vec<(TaskId, OwnerId, Result<Value, Fault>)>;

/// Script driven by a test closure on `Data` and recording every `TaskResolved`.
#[derive(Clone, Default)]
struct ScriptLog {
    outcomes: Arc<Mutex<OutcomeList>>,
    sync_results: Arc<Mutex<Vec<Result<ModuleCallOutcome, HostError>>>>,
    has_checks: Arc<Mutex<Vec<(String, bool)>>>,
    in_turn: Arc<AtomicBool>,
    reentered: Arc<AtomicBool>,
}

impl ScriptLog {
    fn take_outcomes(&self) -> OutcomeList {
        std::mem::take(&mut *self.outcomes.lock().expect("outcomes"))
    }

    fn take_sync(&self) -> Vec<Result<ModuleCallOutcome, HostError>> {
        std::mem::take(&mut *self.sync_results.lock().expect("sync"))
    }
}

enum Cmd {
    Has(String),
    Call {
        owner: OwnerId,
        module: String,
        op: OpId,
        args: Value,
        timeout_ms: Option<u64>,
    },
    Cancel(TaskId),
    OpenOwner {
        parent: OwnerId,
        out: Arc<Mutex<Option<OwnerId>>>,
    },
    ReleaseOwner(OwnerId),
}

#[derive(Clone, Default)]
struct CmdQueue(Arc<Mutex<Vec<Cmd>>>);

impl CmdQueue {
    fn push(&self, cmd: Cmd) {
        self.0.lock().expect("cmd").push(cmd);
    }
}

struct DriverScript {
    log: ScriptLog,
    cmds: CmdQueue,
}

impl Script for DriverScript {
    fn dispatch(&mut self, input: &ScriptInput, host: &mut dyn Host) -> Result<(), VmFault> {
        if self.log.in_turn.swap(true, Ordering::AcqRel) {
            self.log.reentered.store(true, Ordering::Release);
        }
        match input {
            ScriptInput::Data(_) => {
                let drained: Vec<Cmd> = std::mem::take(&mut *self.cmds.0.lock().expect("cmd"));
                for cmd in drained {
                    match cmd {
                        Cmd::Has(name) => {
                            let found = host.has_module(&name);
                            self.log.has_checks.lock().expect("has").push((name, found));
                        }
                        Cmd::Call {
                            owner,
                            module,
                            op,
                            args,
                            timeout_ms,
                        } => {
                            let res = host.call_module(owner, &module, op, args, timeout_ms);
                            self.log.sync_results.lock().expect("sync").push(res);
                        }
                        Cmd::Cancel(task) => host.cancel_task(task),
                        Cmd::OpenOwner { parent, out } => {
                            let opened = host.open_owner(parent).expect("open owner");
                            *out.lock().expect("out") = Some(opened);
                        }
                        Cmd::ReleaseOwner(owner) => {
                            host.release_owner(owner).expect("release owner");
                        }
                    }
                }
            }
            ScriptInput::TaskResolved {
                task,
                owner,
                result,
            } => {
                self.log
                    .outcomes
                    .lock()
                    .expect("outcomes")
                    .push((*task, *owner, result.clone()));
            }
            _ => {}
        }
        self.log.in_turn.store(false, Ordering::Release);
        Ok(())
    }
}

fn bundle_with_modules(id: &str, declared: &[&str]) -> perigee_types::pack::Candidate {
    pack_with(id, |manifest| {
        for name in declared {
            manifest
                .modules
                .insert((*name).to_owned(), "1.0..2.0".parse().expect("valid range"));
        }
    })
}

struct ModulePlugin {
    id: String,
    factories: Vec<Arc<dyn ModuleFactory>>,
}

impl Plugin for ModulePlugin {
    fn id(&self) -> &str {
        &self.id
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar<'_>) -> Result<(), PluginError> {
        for factory in &self.factories {
            registrar.module(factory.clone());
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Test 1 & 2: Sync echo, undeclared module, wrong reply mode, limits & per-context isolation
// ---------------------------------------------------------------------------

struct EchoFactory {
    spec: ModuleSpec,
    opens: Arc<AtomicUsize>,
}

impl EchoFactory {
    fn new(name: &'static str, limits: ModuleLimits) -> Self {
        Self {
            spec: ModuleSpec {
                name: name.into(),
                version: Version::new(1, 0),
                doc: String::new(),
                platforms: vec![],
                grants: vec![],
                ops: vec![
                    ModuleOpSpec::new(1, "echo", OpMode::Sync),
                    ModuleOpSpec::new(2, "counter", OpMode::Sync),
                    ModuleOpSpec::new(3, "wrong_reply", OpMode::Sync),
                    ModuleOpSpec::new(4, "huge_result", OpMode::Sync),
                ],
                limits,
            },
            opens: Arc::new(AtomicUsize::new(0)),
        }
    }
}

struct EchoModule {
    count: u64,
}

impl Module for EchoModule {
    fn call(&mut self, _cx: &mut Call<'_>, op: OpId, args: Value) -> Result<Reply, ModuleFault> {
        match op.0 {
            1 => Ok(Reply::Ready(args)),
            2 => {
                self.count += 1;
                Ok(Reply::Ready(Value::Number(self.count as f64)))
            }
            3 => Ok(Reply::Pending(PendingWork::worker(|_| Ok(Value::Null)))),
            4 => Ok(Reply::Ready(Value::Str("x".repeat(4096)))),
            _ => Err(ModuleFault::invalid_argument("unknown op")),
        }
    }
}

impl ModuleFactory for EchoFactory {
    fn spec(&self) -> &ModuleSpec {
        &self.spec
    }

    fn open(&self, _scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        self.opens.fetch_add(1, Ordering::AcqRel);
        Ok(Box::new(EchoModule { count: 0 }))
    }
}

/// Answers with the call that its code ran for.
struct CallIdModule(ModuleSpec);

impl CallIdModule {
    fn new() -> Self {
        let mut spec = EchoFactory::new("@test/calls", ModuleLimits::default()).spec;
        spec.ops = vec![
            ModuleOpSpec::new(1, "sync", OpMode::Sync),
            ModuleOpSpec::new(2, "worker", OpMode::Async),
            ModuleOpSpec::new(3, "deferred", OpMode::Async),
        ];
        Self(spec)
    }
}

fn call_now() -> Value {
    Value::Number(current_call().map_or(0.0, |call| call.0 as f64))
}

impl Module for CallIdModule {
    fn call(&mut self, _cx: &mut Call<'_>, op: OpId, _args: Value) -> Result<Reply, ModuleFault> {
        Ok(match op.0 {
            1 => Reply::Ready(call_now()),
            2 => Reply::Pending(PendingWork::worker(|_| Ok(call_now()))),
            _ => Reply::Pending(PendingWork::deferred(|reply, _guard, _cancel| {
                let _ = reply.deliver_ok(call_now());
                Ok(())
            })),
        })
    }
}

impl ModuleFactory for CallIdModule {
    fn spec(&self) -> &ModuleSpec {
        &self.0
    }

    fn open(&self, _scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(Self(self.0.clone())))
    }
}

#[test]
fn plugin_code_knows_the_call_it_runs_for() {
    let log = ScriptLog::default();
    let cmds = CmdQueue::default();
    let offer = Offer::default();
    offer.set(bundle_with_modules("@test/app", &["@test/calls"]));
    let mut engine = build_driver_engine(
        Limits::default(),
        vec![Arc::new(ModulePlugin {
            id: "@test/calls".to_owned(),
            factories: vec![Arc::new(CallIdModule::new())],
        })],
        log.clone(),
        cmds.clone(),
        Arc::new(ManualClock::new()),
        offer,
    );
    let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");
    let mount = engine
        .handle
        .mount(MountRequest {
            surface: SurfaceId(1),
            kind: MountKind::Ui,
            bundle,
            env: env(),
            input: None,
        })
        .expect("mount");
    engine.settle();
    for op in [1, 2, 3] {
        cmds.push(Cmd::Call {
            owner: OwnerId(0),
            module: "@test/calls".to_owned(),
            op: OpId(op),
            args: Value::Null,
            timeout_ms: None,
        });
    }
    engine.handle.update_input(mount, Value::Null).expect("go");
    engine.settle();
    let mut outcomes = Vec::new();
    while outcomes.len() < 2 {
        engine.settle();
        outcomes.extend(log.take_outcomes());
        std::thread::yield_now();
    }

    let started = log.take_sync();
    let Ok(ModuleCallOutcome::Ready(Value::Number(sync))) = started[0] else {
        panic!("{started:?}");
    };
    assert!(sync > 0.0);
    // A pending call has one number for both.
    for (task, _, result) in &outcomes {
        assert_eq!(result, &Ok(Value::Number(task.0 as f64)));
        assert!(task.0 as f64 > sync);
    }
    assert_ne!(outcomes[0].0, outcomes[1].0);
    assert_eq!(current_call(), None);
}

fn build_driver_engine(
    limits: Limits,
    plugins: Vec<Arc<dyn Plugin>>,
    log: ScriptLog,
    cmds: CmdQueue,
    clock: Arc<ManualClock>,
    offer: Offer,
) -> Manual {
    let admission = Admission::new(limits).expect("limits");
    let world = World::sharing(admission);
    let factory = FakeFactory::new(move |_cfg: &VmConfig| {
        Ok(Box::new(DriverScript {
            log: log.clone(),
            cmds: cmds.clone(),
        }) as Box<dyn Script>)
    });
    let mut builder = EngineBuilder::new(EngineConfig {
        admission: world.admission.clone(),
        platform: Platform::Android,
        renderer: Some(controls()),
        debug: true,
    })
    .vm_factory(factory)
    .plugin(Components)
    .plugin(offer)
    .provider("@test/offer")
    .allow_grants("app", ["session"])
    .text_port(world.text.clone())
    .batch_sink(world.sink.clone())
    .observer(world.events.clone())
    .clock(clock);

    // Register via a wrapper so dynamic Arc<dyn Plugin> works with `builder.plugin(...)`.
    struct ArcPlugin(Arc<dyn Plugin>);
    impl Plugin for ArcPlugin {
        fn id(&self) -> &str {
            self.0.id()
        }
        fn api(&self) -> VersionRange {
            self.0.api()
        }
        fn register(&self, registrar: &mut Registrar<'_>) -> Result<(), PluginError> {
            self.0.register(registrar)
        }
    }
    for plugin in plugins {
        builder = builder.plugin(ArcPlugin(plugin));
    }
    builder.build().expect("engine builds").manual()
}

#[test]
fn sync_echo_undeclared_import_wrong_reply_mode_and_value_limits() {
    let clock = Arc::new(ManualClock::new());
    let offer = Offer::default();
    offer.set(bundle_with_modules("app", &["@test/echo"]));

    let limits = ModuleLimits {
        max_arg_bytes: 64,
        max_result_bytes: 64,
        ..ModuleLimits::default()
    };
    let echo = Arc::new(EchoFactory::new("@test/echo", limits));
    let secret = Arc::new(EchoFactory::new("@test/secret", limits));
    let plugin: Arc<dyn Plugin> = Arc::new(ModulePlugin {
        id: "@test/mod-plugin".to_owned(),
        factories: vec![echo, secret],
    });

    let log = ScriptLog::default();
    let cmds = CmdQueue::default();
    let mut engine = build_driver_engine(
        Limits::default(),
        vec![plugin],
        log.clone(),
        cmds.clone(),
        clock,
        offer,
    );
    let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");
    let mount = engine
        .handle
        .mount(MountRequest {
            surface: SurfaceId(1),
            kind: MountKind::Ui,
            bundle,
            env: env(),
            input: None,
        })
        .expect("mount");
    engine.settle();

    // has_module checks Registry availability
    cmds.push(Cmd::Has("@test/echo".to_owned()));
    cmds.push(Cmd::Has("@test/secret".to_owned()));
    cmds.push(Cmd::Has("@test/missing".to_owned()));
    // Valid sync echo
    cmds.push(Cmd::Call {
        owner: OwnerId(0),
        module: "@test/echo".to_owned(),
        op: OpId(1),
        args: Value::Str("hello".to_owned()),
        timeout_ms: None,
    });
    // Undeclared module rejected with Denied
    cmds.push(Cmd::Call {
        owner: OwnerId(0),
        module: "@test/secret".to_owned(),
        op: OpId(1),
        args: Value::Null,
        timeout_ms: None,
    });
    // Wrong reply mode (Sync returning Pending) rejected with Internal
    cmds.push(Cmd::Call {
        owner: OwnerId(0),
        module: "@test/echo".to_owned(),
        op: OpId(3),
        args: Value::Null,
        timeout_ms: None,
    });
    // Non-finite arg rejected with InvalidArgument
    cmds.push(Cmd::Call {
        owner: OwnerId(0),
        module: "@test/echo".to_owned(),
        op: OpId(1),
        args: Value::Number(f64::NAN),
        timeout_ms: None,
    });
    // Oversized arg rejected with Limit
    cmds.push(Cmd::Call {
        owner: OwnerId(0),
        module: "@test/echo".to_owned(),
        op: OpId(1),
        args: Value::Str("a".repeat(100)),
        timeout_ms: None,
    });
    // Oversized sync result rejected with Limit
    cmds.push(Cmd::Call {
        owner: OwnerId(0),
        module: "@test/echo".to_owned(),
        op: OpId(4),
        args: Value::Null,
        timeout_ms: None,
    });

    engine.handle.update_input(mount, Value::Null).expect("run");
    engine.settle();

    assert_eq!(
        *log.has_checks.lock().expect("has"),
        vec![
            ("@test/echo".to_owned(), true),
            ("@test/secret".to_owned(), true),
            ("@test/missing".to_owned(), false),
        ]
    );
    let results = log.take_sync();
    assert_eq!(results.len(), 6);
    assert_eq!(
        results[0],
        Ok(ModuleCallOutcome::Ready(Value::Str("hello".to_owned())))
    );
    assert_eq!(results[1].as_ref().unwrap_err().code, FaultCode::Denied);
    assert_eq!(results[2].as_ref().unwrap_err().code, FaultCode::Internal);
    assert_eq!(
        results[3].as_ref().unwrap_err().code,
        FaultCode::InvalidArgument
    );
    assert_eq!(results[4].as_ref().unwrap_err().code, FaultCode::Limit);
    assert_eq!(results[5].as_ref().unwrap_err().code, FaultCode::Limit);
    // Sync calls never spawn worker threads.
    assert_eq!(engine.handle.worker_stats().active_threads, 0);
}

#[test]
fn per_context_module_isolation() {
    let clock = Arc::new(ManualClock::new());
    let offer = Offer::default();
    offer.set(bundle_with_modules("app", &["@test/echo"]));

    let echo = Arc::new(EchoFactory::new("@test/echo", ModuleLimits::default()));
    let opens = echo.opens.clone();
    let plugin: Arc<dyn Plugin> = Arc::new(ModulePlugin {
        id: "@test/iso-plugin".to_owned(),
        factories: vec![echo],
    });

    let log = ScriptLog::default();
    let cmds = CmdQueue::default();
    let mut engine = build_driver_engine(
        Limits::default(),
        vec![plugin],
        log.clone(),
        cmds.clone(),
        clock,
        offer,
    );
    let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");
    let m1 = engine
        .handle
        .mount(MountRequest {
            surface: SurfaceId(1),
            kind: MountKind::Ui,
            bundle: bundle.clone(),
            env: env(),
            input: None,
        })
        .expect("m1");
    let m2 = engine
        .handle
        .mount(MountRequest {
            surface: SurfaceId(2),
            kind: MountKind::Ui,
            bundle,
            env: env(),
            input: None,
        })
        .expect("m2");
    engine.settle();

    // Call counter twice on m1 -> 1, 2
    for _ in 0..2 {
        cmds.push(Cmd::Call {
            owner: OwnerId(0),
            module: "@test/echo".to_owned(),
            op: OpId(2),
            args: Value::Null,
            timeout_ms: None,
        });
    }
    engine.handle.update_input(m1, Value::Null).expect("m1");
    engine.settle();
    let m1_res = log.take_sync();
    assert_eq!(
        m1_res,
        vec![
            Ok(ModuleCallOutcome::Ready(Value::Number(1.0))),
            Ok(ModuleCallOutcome::Ready(Value::Number(2.0))),
        ]
    );

    // Call counter once on m2 -> MUST start at 1 (separate module instance!)
    cmds.push(Cmd::Call {
        owner: OwnerId(0),
        module: "@test/echo".to_owned(),
        op: OpId(2),
        args: Value::Null,
        timeout_ms: None,
    });
    engine.handle.update_input(m2, Value::Null).expect("m2");
    engine.settle();
    let m2_res = log.take_sync();
    assert_eq!(
        m2_res,
        vec![Ok(ModuleCallOutcome::Ready(Value::Number(1.0)))]
    );
    assert_eq!(opens.load(Ordering::Acquire), 2);
}

// ---------------------------------------------------------------------------
// Test 3 & 4: Latch-held saturation, timeout accounting, cancellation & disposal
// ---------------------------------------------------------------------------

struct LatchWorkerFactory {
    spec: ModuleSpec,
    started: CounterWait,
    exited: CounterWait,
    gate: Latch,
    cancelled_seen: Arc<AtomicUsize>,
}

impl LatchWorkerFactory {
    fn new(name: &'static str, grants: Vec<String>) -> Self {
        let mut op = ModuleOpSpec::new(1, "hold", OpMode::Async).timeout_ms(500);
        for grant in grants {
            op = op.grant(grant);
        }
        Self {
            spec: ModuleSpec {
                name: name.into(),
                version: Version::new(1, 0),
                doc: String::new(),
                platforms: vec![],
                grants: vec![],
                ops: vec![op],
                limits: ModuleLimits::default(),
            },
            started: CounterWait::default(),
            exited: CounterWait::default(),
            gate: Latch::default(),
            cancelled_seen: Arc::new(AtomicUsize::new(0)),
        }
    }
}

struct LatchWorkerModule {
    started: CounterWait,
    exited: CounterWait,
    gate: Latch,
    cancelled_seen: Arc<AtomicUsize>,
}

impl Module for LatchWorkerModule {
    fn call(&mut self, _cx: &mut Call<'_>, _op: OpId, args: Value) -> Result<Reply, ModuleFault> {
        let started = self.started.clone();
        let exited = self.exited.clone();
        let gate = self.gate.clone();
        let cancelled_seen = self.cancelled_seen.clone();
        Ok(Reply::Pending(PendingWork::worker(move |cancel| {
            started.inc();
            gate.wait();
            if cancel.is_cancelled() {
                cancelled_seen.fetch_add(1, Ordering::AcqRel);
            }
            exited.inc();
            Ok(args)
        })))
    }
}

impl ModuleFactory for LatchWorkerFactory {
    fn spec(&self) -> &ModuleSpec {
        &self.spec
    }

    fn open(&self, _scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(LatchWorkerModule {
            started: self.started.clone(),
            exited: self.exited.clone(),
            gate: self.gate.clone(),
            cancelled_seen: self.cancelled_seen.clone(),
        }))
    }
}

#[test]
fn latch_held_saturation_two_per_plugin_four_across_pool_while_ui_progresses() {
    let clock = Arc::new(ManualClock::new());
    let offer = Offer::default();
    offer.set(bundle_with_modules(
        "app",
        &["@test/a", "@test/b", "@test/c"],
    ));

    let mod_a = Arc::new(LatchWorkerFactory::new("@test/a", vec![]));
    let mod_b = Arc::new(LatchWorkerFactory::new("@test/b", vec![]));
    let mod_c = Arc::new(LatchWorkerFactory::new("@test/c", vec![]));
    let plugins = [mod_a.clone(), mod_b.clone(), mod_c.clone()]
        .into_iter()
        .map(|factory| {
            Arc::new(ModulePlugin {
                id: factory.spec.name.to_string(),
                factories: vec![factory],
            }) as Arc<dyn Plugin>
        })
        .collect();

    let log = ScriptLog::default();
    let cmds = CmdQueue::default();
    let mut engine = build_driver_engine(
        Limits::default(),
        plugins,
        log.clone(),
        cmds.clone(),
        clock,
        offer,
    );
    let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");
    let m1 = engine
        .handle
        .mount(MountRequest {
            surface: SurfaceId(1),
            kind: MountKind::Ui,
            bundle: bundle.clone(),
            env: env(),
            input: None,
        })
        .expect("m1");
    let m2 = engine
        .handle
        .mount(MountRequest {
            surface: SurfaceId(2),
            kind: MountKind::Ui,
            bundle,
            env: env(),
            input: None,
        })
        .expect("m2");
    engine.settle();

    // Flood plugin A: 2 succeed, 3rd refused with Limit.
    for i in 0..3 {
        cmds.push(Cmd::Call {
            owner: OwnerId(0),
            module: "@test/a".to_owned(),
            op: OpId(1),
            args: Value::Str(format!("a-{i}")),
            timeout_ms: Some(1_000),
        });
    }
    engine.handle.update_input(m1, Value::Null).expect("m1");
    engine.settle();
    let a_res = log.take_sync();
    assert!(matches!(a_res[0], Ok(ModuleCallOutcome::Pending(_))));
    assert!(matches!(a_res[1], Ok(ModuleCallOutcome::Pending(_))));
    assert_eq!(a_res[2].as_ref().unwrap_err().code, FaultCode::Limit);
    mod_a.started.wait_at_least(2);
    assert_eq!(engine.handle.plugin_worker_used("@test/a"), 2);

    // Plugin B still gets its 2 slots, bringing total pool to 4/4.
    for i in 0..2 {
        cmds.push(Cmd::Call {
            owner: OwnerId(0),
            module: "@test/b".to_owned(),
            op: OpId(1),
            args: Value::Str(format!("b-{i}")),
            timeout_ms: Some(1_000),
        });
    }
    // Plugin C is refused because the global 4-worker pool is full!
    cmds.push(Cmd::Call {
        owner: OwnerId(0),
        module: "@test/c".to_owned(),
        op: OpId(1),
        args: Value::Str("c-0".to_owned()),
        timeout_ms: Some(1_000),
    });
    engine.handle.update_input(m1, Value::Null).expect("m1");
    engine.settle();
    let bc_res = log.take_sync();
    assert!(matches!(bc_res[0], Ok(ModuleCallOutcome::Pending(_))));
    assert!(matches!(bc_res[1], Ok(ModuleCallOutcome::Pending(_))));
    assert_eq!(bc_res[2].as_ref().unwrap_err().code, FaultCode::Limit);
    mod_b.started.wait_at_least(2);

    let stats = engine.handle.worker_stats();
    assert_eq!(stats.worker_slots.used, 4);
    assert_eq!(stats.active_jobs, 4);
    assert_eq!(engine.handle.plugin_worker_used("@test/c"), 0);

    // While all 4 worker threads are blocked, disposing m2 and UI interactions still progress!
    engine.handle.dispose(m2).expect("dispose m2");
    engine.settle();
    assert_eq!(engine.handle.usage().ui_contexts.used, 1);

    // Release all latches and drain completions.
    mod_a.gate.release();
    mod_b.gate.release();
    mod_a.exited.wait_at_least(2);
    mod_b.exited.wait_at_least(2);
    // Spin settle until all 4 worker completions arrive (deterministic wait on completions).
    let mut delivered = Vec::new();
    while delivered.len() < 4 {
        engine.settle();
        delivered.extend(log.take_outcomes());
        if delivered.len() < 4 {
            std::thread::yield_now();
        }
    }
    assert_eq!(delivered.len(), 4);
    assert!(delivered.iter().all(|(_, _, r)| r.is_ok()));

    // Accounting must return to exact zero.
    engine.handle.dispose(m1).expect("dispose m1");
    engine.handle.stop();
    engine.settle();
    let after = after_worker_exit(&engine.handle);
    assert_eq!(after.active_jobs, 0);
    assert_eq!(after.worker_slots.used, 0);
    assert_eq!(after.pending_bytes.used, 0);
    assert_eq!(engine.handle.plugin_worker_used("@test/a"), 0);
    assert_eq!(engine.handle.plugin_worker_used("@test/b"), 0);
}

// Stop no longer joins workers. Bound the test wait independently of the manual engine clock.
fn after_worker_exit(handle: &EngineHandle) -> WorkerStats {
    let clock = SystemClock::new();
    while handle.worker_stats().active_threads > 0 {
        assert!(clock.monotonic_ms() < 5_000, "workers did not exit");
        std::thread::yield_now();
    }
    handle.worker_stats()
}

#[test]
fn stop_returns_while_a_blocked_worker_keeps_its_execution_charges() {
    let slow = Arc::new(LatchWorkerFactory::new("@test/slow", vec![]));
    let (mut engine, log) = start_one_call("@test/slow", slow.clone(), OpId(1));
    slow.started.wait_at_least(1);

    // Release the latch even on regression, so a blocking shutdown fails instead of hanging.
    let (stopped, wait) = std::sync::mpsc::channel();
    let gate = slow.gate.clone();
    let fallback = std::thread::spawn(move || {
        let result = wait.recv_timeout(std::time::Duration::from_secs(5));
        gate.release();
        result
    });
    engine.handle.stop();
    assert_eq!(engine.turn(), Next::Stopped);
    let during = engine.handle.worker_stats();
    let plugin_used = engine.handle.plugin_worker_used("@test/slow");
    let _ = stopped.send(());
    fallback
        .join()
        .expect("release latch")
        .expect("stop blocked");
    assert_eq!(during.active_jobs, 1);
    assert_eq!(during.worker_slots.used, 1);
    assert!(during.pending_bytes.used > 0);
    assert_eq!(plugin_used, 1);

    let after = after_worker_exit(&engine.handle);
    assert_eq!(after.active_jobs, 0);
    assert_eq!(after.worker_slots.used, 0);
    assert_eq!(after.pending_bytes.used, 0);
    assert_eq!(engine.handle.plugin_worker_used("@test/slow"), 0);
    assert_eq!(slow.cancelled_seen.load(Ordering::Acquire), 1);
    assert!(log.take_outcomes().is_empty());
}

fn start_one_call(name: &str, factory: Arc<dyn ModuleFactory>, op: OpId) -> (Manual, ScriptLog) {
    let offer = Offer::default();
    let op_grants: Vec<String> = factory
        .spec()
        .op(op)
        .map(|spec| spec.grants.clone())
        .unwrap_or_default();
    offer.set(pack_with("app", |manifest| {
        manifest
            .modules
            .insert(name.to_owned(), "1.0..2.0".parse().expect("valid range"));
        manifest.grants.extend(op_grants.clone());
    }));
    let log = ScriptLog::default();
    let cmds = CmdQueue::default();
    let mut engine = build_driver_engine(
        Limits::default(),
        vec![Arc::new(ModulePlugin {
            id: name.into(),
            factories: vec![factory],
        })],
        log.clone(),
        cmds.clone(),
        Arc::new(ManualClock::new()),
        offer,
    );
    let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");
    let grants: GrantSet = op_grants.into_iter().collect();
    let mount = engine
        .handle
        .mount_with_grants(
            MountRequest {
                surface: SurfaceId(1),
                kind: MountKind::Ui,
                bundle,
                env: env(),
                input: None,
            },
            grants,
        )
        .expect("mount");
    engine.settle();
    cmds.push(Cmd::Call {
        owner: OwnerId(0),
        module: name.into(),
        op,
        args: Value::Str("payload".into()),
        timeout_ms: None,
    });
    engine
        .handle
        .update_input(mount, Value::Null)
        .expect("call");
    engine.turn();
    assert!(matches!(
        log.take_sync().as_slice(),
        [Ok(ModuleCallOutcome::Pending(_))]
    ));
    (engine, log)
}

#[test]
fn caller_timeout_keeps_slot_charged_until_exit_and_drops_late_reply() {
    let clock = Arc::new(ManualClock::new());
    let offer = Offer::default();
    offer.set(bundle_with_modules("app", &["@test/slow"]));

    let slow = Arc::new(LatchWorkerFactory::new("@test/slow", vec![]));
    let plugin: Arc<dyn Plugin> = Arc::new(ModulePlugin {
        id: "@test/slow-plugin".to_owned(),
        factories: vec![slow.clone()],
    });

    let log = ScriptLog::default();
    let cmds = CmdQueue::default();
    let mut engine = build_driver_engine(
        Limits::default(),
        vec![plugin],
        log.clone(),
        cmds.clone(),
        clock.clone(),
        offer,
    );
    let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");
    let mount = engine
        .handle
        .mount(MountRequest {
            surface: SurfaceId(1),
            kind: MountKind::Ui,
            bundle,
            env: env(),
            input: None,
        })
        .expect("mount");
    engine.settle();

    cmds.push(Cmd::Call {
        owner: OwnerId(0),
        module: "@test/slow".to_owned(),
        op: OpId(1),
        args: Value::Str("late-payload".to_owned()),
        timeout_ms: Some(100),
    });
    engine.handle.update_input(mount, Value::Null).expect("run");
    assert_eq!(engine.settle(), Next::Until(100));
    slow.started.wait_at_least(1);

    // Advance manual clock to deadline while job is STILL blocked on latch.
    clock.advance(100);
    assert_eq!(engine.settle(), Next::Idle);
    let outcomes = log.take_outcomes();
    assert_eq!(outcomes.len(), 1);
    assert_eq!(
        outcomes[0].2.as_ref().unwrap_err().code,
        FaultCode::Deadline
    );

    // Execution slot MUST remain charged until the job actually exits!
    let during = engine.handle.worker_stats();
    assert_eq!(during.active_jobs, 1);
    assert_eq!(during.worker_slots.used, 1);
    assert_eq!(engine.handle.plugin_worker_used("@test/slow-plugin"), 1);

    // Release latch: job sees cancellation, produces a late result and exits.
    slow.gate.release();
    slow.exited.wait_at_least(1);
    // Wait until ExitGuard drops after `exited.inc()`.
    while engine.handle.worker_stats().active_jobs > 0 {
        std::thread::yield_now();
    }
    engine.settle();

    // Late reply MUST be dropped silently; caller receives nothing else.
    assert!(log.take_outcomes().is_empty());
    assert_eq!(slow.cancelled_seen.load(Ordering::Acquire), 1);

    // All accounting returns to zero!
    let after = engine.handle.worker_stats();
    assert_eq!(after.active_jobs, 0);
    assert_eq!(after.worker_slots.used, 0);
    assert_eq!(after.pending_bytes.used, 0);
    assert_eq!(engine.handle.plugin_worker_used("@test/slow-plugin"), 0);
}

// ---------------------------------------------------------------------------
// Test 5: Worker panic retirement & surviving plugin
// ---------------------------------------------------------------------------

struct PanickingFactory {
    spec: ModuleSpec,
}

impl PanickingFactory {
    fn new(name: &'static str) -> Self {
        Self {
            spec: ModuleSpec {
                name: name.into(),
                version: Version::new(1, 0),
                doc: String::new(),
                platforms: vec![],
                grants: vec![],
                ops: vec![ModuleOpSpec::new(1, "boom", OpMode::Async)],
                limits: ModuleLimits::default(),
            },
        }
    }
}

struct PanickingModule;

impl Module for PanickingModule {
    fn call(&mut self, _cx: &mut Call<'_>, _op: OpId, _args: Value) -> Result<Reply, ModuleFault> {
        Ok(Reply::Pending(PendingWork::worker(|_| {
            panic!("PRIVATE_SECRET_DO_NOT_LEAK");
        })))
    }
}

impl ModuleFactory for PanickingFactory {
    fn spec(&self) -> &ModuleSpec {
        &self.spec
    }

    fn open(&self, _scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(PanickingModule))
    }
}

struct FastWorkerFactory {
    spec: ModuleSpec,
}

impl FastWorkerFactory {
    fn new(name: &'static str) -> Self {
        Self {
            spec: ModuleSpec {
                name: name.into(),
                version: Version::new(1, 0),
                doc: String::new(),
                platforms: vec![],
                grants: vec![],
                ops: vec![ModuleOpSpec::new(1, "ok", OpMode::Async)],
                limits: ModuleLimits::default(),
            },
        }
    }
}

struct FastWorkerModule;

impl Module for FastWorkerModule {
    fn call(&mut self, _cx: &mut Call<'_>, _op: OpId, args: Value) -> Result<Reply, ModuleFault> {
        Ok(Reply::Pending(PendingWork::worker(move |_| Ok(args))))
    }
}

impl ModuleFactory for FastWorkerFactory {
    fn spec(&self) -> &ModuleSpec {
        &self.spec
    }

    fn open(&self, _scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(FastWorkerModule))
    }
}

#[test]
fn worker_panic_retirement_contains_failure_and_surviving_plugin_continues() {
    let clock = Arc::new(ManualClock::new());
    let offer = Offer::default();
    offer.set(bundle_with_modules(
        "app",
        &["@test/boom", "@test/sibling", "@test/healthy"],
    ));

    let sdk_obs = Arc::new(RecordingSdkObserver::default());
    let plugins: Vec<Arc<dyn Plugin>> = vec![
        Arc::new(SdkObserverPlugin(sdk_obs.clone())),
        Arc::new(ModulePlugin {
            id: "@test/panic-suite".to_owned(),
            factories: vec![
                Arc::new(PanickingFactory::new("@test/boom")),
                Arc::new(FastWorkerFactory::new("@test/sibling")),
            ],
        }),
        Arc::new(ModulePlugin {
            id: "@test/survivor".to_owned(),
            factories: vec![Arc::new(FastWorkerFactory::new("@test/healthy"))],
        }),
    ];

    let log = ScriptLog::default();
    let cmds = CmdQueue::default();
    let mut engine = build_driver_engine(
        Limits::default(),
        plugins,
        log.clone(),
        cmds.clone(),
        clock,
        offer,
    );
    let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");
    let mount = engine
        .handle
        .mount(MountRequest {
            surface: SurfaceId(1),
            kind: MountKind::Ui,
            bundle,
            env: env(),
            input: None,
        })
        .expect("mount");
    engine.settle();

    // Trigger worker panic.
    cmds.push(Cmd::Call {
        owner: OwnerId(0),
        module: "@test/boom".to_owned(),
        op: OpId(1),
        args: Value::Null,
        timeout_ms: Some(1_000),
    });
    engine.handle.update_input(mount, Value::Null).expect("run");
    engine.settle();

    let mut outcomes = Vec::new();
    while outcomes.is_empty() {
        engine.settle();
        outcomes = log.take_outcomes();
        if outcomes.is_empty() {
            std::thread::yield_now();
        }
    }
    let fault = outcomes[0].2.as_ref().unwrap_err();
    assert_eq!(fault.code, FaultCode::Internal);
    assert_eq!(fault.phase, Phase::Task);
    assert!(!fault.safe_message().contains("PRIVATE_SECRET"));

    // Panicking plugin is retired; subsequent call fails with Unavailable.
    let stats = engine.handle.worker_stats();
    assert_eq!(stats.panicked_workers, 1);
    assert_eq!(stats.retired_plugins, 1);

    cmds.push(Cmd::Call {
        owner: OwnerId(0),
        module: "@test/sibling".to_owned(),
        op: OpId(1),
        args: Value::Null,
        timeout_ms: Some(1_000),
    });
    // Meanwhile surviving healthy plugin still executes cleanly on a fresh worker thread!
    cmds.push(Cmd::Call {
        owner: OwnerId(0),
        module: "@test/healthy".to_owned(),
        op: OpId(1),
        args: Value::Str("still-alive".to_owned()),
        timeout_ms: Some(1_000),
    });
    engine.handle.update_input(mount, Value::Null).expect("run");
    engine.settle();
    let sync = log.take_sync();
    assert_eq!(sync[1].as_ref().unwrap_err().code, FaultCode::Unavailable);
    assert!(matches!(sync[2], Ok(ModuleCallOutcome::Pending(_))));

    let mut healthy_out = Vec::new();
    while healthy_out.is_empty() {
        engine.settle();
        healthy_out = log.take_outcomes();
        if healthy_out.is_empty() {
            std::thread::yield_now();
        }
    }
    assert_eq!(healthy_out[0].2, Ok(Value::Str("still-alive".to_owned())));

    // Observer received safe faults only.
    let faults = sdk_obs.faults.lock().expect("faults");
    assert!(faults.iter().any(|f| f.code == FaultCode::Internal));
    for f in faults.iter() {
        assert!(!f.safe_message().contains("PRIVATE_SECRET"));
    }

    engine.handle.stop();
    engine.settle();
    assert_eq!(after_worker_exit(&engine.handle).active_jobs, 0);
}

// ---------------------------------------------------------------------------
// Test 6: Deferred client replay (refuse, inline, drop responder, race timeout, stop mid-call)
// ---------------------------------------------------------------------------

struct CapturedDeferred {
    responder: Option<Responder>,
    exit_guard: Option<ExitGuard>,
    cancel: CancelFlag,
}

struct DeferredFactory {
    spec: ModuleSpec,
    captured: Arc<Mutex<Vec<CapturedDeferred>>>,
    session_changes: Arc<Mutex<Vec<SessionGen>>>,
}

impl DeferredFactory {
    fn new(name: &'static str, grants: Vec<String>) -> Self {
        let op = |id, op_name| {
            let mut spec = ModuleOpSpec::new(id, op_name, OpMode::Async).timeout_ms(500);
            for grant in &grants {
                spec = spec.grant(grant.clone());
            }
            spec
        };
        Self {
            spec: ModuleSpec {
                name: name.into(),
                version: Version::new(1, 0),
                doc: String::new(),
                platforms: vec![],
                grants: vec![],
                ops: vec![
                    op(1, "refuse"),
                    op(2, "inline"),
                    op(3, "drop_responder"),
                    op(4, "capture"),
                ],
                limits: ModuleLimits::default(),
            },
            captured: Arc::default(),
            session_changes: Arc::default(),
        }
    }
}

struct DeferredModule {
    captured: Arc<Mutex<Vec<CapturedDeferred>>>,
    session_changes: Arc<Mutex<Vec<SessionGen>>>,
}

impl Module for DeferredModule {
    fn call(&mut self, _cx: &mut Call<'_>, op: OpId, args: Value) -> Result<Reply, ModuleFault> {
        let captured = self.captured.clone();
        match op.0 {
            1 => Ok(Reply::Pending(PendingWork::deferred(
                move |responder, _exit_guard, _cancel| {
                    // Even a buggy inline deliver before returning Err must NEVER deliver!
                    let _ = responder.deliver_ok(Value::Str("ghost".to_owned()));
                    Err(ModuleFault::unavailable("service refused"))
                },
            ))),
            2 => Ok(Reply::Pending(PendingWork::deferred(
                move |responder, exit_guard, _cancel| {
                    responder
                        .deliver_ok(args)
                        .expect("inline delivery accepted in staging");
                    drop(exit_guard);
                    Ok(())
                },
            ))),
            3 => Ok(Reply::Pending(PendingWork::deferred(
                move |responder, exit_guard, cancel| {
                    drop(responder);
                    captured.lock().expect("cap").push(CapturedDeferred {
                        responder: None,
                        exit_guard: Some(exit_guard),
                        cancel,
                    });
                    Ok(())
                },
            ))),
            4 => Ok(Reply::Pending(PendingWork::deferred(
                move |responder, exit_guard, cancel| {
                    captured.lock().expect("cap").push(CapturedDeferred {
                        responder: Some(responder),
                        exit_guard: Some(exit_guard),
                        cancel,
                    });
                    Ok(())
                },
            ))),
            _ => Err(ModuleFault::invalid_argument("unknown op")),
        }
    }

    fn on_session_change(&mut self, session: SessionGen) {
        self.session_changes.lock().expect("sess").push(session);
    }
}

impl ModuleFactory for DeferredFactory {
    fn spec(&self) -> &ModuleSpec {
        &self.spec
    }

    fn open(&self, _scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(DeferredModule {
            captured: self.captured.clone(),
            session_changes: self.session_changes.clone(),
        }))
    }
}

#[test]
fn deferred_client_refuse_inline_drop_responder_timeout_race_and_stop_mid_call() {
    let clock = Arc::new(ManualClock::new());
    let offer = Offer::default();
    offer.set(bundle_with_modules("app", &["@test/deferred"]));

    let deferred = Arc::new(DeferredFactory::new("@test/deferred", vec![]));
    let plugin: Arc<dyn Plugin> = Arc::new(ModulePlugin {
        id: "@test/def-plugin".to_owned(),
        factories: vec![deferred.clone()],
    });

    let log = ScriptLog::default();
    let cmds = CmdQueue::default();
    let mut engine = build_driver_engine(
        Limits::default(),
        vec![plugin],
        log.clone(),
        cmds.clone(),
        clock.clone(),
        offer,
    );
    let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");
    let mount = engine
        .handle
        .mount(MountRequest {
            surface: SurfaceId(1),
            kind: MountKind::Ui,
            bundle,
            env: env(),
            input: None,
        })
        .expect("mount");
    engine.settle();

    // 1. Refuse submission: returns Err immediately, releases all reservations, never delivers.
    cmds.push(Cmd::Call {
        owner: OwnerId(0),
        module: "@test/deferred".to_owned(),
        op: OpId(1),
        args: Value::Null,
        timeout_ms: Some(100),
    });
    engine.handle.update_input(mount, Value::Null).expect("run");
    engine.settle();
    assert_eq!(
        log.take_sync()[0].as_ref().unwrap_err().code,
        FaultCode::Unavailable
    );
    assert!(log.take_outcomes().is_empty());
    let stats = engine.handle.worker_stats();
    assert_eq!(stats.active_deferred, 0);
    assert_eq!(stats.pending_bytes.used, 0);
    assert_eq!(stats.active_threads, 0);
    assert_eq!(engine.handle.plugin_worker_used("@test/def-plugin"), 0);

    // 2. Inline completion: returns Pending synchronously, NEVER re-enters VM, delivered next turn!
    cmds.push(Cmd::Call {
        owner: OwnerId(0),
        module: "@test/deferred".to_owned(),
        op: OpId(2),
        args: Value::Str("inline-ok".to_owned()),
        timeout_ms: Some(100),
    });
    engine.handle.update_input(mount, Value::Null).expect("run");
    // Run ONE turn: call returns Pending, completion queued for NEXT turn.
    assert_eq!(engine.turn(), Next::Ready);
    assert!(matches!(
        log.take_sync()[0],
        Ok(ModuleCallOutcome::Pending(_))
    ));
    assert!(log.take_outcomes().is_empty(), "must wait for next turn");
    assert!(!log.reentered.load(Ordering::Acquire));
    // Next turn delivers it!
    engine.settle();
    let outcomes = log.take_outcomes();
    assert_eq!(outcomes.len(), 1);
    assert_eq!(outcomes[0].2, Ok(Value::Str("inline-ok".to_owned())));
    assert_eq!(engine.handle.worker_stats().active_threads, 0);

    // 3. Dropped responder without delivery: caller gets Unavailable once, slot stays held until ExitGuard drops.
    cmds.push(Cmd::Call {
        owner: OwnerId(0),
        module: "@test/deferred".to_owned(),
        op: OpId(3),
        args: Value::Null,
        timeout_ms: Some(100),
    });
    engine.handle.update_input(mount, Value::Null).expect("run");
    engine.settle();
    let _ = log.take_sync();
    let outcomes = log.take_outcomes();
    assert_eq!(outcomes.len(), 1);
    assert_eq!(
        outcomes[0].2.as_ref().unwrap_err().code,
        FaultCode::Unavailable
    );
    assert_eq!(engine.handle.worker_stats().active_deferred, 1);
    assert_eq!(engine.handle.plugin_worker_used("@test/def-plugin"), 1);
    // Drop ExitGuard -> slot released!
    deferred.captured.lock().expect("cap").clear();
    assert_eq!(engine.handle.worker_stats().active_deferred, 0);
    assert_eq!(engine.handle.plugin_worker_used("@test/def-plugin"), 0);

    // 4a. Race timeout vs late success (timeout wins).
    cmds.push(Cmd::Call {
        owner: OwnerId(0),
        module: "@test/deferred".to_owned(),
        op: OpId(4),
        args: Value::Null,
        timeout_ms: Some(50),
    });
    engine.handle.update_input(mount, Value::Null).expect("run");
    engine.settle();
    let _ = log.take_sync();
    assert!(engine.handle.worker_stats().pending_bytes.used > 0);

    clock.advance(50);
    engine.settle();
    let outcomes = log.take_outcomes();
    assert_eq!(outcomes.len(), 1);
    assert_eq!(
        outcomes[0].2.as_ref().unwrap_err().code,
        FaultCode::Deadline
    );
    // Still holds plugin slot until ExitGuard drops.
    assert_eq!(engine.handle.plugin_worker_used("@test/def-plugin"), 1);
    {
        let mut cap = deferred.captured.lock().expect("cap");
        let item = cap.pop().expect("captured");
        assert!(item.cancel.is_cancelled());
        assert_eq!(
            item.responder
                .expect("responder")
                .deliver_ok(Value::Str("too-late".to_owned())),
            Err(DeliveryClosed)
        );
        drop(item.exit_guard);
    }
    engine.settle();
    assert!(log.take_outcomes().is_empty());
    assert_eq!(engine.handle.plugin_worker_used("@test/def-plugin"), 0);
    assert_eq!(engine.handle.worker_stats().pending_bytes.used, 0);

    // 4b. Race timeout vs success (success delivered just before engine turn sees timeout).
    cmds.push(Cmd::Call {
        owner: OwnerId(0),
        module: "@test/deferred".to_owned(),
        op: OpId(4),
        args: Value::Null,
        timeout_ms: Some(50),
    });
    engine.handle.update_input(mount, Value::Null).expect("run");
    engine.settle();
    let _ = log.take_sync();
    // Deliver success AND advance clock past deadline before next turn: exactly ONE outcome!
    {
        let mut cap = deferred.captured.lock().expect("cap");
        let item = cap.pop().expect("captured");
        assert_eq!(
            item.responder
                .expect("responder")
                .deliver_ok(Value::Str("won-race".to_owned())),
            Ok(())
        );
        drop(item.exit_guard);
    }
    clock.advance(100);
    engine.settle();
    let outcomes = log.take_outcomes();
    assert_eq!(outcomes.len(), 1);
    assert_eq!(outcomes[0].2, Ok(Value::Str("won-race".to_owned())));

    // 5. Stop service mid-call: responder delivers Unavailable, drops guard.
    cmds.push(Cmd::Call {
        owner: OwnerId(0),
        module: "@test/deferred".to_owned(),
        op: OpId(4),
        args: Value::Null,
        timeout_ms: Some(500),
    });
    engine.handle.update_input(mount, Value::Null).expect("run");
    engine.settle();
    let _ = log.take_sync();
    {
        let mut cap = deferred.captured.lock().expect("cap");
        let item = cap.pop().expect("captured");
        assert_eq!(
            item.responder
                .expect("responder")
                .deliver_err(ModuleFault::unavailable("service stopped")),
            Ok(())
        );
        drop(item.exit_guard);
    }
    engine.settle();
    let outcomes = log.take_outcomes();
    assert_eq!(outcomes.len(), 1);
    assert_eq!(
        outcomes[0].2.as_ref().unwrap_err().code,
        FaultCode::Unavailable
    );

    // Never spawned a single worker thread for deferred work!
    let final_stats = engine.handle.worker_stats();
    assert_eq!(final_stats.active_threads, 0);
    assert_eq!(final_stats.worker_slots.peak, 0);
    assert_eq!(final_stats.active_deferred, 0);
    assert_eq!(final_stats.pending_bytes.used, 0);
}

// ---------------------------------------------------------------------------
// Test 7: Shared session across two mounts + independent search worker
// ---------------------------------------------------------------------------

#[test]
fn session_change_replaces_a_queued_result_with_one_cancellation() {
    let chat = Arc::new(DeferredFactory::new("@test/chat", vec!["session".into()]));
    let (mut engine, log) = start_one_call("@test/chat", chat, OpId(2));
    assert!(log.take_outcomes().is_empty());
    assert!(engine.handle.worker_stats().pending_bytes.used > 0);
    engine
        .handle
        .replace_session(SessionGen(1))
        .expect("session");
    assert_eq!(engine.settle(), Next::Idle);
    let outcomes = log.take_outcomes();
    assert_eq!(outcomes.len(), 1);
    assert_eq!(
        outcomes[0].2.as_ref().unwrap_err().code,
        FaultCode::Cancelled
    );
    assert_eq!(engine.handle.worker_stats().pending_bytes.used, 0);
}

#[test]
fn shared_session_across_two_mounts_preserves_independent_search_worker() {
    let clock = Arc::new(ManualClock::new());
    let offer = Offer::default();
    offer.set(pack_with("app", |manifest| {
        manifest
            .modules
            .insert("@test/chat".to_owned(), "1.0..2.0".parse().expect("range"));
        manifest.modules.insert(
            "@test/search".to_owned(),
            "1.0..2.0".parse().expect("range"),
        );
        manifest.grants.push("session".to_owned());
    }));

    // Session-scoped chat module (declares grant("session")) + independent search worker (no grants).
    let chat = Arc::new(DeferredFactory::new(
        "@test/chat",
        vec!["session".to_owned()],
    ));
    let search = Arc::new(LatchWorkerFactory::new("@test/search", vec![]));
    let sdk_obs = Arc::new(RecordingSdkObserver::default());
    let plugins: Vec<Arc<dyn Plugin>> = vec![
        Arc::new(SdkObserverPlugin(sdk_obs.clone())),
        Arc::new(ModulePlugin {
            id: "@test/session-suite".to_owned(),
            factories: vec![chat.clone()],
        }),
        Arc::new(ModulePlugin {
            id: "@test/search-plugin".to_owned(),
            factories: vec![search.clone()],
        }),
    ];

    let log = ScriptLog::default();
    let cmds = CmdQueue::default();
    let mut engine = build_driver_engine(
        Limits::default(),
        plugins,
        log.clone(),
        cmds.clone(),
        clock,
        offer,
    );
    let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");
    let session_grants: GrantSet = ["session"].into_iter().collect();
    let m1 = engine
        .handle
        .mount_with_grants(
            MountRequest {
                surface: SurfaceId(1),
                kind: MountKind::Ui,
                bundle: bundle.clone(),
                env: env(),
                input: None,
            },
            session_grants.clone(),
        )
        .expect("m1");
    let m2 = engine
        .handle
        .mount_with_grants(
            MountRequest {
                surface: SurfaceId(2),
                kind: MountKind::Ui,
                bundle,
                env: env(),
                input: None,
            },
            session_grants,
        )
        .expect("m2");
    engine.settle();

    // Start session-scoped chat send + independent search worker on m1.
    cmds.push(Cmd::Call {
        owner: OwnerId(0),
        module: "@test/chat".to_owned(),
        op: OpId(4),
        args: Value::Str("msg-1".to_owned()),
        timeout_ms: Some(1_000),
    });
    cmds.push(Cmd::Call {
        owner: OwnerId(0),
        module: "@test/search".to_owned(),
        op: OpId(1),
        args: Value::Str("search-hit".to_owned()),
        timeout_ms: Some(1_000),
    });
    engine.handle.update_input(m1, Value::Null).expect("m1");
    engine.settle();
    let _ = log.take_sync();

    // Start session-scoped chat send on m2.
    cmds.push(Cmd::Call {
        owner: OwnerId(0),
        module: "@test/chat".to_owned(),
        op: OpId(4),
        args: Value::Str("msg-2".to_owned()),
        timeout_ms: Some(1_000),
    });
    engine.handle.update_input(m2, Value::Null).expect("m2");
    engine.settle();
    let _ = log.take_sync();

    search.started.wait_at_least(1);

    // Dispose m2 (simulating closing one mount).
    engine.handle.dispose(m2).expect("dispose m2");
    engine.settle();
    assert!(log.take_outcomes().is_empty());

    // Replace session before late replies arrive!
    assert_eq!(
        engine.handle.replace_session(SessionGen(0)),
        Err(Refused::Retired)
    );
    engine
        .handle
        .replace_session(SessionGen(1))
        .expect("replace session");
    assert_eq!(engine.handle.session(), SessionGen(1));
    engine.settle();

    // m1's session-scoped chat task received Cancelled once; module received on_session_change.
    let outcomes = log.take_outcomes();
    assert_eq!(outcomes.len(), 1);
    assert_eq!(
        outcomes[0].2.as_ref().unwrap_err().code,
        FaultCode::Cancelled
    );
    assert_eq!(
        *chat.session_changes.lock().expect("sess"),
        vec![SessionGen(1)]
    );
    assert!(
        sdk_obs
            .lifecycle
            .lock()
            .expect("lc")
            .contains(&LifecycleEvent::SessionChanged {
                session: SessionGen(1)
            })
    );

    // Late replies from old session are rejected with DeliveryClosed and never delivered.
    for item in chat.captured.lock().expect("cap").drain(..) {
        assert!(item.cancel.is_cancelled());
        assert_eq!(
            item.responder
                .expect("resp")
                .deliver_ok(Value::Str("stale-reply".to_owned())),
            Err(DeliveryClosed)
        );
        drop(item.exit_guard);
    }

    // Independent search worker on m1 was NOT cancelled and finishes cleanly!
    search.gate.release();
    search.exited.wait_at_least(1);
    let mut search_outcomes = Vec::new();
    while search_outcomes.is_empty() {
        engine.settle();
        search_outcomes = log.take_outcomes();
        if search_outcomes.is_empty() {
            std::thread::yield_now();
        }
    }
    assert_eq!(search_outcomes.len(), 1);
    assert_eq!(
        search_outcomes[0].2,
        Ok(Value::Str("search-hit".to_owned()))
    );
    assert_eq!(search.cancelled_seen.load(Ordering::Acquire), 0);

    // Cleanup & accounting check.
    engine.handle.dispose(m1).expect("dispose m1");
    engine.handle.stop();
    engine.settle();
    let stats = after_worker_exit(&engine.handle);
    assert_eq!(stats.active_jobs, 0);
    assert_eq!(stats.active_deferred, 0);
    assert_eq!(stats.pending_bytes.used, 0);
    assert_eq!(stats.worker_slots.used, 0);
}

#[test]
fn owner_release_and_explicit_cancel_retire_tasks_cleanly() {
    let clock = Arc::new(ManualClock::new());
    let offer = Offer::default();
    offer.set(bundle_with_modules("app", &["@test/deferred"]));

    let deferred = Arc::new(DeferredFactory::new("@test/deferred", vec![]));
    let plugin: Arc<dyn Plugin> = Arc::new(ModulePlugin {
        id: "@test/owner-plugin".to_owned(),
        factories: vec![deferred.clone()],
    });

    let log = ScriptLog::default();
    let cmds = CmdQueue::default();
    let mut engine = build_driver_engine(
        Limits::default(),
        vec![plugin],
        log.clone(),
        cmds.clone(),
        clock,
        offer,
    );
    let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");
    let mount = engine
        .handle
        .mount(MountRequest {
            surface: SurfaceId(1),
            kind: MountKind::Ui,
            bundle,
            env: env(),
            input: None,
        })
        .expect("mount");
    engine.settle();

    // Open parent -> child owner hierarchy.
    let parent_out = Arc::new(Mutex::new(None));
    cmds.push(Cmd::OpenOwner {
        parent: OwnerId(0),
        out: parent_out.clone(),
    });
    engine.handle.update_input(mount, Value::Null).expect("run");
    engine.settle();
    let parent = parent_out.lock().expect("p").expect("parent");

    let child_out = Arc::new(Mutex::new(None));
    cmds.push(Cmd::OpenOwner {
        parent,
        out: child_out.clone(),
    });
    engine.handle.update_input(mount, Value::Null).expect("run");
    engine.settle();
    let child = child_out.lock().expect("c").expect("child");

    // Start task on child owner and another on root owner.
    cmds.push(Cmd::Call {
        owner: child,
        module: "@test/deferred".to_owned(),
        op: OpId(4),
        args: Value::Str("child-task".to_owned()),
        timeout_ms: Some(500),
    });
    cmds.push(Cmd::Call {
        owner: OwnerId(0),
        module: "@test/deferred".to_owned(),
        op: OpId(4),
        args: Value::Str("root-task".to_owned()),
        timeout_ms: Some(500),
    });
    engine.handle.update_input(mount, Value::Null).expect("run");
    engine.settle();
    let sync = log.take_sync();
    let Ok(ModuleCallOutcome::Pending(root_task)) = sync[1] else {
        panic!("expected pending root task");
    };

    // Release parent owner: must cancel child's task silently without delivering to dead owner!
    cmds.push(Cmd::ReleaseOwner(parent));
    // Explicitly cancel root_task: must deliver Cancelled once on next turn!
    cmds.push(Cmd::Cancel(root_task));
    engine.handle.update_input(mount, Value::Null).expect("run");
    engine.settle();

    let outcomes = log.take_outcomes();
    assert_eq!(outcomes.len(), 1);
    assert_eq!(outcomes[0].0, root_task);
    assert_eq!(
        outcomes[0].2.as_ref().unwrap_err().code,
        FaultCode::Cancelled
    );

    // Both captured deferred jobs see cancellation and reject late delivery.
    for item in deferred.captured.lock().expect("cap").drain(..) {
        assert!(item.cancel.is_cancelled());
        assert_eq!(
            item.responder.expect("r").deliver_ok(Value::Null),
            Err(DeliveryClosed)
        );
        drop(item.exit_guard);
    }
    engine.settle();
    assert!(log.take_outcomes().is_empty());

    // Calling module with released child owner fails with StaleHandle.
    cmds.push(Cmd::Call {
        owner: child,
        module: "@test/deferred".to_owned(),
        op: OpId(4),
        args: Value::Null,
        timeout_ms: Some(500),
    });
    engine.handle.update_input(mount, Value::Null).expect("run");
    engine.settle();
    assert_eq!(
        log.take_sync()[0].as_ref().unwrap_err().code,
        FaultCode::StaleHandle
    );

    let stats = engine.handle.worker_stats();
    assert_eq!(stats.active_deferred, 0);
    assert_eq!(stats.pending_bytes.used, 0);
}

#[test]
fn sibling_modules_share_slots_and_charge_retained_result_capacity_until_delivery() {
    use perigee_sdk::limits::PluginLimits;

    let offer = Offer::default();
    offer.set(bundle_with_modules("app", &["@test/x", "@test/y"]));
    let mut x = DeferredFactory::new("@test/x", vec![]);
    x.spec.limits.max_result_bytes = 32;
    let x = Arc::new(x);
    let mut y = DeferredFactory::new("@test/y", vec![]);
    y.spec.limits.max_result_bytes = 32;
    let plugin = ModulePlugin {
        id: "@test/shared".into(),
        factories: vec![x.clone(), Arc::new(y)],
    };
    let mut limits = Limits::default();
    limits.plugins.insert(
        plugin.id.clone(),
        PluginLimits {
            slots: 1,
            pending_bytes: 1024,
            ..PluginLimits::default()
        },
    );
    let log = ScriptLog::default();
    let cmds = CmdQueue::default();
    let mut engine = build_driver_engine(
        limits,
        vec![Arc::new(plugin)],
        log.clone(),
        cmds.clone(),
        Arc::new(ManualClock::new()),
        offer,
    );
    let mount = engine
        .handle
        .mount(MountRequest {
            surface: SurfaceId(1),
            kind: MountKind::Ui,
            bundle: engine.handle.load_bundle(&BTreeMap::new()).expect("bundle"),
            env: env(),
            input: None,
        })
        .expect("mount");
    engine.settle();
    for capacity in [12, 1024] {
        for module in ["@test/x", "@test/y"] {
            cmds.push(Cmd::Call {
                owner: OwnerId(0),
                module: module.into(),
                op: OpId(4),
                args: Value::Null,
                timeout_ms: None,
            });
        }
        engine.handle.update_input(mount, Value::Null).expect("run");
        engine.settle();
        let calls = log.take_sync();
        assert!(matches!(calls[0], Ok(ModuleCallOutcome::Pending(_))));
        assert_eq!(calls[1].as_ref().unwrap_err().code, FaultCode::Limit);
        let usage = engine.handle.plugin_usage("@test/shared").unwrap();
        assert_eq!((usage.slots.used, usage.slots.limit), (1, 1));
        assert!(usage.slots.refused > 0);
        // Deferred external jobs consume per-plugin capacity without occupying a Perigee worker.
        assert_eq!(engine.handle.usage().plugins.slots.used, 0);
        assert!(engine.handle.plugin_usage("@test/x").is_none());

        let captured = x.captured.lock().unwrap().pop().unwrap();
        let mut items = Vec::with_capacity(capacity);
        items.push(Value::Str(String::with_capacity(100)));
        let retained = size_of::<Value>() * (1 + items.capacity()) + 100;
        captured
            .responder
            .unwrap()
            .deliver_ok(Value::List(items))
            .unwrap();
        drop(captured.exit_guard);
        let queued = engine.handle.plugin_usage("@test/shared").unwrap();
        assert_eq!(queued.slots.used, 0);
        if capacity == 12 {
            assert_eq!(queued.pending_bytes.used, retained);
        } else {
            // Finished work is still delivered, without the spare capacity that had no room.
            assert!(retained > queued.pending_bytes.limit);
            assert_eq!(queued.pending_bytes.used, 2 * size_of::<Value>());
        }
        engine.settle();
        let (_, _, outcome) = log.take_outcomes().pop().unwrap();
        assert!(outcome.is_ok(), "{outcome:?}");
        assert_eq!(engine.handle.usage().plugins.pending_bytes.used, 0);
    }
}

#[test]
fn a_module_whose_results_can_never_fit_its_plugin_is_refused_at_build() {
    let build = |max_result_bytes: usize| {
        let mut factory = DeferredFactory::new("@test/big", vec![]);
        factory.spec.limits.max_result_bytes = max_result_bytes;
        World::new(Limits::default())
            .builder(Some(controls()))
            .plugin(ModulePlugin {
                id: "@test/big-plugin".into(),
                factories: vec![Arc::new(factory)],
            })
            .build()
            .map(|_| ())
    };
    let pending_bytes = Limits::default()
        .plugin_limits("@test/big-plugin")
        .pending_bytes;
    let allowed = pending_bytes - size_of::<Value>();
    assert!(build(allowed).is_ok());
    let error = build(allowed + 1).unwrap_err().to_string();
    assert!(
        error.contains("@test/big") && error.contains("pending_bytes"),
        "{error}"
    );
    assert!(build(pending_bytes).is_err());

    // A module right at the boundary must be able to execute a minimal Value::Null async call.
    let offer = Offer::default();
    offer.set(bundle_with_modules("app", &["@test/big"]));
    let mut factory = DeferredFactory::new("@test/big", vec![]);
    factory.spec.limits.max_result_bytes = allowed;
    let plugin = Arc::new(ModulePlugin {
        id: "@test/big-plugin".into(),
        factories: vec![Arc::new(factory)],
    });
    let log = ScriptLog::default();
    let cmds = CmdQueue::default();
    let mut engine = build_driver_engine(
        Limits::default(),
        vec![plugin],
        log.clone(),
        cmds.clone(),
        Arc::new(ManualClock::new()),
        offer,
    );
    let mount = engine
        .handle
        .mount(MountRequest {
            surface: SurfaceId(1),
            kind: MountKind::Ui,
            bundle: engine.handle.load_bundle(&BTreeMap::new()).expect("bundle"),
            env: env(),
            input: None,
        })
        .expect("mount");
    engine.settle();
    cmds.push(Cmd::Call {
        owner: OwnerId(0),
        module: "@test/big".to_owned(),
        op: OpId(2),
        args: Value::Null,
        timeout_ms: None,
    });
    engine.handle.update_input(mount, Value::Null).expect("run");
    engine.settle();
    assert!(matches!(
        log.take_sync()[0],
        Ok(ModuleCallOutcome::Pending(_))
    ));
    let outcomes = log.take_outcomes();
    assert_eq!(outcomes.len(), 1);
    assert!(outcomes[0].2.is_ok());
}

#[test]
fn deferred_jobs_do_not_starve_worker_pool_while_workers_saturate_it() {
    let offer = Offer::default();
    offer.set(bundle_with_modules(
        "app",
        &[
            "@test/def-a",
            "@test/def-b",
            "@test/work-c",
            "@test/work-d",
            "@test/work-e",
        ],
    ));

    let mut def_a = DeferredFactory::new("@test/def-a", vec![]);
    def_a.spec.limits.max_result_bytes = 16 * 1024;
    let def_a = Arc::new(def_a);
    let mut def_b = DeferredFactory::new("@test/def-b", vec![]);
    def_b.spec.limits.max_result_bytes = 16 * 1024;
    let def_b = Arc::new(def_b);
    let mut work_c = LatchWorkerFactory::new("@test/work-c", vec![]);
    work_c.spec.limits.max_result_bytes = 16 * 1024;
    let work_c = Arc::new(work_c);
    let mut work_d = LatchWorkerFactory::new("@test/work-d", vec![]);
    work_d.spec.limits.max_result_bytes = 16 * 1024;
    let work_d = Arc::new(work_d);
    let mut work_e = LatchWorkerFactory::new("@test/work-e", vec![]);
    work_e.spec.limits.max_result_bytes = 16 * 1024;
    let work_e = Arc::new(work_e);

    let plugins: Vec<Arc<dyn Plugin>> = vec![
        Arc::new(ModulePlugin {
            id: "@test/def-a".to_owned(),
            factories: vec![def_a.clone()],
        }),
        Arc::new(ModulePlugin {
            id: "@test/def-b".to_owned(),
            factories: vec![def_b.clone()],
        }),
        Arc::new(ModulePlugin {
            id: "@test/work-c".to_owned(),
            factories: vec![work_c.clone()],
        }),
        Arc::new(ModulePlugin {
            id: "@test/work-d".to_owned(),
            factories: vec![work_d.clone()],
        }),
        Arc::new(ModulePlugin {
            id: "@test/work-e".to_owned(),
            factories: vec![work_e.clone()],
        }),
    ];

    let limits = Limits {
        workers: 4,
        workers_per_plugin: 2,
        ..Limits::default()
    };
    let log = ScriptLog::default();
    let cmds = CmdQueue::default();
    let mut engine = build_driver_engine(
        limits,
        plugins,
        log.clone(),
        cmds.clone(),
        Arc::new(ManualClock::new()),
        offer,
    );
    let mount = engine
        .handle
        .mount(MountRequest {
            surface: SurfaceId(1),
            kind: MountKind::Ui,
            bundle: engine.handle.load_bundle(&BTreeMap::new()).expect("bundle"),
            env: env(),
            input: None,
        })
        .expect("mount");
    engine.settle();

    // (a) 2 plugins hold 4 total deferred external jobs (= limits.workers).
    for module in ["@test/def-a", "@test/def-a", "@test/def-b", "@test/def-b"] {
        cmds.push(Cmd::Call {
            owner: OwnerId(0),
            module: module.to_owned(),
            op: OpId(4),
            args: Value::Null,
            timeout_ms: Some(1_000),
        });
    }
    // A 3rd deferred call on def-a still respects its per-plugin slot limit (2).
    cmds.push(Cmd::Call {
        owner: OwnerId(0),
        module: "@test/def-a".to_owned(),
        op: OpId(4),
        args: Value::Null,
        timeout_ms: Some(1_000),
    });
    engine.handle.update_input(mount, Value::Null).expect("run");
    engine.settle();
    let def_res = log.take_sync();
    assert!(
        def_res[..4]
            .iter()
            .all(|r| matches!(r, Ok(ModuleCallOutcome::Pending(_))))
    );
    assert_eq!(def_res[4].as_ref().unwrap_err().code, FaultCode::Limit);

    let mid = engine.handle.worker_stats();
    assert_eq!(mid.active_deferred, 4);
    assert_eq!(mid.worker_slots.used, 0);
    assert_eq!(engine.handle.usage().plugins.slots.used, 0);
    assert_eq!(engine.handle.plugin_worker_used("@test/def-a"), 2);
    assert_eq!(engine.handle.plugin_worker_used("@test/def-b"), 2);

    // (b) While all 4 deferred calls are held, 3rd & 4th plugins run 4 Worker jobs cleanly,
    // and the 5th plugin is refused once the shared 4-worker pool is saturated!
    for module in [
        "@test/work-c",
        "@test/work-c",
        "@test/work-d",
        "@test/work-d",
        "@test/work-e",
    ] {
        cmds.push(Cmd::Call {
            owner: OwnerId(0),
            module: module.to_owned(),
            op: OpId(1),
            args: Value::Str("run".to_owned()),
            timeout_ms: Some(1_000),
        });
    }
    engine.handle.update_input(mount, Value::Null).expect("run");
    engine.settle();
    let work_res = log.take_sync();
    assert!(
        work_res[..4]
            .iter()
            .all(|r| matches!(r, Ok(ModuleCallOutcome::Pending(_))))
    );
    assert_eq!(work_res[4].as_ref().unwrap_err().code, FaultCode::Limit);
    work_c.started.wait_at_least(2);
    work_d.started.wait_at_least(2);

    let sat = engine.handle.worker_stats();
    assert_eq!(sat.active_deferred, 4);
    assert_eq!(sat.active_jobs, 4);
    assert_eq!(sat.worker_slots.used, 4);
    assert_eq!(engine.handle.usage().plugins.slots.used, 4);
    assert_eq!(engine.handle.plugin_worker_used("@test/work-e"), 0);

    // Cleanly release all deferred jobs and worker latches.
    for factory in [&def_a, &def_b] {
        for item in factory.captured.lock().expect("cap").drain(..) {
            let _ = item.responder.expect("r").deliver_ok(Value::Null);
            drop(item.exit_guard);
        }
    }
    work_c.gate.release();
    work_d.gate.release();
    work_c.exited.wait_at_least(2);
    work_d.exited.wait_at_least(2);
    let mut delivered = Vec::new();
    while delivered.len() < 8 {
        engine.settle();
        delivered.extend(log.take_outcomes());
        if delivered.len() < 8 {
            std::thread::yield_now();
        }
    }
    assert!(delivered.iter().all(|(_, _, r)| r.is_ok()));

    engine.handle.dispose(mount).expect("dispose");
    engine.handle.stop();
    engine.settle();
    let after = after_worker_exit(&engine.handle);
    assert_eq!(after.active_deferred, 0);
    assert_eq!(after.active_jobs, 0);
    assert_eq!(after.worker_slots.used, 0);
    assert_eq!(after.pending_bytes.used, 0);
}

#[test]
fn deferred_submit_panic_retires_plugin_and_emits_redacted_fault() {
    struct PanicDeferredFactory {
        spec: ModuleSpec,
        calls: Arc<AtomicUsize>,
    }
    struct PanicDeferredModule {
        calls: Arc<AtomicUsize>,
    }
    impl Module for PanicDeferredModule {
        fn call(
            &mut self,
            _cx: &mut Call<'_>,
            _op: OpId,
            _args: Value,
        ) -> Result<Reply, ModuleFault> {
            self.calls.fetch_add(1, Ordering::AcqRel);
            Ok(Reply::Pending(PendingWork::deferred(
                |_responder, _exit_guard, _cancel| -> Result<(), ModuleFault> {
                    panic!("PRIVATE_DEFERRED_SECRET_PAYLOAD");
                },
            )))
        }
    }
    impl ModuleFactory for PanicDeferredFactory {
        fn spec(&self) -> &ModuleSpec {
            &self.spec
        }
        fn open(&self, _scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
            Ok(Box::new(PanicDeferredModule {
                calls: self.calls.clone(),
            }))
        }
    }

    let calls = Arc::new(AtomicUsize::new(0));
    let factory = Arc::new(PanicDeferredFactory {
        spec: ModuleSpec {
            name: "@test/panic-deferred".into(),
            version: Version::new(1, 0),
            doc: String::new(),
            platforms: vec![],
            grants: vec![],
            ops: vec![ModuleOpSpec::new(1, "boom", OpMode::Async)],
            limits: ModuleLimits::default(),
        },
        calls: calls.clone(),
    });
    let sdk_obs = Arc::new(RecordingSdkObserver::default());
    let offer = Offer::default();
    offer.set(bundle_with_modules("app", &["@test/panic-deferred"]));
    let log = ScriptLog::default();
    let cmds = CmdQueue::default();
    let mut engine = build_driver_engine(
        Limits::default(),
        vec![
            Arc::new(ModulePlugin {
                id: "@test/panic-deferred-plugin".to_owned(),
                factories: vec![factory],
            }),
            Arc::new(SdkObserverPlugin(sdk_obs.clone())),
        ],
        log.clone(),
        cmds.clone(),
        Arc::new(ManualClock::new()),
        offer,
    );
    let mount = engine
        .handle
        .mount(MountRequest {
            surface: SurfaceId(1),
            kind: MountKind::Ui,
            bundle: engine.handle.load_bundle(&BTreeMap::new()).expect("bundle"),
            env: env(),
            input: None,
        })
        .expect("mount");
    engine.settle();

    // First call panics in DeferredSubmit -> Internal redacted error, plugin retired.
    cmds.push(Cmd::Call {
        owner: OwnerId(0),
        module: "@test/panic-deferred".to_owned(),
        op: OpId(1),
        args: Value::Null,
        timeout_ms: None,
    });
    engine.handle.update_input(mount, Value::Null).expect("run");
    engine.settle();
    let first = log.take_sync();
    let err = first[0].as_ref().expect_err("panic refused");
    assert_eq!(err.code, FaultCode::Internal);
    assert!(!err.message.contains("PRIVATE_DEFERRED_SECRET_PAYLOAD"));

    let stats = engine.handle.worker_stats();
    assert_eq!(stats.panicked_workers, 1);
    assert_eq!(stats.retired_plugins, 1);
    assert_eq!(stats.active_deferred, 0);
    assert_eq!(stats.pending_bytes.used, 0);
    assert_eq!(
        engine
            .handle
            .plugin_usage("@test/panic-deferred-plugin")
            .unwrap()
            .slots
            .used,
        0
    );

    let faults = sdk_obs.faults.lock().expect("faults");
    assert_eq!(faults.len(), 1);
    assert_eq!(faults[0].code, FaultCode::Internal);
    assert_eq!(faults[0].phase, Phase::Task);
    assert!(!format!("{:?}", faults[0]).contains("PRIVATE_DEFERRED_SECRET_PAYLOAD"));
    drop(faults);

    // Second call to the retired plugin is rejected with Unavailable without running submit again.
    cmds.push(Cmd::Call {
        owner: OwnerId(0),
        module: "@test/panic-deferred".to_owned(),
        op: OpId(1),
        args: Value::Null,
        timeout_ms: None,
    });
    engine
        .handle
        .update_input(mount, Value::Null)
        .expect("run 2");
    engine.settle();
    let second = log.take_sync();
    assert_eq!(
        second[0].as_ref().expect_err("retired").code,
        FaultCode::Unavailable
    );
    // The module itself isn't entered either.
    assert_eq!(engine.handle.worker_stats().panicked_workers, 1);
    assert_eq!(calls.load(Ordering::Acquire), 1);
}

// ---------------------------------------------------------------------------
// Test 11: Queued work outlives a panicking thread, suspect instances, dense results
// ---------------------------------------------------------------------------

type CallFn = dyn Fn(OpId, Value) -> Result<Reply, ModuleFault> + Send + Sync;

/// A module made of one closure. It can also fail in `open` or in a session callback.
struct FnFactory {
    spec: ModuleSpec,
    opens: AtomicUsize,
    dropped: Arc<AtomicUsize>,
    notified: Arc<AtomicUsize>,
    fail_open: bool,
    fail_session: bool,
    call: Arc<CallFn>,
}

impl FnFactory {
    fn new(
        name: &str,
        mode: OpMode,
        call: impl Fn(OpId, Value) -> Result<Reply, ModuleFault> + Send + Sync + 'static,
    ) -> Self {
        Self {
            spec: ModuleSpec {
                name: name.to_owned().into(),
                version: Version::new(1, 0),
                doc: String::new(),
                platforms: vec![],
                grants: vec![],
                ops: vec![
                    ModuleOpSpec::new(1, "first", mode),
                    ModuleOpSpec::new(2, "second", mode),
                ],
                limits: ModuleLimits::default(),
            },
            opens: AtomicUsize::new(0),
            dropped: Arc::default(),
            notified: Arc::default(),
            fail_open: false,
            fail_session: false,
            call: Arc::new(call),
        }
    }
}

struct FnModule {
    dropped: Arc<AtomicUsize>,
    notified: Arc<AtomicUsize>,
    fail_session: bool,
    call: Arc<CallFn>,
}

impl Drop for FnModule {
    fn drop(&mut self) {
        self.dropped.fetch_add(1, Ordering::AcqRel);
    }
}

impl Module for FnModule {
    fn call(&mut self, _cx: &mut Call<'_>, op: OpId, args: Value) -> Result<Reply, ModuleFault> {
        (self.call)(op, args)
    }

    fn on_session_change(&mut self, _session: SessionGen) {
        self.notified.fetch_add(1, Ordering::AcqRel);
        assert!(!self.fail_session, "PRIVATE_SECRET_DO_NOT_LEAK");
    }
}

impl ModuleFactory for FnFactory {
    fn spec(&self) -> &ModuleSpec {
        &self.spec
    }

    fn open(&self, _scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        self.opens.fetch_add(1, Ordering::AcqRel);
        assert!(!self.fail_open, "PRIVATE_SECRET_DO_NOT_LEAK");
        Ok(Box::new(FnModule {
            dropped: self.dropped.clone(),
            notified: self.notified.clone(),
            fail_session: self.fail_session,
            call: self.call.clone(),
        }))
    }
}

/// One engine where every module has a plugin of its own, named after it.
struct ModuleRig {
    engine: Manual,
    log: ScriptLog,
    cmds: CmdQueue,
    mounts: Vec<MountId>,
}

impl ModuleRig {
    fn new(limits: Limits, surfaces: u32, factories: Vec<Arc<dyn ModuleFactory>>) -> Self {
        let offer = Offer::default();
        let names: Vec<String> = factories
            .iter()
            .map(|factory| factory.spec().name.to_string())
            .collect();
        let declared: Vec<&str> = names.iter().map(String::as_str).collect();
        offer.set(bundle_with_modules("app", &declared));
        let plugins = names
            .iter()
            .zip(factories)
            .map(|(name, factory)| {
                Arc::new(ModulePlugin {
                    id: format!("{name}-plugin"),
                    factories: vec![factory],
                }) as Arc<dyn Plugin>
            })
            .collect();
        let log = ScriptLog::default();
        let cmds = CmdQueue::default();
        let clock = Arc::new(ManualClock::new());
        let engine = build_driver_engine(limits, plugins, log.clone(), cmds.clone(), clock, offer);
        Self::mounted(engine, log, cmds, surfaces)
    }

    fn mounted(mut engine: Manual, log: ScriptLog, cmds: CmdQueue, surfaces: u32) -> Self {
        let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");
        let mounts = (1..=surfaces)
            .map(|surface| {
                let request = MountRequest {
                    surface: SurfaceId(surface),
                    kind: MountKind::Ui,
                    bundle: bundle.clone(),
                    env: env(),
                    input: None,
                };
                engine.handle.mount(request).expect("mount")
            })
            .collect();
        engine.settle();
        Self {
            engine,
            log,
            cmds,
            mounts,
        }
    }

    /// Makes every call in one turn of the surface at `index`.
    fn call(
        &mut self,
        index: usize,
        calls: &[(&str, u16)],
    ) -> Vec<Result<ModuleCallOutcome, HostError>> {
        for (module, op) in calls {
            self.cmds.push(Cmd::Call {
                owner: OwnerId(0),
                module: (*module).to_owned(),
                op: OpId(*op),
                args: Value::Null,
                timeout_ms: None,
            });
        }
        let handle = &self.engine.handle;
        handle
            .update_input(self.mounts[index], Value::Null)
            .expect("run");
        self.engine.settle();
        self.log.take_sync()
    }

    /// The bound only ends a failing test.
    fn outcomes(&mut self, count: usize) -> OutcomeList {
        let clock = SystemClock::new();
        let mut outcomes = Vec::new();
        while outcomes.len() < count {
            assert!(clock.monotonic_ms() < 5_000, "accepted work was stranded");
            self.engine.settle();
            outcomes.extend(self.log.take_outcomes());
            std::thread::yield_now();
        }
        outcomes
    }

    fn stop(mut self) {
        self.engine.handle.stop();
        self.engine.settle();
        let after = after_worker_exit(&self.engine.handle);
        assert_eq!((after.active_jobs, after.worker_slots.used), (0, 0));
        assert_eq!(after.pending_bytes.used, 0);
    }
}

fn quick_worker(name: &str) -> Arc<dyn ModuleFactory> {
    Arc::new(FnFactory::new(name, OpMode::Async, |_, args| {
        Ok(Reply::Pending(PendingWork::worker(move |_| Ok(args))))
    }))
}

#[test]
fn one_idle_thread_never_holds_back_a_second_job() {
    let gate = Latch::default();
    let held = gate.clone();
    let boom = FnFactory::new("@test/boom", OpMode::Async, move |_, _| {
        let held = held.clone();
        Ok(Reply::Pending(PendingWork::worker(move |_| {
            held.wait();
            panic!("PRIVATE_SECRET_DO_NOT_LEAK");
        })))
    });
    let mut rig = ModuleRig::new(
        Limits::default(),
        1,
        vec![Arc::new(boom), quick_worker("@test/quick")],
    );
    rig.call(0, &[("@test/quick", 1)]);
    rig.outcomes(1);
    // Let the warm thread go back to waiting. The result is the same if it hasn't.
    for _ in 0..10_000 {
        std::thread::yield_now();
    }
    assert_eq!(rig.engine.handle.worker_stats().active_threads, 1);

    let calls = rig.call(0, &[("@test/boom", 1), ("@test/quick", 1)]);
    assert!(calls.iter().all(Result::is_ok), "{calls:?}");
    let first = rig.outcomes(1);
    assert!(first[0].2.is_ok(), "it finishes while the other one blocks");

    gate.release();
    let failed = rig.outcomes(1);
    assert_eq!(failed[0].2.as_ref().unwrap_err().code, FaultCode::Internal);
    rig.stop();
}

#[test]
fn work_accepted_as_a_thread_panics_still_runs() {
    const ROUNDS: usize = 64;
    let names: Vec<String> = (0..ROUNDS).map(|i| format!("@test/boom-{i}")).collect();
    let mut factories = vec![quick_worker("@test/quick")];
    for name in &names {
        factories.push(Arc::new(FnFactory::new(name, OpMode::Async, |_, _| {
            Ok(Reply::Pending(PendingWork::worker(|_| panic!("boom"))))
        })));
    }
    // With one thread, nothing else can pick up what the panic leaves behind.
    let limits = Limits {
        workers: 1,
        workers_per_plugin: 1,
        ..Limits::default()
    };
    let mut rig = ModuleRig::new(limits, 1, factories);
    for name in &names {
        assert!(rig.call(0, &[(name, 1)])[0].is_ok());
        // Submit the moment the panicking job gives its slot back.
        while let Err(refused) = &rig.call(0, &[("@test/quick", 1)])[0] {
            assert_eq!(refused.code, FaultCode::Limit);
        }
        // Both finish. Either result may already have arrived in an earlier turn.
        let clock = SystemClock::new();
        while rig.engine.handle.worker_stats().active_jobs > 0 {
            assert!(clock.monotonic_ms() < 5_000, "accepted work was stranded");
            std::thread::yield_now();
        }
        rig.engine.settle();
        assert_eq!(rig.log.take_outcomes().len(), 2);
    }
    rig.stop();
}

#[test]
fn a_module_that_panics_is_never_entered_again_in_its_context() {
    let entered = Arc::new(AtomicUsize::new(0));
    let count = entered.clone();
    let suspect = Arc::new(FnFactory::new(
        "@test/suspect",
        OpMode::Sync,
        move |op, _| {
            count.fetch_add(1, Ordering::AcqRel);
            assert!(op != OpId(1), "PRIVATE_SECRET_DO_NOT_LEAK");
            Ok(Reply::Ready(Value::Null))
        },
    ));
    let mut rig = ModuleRig::new(Limits::default(), 2, vec![suspect.clone()]);

    let calls = rig.call(0, &[("@test/suspect", 2), ("@test/suspect", 1)]);
    assert!(calls[0].is_ok());
    let fault = calls[1].as_ref().unwrap_err();
    assert_eq!(fault.code, FaultCode::Internal);
    assert!(!fault.to_string().contains("PRIVATE_SECRET"));
    assert_eq!(suspect.dropped.load(Ordering::Acquire), 1);

    for refused in rig.call(0, &[("@test/suspect", 2), ("@test/suspect", 1)]) {
        assert_eq!(refused.unwrap_err().code, FaultCode::Unavailable);
    }
    assert_eq!(entered.load(Ordering::Acquire), 2);
    assert_eq!(suspect.opens.load(Ordering::Acquire), 1);

    // Another context has an instance of its own.
    assert!(rig.call(1, &[("@test/suspect", 2)])[0].is_ok());
    assert_eq!(suspect.opens.load(Ordering::Acquire), 2);
}

#[test]
fn a_panic_in_open_or_a_callback_also_retires_the_module() {
    let quiet = |_, _| Ok(Reply::Ready(Value::Null));
    let mut opening = FnFactory::new("@test/opening", OpMode::Sync, quiet);
    opening.fail_open = true;
    let opening = Arc::new(opening);
    let mut session = FnFactory::new("@test/session", OpMode::Sync, quiet);
    session.fail_session = true;
    let session = Arc::new(session);
    let mut rig = ModuleRig::new(Limits::default(), 1, vec![opening.clone(), session.clone()]);

    let calls = rig.call(
        0,
        &[
            ("@test/opening", 1),
            ("@test/opening", 1),
            ("@test/session", 1),
        ],
    );
    assert_eq!(calls[0].as_ref().unwrap_err().code, FaultCode::Internal);
    assert_eq!(calls[1].as_ref().unwrap_err().code, FaultCode::Unavailable);
    assert_eq!(opening.opens.load(Ordering::Acquire), 1);
    assert!(calls[2].is_ok());

    // It may still hold data of the old session, so it goes away at once.
    rig.engine
        .handle
        .replace_session(SessionGen(1))
        .expect("session");
    rig.engine.settle();
    assert_eq!(session.dropped.load(Ordering::Acquire), 1);
    let after = rig.call(0, &[("@test/session", 1)]);
    assert_eq!(after[0].as_ref().unwrap_err().code, FaultCode::Unavailable);
}

#[test]
fn dense_results_are_reserved_before_unrelated_work_is_admitted() {
    let factories: Vec<Arc<DeferredFactory>> = ["@test/a", "@test/b", "@test/c", "@test/d"]
        .map(|name| {
            let mut factory = DeferredFactory::new(name, vec![]);
            // Numbers hold no text, so this alone says little about a list of them.
            factory.spec.limits.max_result_bytes = 16 * 1024;
            Arc::new(factory)
        })
        .into();
    let limits = Limits {
        workers: 1,
        workers_per_plugin: 1,
        pending_bytes: 1024 * 1024,
        ..Limits::default()
    };
    let shared = factories
        .iter()
        .map(|factory| factory.clone() as Arc<dyn ModuleFactory>)
        .collect();
    let mut rig = ModuleRig::new(limits, 1, shared);

    let calls = rig.call(
        0,
        &[
            ("@test/a", 4),
            ("@test/b", 4),
            ("@test/c", 4),
            ("@test/d", 4),
        ],
    );
    let admitted = calls.iter().filter(|call| call.is_ok()).count();
    assert!((2..4).contains(&admitted), "{calls:?}");
    assert!(calls[..admitted].iter().all(Result::is_ok));
    for refused in &calls[admitted..] {
        assert_eq!(refused.as_ref().unwrap_err().code, FaultCode::Limit);
    }

    let dense = || Value::List((0..9_999).map(|n| Value::Number(f64::from(n))).collect());
    for factory in &factories[..admitted] {
        let captured = factory.captured.lock().unwrap().pop().expect("started");
        captured.responder.unwrap().deliver_ok(dense()).unwrap();
        drop(captured.exit_guard);
    }
    let queued = rig.engine.handle.usage().plugins.pending_bytes;
    assert!(queued.used >= admitted * 9_999 * size_of::<Value>());
    assert!(queued.peak <= queued.limit, "{queued:?}");

    let outcomes = rig.outcomes(admitted);
    assert!(outcomes.iter().all(|(_, _, result)| *result == Ok(dense())));
    assert_eq!(rig.engine.handle.usage().plugins.pending_bytes.used, 0);
    assert!(rig.call(0, &[("@test/d", 4)])[0].is_ok(), "room again");
}

#[test]
fn a_worker_panic_bans_every_module_of_its_plugin_before_entry() {
    let entered = Arc::new(AtomicUsize::new(0));
    let count = entered.clone();
    let sibling = Arc::new(FnFactory::new(
        "@test/sibling",
        OpMode::Sync,
        move |_, _| {
            count.fetch_add(1, Ordering::AcqRel);
            Ok(Reply::Ready(Value::Null))
        },
    ));
    let boom = Arc::new(FnFactory::new("@test/boom", OpMode::Async, |_, _| {
        Ok(Reply::Pending(PendingWork::worker(|_| panic!("boom"))))
    }));
    let suite = ModulePlugin {
        id: "@test/suite".to_owned(),
        factories: vec![boom.clone(), sibling.clone()],
    };
    let offer = Offer::default();
    offer.set(bundle_with_modules("app", &["@test/boom", "@test/sibling"]));
    let log = ScriptLog::default();
    let cmds = CmdQueue::default();
    let engine = build_driver_engine(
        Limits::default(),
        vec![Arc::new(suite)],
        log.clone(),
        cmds.clone(),
        Arc::new(ManualClock::new()),
        offer,
    );
    let mut rig = ModuleRig::mounted(engine, log, cmds, 2);

    assert!(rig.call(0, &[("@test/sibling", 1)])[0].is_ok());
    assert!(rig.call(0, &[("@test/boom", 1)])[0].is_ok());
    assert!(rig.outcomes(1)[0].2.is_err());

    // It holds for a surface that has both open, and for one that has opened neither.
    for surface in [0, 1] {
        for refused in rig.call(surface, &[("@test/sibling", 1), ("@test/boom", 1)]) {
            assert_eq!(refused.unwrap_err().code, FaultCode::Unavailable);
        }
    }
    assert_eq!(entered.load(Ordering::Acquire), 1);
    for factory in [&boom, &sibling] {
        assert_eq!(factory.opens.load(Ordering::Acquire), 1);
        assert_eq!(factory.dropped.load(Ordering::Acquire), 1);
    }
    rig.stop();
}

#[test]
fn a_banned_module_is_dropped_instead_of_notified() {
    let watcher = FnFactory::new("@test/watcher", OpMode::Async, |_, _| {
        Ok(Reply::Pending(PendingWork::worker(|_| panic!("boom"))))
    });
    let notified = watcher.notified.clone();
    let watcher = Arc::new(watcher);
    let mut rig = ModuleRig::new(Limits::default(), 1, vec![watcher.clone()]);
    rig.call(0, &[("@test/watcher", 1)]);
    rig.outcomes(1);
    rig.engine
        .handle
        .replace_session(SessionGen(1))
        .expect("session");
    rig.engine.settle();
    assert_eq!(notified.load(Ordering::Acquire), 0);
    assert_eq!(watcher.dropped.load(Ordering::Acquire), 1);
    rig.stop();
}

#[test]
fn queued_workers_wait_for_result_byte_budget_instead_of_refusing() {
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let active = Arc::new(AtomicUsize::new(0));
    let peak_active = Arc::new(AtomicUsize::new(0));
    let started = Arc::new((Mutex::new(0usize), Condvar::new()));

    let g = gate.clone();
    let a = active.clone();
    let p = peak_active.clone();
    let s = started.clone();
    let mut factory = FnFactory::new("@test/heavy", OpMode::Async, move |_, _| {
        let g = g.clone();
        let a = a.clone();
        let p = p.clone();
        let s = s.clone();
        Ok(Reply::Pending(PendingWork::worker(move |_| {
            let now = a.fetch_add(1, Ordering::AcqRel) + 1;
            p.fetch_max(now, Ordering::AcqRel);
            {
                let (lock, cv) = &*s;
                let mut count = lock.lock().unwrap();
                *count += 1;
                cv.notify_all();
            }
            let (lock, cv) = &*g;
            let mut open = lock.lock().unwrap();
            while !*open {
                open = cv.wait(open).unwrap();
            }
            drop(open);
            a.fetch_sub(1, Ordering::AcqRel);
            Ok(Value::Str("ok".to_owned()))
        })))
    });
    // 5 MiB max result against a 12 MiB per-plugin budget fits at most 2 active calls at once.
    factory.spec.limits.max_result_bytes = 5 * 1024 * 1024;
    let factory = Arc::new(factory);

    let mut limits = Limits {
        workers: 4,
        workers_per_plugin: 4,
        worker_queue_per_plugin: 4,
        pending_bytes: 24 * 1024 * 1024,
        ..Limits::default()
    };
    limits.plugins.insert(
        "@test/heavy".to_owned(),
        PluginLimits {
            slots: 4,
            queued_workers: 4,
            pending_bytes: 12 * 1024 * 1024,
            ..PluginLimits::default()
        },
    );
    let mut rig = ModuleRig::new(limits, 1, vec![factory]);

    // Submit 7 calls: 2 run immediately, 4 wait in the FIFO queue, and the 7th hits the queue limit.
    let batch = [("@test/heavy", 1); 7];
    let results = rig.call(0, &batch);
    for (idx, res) in results[..6].iter().enumerate() {
        assert!(res.is_ok(), "call {idx} should run or wait, got {res:?}");
    }
    assert_eq!(results[6].as_ref().unwrap_err().code, FaultCode::Limit);

    // Wait until the first two workers enter the gate; the remaining 4 must stay queued.
    {
        let (lock, cv) = &*started;
        let mut count = lock.lock().unwrap();
        while *count < 2 {
            count = cv.wait(count).unwrap();
        }
        assert_eq!(*count, 2);
    }
    assert_eq!(peak_active.load(Ordering::Acquire), 2);

    // Open the gate so active calls finish, free result room, and promote all 4 waiters.
    {
        let (lock, cv) = &*gate;
        *lock.lock().unwrap() = true;
        cv.notify_all();
    }

    let outcomes = rig.outcomes(6);
    assert_eq!(outcomes.len(), 6);
    for (_, _, outcome) in outcomes {
        assert_eq!(outcome, Ok(Value::Str("ok".to_owned())));
    }
    assert_eq!(rig.engine.handle.usage().plugins.pending_bytes.used, 0);
    rig.stop();
}

#[test]
fn queued_workers_wait_for_shared_host_pending_bytes_across_plugins() {
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let started_a = Arc::new((Mutex::new(0usize), Condvar::new()));

    let g = gate.clone();
    let sa = started_a.clone();
    let mut factory_a = FnFactory::new("@test/a", OpMode::Async, move |_, _| {
        let g = g.clone();
        let sa = sa.clone();
        Ok(Reply::Pending(PendingWork::worker(move |_| {
            {
                let (lock, cv) = &*sa;
                let mut count = lock.lock().unwrap();
                *count += 1;
                cv.notify_all();
            }
            let (lock, cv) = &*g;
            let mut open = lock.lock().unwrap();
            while !*open {
                open = cv.wait(open).unwrap();
            }
            Ok(Value::Str("a".to_owned()))
        })))
    });
    factory_a.spec.limits.max_result_bytes = 5 * 1024 * 1024;

    let mut factory_b = FnFactory::new("@test/b", OpMode::Async, |_, _| {
        Ok(Reply::Pending(PendingWork::worker(|_| {
            Ok(Value::Str("b".to_owned()))
        })))
    });
    factory_b.spec.limits.max_result_bytes = 5 * 1024 * 1024;

    let limits = Limits {
        workers: 4,
        workers_per_plugin: 2,
        worker_queue_per_plugin: 2,
        pending_bytes: 12 * 1024 * 1024,
        ..Limits::default()
    };
    let mut rig = ModuleRig::new(limits, 1, vec![Arc::new(factory_a), Arc::new(factory_b)]);

    // Plugin A occupies 10 MiB / 12 MiB of shared host pending_bytes; Plugin B's 2 calls must queue.
    let res_a = rig.call(0, &[("@test/a", 1), ("@test/a", 1)]);
    assert!(res_a.iter().all(Result::is_ok), "{res_a:?}");

    {
        let (lock, cv) = &*started_a;
        let mut count = lock.lock().unwrap();
        while *count < 2 {
            count = cv.wait(count).unwrap();
        }
        assert_eq!(*count, 2);
    }

    let res_b = rig.call(0, &[("@test/b", 1), ("@test/b", 1)]);
    assert!(
        res_b.iter().all(Result::is_ok),
        "plugin B should queue while shared host pending_bytes is full: {res_b:?}"
    );

    // Release Plugin A; once its result room is freed, Plugin B's queued calls must promote and finish.
    {
        let (lock, cv) = &*gate;
        *lock.lock().unwrap() = true;
        cv.notify_all();
    }

    let outcomes = rig.outcomes(4);
    assert_eq!(outcomes.len(), 4);
    let mut a_count = 0;
    let mut b_count = 0;
    for (_, _, outcome) in outcomes {
        match outcome {
            Ok(Value::Str(s)) if s == "a" => a_count += 1,
            Ok(Value::Str(s)) if s == "b" => b_count += 1,
            other => panic!("unexpected outcome: {other:?}"),
        }
    }
    assert_eq!((a_count, b_count), (2, 2));
    assert_eq!(rig.engine.handle.usage().plugins.pending_bytes.used, 0);
    rig.stop();
}
