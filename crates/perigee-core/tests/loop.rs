//! Turns, mounts and limits, without a script language or a platform.

#![forbid(unsafe_code)]

mod common;

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;

use common::*;
use perigee_builtins::components::button;
use perigee_core::*;
use perigee_sdk::limits::Limits;
use perigee_types::text::MeasureError;
use perigee_types::wire::{EnvUpdate, ToEngine};
use perigee_types::{Env, EnvRev, SurfaceId, Value};

#[test]
fn tick_order_events_effects_layout_batch() {
    let mut rig = Rig::new();
    let mut client = rig.show(1);
    let journal = rig.world.journal.clone();
    rig.world.text.answer_with(move |_, usual| {
        journal.add("measure");
        Ok(usual)
    });
    client.set_env(Env {
        font_rev: 1,
        ..env()
    });
    client.press();
    let data = Value::Str("set:hello".to_owned());
    (rig.engine.handle.update_input(client.mount, data)).expect("room");
    rig.engine.turn();
    let mut order = rig.world.journal.take();
    order.dedup();
    assert_eq!(
        order,
        ["env", "data set:hello", "press", "measure", "batch"]
    );
    client.publish();
    assert_eq!(client.label(), "1");
}

#[test]
fn each_input_turn_flushes_before_layout() {
    let mut rig = Rig::new();
    let mut client = rig.show(1);
    for _ in 0..3 {
        client.press();
    }
    rig.world.text.take();
    rig.engine.turn();
    assert_eq!(
        rig.world.journal.take(),
        ["press", "press", "press", "batch"]
    );
    let texts = rig.world.text.take();
    assert!(texts.iter().all(|it| &*it.content.spans[0].text == "3"));
    client.publish();
    assert_eq!(client.label(), "3");
}

#[test]
fn bindings_missing_fails_before_mount() {
    let world = World::new(Limits::default());
    let mut renderer = controls();
    renderer
        .controls
        .retain(|it| &*it.component != button::NAME);
    let error = world.builder(Some(renderer)).build().err();
    let error = error.expect("nothing draws a button").to_string();
    assert!(error.contains(button::NAME), "{error}");
    assert!(world.journal.take().is_empty());
}

#[test]
fn dispose_progresses_under_flood() {
    let mut rig = Rig::with(Limits {
        surface_messages: 16,
        ..Limits::default()
    });
    let mut client = rig.show(1);
    let mut accepted = 0;
    loop {
        let event = client.event(button::NAME);
        match client.send(event) {
            Ok(()) => accepted += 1,
            Err(refused) => {
                assert_eq!(refused, Refused::Full);
                break;
            }
        }
    }
    assert_eq!(accepted, 16);
    for _ in 0..1000 {
        client.ack(client.rev).expect("always room");
        client.set_env(env());
    }
    rig.engine
        .handle
        .dispose(client.mount)
        .expect("always room");
    rig.engine.turn();
    assert_eq!(rig.world.journal.take(), ["dispose", "drop"]);
    assert_eq!(
        rig.events(client.mount).last().map(String::as_str),
        Some("disposed")
    );
    let usage = rig.engine.handle.usage();
    assert_eq!((usage.queued_bytes.used, usage.wire_bytes.used), (0, 0));
    assert_eq!((usage.heap_bytes.used, usage.ui_contexts.used), (0, 0));
}

#[test]
fn dispose_cancels_pending_work() {
    let mut rig = Rig::new();
    let mut client = rig.show(1);
    rig.events(client.mount);
    client.press();
    rig.engine.handle.dispose(client.mount).expect("mounted");
    let press = client.event(button::NAME);
    assert_eq!(client.send(press.clone()), Err(Refused::NoMount));
    assert_eq!(rig.settle(), Next::Idle);
    assert_eq!(rig.world.journal.take(), ["dispose", "drop"]);
    assert_eq!(rig.events(client.mount), ["disposed"]);
    assert_eq!(rig.world.sink.waiting(), 0);
    assert_eq!(client.send(press), Err(Refused::NoMount));
    assert_eq!(
        rig.engine.handle.dispose(client.mount),
        Err(Refused::NoMount)
    );

    // Also before it ever ran.
    let mount = rig.engine.handle.mount(rig.request(1)).expect("room");
    rig.engine.handle.dispose(mount).expect("waiting");
    rig.settle();
    assert!(rig.world.journal.take().is_empty());
    assert_eq!(rig.events(mount), ["disposed"]);
}

#[test]
fn failed_activation_preserves_running_mount() {
    let mut rig = Rig::new();
    let mut client = rig.show(1);
    rig.events(client.mount);
    let load = |rig: &Rig| rig.engine.handle.load_bundle(&BTreeMap::new());

    rig.world.offer.set(pack_with("cards", |manifest| {
        manifest.std = "9.0..10.0".parse().expect("a range");
    }));
    assert!(matches!(load(&rig), Err(LoadError::Pack(_))));
    let mut corrupt = pack("cards");
    corrupt.packs[0].manifest[10] ^= 1;
    rig.world.offer.set(corrupt);
    assert!(matches!(load(&rig), Err(LoadError::Pack(_))));

    // A valid bundle whose script fails while it builds its screen.
    rig.world.offer.set(pack("broken"));
    rig.bundle = load(&rig).expect("intact");
    let broken = rig.engine.handle.mount(rig.request(1)).expect("room");
    rig.settle();
    assert_eq!(rig.events(broken), ["failed Event Script"]);
    assert!(rig.events(client.mount).is_empty());
    client.press();
    rig.settle();
    client.publish();
    assert_eq!(client.label(), "1");

    rig.world.offer.set(pack("better"));
    rig.bundle = load(&rig).expect("intact");
    let better = rig.engine.handle.mount(rig.request(1)).expect("room");
    rig.settle();
    assert!(better.mount_gen > client.mount.mount_gen);
    assert_eq!(rig.events(better), ["started"]);
    assert_eq!(rig.events(client.mount), ["disposed"]);
    assert_eq!(client.ack(client.rev), Err(Refused::NoMount));
    assert_eq!(rig.engine.handle.usage().ui_contexts.used, 1);
}

#[test]
fn a_script_fault_ends_one_mount() {
    let mut rig = Rig::new();
    let mut first = rig.show(1);
    let mut second = rig.show(2);
    rig.events(first.mount);
    first.press();
    rig.tell(first.mount, "fault");
    assert_eq!(rig.events(first.mount), ["failed Event Script"]);
    assert_eq!(
        rig.world.journal.take(),
        ["data fault", "drop"],
        "no cleanup in a broken VM"
    );
    assert!(first.take().is_empty(), "nothing half done gets out");
    assert_eq!(first.ack(first.rev), Err(Refused::NoMount));
    second.press();
    rig.settle();
    second.publish();
    assert_eq!(second.label(), "1");
    assert_eq!(rig.engine.handle.usage().ui_contexts.used, 1);
}

#[test]
fn a_panic_ends_every_mount() {
    let mut rig = Rig::new();
    let (first, second) = (rig.show(1), rig.show(2));
    rig.events(first.mount);
    rig.events(second.mount);
    let panic = Value::Str("panic".to_owned());
    (rig.engine.handle.update_input(first.mount, panic)).expect("room");
    assert_eq!(rig.settle(), Next::Stopped);
    for client in [&first, &second] {
        assert_eq!(rig.events(client.mount), ["failed Task Internal"]);
        assert_eq!(client.ack(client.rev), Err(Refused::Stopped));
    }
    let late = rig.engine.handle.mount(rig.request(3));
    assert_eq!(late, Err(Refused::Stopped));
    assert_eq!(rig.engine.turn(), Next::Stopped);
    let usage = rig.engine.handle.usage();
    assert_eq!((usage.ui_contexts.used, usage.wire_bytes.used), (0, 0));
}

#[test]
fn host_data_needs_no_interaction() {
    let mut rig = Rig::new();
    let mut request = rig.request(1);
    request.input = Some(Value::Str("set:early".to_owned()));
    let old = rig.engine.handle.mount(request).expect("room");
    rig.settle();
    assert_eq!(
        rig.world.journal.take(),
        ["env", "data set:early", "mount cards"],
        "the first screen already knows it"
    );
    let client = rig.show(1);
    let late = rig.engine.handle.update_input(old, Value::Null);
    assert_eq!(late, Err(Refused::NoMount));
    for text in ["a", "b", "c"] {
        let data = Value::Str(format!("set:{text}"));
        (rig.engine.handle.update_input(client.mount, data)).expect("it replaces the last");
    }
    rig.settle();
    assert_eq!(rig.world.journal.take(), ["data set:c", "batch"]);
}

#[test]
fn host_limits_are_shared_and_exact() {
    let limits = Limits::default();
    let one = World::new(limits);
    let mut first = Rig::of(one.clone());
    let mut second = Rig::of(World::sharing(one.admission.clone()));
    let mount = |rig: &Rig, surface| rig.engine.handle.mount(rig.request(surface));
    let a = mount(&first, 1).expect("one");
    mount(&second, 1).expect("two");
    let mut headless = first.request(7);
    headless.kind = MountKind::Headless;
    first.engine.handle.mount(headless).expect("a headless one");
    assert_eq!(mount(&second, 2), Err(Refused::Full));
    let usage = first.engine.handle.usage();
    assert_eq!((usage.ui_contexts.used, usage.ui_contexts.refused), (2, 1));
    assert_eq!(usage.heap_bytes.used, usage.heap_bytes.limit, "to the byte");
    assert_eq!(usage, {
        let other = second.engine.handle.usage();
        Usage {
            queued_bytes: usage.queued_bytes,
            wire_bytes: usage.wire_bytes,
            ..other
        }
    });
    first.settle();
    second.settle();
    first.engine.handle.dispose(a).expect("mounted");
    assert_eq!(mount(&second, 2), Err(Refused::Full), "it isn't gone yet");
    first.settle();
    mount(&second, 2).expect("room again");
}

#[test]
fn one_byte_over_is_refused() {
    // A press weighs the same each time, so its size can be measured first.
    let mut probe = Rig::new();
    let mut client = probe.show(1);
    client.press();
    let press = probe.engine.handle.usage().queued_bytes.used;
    for (bytes, fits) in [(2 * press, true), (2 * press - 1, false)] {
        let mut rig = Rig::with(Limits {
            surface_bytes: bytes,
            ..Limits::default()
        });
        let mut client = rig.show(1);
        client.press();
        let second = client.event(button::NAME);
        let sent = client.send(second);
        assert_eq!(sent.is_ok(), fits);
        let used = if fits { 2 * press } else { press };
        assert_eq!(rig.engine.handle.usage().queued_bytes.used, used);
        rig.settle();
        assert_eq!(rig.engine.handle.usage().queued_bytes.used, 0);
        assert_eq!(rig.world.journal.count("press"), used / press);
    }
}

#[test]
fn an_idle_engine_stays_idle() {
    let mut rig = Rig::new();
    let mut client = rig.show(1);
    client.press();
    rig.settle();
    client.publish();
    assert_eq!(rig.settle(), Next::Idle, "no deadline and no more work");
    rig.world.journal.take();
    rig.world.text.take();
    rig.world.clock.advance(3_600_000);
    assert_eq!(rig.engine.turn(), Next::Idle);
    assert!(rig.world.journal.take().is_empty());
    assert!(rig.world.text.take().is_empty());
}

#[test]
fn every_mount_gets_its_part() {
    let mut rig = Rig::new();
    let mut busy = rig.show(1);
    let mut other = rig.show(2);
    for _ in 0..30 {
        busy.press();
    }
    other.press();
    assert_eq!(rig.engine.turn(), Next::Ready, "more is waiting");
    assert_eq!(other.publish(), 1, "in the same turn as the first few");
    busy.publish();
    assert!(busy.label().parse::<u32>().expect("a number") < 30);
    for _ in 0..2 {
        rig.settle();
        busy.publish();
    }
    assert_eq!(busy.label(), "30");
}

#[test]
fn slow_scripts_yield() {
    let mut world = World::new(Limits::default());
    world.clock = std::sync::Arc::new(perigee_test::ManualClock::ticking(5));
    let mut rig = Rig::of(world);
    let mut client = rig.show(1);
    for _ in 0..6 {
        client.press();
    }
    rig.engine.turn();
    let first = rig.world.journal.count("press");
    assert!((1..6).contains(&first), "{first}");
    rig.settle();
    assert_eq!(rig.world.journal.count("press"), 6);
}

#[test]
fn scripts_continue_in_later_turns() {
    let mut rig = Rig::new();
    let client = rig.show(1);
    let data = Value::Str("again:3".to_owned());
    (rig.engine.handle.update_input(client.mount, data)).expect("room");
    let turns = std::iter::repeat_with(|| rig.engine.turn());
    assert_eq!(turns.take_while(|next| *next == Next::Ready).count(), 3);
    assert_eq!(rig.world.journal.count("again"), 3);
}

#[test]
fn reports_are_bounded() {
    let mut rig = Rig::new();
    let client = rig.show(1);
    rig.events(client.mount);
    rig.tell(client.mount, "report:100");
    let events = rig.events(client.mount);
    assert_eq!(events.len(), 17);
    assert_eq!(events[16], "dropped 84");
}

#[test]
fn a_headless_mount_has_no_layout() {
    let world = World::new(Limits::default());
    let mut engine = world.builder(None).build().expect("it fits").manual();
    let bundle = engine.handle.load_bundle(&BTreeMap::new()).expect("good");
    let request = |kind| MountRequest {
        surface: SurfaceId(1),
        kind,
        bundle: bundle.clone(),
        env: env(),
        input: None,
    };
    let refused = engine.handle.mount(request(MountKind::Ui));
    assert!(matches!(refused, Err(Refused::Invalid(_))));
    let mount = engine
        .handle
        .mount(request(MountKind::Headless))
        .expect("room");
    engine.settle();
    let data = Value::Str("rows:500".to_owned());
    engine.handle.update_input(mount, data).expect("room");
    assert_eq!(engine.settle(), Next::Idle);
    assert!(world.text.take().is_empty());
    assert_eq!(world.sink.waiting(), 0);
    engine.handle.stop();
    assert_eq!(engine.settle(), Next::Stopped);
    assert_eq!(world.events.take(mount), ["started", "disposed"]);
}

#[test]
fn paint_alone_does_not_retry_a_failed_measurement() {
    let mut rig = Rig::new();
    let mut client = rig.show(1);
    rig.world.text.answer_with(|_, _| Err(MeasureError::Failed));
    rig.tell(client.mount, "set:bad");
    assert!(!rig.world.text.take().is_empty());
    client.set_env(Env {
        theme_rev: 1,
        ..env()
    });
    rig.settle();
    assert!(rig.world.text.take().is_empty());
    assert!(client.take().is_empty(), "keep the last good frame");
}

#[test]
fn a_bad_layout_takes_no_presses() {
    let mut rig = Rig::new();
    let mut client = rig.show(1);
    rig.events(client.mount);
    let before = client.event(button::NAME);
    (rig.world.text).answer_with(|request, usual| match &*request.content.spans[0].text {
        "bad" => Err(MeasureError::Failed),
        _ => Ok(usual),
    });
    rig.tell(client.mount, "rebind");
    client.publish();
    rig.tell(client.mount, "set:bad");
    assert_eq!(rig.events(client.mount), ["blocked KeepFrame"]);
    assert!(client.take().is_empty());
    rig.world.journal.take();

    client.send(before).expect("the queue takes it");
    client.press();
    rig.settle();
    assert!(
        rig.world.journal.take().is_empty(),
        "no action and no new attempt"
    );

    rig.tell(client.mount, "set:bad");
    assert!(
        rig.events(client.mount).is_empty(),
        "it was reported already"
    );
    let stale = client.event(button::NAME);
    rig.tell(client.mount, "set:good");
    assert_eq!(rig.events(client.mount), ["resumed"]);
    rig.world.journal.take();
    client.send(stale).expect("the queue takes it");
    rig.settle();
    assert!(
        rig.world.journal.take().is_empty(),
        "it saw the frame from before"
    );
    let messages = client.take();
    assert_eq!((messages.len(), snapshots(&messages)), (1, 1));
    messages
        .into_iter()
        .for_each(|message| client.apply(message));
    assert_eq!(client.label(), "good");
    client.press();
    rig.settle();
    assert_eq!(rig.world.journal.count("press"), 1);
}

#[test]
fn an_impossible_environment_is_refused() {
    use std::sync::Arc;

    use perigee_types::env::{ControlMetrics, Metrics};
    use perigee_types::geometry::Edges;

    let with_control = |name: &str, control: ControlMetrics| Env {
        metrics: Arc::new(Metrics {
            generation: 1,
            controls: BTreeMap::from([(name.to_owned(), control)]),
        }),
        ..env()
    };
    let too_many_controls = Env {
        metrics: Arc::new(Metrics {
            generation: 1,
            controls: (0..1025)
                .map(|i| (format!("c{i}"), ControlMetrics::default()))
                .collect(),
        }),
        ..env()
    };

    let rig = Rig::new();
    for bad in [
        Env {
            density: 0.0,
            ..env()
        },
        Env {
            density: f32::NAN,
            ..env()
        },
        Env {
            viewport_px: (-1, 5),
            ..env()
        },
        with_control(
            "button.filled",
            ControlMetrics {
                inset: Edges {
                    start: f32::NAN,
                    ..Edges::default()
                },
                ..ControlMetrics::default()
            },
        ),
        with_control(
            "button.filled",
            ControlMetrics {
                inset: Edges {
                    top: f32::INFINITY,
                    ..Edges::default()
                },
                ..ControlMetrics::default()
            },
        ),
        with_control(
            "button.filled",
            ControlMetrics {
                min_width: -1.0,
                ..ControlMetrics::default()
            },
        ),
        with_control(
            "button.filled",
            ControlMetrics {
                min_height: 1_000_000.0,
                ..ControlMetrics::default()
            },
        ),
        with_control("", ControlMetrics::default()),
        with_control(&"a".repeat(200), ControlMetrics::default()),
        too_many_controls,
    ] {
        let mut request = rig.request(1);
        request.env = bad;
        let refused = rig.engine.handle.mount(request);
        assert!(matches!(refused, Err(Refused::Invalid(_))));
    }
    assert_eq!(rig.engine.handle.usage().ui_contexts.used, 0);
}

#[test]
fn a_real_thread_gives_the_same_result_and_ends() {
    for _ in 0..50 {
        let mut rig = Rig::new();
        let world = World::new(Limits::default());
        let running = world.engine().spawn().expect("a thread");
        let handle = running.handle.clone();
        let bundle = handle.load_bundle(&BTreeMap::new()).expect("good");
        let request = MountRequest {
            bundle,
            ..rig.request(1)
        };
        let mount = handle.mount(request).expect("room");
        rig.engine.handle = handle.clone();
        let mut client = Client::new(&rig, mount);
        client.watch(&world);
        client.attach(env());
        // The renderer and the engine really run side by side here.
        while client.publish() == 0 {
            std::thread::yield_now();
        }
        for _ in 0..20 {
            client.press();
        }
        while client.label() != "20" {
            client.publish();
            std::thread::yield_now();
        }
        handle.stop();
        running.thread.join().expect("no panic");
        assert_eq!(handle.dispose(mount), Err(Refused::Stopped));
        let events = world.events.take(mount);
        assert_eq!(events, ["started", "firstframeapplied", "disposed"]);
        assert_eq!(world.journal.count("press"), 20);
        let usage = handle.usage();
        assert_eq!((usage.ui_contexts.used, usage.wire_bytes.used), (0, 0));
    }
}

#[test]
fn a_broken_sink_detaches_the_renderer() {
    let mut rig = Rig::new();
    let mut client = rig.show(1);
    rig.events(client.mount);
    rig.world.sink.broken.store(true, Ordering::Relaxed);
    rig.tell(client.mount, "set:unseen");
    assert_eq!(rig.events(client.mount), ["rendererlost"]);
    assert_eq!(client.ack(client.rev), Err(Refused::Retired));
    assert_eq!(rig.engine.handle.usage().wire_bytes.used, 0);
    rig.world.sink.broken.store(false, Ordering::Relaxed);
    client.attach(env());
    rig.settle();
    client.publish();
    assert_eq!(client.label(), "unseen");
}

#[test]
fn a_locale_has_a_longest_length() {
    let with_locale = |bytes| Env {
        locale: "x".repeat(bytes),
        ..env()
    };
    let mut rig = Rig::new();
    let refused = rig.engine.handle.mount(MountRequest {
        env: with_locale(257),
        ..rig.request(2)
    });
    assert!(matches!(refused, Err(Refused::Invalid(_))), "{refused:?}");

    let target = rig.show(1).target;
    let send = |rig: &Rig, env_rev, env| {
        rig.engine.handle.send(ToEngine::Env(EnvUpdate {
            target,
            env_rev: EnvRev(env_rev),
            env,
        }))
    };
    let before = rig.engine.handle.usage().queued_bytes.used;
    let refused = send(&rig, 100, with_locale(257));
    assert!(matches!(refused, Err(Refused::Invalid(_))), "{refused:?}");
    assert_eq!(rig.engine.handle.usage().queued_bytes.used, before);

    // What fits is still charged in full, with its spare capacity.
    let mut longest = with_locale(256);
    longest.locale.reserve_exact(4096);
    send(&rig, 101, longest).expect("longest");
    assert!(rig.engine.handle.usage().queued_bytes.used >= before + 256 + 4096);
    rig.settle();
    assert_eq!(rig.engine.handle.usage().queued_bytes.used, 0);
}

/// Notes what the engine asks it to prepare. Its work only ends when it is told to.
struct Ahead(Journal);

impl Ahead {
    fn work(&self, what: String) -> Option<perigee_vm::Background> {
        let journal = self.0.clone();
        journal.add(format!("ask {what}"));
        Some(Box::new(move |stop| {
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                std::thread::yield_now();
            }
            journal.add(format!("end {what}"));
        }))
    }
}

impl perigee_vm::VmFactory for Ahead {
    fn std_version(&self) -> perigee_types::Version {
        perigee_types::Version::new(0, 1)
    }

    fn create(
        &self,
        _: perigee_vm::VmConfig,
    ) -> Result<Box<dyn perigee_vm::ScriptVm>, perigee_vm::VmFault> {
        unreachable!("nothing mounts")
    }

    fn prepare(&self, _: &std::sync::Arc<perigee_sdk::Scripts>) -> Option<perigee_vm::Background> {
        self.work("runtime".into())
    }

    fn prepare_program(
        &self,
        program: &perigee_types::pack::Program,
    ) -> Option<perigee_vm::Background> {
        self.work(program.bundle.expect("verified").to_string())
    }

    fn trim(&self) {
        self.0.add("trim");
    }
}

#[test]
fn work_ahead_of_time_ends_with_the_engine() {
    let world = World::new(Limits::default());
    let journal = Journal::default();
    let engine = || {
        let builder = world.builder(Some(controls()));
        builder.vm_factory(Ahead(journal.clone())).build().unwrap()
    };

    let running = engine().spawn().expect("a thread");
    let bundle = running.handle.load_bundle(&BTreeMap::new()).expect("good");
    let hash = bundle.hash();
    let asked = ["ask runtime".to_owned(), format!("ask {hash}")];
    assert_eq!(journal.take(), asked, "nobody waits for the work");
    running.handle.stop();
    running.thread.join().expect("no panic");
    let mut ended = journal.take();
    ended.sort();
    let mut expected = [format!("end {hash}"), "end runtime".to_owned()];
    expected.sort();
    assert_eq!(ended, expected);

    // It stopped, or it never had a thread. So nothing starts one.
    running.handle.load_bundle(&BTreeMap::new()).expect("good");
    let mut manual = engine().manual();
    manual.handle.load_bundle(&BTreeMap::new()).expect("good");
    for level in [MemoryPressure::Moderate, MemoryPressure::Critical] {
        manual.handle.memory_pressure(level).expect("running");
        manual.settle();
    }
    let ask = format!("ask {hash}");
    assert_eq!(journal.take(), [ask.clone(), ask, "trim".to_owned()]);
}
