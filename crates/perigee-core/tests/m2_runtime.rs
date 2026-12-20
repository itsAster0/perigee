//! M2 runtime tests: live `select_design`, debug hot reload (`reload_candidate`) and inspector.

#![forbid(unsafe_code)]

mod common;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use common::*;
use perigee_builtins::{Components, components};
use perigee_core::*;
use perigee_sdk::limits::Limits;
use perigee_sdk::*;
use perigee_test::{FakeFactory, FakeMeasurer, ManualClock, Script};
use perigee_types::pack::Program;
use perigee_types::schema::*;
use perigee_types::wire::*;
use perigee_types::*;
use perigee_vm::{Host, ScriptInput, VmConfig, VmFault};

fn multi_design_renderer() -> Renderer {
    let mut renderer = controls();
    // Add an alternate complete design `@test/alt` plus an incompatible control.
    let alt_controls: Vec<ProviderSpec> = renderer
        .controls
        .iter()
        .map(|spec| ProviderSpec {
            id: format!("{}.alt", spec.component).into(),
            design: "@test/alt".into(),
            component: spec.component.clone(),
            fingerprint: spec.fingerprint,
            behaviors: spec.behaviors.clone(),
            variants: spec.variants.clone(),
        })
        .collect();
    renderer.controls.extend(alt_controls);
    // Incompatible provider: claims to draw button but lacks `press` behavior.
    let button_spec = components::button::spec();
    renderer.controls.push(ProviderSpec {
        id: "@perigee/button.label_only".into(),
        design: "@test/broken".into(),
        component: button_spec.name.clone(),
        fingerprint: button_spec.fingerprint,
        behaviors: vec!["accessible_name".into()],
        variants: vec![
            "filled".into(),
            "tonal".into(),
            "outlined".into(),
            "plain".into(),
        ],
    });
    renderer
}

fn rig_with(limits: Limits, renderer: Renderer, debug: bool) -> Rig {
    let world = World::new(limits);
    let mut builder = world.builder(Some(renderer));
    // Rebuild with desired debug flag if false.
    if !debug {
        let journal = world.journal.clone();
        let factory = FakeFactory::new(move |config: &VmConfig| {
            let _ = &journal;
            Ok(Box::new(ReleaseScreen {
                components: config.components.clone(),
            }) as Box<dyn Script>)
        });
        builder = EngineBuilder::new(EngineConfig {
            admission: world.admission.clone(),
            platform: Platform::Android,
            renderer: Some(multi_design_renderer()),
            debug: false,
        })
        .vm_factory(factory)
        .plugin(Components)
        .plugin(world.offer.clone())
        .provider("@test/offer")
        .text_port(world.text.clone())
        .batch_sink(world.sink.clone())
        .observer(world.events.clone())
        .clock(world.clock.clone());
    }
    let engine = builder.build().expect("engine").manual();
    let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");
    Rig {
        world,
        engine,
        bundle,
    }
}

struct ReleaseScreen {
    components: Arc<ComponentTable>,
}

impl Script for ReleaseScreen {
    fn mount(&mut self, _program: &Program, host: &mut dyn Host) -> Result<(), VmFault> {
        let (view, _) = self.components.find(components::view::NAME).expect("view");
        let root = host.create(OwnerId(0), view).expect("root");
        host.place(NodeId::SURFACE, root, None).expect("place");
        Ok(())
    }

    fn dispatch(&mut self, _input: &ScriptInput, _host: &mut dyn Host) -> Result<(), VmFault> {
        Ok(())
    }

    fn dispose(&mut self, _host: &mut dyn Host) {}
}

#[test]
fn select_design_validates_drains_edits_isolates_cache_and_preserves_state() {
    let mut rig = rig_with(Limits::default(), multi_design_renderer(), true);
    let mut client = rig.show(1);
    let initial_inspection = rig.engine.handle.inspect(SurfaceId(1)).expect("inspect");
    assert_eq!(initial_inspection.design.as_deref(), Some("@test/design"));
    assert_eq!(
        initial_inspection
            .providers
            .get(components::button::NAME)
            .map(String::as_str),
        Some("@perigee/button.test")
    );

    // Invalid override (display label lacking `press` behavior) is rejected WITHOUT disturbing live surface.
    let bad_overrides = BTreeMap::from([(
        Name::from(components::button::NAME),
        Name::from("@perigee/button.label_only"),
    )]);
    let err = rig
        .engine
        .handle
        .select_design(SurfaceId(1), Some("@test/design"), &bad_overrides)
        .expect_err("label-only button rejected");
    assert!(matches!(
        err,
        SelectDesignError::Registry(RegistryError::IncompatibleControl { .. })
    ));
    rig.settle();
    assert_eq!(client.publish(), 0, "live surface undisturbed on error");

    // Queue two accepted presses, then call select_design BEFORE settling:
    // accepted edits must drain in order, and Luau state (`count = 2`) must survive!
    rig.world.text.take();
    client.press();
    client.press();
    let alt = rig
        .engine
        .handle
        .select_design(SurfaceId(1), Some("@test/alt"), &BTreeMap::new())
        .expect("alt design valid");
    assert_ne!(alt.id(), initial_inspection.selection_id);
    rig.settle();

    // Text port must have re-measured with the new selection ID even though ControlMetrics matched.
    let measured = rig.world.text.take();
    assert!(
        !measured.is_empty(),
        "provider swap must miss cache even when ControlMetrics sizes match"
    );
    assert!(
        measured
            .iter()
            .all(|req| req.content.key.selection == alt.id())
    );

    // Renderer replaces attachment on the SAME mount and gets a fresh snapshot with count == 2.
    client.attach(env());
    rig.settle();
    assert_eq!(client.publish(), 1);
    assert_eq!(
        client.label(),
        "2",
        "accepted edits and Luau state survived"
    );

    // Subsequent press continues from count == 2 -> 3 on the same mount.
    client.press();
    rig.settle();
    assert_eq!(client.publish(), 1);
    assert_eq!(client.label(), "3");

    let after = rig.engine.handle.inspect(SurfaceId(1)).expect("inspect");
    assert_eq!(after.selection_id, alt.id());
    assert_eq!(after.design.as_deref(), Some("@test/alt"));
    assert_eq!(
        after
            .providers
            .get(components::button::NAME)
            .map(String::as_str),
        Some("@perigee/button.alt")
    );
}

#[test]
fn reload_candidate_verifies_guards_budget_marks_stale_and_preserves_host_data() {
    let mut rig = Rig::new();
    let mut client = rig.show(1);
    // Send host data + press so screen has known state.
    rig.tell(client.mount, "set:hello");
    assert_eq!(client.publish(), 1);
    assert_eq!(client.label(), "hello");
    assert_eq!(rig.engine.handle.reload_state(), ReloadState::Fresh);
    let initial_hash = rig.engine.handle.bundle().expect("bundle").hash();

    // 1. Corrupt/incompatible pack rejected synchronously; mount stays active and marked Stale.
    let incompatible = pack_with("future", |manifest| {
        manifest.api = "9.0..10.0".parse().expect("range");
    });
    let err = rig
        .engine
        .handle
        .reload_candidate(incompatible)
        .expect_err("incompatible pack rejected");
    assert!(matches!(err, ReloadError::Pack(_)));
    assert_eq!(rig.engine.handle.reload_state(), ReloadState::Stale);
    assert_eq!(
        rig.engine
            .handle
            .inspect(SurfaceId(1))
            .expect("inspect")
            .reload_state,
        ReloadState::Stale
    );
    assert_eq!(
        rig.engine.handle.bundle().expect("bundle").hash(),
        initial_hash
    );
    // Previous working screen still works!
    client.press();
    rig.settle();
    assert_eq!(client.publish(), 1);
    assert_eq!(client.label(), "1");

    // 2. Pack that passes manifest verification but faults during mount ("broken"):
    // shadow mount fails, previous working screen stays active, marked Stale, bundle unchanged!
    rig.events(client.mount);
    let broken_hash = rig
        .engine
        .handle
        .reload_candidate(pack("broken"))
        .expect("verified manifest");
    assert_ne!(broken_hash, initial_hash);
    rig.settle();
    assert_eq!(rig.engine.handle.reload_state(), ReloadState::Stale);
    assert_eq!(
        rig.engine.handle.bundle().expect("bundle").hash(),
        initial_hash
    );
    assert_eq!(
        rig.events(client.mount),
        ["warning hot reload rejected; keeping previous working mount"]
    );
    client.press();
    rig.settle();
    assert_eq!(client.publish(), 1);
    assert_eq!(
        client.label(),
        "2",
        "active screen kept working after failed reload"
    );

    // 3. Valid replacement candidate succeeds: fresh VM mounts with preserved host data & env,
    // old VM is disposed, renderer receives a fresh Snapshot, reload_state returns to Fresh!
    rig.world.journal.take();
    let v2 = pack("cards-v2");
    let v2_hash = rig.engine.handle.reload_candidate(v2).expect("v2 accepted");
    rig.settle();
    assert_eq!(rig.engine.handle.reload_state(), ReloadState::Fresh);
    assert_eq!(rig.engine.handle.bundle().expect("bundle").hash(), v2_hash);
    let journal = rig.world.journal.take();
    assert!(
        journal.iter().any(|entry| entry == "mount cards-v2"),
        "mounted new pack: {journal:?}"
    );
    assert!(
        journal.iter().any(|entry| entry == "data set:hello"),
        "preserved host data on fresh VM: {journal:?}"
    );
    assert!(
        journal.iter().any(|entry| entry == "dispose"),
        "disposed previous VM: {journal:?}"
    );
    let messages = client.take();
    assert_eq!(
        snapshots(&messages),
        1,
        "reloaded mount pushes fresh snapshot"
    );
    for message in messages {
        client.apply(message);
    }
    client.ack(client.rev).expect("ack");
    assert_eq!(
        client.label(),
        "0",
        "fresh VM starts clean with preserved data"
    );
}

#[test]
fn reload_candidate_guards_memory_budget_without_losing_active_screen() {
    // Only enough budget for 1 UI context at a time -> concurrent shadow reload is over budget!
    let tight = Limits {
        ui_contexts: 1,
        ..Limits::default()
    };
    let mut rig = Rig::with(tight);
    let mut client = rig.show(1);

    let err = rig
        .engine
        .handle
        .reload_candidate(pack("cards-v2"))
        .expect_err("over budget");
    assert_eq!(err, ReloadError::OverBudget);
    assert_eq!(rig.engine.handle.reload_state(), ReloadState::Stale);

    // Active screen is completely preserved and still interactive.
    client.press();
    rig.settle();
    assert_eq!(client.publish(), 1);
    assert_eq!(client.label(), "1");
}

#[test]
fn reload_candidate_retires_old_tasks_and_streams() {
    struct StreamHolder {
        components: Arc<ComponentTable>,
        stream_opened: bool,
    }

    impl Script for StreamHolder {
        fn mount(&mut self, _program: &Program, host: &mut dyn Host) -> Result<(), VmFault> {
            let (view, _) = self.components.find(components::view::NAME).expect("view");
            let root = host.create(OwnerId(0), view).expect("root");
            host.place(NodeId::SURFACE, root, None).expect("place");
            if !self.stream_opened {
                self.stream_opened = true;
                let _ = host.call_module(OwnerId(0), "@test/tracked", OpId(1), Value::Null, None);
            }
            Ok(())
        }
        fn dispatch(&mut self, _input: &ScriptInput, _host: &mut dyn Host) -> Result<(), VmFault> {
            Ok(())
        }
        fn dispose(&mut self, _host: &mut dyn Host) {}
    }

    struct CloseControl(Arc<Mutex<usize>>);

    impl StreamControl for CloseControl {
        fn cancel(&mut self) {
            *self.0.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        }
        fn request_snapshot(&mut self) {}
    }

    struct StreamModule {
        spec: ModuleSpec,
        closed: Arc<Mutex<usize>>,
    }

    impl ModuleFactory for StreamModule {
        fn spec(&self) -> &ModuleSpec {
            &self.spec
        }
        fn open(&self, _scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
            Ok(Box::new(StreamInstance {
                closed: self.closed.clone(),
            }))
        }
    }

    struct StreamInstance {
        closed: Arc<Mutex<usize>>,
    }

    impl Module for StreamInstance {
        fn call(
            &mut self,
            _cx: &mut Call<'_>,
            _op: OpId,
            _args: Value,
        ) -> Result<Reply, ModuleFault> {
            let closed = self.closed.clone();
            Ok(Reply::Stream(Subscription::ordered(
                move |_sender, _cancel| Box::new(CloseControl(closed)),
            )))
        }
    }

    struct StreamPlugin(Arc<Mutex<usize>>);
    impl Plugin for StreamPlugin {
        fn id(&self) -> &str {
            "@test/tracked"
        }
        fn api(&self) -> VersionRange {
            VersionRange::compatible(SDK_VERSION)
        }
        fn register(&self, registrar: &mut Registrar<'_>) -> Result<(), PluginError> {
            registrar.module(Arc::new(StreamModule {
                spec: ModuleSpec {
                    name: "@test/tracked".into(),
                    version: Version::new(1, 0),
                    doc: String::new(),
                    platforms: vec![Platform::Android],
                    grants: vec![],
                    ops: vec![ModuleOpSpec::new(
                        1,
                        "watch",
                        OpMode::Stream(StreamMode::Ordered),
                    )],
                    limits: ModuleLimits::default(),
                },
                closed: self.0.clone(),
            }));
            Ok(())
        }
    }

    let closed = Arc::new(Mutex::new(0_usize));
    let offer = Offer::default();
    let make_pack = |id: &str| {
        pack_with(id, |m| {
            m.modules.insert(
                "@test/tracked".to_owned(),
                "1.0..2.0".parse().expect("range"),
            );
        })
    };
    offer.set(make_pack("v1"));
    let admission = Admission::new(Limits::default()).expect("limits");
    let sink = Arc::new(SinkShim);
    let factory = FakeFactory::new(|config: &VmConfig| {
        Ok(Box::new(StreamHolder {
            components: config.components.clone(),
            stream_opened: false,
        }) as Box<dyn Script>)
    });
    let mut engine = EngineBuilder::new(EngineConfig {
        admission,
        platform: Platform::Android,
        renderer: Some(controls()),
        debug: true,
    })
    .vm_factory(factory)
    .plugin(Components)
    .plugin(StreamPlugin(closed.clone()))
    .plugin(offer)
    .provider("@test/offer")
    .text_port(Arc::new(FakeMeasurer::default()))
    .batch_sink(sink)
    .observer(Arc::new(Events::default()))
    .clock(Arc::new(ManualClock::default()))
    .build()
    .expect("engine")
    .manual();
    let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("bundle");
    engine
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
    assert_eq!(
        engine
            .handle
            .inspect(SurfaceId(1))
            .expect("inspect")
            .active_streams,
        1
    );
    assert_eq!(*closed.lock().unwrap_or_else(PoisonError::into_inner), 0);

    // Reloading retires the old stream (cancel callback fires!) and mounts fresh VM.
    engine
        .handle
        .reload_candidate(make_pack("v2"))
        .expect("reload v2");
    engine.settle();
    assert_eq!(*closed.lock().unwrap_or_else(PoisonError::into_inner), 1);
    assert_eq!(
        engine
            .handle
            .inspect(SurfaceId(1))
            .expect("inspect")
            .active_streams,
        1
    );
}

struct SinkShim;
impl BatchSink for SinkShim {
    fn deliver(&self, _target: Target, _message: Vec<u8>) -> Result<(), SinkError> {
        Ok(())
    }
}

#[test]
fn inspect_exposes_safe_structure_without_private_values_and_is_disabled_in_release() {
    let mut rig = Rig::new();
    let mut client = rig.show(1);
    let secret = "super-secret-password-98765";
    rig.tell(client.mount, &format!("set:{secret}"));
    assert_eq!(client.publish(), 1);
    assert_eq!(client.label(), secret);

    let inspection = rig
        .engine
        .handle
        .inspect(SurfaceId(1))
        .expect("debug inspect");
    assert_eq!(inspection.surface, SurfaceId(1));
    assert_eq!(inspection.env_rev, client.env_rev);
    assert_eq!(inspection.reload_state, ReloadState::Fresh);
    assert_eq!(inspection.nodes.len(), 4);
    assert!(
        inspection
            .nodes
            .iter()
            .any(|n| n.component == components::text::NAME)
    );
    assert!(
        inspection
            .nodes
            .iter()
            .any(|n| n.binding_gen.0 > 0 && n.events.0 > 0)
    );
    let text_node = inspection
        .nodes
        .iter()
        .find(|n| n.component == components::text::NAME)
        .expect("text node");
    assert!(
        text_node
            .props
            .iter()
            .any(|p| p.name == "text" && p.kind == "string")
    );

    // Zero private prop values or host data anywhere in Debug output of Inspection!
    let rendered = format!("{inspection:?}");
    assert!(
        !rendered.contains(secret),
        "inspector must never expose private prop values: {rendered}"
    );
    assert_eq!(
        rig.engine.handle.inspect(SurfaceId(99)),
        Err(InspectError::NoSurface)
    );

    // Release build (`debug: false`) refuses both `inspect` and `reload_candidate`.
    let mut release = rig_with(Limits::default(), multi_design_renderer(), false);
    release
        .engine
        .handle
        .mount(release.request(1))
        .expect("mount");
    release.settle();
    assert_eq!(
        release.engine.handle.inspect(SurfaceId(1)),
        Err(InspectError::Unavailable)
    );
    assert!(matches!(
        release.engine.handle.reload_candidate(pack("v2")),
        Err(ReloadError::Unavailable(_))
    ));
}

#[test]
fn immediate_design_reattach_preserves_more_than_one_turn_of_events() {
    let mut rig = rig_with(Limits::default(), multi_design_renderer(), true);
    let mut client = rig.show(1);
    for _ in 0..19 {
        client.press();
    }
    rig.engine
        .handle
        .select_design(SurfaceId(1), Some("@test/alt"), &BTreeMap::new())
        .unwrap();
    client.control(ControlKind::Detach).unwrap();
    client.attach(env());
    rig.settle();
    assert_eq!(client.publish(), 1);
    assert_eq!(client.label(), "19");
    assert_eq!(
        rig.engine
            .handle
            .inspect(SurfaceId(1))
            .unwrap()
            .design
            .as_deref(),
        Some("@test/alt")
    );
}

#[test]
fn every_kind_of_context_gets_the_hosts_turn_limits() {
    let world = World::new(Limits {
        turn_ms: 400,
        turn_elapsed_ms: 3_000,
        ..Limits::default()
    });
    let seen = Arc::new(Mutex::new(Vec::new()));
    let noted = seen.clone();
    let factory = FakeFactory::new(move |config: &VmConfig| {
        let limits = (config.turn_ms, config.turn_elapsed_ms);
        noted.lock().unwrap().push(limits);
        Ok(Box::new(ReleaseScreen {
            components: config.components.clone(),
        }) as Box<dyn Script>)
    });
    let engine = world
        .builder(Some(multi_design_renderer()))
        .vm_factory(factory)
        .build();
    let mut engine = engine.expect("engine").manual();
    let handle = engine.handle.clone();
    let bundle = handle.load_bundle(&BTreeMap::new()).expect("bundle");
    handle
        .mount(MountRequest {
            surface: SurfaceId(1),
            kind: MountKind::Ui,
            bundle: bundle.clone(),
            env: env(),
            input: None,
        })
        .expect("a surface");
    engine.settle();
    handle.reload_candidate(pack("cards-v2")).expect("a reload");
    engine.settle();
    handle
        .start_headless(HeadlessRequest::new(bundle, env()))
        .expect("a headless context");
    engine.settle();
    assert_eq!(*seen.lock().unwrap(), [(400, 3_000); 3]);
}

#[test]
fn an_ordinary_detach_keeps_accepted_events() {
    let mut rig = Rig::new();
    let mut client = rig.show(1);
    for _ in 0..19 {
        client.press();
    }
    client.control(ControlKind::Detach).unwrap();
    client.attach(env());
    rig.settle();
    assert_eq!(client.publish(), 1);
    assert_eq!(client.label(), "19");

    // Nothing accepted is lost when no renderer comes back for a while.
    client.press();
    client.control(ControlKind::Detach).unwrap();
    rig.settle();
    client.attach(env());
    rig.settle();
    assert_eq!(client.publish(), 1);
    assert_eq!(client.label(), "20");
}

#[test]
fn prepared_design_waits_for_attach_and_restores_the_previous_selection() {
    let mut rig = rig_with(Limits::default(), multi_design_renderer(), true);
    let mut client = rig.show(1);
    let handle = rig.engine.handle.clone();
    let design = || handle.inspect(SurfaceId(1)).unwrap().design.unwrap();
    handle
        .prepare_design(client.mount, Some("@test/alt"), &BTreeMap::new())
        .unwrap();
    rig.settle();
    assert_eq!(design(), "@test/design");
    assert_eq!(client.publish(), 0);
    let mut client = Client::new(&rig, client.mount);
    client.target.attachment = AttachmentId(2);
    client.control(ControlKind::Attach).unwrap();
    rig.settle();
    assert_eq!(design(), "@test/design");
    assert_eq!(client.publish(), 0);
    client.set_env(env());
    rig.settle();
    assert_eq!(client.publish(), 1);
    assert_eq!(design(), "@test/alt");
    for _ in 0..19 {
        client.press();
    }
    handle
        .prepare_design(client.mount, Some("@test/design"), &BTreeMap::new())
        .unwrap();
    client.control(ControlKind::Detach).unwrap();
    client.attach(env());
    rig.settle();
    assert_eq!(client.publish(), 1);
    assert_eq!(client.label(), "19");
    assert_eq!(design(), "@test/design");
}

#[test]
fn reload_candidate_drops_stale_pre_reload_events_when_node_ids_are_reused() {
    let mut rig = Rig::new();
    let mut client = rig.show(1);
    let pre_reload_rev = client.rev;
    let pre_reload_button = client.find(components::button::NAME);

    // Build two pre-reload presses against the same node ID and binding generation
    // that the reloaded tree will reuse from scratch.
    let queued_pre_reload = client.event(components::button::NAME);
    let late_pre_reload = client.event(components::button::NAME);
    assert_eq!(queued_pre_reload.observed_rev, pre_reload_rev);
    assert_eq!(late_pre_reload.observed_rev, pre_reload_rev);
    assert_eq!(queued_pre_reload.node, pre_reload_button.id);
    assert_eq!(queued_pre_reload.binding_gen, pre_reload_button.binding_gen);

    // Queue one pre-reload press before hot reload swaps the surface.
    client.send(queued_pre_reload).expect("queued press");
    rig.engine
        .handle
        .reload_candidate(pack("cards-v2"))
        .expect("reload v2 accepted");
    rig.settle();

    // Even after the post-reload snapshot is sent, a late pre-reload press from the
    // old frame must also be dropped despite matching the reused NodeId & BindingGen.
    client.send(late_pre_reload).expect("late press");
    rig.settle();

    let journal = rig.world.journal.take();
    assert!(
        !journal.iter().any(|entry| entry == "press"),
        "stale pre-reload presses must not trigger reloaded handlers: {journal:?}"
    );

    // Once the renderer publishes the post-reload snapshot, fresh presses work.
    assert_eq!(client.publish(), 1);
    assert!(client.rev > pre_reload_rev);
    let post_reload_button = client.find(components::button::NAME);
    assert_eq!(post_reload_button.id, pre_reload_button.id);
    assert_eq!(
        post_reload_button.binding_gen,
        pre_reload_button.binding_gen
    );
    assert_eq!(client.label(), "0");

    client.press();
    rig.settle();
    assert_eq!(client.publish(), 1);
    assert_eq!(client.label(), "1");
    assert_eq!(rig.world.journal.count("press"), 1);
}

#[test]
fn back_to_back_reload_candidate_before_turn_replaces_pending_without_over_budget() {
    let mut rig = Rig::new();
    let mut client = rig.show(1);
    assert_eq!(rig.engine.handle.usage().ui_contexts.used, 1);

    let h2 = rig
        .engine
        .handle
        .reload_candidate(pack("cards-v2"))
        .expect("first reload accepted");
    assert_eq!(rig.engine.handle.reload_state(), ReloadState::Fresh);
    assert_eq!(rig.engine.handle.usage().ui_contexts.used, 2);

    // Calling reload_candidate again before the engine turns must release the superseded
    // PendingReload slots instead of failing with OverBudget + Stale.
    let h3 = rig
        .engine
        .handle
        .reload_candidate(pack("cards-v3"))
        .expect("second back-to-back reload accepted");
    assert_ne!(h2, h3);
    assert_eq!(rig.engine.handle.reload_state(), ReloadState::Fresh);
    assert_eq!(rig.engine.handle.usage().ui_contexts.used, 2);

    rig.settle();
    assert_eq!(client.publish(), 1);
    assert_eq!(rig.engine.handle.reload_state(), ReloadState::Fresh);
    assert_eq!(rig.engine.handle.usage().ui_contexts.used, 1);
}
