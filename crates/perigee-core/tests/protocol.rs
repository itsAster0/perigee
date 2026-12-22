//! What the engine and one renderer owe each other.

#![forbid(unsafe_code)]

mod common;

use common::*;
use perigee_builtins::components::button;
use perigee_core::*;
use perigee_sdk::limits::Limits;
use perigee_types::env::AppState;
use perigee_types::wire::*;
use perigee_types::{Env, EnvRev, Rev};

#[test]
fn a_lost_ack_is_made_up_for() {
    let mut rig = Rig::new();
    let mut client = rig.show(1);
    for expected in ["1", "2"] {
        client.press();
        rig.settle();
        for message in client.take() {
            client.apply(message);
        }
        assert_eq!(client.label(), expected);
    }
    assert!(
        rig.engine.handle.usage().wire_bytes.used > 0,
        "both acks are lost"
    );
    // A press names the frame it happened on, which says as much.
    client.press();
    rig.settle();
    assert_eq!(client.publish(), 1);
    rig.settle();
    assert_eq!(client.label(), "3");
    assert_eq!(rig.world.journal.count("press"), 3);
    assert_eq!(rig.engine.handle.usage().wire_bytes.used, 0);
}

#[test]
fn a_gap_brings_one_snapshot() {
    let mut rig = Rig::new();
    let mut client = rig.show(1);
    rig.tell(client.mount, "set:lost");
    assert_eq!(client.take().len(), 1);
    rig.tell(client.mount, "set:after the gap");
    assert_eq!(client.take().len(), 1, "it can't be applied");
    for _ in 0..5 {
        client.control(ControlKind::Resync).expect("current");
    }
    rig.settle();
    client
        .control(ControlKind::Resync)
        .expect("asked before it arrived");
    rig.settle();
    rig.tell(client.mount, "set:newest");
    let messages = client.take();
    assert_eq!(snapshots(&messages), 1);
    assert_eq!(messages.len(), 2);
    messages
        .into_iter()
        .for_each(|message| client.apply(message));
    client.ack(client.rev).expect("current");
    assert_eq!(client.label(), "newest");
    assert_eq!(rig.settle(), Next::Idle, "the repair is over");
    assert_eq!(rig.engine.handle.usage().wire_bytes.used, 0);
}

#[test]
fn a_failed_repair_ends_the_mount_once() {
    for refuse in [true, false] {
        let mut rig = Rig::new();
        let mut client = rig.show(1);
        rig.events(client.mount);
        client.control(ControlKind::Resync).expect("current");
        let Next::Until(deadline) = rig.settle() else {
            panic!("a repair has a deadline")
        };
        assert_eq!(deadline, Limits::default().repair_ms);
        assert_eq!(snapshots(&client.take()), 1);
        if refuse {
            // It arrived and didn't help.
            client.rev = Rev(client.rev.0 + 1);
            client.control(ControlKind::Resync).expect("current");
            client.control(ControlKind::Resync).expect("current");
            rig.settle();
            assert_eq!(rig.events(client.mount), ["failed Renderer Unavailable"]);
        } else {
            rig.world.clock.move_wall(-86_400_000);
            rig.world.clock.advance(deadline - 1);
            assert_eq!(rig.settle(), Next::Until(deadline));
            rig.world.clock.advance(1);
            assert_eq!(rig.settle(), Next::Idle);
            assert_eq!(rig.events(client.mount), ["failed Renderer Deadline"]);
        }
        assert!(client.take().is_empty(), "no second repair");
        assert_eq!(client.ack(client.rev), Err(Refused::NoMount));
    }
}

#[test]
fn rotation_continues_the_same_repair() {
    let mut rig = Rig::new();
    let mut client = rig.show(1);
    rig.events(client.mount);
    client.control(ControlKind::Resync).expect("current");
    rig.settle();
    client.attach(env());
    rig.settle();
    assert_eq!(client.publish(), 1);
    client.control(ControlKind::Resync).expect("current");
    rig.settle();
    assert_eq!(rig.events(client.mount), ["failed Renderer Unavailable"]);
}

#[test]
fn repairs_run_out_and_come_back() {
    let mut rig = Rig::new();
    let mut client = rig.show(1);
    rig.events(client.mount);
    let repair = |rig: &mut Rig, client: &mut Client| {
        client.control(ControlKind::Resync).expect("current");
        rig.settle();
        client.publish();
        rig.tell(client.mount, "set:a");
        client.publish();
        rig.tell(client.mount, "set:b");
        client.publish();
        rig.settle();
    };
    for _ in 0..3 {
        repair(&mut rig, &mut client);
    }
    assert!(rig.events(client.mount).is_empty());
    rig.world.clock.advance(60_000);
    for _ in 0..3 {
        repair(&mut rig, &mut client);
    }
    assert!(rig.events(client.mount).is_empty(), "a minute later");
    client.control(ControlKind::Resync).expect("current");
    rig.settle();
    assert_eq!(rig.events(client.mount), ["failed Renderer Unavailable"]);
}

#[test]
fn duplicate_and_reordered_events_rejected() {
    let mut rig = Rig::new();
    let mut client = rig.show(1);
    let (first, second) = (client.event(button::NAME), client.event(button::NAME));
    client.send(second.clone()).expect("room");
    client.send(second).expect("room");
    client.send(first).expect("room");
    rig.settle();
    assert_eq!(rig.world.journal.count("press"), 1);
}

#[test]
fn two_equal_presses_run_two_handlers() {
    let mut rig = Rig::new();
    let mut client = rig.show(1);
    client.press();
    client.press();
    rig.settle();
    assert_eq!(rig.world.journal.count("press"), 2);
}

#[test]
fn stale_mount_gen_event_dropped() {
    let mut rig = Rig::new();
    let mut old = rig.show(1);
    let new = rig.show(1);
    assert_eq!(old.mount.surface, new.mount.surface);
    let press = old.event(button::NAME);
    assert_eq!(old.send(press), Err(Refused::NoMount));
    rig.settle();
    assert_eq!(rig.world.journal.count("press"), 0);
}

#[test]
fn malformed_events_are_dropped() {
    let mut rig = Rig::new();
    let mut client = rig.show(1);
    let good = client.event(PAD);
    let bad = [
        Event {
            payload: PropSetOf::default(),
            ..good.clone()
        },
        Event {
            observed_rev: Rev(99),
            ..good.clone()
        },
        Event {
            name: perigee_types::EventId(9),
            ..good.clone()
        },
        Event {
            node: perigee_types::NodeId(999),
            ..good.clone()
        },
    ];
    for event in bad {
        client.send(event).expect("room");
    }
    rig.settle();
    assert!(rig.world.journal.take().is_empty());
    client.send(good).expect("room");
    rig.settle();
    assert_eq!(rig.world.journal.take(), ["tap Number(5.0)"]);
}

type PropSetOf = perigee_types::schema::PropSet;

#[test]
fn reattach_same_mount_starts_with_snapshot() {
    let mut rig = Rig::new();
    let mut client = rig.show(1);
    client.press();
    rig.settle();
    rig.events(client.mount);
    let late = client.event(button::NAME);
    let before = client.target;
    client.attach(env());

    // Nothing from the one before counts now, wherever it was.
    let late_env = EnvUpdate {
        target: before,
        env_rev: EnvRev(50),
        env: Env {
            viewport_px: (10, 10),
            ..env()
        },
    };
    let control = |kind| {
        ToEngine::Control(Control {
            target: before,
            kind,
            seen: Rev(1),
        })
    };
    for message in [
        ToEngine::Event(late),
        ToEngine::Ack(Ack {
            target: before,
            rev: Rev(1),
        }),
        ToEngine::Env(late_env),
        control(ControlKind::Resync),
        control(ControlKind::ConfirmHealthy),
        control(ControlKind::Detach),
        control(ControlKind::Attach),
    ] {
        assert_eq!(rig.engine.handle.send(message), Err(Refused::Retired));
    }
    rig.settle();
    let messages = client.take();
    assert_eq!((messages.len(), snapshots(&messages)), (1, 1));
    messages
        .into_iter()
        .for_each(|message| client.apply(message));
    assert_eq!(client.label(), "1", "the same mount");
    assert_eq!(client.find("@perigee/view").rect.w, 400);
    client.press();
    rig.settle();
    assert_eq!(client.publish(), 1);
    assert_eq!(client.label(), "2", "its numbering starts again");
    assert!(rig.events(client.mount).is_empty(), "no second first frame");
}

#[test]
fn a_detached_mount_keeps_working() {
    let mut rig = Rig::new();
    let mut client = rig.show(1);
    client.control(ControlKind::Detach).expect("current");
    rig.tell(client.mount, "set:meanwhile");
    assert_eq!(rig.world.sink.waiting(), 0);
    client.attach(env());
    rig.settle();
    client.publish();
    assert_eq!(client.label(), "meanwhile");
}

#[test]
fn env_revision_supersedes_stale_geometry() {
    let mut rig = Rig::new();
    let mut client = rig.show(1);
    for width in [300, 200, 100] {
        client.set_env(Env {
            viewport_px: (width, 800),
            ..env()
        });
    }
    rig.settle();
    assert_eq!(client.publish(), 1, "only the newest");
    assert_eq!(client.shown_env, client.env_rev);
    assert_eq!(client.find("@perigee/view").rect.w, 100);
    let rev = client.env_rev;
    client.env_rev = EnvRev(0);
    client.set_env(env());
    rig.settle();
    assert_eq!(client.publish(), 0, "an older one");
    client.env_rev = rev;
}

#[test]
fn host_palette_only_commits_empty_ops() {
    let mut rig = Rig::new();
    let mut client = rig.show(1);
    let tap = client.event(PAD);
    rig.world.text.take();
    client.set_env(Env {
        theme_rev: 1,
        ..env()
    });
    rig.settle();
    let messages = client.take();
    let [ToRenderer::Batch(batch)] = &messages[..] else {
        panic!("one batch: {messages:?}")
    };
    assert!(batch.ops.is_empty());
    assert_eq!(batch.env_rev, client.env_rev);
    assert!(rig.world.text.take().is_empty());
    messages
        .into_iter()
        .for_each(|message| client.apply(message));
    client.ack(client.rev).expect("current");
    client.send(tap).expect("room");
    rig.settle();
    assert_eq!(
        rig.world.journal.count("tap Number(5.0)"),
        1,
        "nothing moved"
    );
    assert_eq!(rig.engine.handle.usage().wire_bytes.used, 0);
}

#[test]
fn app_state_and_clock_reach_the_script_without_layout() {
    let mut rig = Rig::new();
    let mut client = rig.show(1);
    let changes = [
        Env {
            app_state: AppState::Background,
            ..env()
        },
        Env {
            app_state: AppState::Active,
            is_24_hour: true,
            ..env()
        },
    ];
    for changed in changes {
        rig.world.text.take();
        rig.world.journal.take();
        client.set_env(changed);
        rig.settle();
        let messages = client.take();
        let [ToRenderer::Batch(batch)] = &messages[..] else {
            panic!("one batch: {messages:?}")
        };
        assert!(batch.ops.is_empty(), "nothing moved: {:?}", batch.ops);
        assert_eq!(batch.env_rev, client.env_rev);
        assert!(rig.world.text.take().is_empty(), "nothing was measured");
        assert_eq!(rig.world.journal.count("env"), 1);
        messages
            .into_iter()
            .for_each(|message| client.apply(message));
        client.ack(client.rev).expect("current");
        rig.settle();
    }
}

#[test]
fn a_palette_races_a_font() {
    let mut rig = Rig::new();
    let mut client = rig.show(1);
    let before = client.find("@perigee/text").rect;
    client.set_env(Env {
        theme_rev: 1,
        ..env()
    });
    rig.settle();
    client.set_env(Env {
        theme_rev: 1,
        font_rev: 1,
        ..env()
    });
    rig.settle();
    client.take();
    client.control(ControlKind::Resync).expect("both got lost");
    client.set_env(Env {
        theme_rev: 2,
        font_rev: 2,
        ..env()
    });
    rig.settle();
    client.attach(Env {
        theme_rev: 3,
        font_scale: 2.0,
        ..env()
    });
    rig.settle();
    let messages = client.take();
    assert_eq!((messages.len(), snapshots(&messages)), (1, 1));
    messages
        .into_iter()
        .for_each(|message| client.apply(message));
    assert_eq!(client.shown_env, client.env_rev);
    let after = client.find("@perigee/text").rect;
    assert_ne!(before, after, "the larger font");
}

#[test]
fn only_presses_on_the_current_handler_count() {
    let mut rig = Rig::new();
    let mut client = rig.show(1);
    let old = client.event(button::NAME);
    rig.tell(client.mount, "above");
    client.send(old).expect("room");
    rig.settle();
    assert_eq!(rig.world.journal.count("press"), 1, "it only moved");

    client.publish();
    let old = client.event(button::NAME);
    rig.tell(client.mount, "rebind");
    client.send(old).expect("room");
    rig.settle();
    assert_eq!(rig.world.journal.count("press"), 1, "another handler");
    client.publish();
    client.press();
    rig.settle();
    assert_eq!(rig.world.journal.count("press"), 2);
}

#[test]
fn a_point_belongs_to_its_layout() {
    let mut rig = Rig::new();
    let mut client = rig.show(1);
    let taps = |rig: &Rig| rig.world.journal.count("tap Number(5.0)");
    let old = client.event(PAD);
    rig.tell(client.mount, "above");
    client.send(old).expect("room");
    rig.settle();
    assert_eq!(taps(&rig), 0);

    client.publish();
    let seen = client.event(PAD);
    client.control(ControlKind::Resync).expect("current");
    rig.settle();
    client.send(seen).expect("room");
    rig.settle();
    assert_eq!(taps(&rig), 1, "a repair alone moves nothing");

    client.publish();
    rig.tell(client.mount, "set:progress");
    client.publish();
    let old = client.event(PAD);
    rig.tell(client.mount, "above");
    client.take();
    client.control(ControlKind::Resync).expect("current");
    rig.tell(client.mount, "set:x");
    client.send(old).expect("room");
    rig.settle();
    assert_eq!(taps(&rig), 1, "it moved before the repair");
}

#[test]
fn health_needs_a_frame_and_the_host() {
    let mut rig = Rig::new();
    let mount = rig.engine.handle.mount(rig.request(1)).expect("room");
    let mut client = Client::new(&rig, mount);
    client.attach(env());
    client
        .control(ControlKind::ConfirmHealthy)
        .expect("current");
    rig.settle();
    assert_eq!(rig.events(mount), ["started"], "nothing is on screen");
    client.publish();
    rig.settle();
    assert_eq!(
        rig.events(mount),
        ["firstframeapplied"],
        "nobody has looked"
    );

    let old = client.target;
    client.attach(env());
    let confirm = |target| {
        ToEngine::Control(Control {
            target,
            kind: ControlKind::ConfirmHealthy,
            seen: Rev(1),
        })
    };
    assert_eq!(client.handle.send(confirm(old)), Err(Refused::Retired));
    client.handle.send(confirm(client.target)).expect("current");
    rig.settle();
    assert!(rig.events(mount).is_empty(), "this one shows nothing yet");
    client.publish();
    for _ in 0..2 {
        client
            .control(ControlKind::ConfirmHealthy)
            .expect("current");
        rig.settle();
    }
    assert_eq!(rig.events(mount), ["healthy"], "once");
}

#[test]
fn blocked_sink_bounded_memory() {
    let limits = Limits {
        wire_bytes: 64 << 10,
        ..Limits::default()
    };
    let mut rig = Rig::with(limits.clone());
    let mut client = rig.show(1);
    let mut peak = 0;
    for _ in 0..10_000 {
        rig.tell(client.mount, "churn:3");
        peak = peak.max(rig.world.sink.waiting_bytes());
    }
    assert!(peak <= limits.wire_bytes);
    assert_eq!(rig.world.sink.waiting(), limits.batches_in_flight);
    client.publish();
    rig.settle();
    let messages = client.take();
    assert_eq!((messages.len(), snapshots(&messages)), (1, 1));
    messages
        .into_iter()
        .for_each(|message| client.apply(message));
    assert_eq!(client.mirror.records().len(), 7);
    let wire = rig.engine.handle.usage().wire_bytes;
    assert!(wire.peak <= wire.limit);
}

#[test]
fn rotation_during_a_stall_gives_everything_back() {
    let mut rig = Rig::new();
    let mut client = rig.show(1);
    client.control(ControlKind::Resync).expect("current");
    for _ in 0..5 {
        rig.tell(client.mount, "churn:50");
    }
    assert_eq!(rig.world.sink.waiting(), 2);
    for _ in 0..100 {
        client.attach(env());
        client.press_blind();
        rig.settle();
        assert_eq!(client.take().len(), 1, "one snapshot for each renderer");
    }
    let handle = rig.engine.handle.clone();
    handle.dispose(client.mount).expect("always room");
    rig.settle();
    let usage = handle.usage();
    assert_eq!((usage.queued_bytes.used, usage.wire_bytes.used), (0, 0));
}

#[test]
fn a_waiting_mount_gets_room_from_another() {
    let mut probe = Rig::new();
    let client = probe.show(1);
    probe.tell(client.mount, "rows:60");
    let one = probe.engine.handle.usage().wire_bytes.used;
    let mut rig = Rig::with(Limits {
        wire_bytes: one * 3 / 2,
        ..Limits::default()
    });
    let mut first = rig.show(1);
    let mut second = rig.show(2);
    rig.tell(first.mount, "rows:60");
    rig.tell(second.mount, "rows:60");
    assert_eq!(rig.world.sink.waiting(), 1, "only one fits");
    for _ in 0..2 {
        first.publish();
        second.publish();
        rig.settle();
    }
    assert_eq!(first.mirror.records().len(), 64);
    assert_eq!(second.mirror.records().len(), 64);
}

#[test]
fn a_screen_over_the_buffer_fails() {
    let mut rig = Rig::with(Limits {
        wire_bytes: 4 << 10,
        ..Limits::default()
    });
    let client = rig.show(1);
    rig.events(client.mount);
    rig.tell(client.mount, "rows:500");
    assert_eq!(rig.events(client.mount), ["failed Renderer Limit"]);
}

#[test]
fn protocol_version_mismatch_fails_loudly() {
    let mut rig = Rig::new();
    let client = rig.show(1);
    let target = client.target;
    let mut bytes = ToEngine::Ack(Ack {
        target,
        rev: Rev(1),
    })
    .encode();
    assert_eq!(rig.engine.handle.receive(&bytes), Ok(()));
    let next = PROTOCOL_VERSION + 1;
    bytes[..2].copy_from_slice(&next.to_le_bytes());
    let refused = rig.engine.handle.receive(&bytes);
    let expected = WireError::Protocol {
        expected: PROTOCOL_VERSION,
        found: next,
    };
    assert_eq!(refused, Err(Refused::Wire(expected)));
    let huge = vec![0; Limits::default().surface_bytes + 1];
    assert_eq!(rig.engine.handle.receive(&huge), Err(Refused::Full));
}

#[test]
fn a_lost_snapshot_is_noticed() {
    let mut rig = Rig::new();
    let mut client = rig.show(1);
    rig.events(client.mount);
    for _ in 0..20 {
        rig.tell(client.mount, "churn:50");
    }
    client.publish();
    rig.settle();
    let messages = client.take();
    assert_eq!(snapshots(&messages), 1, "sent because so much had piled up");
    client.control(ControlKind::Resync).expect("it never came");
    let Next::Until(deadline) = rig.settle() else {
        panic!("it has to arrive some time")
    };
    assert!(client.take().is_empty(), "it may still be on its way");
    rig.world.clock.advance(deadline);
    rig.settle();
    assert_eq!(rig.events(client.mount), ["failed Renderer Deadline"]);
}

#[test]
fn repeated_mounts_release_admission_and_transport_charges() {
    let mut rig = Rig::new();
    for cycle in 0..110 {
        let mut client = rig.show(1);
        client.press();
        rig.settle();
        client.publish();
        assert_eq!(client.label(), "1");
        client.control(ControlKind::Detach).expect("current");
        rig.settle();
        let mut rotated = env();
        rotated.viewport_px = (rotated.viewport_px.1, rotated.viewport_px.0);
        client.attach(rotated);
        rig.settle();
        client.publish();
        assert_eq!(client.label(), "1");
        client.control(ControlKind::Detach).expect("current");
        rig.engine.handle.dispose(client.mount).expect("live");
        rig.settle();
        assert_eq!(
            rig.events(client.mount).last().map(String::as_str),
            Some("disposed")
        );
        let u = rig.engine.handle.usage();
        assert_eq!(
            [
                u.queued_bytes.used,
                u.wire_bytes.used,
                u.heap_bytes.used,
                u.ui_contexts.used,
                rig.world.sink.waiting()
            ],
            [0; 5],
            "cycle {cycle}"
        );
        rig.world.journal.take();
        rig.world.text.take();
    }
}
