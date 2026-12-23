//! Unit tests for module contracts, cancellation, exit guards, one-use responders, stream
//! backpressure handles, observers and registry validation.

#![forbid(unsafe_code)]

use std::collections::{BTreeSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use perigee_sdk::*;
use perigee_types::error::{Fault, FaultCode, ModuleFault, Phase};
use perigee_types::pack::Candidate;
use perigee_types::schema::Platform;
use perigee_types::{
    AttachmentId, Clock, ContextGen, GrantEpoch, HandleRef, LeaseId, ModuleLimits, ModuleOpSpec,
    ModuleSpec, MountGen, NativeRequirement, NativeRequirementKind, NodeId, OpId, OpMode, OwnerId,
    SessionGen, StreamMode, SurfaceId, Value, Version, VersionRange, handle_kind_hash,
};

struct FixedClock {
    monotonic: u64,
    wall: i64,
}

impl Clock for FixedClock {
    fn monotonic_ms(&self) -> u64 {
        self.monotonic
    }

    fn thread_cpu_ms(&self) -> u64 {
        0
    }

    fn wall_ms(&self) -> i64 {
        self.wall
    }
}

struct DummyBundle;

impl BundleProvider for DummyBundle {
    fn id(&self) -> &str {
        "@test/bundles"
    }

    fn resolve(&self, _request: &BundleRequest<'_>) -> Result<Candidate, ProviderError> {
        Ok(Candidate::default())
    }
}

struct TestModuleFactory {
    spec: ModuleSpec,
}

struct TestModule;

impl Module for TestModule {
    fn call(&mut self, _cx: &mut Call<'_>, _op: OpId, args: Value) -> Result<Reply, ModuleFault> {
        Ok(Reply::Ready(args))
    }
}

impl ModuleFactory for TestModuleFactory {
    fn spec(&self) -> &ModuleSpec {
        &self.spec
    }

    fn open(&self, _scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(TestModule))
    }
}

struct TestObserver {
    id: &'static str,
    faults: Mutex<Vec<Fault>>,
    events: Mutex<Vec<LifecycleEvent>>,
    traces: Mutex<Vec<(String, u64)>>,
}

impl TestObserver {
    fn new(id: &'static str) -> Self {
        Self {
            id,
            faults: Mutex::new(Vec::new()),
            events: Mutex::new(Vec::new()),
            traces: Mutex::new(Vec::new()),
        }
    }
}

impl Observer for TestObserver {
    fn id(&self) -> &str {
        self.id
    }

    fn on_fault(&self, fault: Fault) {
        self.faults.lock().unwrap().push(fault);
    }

    fn on_lifecycle(&self, event: LifecycleEvent) {
        self.events.lock().unwrap().push(event);
    }

    fn on_trace(&self, span: &str, duration_us: u64, _: u64) {
        self.traces
            .lock()
            .unwrap()
            .push((span.to_owned(), duration_us));
    }
}

struct FixturePlugin {
    id: &'static str,
    modules: Vec<Arc<dyn ModuleFactory>>,
    observers: Vec<Arc<dyn Observer>>,
    requirements: Vec<NativeRequirement>,
    bundle: bool,
}

impl FixturePlugin {
    fn new(id: &'static str) -> Self {
        Self {
            id,
            modules: Vec::new(),
            observers: Vec::new(),
            requirements: Vec::new(),
            bundle: false,
        }
    }
}

impl Plugin for FixturePlugin {
    fn id(&self) -> &str {
        self.id
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar<'_>) -> Result<(), PluginError> {
        if self.bundle {
            registrar.bundle_provider(Arc::new(DummyBundle));
        }
        for factory in &self.modules {
            registrar.module(factory.clone());
        }
        for observer in &self.observers {
            registrar.observer(observer.clone());
        }
        for req in &self.requirements {
            registrar.requirement(req.clone());
        }
        Ok(())
    }
}

fn sample_spec(name: &'static str, platforms: Vec<Platform>) -> ModuleSpec {
    ModuleSpec {
        name: name.into(),
        version: Version::new(1, 0),
        doc: "sample".to_owned(),
        platforms,
        grants: vec![],
        ops: vec![
            ModuleOpSpec::new(1, "echo", OpMode::Sync),
            ModuleOpSpec::new(2, "work", OpMode::Async),
            ModuleOpSpec::new(3, "state", OpMode::Stream(StreamMode::State)),
            ModuleOpSpec::new(4, "events", OpMode::Stream(StreamMode::Ordered)),
        ],
        limits: ModuleLimits::default(),
    }
}

#[test]
fn cancel_flag_notifies_callbacks_once_and_propagates_to_children() {
    let flag = CancelFlag::new();
    let child = flag.child();
    let calls = Arc::new(AtomicUsize::new(0));

    let c1 = calls.clone();
    flag.on_cancel(move || {
        c1.fetch_add(1, Ordering::SeqCst);
    });
    let c2 = calls.clone();
    child.on_cancel(move || {
        c2.fetch_add(10, Ordering::SeqCst);
    });

    assert!(!flag.is_cancelled());
    assert!(!child.is_cancelled());

    flag.cancel();
    flag.cancel();
    assert!(flag.is_cancelled());
    assert!(child.is_cancelled());
    assert_eq!(calls.load(Ordering::SeqCst), 11);

    // Registering after cancel runs immediately once.
    let c3 = calls.clone();
    flag.on_cancel(move || {
        c3.fetch_add(100, Ordering::SeqCst);
    });
    assert_eq!(calls.load(Ordering::SeqCst), 111);
}

#[test]
fn exit_guard_releases_exactly_once_on_drop_or_finish() {
    let released = Arc::new(AtomicUsize::new(0));
    {
        let r = released.clone();
        let guard = ExitGuard::new(move || {
            r.fetch_add(1, Ordering::SeqCst);
        });
        assert_eq!(released.load(Ordering::SeqCst), 0);
        guard.finish();
        assert_eq!(released.load(Ordering::SeqCst), 1);
    }
    assert_eq!(released.load(Ordering::SeqCst), 1);

    // Drop without finish also releases once.
    {
        let r = released.clone();
        let _guard = ExitGuard::new(move || {
            r.fetch_add(1, Ordering::SeqCst);
        });
    }
    assert_eq!(released.load(Ordering::SeqCst), 2);
}

#[test]
fn responder_delivers_once_and_runs_drop_hook_only_when_abandoned() {
    let delivered = Arc::new(Mutex::new(None));
    let abandoned = Arc::new(AtomicUsize::new(0));

    // Normal delivery skips drop hook.
    let d = delivered.clone();
    let a = abandoned.clone();
    let responder = Responder::with_drop_hook(
        move |res| {
            *d.lock().unwrap() = Some(res);
            Ok(())
        },
        move || {
            a.fetch_add(1, Ordering::SeqCst);
        },
    );
    assert_eq!(responder.deliver_ok(Value::Bool(true)), Ok(()));
    assert_eq!(*delivered.lock().unwrap(), Some(Ok(Value::Bool(true))));
    assert_eq!(abandoned.load(Ordering::SeqCst), 0);

    // Dropping without delivering triggers abandonment hook.
    let a2 = abandoned.clone();
    let responder = Responder::with_drop_hook(
        |_res| Err(DeliveryClosed),
        move || {
            a2.fetch_add(1, Ordering::SeqCst);
        },
    );
    drop(responder);
    assert_eq!(abandoned.load(Ordering::SeqCst), 1);
}

struct BoundedSink {
    max_items: usize,
    max_str_bytes: usize,
    closed: AtomicBool,
    snapshot_req: AtomicBool,
    queue: Mutex<VecDeque<StreamUpdate>>,
}

impl StreamSink for BoundedSink {
    fn try_send(&self, update: StreamUpdate) -> Result<(), StreamSendError> {
        if self.closed.load(Ordering::Acquire) {
            return Err(StreamSendError::Closed);
        }
        if let StreamUpdate::Item(Value::Str(ref s)) = update
            && s.len() > self.max_str_bytes
        {
            return Err(StreamSendError::TooLarge);
        }
        let mut q = self.queue.lock().unwrap();
        if q.len() >= self.max_items {
            return Err(StreamSendError::Full);
        }
        q.push_back(update);
        Ok(())
    }

    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    fn snapshot_requested(&self) -> bool {
        self.snapshot_req.load(Ordering::Acquire)
    }

    fn take_snapshot_request(&self) -> bool {
        self.snapshot_req.swap(false, Ordering::AcqRel)
    }
}

#[test]
fn stream_sender_enforces_backpressure_size_closed_and_snapshot_resync() {
    let sink = Arc::new(BoundedSink {
        max_items: 2,
        max_str_bytes: 4,
        closed: AtomicBool::new(false),
        snapshot_req: AtomicBool::new(true),
        queue: Mutex::new(VecDeque::new()),
    });
    let sender = StreamSender::new(sink.clone());

    assert!(sender.snapshot_requested());
    assert!(sender.take_snapshot_request());
    assert!(!sender.snapshot_requested());
    assert!(!sender.take_snapshot_request());

    assert_eq!(
        sender.try_send(StreamUpdate::Item(Value::from("12345"))),
        Err(StreamSendError::TooLarge)
    );
    assert_eq!(
        sender.try_send(StreamUpdate::Item(Value::from("ok"))),
        Ok(())
    );
    assert_eq!(
        sender.try_send(StreamUpdate::Snapshot {
            version: 1,
            value: Value::Bool(true),
        }),
        Ok(())
    );
    assert_eq!(
        sender.try_send(StreamUpdate::Item(Value::from("3rd"))),
        Err(StreamSendError::Full)
    );

    sink.closed.store(true, Ordering::Release);
    assert!(sender.is_closed());
    assert_eq!(
        sender.try_send(StreamUpdate::Closed(None)),
        Err(StreamSendError::Closed)
    );
}

#[test]
fn reply_matches_declared_op_mode_strictly() {
    let ready = Reply::Ready(Value::Null);
    assert!(ready.matches_mode(OpMode::Sync));
    assert!(!ready.matches_mode(OpMode::Async));
    assert!(!ready.matches_mode(OpMode::Stream(StreamMode::State)));

    let pending = Reply::Pending(PendingWork::worker(|_| Ok(Value::Null)));
    assert!(pending.matches_mode(OpMode::Async));
    assert!(!pending.matches_mode(OpMode::Sync));

    let state = Reply::Stream(Subscription::state(None, |_, _| {
        Box::new(NoopStreamControl)
    }));
    assert!(state.matches_mode(OpMode::Stream(StreamMode::State)));
    assert!(!state.matches_mode(OpMode::Stream(StreamMode::Ordered)));
    assert!(!state.matches_mode(OpMode::Async));

    let ordered = Reply::Stream(Subscription::ordered(|_, _| Box::new(NoopStreamControl)));
    assert!(ordered.matches_mode(OpMode::Stream(StreamMode::Ordered)));
    assert!(!ordered.matches_mode(OpMode::Stream(StreamMode::State)));
}

#[test]
fn call_and_context_scope_expose_headless_and_clock_helpers() {
    let scope = ContextScope {
        kind: ContextKind::Headless,
        pack: "@acme/app".to_owned(),
        surface: SurfaceId(0),
        mount: MountGen(0),
        context: ContextGen(7),
        session: SessionGen(2),
        grant_epoch: GrantEpoch(1),
        grants: BTreeSet::from(["camera.use".to_owned(), "location.read".to_owned()]),
        clock: Arc::new(FixedClock {
            monotonic: 1_234,
            wall: 1_700_000_000_000,
        }),
        limits: ModuleLimits::default(),
    };
    assert!(scope.has_grant("camera.use"));
    assert!(!scope.has_grant("contacts.read"));
    assert!(scope.has_all_grants(&["camera.use".to_owned(), "location.read".to_owned()]));
    assert!(!scope.has_all_grants(&["camera.use".to_owned(), "contacts.read".to_owned()]));

    let cancel = CancelFlag::new();
    let mut noop = NoopHandleRegistrar;
    let mut call = Call {
        owner: OwnerId(3),
        scope: &scope,
        op: OpId(1),
        timeout_ms: 5_000,
        cancel: cancel.clone(),
        handles: &mut noop,
    };
    assert!(call.is_headless());
    assert!(!call.is_cancelled());
    assert_eq!(call.now_ms(), 1_234);
    assert_eq!(call.wall_ms(), 1_700_000_000_000);
    assert_eq!(
        call.register_handle("controller", &[]).unwrap_err().code,
        FaultCode::Unavailable
    );
    cancel.cancel();
    assert!(call.is_cancelled());

    // Module::authorize_lease denies by default so matching a fingerprint confers no access.
    let mut module = TestModule;
    let href = HandleRef {
        slot: 1,
        generation: 1,
        kind_hash: handle_kind_hash("@acme/maps", "controller"),
    };
    let err = module
        .authorize_lease(href, AttachmentId(1), NodeId(2), LeaseId(3))
        .unwrap_err();
    assert_eq!(err.code, FaultCode::Denied);
}

#[test]
fn registry_filters_modules_by_platform_and_populates_installed() {
    let mut base = FixturePlugin::new("@test/base");
    base.bundle = true;
    base.modules.push(Arc::new(TestModuleFactory {
        spec: sample_spec("@acme/portable", vec![]),
    }));
    base.modules.push(Arc::new(TestModuleFactory {
        spec: sample_spec("@acme/android-only", vec![Platform::Android]),
    }));

    let base = Arc::new(base);
    let android = RegistryBuilder::new(Platform::Android)
        .plugin(base.clone())
        .bundles_from("@test/bundles")
        .build()
        .expect("android registry builds");

    assert!(android.module("@acme/portable").is_some());
    assert!(android.module("@acme/android-only").is_some());
    assert_eq!(android.modules().len(), 2);
    let installed_android = android.installed(Version::new(0, 1));
    assert_eq!(
        installed_android.modules.get("@acme/android-only"),
        Some(&Version::new(1, 0))
    );
    assert_eq!(
        installed_android.modules.get("@acme/portable"),
        Some(&Version::new(1, 0))
    );

    let ios = RegistryBuilder::new(Platform::Ios)
        .plugin(base)
        .bundles_from("@test/bundles")
        .build()
        .expect("ios registry builds");

    assert!(ios.module("@acme/portable").is_some());
    assert!(ios.module("@acme/android-only").is_none());
    let installed_ios = ios.installed(Version::new(0, 1));
    assert!(installed_ios.modules.contains_key("@acme/portable"));
    assert!(!installed_ios.modules.contains_key("@acme/android-only"));
}

#[test]
fn registry_rejects_duplicate_modules_invalid_specs_and_duplicate_observers() {
    let mut p1 = FixturePlugin::new("@acme/one");
    p1.bundle = true;
    p1.modules.push(Arc::new(TestModuleFactory {
        spec: sample_spec("@acme/shared", vec![]),
    }));
    let mut p2 = FixturePlugin::new("@acme/two");
    p2.modules.push(Arc::new(TestModuleFactory {
        spec: sample_spec("@acme/shared", vec![]),
    }));

    let err = RegistryBuilder::new(Platform::Android)
        .plugin(Arc::new(p1))
        .plugin(Arc::new(p2))
        .bundles_from("@test/bundles")
        .build()
        .unwrap_err();
    assert_eq!(
        err,
        RegistryError::DuplicateModule {
            name: "@acme/shared".into(),
            plugins: ["@acme/one".to_owned(), "@acme/two".to_owned()],
        }
    );

    // OpId(0) is rejected because operation IDs are 1-based.
    let mut bad_op = FixturePlugin::new("@acme/bad");
    bad_op.bundle = true;
    let mut spec = sample_spec("@acme/bad-mod", vec![]);
    spec.ops[0].id = OpId(0);
    bad_op.modules.push(Arc::new(TestModuleFactory { spec }));
    let err = RegistryBuilder::new(Platform::Android)
        .plugin(Arc::new(bad_op))
        .bundles_from("@test/bundles")
        .build()
        .unwrap_err();
    assert!(matches!(err, RegistryError::InvalidModule { .. }));

    // Duplicate observer IDs across plugins are rejected.
    let mut o1 = FixturePlugin::new("@acme/obs1");
    o1.bundle = true;
    o1.observers.push(Arc::new(TestObserver::new("@acme/tel")));
    let mut o2 = FixturePlugin::new("@acme/obs2");
    o2.observers.push(Arc::new(TestObserver::new("@acme/tel")));
    let err = RegistryBuilder::new(Platform::Android)
        .plugin(Arc::new(o1))
        .plugin(Arc::new(o2))
        .bundles_from("@test/bundles")
        .build()
        .unwrap_err();
    assert_eq!(
        err,
        RegistryError::DuplicateObserver {
            id: "@acme/tel".to_owned(),
            plugins: ["@acme/obs1".to_owned(), "@acme/obs2".to_owned()],
        }
    );
}

#[test]
fn registry_validates_native_requirements_acceptance_and_conflicts() {
    let dep_v1 = NativeRequirement::new(
        Platform::Android,
        NativeRequirementKind::Dependency,
        "androidx.work:work-runtime",
    )
    .with_value("2.9.0");
    let dep_v2 = NativeRequirement::new(
        Platform::Android,
        NativeRequirementKind::Dependency,
        "androidx.work:work-runtime",
    )
    .with_value("2.10.0");

    let mut p1 = FixturePlugin::new("@acme/one");
    p1.bundle = true;
    p1.requirements.push(dep_v1.clone());

    // Unaccepted requirement fails on Android.
    let p1 = Arc::new(p1);
    let err = RegistryBuilder::new(Platform::Android)
        .plugin(p1.clone())
        .bundles_from("@test/bundles")
        .build()
        .unwrap_err();
    assert_eq!(
        err,
        RegistryError::MissingRequirement {
            plugin: "@acme/one".to_owned(),
            requirement: dep_v1.clone(),
        }
    );

    // Same plugin builds on iOS without accepting the Android-only requirement.
    let ios_reg = RegistryBuilder::new(Platform::Ios)
        .plugin(p1.clone())
        .bundles_from("@test/bundles")
        .build()
        .expect("android-only requirement does not block ios");
    assert!(ios_reg.requirements().is_empty());

    // Accepting the requirement allows Android build and exposes it on Registry.
    let android_reg = RegistryBuilder::new(Platform::Android)
        .plugin(p1.clone())
        .accept_requirement(dep_v1.clone())
        .bundles_from("@test/bundles")
        .build()
        .expect("accepted requirement succeeds");
    assert_eq!(android_reg.requirements(), std::slice::from_ref(&dep_v1));

    // Conflicting values across plugins report both plugin IDs even before acceptance.
    let mut p2 = FixturePlugin::new("@acme/two");
    p2.requirements.push(dep_v2.clone());
    let err = RegistryBuilder::new(Platform::Android)
        .plugin(p1)
        .plugin(Arc::new(p2))
        .bundles_from("@test/bundles")
        .build()
        .unwrap_err();
    assert_eq!(
        err,
        RegistryError::ConflictingRequirement {
            platform: Platform::Android,
            kind: NativeRequirementKind::Dependency,
            name: "androidx.work:work-runtime".to_owned(),
            values: Box::new([Some("2.9.0".to_owned()), Some("2.10.0".to_owned())]),
            plugins: Box::new(["@acme/one".to_owned(), "@acme/two".to_owned()]),
        }
    );
}

#[test]
fn observer_receives_safe_faults_lifecycle_events_and_traces() {
    let obs = Arc::new(TestObserver::new("@acme/obs"));
    let (fault, _) = Fault::new_redacted(FaultCode::Limit, Phase::Task, "queue full");
    let event = LifecycleEvent::HeadlessFailed {
        context: ContextGen(4),
        fault,
    };
    obs.on_fault(fault);
    obs.on_lifecycle(event);
    obs.on_trace("turn.commit", 420, 400);

    assert_eq!(obs.faults.lock().unwrap().as_slice(), &[fault]);
    assert_eq!(obs.events.lock().unwrap().as_slice(), &[event]);
    assert_eq!(
        obs.traces.lock().unwrap().as_slice(),
        &[("turn.commit".to_owned(), 420)]
    );
}

#[test]
fn handle_methods_come_from_active_modules_and_need_names_that_identify_them() {
    let build = |spec: ModuleSpec, platform| {
        let mut plugin = FixturePlugin::new("@acme/cards");
        plugin.bundle = true;
        plugin.modules.push(Arc::new(TestModuleFactory { spec }));
        RegistryBuilder::new(platform)
            .plugin(Arc::new(plugin))
            .bundles_from("@test/bundles")
            .build()
    };
    let publish = |op: &str, arg: &str, resource: &str| {
        let mut spec = sample_spec("@acme/cards", vec![Platform::Android]);
        spec.ops = vec![
            ModuleOpSpec::new(1, "open", OpMode::Sync),
            ModuleOpSpec::new(2, op, OpMode::Async).receiver(arg, resource),
        ];
        spec
    };

    let kind = handle_kind_hash("@acme/cards", "table");
    let registry = build(publish("sort", "table", "table"), Platform::Android).expect("registry");
    let methods = registry.handle_methods().of(kind).expect("methods");
    assert_eq!(methods.keys().collect::<Vec<_>>(), ["sort"]);
    assert_eq!(methods["sort"].op, OpId(2));
    assert_eq!(methods["sort"].module, "@acme/cards");
    let elsewhere = handle_kind_hash("@acme/cards", "row");
    assert!(registry.handle_methods().of(elsewhere).is_none());

    let absent = build(publish("sort", "table", "table"), Platform::Ios).expect("registry");
    assert!(absent.handle_methods().of(kind).is_none());

    for (op, arg, resource) in [
        ("sort", "", "table"),
        ("sort", "table", ""),
        ("sort", "table", "a:b"),
        ("__index", "table", "table"),
    ] {
        let refused = build(publish(op, arg, resource), Platform::Android);
        assert!(
            matches!(refused, Err(RegistryError::InvalidModule { .. })),
            "{op} {arg} {resource}"
        );
    }
}
