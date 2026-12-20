//! The exports and callbacks, called the way a native host calls them.

#[path = "../../perigee-core/tests/common/mod.rs"]
mod engine;

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};

use engine::{World, controls, env};
use perigee_core::Limits;
use perigee_ffi::*;
use perigee_types::text::{TextMetrics, TextPort, TextRequest};
use perigee_types::wire::*;
use perigee_types::*;

type Deliver = dyn Fn() -> Result<(), PerigeeHostError> + Send + Sync;
type Measure = dyn Fn(Vec<u8>) -> Result<Vec<u8>, PerigeeHostError> + Send + Sync;

/// The native side. A test replaces the callback it cares about.
struct Native {
    measure: Box<Measure>,
    measure_batch: Option<Box<Measure>>,
    deliver: Box<Deliver>,
    notified: Box<Deliver>,
    batches: Mutex<Sender<ToRenderer>>,
    events: Mutex<Sender<PerigeeEvent>>,
}

impl PerigeeTextPort for Native {
    fn measure(&self, request: Vec<u8>) -> Result<Vec<u8>, PerigeeHostError> {
        (self.measure)(request)
    }

    fn measure_batch(&self, requests: Vec<u8>) -> Result<Vec<u8>, PerigeeHostError> {
        if let Some(measure_batch) = &self.measure_batch {
            return measure_batch(requests);
        }
        let decoded = TextRequest::decode_batch(&requests).expect("well formed");
        let mut metrics = Vec::with_capacity(decoded.len());
        for request in decoded {
            let answer = (self.measure)(request.encode())?;
            let metric = TextMetrics::decode(&answer).map_err(|_| failed("malformed"))?;
            metrics.push(metric);
        }
        Ok(TextMetrics::encode_batch(&metrics))
    }
}

impl PerigeeSink for Native {
    fn deliver(&self, target: PerigeeTarget, message: Vec<u8>) -> Result<(), PerigeeHostError> {
        (self.deliver)()?;
        let message = ToRenderer::decode(&message).expect("well formed");
        let (ToRenderer::Batch(Batch { target: inside, .. })
        | ToRenderer::Snapshot(Snapshot { target: inside, .. })) = &message;
        assert_eq!(target.attachment, inside.attachment.0);
        self.batches.lock().expect("whole").send(message).ok();
        Ok(())
    }
}

impl PerigeeHost for Native {
    fn notify(&self, event: PerigeeEvent) -> Result<(), PerigeeHostError> {
        self.events.lock().expect("whole").send(event).ok();
        (self.notified)()
    }
}

struct App {
    engine: PerigeeEngine,
    mount: PerigeeMount,
    target: Target,
    batches: Receiver<ToRenderer>,
    events: Receiver<PerigeeEvent>,
}

fn measure(request: Vec<u8>) -> Result<Vec<u8>, PerigeeHostError> {
    let request = TextRequest::decode(&request).expect("well formed");
    let measurer = perigee_test::FakeMeasurer::default();
    Ok(measurer.measure(&request).expect("it always can").encode())
}

impl App {
    fn new(change: impl FnOnce(&mut Native)) -> Self {
        let (batches, taken) = channel();
        let (events, seen) = channel();
        let mut native = Native {
            measure: Box::new(measure),
            measure_batch: None,
            deliver: Box::new(|| Ok(())),
            notified: Box::new(|| Ok(())),
            batches: Mutex::new(batches),
            events: Mutex::new(events),
        };
        change(&mut native);
        let native = Arc::new(native);
        let callbacks = Callbacks {
            text: native.clone(),
            sink: native.clone(),
            host: native,
        };
        let world = World::new(Limits::default());
        let builder = world.builder(Some(controls()));
        let engine = PerigeeEngine::start(builder, callbacks).expect("it fits");
        assert_eq!(
            code(engine.mount(1, false, env().encode(), None)),
            PerigeeErrorCode::Invalid,
            "there is nothing to mount yet"
        );
        engine.load_bundle(vec![]).expect("a good bundle");
        let mount = engine.mount(1, false, env().encode(), None);
        let mount = mount.expect("room");
        let app = Self {
            engine,
            mount,
            target: Target {
                surface: SurfaceId(mount.surface),
                mount_gen: MountGen(mount.mount_gen),
                attachment: AttachmentId(1),
            },
            batches: taken,
            events: seen,
        };
        app.send(ToEngine::Control(Control {
            target: app.target,
            kind: ControlKind::Attach,
            seen: Rev(0),
        }))
        .expect("new");
        app.send(ToEngine::Env(EnvUpdate {
            target: app.target,
            env_rev: EnvRev(1),
            env: env(),
        }))
        .expect("current");
        app
    }

    fn send(&self, message: ToEngine) -> Result<(), PerigeeError> {
        self.engine.receive(message.encode())
    }

    fn tell(&self, command: &str) {
        let value = Value::Str(command.to_owned()).encode();
        self.engine.update_input(self.mount, value).expect("room");
    }

    /// Waits for an event of this kind and returns it.
    fn wait(&self, kind: PerigeeEventKind) -> PerigeeEvent {
        let mut events = self.events.iter();
        events.find(|event| event.kind == kind).expect("it comes")
    }
}

fn code<T: std::fmt::Debug>(result: Result<T, PerigeeError>) -> PerigeeErrorCode {
    result.expect_err("refused").code
}

fn failed(reason: &str) -> PerigeeHostError {
    let reason = reason.to_owned();
    PerigeeHostError::Failed { reason }
}

#[test]
fn a_mount_lives_and_ends() {
    let app = App::new(|_| {});
    let first = app.batches.recv().expect("a first frame");
    let ToRenderer::Snapshot(snapshot) = first else {
        panic!("a snapshot comes first")
    };
    assert!(app.engine.usage().expect("running").wire_bytes > 0);
    app.send(ToEngine::Ack(Ack {
        target: app.target,
        rev: snapshot.rev,
    }))
    .expect("current");
    app.wait(PerigeeEventKind::FirstFrameApplied);
    app.engine.dispose(app.mount).expect("mounted");
    app.wait(PerigeeEventKind::Disposed);
    app.engine.join().expect("no panic");
    app.engine.join().expect("twice is fine");
    assert!(app.batches.recv().is_err(), "the callbacks are gone");
    assert!(app.events.recv().is_err());
    let usage = app.engine.usage().expect("it still counts");
    assert_eq!((usage.ui_contexts, usage.heap_bytes), (0, 0));
    assert_eq!(
        code(app.engine.dispose(app.mount)),
        PerigeeErrorCode::Stopped
    );
}

#[test]
fn callback_error_surfaces_as_fault() {
    let broken: [Box<Measure>; 4] = [
        Box::new(|_| Err(failed("no font"))),
        Box::new(|_| Err(PerigeeHostError::Unavailable)),
        Box::new(|_| Ok(vec![1, 2, 3])),
        Box::new(|_| panic!("on purpose")),
    ];
    for answer in broken {
        let app = App::new(|native| native.measure = answer);
        let event = app.wait(PerigeeEventKind::BlockedFallback);
        assert_eq!((&*event.code, &*event.phase), ("unavailable", "layout"));
        assert!(!event.message.is_empty());
        app.engine.join().expect("the engine goes on");
    }
}

#[test]
fn a_failing_sink_detaches() {
    let refuse: [Box<Deliver>; 2] = [
        Box::new(|| Err(failed("no handler"))),
        Box::new(|| panic!("on purpose")),
    ];
    for deliver in refuse {
        let app = App::new(|native| native.deliver = deliver);
        app.wait(PerigeeEventKind::RendererLost);
        let ack = ToEngine::Ack(Ack {
            target: app.target,
            rev: Rev(1),
        });
        assert_eq!(code(app.send(ack)), PerigeeErrorCode::Retired);
        app.engine.join().expect("the engine goes on");
    }
}

#[test]
fn a_failing_observer_changes_nothing() {
    let app = App::new(|native| native.notified = Box::new(|| panic!("on purpose")));
    app.batches.recv().expect("a first frame");
    app.engine.dispose(app.mount).expect("mounted");
    app.wait(PerigeeEventKind::Disposed);
    app.engine.join().expect("no panic");
}

#[test]
fn exports_turn_panics_into_errors() {
    let result: Result<(), _> = guard(|| panic!("out of {}", "luck"));
    let error = result.expect_err("a panic");
    assert_eq!(error.code, PerigeeErrorCode::Panicked);
    assert!(!error.reason.contains("out of luck"));
}

#[test]
fn a_later_engine_fault_reports_itself() {
    let app = App::new(|_| {});
    // The call itself succeeds. The scripts panic afterwards, on their own thread.
    app.wait(PerigeeEventKind::Started);
    app.tell("panic");
    let event = app.wait(PerigeeEventKind::Failed);
    assert_eq!((&*event.code, &*event.phase), ("internal", "task"));
    assert!(event.incident > 0);
    let late = app.engine.mount(2, false, env().encode(), None);
    assert_eq!(code(late), PerigeeErrorCode::Stopped);
    app.engine.join().expect("it was caught");
}

#[test]
fn bad_calls_name_their_problem() {
    let app = App::new(|_| {});
    let invalid = PerigeeEntry {
        key: "@test/unknown".into(),
        value: "@test/missing".into(),
    };
    assert_eq!(
        code(app.engine.prepare_design(app.mount, None, vec![invalid])),
        PerigeeErrorCode::Invalid
    );
    let stale = PerigeeMount {
        mount_gen: app.mount.mount_gen + 1,
        ..app.mount
    };
    assert_eq!(
        code(app.engine.prepare_design(stale, None, vec![])),
        PerigeeErrorCode::NoMount
    );
    app.engine
        .prepare_design(app.mount, Some("@test/design".into()), vec![])
        .unwrap();
    let mut other = ToEngine::Ack(Ack {
        target: app.target,
        rev: Rev(1),
    })
    .encode();
    other[0] = 99;
    assert_eq!(code(app.engine.receive(other)), PerigeeErrorCode::Protocol);
    let mut bad_tag = PROTOCOL_VERSION.to_le_bytes().to_vec();
    bad_tag.push(77);
    assert_eq!(
        code(app.engine.receive(bad_tag)),
        PerigeeErrorCode::Malformed
    );
    assert_eq!(
        code(app.engine.update_input(app.mount, vec![])),
        PerigeeErrorCode::Malformed
    );
    let huge = vec![0; 1 << 20];
    assert_eq!(
        code(app.engine.receive(huge.clone())),
        PerigeeErrorCode::Full
    );
    assert_eq!(
        code(app.engine.update_input(app.mount, huge.clone())),
        PerigeeErrorCode::Full
    );
    assert_eq!(
        code(app.engine.mount(2, false, env().encode(), Some(huge))),
        PerigeeErrorCode::Full
    );
    let unknown = PerigeeMount {
        surface: 9,
        mount_gen: 9,
    };
    assert_eq!(code(app.engine.dispose(unknown)), PerigeeErrorCode::NoMount);
}

#[test]
fn a_stalled_renderer_gets_few_batches() {
    let app = App::new(|_| {});
    app.batches.recv().expect("a first frame");
    app.wait(PerigeeEventKind::Started);
    for round in 0..100 {
        app.tell("report:1");
        app.wait(PerigeeEventKind::Warning);
        app.tell(&format!("set:{round}"));
    }
    app.engine.join().expect("no panic");
    assert!(app.batches.iter().count() < Limits::default().batches_in_flight);
}

#[test]
fn the_engine_thread_cant_wait_for_itself() {
    let own: Arc<OnceLock<PerigeeEngine>> = Arc::default();
    let (answers, answer) = channel();
    let answers = Mutex::new(answers);
    let inside = own.clone();
    let app = App::new(|native| {
        native.notified = Box::new(move || {
            if let Some(engine) = inside.get() {
                answers.lock().expect("whole").send(engine.join()).ok();
            }
            Ok(())
        });
    });
    app.batches.recv().expect("a first frame");
    let mount = app.mount;
    assert!(own.set(app.engine).is_ok());
    let engine = own.get().expect("just set");
    engine.dispose(mount).expect("mounted");
    let answer = answer.recv().expect("it came back");
    assert_eq!(code(answer), PerigeeErrorCode::Invalid);
    engine.join().expect("from outside it can");
}

#[test]
fn components_come_in_the_order_of_their_numbers() {
    let app = App::new(|_| {});
    let all = app.engine.components().expect("running");
    let names: Vec<_> = all.iter().map(|it| it.name.as_str()).collect();
    assert!(names.is_sorted());
    assert_eq!(names.len(), 5);
    let controls: Vec<_> = all.iter().map(|it| it.control.clone()).collect();
    assert_eq!(controls[0].as_deref(), Some("@perigee/button.test"));
}

#[test]
fn the_bundle_hash_is_stable() {
    let app = App::new(|_| {});
    let again = app.engine.load_bundle(vec![]).expect("good");
    assert_eq!(app.engine.load_bundle(vec![]), Ok(again));
}

#[test]
fn reload_candidate_and_inspect_round_trip_through_ffi() {
    let app = App::new(|_| {});
    let first = app.batches.recv().expect("a first frame");
    let ToRenderer::Snapshot(snapshot) = first else {
        panic!("a snapshot comes first")
    };
    app.send(ToEngine::Ack(Ack {
        target: app.target,
        rev: snapshot.rev,
    }))
    .expect("ack");
    app.wait(PerigeeEventKind::FirstFrameApplied);

    let secret = "top-secret-ffi-value-98765";
    app.tell(&format!("set:{secret}"));
    app.batches.recv().expect("updated batch");

    let raw = app.engine.inspect(1).expect("debug inspect");
    assert!(
        !raw.contains(secret),
        "FFI inspect must never expose private prop values: {raw}"
    );
    let inspected: serde_json::Value = serde_json::from_str(&raw).expect("valid inspection JSON");
    assert_eq!(inspected["surface"], 1);
    assert_eq!(inspected["reload_state"], "fresh");
    assert_eq!(inspected["design"], "@test/design");
    let selection = inspected["selection_id"]
        .as_str()
        .expect("a decimal string");
    assert!(selection.parse::<u64>().is_ok(), "{inspected}");
    assert!(
        inspected["tree"]
            .as_array()
            .is_some_and(|nodes| nodes.len() == 4),
        "{inspected}"
    );
    assert!(inspected["rects"].is_object(), "{inspected}");
    assert!(inspected["props"].is_object(), "{inspected}");
    assert!(inspected["tasks"].is_object(), "{inspected}");

    assert_eq!(code(app.engine.inspect(99)), PerigeeErrorCode::NoMount);
    assert_eq!(
        code(app.engine.reload_candidate(vec![99, 0, 1])),
        PerigeeErrorCode::Protocol
    );
    let mut bad_candidate = perigee_types::pack::FORMAT_VERSION.to_le_bytes().to_vec();
    bad_candidate.push(255);
    assert_eq!(
        code(app.engine.reload_candidate(bad_candidate)),
        PerigeeErrorCode::Malformed
    );

    let v2_hash = app
        .engine
        .reload_candidate(engine::pack("cards-v2").encode())
        .expect("v2 reload accepted");
    assert_eq!(v2_hash.len(), 64);
    let reloaded = app.batches.recv().expect("post-reload snapshot");
    assert!(
        matches!(reloaded, ToRenderer::Snapshot(_)),
        "reload pushes a fresh snapshot"
    );
    let after_v2: serde_json::Value =
        serde_json::from_str(&app.engine.inspect(1).expect("inspect after reload"))
            .expect("valid JSON");
    assert_eq!(after_v2["reload_state"], "fresh");

    let incompatible = engine::pack_with("future", |manifest| {
        manifest.api = "9.0..10.0".parse().expect("range");
    });
    assert_eq!(
        code(app.engine.reload_candidate(incompatible.encode())),
        PerigeeErrorCode::Incompatible
    );
    let stale: serde_json::Value =
        serde_json::from_str(&app.engine.inspect(1).expect("inspect stale")).expect("valid JSON");
    assert_eq!(stale["reload_state"], "stale");

    app.engine.join().expect("clean join");
}

#[test]
fn reload_candidate_and_inspect_are_unavailable_in_release_mode() {
    let (batches, _taken) = channel();
    let (events, _seen) = channel();
    let native = Arc::new(Native {
        measure: Box::new(measure),
        measure_batch: None,
        deliver: Box::new(|| Ok(())),
        notified: Box::new(|| Ok(())),
        batches: Mutex::new(batches),
        events: Mutex::new(events),
    });
    let callbacks = Callbacks {
        text: native.clone(),
        sink: native.clone(),
        host: native,
    };
    let world = World::new(Limits::default());
    let factory = perigee_test::FakeFactory::new(|_config: &perigee_vm::VmConfig| {
        struct Empty;
        impl perigee_test::Script for Empty {
            fn mount(
                &mut self,
                _program: &perigee_types::pack::Program,
                _host: &mut dyn perigee_vm::Host,
            ) -> Result<(), perigee_vm::VmFault> {
                Ok(())
            }
            fn dispatch(
                &mut self,
                _input: &perigee_vm::ScriptInput,
                _host: &mut dyn perigee_vm::Host,
            ) -> Result<(), perigee_vm::VmFault> {
                Ok(())
            }
            fn dispose(&mut self, _host: &mut dyn perigee_vm::Host) {}
        }
        Ok(Box::new(Empty) as Box<dyn perigee_test::Script>)
    });
    let builder = perigee_core::EngineBuilder::new(perigee_core::EngineConfig {
        admission: world.admission.clone(),
        platform: perigee_types::schema::Platform::Android,
        renderer: Some(controls()),
        debug: false,
    })
    .vm_factory(factory)
    .plugin(perigee_builtins::Components)
    .plugin(world.offer.clone())
    .provider("@test/offer");
    let engine = PerigeeEngine::start(builder, callbacks).expect("release engine");
    engine.load_bundle(vec![]).expect("bundle");
    engine.mount(1, false, env().encode(), None).expect("mount");

    assert_eq!(
        code(engine.reload_candidate(engine::pack("cards-v2").encode())),
        PerigeeErrorCode::Unavailable
    );
    assert_eq!(code(engine.inspect(1)), PerigeeErrorCode::Unavailable);

    engine.join().expect("clean join");
}

#[test]
fn m3_grants_session_retirement_and_memory_pressure_exports() {
    let app = App::new(|_| {});
    let first = app.batches.recv().expect("a first frame");
    let ToRenderer::Snapshot(snapshot) = first else {
        panic!("a snapshot comes first")
    };
    app.send(ToEngine::Ack(Ack {
        target: app.target,
        rev: snapshot.rev,
    }))
    .expect("ack");
    app.wait(PerigeeEventKind::FirstFrameApplied);

    // Grants validation & dispatch.
    app.engine
        .set_surface_grants(1, vec!["camera".into()])
        .expect("valid grant");
    assert_eq!(
        code(app.engine.set_surface_grants(1, vec!["bad grant".into()])),
        PerigeeErrorCode::Invalid
    );
    assert_eq!(
        code(app.engine.set_surface_grants(99, vec!["camera".into()])),
        PerigeeErrorCode::NoMount
    );
    assert_eq!(
        code(app.engine.revoke_grant(String::new())),
        PerigeeErrorCode::Invalid
    );
    app.engine
        .revoke_grant("camera".into())
        .expect("revoke grant");

    // Memory pressure validation & dispatch.
    app.engine.memory_pressure(1).expect("moderate");
    app.engine.memory_pressure(2).expect("critical");
    assert_eq!(
        code(app.engine.memory_pressure(0)),
        PerigeeErrorCode::Invalid
    );
    assert_eq!(
        code(app.engine.memory_pressure(3)),
        PerigeeErrorCode::Invalid
    );

    // Retiring session 0 disposes the mount bound to session 0 and allows a fresh mount.
    app.engine.retire_session(0).expect("retire session 0");
    app.wait(PerigeeEventKind::Disposed);

    let fresh = app
        .engine
        .mount(1, false, env().encode(), None)
        .expect("fresh mount after session retirement");
    app.wait(PerigeeEventKind::Started);
    app.engine.dispose(fresh).expect("dispose fresh");
    app.wait(PerigeeEventKind::Disposed);

    app.engine.join().expect("clean join");
}

#[test]
fn measure_batch_errors_and_wrong_length_surface_as_fault() {
    let broken: [Box<Measure>; 5] = [
        Box::new(|_| Err(failed("no font"))),
        Box::new(|_| Err(PerigeeHostError::Unavailable)),
        Box::new(|_| Ok(vec![1, 2, 3])),
        Box::new(|_| Ok(TextMetrics::encode_batch(&[]))),
        Box::new(|_| panic!("on purpose")),
    ];
    for answer in broken {
        let app = App::new(|native| native.measure_batch = Some(answer));
        let event = app.wait(PerigeeEventKind::BlockedFallback);
        assert_eq!((&*event.code, &*event.phase), ("unavailable", "layout"));
        assert!(!event.message.is_empty());
        app.engine.join().expect("the engine goes on");
    }
}

#[test]
fn invalid_initial_grants_never_start_a_mount() {
    let app = App::new(|_| {});
    assert_eq!(
        code(app.engine.mount_with_grants(
            2,
            false,
            env().encode(),
            None,
            vec!["bad grant!".into()]
        )),
        PerigeeErrorCode::Invalid,
    );
    let mount = app
        .engine
        .mount_with_grants(2, false, env().encode(), None, vec!["tracker.read".into()])
        .expect("valid grants");
    assert_eq!(mount.surface, 2);
    app.engine.stop().expect("stop");
    app.engine.join().expect("clean exit");
}

#[test]
fn headless_exports_validate_channels_data_and_grants() {
    let app = App::new(|_| {});
    let start = |channel: &str, grant: &str| {
        app.engine.start_headless(
            env().encode(),
            None,
            vec![channel.into()],
            vec![grant.into()],
            1000,
        )
    };
    assert_eq!(code(start("", "tracker.read")), PerigeeErrorCode::Invalid);
    assert_eq!(code(start("sync", "bad grant!")), PerigeeErrorCode::Invalid);
    assert_eq!(
        code(app.engine.send_host_event("sync".into(), vec![], 5)),
        PerigeeErrorCode::Malformed
    );
    let id = start("sync", "tracker.read").expect("admitted");
    assert_ne!(id, 0);
    app.engine
        .send_host_event("sync".into(), Value::Null.encode(), 500)
        .expect("plain event");
    app.engine.join().expect("clean exit");
    assert_eq!(
        code(app.engine.cancel_headless(id)),
        PerigeeErrorCode::Stopped
    );
}

#[test]
fn host_config_exposes_paths_and_entries() {
    let config = perigee_ffi::PerigeeHostConfig {
        data_dir: Some("/app/data".into()),
        cache_dir: Some("/app/cache".into()),
        entries: vec![
            perigee_ffi::PerigeeEntry {
                key: "channel".into(),
                value: "beta".into(),
            },
            perigee_ffi::PerigeeEntry {
                key: "channel".into(),
                value: "stable".into(),
            },
            perigee_ffi::PerigeeEntry {
                key: "env".into(),
                value: "prod".into(),
            },
        ],
    };
    assert_eq!(config.data_dir.as_deref(), Some("/app/data"));
    assert_eq!(config.cache_dir.as_deref(), Some("/app/cache"));
    assert_eq!(config.get("channel"), Some("stable"));
    assert_eq!(config.get("env"), Some("prod"));
    assert_eq!(config.get("missing"), None);
    let map = config.entries_map();
    assert_eq!(map.get("channel").map(String::as_str), Some("stable"));
    assert_eq!(map.get("env").map(String::as_str), Some("prod"));
}
