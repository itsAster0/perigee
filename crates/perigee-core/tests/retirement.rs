//! Revocation and session changes while other work is pending. Zero sleeps or wall-clock reads.

#![forbid(unsafe_code)]

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use common::*;
use perigee_builtins::Components;
use perigee_builtins::components::view;
use perigee_core::*;
use perigee_pack::BundleSnapshot;
use perigee_sdk::{
    Call, ContextScope, LifecycleEvent, Module, ModuleFactory, Observer as SdkObserver, Plugin,
    PluginError, Registrar, Reply, SDK_VERSION,
};
use perigee_test::{FakeFactory, Script};
use perigee_types::error::{FaultCode, Phase};
use perigee_types::pack::Program;
use perigee_types::schema::{
    A11yRole, A11ySpec, ChildRule, ComponentSpec, ComponentTable, EventSpec, Kind, Measure,
    Platform, PropSpec, ProviderSpec,
};
use perigee_types::shared::Group;
use perigee_types::wire::{
    Ack, Control, ControlKind, EnvUpdate, Event, Op, Target, ToEngine, ToRenderer,
};
use perigee_types::{
    AttachmentId, BindingGen, EnvRev, EventId, EventSet, Fault, HandleRef, LeaseId, MemoryPressure,
    ModuleFault, ModuleLimits, ModuleOpSpec, ModuleSpec, NodeId, OpId, OpMode, OwnerId, PropId,
    Rev, SessionGen, SurfaceId, Value, Version, VersionRange,
};
use perigee_vm::{Host, ModuleCallOutcome, ScriptInput, VmConfig, VmFault};

const MODULE: &str = "@test/cam";
const GATED: &str = "@test/gated";
const NEEDS_HANDLE: &str = "@test/needs_handle";
const TAP_GATED: EventId = EventId(1);
const CONTROLLER: PropId = PropId(1);
const ROOT: OwnerId = OwnerId(0);

type Action = Box<dyn FnOnce(&mut dyn Host, &ComponentTable) + Send>;

/// What the module, the observer and the scripts saw.
#[derive(Clone, Default)]
struct Seen {
    released: Arc<Mutex<Vec<HandleRef>>>,
    revoked: Arc<Mutex<Vec<(HandleRef, LeaseId)>>>,
    sessions: Arc<Mutex<Vec<SessionGen>>>,
    lifecycle: Arc<Mutex<Vec<LifecycleEvent>>>,
    refuse_leases: Arc<Mutex<bool>>,
    fail_mounts: Arc<Mutex<bool>>,
    events: Arc<Mutex<usize>>,
    actions: Arc<Mutex<Vec<Action>>>,
}

impl Seen {
    fn next(&self, action: impl FnOnce(&mut dyn Host, &ComponentTable) + Send + 'static) {
        self.actions.lock().unwrap().push(Box::new(action));
    }

    fn lifecycle(&self) -> Vec<LifecycleEvent> {
        std::mem::take(&mut *self.lifecycle.lock().unwrap())
    }

    fn released(&self) -> Vec<HandleRef> {
        self.released.lock().unwrap().clone()
    }
}

struct Cam(Seen);

impl Module for Cam {
    fn call(&mut self, cx: &mut Call<'_>, op: OpId, args: Value) -> Result<Reply, ModuleFault> {
        match (op, args) {
            (OpId(1), _) => Ok(Reply::Ready(Value::Handle(
                cx.register_handle("session", &["camera"])?,
            ))),
            (_, Value::Handle(handle)) => {
                cx.close_handle(handle)?;
                Ok(Reply::Ready(Value::Null))
            }
            _ => Err(ModuleFault::invalid_argument("expected a handle")),
        }
    }

    fn authorize_lease(
        &mut self,
        _handle: HandleRef,
        _attachment: AttachmentId,
        _node: NodeId,
        _lease: LeaseId,
    ) -> Result<(), ModuleFault> {
        if *self.0.refuse_leases.lock().unwrap() {
            return Err(ModuleFault::denied("no lease"));
        }
        Ok(())
    }

    fn revoke_lease(&mut self, handle: HandleRef, lease: LeaseId) {
        self.0.revoked.lock().unwrap().push((handle, lease));
    }

    fn release_handle(&mut self, handle: HandleRef) {
        self.0.released.lock().unwrap().push(handle);
    }

    fn on_session_change(&mut self, session: SessionGen) {
        self.0.sessions.lock().unwrap().push(session);
    }
}

struct CamFactory(ModuleSpec, Seen);

impl ModuleFactory for CamFactory {
    fn spec(&self) -> &ModuleSpec {
        &self.0
    }

    fn open(&self, _scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(Cam(self.1.clone())))
    }
}

struct Log(Seen);

impl SdkObserver for Log {
    fn id(&self) -> &str {
        "@test/retirement-log"
    }

    fn on_fault(&self, _fault: Fault) {}

    fn on_lifecycle(&self, event: LifecycleEvent) {
        self.0.lifecycle.lock().unwrap().push(event);
    }
}

fn component(name: &str, fingerprint: u64) -> ComponentSpec {
    ComponentSpec {
        name: name.to_owned().into(),
        version: Version::new(1, 0),
        fingerprint,
        groups: vec![Group::Item],
        props: vec![],
        events: vec![],
        children: ChildRule::Many,
        measure: Measure::Container,
        a11y: A11ySpec {
            role: A11yRole::None,
            name_from: None,
        },
        platforms: vec![Platform::Android, Platform::Ios],
        behaviors: vec![],
        variants: None,
        grants: vec![],
    }
}

struct Suite(Seen);

impl Plugin for Suite {
    fn id(&self) -> &str {
        "@test/retirement"
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar<'_>) -> Result<(), PluginError> {
        registrar.component(ComponentSpec {
            grants: vec!["camera".into()],
            events: vec![EventSpec {
                id: TAP_GATED,
                name: "on_tap".into(),
                payload: vec![],
                positional: false,
            }],
            ..component(GATED, 201)
        });
        registrar.component(ComponentSpec {
            props: vec![
                PropSpec::new(
                    CONTROLLER.0,
                    "controller",
                    Kind::Handle {
                        provider: MODULE.into(),
                        resource: "session".into(),
                    },
                )
                .required(),
            ],
            ..component(NEEDS_HANDLE, 202)
        });
        let spec = ModuleSpec {
            name: MODULE.into(),
            version: Version::new(1, 0),
            doc: String::new(),
            platforms: vec![],
            grants: vec!["camera".to_owned()],
            ops: vec![
                ModuleOpSpec::new(1, "open", OpMode::Sync),
                ModuleOpSpec::new(2, "close", OpMode::Sync),
            ],
            limits: ModuleLimits::default(),
        };
        registrar.module(Arc::new(CamFactory(spec, self.0.clone())));
        registrar.observer(Arc::new(Log(self.0.clone())));
        Ok(())
    }
}

struct Driver {
    seen: Seen,
    components: Arc<ComponentTable>,
}

impl Driver {
    fn act(&self, host: &mut dyn Host) {
        let actions = std::mem::take(&mut *self.seen.actions.lock().unwrap());
        for action in actions {
            action(host, &self.components);
        }
    }
}

impl Script for Driver {
    fn mount(&mut self, program: &Program, host: &mut dyn Host) -> Result<(), VmFault> {
        if program.pack == "broken" || *self.seen.fail_mounts.lock().unwrap() {
            return Err(VmFault::new(FaultCode::Script, Phase::Setup, "broken"));
        }
        self.act(host);
        Ok(())
    }

    fn dispatch(&mut self, input: &ScriptInput, host: &mut dyn Host) -> Result<(), VmFault> {
        match input {
            ScriptInput::Data(_) => self.act(host),
            ScriptInput::Event { .. } => *self.seen.events.lock().unwrap() += 1,
            _ => {}
        }
        Ok(())
    }

    fn dispose(&mut self, _host: &mut dyn Host) {}
}

struct Bench {
    engine: Manual,
    world: World,
    seen: Seen,
    bundle: Arc<BundleSnapshot>,
    target: Option<Target>,
}

fn offer(id: &str) -> perigee_types::pack::Candidate {
    pack_with(id, |manifest| {
        let range = "1.0..2.0".parse().expect("range");
        manifest.modules.insert(MODULE.to_owned(), range);
        manifest.grants.push("camera".to_owned());
    })
}

fn camera() -> GrantSet {
    ["camera"].into_iter().collect()
}

impl Bench {
    fn new() -> Self {
        let limits = Limits {
            ui_contexts: 4,
            headless_contexts: 4,
            host_heap_bytes: 256 * 1024 * 1024,
            ..Limits::default()
        };
        let world = World::new(limits);
        world.offer.set(offer("app"));
        let seen = Seen::default();
        let script = seen.clone();
        let factory = FakeFactory::new(move |config: &VmConfig| {
            Ok(Box::new(Driver {
                seen: script.clone(),
                components: config.components.clone(),
            }) as Box<dyn Script>)
        });
        let mut renderer = controls();
        for (name, fingerprint) in [(GATED, 201), (NEEDS_HANDLE, 202)] {
            renderer.controls.push(ProviderSpec {
                id: format!("{name}.test").into(),
                design: "@test/design".into(),
                component: name.into(),
                fingerprint,
                behaviors: vec![],
                variants: vec![],
            });
        }
        let engine = EngineBuilder::new(EngineConfig {
            admission: world.admission.clone(),
            platform: Platform::Android,
            renderer: Some(renderer),
            debug: true,
        })
        .grant_policy(
            GrantPolicy::deny_all()
                .allow("app", ["camera"])
                .allow("broken", ["camera"]),
        )
        .vm_factory(factory)
        .plugin(Components)
        .plugin(world.offer.clone())
        .plugin(Suite(seen.clone()))
        .provider("@test/offer")
        .text_port(world.text.clone())
        .batch_sink(world.sink.clone())
        .observer(world.events.clone())
        .clock(world.clock.clone())
        .build()
        .expect("engine")
        .manual();
        let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");
        Self {
            engine,
            world,
            seen,
            bundle,
            target: None,
        }
    }

    fn request(&self, surface: u32) -> MountRequest {
        MountRequest {
            surface: SurfaceId(surface),
            kind: MountKind::Ui,
            bundle: self.bundle.clone(),
            env: env(),
            input: None,
        }
    }

    fn mount(&mut self, surface: u32) -> MountId {
        let request = self.request(surface);
        let mount = self.engine.handle.mount_with_grants(request, camera());
        self.engine.settle();
        mount.expect("mount")
    }

    fn run(
        &mut self,
        mount: MountId,
        action: impl FnOnce(&mut dyn Host, &ComponentTable) + Send + 'static,
    ) {
        self.seen.next(action);
        let handle = &self.engine.handle;
        handle.update_input(mount, Value::Null).expect("input");
        self.engine.settle();
    }

    /// Opens a handle in `mount`.
    fn open(&mut self, mount: MountId) -> HandleRef {
        let slot = Arc::new(Mutex::new(None));
        let out = slot.clone();
        self.run(mount, move |host, _| {
            *out.lock().unwrap() = Some(open_handle(host));
        });
        slot.lock().unwrap().take().expect("handle")
    }

    fn has_grant(&mut self, mount: MountId) -> bool {
        let slot = Arc::new(Mutex::new(false));
        let out = slot.clone();
        self.run(mount, move |host, _| {
            *out.lock().unwrap() = host.has_grant("camera");
        });
        *slot.lock().unwrap()
    }

    fn attach(&mut self, mount: MountId, attachment: u64) -> Target {
        let target = Target {
            surface: mount.surface,
            mount_gen: mount.mount_gen,
            attachment: AttachmentId(attachment),
        };
        let handle = &self.engine.handle;
        handle
            .send(ToEngine::Control(Control {
                target,
                kind: ControlKind::Attach,
                seen: Rev(0),
            }))
            .expect("attach");
        handle
            .send(ToEngine::Env(EnvUpdate {
                target,
                env_rev: EnvRev(attachment),
                env: env(),
            }))
            .expect("env");
        self.engine.settle();
        self.target = Some(target);
        target
    }

    fn messages(&self) -> Vec<ToRenderer> {
        self.world.sink.take(self.target.expect("attached"))
    }

    /// Publishes everything that arrived.
    fn ack(&mut self, target: Target) -> Rev {
        let rev = match self.messages().last().expect("a message") {
            ToRenderer::Snapshot(snapshot) => snapshot.rev,
            ToRenderer::Batch(batch) => batch.rev,
        };
        let ack = ToEngine::Ack(Ack { target, rev });
        self.engine.handle.send(ack).expect("ack");
        self.engine.settle();
        rev
    }
}

fn open_handle(host: &mut dyn Host) -> HandleRef {
    let opened = host.call_module(ROOT, MODULE, OpId(1), Value::Null, None);
    let Ok(ModuleCallOutcome::Ready(Value::Handle(handle))) = opened else {
        panic!("expected a handle");
    };
    handle
}

fn make(host: &mut dyn Host, components: &ComponentTable, name: &str) -> NodeId {
    let kind = components.find(name).expect("registered").0;
    host.create(ROOT, kind).expect("create")
}

fn removed(messages: &[ToRenderer], node: NodeId) -> bool {
    messages.iter().any(|message| {
        matches!(message, ToRenderer::Batch(batch)
            if batch.ops.contains(&Op::Remove { id: node }))
    })
}

#[test]
fn a_failed_replacement_leaves_no_old_grants_behind() {
    let mut bench = Bench::new();
    let old = bench.mount(1);
    let handle = bench.open(old);

    bench.world.offer.set(offer("broken"));
    let broken = bench.engine.handle.load_bundle(&BTreeMap::new());
    let request = MountRequest {
        bundle: broken.expect("bundle"),
        ..bench.request(1)
    };
    let engine = &bench.engine.handle;
    engine.mount_with_grants(request, camera()).expect("queued");
    engine
        .set_surface_grants(SurfaceId(1), GrantSet::new())
        .expect("revoke");
    bench.engine.settle();

    assert_eq!(bench.seen.released(), vec![handle]);
    assert!(!bench.has_grant(old), "the old screen lost the grant too");
}

#[test]
fn revoking_a_grant_removes_mounted_controls_and_their_events() {
    let mut bench = Bench::new();
    let mount = bench.mount(1);
    let nodes = Arc::new(Mutex::new(Vec::new()));
    let out = nodes.clone();
    bench.run(mount, move |host, components| {
        let root = make(host, components, view::NAME);
        let gated = make(host, components, GATED);
        let inside = make(host, components, NEEDS_HANDLE);
        let loose = make(host, components, GATED);
        let handle = open_handle(host);
        host.set(inside, CONTROLLER, &Value::Handle(handle))
            .expect("set");
        let mut events = EventSet::default();
        events.insert(TAP_GATED);
        host.bind(gated, events).expect("bind");
        host.place(gated, inside, None).expect("place");
        host.place(root, gated, None).expect("place");
        host.place(NodeId::SURFACE, root, None).expect("place");
        *out.lock().unwrap() = vec![root, gated, loose];
    });
    let nodes = nodes.lock().unwrap().clone();
    let target = bench.attach(mount, 1);
    let rev = bench.ack(target);
    let tap = |seq| {
        ToEngine::Event(Event {
            target,
            node: nodes[1],
            binding_gen: BindingGen(1),
            observed_rev: rev,
            name: TAP_GATED,
            seq,
            payload: Default::default(),
        })
    };
    bench.engine.handle.send(tap(1)).expect("tap");
    bench.engine.settle();
    assert_eq!(*bench.seen.events.lock().unwrap(), 1);

    // The tap is queued before the revocation and must still lose.
    bench.engine.handle.send(tap(2)).expect("tap");
    bench.engine.handle.revoke_grant("camera").expect("revoke");
    bench.engine.settle();

    assert_eq!(*bench.seen.events.lock().unwrap(), 1);
    assert!(removed(&bench.messages(), nodes[1]));
    let stats = bench.engine.handle.handle_stats();
    assert_eq!((stats.live, stats.active_leases), (0, 0));
    assert_eq!(bench.seen.released().len(), 1);
    assert_eq!(bench.seen.revoked.lock().unwrap().len(), 1);
    bench.run(mount, move |host, _| {
        let placed = host.place(nodes[0], nodes[2], None);
        let code = placed
            .expect_err("an unplaced control is gone as well")
            .code;
        assert_eq!(code, FaultCode::StaleHandle);
    });
}

#[test]
fn a_gated_root_can_go() {
    let mut bench = Bench::new();
    let mount = bench.mount(1);
    bench.run(mount, |host, components| {
        let root = make(host, components, GATED);
        host.place(NodeId::SURFACE, root, None).expect("place");
    });
    let target = bench.attach(mount, 1);
    bench.ack(target);
    let handle = &bench.engine.handle;
    handle.revoke_mount_grant(mount, "camera").expect("revoke");
    bench.engine.settle();
    let inspection = bench.engine.handle.inspect(SurfaceId(1)).expect("alive");
    assert!(inspection.nodes.is_empty());
}

/// A root with one control that can't be without its handle.
fn needs_handle(bench: &mut Bench, mount: MountId) -> (NodeId, HandleRef) {
    let slot = Arc::new(Mutex::new(None));
    let out = slot.clone();
    bench.run(mount, move |host, components| {
        let root = make(host, components, view::NAME);
        let node = make(host, components, NEEDS_HANDLE);
        let handle = open_handle(host);
        host.set(node, CONTROLLER, &Value::Handle(handle))
            .expect("set");
        host.place(root, node, None).expect("place");
        host.place(NodeId::SURFACE, root, None).expect("place");
        *out.lock().unwrap() = Some((node, handle));
    });
    slot.lock().unwrap().take().expect("built")
}

#[test]
fn closing_a_required_handle_retires_its_node() {
    let mut bench = Bench::new();
    let mount = bench.mount(1);
    let (node, handle) = needs_handle(&mut bench, mount);
    let target = bench.attach(mount, 1);
    bench.ack(target);
    bench.run(mount, move |host, _| {
        host.call_module(ROOT, MODULE, OpId(2), Value::Handle(handle), None)
            .expect("close");
    });
    assert!(removed(&bench.messages(), node));
    assert_eq!(bench.seen.released(), vec![handle]);
    assert_eq!(bench.engine.handle.handle_stats().active_leases, 0);
}

#[test]
fn a_snapshot_never_lacks_a_required_handle() {
    let mut bench = Bench::new();
    let mount = bench.mount(1);
    let (node, _) = needs_handle(&mut bench, mount);
    *bench.seen.refuse_leases.lock().unwrap() = true;
    bench.attach(mount, 1);
    let messages = bench.messages();
    let [ToRenderer::Snapshot(snapshot)] = &*messages else {
        panic!("expected one snapshot");
    };
    assert_eq!(snapshot.nodes.len(), 1);
    assert!(snapshot.nodes.iter().all(|record| record.id != node));
}

#[test]
fn a_new_session_retires_live_handles_and_leases() {
    let mut bench = Bench::new();
    let mount = bench.mount(1);
    let (node, handle) = needs_handle(&mut bench, mount);
    let target = bench.attach(mount, 1);
    bench.ack(target);

    bench.seen.next(|host, _| {
        open_handle(host);
    });
    let request = HeadlessRequest::new(bench.bundle.clone(), env()).grants(camera());
    bench.engine.handle.start_headless(request).expect("start");
    bench.engine.settle();
    assert_eq!(bench.engine.handle.handle_stats().live, 2);

    let engine = &bench.engine.handle;
    engine.replace_session(SessionGen(1)).expect("replace");
    bench.engine.settle();

    let stats = bench.engine.handle.handle_stats();
    assert_eq!((stats.live, stats.active_leases), (0, 0));
    assert_eq!(bench.seen.released().len(), 2);
    assert!(bench.seen.released().contains(&handle));
    assert!(removed(&bench.messages(), node));
    assert_eq!(*bench.seen.sessions.lock().unwrap(), [SessionGen(1); 2]);
}

#[test]
fn a_new_session_leaves_isolated_contexts_alone() {
    let mut bench = Bench::new();
    let request = bench.request(1);
    let isolated = bench
        .engine
        .handle
        .mount_in_session(request, SessionGen(7), camera())
        .expect("mount");
    bench.engine.settle();
    bench.open(isolated);

    let engine = &bench.engine.handle;
    engine.replace_session(SessionGen(1)).expect("replace");
    bench.engine.settle();
    assert_eq!(bench.engine.handle.handle_stats().live, 1);
    assert!(bench.seen.sessions.lock().unwrap().is_empty());

    // It still answers to its own session.
    let engine = &bench.engine.handle;
    engine.retire_session(SessionGen(7)).expect("retire");
    bench.engine.settle();
    assert_eq!(
        bench.engine.handle.update_input(isolated, Value::Null),
        Err(Refused::NoMount)
    );
}

#[test]
fn pending_mounts_follow_every_change_of_their_session() {
    let mut bench = Bench::new();
    let live = bench.mount(1);
    let engine = &bench.engine.handle;
    let first = engine.mount(bench.request(2)).expect("mount");
    engine.replace_session(SessionGen(1)).expect("replace");
    let second = engine.mount(bench.request(3)).expect("mount");
    let headless = engine
        .start_headless(HeadlessRequest::new(bench.bundle.clone(), env()))
        .expect("start");
    engine.replace_session(SessionGen(2)).expect("replace");
    for old in [SessionGen(0), SessionGen(1)] {
        assert_eq!(
            engine.mount_in_session(bench.request(4), old, GrantSet::new()),
            Err(Refused::Retired)
        );
    }
    bench.engine.settle();
    for mount in [live, first, second] {
        let engine = &bench.engine.handle;
        engine.update_input(mount, Value::Null).expect("alive");
    }

    let engine = &bench.engine.handle;
    engine.retire_session(SessionGen(2)).expect("retire");
    bench.engine.settle();
    for mount in [live, first, second] {
        assert_eq!(
            bench.engine.handle.update_input(mount, Value::Null),
            Err(Refused::NoMount)
        );
    }
    assert_eq!(
        bench.engine.handle.cancel_headless(headless),
        Err(Refused::NoMount)
    );
}

#[test]
fn a_retired_session_stays_retired_when_another_replaces_it_in_the_same_turn() {
    let mut bench = Bench::new();
    let live = bench.mount(1);
    let engine = &bench.engine.handle;
    engine.replace_session(SessionGen(1)).expect("replace");
    engine.retire_session(SessionGen(1)).expect("retire");
    engine.replace_session(SessionGen(5)).expect("replace");
    bench.engine.settle();
    assert_eq!(
        bench.engine.handle.update_input(live, Value::Null),
        Err(Refused::NoMount)
    );
}

#[test]
fn signal_floods_stay_bounded_while_the_owner_is_stalled() {
    let mut bench = Bench::new();
    let mount = bench.mount(1);
    bench.seen.lifecycle();
    let engine = &bench.engine.handle;
    for _ in 0..10_000 {
        engine
            .memory_pressure(MemoryPressure::Critical)
            .expect("ok");
        engine
            .memory_pressure(MemoryPressure::Moderate)
            .expect("ok");
        engine.retire_session(SessionGen(0)).expect("a repeat");
    }
    let mut full = None;
    for session in 1..10_000 {
        if engine.retire_session(SessionGen(session)) == Err(Refused::Full) {
            full = Some(session);
            break;
        }
    }
    let full = full.expect("distinct sessions have a limit");
    assert_eq!(
        engine.session(),
        SessionGen(full),
        "a refusal changes nothing"
    );
    bench.engine.settle();

    let events = bench.seen.lifecycle();
    let retired: Vec<_> = (events.iter())
        .filter(|event| matches!(event, LifecycleEvent::SessionRetired { .. }))
        .collect();
    let distinct: BTreeSet<_> = retired.iter().map(|event| format!("{event:?}")).collect();
    assert_eq!(retired.len(), distinct.len());
    assert_eq!(retired.len() as u64, full);
    let pressure = |event: &&LifecycleEvent| matches!(event, LifecycleEvent::MemoryPressure { .. });
    assert_eq!(events.iter().filter(pressure).count(), 2);
    let engine = &bench.engine.handle;
    assert_eq!(
        engine.update_input(mount, Value::Null),
        Err(Refused::NoMount)
    );
    engine.retire_session(SessionGen(full)).expect("room again");
}

#[test]
fn a_full_history_leaves_unrelated_pending_mounts_alone() {
    let mut bench = Bench::new();
    let mut session = 1;
    let refused = loop {
        let engine = &bench.engine.handle;
        match engine.retire_session(SessionGen(session)) {
            Ok(()) => session += 3,
            Err(error) => break error,
        }
        bench.engine.settle();
        assert!(session < 100_000, "scattered sessions have a limit");
    };
    assert_eq!(refused, Refused::Full);

    // Between two retired ones, and the one that was refused.
    let engine = &bench.engine.handle;
    let mount = |surface, session| {
        let request = bench.request(surface);
        engine.mount_in_session(request, SessionGen(session), GrantSet::new())
    };
    let between = mount(1, 5).expect("never retired");
    let after = mount(2, session).expect("never retired");
    assert_eq!(mount(3, 4), Err(Refused::Retired));
    assert_eq!(
        engine.retire_session(SessionGen(session + 3)),
        Err(Refused::Full)
    );
    engine.retire_session(SessionGen(3)).expect("a neighbour");
    bench.engine.settle();
    for mount in [between, after] {
        let engine = &bench.engine.handle;
        engine.update_input(mount, Value::Null).expect("it started");
    }
}

#[test]
fn a_stalled_engine_refuses_endless_session_changes() {
    let mut bench = Bench::new();
    let mount = bench.mount(1);
    let engine = &bench.engine.handle;
    let full = (1..10_000)
        .find(|next| engine.replace_session(SessionGen(*next)) == Err(Refused::Full))
        .expect("changes have a limit");
    assert_eq!(engine.session(), SessionGen(full - 1));
    bench.engine.settle();
    let engine = &bench.engine.handle;
    engine.update_input(mount, Value::Null).expect("it moved");
    engine
        .replace_session(SessionGen(full))
        .expect("room again");
}

#[cfg(feature = "dev-tools")]
#[test]
fn a_failed_reload_does_not_lose_a_revocation() {
    let mut bench = Bench::new();
    for surface in [1, 2] {
        let mount = bench.mount(surface);
        bench.open(mount);
    }
    // The first shadow revokes while the second is still to come, and the second fails.
    let engine = bench.engine.handle.clone();
    let seen = bench.seen.clone();
    bench.seen.next(move |_, _| {
        engine.revoke_grant("camera").expect("revoke");
        *seen.fail_mounts.lock().unwrap() = true;
    });
    let engine = &bench.engine.handle;
    engine.reload_candidate(offer("app")).expect("verified");
    bench.engine.settle();
    assert_eq!(bench.engine.handle.reload_state(), ReloadState::Stale);
    assert_eq!(bench.engine.handle.handle_stats().live, 0);
}
