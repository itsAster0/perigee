//! M3 security, named grants, trust isolation, controller handle leases, headless grant
//! revocation and memory pressure tests. Zero sleeps or wall-clock reads.

#![forbid(unsafe_code)]

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use common::*;
use perigee_builtins::Components;
use perigee_core::*;
use perigee_sdk::{
    Call, CancelFlag, ContextScope, ExitGuard, LifecycleEvent, Module, ModuleFactory,
    Observer as SdkObserver, PendingWork, Plugin, PluginError, Registrar, Reply, Responder,
    SDK_VERSION, StreamControl, StreamSender, StreamUpdate, Subscription,
};
use perigee_test::{FakeFactory, Script};
use perigee_types::error::{FaultCode, Phase};
use perigee_types::schema::{
    A11yRole, A11ySpec, ChildRule, ComponentSpec, ComponentTable, Kind, Measure, Platform, PropSet,
    PropSpec, ProviderSpec,
};
use perigee_types::shared::Group;
use perigee_types::wire::{
    Ack, Control, ControlKind, EnvUpdate, Event, Op, Target, ToEngine, ToRenderer,
};
use perigee_types::{
    AttachmentId, BindingGen, ComponentId, EnvRev, EventId, Fault, GrantEpoch, HandleLease,
    HandleRef, HostEvent, LeaseId, ModuleFault, ModuleLimits, ModuleOpSpec, ModuleSpec, NodeId,
    OpId, OpMode, OwnerId, PropId, PropValue, Rev, SessionGen, StreamId, StreamMode, SurfaceId,
    TaskId, Value, Version, VersionRange, handle_kind_hash,
};
use perigee_vm::{Host, ModuleCallOutcome, ScriptInput, StreamEvent, VmConfig, VmFault};

const CAMERA_VIEW: &str = "@test/camera_view";
const CAMERA_CONTROLLER_PROP: PropId = PropId(1);
const CAMERA_MODULE: &str = "@test/camera";
const NO_LEASE_VIEW: &str = "@test/no_lease_view";
const NO_LEASE_MODULE: &str = "@test/no_lease";
const GRANT_GATED_COMP: &str = "@test/secure_view";

#[derive(Clone, Default)]
struct LifecycleLog {
    events: Arc<Mutex<Vec<LifecycleEvent>>>,
    faults: Arc<Mutex<Vec<Fault>>>,
}

impl LifecycleLog {
    fn take_events(&self) -> Vec<LifecycleEvent> {
        std::mem::take(&mut *self.events.lock().expect("events"))
    }
}

impl SdkObserver for LifecycleLog {
    fn id(&self) -> &str {
        "@test/m3-observer"
    }

    fn on_fault(&self, fault: Fault) {
        self.faults.lock().expect("faults").push(fault);
    }

    fn on_lifecycle(&self, event: LifecycleEvent) {
        self.events.lock().expect("events").push(event);
    }
}

type LeaseAuthLog = Arc<Mutex<Vec<(HandleRef, AttachmentId, NodeId, LeaseId)>>>;
type GrantChangeLog = Arc<Mutex<Vec<(GrantEpoch, BTreeSet<String>)>>>;
type StreamSenderLog = Arc<Mutex<Vec<(StreamSender, CancelFlag, Arc<AtomicUsize>)>>>;
type TaskOutcomeLog = Arc<Mutex<Vec<(TaskId, OwnerId, Result<Value, Fault>)>>>;

#[derive(Clone, Default)]
struct CameraTracker {
    authorized: LeaseAuthLog,
    revoked: Arc<Mutex<Vec<(HandleRef, LeaseId)>>>,
    released: Arc<Mutex<Vec<HandleRef>>>,
    grants_changed: GrantChangeLog,
    pending_responders: Arc<Mutex<Vec<(Responder, ExitGuard, CancelFlag)>>>,
    stream_senders: StreamSenderLog,
    zooms: Arc<AtomicUsize>,
}

impl CameraTracker {
    fn take_authorized(&self) -> Vec<(HandleRef, AttachmentId, NodeId, LeaseId)> {
        std::mem::take(&mut *self.authorized.lock().expect("authorized"))
    }

    fn take_revoked(&self) -> Vec<(HandleRef, LeaseId)> {
        std::mem::take(&mut *self.revoked.lock().expect("revoked"))
    }

    fn released_count(&self, handle: HandleRef) -> usize {
        self.released
            .lock()
            .expect("released")
            .iter()
            .filter(|&&h| h == handle)
            .count()
    }

    fn total_released(&self) -> usize {
        self.released.lock().expect("released").len()
    }

    fn take_grants_changed(&self) -> Vec<(GrantEpoch, BTreeSet<String>)> {
        std::mem::take(&mut *self.grants_changed.lock().expect("grants"))
    }
}

struct TrackedStreamControl(Arc<AtomicUsize>);

impl StreamControl for TrackedStreamControl {
    fn cancel(&mut self) {
        self.0.fetch_add(1, Ordering::AcqRel);
    }
}

struct CameraFactory {
    spec: ModuleSpec,
    tracker: CameraTracker,
}

impl CameraFactory {
    fn new(tracker: CameraTracker) -> Self {
        Self {
            spec: ModuleSpec {
                name: CAMERA_MODULE.into(),
                version: Version::new(1, 0),
                doc: String::new(),
                platforms: vec![],
                grants: vec!["camera".to_owned()],
                ops: vec![
                    // Op 1: open controller handle (requires "camera")
                    ModuleOpSpec::new(1, "open", OpMode::Sync),
                    // Op 2: verify handle
                    ModuleOpSpec::new(2, "verify", OpMode::Sync),
                    // Op 3: close handle
                    ModuleOpSpec::new(3, "close", OpMode::Sync),
                    // Op 4: async capture (deferred, additionally requires "capture" grant)
                    ModuleOpSpec::new(4, "capture", OpMode::Async).grant("capture"),
                    // Op 5: ordered frames stream (requires module-level "camera")
                    ModuleOpSpec::new(5, "frames", OpMode::Stream(StreamMode::Ordered)),
                    // Op 6: a published method. It never checks its handle itself.
                    ModuleOpSpec::new(6, "zoom", OpMode::Sync).receiver("camera", "session"),
                ],
                limits: ModuleLimits::default(),
            },
            tracker,
        }
    }
}

struct CameraInstance {
    tracker: CameraTracker,
}

impl Module for CameraInstance {
    fn call(&mut self, cx: &mut Call<'_>, op: OpId, args: Value) -> Result<Reply, ModuleFault> {
        match op.0 {
            1 => {
                let handle = cx.register_handle("session", &["camera"])?;
                Ok(Reply::Ready(Value::Handle(handle)))
            }
            2 => {
                let Value::Handle(href) = args else {
                    return Err(ModuleFault::invalid_argument("expected handle"));
                };
                let owner = cx.verify_handle(href, "session")?;
                Ok(Reply::Ready(Value::Number(owner.0 as f64)))
            }
            3 => {
                let Value::Handle(href) = args else {
                    return Err(ModuleFault::invalid_argument("expected handle"));
                };
                cx.close_handle(href)?;
                Ok(Reply::Ready(Value::Bool(true)))
            }
            4 => {
                let responders = self.tracker.pending_responders.clone();
                Ok(Reply::Pending(PendingWork::deferred(
                    move |responder, guard, cancel| {
                        responders
                            .lock()
                            .expect("responders")
                            .push((responder, guard, cancel));
                        Ok(())
                    },
                )))
            }
            5 => {
                let senders = self.tracker.stream_senders.clone();
                Ok(Reply::Stream(Subscription::ordered(
                    move |sender, cancel| {
                        let cancels = Arc::new(AtomicUsize::new(0));
                        senders
                            .lock()
                            .expect("senders")
                            .push((sender, cancel, cancels.clone()));
                        Box::new(TrackedStreamControl(cancels))
                    },
                )))
            }
            6 => {
                self.tracker.zooms.fetch_add(1, Ordering::Relaxed);
                Ok(Reply::Ready(Value::Null))
            }
            _ => Err(ModuleFault::invalid_argument("unknown op")),
        }
    }

    fn authorize_lease(
        &mut self,
        handle: HandleRef,
        attachment: AttachmentId,
        node: NodeId,
        lease: LeaseId,
    ) -> Result<(), ModuleFault> {
        self.tracker
            .authorized
            .lock()
            .expect("authorized")
            .push((handle, attachment, node, lease));
        Ok(())
    }

    fn revoke_lease(&mut self, handle: HandleRef, lease: LeaseId) {
        self.tracker
            .revoked
            .lock()
            .expect("revoked")
            .push((handle, lease));
    }

    fn release_handle(&mut self, handle: HandleRef) {
        self.tracker.released.lock().expect("released").push(handle);
    }

    fn on_grants_changed(&mut self, epoch: GrantEpoch, grants: &BTreeSet<String>) {
        self.tracker
            .grants_changed
            .lock()
            .expect("grants")
            .push((epoch, grants.clone()));
    }
}

impl ModuleFactory for CameraFactory {
    fn spec(&self) -> &ModuleSpec {
        &self.spec
    }

    fn open(&self, _scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(CameraInstance {
            tracker: self.tracker.clone(),
        }))
    }
}

/// A module that creates handles but does NOT opt into `Module::authorize_lease`.
struct NoLeaseFactory {
    spec: ModuleSpec,
}

impl NoLeaseFactory {
    fn new() -> Self {
        Self {
            spec: ModuleSpec {
                name: NO_LEASE_MODULE.into(),
                version: Version::new(1, 0),
                doc: String::new(),
                platforms: vec![],
                grants: vec![],
                ops: vec![ModuleOpSpec::new(1, "open", OpMode::Sync)],
                limits: ModuleLimits::default(),
            },
        }
    }
}

struct NoLeaseInstance;

impl Module for NoLeaseInstance {
    fn call(&mut self, cx: &mut Call<'_>, _op: OpId, _args: Value) -> Result<Reply, ModuleFault> {
        let handle = cx.register_handle("raw", &[])?;
        Ok(Reply::Ready(Value::Handle(handle)))
    }
}

impl ModuleFactory for NoLeaseFactory {
    fn spec(&self) -> &ModuleSpec {
        &self.spec
    }

    fn open(&self, _scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(NoLeaseInstance))
    }
}

struct SecurityPlugin {
    tracker: CameraTracker,
    observer: Arc<LifecycleLog>,
}

impl Plugin for SecurityPlugin {
    fn id(&self) -> &str {
        "@test/m3-security"
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar<'_>) -> Result<(), PluginError> {
        registrar.component(ComponentSpec {
            name: CAMERA_VIEW.into(),
            version: Version::new(1, 0),
            fingerprint: 101,
            groups: vec![Group::Item],
            props: vec![
                PropSpec::new(
                    CAMERA_CONTROLLER_PROP.0,
                    "controller",
                    Kind::Handle {
                        provider: CAMERA_MODULE.into(),
                        resource: "session".into(),
                    },
                ),
                PropSpec::new(2, "label", Kind::Str),
            ],
            events: vec![],
            children: ChildRule::None,
            measure: Measure::Container,
            a11y: A11ySpec {
                role: A11yRole::None,
                name_from: None,
            },
            platforms: vec![Platform::Android, Platform::Ios],
            behaviors: vec![],
            variants: None,
            grants: vec![],
        });
        registrar.component(ComponentSpec {
            name: NO_LEASE_VIEW.into(),
            version: Version::new(1, 0),
            fingerprint: 102,
            groups: vec![Group::Item],
            props: vec![PropSpec::new(
                1,
                "controller",
                Kind::Handle {
                    provider: NO_LEASE_MODULE.into(),
                    resource: "raw".into(),
                },
            )],
            events: vec![],
            children: ChildRule::None,
            measure: Measure::Container,
            a11y: A11ySpec {
                role: A11yRole::None,
                name_from: None,
            },
            platforms: vec![Platform::Android, Platform::Ios],
            behaviors: vec![],
            variants: None,
            grants: vec![],
        });
        registrar.component(ComponentSpec {
            name: GRANT_GATED_COMP.into(),
            version: Version::new(1, 0),
            fingerprint: 103,
            groups: vec![Group::Item],
            props: vec![],
            events: vec![],
            children: ChildRule::None,
            measure: Measure::Container,
            a11y: A11ySpec {
                role: A11yRole::None,
                name_from: None,
            },
            platforms: vec![Platform::Android, Platform::Ios],
            behaviors: vec![],
            variants: None,
            grants: vec!["camera".into()],
        });
        registrar.module(Arc::new(CameraFactory::new(self.tracker.clone())));
        registrar.module(Arc::new(NoLeaseFactory::new()));
        registrar.observer(self.observer.clone());
        Ok(())
    }
}

fn security_renderer() -> Renderer {
    let mut renderer = controls();
    for (name, fp) in [
        (CAMERA_VIEW, 101),
        (NO_LEASE_VIEW, 102),
        (GRANT_GATED_COMP, 103),
    ] {
        renderer.controls.push(ProviderSpec {
            id: format!("{name}.test").into(),
            design: "@test/design".into(),
            component: name.into(),
            fingerprint: fp,
            behaviors: vec![],
            variants: vec![],
        });
    }
    renderer
}

fn security_pack(
    pack_id: &str,
    modules: &[&str],
    grants: &[&str],
) -> perigee_types::pack::Candidate {
    pack_with(pack_id, |manifest| {
        for module in modules {
            manifest
                .modules
                .insert((*module).to_owned(), "1.0..2.0".parse().expect("range"));
        }
        for grant in grants {
            manifest.grants.push((*grant).to_owned());
        }
    })
}

/// Script driven by queued closures, recording VM dispatch entries and outcomes.
type Action = Box<dyn FnOnce(&mut dyn Host, &ComponentTable) + Send>;

#[derive(Clone, Default)]
struct ScriptDriver {
    queue: Arc<Mutex<Vec<Action>>>,
    dispatch_count: Arc<AtomicUsize>,
    task_outcomes: TaskOutcomeLog,
    stream_events: Arc<Mutex<Vec<(StreamId, OwnerId, StreamEvent)>>>,
    fail_next: Arc<Mutex<bool>>,
}

impl ScriptDriver {
    fn run(&self, action: impl FnOnce(&mut dyn Host, &ComponentTable) + Send + 'static) {
        self.queue.lock().expect("queue").push(Box::new(action));
    }

    fn dispatches(&self) -> usize {
        self.dispatch_count.load(Ordering::Acquire)
    }

    fn take_tasks(&self) -> Vec<(TaskId, OwnerId, Result<Value, Fault>)> {
        std::mem::take(&mut *self.task_outcomes.lock().expect("tasks"))
    }

    fn take_streams(&self) -> Vec<(StreamId, OwnerId, StreamEvent)> {
        std::mem::take(&mut *self.stream_events.lock().expect("streams"))
    }
}

struct DriverVm {
    driver: ScriptDriver,
    components: Arc<ComponentTable>,
}

impl Script for DriverVm {
    fn mount(
        &mut self,
        _program: &perigee_types::pack::Program,
        host: &mut dyn Host,
    ) -> Result<(), VmFault> {
        let actions: Vec<_> = std::mem::take(&mut *self.driver.queue.lock().expect("queue"));
        for action in actions {
            action(host, &self.components);
        }
        Ok(())
    }

    fn dispatch(&mut self, input: &ScriptInput, host: &mut dyn Host) -> Result<(), VmFault> {
        match input {
            ScriptInput::Data(_) => {
                if std::mem::take(&mut *self.driver.fail_next.lock().expect("fail")) {
                    return Err(VmFault::new(
                        FaultCode::Script,
                        Phase::Event,
                        "forced fault",
                    ));
                }
                let actions: Vec<_> =
                    std::mem::take(&mut *self.driver.queue.lock().expect("queue"));
                for action in actions {
                    action(host, &self.components);
                }
            }
            ScriptInput::TaskResolved {
                task,
                owner,
                result,
            } => {
                self.driver.dispatch_count.fetch_add(1, Ordering::AcqRel);
                self.driver.task_outcomes.lock().expect("tasks").push((
                    *task,
                    *owner,
                    result.clone(),
                ));
            }
            ScriptInput::StreamUpdate {
                stream,
                owner,
                event,
            } => {
                self.driver.dispatch_count.fetch_add(1, Ordering::AcqRel);
                self.driver.stream_events.lock().expect("streams").push((
                    *stream,
                    *owner,
                    event.clone(),
                ));
            }
            _ => {}
        }
        Ok(())
    }

    fn dispose(&mut self, _host: &mut dyn Host) {}
}

struct Harness {
    engine: Manual,
    world: World,
    tracker: CameraTracker,
    observer: Arc<LifecycleLog>,
    driver: ScriptDriver,
}

impl Harness {
    fn new(limits: Limits, policy: GrantPolicy, candidate: perigee_types::pack::Candidate) -> Self {
        let admission = Admission::new(limits).expect("limits");
        let world = World::sharing(admission);
        world.offer.set(candidate);
        let tracker = CameraTracker::default();
        let observer = Arc::new(LifecycleLog::default());
        let driver = ScriptDriver::default();
        let drv = driver.clone();
        let factory = FakeFactory::new(move |cfg: &VmConfig| {
            Ok(Box::new(DriverVm {
                driver: drv.clone(),
                components: cfg.components.clone(),
            }) as Box<dyn Script>)
        });
        let engine = EngineBuilder::new(EngineConfig {
            admission: world.admission.clone(),
            platform: Platform::Android,
            renderer: Some(security_renderer()),
            debug: true,
        })
        .grant_policy(policy)
        .vm_factory(factory)
        .plugin(Components)
        .plugin(world.offer.clone())
        .plugin(SecurityPlugin {
            tracker: tracker.clone(),
            observer: observer.clone(),
        })
        .provider("@test/offer")
        .text_port(world.text.clone())
        .batch_sink(world.sink.clone())
        .observer(world.events.clone())
        .clock(world.clock.clone())
        .build()
        .expect("engine")
        .manual();
        Self {
            engine,
            world,
            tracker,
            observer,
            driver,
        }
    }

    fn attach(&mut self, mount: MountId, attachment: u64) -> Target {
        let target = Target {
            surface: mount.surface,
            mount_gen: mount.mount_gen,
            attachment: AttachmentId(attachment),
        };
        self.engine
            .handle
            .send(ToEngine::Control(Control {
                target,
                kind: ControlKind::Attach,
                seen: Rev(0),
            }))
            .expect("attach");
        self.engine
            .handle
            .send(ToEngine::Env(EnvUpdate {
                target,
                env_rev: EnvRev(attachment),
                env: env(),
            }))
            .expect("env");
        self.engine.settle();
        target
    }

    fn detach(&mut self, target: Target, seen: Rev) {
        self.engine
            .handle
            .send(ToEngine::Control(Control {
                target,
                kind: ControlKind::Detach,
                seen,
            }))
            .expect("detach");
        self.engine.settle();
    }

    fn take_renderer_messages(&self, target: Target) -> Vec<ToRenderer> {
        let mut client = Client::new(
            &Rig {
                world: self.world.clone(),
                engine: World::new(Limits::default()).engine().manual(),
                bundle: self.engine.handle.bundle().expect("bundle"),
            },
            MountId {
                surface: target.surface,
                mount_gen: target.mount_gen,
            },
        );
        client.target = target;
        client.take()
    }
}

fn find_comp(components: &ComponentTable, name: &str) -> ComponentId {
    components.find(name).expect("component").0
}

// ---------------------------------------------------------------------------
// 1. Named grants: deny-by-default, 3-way intersection, check at require/call/delivery,
//    component grants, and revocation mid-flight
// ---------------------------------------------------------------------------

#[test]
fn grants_are_deny_by_default_and_require_three_way_intersection() {
    // Missing from policy (manifest has "camera", user has "camera", policy is deny_all).
    let candidate = security_pack("app", &[CAMERA_MODULE], &["camera"]);
    let mut h = Harness::new(Limits::default(), GrantPolicy::deny_all(), candidate);
    let bundle = h
        .engine
        .handle
        .load_bundle(&BTreeMap::new())
        .expect("bundle");
    let user_grants: GrantSet = ["camera"].into_iter().collect();
    let mount = h
        .engine
        .handle
        .mount_with_grants(
            MountRequest {
                surface: SurfaceId(1),
                kind: MountKind::Ui,
                bundle,
                env: env(),
                input: None,
            },
            user_grants,
        )
        .expect("mount");
    h.engine.settle();

    let checked = Arc::new(Mutex::new(Vec::new()));
    let out = checked.clone();
    h.driver.run(move |host, comps| {
        out.lock()
            .unwrap()
            .push(("has_grant", host.has_grant("camera")));
        assert_eq!(
            host.check_module_access(CAMERA_MODULE)
                .expect_err("policy denies")
                .code,
            FaultCode::Denied
        );
        assert_eq!(
            host.call_module(OwnerId(0), CAMERA_MODULE, OpId(1), Value::Null, None)
                .expect_err("call denied")
                .code,
            FaultCode::Denied
        );
        let secure = find_comp(comps, GRANT_GATED_COMP);
        assert_eq!(
            host.create(OwnerId(0), secure)
                .expect_err("component denied")
                .code,
            FaultCode::Denied
        );
    });
    h.engine
        .handle
        .update_input(mount, Value::Null)
        .expect("run");
    h.engine.settle();
    assert_eq!(*checked.lock().unwrap(), vec![("has_grant", false)]);

    // Missing from manifest (policy allows "camera", user grants "camera", manifest omits it).
    let candidate = security_pack("app", &[CAMERA_MODULE], &[]);
    let policy = GrantPolicy::deny_all().allow("app", ["camera"]);
    let mut h2 = Harness::new(Limits::default(), policy, candidate);
    let bundle = h2
        .engine
        .handle
        .load_bundle(&BTreeMap::new())
        .expect("bundle");
    let mount = h2
        .engine
        .handle
        .mount_with_grants(
            MountRequest {
                surface: SurfaceId(1),
                kind: MountKind::Ui,
                bundle,
                env: env(),
                input: None,
            },
            ["camera"].into_iter().collect(),
        )
        .expect("mount");
    h2.engine.settle();
    h2.driver.run(|host, _| {
        assert!(!host.has_grant("camera"));
        assert_eq!(
            host.check_module_access(CAMERA_MODULE)
                .expect_err("manifest omits grant")
                .code,
            FaultCode::Denied
        );
    });
    h2.engine
        .handle
        .update_input(mount, Value::Null)
        .expect("run");
    h2.engine.settle();

    // Missing from user (manifest & policy have "camera", user has empty grants).
    let candidate = security_pack("app", &[CAMERA_MODULE], &["camera", "capture"]);
    let policy = GrantPolicy::deny_all().allow("app", ["camera", "capture"]);
    let mut h3 = Harness::new(Limits::default(), policy, candidate);
    let bundle = h3
        .engine
        .handle
        .load_bundle(&BTreeMap::new())
        .expect("bundle");
    let mount = h3
        .engine
        .handle
        .mount(MountRequest {
            surface: SurfaceId(1),
            kind: MountKind::Ui,
            bundle,
            env: env(),
            input: None,
        })
        .expect("mount");
    h3.engine.settle();
    h3.driver.run(|host, comps| {
        assert!(!host.has_grant("camera"));
        assert_eq!(
            host.check_module_access(CAMERA_MODULE)
                .expect_err("user omits grant")
                .code,
            FaultCode::Denied
        );
        let secure = find_comp(comps, GRANT_GATED_COMP);
        assert_eq!(
            host.create(OwnerId(0), secure)
                .expect_err("component denied")
                .code,
            FaultCode::Denied
        );
    });
    h3.engine
        .handle
        .update_input(mount, Value::Null)
        .expect("run");
    h3.engine.settle();

    // Grant "camera" dynamically via set_surface_grants: require + op 1 + component succeed,
    // while op 4 (requires additional "capture" op-level grant) is still denied!
    h3.engine
        .handle
        .set_surface_grants(SurfaceId(1), ["camera"].into_iter().collect())
        .expect("grant camera");
    h3.engine.settle();
    h3.driver.run(|host, comps| {
        assert!(host.has_grant("camera"));
        assert!(!host.has_grant("capture"));
        host.check_module_access(CAMERA_MODULE)
            .expect("require allowed");
        let secure = find_comp(comps, GRANT_GATED_COMP);
        host.create(OwnerId(0), secure).expect("component allowed");
        assert_eq!(
            host.call_module(OwnerId(0), CAMERA_MODULE, OpId(4), Value::Null, None)
                .expect_err("op-level grant missing")
                .code,
            FaultCode::Denied
        );
    });
    h3.engine
        .handle
        .update_input(mount, Value::Null)
        .expect("run");
    h3.engine.settle();
}

#[test]
fn grant_revocation_cancels_tasks_streams_retires_handles_emits_reset_and_drops_late_replies() {
    let candidate = security_pack("app", &[CAMERA_MODULE], &["camera", "capture"]);
    let policy = GrantPolicy::deny_all().allow("app", ["camera", "capture"]);
    let mut h = Harness::new(Limits::default(), policy, candidate);
    let bundle = h
        .engine
        .handle
        .load_bundle(&BTreeMap::new())
        .expect("bundle");
    let mount = h
        .engine
        .handle
        .mount_with_grants(
            MountRequest {
                surface: SurfaceId(1),
                kind: MountKind::Ui,
                bundle,
                env: env(),
                input: None,
            },
            ["camera", "capture"].into_iter().collect(),
        )
        .expect("mount");
    h.engine.settle();
    let target = h.attach(mount, 1);
    let initial = h.take_renderer_messages(target);
    assert_eq!(initial.len(), 1);
    let ToRenderer::Snapshot(snap) = &initial[0] else {
        panic!("expected snapshot");
    };
    h.engine
        .handle
        .send(ToEngine::Ack(Ack {
            target,
            rev: snap.rev,
        }))
        .expect("ack");
    h.engine.settle();

    // Open controller handle, bind to camera_view node, start async capture task and frames stream.
    let created_handle: Arc<Mutex<Option<HandleRef>>> = Arc::default();
    let created_node: Arc<Mutex<Option<NodeId>>> = Arc::default();
    let ch = created_handle.clone();
    let cn = created_node.clone();
    h.driver.run(move |host, comps| {
        let root = host
            .create(
                OwnerId(0),
                find_comp(comps, perigee_builtins::components::view::NAME),
            )
            .expect("root");
        let cam = host
            .create(OwnerId(0), find_comp(comps, CAMERA_VIEW))
            .expect("cam");
        let ModuleCallOutcome::Ready(Value::Handle(href)) = host
            .call_module(OwnerId(0), CAMERA_MODULE, OpId(1), Value::Null, None)
            .expect("open handle")
        else {
            panic!("expected handle");
        };
        host.set(cam, CAMERA_CONTROLLER_PROP, &Value::Handle(href))
            .expect("bind handle");
        host.place(root, cam, None).expect("place cam");
        host.place(NodeId::SURFACE, root, None).expect("place root");

        let ModuleCallOutcome::Pending(_) = host
            .call_module(OwnerId(0), CAMERA_MODULE, OpId(4), Value::Null, None)
            .expect("start capture")
        else {
            panic!("expected pending");
        };
        let ModuleCallOutcome::Stream { .. } = host
            .call_module(OwnerId(0), CAMERA_MODULE, OpId(5), Value::Null, None)
            .expect("start stream")
        else {
            panic!("expected stream");
        };
        *ch.lock().unwrap() = Some(href);
        *cn.lock().unwrap() = Some(cam);
    });
    h.engine
        .handle
        .update_input(mount, Value::Null)
        .expect("run");
    h.engine.settle();

    let href = created_handle.lock().unwrap().expect("handle");
    let cam_node = created_node.lock().unwrap().expect("cam_node");
    assert_eq!(h.engine.handle.handle_stats().live, 1);
    assert_eq!(h.engine.handle.handle_stats().active_leases, 1);
    assert_eq!(h.tracker.take_authorized().len(), 1);
    let _ = h.take_renderer_messages(target); // drain initial Set batch

    let (responder, guard, task_cancel) = h
        .tracker
        .pending_responders
        .lock()
        .unwrap()
        .pop()
        .expect("responder");
    let (stream_sender, stream_cancel, stream_control_cancels) = h
        .tracker
        .stream_senders
        .lock()
        .unwrap()
        .pop()
        .expect("stream");

    let dispatches_before = h.driver.dispatches();
    h.observer.take_events();

    // Deliver a late completion BEFORE revocation settles? No, let's test BOTH:
    // Queue a completion AND revoke grant before the next engine turn!
    let _ = responder.deliver_ok(Value::Str("secret-frame".into()));
    drop(guard);
    let _ = stream_sender.try_send(StreamUpdate::Item(Value::Str("late-stream-item".into())));
    h.engine
        .handle
        .revoke_grant("camera")
        .expect("revoke camera");
    h.engine.settle();

    // 1. Task & stream were cancelled; late completions & items NEVER entered the VM!
    assert!(task_cancel.is_cancelled());
    assert!(stream_cancel.is_cancelled());
    assert_eq!(stream_control_cancels.load(Ordering::Acquire), 1);
    assert_eq!(
        h.driver.dispatches(),
        dispatches_before,
        "revoked completions and stream items must be dropped silently without entering VM"
    );
    assert!(h.driver.take_tasks().is_empty());
    assert!(h.driver.take_streams().is_empty());

    // 2. Module received on_grants_changed with incremented epoch and empty "camera".
    let grant_updates = h.tracker.take_grants_changed();
    assert_eq!(grant_updates.len(), 1);
    assert_eq!(grant_updates[0].0, GrantEpoch(1));
    assert!(!grant_updates[0].1.contains("camera"));

    // 3. Handle retired: lease revoked, release_handle called ONCE, Op::Reset emitted to renderer!
    assert_eq!(h.tracker.take_revoked().len(), 1);
    assert_eq!(h.tracker.released_count(href), 1);
    assert_eq!(h.engine.handle.handle_stats().live, 0);
    assert_eq!(h.engine.handle.handle_stats().active_leases, 0);

    let messages = h.take_renderer_messages(target);
    assert!(
        !messages.is_empty(),
        "expected Op::Reset batch on revocation"
    );
    let saw_reset = messages.iter().any(|msg| match msg {
        ToRenderer::Batch(batch) => batch.ops.iter().any(|op| {
            matches!(
                op,
                Op::Reset {
                    id,
                    prop
                } if *id == cam_node && *prop == CAMERA_CONTROLLER_PROP
            )
        }),
        _ => false,
    });
    assert!(
        saw_reset,
        "expected Op::Reset for bound controller prop: {messages:?}"
    );

    // 4. Observer received LifecycleEvent::GrantRevoked with epoch 1.
    let lifecycle = h.observer.take_events();
    assert!(lifecycle.iter().any(|ev| matches!(
        ev,
        LifecycleEvent::GrantRevoked {
            epoch: GrantEpoch(1),
            ..
        }
    )));

    // 5. Dispose mount afterwards: release_handle MUST still be 1 (never double-released!).
    h.engine.handle.dispose(mount).expect("dispose");
    h.engine.settle();
    assert_eq!(h.tracker.released_count(href), 1);
}

// ---------------------------------------------------------------------------
// 2. Trust isolation & Session retirement
// ---------------------------------------------------------------------------

#[test]
fn trust_isolation_across_contexts_and_session_retirement() {
    let candidate = security_pack("app", &[CAMERA_MODULE], &["camera"]);
    let policy = GrantPolicy::deny_all().allow("app", ["camera"]);
    let limits = Limits {
        ui_contexts: 3,
        headless_contexts: 2,
        host_heap_bytes: 128 * 1024 * 1024,
        ..Limits::default()
    };
    let mut h = Harness::new(limits, policy, candidate);
    let bundle = h
        .engine
        .handle
        .load_bundle(&BTreeMap::new())
        .expect("bundle");

    // Mount session 1 WITH camera grant, and session 2 WITHOUT grants (session identity alone
    // must never grant access!).
    let m1 = h
        .engine
        .handle
        .mount_in_session(
            MountRequest {
                surface: SurfaceId(1),
                kind: MountKind::Ui,
                bundle: bundle.clone(),
                env: env(),
                input: None,
            },
            SessionGen(1),
            ["camera"].into_iter().collect(),
        )
        .expect("m1");
    let m2 = h
        .engine
        .handle
        .mount_in_session(
            MountRequest {
                surface: SurfaceId(2),
                kind: MountKind::Ui,
                bundle: bundle.clone(),
                env: env(),
                input: None,
            },
            SessionGen(2),
            GrantSet::new(),
        )
        .expect("m2");
    let hl1 = h
        .engine
        .handle
        .start_headless(
            HeadlessRequest::new(bundle.clone(), env())
                .session(SessionGen(1))
                .grant("camera"),
        )
        .expect("hl1");
    let hl2 = h
        .engine
        .handle
        .start_headless(HeadlessRequest::new(bundle.clone(), env()).session(SessionGen(2)))
        .expect("hl2");
    h.engine.settle();

    // Open a handle in m1 (Session 1).
    let s1_handle: Arc<Mutex<Option<HandleRef>>> = Arc::default();
    let s1h = s1_handle.clone();
    h.driver.run(move |host, _| {
        let ModuleCallOutcome::Ready(Value::Handle(href)) = host
            .call_module(OwnerId(0), CAMERA_MODULE, OpId(1), Value::Null, None)
            .expect("open in s1")
        else {
            panic!("expected handle");
        };
        *s1h.lock().unwrap() = Some(href);
    });
    h.engine.handle.update_input(m1, Value::Null).expect("m1");
    h.engine.settle();
    let href_s1 = s1_handle.lock().unwrap().expect("href_s1");

    // In m2 (Session 2): without grants, camera is denied. Even after granting camera to m2,
    // m2 CANNOT verify or close m1's handle!
    h.driver.run(|host, _| {
        assert_eq!(
            host.check_module_access(CAMERA_MODULE)
                .expect_err("session identity alone grants no access")
                .code,
            FaultCode::Denied
        );
    });
    h.engine.handle.update_input(m2, Value::Null).expect("m2");
    h.engine.settle();

    h.engine.handle.grant_mount(m2, "camera").expect("grant m2");
    h.engine.settle();
    h.driver.run(move |host, _| {
        assert_eq!(
            host.call_module(
                OwnerId(0),
                CAMERA_MODULE,
                OpId(2),
                Value::Handle(href_s1),
                None
            )
            .expect_err("cross-context verify must fail")
            .code,
            FaultCode::StaleHandle
        );
        assert_eq!(
            host.call_module(
                OwnerId(0),
                CAMERA_MODULE,
                OpId(3),
                Value::Handle(href_s1),
                None
            )
            .expect_err("cross-context close must fail")
            .code,
            FaultCode::StaleHandle
        );
    });
    h.engine.handle.update_input(m2, Value::Null).expect("m2");
    h.engine.settle();

    // Retire SessionGen(1):
    // - Advances active session generation BEFORE retirement
    // - Disposes m1 and cancels hl1, releasing href_s1 once
    // - Leaves m2 and hl2 (SessionGen(2)) completely intact!
    h.observer.take_events();
    h.engine
        .handle
        .retire_session(SessionGen(1))
        .expect("retire s1");
    assert!(
        h.engine.handle.session() > SessionGen(1),
        "session generation must advance immediately before cancellation"
    );
    // Mounting again into retired SessionGen(1) is refused!
    assert_eq!(
        h.engine.handle.mount_in_session(
            MountRequest {
                surface: SurfaceId(1),
                kind: MountKind::Ui,
                bundle: bundle.clone(),
                env: env(),
                input: None,
            },
            SessionGen(1),
            GrantSet::new(),
        ),
        Err(Refused::Retired)
    );
    h.engine.settle();

    assert_eq!(h.tracker.released_count(href_s1), 1);
    assert_eq!(h.engine.handle.handle_stats().live, 0);
    let events = h.observer.take_events();
    assert!(events.contains(&LifecycleEvent::SessionRetired {
        session: SessionGen(1)
    }));
    // m1 and hl1 are gone; m2 and hl2 are still alive!
    assert_eq!(
        h.engine.handle.update_input(m1, Value::Null),
        Err(Refused::NoMount)
    );
    assert_eq!(h.engine.handle.cancel_headless(hl1), Err(Refused::NoMount));
    h.engine
        .handle
        .update_input(m2, Value::Null)
        .expect("m2 survived");
    h.engine.handle.dispose_headless(hl2).expect("hl2 survived");
    h.engine.settle();

    // Fresh mount on SurfaceId(1) (even for same account!) succeeds cleanly in the new session!
    let fresh = h
        .engine
        .handle
        .mount_with_grants(
            MountRequest {
                surface: SurfaceId(1),
                kind: MountKind::Ui,
                bundle,
                env: env(),
                input: None,
            },
            ["camera"].into_iter().collect(),
        )
        .expect("fresh mount after retirement");
    h.engine.settle();
    h.engine.handle.dispose(fresh).expect("dispose fresh");
    h.engine.settle();
}

// ---------------------------------------------------------------------------
// 3. Controller handles, owner ancestry, opt-in authorize_lease, detach/rotate/repair,
//    single release on close/owner-dispose/teardown/failure, and plain-data rejection
// ---------------------------------------------------------------------------

#[test]
fn controller_handle_ancestry_opt_in_lease_detach_rotate_and_exactly_once_release() {
    let candidate = security_pack("app", &[CAMERA_MODULE, NO_LEASE_MODULE], &["camera"]);
    let policy = GrantPolicy::deny_all().allow("app", ["camera"]);
    let mut h = Harness::new(Limits::default(), policy, candidate);
    let bundle = h
        .engine
        .handle
        .load_bundle(&BTreeMap::new())
        .expect("bundle");
    let mount = h
        .engine
        .handle
        .mount_with_grants(
            MountRequest {
                surface: SurfaceId(1),
                kind: MountKind::Ui,
                bundle,
                env: env(),
                input: None,
            },
            ["camera"].into_iter().collect(),
        )
        .expect("mount");
    h.engine.settle();

    // Before attach: test ancestry, handle binding, non-handle prop rejection, and no-lease module!
    let parent_handle_slot: Arc<Mutex<Option<HandleRef>>> = Arc::default();
    let child_handle_slot: Arc<Mutex<Option<HandleRef>>> = Arc::default();
    let child_owner_slot: Arc<Mutex<Option<OwnerId>>> = Arc::default();
    let cam_node_slot: Arc<Mutex<Option<NodeId>>> = Arc::default();
    let no_lease_node_slot: Arc<Mutex<Option<NodeId>>> = Arc::default();

    let ph = parent_handle_slot.clone();
    let ch = child_handle_slot.clone();
    let co = child_owner_slot.clone();
    let cn = cam_node_slot.clone();
    let nln = no_lease_node_slot.clone();

    h.driver.run(move |host, comps| {
        let root = host
            .create(
                OwnerId(0),
                find_comp(comps, perigee_builtins::components::view::NAME),
            )
            .expect("root");
        let parent_cam = host
            .create(OwnerId(0), find_comp(comps, CAMERA_VIEW))
            .expect("parent_cam");
        let no_lease_node = host
            .create(OwnerId(0), find_comp(comps, NO_LEASE_VIEW))
            .expect("no_lease_node");

        let child_owner = host.open_owner(OwnerId(0)).expect("child owner");
        let child_cam = host
            .create(child_owner, find_comp(comps, CAMERA_VIEW))
            .expect("child_cam");

        let ModuleCallOutcome::Ready(Value::Handle(parent_handle)) = host
            .call_module(OwnerId(0), CAMERA_MODULE, OpId(1), Value::Null, None)
            .expect("parent handle")
        else {
            panic!("handle");
        };
        let ModuleCallOutcome::Ready(Value::Handle(child_handle)) = host
            .call_module(child_owner, CAMERA_MODULE, OpId(1), Value::Null, None)
            .expect("child handle")
        else {
            panic!("handle");
        };
        let ModuleCallOutcome::Ready(Value::Handle(no_lease_handle)) = host
            .call_module(OwnerId(0), NO_LEASE_MODULE, OpId(1), Value::Null, None)
            .expect("no_lease handle")
        else {
            panic!("handle");
        };

        // 1. Child-owned handle rejected on longer-lived parent node!
        assert_eq!(
            host.set(
                parent_cam,
                CAMERA_CONTROLLER_PROP,
                &Value::Handle(child_handle)
            )
            .expect_err("child handle cannot bind to parent node")
            .code,
            FaultCode::InvalidArgument
        );

        // 2. Handle rejected on non-handle prop (label is Kind::Str)!
        assert_eq!(
            host.set(parent_cam, PropId(2), &Value::Handle(parent_handle))
                .expect_err("handle rejected on non-handle prop")
                .code,
            FaultCode::InvalidProp
        );

        // 3. Wrong handle kind rejected on CAMERA_VIEW!
        assert_eq!(
            host.set(
                parent_cam,
                CAMERA_CONTROLLER_PROP,
                &Value::Handle(no_lease_handle)
            )
            .expect_err("wrong provider handle rejected")
            .code,
            FaultCode::InvalidProp
        );

        // 4. Parent-owned handle binds cleanly onto both parent_cam and descendant child_cam!
        host.set(
            parent_cam,
            CAMERA_CONTROLLER_PROP,
            &Value::Handle(parent_handle),
        )
        .expect("parent handle on parent node");
        host.set(
            child_cam,
            CAMERA_CONTROLLER_PROP,
            &Value::Handle(child_handle),
        )
        .expect("child handle on same-owner node");

        // 5. Unattached binding of no_lease_handle stores placeholder, stripped on attach!
        host.set(no_lease_node, PropId(1), &Value::Handle(no_lease_handle))
            .expect("unattached placeholder");

        host.place(root, parent_cam, None).expect("place");
        host.place(root, child_cam, None).expect("place");
        host.place(root, no_lease_node, None).expect("place");
        host.place(NodeId::SURFACE, root, None).expect("place root");

        *ph.lock().unwrap() = Some(parent_handle);
        *ch.lock().unwrap() = Some(child_handle);
        *co.lock().unwrap() = Some(child_owner);
        *cn.lock().unwrap() = Some(parent_cam);
        *nln.lock().unwrap() = Some(no_lease_node);
    });
    h.engine
        .handle
        .update_input(mount, Value::Null)
        .expect("run");
    h.engine.settle();

    let parent_handle = parent_handle_slot.lock().unwrap().expect("ph");
    let child_handle = child_handle_slot.lock().unwrap().expect("ch");
    let child_owner = child_owner_slot.lock().unwrap().expect("co");
    let parent_cam = cam_node_slot.lock().unwrap().expect("cn");
    let no_lease_node = no_lease_node_slot.lock().unwrap().expect("nln");

    // Plain-data handle rejection on host inputs & host events!
    assert!(matches!(
        h.engine
            .handle
            .update_input(mount, Value::Handle(parent_handle)),
        Err(Refused::Invalid(_))
    ));
    assert!(matches!(
        h.engine.handle.update_input(
            mount,
            Value::record([("nested", Value::List(vec![Value::Handle(parent_handle)]))])
        ),
        Err(Refused::Invalid(_))
    ));
    assert!(matches!(
        h.engine
            .handle
            .send_host_event(HostEvent::new("ch", Value::Handle(parent_handle))),
        Err(Refused::Invalid(_))
    ));
    assert!(matches!(
        h.engine.handle.start_headless(
            HeadlessRequest::new(h.engine.handle.bundle().unwrap(), env())
                .input(Value::Handle(parent_handle))
        ),
        Err(Refused::Invalid(_))
    ));

    // Attach A1: snapshot authorizes leases for parent_handle & child_handle,
    // while no_lease_module's default authorize_lease DENIES so no_lease_node has NO handle prop!
    let t1 = h.attach(mount, 1);
    let msgs1 = h.take_renderer_messages(t1);
    assert_eq!(msgs1.len(), 1);
    let ToRenderer::Snapshot(snap1) = &msgs1[0] else {
        panic!("expected snapshot");
    };
    let auth1 = h.tracker.take_authorized();
    assert_eq!(auth1.len(), 2);
    assert!(auth1.iter().all(|(_, att, _, _)| *att == AttachmentId(1)));
    assert_eq!(h.engine.handle.handle_stats().active_leases, 2);

    // Verify no_lease_node has NO handle prop in snapshot (module did not opt into authorize_lease).
    let no_lease_rec = snap1
        .nodes
        .iter()
        .find(|n| n.id == no_lease_node)
        .expect("no_lease_node");
    assert!(
        !no_lease_rec.props.contains_key(&PropId(1)),
        "module without authorize_lease must not yield a renderer lease"
    );

    // While attached on A1, setting no_lease_handle directly fails immediately with Denied!
    h.driver.run(move |host, _| {
        let ModuleCallOutcome::Ready(Value::Handle(nlh)) = host
            .call_module(OwnerId(0), NO_LEASE_MODULE, OpId(1), Value::Null, None)
            .expect("open")
        else {
            panic!("handle");
        };
        assert_eq!(
            host.set(no_lease_node, PropId(1), &Value::Handle(nlh))
                .expect_err("must deny")
                .code,
            FaultCode::Denied
        );
    });
    h.engine
        .handle
        .update_input(mount, Value::Null)
        .expect("run");
    h.engine.settle();

    // Direct ToEngine::Event carrying PropValue::Handle is rejected by EngineHandle::send too!
    assert!(matches!(
        h.engine.handle.send(ToEngine::Event(Event {
            target: t1,
            node: parent_cam,
            binding_gen: BindingGen(1),
            observed_rev: snap1.rev,
            name: EventId(1),
            seq: 1,
            payload: PropSet::from([(
                PropId(1),
                PropValue::Handle(HandleLease {
                    lease_id: LeaseId(1),
                    attachment: t1.attachment,
                    kind_hash: parent_handle.kind_hash,
                    generation: parent_handle.generation,
                }),
            )]),
        })),
        Err(Refused::Invalid(_))
    ));

    // Detach A1: revokes both leases on A1, but keeps controllers ALIVE (release_handle NOT called)!
    h.detach(t1, snap1.rev);
    let rev1 = h.tracker.take_revoked();
    assert_eq!(rev1.len(), 2);
    assert_eq!(
        h.tracker.total_released(),
        0,
        "detach must NOT release controllers"
    );
    assert_eq!(h.engine.handle.handle_stats().active_leases, 0);
    assert_eq!(h.engine.handle.handle_stats().live, 4); // parent, child, and 2 no_lease handles

    // Rotation / Reattach A2: issues fresh leases on AttachmentId(2) without replaying commands!
    let t2 = h.attach(mount, 2);
    let msgs2 = h.take_renderer_messages(t2);
    assert_eq!(msgs2.len(), 1);
    let ToRenderer::Snapshot(snap2) = &msgs2[0] else {
        panic!("expected snapshot");
    };
    let auth2 = h.tracker.take_authorized();
    assert_eq!(auth2.len(), 2);
    assert!(auth2.iter().all(|(_, att, _, lease)| {
        *att == AttachmentId(2) && auth1.iter().all(|(_, _, _, old)| old != lease)
    }));
    let parent_rec = snap2
        .nodes
        .iter()
        .find(|n| n.id == parent_cam)
        .expect("parent_cam");
    let Some(PropValue::Handle(lease_a2)) = parent_rec.props.get(&CAMERA_CONTROLLER_PROP) else {
        panic!("expected handle lease on snapshot");
    };
    assert_eq!(lease_a2.attachment, AttachmentId(2));
    assert_eq!(lease_a2.generation, parent_handle.generation);
    assert_eq!(
        lease_a2.kind_hash,
        handle_kind_hash(CAMERA_MODULE, "session")
    );
    h.engine
        .handle
        .send(ToEngine::Ack(Ack {
            target: t2,
            rev: snap2.rev,
        }))
        .expect("ack snap2");
    h.engine.settle();

    // Dispose child_owner: revokes child_handle's lease & calls release_handle(child_handle) ONCE,
    // while parent_handle remains live and leased!
    h.driver.run(move |host, _| {
        host.release_owner(child_owner)
            .expect("release child owner");
    });
    h.engine
        .handle
        .update_input(mount, Value::Null)
        .expect("run");
    h.engine.settle();
    assert_eq!(h.tracker.released_count(child_handle), 1);
    assert_eq!(h.tracker.released_count(parent_handle), 0);
    assert_eq!(h.tracker.take_revoked().len(), 1);
    assert_eq!(h.engine.handle.handle_stats().active_leases, 1);

    // Explicit close_handle(parent_handle): revokes lease, emits Op::Reset, calls release_handle ONCE!
    let _ = h.take_renderer_messages(t2);
    h.driver.run(move |host, _| {
        host.call_module(
            OwnerId(0),
            CAMERA_MODULE,
            OpId(3),
            Value::Handle(parent_handle),
            None,
        )
        .expect("close handle");
        // Closing again returns StaleHandle.
        assert_eq!(
            host.call_module(
                OwnerId(0),
                CAMERA_MODULE,
                OpId(3),
                Value::Handle(parent_handle),
                None
            )
            .expect_err("second close stale")
            .code,
            FaultCode::StaleHandle
        );
    });
    h.engine
        .handle
        .update_input(mount, Value::Null)
        .expect("run");
    h.engine.settle();
    assert_eq!(h.tracker.released_count(parent_handle), 1);
    assert_eq!(h.tracker.take_revoked().len(), 1);
    assert_eq!(h.engine.handle.handle_stats().active_leases, 0);

    let after_close = h.take_renderer_messages(t2);
    assert!(after_close.iter().any(|msg| matches!(
        msg,
        ToRenderer::Batch(batch) if batch.ops.iter().any(|op| matches!(
            op,
            Op::Reset { id, prop } if *id == parent_cam && *prop == CAMERA_CONTROLLER_PROP
        ))
    )));

    // Dispose mount: release counts stay at exactly 1 and live handles return to 0!
    h.engine.handle.dispose(mount).expect("dispose");
    h.engine.settle();
    assert_eq!(h.tracker.released_count(parent_handle), 1);
    assert_eq!(h.tracker.released_count(child_handle), 1);
    assert_eq!(h.engine.handle.handle_stats().live, 0);
    assert_eq!(h.engine.handle.handle_stats().active_leases, 0);
}

#[test]
fn vm_failure_teardown_releases_live_handles_once_and_enforces_handle_limit() {
    let candidate = security_pack("app", &[CAMERA_MODULE], &["camera"]);
    let policy = GrantPolicy::deny_all().allow("app", ["camera"]);
    let limits = Limits {
        handles_per_context: 2,
        ..Limits::default()
    };
    let mut h = Harness::new(limits, policy, candidate);
    let bundle = h
        .engine
        .handle
        .load_bundle(&BTreeMap::new())
        .expect("bundle");
    let mount = h
        .engine
        .handle
        .mount_with_grants(
            MountRequest {
                surface: SurfaceId(1),
                kind: MountKind::Ui,
                bundle,
                env: env(),
                input: None,
            },
            ["camera"].into_iter().collect(),
        )
        .expect("mount");
    h.engine.settle();

    let handles: Arc<Mutex<Vec<HandleRef>>> = Arc::default();
    let hs = handles.clone();
    h.driver.run(move |host, _| {
        for _ in 0..2 {
            let ModuleCallOutcome::Ready(Value::Handle(href)) = host
                .call_module(OwnerId(0), CAMERA_MODULE, OpId(1), Value::Null, None)
                .expect("open")
            else {
                panic!("handle");
            };
            hs.lock().unwrap().push(href);
        }
        // Third handle hits handles_per_context = 2!
        assert_eq!(
            host.call_module(OwnerId(0), CAMERA_MODULE, OpId(1), Value::Null, None)
                .expect_err("limit exceeded")
                .code,
            FaultCode::Limit
        );
    });
    h.engine
        .handle
        .update_input(mount, Value::Null)
        .expect("run");
    h.engine.settle();
    let stats = h.engine.handle.handle_stats();
    assert_eq!(stats.live, 2);
    assert_eq!(stats.peak, 2);
    assert_eq!(stats.refusals, 1);

    // Force a VM failure (`End::Failed` drops Surface without calling `dispose`).
    *h.driver.fail_next.lock().unwrap() = true;
    h.engine
        .handle
        .update_input(mount, Value::Null)
        .expect("fault");
    h.engine.settle();

    // Both handles must have been released exactly once on Drop, returning live to 0!
    for href in handles.lock().unwrap().iter() {
        assert_eq!(h.tracker.released_count(*href), 1);
    }
    assert_eq!(h.engine.handle.handle_stats().live, 0);
}

// ---------------------------------------------------------------------------
// 4. Headless OS permission denial at start & mid-flight grant revocation
// ---------------------------------------------------------------------------

#[test]
fn headless_denies_missing_grants_at_start_and_revokes_mid_flight() {
    let candidate = security_pack("app", &[CAMERA_MODULE], &["camera", "capture"]);
    let policy = GrantPolicy::deny_all().allow("app", ["camera", "capture"]);
    let mut h = Harness::new(Limits::default(), policy, candidate);
    let bundle = h
        .engine
        .handle
        .load_bundle(&BTreeMap::new())
        .expect("bundle");

    // 1. Start headless WITHOUT grants -> denied immediately at start.
    let denied_ok = Arc::new(AtomicUsize::new(0));
    let dok = denied_ok.clone();
    h.driver.run(move |host, _| {
        assert_eq!(
            host.check_module_access(CAMERA_MODULE)
                .expect_err("denied")
                .code,
            FaultCode::Denied
        );
        assert_eq!(
            host.call_module(OwnerId(0), CAMERA_MODULE, OpId(4), Value::Null, None)
                .expect_err("denied")
                .code,
            FaultCode::Denied
        );
        dok.fetch_add(1, Ordering::AcqRel);
    });
    let hl_denied = h
        .engine
        .handle
        .start_headless(HeadlessRequest::new(bundle.clone(), env()))
        .expect("start headless");
    h.engine.settle();
    assert_eq!(denied_ok.load(Ordering::Acquire), 1);
    h.engine
        .handle
        .dispose_headless(hl_denied)
        .expect("dispose");
    h.engine.settle();

    // 2. Start headless WITH grants, open handle + async task + ordered stream, then revoke mid-flight!
    let hl_handle: Arc<Mutex<Option<HandleRef>>> = Arc::default();
    let hh = hl_handle.clone();
    h.driver.run(move |host, _| {
        host.check_module_access(CAMERA_MODULE).expect("allowed");
        let ModuleCallOutcome::Ready(Value::Handle(href)) = host
            .call_module(OwnerId(0), CAMERA_MODULE, OpId(1), Value::Null, None)
            .expect("open")
        else {
            panic!("handle");
        };
        let ModuleCallOutcome::Pending(_) = host
            .call_module(OwnerId(0), CAMERA_MODULE, OpId(4), Value::Null, None)
            .expect("async")
        else {
            panic!("pending");
        };
        let ModuleCallOutcome::Stream { .. } = host
            .call_module(OwnerId(0), CAMERA_MODULE, OpId(5), Value::Null, None)
            .expect("stream")
        else {
            panic!("stream");
        };
        *hh.lock().unwrap() = Some(href);
    });
    let hl = h
        .engine
        .handle
        .start_headless(
            HeadlessRequest::new(bundle, env())
                .grant("camera")
                .grant("capture"),
        )
        .expect("start headless");
    h.engine.settle();

    let href = hl_handle.lock().unwrap().expect("href");
    let (responder, guard, task_cancel) = h
        .tracker
        .pending_responders
        .lock()
        .unwrap()
        .pop()
        .expect("responder");
    let (stream_sender, stream_cancel, stream_cancels) = h
        .tracker
        .stream_senders
        .lock()
        .unwrap()
        .pop()
        .expect("stream");

    let dispatches_before = h.driver.dispatches();
    h.observer.take_events();

    // Revoke "camera" mid-flight while async task and stream complete!
    let _ = responder.deliver_ok(Value::Str("headless-late-result".into()));
    drop(guard);
    let _ = stream_sender.try_send(StreamUpdate::Item(Value::Str("headless-late-item".into())));
    h.engine
        .handle
        .revoke_headless_grant(hl, "camera")
        .expect("revoke");
    h.engine.settle();

    assert!(task_cancel.is_cancelled());
    assert!(stream_cancel.is_cancelled());
    assert_eq!(stream_cancels.load(Ordering::Acquire), 1);
    assert_eq!(
        h.driver.dispatches(),
        dispatches_before,
        "revoked headless completions must never enter VM"
    );
    assert_eq!(h.tracker.released_count(href), 1);
    assert_eq!(h.engine.handle.handle_stats().live, 0);
    assert!(h.observer.take_events().iter().any(|ev| matches!(
        ev,
        LifecycleEvent::GrantRevoked { context, .. } if *context == hl.context
    )));

    h.engine.handle.dispose_headless(hl).expect("dispose");
    h.engine.settle();
    assert_eq!(h.tracker.released_count(href), 1);
}

// ---------------------------------------------------------------------------
// 5. Memory pressure trims text cache while preserving active tree & accepted inputs
// ---------------------------------------------------------------------------

#[test]
fn memory_pressure_trims_text_cache_while_preserving_tree_and_inputs() {
    let observer = Arc::new(LifecycleLog::default());
    let world = World::new(Limits::default());
    let mut engine = world
        .builder(Some(security_renderer()))
        .plugin(SecurityPlugin {
            tracker: CameraTracker::default(),
            observer: observer.clone(),
        })
        .build()
        .expect("engine")
        .manual();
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
    let target = Target {
        surface: mount.surface,
        mount_gen: mount.mount_gen,
        attachment: AttachmentId(1),
    };
    engine
        .handle
        .send(ToEngine::Control(Control {
            target,
            kind: ControlKind::Attach,
            seen: Rev(0),
        }))
        .expect("attach");
    engine
        .handle
        .send(ToEngine::Env(EnvUpdate {
            target,
            env_rev: EnvRev(1),
            env: env(),
        }))
        .expect("env");
    engine.settle();

    // Populate cache with two distinct label strings, then verify cache hit when switching back.
    engine
        .handle
        .update_input(mount, Value::Str("set:draft-alpha".into()))
        .expect("set alpha");
    engine.settle();
    engine
        .handle
        .update_input(mount, Value::Str("set:draft-beta".into()))
        .expect("set beta");
    engine.settle();
    let populated = world.text.take();
    assert!(!populated.is_empty(), "initial layout measured text");

    // Switching back to "draft-alpha" hits the text cache (0 fresh port calls).
    engine
        .handle
        .update_input(mount, Value::Str("set:draft-alpha".into()))
        .expect("set alpha again");
    engine.settle();
    assert!(
        world.text.take().is_empty(),
        "cached text should hit without calling TextPort"
    );

    observer.take_events();
    engine
        .handle
        .memory_pressure(MemoryPressure::Moderate)
        .expect("moderate");
    engine
        .handle
        .memory_pressure(MemoryPressure::Critical)
        .expect("critical");
    // Queue a host input alongside memory pressure to prove accepted inputs are preserved AND
    // previously cached "draft-beta" now misses after Critical cleared the cache!
    engine
        .handle
        .update_input(mount, Value::Str("set:draft-beta".into()))
        .expect("accepted input");
    engine.settle();

    let events = observer.take_events();
    assert!(events.contains(&LifecycleEvent::MemoryPressure {
        level: MemoryPressure::Moderate
    }));
    assert!(events.contains(&LifecycleEvent::MemoryPressure {
        level: MemoryPressure::Critical
    }));

    let inspection = engine.handle.inspect(SurfaceId(1)).expect("inspect");
    assert_eq!(inspection.nodes.len(), 4, "retained tree stayed intact");
    let remeasured = world.text.take();
    assert!(
        remeasured
            .iter()
            .any(|req| req.content.spans.iter().any(|s| s.text == "draft-beta")),
        "Critical memory pressure must clear cached text entries so draft-beta re-measures: {remeasured:?}"
    );

    engine.handle.dispose(mount).expect("dispose");
    engine.settle();
}

#[test]
fn handle_prop_replace_reset_subtree_remove_and_resync_repair_manage_leases_cleanly() {
    let candidate = security_pack("app", &[CAMERA_MODULE], &["camera"]);
    let policy = GrantPolicy::deny_all().allow("app", ["camera"]);
    let mut h = Harness::new(Limits::default(), policy, candidate);
    let bundle = h
        .engine
        .handle
        .load_bundle(&BTreeMap::new())
        .expect("bundle");
    let mount = h
        .engine
        .handle
        .mount_with_grants(
            MountRequest {
                surface: SurfaceId(1),
                kind: MountKind::Ui,
                bundle,
                env: env(),
                input: None,
            },
            ["camera"].into_iter().collect(),
        )
        .expect("mount");
    h.engine.settle();
    let t1 = h.attach(mount, 1);
    let msgs = h.take_renderer_messages(t1);
    let ToRenderer::Snapshot(snap0) = &msgs[0] else {
        panic!("snapshot");
    };
    h.engine
        .handle
        .send(ToEngine::Ack(Ack {
            target: t1,
            rev: snap0.rev,
        }))
        .expect("ack");
    h.engine.settle();

    let handles_slot: Arc<Mutex<Vec<HandleRef>>> = Arc::default();
    let nodes_slot: Arc<Mutex<Vec<NodeId>>> = Arc::default();
    let hs = handles_slot.clone();
    let ns = nodes_slot.clone();
    h.driver.run(move |host, comps| {
        let root = host
            .create(
                OwnerId(0),
                find_comp(comps, perigee_builtins::components::view::NAME),
            )
            .expect("root");
        let wrapper = host
            .create(
                OwnerId(0),
                find_comp(comps, perigee_builtins::components::view::NAME),
            )
            .expect("wrapper");
        let cam = host
            .create(OwnerId(0), find_comp(comps, CAMERA_VIEW))
            .expect("cam");
        let ModuleCallOutcome::Ready(Value::Handle(h1)) = host
            .call_module(OwnerId(0), CAMERA_MODULE, OpId(1), Value::Null, None)
            .expect("h1")
        else {
            panic!("handle");
        };
        let ModuleCallOutcome::Ready(Value::Handle(h2)) = host
            .call_module(OwnerId(0), CAMERA_MODULE, OpId(1), Value::Null, None)
            .expect("h2")
        else {
            panic!("handle");
        };
        host.set(cam, CAMERA_CONTROLLER_PROP, &Value::Handle(h1))
            .expect("bind h1");
        host.place(wrapper, cam, None).expect("place cam");
        host.place(root, wrapper, None).expect("place wrapper");
        host.place(NodeId::SURFACE, root, None).expect("place root");
        *hs.lock().unwrap() = vec![h1, h2];
        *ns.lock().unwrap() = vec![wrapper, cam];
    });
    h.engine
        .handle
        .update_input(mount, Value::Null)
        .expect("run");
    h.engine.settle();

    let handles = handles_slot.lock().unwrap().clone();
    let (h1, h2) = (handles[0], handles[1]);
    let nodes = nodes_slot.lock().unwrap().clone();
    let (wrapper, cam) = (nodes[0], nodes[1]);
    let auth_initial = h.tracker.take_authorized();
    assert_eq!(auth_initial.len(), 1);
    assert_eq!(auth_initial[0].0, h1);
    let lease_h1 = auth_initial[0].3;
    assert_eq!(h.engine.handle.handle_stats().active_leases, 1);

    let msgs = h.take_renderer_messages(t1);
    let ToRenderer::Batch(b1) = msgs.last().expect("batch") else {
        panic!("expected batch");
    };
    h.engine
        .handle
        .send(ToEngine::Ack(Ack {
            target: t1,
            rev: b1.rev,
        }))
        .expect("ack");
    h.engine.settle();

    // Replace h1 with h2 on cam -> revokes lease_h1 and authorizes a new lease for h2!
    h.driver.run(move |host, _| {
        host.set(cam, CAMERA_CONTROLLER_PROP, &Value::Handle(h2))
            .expect("replace with h2");
    });
    h.engine
        .handle
        .update_input(mount, Value::Null)
        .expect("run");
    h.engine.settle();
    assert_eq!(h.tracker.take_revoked(), vec![(h1, lease_h1)]);
    let auth_h2 = h.tracker.take_authorized();
    assert_eq!(auth_h2.len(), 1);
    assert_eq!(auth_h2[0].0, h2);
    let lease_h2 = auth_h2[0].3;
    assert_ne!(lease_h2, lease_h1);
    assert_eq!(h.engine.handle.handle_stats().active_leases, 1);

    let msgs = h.take_renderer_messages(t1);
    let ToRenderer::Batch(b2) = msgs.last().expect("batch") else {
        panic!("expected batch");
    };
    let rev_before_resync = b2.rev;
    h.engine
        .handle
        .send(ToEngine::Ack(Ack {
            target: t1,
            rev: rev_before_resync,
        }))
        .expect("ack");
    h.engine.settle();

    // Resync (repair) on same attachment revokes stale lease_h2 and stamps fresh lease on Snapshot!
    h.engine
        .handle
        .send(ToEngine::Control(Control {
            target: t1,
            kind: ControlKind::Resync,
            seen: rev_before_resync,
        }))
        .expect("resync");
    h.engine.settle();
    assert_eq!(h.tracker.take_revoked(), vec![(h2, lease_h2)]);
    let auth_repair = h.tracker.take_authorized();
    assert_eq!(auth_repair.len(), 1);
    let lease_repair = auth_repair[0].3;
    assert_ne!(lease_repair, lease_h2);
    assert_eq!(h.engine.handle.handle_stats().active_leases, 1);

    let msgs = h.take_renderer_messages(t1);
    let ToRenderer::Snapshot(repair_snap) = msgs.last().expect("repair snapshot") else {
        panic!("expected repair snapshot");
    };
    let cam_rec = repair_snap.nodes.iter().find(|n| n.id == cam).expect("cam");
    assert_eq!(
        cam_rec.props.get(&CAMERA_CONTROLLER_PROP),
        Some(&PropValue::Handle(HandleLease {
            lease_id: lease_repair,
            attachment: t1.attachment,
            kind_hash: h2.kind_hash,
            generation: h2.generation,
        }))
    );

    // Resetting prop revokes lease_repair; rebinding and removing parent wrapper revokes descendant lease!
    h.driver.run(move |host, _| {
        host.reset(cam, CAMERA_CONTROLLER_PROP).expect("reset");
    });
    h.engine
        .handle
        .update_input(mount, Value::Null)
        .expect("run");
    h.engine.settle();
    assert_eq!(h.tracker.take_revoked(), vec![(h2, lease_repair)]);
    assert_eq!(h.engine.handle.handle_stats().active_leases, 0);

    h.driver.run(move |host, _| {
        host.set(cam, CAMERA_CONTROLLER_PROP, &Value::Handle(h2))
            .expect("rebind h2");
    });
    h.engine
        .handle
        .update_input(mount, Value::Null)
        .expect("run");
    h.engine.settle();
    let auth_rebound = h.tracker.take_authorized();
    assert_eq!(auth_rebound.len(), 1);
    let lease_rebound = auth_rebound[0].3;
    assert_eq!(h.engine.handle.handle_stats().active_leases, 1);

    // Removing ancestor `wrapper` cascades to child `cam` and revokes `lease_rebound`!
    h.driver.run(move |host, _| {
        host.remove(wrapper).expect("remove subtree");
    });
    h.engine
        .handle
        .update_input(mount, Value::Null)
        .expect("run");
    h.engine.settle();
    assert_eq!(h.tracker.take_revoked(), vec![(h2, lease_rebound)]);
    assert_eq!(h.engine.handle.handle_stats().active_leases, 0);
    assert_eq!(h.engine.handle.handle_stats().live, 2);

    h.engine.handle.dispose(mount).expect("dispose");
    h.engine.settle();
    assert_eq!(h.tracker.released_count(h1), 1);
    assert_eq!(h.tracker.released_count(h2), 1);
    assert_eq!(h.engine.handle.handle_stats().live, 0);
}

#[test]
fn a_published_method_runs_only_on_a_live_handle_of_its_kind() {
    let candidate = security_pack("app", &[CAMERA_MODULE, NO_LEASE_MODULE], &["camera"]);
    let policy = GrantPolicy::deny_all().allow("app", ["camera"]);
    let mut h = Harness::new(Limits::default(), policy, candidate);
    let bundle = (h.engine.handle.load_bundle(&BTreeMap::new())).expect("bundle");
    let request = MountRequest {
        surface: SurfaceId(1),
        kind: MountKind::Ui,
        bundle,
        env: env(),
        input: None,
    };
    let grants: GrantSet = ["camera"].into_iter().collect();
    let mount = (h.engine.handle.mount_with_grants(request, grants)).expect("mount");
    h.engine.settle();

    let tracker = h.tracker.clone();
    let done = Arc::new(AtomicUsize::new(0));
    let finished = done.clone();
    h.driver.run(move |host, _| {
        let mut call = |module: &str, op, args| match host.call_module(
            OwnerId(0),
            module,
            OpId(op),
            args,
            None,
        ) {
            Ok(ModuleCallOutcome::Ready(value)) => Ok(value),
            Ok(other) => panic!("not a ready value: {other:?}"),
            Err(error) => Err(error.code),
        };
        let on = |handle: Value| Value::record([("camera", handle)]);
        let camera = call(CAMERA_MODULE, 1, Value::Null).expect("camera");
        let other = call(NO_LEASE_MODULE, 1, Value::Null).expect("other");
        let Value::Handle(href) = camera else {
            panic!("a handle");
        };

        assert_eq!(call(CAMERA_MODULE, 6, on(camera.clone())), Ok(Value::Null));
        assert_eq!(tracker.zooms.load(Ordering::Relaxed), 1);

        // No refusal below reaches the module, which would count it.
        let older = HandleRef {
            generation: href.generation + 1,
            ..href
        };
        let relabelled = HandleRef {
            kind_hash: handle_kind_hash(NO_LEASE_MODULE, "raw"),
            ..href
        };
        for (args, code) in [
            (Value::Null, FaultCode::InvalidArgument),
            (camera.clone(), FaultCode::InvalidArgument),
            (Value::record([]), FaultCode::InvalidArgument),
            (on(Value::Number(1.0)), FaultCode::InvalidArgument),
            (on(other), FaultCode::StaleHandle),
            (on(Value::Handle(older)), FaultCode::StaleHandle),
            (on(Value::Handle(relabelled)), FaultCode::StaleHandle),
        ] {
            assert_eq!(call(CAMERA_MODULE, 6, args.clone()), Err(code), "{args:?}");
        }
        call(CAMERA_MODULE, 3, camera.clone()).expect("close");
        let closed = call(CAMERA_MODULE, 6, on(camera));
        assert_eq!(closed, Err(FaultCode::StaleHandle));
        assert_eq!(tracker.zooms.load(Ordering::Relaxed), 1);
        finished.fetch_add(1, Ordering::Relaxed);
    });
    (h.engine.handle.update_input(mount, Value::Null)).expect("run");
    h.engine.settle();
    assert_eq!(done.load(Ordering::Relaxed), 1);
}
