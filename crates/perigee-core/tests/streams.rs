//! Deterministic tests for owner-bound `State` and `Ordered` streams, shared producers, session
//! retirement, fault-isolated observers and 1,000 headless mount/dispose leak checks.

#![forbid(unsafe_code)]

mod common;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use common::*;
use perigee_builtins::Components;
use perigee_core::*;
use perigee_sdk::limits::Limits;
use perigee_sdk::{
    Call, CancelFlag, ContextScope, LifecycleEvent, Module, ModuleFactory, Observer as SdkObserver,
    PendingWork, Plugin, PluginError, Registrar, Reply, SDK_VERSION, StreamControl,
    StreamSendError, StreamSender, StreamUpdate, Subscription,
};
use perigee_test::{FakeFactory, ManualClock, Script};
use perigee_types::error::{FaultCode, Phase};
use perigee_types::schema::Platform;
use perigee_types::{
    Fault, ModuleFault, ModuleLimits, ModuleOpSpec, ModuleSpec, OpId, OpMode, OwnerId, SessionGen,
    StreamId, StreamMode, SurfaceId, Value, Version, VersionRange,
};
use perigee_vm::{Host, HostError, ModuleCallOutcome, ScriptInput, StreamEvent, VmConfig, VmFault};

struct RecordedControl {
    cancels: Arc<AtomicUsize>,
    snapshot_requests: Arc<AtomicUsize>,
}

impl StreamControl for RecordedControl {
    fn cancel(&mut self) {
        self.cancels.fetch_add(1, Ordering::AcqRel);
    }

    fn request_snapshot(&mut self) {
        self.snapshot_requests.fetch_add(1, Ordering::AcqRel);
    }
}

struct CapturedStream {
    sender: StreamSender,
    cancel: CancelFlag,
    cancels: Arc<AtomicUsize>,
    snapshot_requests: Arc<AtomicUsize>,
}

struct StreamModuleFactory {
    spec: ModuleSpec,
    initial: Option<(u64, Value)>,
    streams: Arc<Mutex<Vec<CapturedStream>>>,
}

impl StreamModuleFactory {
    fn state(
        name: &'static str,
        initial: Option<(u64, Value)>,
        limits: ModuleLimits,
        grants: Vec<String>,
    ) -> Self {
        let mut op = ModuleOpSpec::new(1, "watch", OpMode::Stream(StreamMode::State));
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
                ops: vec![op, ModuleOpSpec::new(2, "deferred_noop", OpMode::Async)],
                limits,
            },
            initial,
            streams: Arc::default(),
        }
    }

    fn ordered(name: &'static str, limits: ModuleLimits, grants: Vec<String>) -> Self {
        let mut op = ModuleOpSpec::new(1, "events", OpMode::Stream(StreamMode::Ordered));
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
                limits,
            },
            initial: None,
            streams: Arc::default(),
        }
    }
}

struct StreamModuleInstance {
    mode: StreamMode,
    initial: Option<(u64, Value)>,
    streams: Arc<Mutex<Vec<CapturedStream>>>,
}

impl Module for StreamModuleInstance {
    fn call(&mut self, _cx: &mut Call<'_>, op: OpId, _args: Value) -> Result<Reply, ModuleFault> {
        if op.0 == 2 {
            return Ok(Reply::Pending(PendingWork::deferred(
                |responder, exit_guard, _cancel| {
                    let _ = responder.deliver_ok(Value::Bool(true));
                    drop(exit_guard);
                    Ok(())
                },
            )));
        }
        let streams = self.streams.clone();
        let connect = move |sender: StreamSender, cancel: CancelFlag| -> Box<dyn StreamControl> {
            let cancels = Arc::new(AtomicUsize::new(0));
            let snapshot_requests = Arc::new(AtomicUsize::new(0));
            streams.lock().expect("streams").push(CapturedStream {
                sender,
                cancel,
                cancels: cancels.clone(),
                snapshot_requests: snapshot_requests.clone(),
            });
            Box::new(RecordedControl {
                cancels,
                snapshot_requests,
            })
        };
        let sub = match self.mode {
            StreamMode::State => Subscription::state(self.initial.clone(), connect),
            StreamMode::Ordered => Subscription::ordered(connect),
        };
        Ok(Reply::Stream(sub))
    }
}

impl ModuleFactory for StreamModuleFactory {
    fn spec(&self) -> &ModuleSpec {
        &self.spec
    }

    fn open(&self, _scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        let mode = match self.spec.ops[0].mode {
            OpMode::Stream(mode) => mode,
            _ => unreachable!(),
        };
        Ok(Box::new(StreamModuleInstance {
            mode,
            initial: self.initial.clone(),
            streams: self.streams.clone(),
        }))
    }
}

struct StreamPlugin {
    id: &'static str,
    factories: Vec<Arc<dyn ModuleFactory>>,
    observers: Vec<Arc<dyn SdkObserver>>,
}

impl Plugin for StreamPlugin {
    fn id(&self) -> &str {
        self.id
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar<'_>) -> Result<(), PluginError> {
        for factory in &self.factories {
            registrar.module(factory.clone());
        }
        for observer in &self.observers {
            registrar.observer(observer.clone());
        }
        Ok(())
    }
}

enum StreamCmd {
    OpenOwner {
        parent: OwnerId,
        out: Arc<Mutex<Option<OwnerId>>>,
    },
    ReleaseOwner(OwnerId),
    Call {
        owner: OwnerId,
        module: &'static str,
        op: OpId,
    },
    CloseStream(StreamId),
    RequestSnapshot(StreamId),
}

type EventLog = Arc<Mutex<Vec<(StreamId, OwnerId, StreamEvent)>>>;

type During = Box<dyn FnMut() + Send>;
type Work = (Arc<ManualClock>, u64);

#[derive(Clone, Default)]
struct Harness {
    cmds: Arc<Mutex<Vec<StreamCmd>>>,
    outcomes: Arc<Mutex<Vec<Result<ModuleCallOutcome, HostError>>>>,
    events: EventLog,
    resolved: Arc<AtomicUsize>,
    /// Runs inside every stream dispatch.
    during: Arc<Mutex<Option<During>>>,
    /// Time that every stream and task dispatch takes.
    work: Arc<Mutex<Option<Work>>>,
}

impl Harness {
    fn spend(&self) {
        if let Some((clock, ms)) = &*self.work.lock().expect("work") {
            clock.work(*ms);
        }
    }

    fn push(&self, cmd: StreamCmd) {
        self.cmds.lock().expect("cmds").push(cmd);
    }

    fn take_outcomes(&self) -> Vec<Result<ModuleCallOutcome, HostError>> {
        std::mem::take(&mut *self.outcomes.lock().expect("outcomes"))
    }

    fn take_events(&self) -> Vec<(StreamId, OwnerId, StreamEvent)> {
        std::mem::take(&mut *self.events.lock().expect("events"))
    }
}

struct StreamScript {
    harness: Harness,
}

impl Script for StreamScript {
    fn dispatch(&mut self, input: &ScriptInput, host: &mut dyn Host) -> Result<(), VmFault> {
        match input {
            ScriptInput::Data(_) => {
                let cmds: Vec<_> = std::mem::take(&mut *self.harness.cmds.lock().expect("cmds"));
                for cmd in cmds {
                    match cmd {
                        StreamCmd::OpenOwner { parent, out } => {
                            let id = host.open_owner(parent).expect("open owner");
                            *out.lock().expect("out") = Some(id);
                        }
                        StreamCmd::ReleaseOwner(owner) => {
                            host.release_owner(owner).expect("release owner");
                        }
                        StreamCmd::Call { owner, module, op } => {
                            let res = host.call_module(owner, module, op, Value::Null, None);
                            self.harness.outcomes.lock().expect("out").push(res);
                        }
                        StreamCmd::CloseStream(stream) => host.close_stream(stream),
                        StreamCmd::RequestSnapshot(stream) => host.request_stream_snapshot(stream),
                    }
                }
            }
            ScriptInput::StreamUpdate {
                stream,
                owner,
                event,
            } => {
                self.harness.spend();
                if let Some(during) = &mut *self.harness.during.lock().expect("during") {
                    during();
                }
                self.harness
                    .events
                    .lock()
                    .expect("events")
                    .push((*stream, *owner, event.clone()));
            }
            ScriptInput::TaskResolved { .. } => {
                self.harness.spend();
                self.harness.resolved.fetch_add(1, Ordering::AcqRel);
            }
            _ => {}
        }
        Ok(())
    }
}

fn bundle_with(id: &str, modules: &[&str]) -> perigee_types::pack::Candidate {
    pack_with(id, |manifest| {
        for module in modules {
            manifest
                .modules
                .insert((*module).to_owned(), "1.0..2.0".parse().expect("range"));
        }
    })
}

fn build_stream_engine(
    limits: Limits,
    plugin: StreamPlugin,
    harness: Harness,
    clock: Arc<ManualClock>,
    offer: Offer,
) -> Manual {
    let admission = Admission::new(limits).expect("limits");
    let world = World::sharing(admission);
    let factory = FakeFactory::new(move |_cfg: &VmConfig| {
        Ok(Box::new(StreamScript {
            harness: harness.clone(),
        }) as Box<dyn Script>)
    });
    EngineBuilder::new(EngineConfig {
        admission: world.admission.clone(),
        platform: Platform::Android,
        renderer: Some(controls()),
        debug: true,
    })
    .vm_factory(factory)
    .plugin(Components)
    .plugin(offer)
    .plugin(plugin)
    .provider("@test/offer")
    .allow_grants("app", ["session"])
    .text_port(world.text.clone())
    .batch_sink(world.sink.clone())
    .observer(world.events.clone())
    .clock(clock)
    .build()
    .expect("engine")
    .manual()
}

#[test]
fn state_stream_coalesces_10000_snapshots_resyncs_patch_gap_and_cancels_once() {
    let clock = Arc::new(ManualClock::new());
    let offer = Offer::default();
    offer.set(bundle_with("app", &["@test/state"]));

    let limits = ModuleLimits {
        max_queue_bytes: 16 * 1024,
        ..ModuleLimits::default()
    };
    let factory = Arc::new(StreamModuleFactory::state(
        "@test/state",
        Some((1, Value::Str("initial".to_owned()))),
        limits,
        vec![],
    ));
    let plugin = StreamPlugin {
        id: "@test/stream-plugin",
        factories: vec![factory.clone()],
        observers: vec![],
    };

    let harness = Harness::default();
    let mut engine = build_stream_engine(Limits::default(), plugin, harness.clone(), clock, offer);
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

    // Open a child owner and subscribe on it.
    let child_out = Arc::new(Mutex::new(None));
    harness.push(StreamCmd::OpenOwner {
        parent: OwnerId(0),
        out: child_out.clone(),
    });
    engine.handle.update_input(mount, Value::Null).expect("run");
    engine.settle();
    let child = child_out.lock().expect("child").expect("id");

    harness.push(StreamCmd::Call {
        owner: child,
        module: "@test/state",
        op: OpId(1),
    });
    engine.handle.update_input(mount, Value::Null).expect("run");
    engine.settle();
    let outcomes = harness.take_outcomes();
    let Ok(ModuleCallOutcome::Stream { id, mode, initial }) = &outcomes[0] else {
        panic!("expected stream outcome");
    };
    let stream_id = *id;
    assert_eq!(*mode, StreamMode::State);
    assert_eq!(*initial, Some((1, Value::Str("initial".to_owned()))));
    assert_eq!(engine.handle.stream_stats().active_streams, 1);

    let sender = factory.streams.lock().expect("s")[0].sender.clone();
    let cancels = factory.streams.lock().expect("s")[0].cancels.clone();
    let snap_reqs = factory.streams.lock().expect("s")[0]
        .snapshot_requests
        .clone();

    // Push 10,000 snapshots while the reader is paused!
    for v in 2..=10_001_u64 {
        sender
            .try_send(StreamUpdate::Snapshot {
                version: v,
                value: Value::Str(format!("snap-{v}")),
            })
            .expect("coalesced snapshot always fits");
    }
    assert!(engine.handle.stream_stats().buffered_bytes.peak <= limits.max_queue_bytes);

    // One settle converges straight to the newest snapshot (10,001).
    engine.settle();
    let events = harness.take_events();
    assert_eq!(events.len(), 1);
    assert_eq!(
        events[0],
        (
            stream_id,
            child,
            StreamEvent::Snapshot {
                version: 10_001,
                value: Value::Str("snap-10001".to_owned())
            }
        )
    );

    // Matching patch advances cleanly.
    sender
        .try_send(StreamUpdate::Patch {
            base: 10_001,
            version: 10_002,
            value: Value::Str("patch-1".to_owned()),
        })
        .expect("patch fits");
    engine.settle();
    let events = harness.take_events();
    assert_eq!(
        events,
        vec![(
            stream_id,
            child,
            StreamEvent::Patch {
                base: 10_001,
                version: 10_002,
                value: Value::Str("patch-1".to_owned()),
            }
        )]
    );

    // Base-version mismatch does NOT deliver broken patch; requests snapshot resync!
    sender
        .try_send(StreamUpdate::Patch {
            base: 9_000,
            version: 10_003,
            value: Value::Str("broken-patch".to_owned()),
        })
        .expect("mismatch handled via resync");
    assert!(sender.snapshot_requested());
    engine.settle();
    assert!(harness.take_events().is_empty(), "broken patch dropped");
    assert_eq!(snap_reqs.load(Ordering::Acquire), 1);

    // Explicit script-side snapshot request also hits control.request_snapshot().
    harness.push(StreamCmd::RequestSnapshot(stream_id));
    engine.handle.update_input(mount, Value::Null).expect("run");
    engine.settle();
    assert_eq!(snap_reqs.load(Ordering::Acquire), 2);
    assert!(sender.take_snapshot_request());
    assert!(!sender.snapshot_requested());

    // Resync snapshot succeeds and clears error state.
    sender
        .try_send(StreamUpdate::Snapshot {
            version: 10_010,
            value: Value::Str("resynced".to_owned()),
        })
        .expect("resync");
    engine.settle();
    assert_eq!(
        harness.take_events(),
        vec![(
            stream_id,
            child,
            StreamEvent::Snapshot {
                version: 10_010,
                value: Value::Str("resynced".to_owned()),
            }
        )]
    );

    // Recoverable RefreshError surfaces live without closing the subscription.
    sender
        .try_send(StreamUpdate::RefreshError(ModuleFault::unavailable(
            "temporary offline",
        )))
        .expect("refresh error");
    engine.settle();
    let events = harness.take_events();
    assert_eq!(events.len(), 1);
    assert!(matches!(
        events[0].2,
        StreamEvent::RefreshError(Fault {
            code: FaultCode::Unavailable,
            phase: Phase::Subscription,
            ..
        })
    ));
    assert!(!sender.is_closed());
    sender
        .try_send(StreamUpdate::Snapshot {
            version: 10_011,
            value: Value::Str("recovered".to_owned()),
        })
        .expect("still open after refresh error");
    engine.settle();
    assert_eq!(harness.take_events().len(), 1);

    // Releasing the owner calls control.cancel() EXACTLY ONCE and retires sender.
    harness.push(StreamCmd::ReleaseOwner(child));
    engine.handle.update_input(mount, Value::Null).expect("run");
    engine.settle();
    assert_eq!(cancels.load(Ordering::Acquire), 1);
    assert!(sender.is_closed());
    assert_eq!(
        sender.try_send(StreamUpdate::Snapshot {
            version: 10_012,
            value: Value::Null,
        }),
        Err(StreamSendError::Closed)
    );

    // Disposing the mount must NOT invoke cancel() a second time.
    engine.handle.dispose(mount).expect("dispose");
    engine.settle();
    assert_eq!(cancels.load(Ordering::Acquire), 1);
    let stats = engine.handle.stream_stats();
    assert_eq!(stats.active_streams, 0);
    assert_eq!(stats.buffered_bytes.used, 0);
}

#[test]
fn ordered_stream_delivers_100_identical_items_and_fails_visibly_on_overflow() {
    let clock = Arc::new(ManualClock::new());
    let offer = Offer::default();
    offer.set(bundle_with("app", &["@test/ordered", "@test/small"]));

    let big = Arc::new(StreamModuleFactory::ordered(
        "@test/ordered",
        ModuleLimits {
            max_queue_items: 128,
            ..ModuleLimits::default()
        },
        vec![],
    ));
    let small = Arc::new(StreamModuleFactory::ordered(
        "@test/small",
        ModuleLimits {
            max_queue_items: 4,
            ..ModuleLimits::default()
        },
        vec![],
    ));
    let plugin = StreamPlugin {
        id: "@test/ord-plugin",
        factories: vec![big.clone(), small.clone()],
        observers: vec![],
    };

    let harness = Harness::default();
    let mut engine = build_stream_engine(Limits::default(), plugin, harness.clone(), clock, offer);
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

    harness.push(StreamCmd::Call {
        owner: OwnerId(0),
        module: "@test/ordered",
        op: OpId(1),
    });
    harness.push(StreamCmd::Call {
        owner: OwnerId(0),
        module: "@test/small",
        op: OpId(1),
    });
    engine.handle.update_input(mount, Value::Null).expect("run");
    engine.settle();
    let _ = harness.take_outcomes();

    let big_sender = big.streams.lock().expect("b")[0].sender.clone();
    for _ in 0..100 {
        big_sender
            .try_send(StreamUpdate::Item(Value::Str("dup".to_owned())))
            .expect("100 items fit in 128-slot queue");
    }
    engine.settle();
    let events = harness.take_events();
    assert_eq!(events.len(), 1);
    let StreamEvent::Items(items) = &events[0].2 else {
        panic!("expected Items");
    };
    assert_eq!(items.len(), 100);
    assert!(items.iter().all(|v| *v == Value::Str("dup".to_owned())));

    // Now overflow the 4-item ordered stream!
    let small_sender = small.streams.lock().expect("s")[0].sender.clone();
    let small_cancels = small.streams.lock().expect("s")[0].cancels.clone();
    for i in 0..4 {
        small_sender
            .try_send(StreamUpdate::Item(Value::Number(i as f64)))
            .expect("fits");
    }
    assert_eq!(
        small_sender.try_send(StreamUpdate::Item(Value::Number(4.0))),
        Err(StreamSendError::Full)
    );
    engine.settle();

    let events = harness.take_events();
    assert!(events.iter().any(|(_, _, ev)| matches!(
        ev,
        StreamEvent::Closed(Some(Fault {
            code: FaultCode::Limit,
            phase: Phase::Subscription,
            ..
        }))
    )));
    assert_eq!(small_cancels.load(Ordering::Acquire), 1);
    assert_eq!(engine.handle.stream_stats().overflowed_streams, 1);

    // Clean shutdown of surviving stream.
    engine.handle.dispose(mount).expect("dispose");
    engine.settle();
    assert_eq!(small_cancels.load(Ordering::Acquire), 1);
    let stats = engine.handle.stream_stats();
    assert_eq!(stats.active_streams, 0);
    assert_eq!(stats.buffered_bytes.used, 0);
}

/// A producer with its own thread slows down instead of losing the stream.
#[test]
fn a_blocking_producer_waits_for_the_script_and_ends_with_its_stream() {
    let offer = Offer::default();
    offer.set(bundle_with("app", &["@test/ordered"]));
    let limits = ModuleLimits {
        max_queue_items: 4,
        max_queue_bytes: 2_048,
        ..ModuleLimits::default()
    };
    let factory = Arc::new(StreamModuleFactory::ordered(
        "@test/ordered",
        limits,
        vec![],
    ));
    let plugin = StreamPlugin {
        id: "@test/stream-plugin",
        factories: vec![factory.clone()],
        observers: vec![],
    };
    let harness = Harness::default();
    let clock = Arc::new(ManualClock::new());
    let mut engine = build_stream_engine(Limits::default(), plugin, harness.clone(), clock, offer);
    let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");
    let request = MountRequest {
        surface: SurfaceId(1),
        kind: MountKind::Ui,
        bundle,
        env: env(),
        input: None,
    };
    let mount = engine.handle.mount(request).expect("mount");
    harness.push(StreamCmd::Call {
        owner: OwnerId(0),
        module: "@test/ordered",
        op: OpId(1),
    });
    engine.handle.update_input(mount, Value::Null).expect("run");
    engine.settle();
    let sender = factory.streams.lock().expect("s")[0].sender.clone();

    let huge = StreamUpdate::Item(Value::Str("x".repeat(3_000)));
    assert_eq!(sender.send_blocking(huge), Err(StreamSendError::TooLarge));
    assert!(!sender.is_closed(), "one refused item keeps the stream");

    let producer = {
        let sender = sender.clone();
        std::thread::spawn(move || {
            for n in 0..200 {
                // Either limit is reached long before the end.
                let text = format!("{n:0width$}", width = if n % 2 == 0 { 8 } else { 600 });
                sender.send_blocking(StreamUpdate::Item(Value::Str(text)))?;
            }
            Ok::<_, StreamSendError>(())
        })
    };
    let mut seen = Vec::new();
    while seen.len() < 200 {
        let finished = producer.is_finished();
        engine.settle();
        for (_, _, event) in harness.take_events() {
            let StreamEvent::Items(items) = event else {
                panic!("the stream ended early: {event:?}");
            };
            seen.extend(items.iter().map(|item| match item {
                Value::Str(text) => text.parse::<usize>().expect("a number"),
                other => panic!("unexpected {other:?}"),
            }));
        }
        assert!(
            !finished || seen.len() == 200,
            "only {} arrived",
            seen.len()
        );
        std::thread::yield_now();
    }
    assert_eq!(seen, (0..200).collect::<Vec<_>>());
    assert_eq!(producer.join().expect("producer"), Ok(()));
    let stats = engine.handle.stream_stats();
    assert_eq!(stats.overflowed_streams, 0);
    assert!(stats.buffered_bytes.peak <= limits.max_queue_bytes);

    // Nobody reads any more, so the producer fills the queue and waits.
    let producer = std::thread::spawn(move || {
        while sender
            .send_blocking(StreamUpdate::Item(Value::Null))
            .is_ok()
        {}
    });
    while engine.handle.stream_stats().buffered_bytes.used == 0 {
        std::thread::yield_now();
    }
    engine.handle.dispose(mount).expect("dispose");
    engine.settle();
    producer
        .join()
        .expect("the end of the stream ends the wait");
    assert_eq!(engine.handle.stream_stats().buffered_bytes.used, 0);
}

#[test]
fn shared_producer_two_consumers_close_one_and_retire_session_zero_leaks() {
    let clock = Arc::new(ManualClock::new());
    let offer = Offer::default();
    offer.set(pack_with("app", |manifest| {
        manifest
            .modules
            .insert("@test/feed".to_owned(), "1.0..2.0".parse().expect("range"));
        manifest.grants.push("session".to_owned());
    }));

    let feed = Arc::new(StreamModuleFactory::state(
        "@test/feed",
        Some((1, Value::Str("init".to_owned()))),
        ModuleLimits::default(),
        vec!["session".to_owned()],
    ));
    let plugin = StreamPlugin {
        id: "@test/feed-plugin",
        factories: vec![feed.clone()],
        observers: vec![],
    };

    let harness = Harness::default();
    let mut engine = build_stream_engine(Limits::default(), plugin, harness.clone(), clock, offer);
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

    harness.push(StreamCmd::Call {
        owner: OwnerId(0),
        module: "@test/feed",
        op: OpId(1),
    });
    engine.handle.update_input(m1, Value::Null).expect("m1");
    engine.settle();
    let Ok(ModuleCallOutcome::Stream { id: s1, .. }) = harness.take_outcomes()[0] else {
        panic!("expected stream 1");
    };

    harness.push(StreamCmd::Call {
        owner: OwnerId(0),
        module: "@test/feed",
        op: OpId(1),
    });
    engine.handle.update_input(m2, Value::Null).expect("m2");
    engine.settle();
    let _ = harness.take_outcomes();

    let (sender1, cancels1, sender2, cancels2) = {
        let guard = feed.streams.lock().expect("streams");
        assert_eq!(guard.len(), 2);
        (
            guard[0].sender.clone(),
            guard[0].cancels.clone(),
            guard[1].sender.clone(),
            guard[1].cancels.clone(),
        )
    };

    // Close stream 1 on m1: stream 1 cancels once, stream 2 continues uninterrupted!
    harness.push(StreamCmd::CloseStream(s1));
    engine.handle.update_input(m1, Value::Null).expect("m1");
    engine.settle();
    assert_eq!(cancels1.load(Ordering::Acquire), 1);
    assert!(sender1.is_closed());
    assert_eq!(cancels2.load(Ordering::Acquire), 0);

    sender2
        .try_send(StreamUpdate::Snapshot {
            version: 2,
            value: Value::Str("still-live".to_owned()),
        })
        .expect("consumer 2 still open");
    engine.settle();
    let events = harness.take_events();
    assert_eq!(events.len(), 1);
    assert_eq!(
        events[0].2,
        StreamEvent::Snapshot {
            version: 2,
            value: Value::Str("still-live".to_owned())
        }
    );

    // Replace session: retires stream 2 cleanly and drains late events with zero leaks.
    engine
        .handle
        .replace_session(SessionGen(1))
        .expect("replace session");
    engine.settle();
    assert_eq!(cancels2.load(Ordering::Acquire), 1);
    assert!(sender2.is_closed());
    assert_eq!(
        sender2.try_send(StreamUpdate::Snapshot {
            version: 3,
            value: Value::Str("late".to_owned()),
        }),
        Err(StreamSendError::Closed)
    );
    let events = harness.take_events();
    assert_eq!(events.len(), 1);
    assert!(matches!(
        events[0].2,
        StreamEvent::Closed(Some(Fault {
            code: FaultCode::Cancelled,
            ..
        }))
    ));

    engine.handle.dispose(m1).expect("dispose m1");
    engine.handle.dispose(m2).expect("dispose m2");
    engine.settle();
    assert_eq!(cancels1.load(Ordering::Acquire), 1);
    assert_eq!(cancels2.load(Ordering::Acquire), 1);
    assert_eq!(engine.handle.stream_stats().active_streams, 0);
    assert_eq!(engine.handle.stream_stats().buffered_bytes.used, 0);
}

#[test]
fn failing_observer_and_duplicate_fault_flood_stay_bounded_without_private_leaks() {
    struct PanickingObserver;
    impl SdkObserver for PanickingObserver {
        fn id(&self) -> &str {
            "@test/panicking-observer"
        }
        fn on_fault(&self, _fault: Fault) {
            panic!("PRIVATE_OBSERVER_SECRET_42");
        }
        fn on_lifecycle(&self, _event: LifecycleEvent) {
            panic!("PRIVATE_LIFECYCLE_SECRET_42");
        }
    }

    #[derive(Default)]
    struct GoodObserver {
        faults: Mutex<Vec<Fault>>,
        lifecycle: Mutex<Vec<LifecycleEvent>>,
    }
    impl SdkObserver for GoodObserver {
        fn id(&self) -> &str {
            "@test/good-observer"
        }
        fn on_fault(&self, fault: Fault) {
            self.faults.lock().expect("f").push(fault);
        }
        fn on_lifecycle(&self, event: LifecycleEvent) {
            self.lifecycle.lock().expect("l").push(event);
        }
    }

    let clock = Arc::new(ManualClock::new());
    let offer = Offer::default();
    offer.set(bundle_with("app", &["@test/state"]));

    let state = Arc::new(StreamModuleFactory::state(
        "@test/state",
        Some((1, Value::Null)),
        ModuleLimits::default(),
        vec![],
    ));
    let good = Arc::new(GoodObserver::default());
    let plugin = StreamPlugin {
        id: "@test/obs-plugin",
        factories: vec![state.clone()],
        observers: vec![Arc::new(PanickingObserver), good.clone()],
    };

    let harness = Harness::default();
    let mut engine = build_stream_engine(
        Limits::default(),
        plugin,
        harness.clone(),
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

    harness.push(StreamCmd::Call {
        owner: OwnerId(0),
        module: "@test/state",
        op: OpId(1),
    });
    engine.handle.update_input(mount, Value::Null).expect("run");
    engine.settle();
    let _ = harness.take_outcomes();

    let sender = state.streams.lock().expect("s")[0].sender.clone();
    // Flood 50 duplicate RefreshErrors in the same 1s window.
    for _ in 0..50 {
        sender
            .try_send(StreamUpdate::RefreshError(ModuleFault::unavailable(
                "offline",
            )))
            .expect("send");
        engine.settle();
    }

    let obs_stats = engine.handle.observer_stats();
    assert_eq!(
        obs_stats.fault_reports, 8,
        "duplicate flood capped per window"
    );
    assert_eq!(obs_stats.suppressed_faults, 42);
    assert!(obs_stats.observer_panics >= 8);
    assert_eq!(good.faults.lock().expect("f").len(), 8);

    // Advance window by 1000ms -> reporting resumes!
    clock.advance(1_000);
    sender
        .try_send(StreamUpdate::RefreshError(ModuleFault::unavailable(
            "offline",
        )))
        .expect("send");
    engine.settle();
    assert_eq!(good.faults.lock().expect("f").len(), 9);

    // Stream still recovers and delivers updates despite the panicking observer!
    let _ = harness.take_events();
    sender
        .try_send(StreamUpdate::Snapshot {
            version: 2,
            value: Value::Str("recovered".to_owned()),
        })
        .expect("send");
    engine.settle();
    assert_eq!(harness.take_events().len(), 1);

    // Zero private strings ever enter Fault or LifecycleEvent.
    for fault in good.faults.lock().expect("f").iter() {
        let msg = fault.safe_message();
        assert!(!msg.contains("PRIVATE_"));
    }
    for lc in good.lifecycle.lock().expect("l").iter() {
        let dbg = format!("{lc:?}");
        assert!(!dbg.contains("PRIVATE_"));
    }
}

#[test]
fn thousand_headless_mount_dispose_cycles_return_all_resources_to_zero() {
    let clock = Arc::new(ManualClock::new());
    let offer = Offer::default();
    offer.set(bundle_with("headless-app", &["@test/state"]));

    let state = Arc::new(StreamModuleFactory::state(
        "@test/state",
        Some((1, Value::Str("ok".to_owned()))),
        ModuleLimits::default(),
        vec![],
    ));
    let plugin = StreamPlugin {
        id: "@test/cycle-plugin",
        factories: vec![state.clone()],
        observers: vec![],
    };

    let harness = Harness::default();
    let mut engine = build_stream_engine(Limits::default(), plugin, harness.clone(), clock, offer);
    let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");

    for _ in 0..1_000 {
        // Open both a state stream and an inline deferred job inside each headless context.
        harness.push(StreamCmd::Call {
            owner: OwnerId(0),
            module: "@test/state",
            op: OpId(1),
        });
        harness.push(StreamCmd::Call {
            owner: OwnerId(0),
            module: "@test/state",
            op: OpId(2),
        });
        let id = engine
            .handle
            .start_headless(HeadlessRequest::new(bundle.clone(), env()).input(Value::Null))
            .expect("admit headless");
        engine.settle();
        let _ = harness.take_outcomes();
        let _ = harness.take_events();
        engine.handle.dispose_headless(id).expect("dispose");
        engine.settle();
    }

    // Verify EVERY single cancel callback fired once per cycle (1,000 streams -> 1,000 cancels).
    {
        let streams = state.streams.lock().expect("streams");
        assert_eq!(streams.len(), 1_000);
        for s in streams.iter() {
            assert!(s.cancel.is_cancelled());
            assert_eq!(s.cancels.load(Ordering::Acquire), 1);
            assert!(s.sender.is_closed());
        }
    }

    let usage = engine.handle.usage();
    assert_eq!(usage.headless_contexts.used, 0);
    assert_eq!(usage.heap_bytes.used, 0);
    assert_eq!(usage.queued_bytes.used, 0);

    let stream_stats = engine.handle.stream_stats();
    assert_eq!(stream_stats.active_streams, 0);
    assert_eq!(stream_stats.buffered_bytes.used, 0);
    assert_eq!(stream_stats.cancelled_streams, 1_000);

    let worker_stats = engine.handle.worker_stats();
    assert_eq!(worker_stats.active_jobs, 0);
    assert_eq!(worker_stats.active_deferred, 0);
    assert_eq!(worker_stats.pending_bytes.used, 0);
    assert_eq!(worker_stats.worker_slots.used, 0);
}

#[test]
fn stream_replacement_within_same_mount_isolates_old_stream_events() {
    let clock = Arc::new(ManualClock::new());
    let offer = Offer::default();
    offer.set(bundle_with("app", &["@test/state"]));

    let state = Arc::new(StreamModuleFactory::state(
        "@test/state",
        Some((1, Value::Str("v1".to_owned()))),
        ModuleLimits::default(),
        vec![],
    ));
    let plugin = StreamPlugin {
        id: "@test/replace-plugin",
        factories: vec![state.clone()],
        observers: vec![],
    };

    let harness = Harness::default();
    let mut engine = build_stream_engine(Limits::default(), plugin, harness.clone(), clock, offer);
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

    // Open stream 1 on OwnerId(0).
    harness.push(StreamCmd::Call {
        owner: OwnerId(0),
        module: "@test/state",
        op: OpId(1),
    });
    engine.handle.update_input(mount, Value::Null).expect("run");
    engine.settle();
    let Ok(ModuleCallOutcome::Stream { id: s1, .. }) = harness.take_outcomes()[0] else {
        panic!("expected stream 1");
    };
    let sender1 = state.streams.lock().expect("s")[0].sender.clone();
    let cancels1 = state.streams.lock().expect("s")[0].cancels.clone();

    // Queue an update on s1, then replace s1 with s2 in the same turn!
    sender1
        .try_send(StreamUpdate::Snapshot {
            version: 2,
            value: Value::Str("from-old-stream".to_owned()),
        })
        .expect("queued");
    harness.push(StreamCmd::CloseStream(s1));
    harness.push(StreamCmd::Call {
        owner: OwnerId(0),
        module: "@test/state",
        op: OpId(1),
    });
    engine.handle.update_input(mount, Value::Null).expect("run");
    engine.settle();
    let Ok(ModuleCallOutcome::Stream { id: s2, .. }) = harness.take_outcomes()[0] else {
        panic!("expected stream 2");
    };
    assert_ne!(s1, s2);
    assert_eq!(cancels1.load(Ordering::Acquire), 1);
    assert!(sender1.is_closed());
    assert_eq!(
        sender1.try_send(StreamUpdate::Snapshot {
            version: 3,
            value: Value::Str("late".to_owned()),
        }),
        Err(StreamSendError::Closed)
    );

    // Clear any pre-close event from s1 before testing s2.
    let _ = harness.take_events();
    let sender2 = state.streams.lock().expect("s")[1].sender.clone();
    sender2
        .try_send(StreamUpdate::Snapshot {
            version: 2,
            value: Value::Str("from-new-stream".to_owned()),
        })
        .expect("s2 open");
    engine.settle();
    let events = harness.take_events();
    assert_eq!(
        events,
        vec![(
            s2,
            OwnerId(0),
            StreamEvent::Snapshot {
                version: 2,
                value: Value::Str("from-new-stream".to_owned()),
            }
        )]
    );

    engine.handle.dispose(mount).expect("dispose");
    engine.settle();
    assert_eq!(engine.handle.stream_stats().active_streams, 0);
    assert_eq!(engine.handle.stream_stats().buffered_bytes.used, 0);
}

#[test]
fn subscriptions_and_buffered_updates_share_the_owning_plugins_budget() {
    use perigee_sdk::limits::PluginLimits;

    let offer = Offer::default();
    offer.set(bundle_with("app", &["@test/state", "@test/events"]));
    let module_limits = ModuleLimits {
        max_result_bytes: 256,
        ..ModuleLimits::default()
    };
    let state = Arc::new(StreamModuleFactory::state(
        "@test/state",
        None,
        module_limits,
        vec![],
    ));
    let events = Arc::new(StreamModuleFactory::ordered(
        "@test/events",
        module_limits,
        vec![],
    ));
    let plugin = StreamPlugin {
        id: "@test/bounded",
        factories: vec![state.clone(), events.clone()],
        observers: vec![],
    };
    let mut limits = Limits::default();
    limits.plugins.insert(
        plugin.id.into(),
        PluginLimits {
            subscriptions: 1,
            pending_bytes: 512,
            ..PluginLimits::default()
        },
    );
    let harness = Harness::default();
    let mut engine = build_stream_engine(
        limits,
        plugin,
        harness.clone(),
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
    for module in ["@test/state", "@test/events"] {
        harness.push(StreamCmd::Call {
            owner: OwnerId(0),
            module,
            op: OpId(1),
        });
    }
    engine.handle.update_input(mount, Value::Null).unwrap();
    engine.settle();
    let outcomes = harness.take_outcomes();
    assert!(outcomes[0].is_ok());
    assert_eq!(outcomes[1].as_ref().unwrap_err().code, FaultCode::Limit);
    assert!(events.streams.lock().unwrap().is_empty());
    let sender = state.streams.lock().unwrap()[0].sender.clone();
    let send = |capacity| {
        sender.try_send(StreamUpdate::Snapshot {
            version: 1,
            value: Value::Str(String::with_capacity(capacity)),
        })
    };
    send(400).unwrap();
    assert_eq!(send(600), Err(StreamSendError::Full));
    let current = engine.handle.plugin_usage("@test/bounded").unwrap();
    assert_eq!(current.subscriptions.used, 1);
    assert_eq!(current.subscriptions.refused, 1);
    assert_eq!(current.pending_bytes.used, size_of::<Value>() + 400);
    assert_eq!(current.pending_bytes.refused, 1);
    send(10).unwrap();
    assert_eq!(
        engine.handle.usage().plugins.pending_bytes.used,
        size_of::<Value>() + 10
    );
    engine.handle.dispose(mount).unwrap();
    engine.settle();
    let after = engine.handle.usage().plugins;
    assert_eq!((after.subscriptions.used, after.pending_bytes.used), (0, 0));
}

#[test]
fn state_snapshot_full_after_pending_patches_requests_resync() {
    use perigee_sdk::limits::PluginLimits;

    let offer = Offer::default();
    offer.set(bundle_with("app", &["@test/state-a", "@test/state-b"]));
    let module_limits = ModuleLimits {
        max_queue_bytes: 512,
        max_result_bytes: 128,
        ..ModuleLimits::default()
    };
    let state_a = Arc::new(StreamModuleFactory::state(
        "@test/state-a",
        Some((1, Value::Str("v1".to_owned()))),
        module_limits,
        vec![],
    ));
    let state_b = Arc::new(StreamModuleFactory::state(
        "@test/state-b",
        None,
        module_limits,
        vec![],
    ));
    let plugin = StreamPlugin {
        id: "@test/resync-plugin",
        factories: vec![state_a.clone(), state_b.clone()],
        observers: vec![],
    };
    let mut limits = Limits::default();
    limits.plugins.insert(
        plugin.id.into(),
        PluginLimits {
            subscriptions: 4,
            pending_bytes: 512,
            ..PluginLimits::default()
        },
    );
    let harness = Harness::default();
    let mut engine = build_stream_engine(
        limits,
        plugin,
        harness.clone(),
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

    for module in ["@test/state-a", "@test/state-b"] {
        harness.push(StreamCmd::Call {
            owner: OwnerId(0),
            module,
            op: OpId(1),
        });
    }
    engine.handle.update_input(mount, Value::Null).unwrap();
    engine.settle();
    let _ = harness.take_outcomes();

    let (sender_a, snapshot_requests_a) = {
        let list = state_a.streams.lock().unwrap();
        (list[0].sender.clone(), list[0].snapshot_requests.clone())
    };
    let sender_b = state_b.streams.lock().unwrap()[0].sender.clone();

    // Queue a valid incremental patch on stream A (v1 -> v2).
    sender_a
        .try_send(StreamUpdate::Patch {
            base: 1,
            version: 2,
            value: Value::Str("p2".to_owned()),
        })
        .expect("patch queued");

    // Stream B occupies most of the shared 512-byte plugin pending_bytes pool.
    sender_b
        .try_send(StreamUpdate::Snapshot {
            version: 1,
            value: Value::Str(String::with_capacity(300)),
        })
        .expect("stream B snapshot");

    // Sending a larger snapshot on stream A drops pending_patches and then fails with Full.
    // It MUST mark needs_snapshot_resync + snapshot_requested instead of silently losing patches.
    assert_eq!(
        sender_a.try_send(StreamUpdate::Snapshot {
            version: 3,
            value: Value::Str(String::with_capacity(350)),
        }),
        Err(StreamSendError::Full)
    );
    assert!(sender_a.snapshot_requested());

    // Settle drains stream B (freeing space) and invokes request_snapshot on stream A without
    // delivering the dropped patch.
    engine.settle();
    assert_eq!(snapshot_requests_a.load(Ordering::Acquire), 1);
    let events = harness.take_events();
    assert!(
        !events
            .iter()
            .any(|(_, _, ev)| matches!(ev, StreamEvent::Patch { .. })),
        "discarded patches must not be delivered: {events:?}"
    );

    // Now the plugin budget is free again; resync snapshot v3 delivers cleanly.
    sender_a
        .try_send(StreamUpdate::Snapshot {
            version: 3,
            value: Value::Str("v3".to_owned()),
        })
        .expect("resync snapshot");
    engine.settle();
    let resync_events = harness.take_events();
    assert!(resync_events.iter().any(|(_, _, ev)| matches!(
        ev,
        StreamEvent::Snapshot {
            version: 3,
            value: Value::Str(text)
        } if text == "v3"
    )));
}

#[test]
fn stream_stats_buffered_bytes_excludes_worker_task_bytes() {
    struct HeldTaskAndStreamFactory {
        spec: ModuleSpec,
        streams: Arc<Mutex<Vec<CapturedStream>>>,
        held: Arc<Mutex<Vec<(perigee_sdk::Responder, perigee_sdk::ExitGuard)>>>,
    }
    struct HeldTaskAndStreamInstance {
        streams: Arc<Mutex<Vec<CapturedStream>>>,
        held: Arc<Mutex<Vec<(perigee_sdk::Responder, perigee_sdk::ExitGuard)>>>,
    }
    impl Module for HeldTaskAndStreamInstance {
        fn call(
            &mut self,
            _cx: &mut Call<'_>,
            op: OpId,
            _args: Value,
        ) -> Result<Reply, ModuleFault> {
            if op.0 == 2 {
                let held = self.held.clone();
                return Ok(Reply::Pending(PendingWork::deferred(
                    move |responder, exit_guard, _cancel| {
                        held.lock().unwrap().push((responder, exit_guard));
                        Ok(())
                    },
                )));
            }
            let streams = self.streams.clone();
            Ok(Reply::Stream(Subscription::state(
                None,
                move |sender, cancel| {
                    let cancels = Arc::new(AtomicUsize::new(0));
                    let snapshot_requests = Arc::new(AtomicUsize::new(0));
                    streams.lock().unwrap().push(CapturedStream {
                        sender,
                        cancel,
                        cancels: cancels.clone(),
                        snapshot_requests: snapshot_requests.clone(),
                    });
                    Box::new(RecordedControl {
                        cancels,
                        snapshot_requests,
                    })
                },
            )))
        }
    }
    impl ModuleFactory for HeldTaskAndStreamFactory {
        fn spec(&self) -> &ModuleSpec {
            &self.spec
        }
        fn open(&self, _scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
            Ok(Box::new(HeldTaskAndStreamInstance {
                streams: self.streams.clone(),
                held: self.held.clone(),
            }))
        }
    }

    let offer = Offer::default();
    offer.set(bundle_with("app", &["@test/mixed"]));
    let factory = Arc::new(HeldTaskAndStreamFactory {
        spec: ModuleSpec {
            name: "@test/mixed".into(),
            version: Version::new(1, 0),
            doc: String::new(),
            platforms: vec![],
            grants: vec![],
            ops: vec![
                ModuleOpSpec::new(1, "watch", OpMode::Stream(StreamMode::State)),
                ModuleOpSpec::new(2, "hold", OpMode::Async),
            ],
            limits: ModuleLimits {
                max_result_bytes: 1024,
                max_queue_bytes: 2048,
                ..ModuleLimits::default()
            },
        },
        streams: Arc::default(),
        held: Arc::default(),
    });
    let plugin = StreamPlugin {
        id: "@test/mixed-plugin",
        factories: vec![factory.clone()],
        observers: vec![],
    };
    let harness = Harness::default();
    let mut engine = build_stream_engine(
        Limits::default(),
        plugin,
        harness.clone(),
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

    // Open stream and start an in-flight async call holding its arguments and its largest result.
    harness.push(StreamCmd::Call {
        owner: OwnerId(0),
        module: "@test/mixed",
        op: OpId(1),
    });
    harness.push(StreamCmd::Call {
        owner: OwnerId(0),
        module: "@test/mixed",
        op: OpId(2),
    });
    engine.handle.update_input(mount, Value::Null).unwrap();
    engine.settle();
    let _ = harness.take_outcomes();

    let worker_bytes = engine.handle.worker_stats().pending_bytes.used;
    assert!(worker_bytes >= size_of::<Value>() + 1024);
    // Stream stats must NOT include unrelated worker task bytes!
    assert_eq!(engine.handle.stream_stats().buffered_bytes.used, 0);

    // Buffer a snapshot in the stream: stream_stats reports ONLY stream bytes, while host
    // pending_bytes equals worker_bytes + stream_bytes without double charging.
    let sender = factory.streams.lock().unwrap()[0].sender.clone();
    sender
        .try_send(StreamUpdate::Snapshot {
            version: 1,
            value: Value::Str(String::with_capacity(128)),
        })
        .expect("snapshot");
    let expected_stream_bytes = size_of::<Value>() + 128;
    assert_eq!(
        engine.handle.stream_stats().buffered_bytes.used,
        expected_stream_bytes
    );
    assert_eq!(
        engine.handle.usage().plugins.pending_bytes.used,
        worker_bytes + expected_stream_bytes
    );

    // Draining the stream frees stream buffered_bytes back to 0 while task bytes remain charged.
    engine.settle();
    assert_eq!(engine.handle.stream_stats().buffered_bytes.used, 0);
    assert_eq!(
        engine.handle.usage().plugins.pending_bytes.used,
        worker_bytes
    );

    // Finish the held deferred task and verify everything returns to 0.
    for (responder, guard) in factory.held.lock().unwrap().drain(..) {
        let _ = responder.deliver_ok(Value::Null);
        drop(guard);
    }
    engine.settle();
    assert_eq!(engine.handle.stream_stats().buffered_bytes.used, 0);
    assert_eq!(engine.handle.worker_stats().pending_bytes.used, 0);
    assert_eq!(engine.handle.usage().plugins.pending_bytes.used, 0);
}

fn mount_on(engine: &Manual, surface: u32, grants: &[&str]) -> MountId {
    engine
        .handle
        .mount_with_grants(
            MountRequest {
                surface: SurfaceId(surface),
                kind: MountKind::Ui,
                bundle: engine.handle.load_bundle(&BTreeMap::new()).expect("bundle"),
                env: env(),
                input: None,
            },
            grants.iter().copied().collect(),
        )
        .expect("mount")
}

/// An engine with two mounts. The first one watches a state stream at version 1.
fn backlog_rig(
    clock: &Arc<ManualClock>,
    observers: Vec<Arc<dyn SdkObserver>>,
) -> (
    Manual,
    Harness,
    StreamSender,
    MountId,
    MountId,
    Arc<StreamModuleFactory>,
) {
    let offer = Offer::default();
    offer.set(pack_with("app", |manifest| {
        manifest
            .modules
            .insert("@test/state".to_owned(), "1.0..2.0".parse().expect("range"));
        manifest.grants.push("session".to_owned());
    }));
    let limits = ModuleLimits {
        max_result_bytes: 1024,
        ..ModuleLimits::default()
    };
    let state = Arc::new(StreamModuleFactory::state(
        "@test/state",
        Some((1, Value::Null)),
        limits,
        vec!["session".to_owned()],
    ));
    let plugin = StreamPlugin {
        id: "@test/backlog",
        factories: vec![state.clone()],
        observers,
    };
    let harness = Harness::default();
    let mut engine = build_stream_engine(
        Limits::default(),
        plugin,
        harness.clone(),
        clock.clone(),
        offer,
    );
    let first = mount_on(&engine, 1, &["session"]);
    let second = mount_on(&engine, 2, &["session"]);
    while engine.turn() == Next::Ready {}
    harness.push(StreamCmd::Call {
        owner: OwnerId(0),
        module: "@test/state",
        op: OpId(1),
    });
    engine.handle.update_input(first, Value::Null).expect("run");
    while engine.turn() == Next::Ready {}
    assert!(harness.take_outcomes()[0].is_ok());
    let sender = state.streams.lock().expect("s")[0].sender.clone();
    (engine, harness, sender, first, second, state)
}

fn send_patches(sender: &StreamSender, count: u64) {
    for base in 1..=count {
        sender
            .try_send(StreamUpdate::Patch {
                base,
                version: base + 1,
                value: Value::Number(base as f64),
            })
            .expect("patch fits");
    }
}

#[test]
fn stream_backlog_yields_to_other_surfaces_and_stays_charged_until_consumed() {
    let clock = Arc::new(ManualClock::new());
    let (mut engine, harness, sender, _first, second, _) = backlog_rig(&clock, vec![]);
    let charged = Arc::new(Mutex::new(Vec::new()));
    *harness.during.lock().unwrap() = Some(Box::new({
        let (handle, charged) = (engine.handle.clone(), charged.clone());
        move || {
            let used = handle.stream_stats().buffered_bytes.used;
            charged.lock().unwrap().push(used);
        }
    }));
    send_patches(&sender, 40);
    let full = engine.handle.stream_stats().buffered_bytes.used;
    let each = full / 40;

    let out = Arc::new(Mutex::new(None));
    harness.push(StreamCmd::OpenOwner {
        parent: OwnerId(0),
        out: out.clone(),
    });
    engine.handle.update_input(second, Value::Null).unwrap();
    assert_eq!(engine.turn(), Next::Ready);
    assert!(out.lock().unwrap().is_some(), "the other surface ran");
    let seen = harness.take_events().len();
    assert!((1..40).contains(&seen), "one turn delivered {seen}");
    assert_eq!(
        engine.handle.stream_stats().buffered_bytes.used,
        full - seen * each
    );

    engine.settle();
    let versions: Vec<_> = harness
        .take_events()
        .into_iter()
        .map(|(_, _, event)| match event {
            StreamEvent::Patch { version, .. } => version,
            other => panic!("unexpected {other:?}"),
        })
        .collect();
    let expected: Vec<u64> = (seen as u64 + 2..=41).collect();
    assert_eq!(versions, expected);
    // Each dispatch still held its own update and everything behind it.
    let expected: Vec<usize> = (1..=40).rev().map(|left| left * each).collect();
    assert_eq!(*charged.lock().unwrap(), expected);
    assert_eq!(engine.handle.stream_stats().buffered_bytes.used, 0);
}

#[test]
fn slow_stream_updates_end_the_slice_early() {
    let clock = Arc::new(ManualClock::new());
    let (mut engine, harness, sender, ..) = backlog_rig(&clock, vec![]);
    *harness.work.lock().unwrap() = Some((clock.clone(), 5));
    send_patches(&sender, 6);
    assert_eq!(engine.turn(), Next::Ready);
    assert_eq!(harness.take_events().len(), 2);
    engine.settle();
    assert_eq!(harness.take_events().len(), 4);
}

#[test]
fn a_backlog_from_a_retired_session_never_reaches_the_script() {
    for producer_closes in [false, true] {
        let clock = Arc::new(ManualClock::new());
        let (mut engine, harness, sender, ..) = backlog_rig(&clock, vec![]);
        send_patches(&sender, 40);
        if producer_closes {
            sender.try_send(StreamUpdate::Closed(None)).unwrap();
        }
        assert_eq!(engine.turn(), Next::Ready);
        assert!(harness.take_events().len() < 40);
        engine.handle.replace_session(SessionGen(1)).unwrap();
        engine.settle();
        let events = harness.take_events();
        assert_eq!(events.len(), 1, "{events:?}");
        assert!(matches!(
            events[0].2,
            StreamEvent::Closed(Some(Fault {
                code: FaultCode::Cancelled,
                ..
            }))
        ));
        assert_eq!(engine.handle.stream_stats().buffered_bytes.used, 0);
    }
}

#[test]
fn revoking_a_grant_drops_the_backlog_of_a_closed_producer() {
    let clock = Arc::new(ManualClock::new());
    let (mut engine, harness, sender, ..) = backlog_rig(&clock, vec![]);
    send_patches(&sender, 40);
    sender.try_send(StreamUpdate::Closed(None)).unwrap();
    assert_eq!(engine.turn(), Next::Ready);
    let _ = harness.take_events();
    engine.handle.set_grants(GrantSet::default()).unwrap();
    engine.settle();
    assert!(harness.take_events().is_empty());
    assert_eq!(engine.handle.stream_stats().buffered_bytes.used, 0);
    assert_eq!(engine.handle.stream_stats().active_streams, 0);
}

#[test]
fn completion_backlog_gives_every_context_its_own_slice() {
    let clock = Arc::new(ManualClock::new());
    let (mut engine, harness, _sender, first, second, _) = backlog_rig(&clock, vec![]);
    let call = || StreamCmd::Call {
        owner: OwnerId(0),
        module: "@test/state",
        op: OpId(2),
    };
    for (mount, calls) in [(first, 40), (second, 1)] {
        for _ in 0..calls {
            harness.push(call());
        }
        engine.handle.update_input(mount, Value::Null).unwrap();
        assert_eq!(engine.turn(), Next::Ready);
        assert!(harness.take_outcomes().iter().all(Result::is_ok));
        if mount == first {
            assert_eq!(harness.resolved.load(Ordering::Acquire), 0);
        }
    }
    // The second context's only completion is behind a backlog of the first one's.
    let before = harness.resolved.load(Ordering::Acquire);
    let charged = engine.handle.worker_stats().pending_bytes.used;
    assert!(charged > 0);
    assert_eq!(engine.turn(), Next::Ready);
    let delivered = harness.resolved.load(Ordering::Acquire) - before;
    assert_eq!(delivered, 8 + 1);
    let left = engine.handle.worker_stats().pending_bytes.used;
    assert!(0 < left && left < charged, "{left} of {charged}");

    engine.settle();
    assert_eq!(harness.resolved.load(Ordering::Acquire), 41);
    assert_eq!(engine.handle.worker_stats().pending_bytes.used, 0);
}

#[test]
fn a_blocked_observer_holds_up_neither_the_engine_nor_other_observers() {
    use std::sync::mpsc;
    use std::time::Duration;

    struct Blocked(Mutex<mpsc::Receiver<()>>);
    impl SdkObserver for Blocked {
        fn id(&self) -> &str {
            "@test/blocked"
        }
        fn on_lifecycle(&self, _event: LifecycleEvent) {
            // Returns once the test drops the sender.
            let _ = self.0.lock().unwrap().recv();
        }
    }
    struct Forward(Mutex<mpsc::Sender<LifecycleEvent>>);
    impl SdkObserver for Forward {
        fn id(&self) -> &str {
            "@test/forward"
        }
        fn on_lifecycle(&self, event: LifecycleEvent) {
            let _ = self.0.lock().unwrap().send(event);
        }
    }

    let (release, gate) = mpsc::channel();
    let (forward, seen) = mpsc::channel();
    let clock = Arc::new(ManualClock::new());
    let observers: Vec<Arc<dyn SdkObserver>> = vec![
        Arc::new(Blocked(Mutex::new(gate))),
        Arc::new(Forward(Mutex::new(forward))),
    ];
    // Runs on another thread so that a regression fails instead of hanging.
    let (done, finished) = mpsc::channel();
    let runner = std::thread::spawn(move || {
        let (mut engine, _harness, _sender, ..) = backlog_rig(&clock, observers);
        for session in 1..=2_000 {
            engine.handle.replace_session(SessionGen(session)).unwrap();
            while engine.turn() == Next::Ready {}
        }
        // A driver that waits for its observers gives up on one that never answers.
        engine.settle();
        done.send(engine.handle.observer_stats()).unwrap();
    });
    let stats = finished
        .recv_timeout(Duration::from_secs(20))
        .expect("a blocked observer stalled the engine");
    assert!(stats.dropped > 0, "its queue is bounded");
    assert!(
        seen.recv_timeout(Duration::from_secs(5)).is_ok(),
        "the other observer still hears"
    );
    drop(release);
    runner.join().unwrap();
}

#[test]
fn streams_of_one_surface_take_turns() {
    let clock = Arc::new(ManualClock::new());
    let (mut engine, harness, busy, first, _, state) = backlog_rig(&clock, vec![]);
    harness.push(StreamCmd::Call {
        owner: OwnerId(0),
        module: "@test/state",
        op: OpId(1),
    });
    engine.handle.update_input(first, Value::Null).unwrap();
    engine.settle();
    let Ok(ModuleCallOutcome::Stream { id: quiet, .. }) = harness.take_outcomes()[0] else {
        panic!("expected a stream");
    };
    send_patches(&busy, 40);
    let sender = state.streams.lock().unwrap()[1].sender.clone();
    send_patches(&sender, 1);
    assert_eq!(engine.turn(), Next::Ready);
    let events = harness.take_events();
    assert!(events.iter().any(|(id, ..)| *id == quiet), "{events:?}");
}

#[test]
fn a_snapshot_without_room_during_a_delivery_is_requested_again() {
    let clock = Arc::new(ManualClock::new());
    let (mut engine, harness, sender, _, _, state) = backlog_rig(&clock, vec![]);
    // Only one of these fits into the stream's 256 KiB at a time.
    let big = |version| StreamUpdate::Snapshot {
        version,
        value: Value::Str(String::with_capacity(200 * 1024)),
    };
    sender.try_send(big(2)).unwrap();
    let refused = Arc::new(Mutex::new(None));
    *harness.during.lock().unwrap() = Some(Box::new({
        let (sender, refused) = (sender.clone(), refused.clone());
        move || {
            let mut refused = refused.lock().unwrap();
            if refused.is_none() {
                *refused = Some(sender.try_send(big(3)));
            }
        }
    }));
    engine.settle();
    assert_eq!(*refused.lock().unwrap(), Some(Err(StreamSendError::Full)));
    let requests = state.streams.lock().unwrap()[0].snapshot_requests.clone();
    assert_eq!(requests.load(Ordering::Acquire), 1);

    sender.try_send(big(3)).unwrap();
    engine.settle();
    assert_eq!(harness.take_events().len(), 2);
    assert_eq!(engine.handle.stream_stats().buffered_bytes.used, 0);
}

#[test]
fn observers_receive_stage_timings_from_the_injected_clock() {
    #[derive(Default)]
    struct Spans(Mutex<Vec<(String, u64)>>);
    impl SdkObserver for Spans {
        fn id(&self) -> &str {
            "@test/spans"
        }
        fn on_trace(&self, span: &str, duration_us: u64, _: u64) {
            self.0.lock().unwrap().push((span.to_owned(), duration_us));
        }
    }

    let clock = Arc::new(ManualClock::new());
    let spans = Arc::new(Spans::default());
    let (mut engine, harness, sender, ..) = backlog_rig(&clock, vec![spans.clone()]);
    engine.settle();
    spans.0.lock().unwrap().clear();
    *harness.work.lock().unwrap() = Some((clock.clone(), 5));
    send_patches(&sender, 1);
    engine.settle();
    assert_eq!(*spans.0.lock().unwrap(), [("perigee.vm".to_owned(), 5_000)]);
}
