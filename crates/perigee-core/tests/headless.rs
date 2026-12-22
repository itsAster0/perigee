//! Deterministic tests for headless contexts (no renderer), UI-op rejection, fault isolation,
//! typed `HostEvent` routing, deadlines, cancellation and shared `host_heap_bytes` ceilings.

#![forbid(unsafe_code)]

mod common;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use common::*;
use perigee_builtins::Components;
use perigee_core::*;
use perigee_sdk::limits::Limits;
use perigee_sdk::{
    Call, ContextScope, LifecycleEvent, Module, ModuleFactory, Observer as SdkObserver,
    PendingWork, Plugin, PluginError, Registrar, Reply, SDK_VERSION,
};
use perigee_test::{FakeFactory, ManualClock, Script};
use perigee_types::error::{FaultCode, Phase};
use perigee_types::schema::Platform;
use perigee_types::{
    ComponentId, EventSet, Fault, HostEvent, ModuleFault, ModuleLimits, ModuleOpSpec, ModuleSpec,
    NodeId, OpId, OpMode, OwnerId, PropId, SurfaceId, Value, Version, VersionRange,
};
use perigee_vm::{Host, HostError, ScriptInput, VmConfig, VmFault};

#[derive(Clone, Default)]
struct SdkLog {
    faults: Arc<Mutex<Vec<Fault>>>,
    lifecycle: Arc<Mutex<Vec<LifecycleEvent>>>,
}

impl SdkObserver for SdkLog {
    fn id(&self) -> &str {
        "@test/headless-sdk-obs"
    }

    fn on_fault(&self, fault: Fault) {
        self.faults.lock().expect("f").push(fault);
    }

    fn on_lifecycle(&self, event: LifecycleEvent) {
        self.lifecycle.lock().expect("l").push(event);
    }
}

struct QuickAsyncFactory {
    spec: ModuleSpec,
}

impl QuickAsyncFactory {
    fn new() -> Self {
        Self {
            spec: ModuleSpec {
                name: "@test/bg".into(),
                version: Version::new(1, 0),
                doc: String::new(),
                platforms: vec![],
                grants: vec![],
                ops: vec![ModuleOpSpec::new(1, "run", OpMode::Async)],
                limits: ModuleLimits::default(),
            },
        }
    }
}

struct QuickAsyncModule;

impl Module for QuickAsyncModule {
    fn call(&mut self, _cx: &mut Call<'_>, _op: OpId, args: Value) -> Result<Reply, ModuleFault> {
        Ok(Reply::Pending(PendingWork::deferred(
            move |responder, exit_guard, _cancel| {
                let _ = responder.deliver_ok(args);
                drop(exit_guard);
                Ok(())
            },
        )))
    }
}

impl ModuleFactory for QuickAsyncFactory {
    fn spec(&self) -> &ModuleSpec {
        &self.spec
    }

    fn open(&self, _scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(QuickAsyncModule))
    }
}

struct HeadlessTestPlugin {
    obs: Arc<SdkLog>,
}

impl Plugin for HeadlessTestPlugin {
    fn id(&self) -> &str {
        "@test/headless-plugin"
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar<'_>) -> Result<(), PluginError> {
        registrar.observer(self.obs.clone());
        registrar.module(Arc::new(QuickAsyncFactory::new()));
        Ok(())
    }
}

#[derive(Clone, Default)]
struct HeadlessLog {
    advance_on_data: Option<Arc<ManualClock>>,
    late_calls: Arc<Mutex<Vec<Result<(), FaultCode>>>>,
    received_data: Arc<Mutex<Vec<Value>>>,
    ui_errors: Arc<Mutex<Vec<HostError>>>,
    task_results: Arc<Mutex<Vec<Result<Value, Fault>>>>,
}

struct HeadlessDriver {
    log: HeadlessLog,
}

impl Script for HeadlessDriver {
    fn dispatch(&mut self, input: &ScriptInput, host: &mut dyn Host) -> Result<(), VmFault> {
        match input {
            ScriptInput::Data(Value::Str(cmd)) if cmd == "try-ui" => {
                let mut errs = self.log.ui_errors.lock().expect("errs");
                errs.push(
                    host.create(OwnerId(0), ComponentId(1))
                        .expect_err("create unavailable"),
                );
                errs.push(
                    host.set(NodeId(1), PropId(1), &Value::Null)
                        .expect_err("set unavailable"),
                );
                errs.push(
                    host.reset(NodeId(1), PropId(1))
                        .expect_err("reset unavailable"),
                );
                errs.push(
                    host.bind(NodeId(1), EventSet(1))
                        .expect_err("bind unavailable"),
                );
                errs.push(
                    host.place(NodeId::SURFACE, NodeId(1), None)
                        .expect_err("place unavailable"),
                );
                errs.push(host.remove(NodeId(1)).expect_err("remove unavailable"));
                Ok(())
            }
            ScriptInput::Data(Value::Str(cmd)) if cmd == "queue-task" => {
                host.request_turn();
                Ok(())
            }
            ScriptInput::Again => {
                self.dispatch(&ScriptInput::Data(Value::Str("run-task".into())), host)
            }
            ScriptInput::Data(Value::Str(cmd)) if cmd == "run-task" => {
                host.call_module(
                    OwnerId(0),
                    "@test/bg",
                    OpId(1),
                    Value::Str("done".to_owned()),
                    None,
                )
                .expect("bg task");
                Ok(())
            }
            ScriptInput::Data(Value::Str(cmd)) if cmd == "fail-headless" => Err(VmFault::new(
                FaultCode::Script,
                Phase::Task,
                "headless crash",
            )),
            ScriptInput::Data(Value::Str(cmd)) if cmd == "fail-after-deadline" => {
                if let Some(clock) = &self.log.advance_on_data {
                    clock.advance(50);
                }
                Err(VmFault::new(
                    FaultCode::Script,
                    Phase::Task,
                    "primary script fault",
                ))
            }
            ScriptInput::Data(value) => {
                if let Some(clock) = &self.log.advance_on_data {
                    clock.advance(10);
                    let call = host.call_module(OwnerId(0), "@test/bg", OpId(1), Value::Null, None);
                    self.log
                        .late_calls
                        .lock()
                        .expect("calls")
                        .push(call.map(|_| ()).map_err(|e| e.code));
                }
                self.log
                    .received_data
                    .lock()
                    .expect("data")
                    .push(value.clone());
                Ok(())
            }
            ScriptInput::TaskResolved { result, .. } => {
                self.log
                    .task_results
                    .lock()
                    .expect("tasks")
                    .push(result.clone());
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

fn bundle_bg(id: &str) -> perigee_types::pack::Candidate {
    pack_with(id, |manifest| {
        manifest
            .modules
            .insert("@test/bg".to_owned(), "1.0..2.0".parse().expect("range"));
    })
}

fn build_engine(
    limits: Limits,
    renderer: Option<Renderer>,
    log: HeadlessLog,
    sdk_obs: Arc<SdkLog>,
    clock: Arc<ManualClock>,
    offer: Offer,
) -> (Manual, Arc<Events>) {
    let admission = Admission::new(limits).expect("limits");
    let world = World::sharing(admission);
    let factory = FakeFactory::new(move |_cfg: &VmConfig| {
        Ok(Box::new(HeadlessDriver { log: log.clone() }) as Box<dyn Script>)
    });
    let engine = EngineBuilder::new(EngineConfig {
        admission: world.admission.clone(),
        platform: Platform::Android,
        renderer,
        debug: true,
    })
    .vm_factory(factory)
    .plugin(Components)
    .plugin(offer)
    .plugin(HeadlessTestPlugin { obs: sdk_obs })
    .provider("@test/offer")
    .text_port(world.text.clone())
    .batch_sink(world.sink.clone())
    .observer(world.events.clone())
    .clock(clock)
    .build()
    .expect("engine")
    .manual();
    (engine, world.events)
}

#[test]
fn headless_context_rejects_ui_ops_never_marks_ui_healthy_and_isolates_faults() {
    let clock = Arc::new(ManualClock::new());
    let offer = Offer::default();
    offer.set(bundle_bg("app"));

    let log = HeadlessLog::default();
    let sdk_obs = Arc::new(SdkLog::default());
    let (mut engine, mount_events) = build_engine(
        Limits::default(),
        Some(controls()),
        log.clone(),
        sdk_obs.clone(),
        clock,
        offer,
    );
    let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");

    // Mount a UI surface (not yet confirmed healthy).
    let ui_mount = engine
        .handle
        .mount(MountRequest {
            surface: SurfaceId(1),
            kind: MountKind::Ui,
            bundle: bundle.clone(),
            env: env(),
            input: None,
        })
        .expect("ui mount");
    engine.settle();
    assert_eq!(mount_events.take(ui_mount), ["started"]);

    // 1. UI-only requests inside headless context all fail with FaultCode::Unavailable.
    let h1 = engine
        .handle
        .start_headless(
            HeadlessRequest::new(bundle.clone(), env()).input(Value::Str("try-ui".to_owned())),
        )
        .expect("headless");
    engine.settle();
    let errs = std::mem::take(&mut *log.ui_errors.lock().expect("errs"));
    assert_eq!(errs.len(), 6);
    assert!(errs.iter().all(|e| e.code == FaultCode::Unavailable));
    engine.handle.dispose_headless(h1).expect("dispose h1");
    engine.settle();

    // 2. Completing a task inside a headless context NEVER marks any UI mount healthy.
    let h2 = engine
        .handle
        .start_headless(
            HeadlessRequest::new(bundle.clone(), env()).input(Value::Str("run-task".to_owned())),
        )
        .expect("headless 2");
    engine.settle();
    assert_eq!(
        *log.task_results.lock().expect("tasks"),
        vec![Ok(Value::Str("done".to_owned()))]
    );
    assert!(
        mount_events.take(ui_mount).is_empty(),
        "headless task must never mark UI mount healthy"
    );
    assert!(
        !sdk_obs
            .lifecycle
            .lock()
            .expect("lc")
            .iter()
            .any(|ev| matches!(ev, LifecycleEvent::MountHealthy { .. }))
    );
    engine.handle.dispose_headless(h2).expect("dispose h2");
    engine.settle();

    // 3. Headless fault reports to host SDK observer without entering any UI boundary.
    let h3 = engine
        .handle
        .start_headless(
            HeadlessRequest::new(bundle, env()).input(Value::Str("fail-headless".to_owned())),
        )
        .expect("headless 3");
    engine.settle();
    assert!(
        mount_events.take(ui_mount).is_empty(),
        "headless fault must not touch UI mount observer"
    );
    assert!(
        sdk_obs
            .lifecycle
            .lock()
            .expect("lc")
            .iter()
            .any(|ev| matches!(
                ev,
                LifecycleEvent::HeadlessFailed { context, fault }
                if *context == h3.context && fault.code == FaultCode::Script
            ))
    );
    // The host alone gets the message, for its log. The two runs that it disposed didn't fail.
    assert_eq!(
        *mount_events.1.lock().expect("failures"),
        [format!("{} headless crash", h3.context.0)]
    );
    assert_eq!(engine.handle.usage().headless_contexts.used, 0);
    assert_eq!(engine.handle.usage().ui_contexts.used, 1);

    engine.handle.dispose(ui_mount).expect("dispose ui");
    engine.settle();
    assert_eq!(engine.handle.usage().heap_bytes.used, 0);
}

#[test]
fn host_events_delivery_expiry_missing_consumer_queue_limits_cancellation_and_restart() {
    let clock = Arc::new(ManualClock::new());
    let offer = Offer::default();
    offer.set(bundle_bg("app"));

    let limits = Limits {
        surface_messages: 4,
        headless_contexts: 2,
        ..Limits::default()
    };
    let log = HeadlessLog::default();
    let sdk_obs = Arc::new(SdkLog::default());
    // No renderer at all!
    let (mut engine, _) = build_engine(
        limits,
        None,
        log.clone(),
        sdk_obs.clone(),
        clock.clone(),
        offer,
    );
    let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");

    // 1. Missing consumer -> dropped cleanly with zero byte leak.
    engine
        .handle
        .send_host_event(HostEvent::new("sync", Value::Str("orphan".to_owned())))
        .expect("queued");
    engine.settle();
    assert_eq!(engine.handle.host_event_stats().dropped_no_consumer, 1);
    assert_eq!(engine.handle.host_event_stats().queued_bytes.used, 0);
    assert!(log.received_data.lock().expect("d").is_empty());

    // 2. Live headless subscription receives typed HostEvent.
    let h1 = engine
        .handle
        .start_headless(HeadlessRequest::new(bundle.clone(), env()).channel("sync"))
        .expect("h1");
    engine.settle();

    engine
        .handle
        .send_host_event(HostEvent::new(
            "sync",
            Value::record([("seq", Value::Number(1.0))]),
        ))
        .expect("send");
    engine.settle();
    let received = std::mem::take(&mut *log.received_data.lock().expect("d"));
    assert_eq!(
        received,
        vec![Value::record([
            ("channel", Value::Str("sync".to_owned())),
            ("payload", Value::record([("seq", Value::Number(1.0))])),
        ])]
    );
    assert_eq!(engine.handle.host_event_stats().delivered, 1);

    // 3. Deadline expiry: both already-expired at enqueue and expired before drain.
    engine
        .handle
        .send_host_event(HostEvent::new("sync", Value::Str("already-old".to_owned())).expires_at(0))
        .expect("expired dropped");
    engine
        .handle
        .send_host_event(
            HostEvent::new("sync", Value::Str("expires-soon".to_owned())).expires_at(50),
        )
        .expect("queued");
    clock.advance(50);
    engine.settle();
    assert!(log.received_data.lock().expect("d").is_empty());
    assert_eq!(engine.handle.host_event_stats().dropped_expired, 2);

    // 4. Queue limits: 4 accepted, 5th returns Refused::Full; all 4 delivered in exact FIFO order.
    for i in 0..4 {
        engine
            .handle
            .send_host_event(HostEvent::new("sync", Value::Number(i as f64)))
            .expect("fits");
    }
    assert_eq!(
        engine
            .handle
            .send_host_event(HostEvent::new("sync", Value::Number(4.0))),
        Err(Refused::Full)
    );
    engine.settle();
    let received = std::mem::take(&mut *log.received_data.lock().expect("d"));
    assert_eq!(received.len(), 4);
    for (i, item) in received.iter().enumerate() {
        assert_eq!(
            *item,
            Value::record([
                ("channel", Value::Str("sync".to_owned())),
                ("payload", Value::Number(i as f64)),
            ])
        );
    }
    assert_eq!(engine.handle.host_event_stats().queued_bytes.used, 0);

    // 5. Stale events after context restart are dropped, never delivered to the old disposed
    //    context OR the restarted context!
    engine
        .handle
        .send_host_event(HostEvent::new("sync", Value::Str("pre-restart".to_owned())))
        .expect("queued for h1");
    engine.handle.dispose_headless(h1).expect("dispose h1");
    let h2 = engine
        .handle
        .start_headless(HeadlessRequest::new(bundle.clone(), env()).channel("sync"))
        .expect("h2");
    engine.settle();
    assert!(
        log.received_data.lock().expect("d").is_empty(),
        "pre-restart event must reach neither disposed h1 nor restarted h2"
    );
    assert_eq!(engine.handle.host_event_stats().dropped_stale, 1);

    // Fresh event sent AFTER h2 started IS delivered.
    engine
        .handle
        .send_host_event(HostEvent::new(
            "sync",
            Value::Str("fresh-for-h2".to_owned()),
        ))
        .expect("fresh");
    engine.settle();
    assert_eq!(log.received_data.lock().expect("d").len(), 1);

    // 6. Explicit cancellation of headless context.
    engine.handle.cancel_headless(h2).expect("cancel h2");
    engine.settle();
    assert!(
        sdk_obs
            .lifecycle
            .lock()
            .expect("lc")
            .iter()
            .any(|ev| matches!(
                ev,
                LifecycleEvent::HeadlessFailed { context, fault }
                if *context == h2.context && fault.code == FaultCode::Cancelled
            ))
    );

    // 7. Context deadline expiry on ManualClock.
    let h4 = engine
        .handle
        .start_headless(HeadlessRequest::new(bundle, env()).deadline_ms(120))
        .expect("h4");
    assert_eq!(engine.settle(), Next::Until(50 + 120));
    clock.advance(120);
    assert_eq!(engine.settle(), Next::Idle);
    assert!(
        sdk_obs
            .lifecycle
            .lock()
            .expect("lc")
            .iter()
            .any(|ev| matches!(
                ev,
                LifecycleEvent::HeadlessFailed { context, fault }
                if *context == h4.context && fault.code == FaultCode::Deadline
            ))
    );
    assert_eq!(engine.handle.usage().headless_contexts.used, 0);
    assert_eq!(engine.handle.usage().heap_bytes.used, 0);
}

#[test]
fn deadline_blocks_queued_completions_and_host_events_before_the_context_turn() {
    for queue_task in [false, true] {
        let clock = Arc::new(ManualClock::new());
        let offer = Offer::default();
        offer.set(bundle_bg("app"));
        let log = HeadlessLog::default();
        let obs = Arc::new(SdkLog::default());
        let (mut engine, _) = build_engine(
            Limits::default(),
            None,
            log.clone(),
            obs.clone(),
            clock.clone(),
            offer,
        );
        let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");
        let mut request = HeadlessRequest::new(bundle, env())
            .deadline_ms(10)
            .channel("sync");
        if queue_task {
            request = request.input(Value::Str("queue-task".into()));
        }
        let id = engine.handle.start_headless(request).expect("start");
        engine.turn();
        if queue_task {
            assert!(engine.handle.worker_stats().pending_bytes.used > 0);
        }
        engine
            .handle
            .send_host_event(HostEvent::new("sync", Value::Null))
            .expect("send");
        clock.advance(10);
        assert_eq!(engine.settle(), Next::Idle);
        assert!(log.task_results.lock().expect("tasks").is_empty());
        assert!(log.received_data.lock().expect("data").is_empty());
        assert_eq!(engine.handle.host_event_stats().delivered, 0);
        assert_eq!(engine.handle.worker_stats().pending_bytes.used, 0);
        assert_eq!(engine.handle.usage().headless_contexts.used, 0);
        assert!(
            obs.lifecycle
                .lock()
                .expect("events")
                .iter()
                .any(|event| matches!(
                    event, LifecycleEvent::HeadlessFailed { context, fault }
                    if *context == id.context && fault.code == FaultCode::Deadline
                ))
        );
    }
}

#[test]
fn deadline_rechecked_between_host_event_callbacks_in_one_drain() {
    let clock = Arc::new(ManualClock::new());
    let offer = Offer::default();
    offer.set(bundle_bg("app"));
    let log = HeadlessLog {
        advance_on_data: Some(clock.clone()),
        ..HeadlessLog::default()
    };
    let (mut engine, _) = build_engine(
        Limits::default(),
        None,
        log.clone(),
        Arc::default(),
        clock,
        offer,
    );
    let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");
    engine
        .handle
        .start_headless(
            HeadlessRequest::new(bundle, env())
                .deadline_ms(10)
                .channel("sync"),
        )
        .expect("start");
    for _ in 0..2 {
        engine
            .handle
            .send_host_event(HostEvent::new("sync", Value::Null))
            .expect("send");
    }
    assert_eq!(engine.settle(), Next::Idle);
    assert_eq!(log.received_data.lock().expect("data").len(), 1);
    assert_eq!(engine.handle.host_event_stats().delivered, 1);
    assert_eq!(
        *log.late_calls.lock().expect("calls"),
        [Err(FaultCode::Deadline)]
    );
    assert_eq!(engine.handle.usage().headless_contexts.used, 0);
}

#[test]
fn concurrent_ui_and_headless_contexts_share_host_heap_ceiling() {
    const MIB: usize = 1024 * 1024;
    let limits = Limits {
        host_heap_bytes: 20 * MIB,
        ui_contexts: 2,
        headless_contexts: 2,
        ui_heap_bytes: 8 * MIB,
        headless_heap_bytes: 6 * MIB,
        ..Limits::default()
    };
    let clock = Arc::new(ManualClock::new());
    let offer = Offer::default();
    offer.set(bundle_bg("app"));

    let log = HeadlessLog::default();
    let sdk_obs = Arc::new(SdkLog::default());
    let (mut engine, _) = build_engine(limits, Some(controls()), log, sdk_obs, clock, offer);
    let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");

    let ui1 = engine
        .handle
        .mount(MountRequest {
            surface: SurfaceId(1),
            kind: MountKind::Ui,
            bundle: bundle.clone(),
            env: env(),
            input: None,
        })
        .expect("ui1");
    let ui2 = engine
        .handle
        .mount(MountRequest {
            surface: SurfaceId(2),
            kind: MountKind::Ui,
            bundle: bundle.clone(),
            env: env(),
            input: None,
        })
        .expect("ui2");
    engine.settle();
    assert_eq!(engine.handle.usage().heap_bytes.used, 16 * MIB);

    // 16 + 6 > 20 MiB -> refused by shared host_heap_bytes ceiling, even though headless slot is free!
    assert_eq!(
        engine
            .handle
            .start_headless(HeadlessRequest::new(bundle.clone(), env())),
        Err(Refused::Full)
    );
    assert_eq!(engine.handle.usage().headless_contexts.used, 0);

    // Dispose one UI mount (8 MiB remaining) -> now TWO headless contexts fit (8 + 6 + 6 = 20 MiB exact!).
    engine.handle.dispose(ui2).expect("dispose ui2");
    engine.settle();
    assert_eq!(engine.handle.usage().heap_bytes.used, 8 * MIB);

    let h1 = engine
        .handle
        .start_headless(HeadlessRequest::new(bundle.clone(), env()))
        .expect("h1");
    let h2 = engine
        .handle
        .start_headless(HeadlessRequest::new(bundle.clone(), env()))
        .expect("h2");
    engine.settle();
    assert_eq!(engine.handle.usage().heap_bytes.used, 20 * MIB);
    assert_eq!(engine.handle.usage().heap_bytes.peak, 20 * MIB);

    // UI mount is now refused because the shared 20 MiB ceiling is full.
    assert_eq!(
        engine.handle.mount(MountRequest {
            surface: SurfaceId(3),
            kind: MountKind::Ui,
            bundle,
            env: env(),
            input: None,
        }),
        Err(Refused::Full)
    );

    // Dispose all -> exact zero.
    engine.handle.dispose(ui1).expect("dispose ui1");
    engine.handle.dispose_headless(h1).expect("dispose h1");
    engine.handle.dispose_headless(h2).expect("dispose h2");
    engine.settle();
    let usage = engine.handle.usage();
    assert_eq!(usage.heap_bytes.used, 0);
    assert_eq!(usage.ui_contexts.used, 0);
    assert_eq!(usage.headless_contexts.used, 0);
}

#[test]
fn headless_enter_preserves_primary_vm_fault_when_deadline_also_elapsed() {
    let clock = Arc::new(ManualClock::new());
    let offer = Offer::default();
    offer.set(bundle_bg("app"));

    let log = HeadlessLog {
        advance_on_data: Some(clock.clone()),
        ..HeadlessLog::default()
    };
    let sdk_obs = Arc::new(SdkLog::default());
    let (mut engine, _) = build_engine(Limits::default(), None, log, sdk_obs.clone(), clock, offer);
    let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");

    let req = HeadlessRequest::new(bundle, env())
        .input(Value::Str("fail-after-deadline".to_owned()))
        .deadline_ms(10);
    engine.handle.start_headless(req).expect("start headless");
    engine.settle();

    let faults = sdk_obs.faults.lock().expect("faults");
    assert_eq!(faults.len(), 1, "expected one primary fault: {faults:?}");
    assert_eq!(
        faults[0].code,
        FaultCode::Script,
        "primary VM fault must not be overwritten by Deadline"
    );
}
