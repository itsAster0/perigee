//! Limits refuse before anything is allocated, and every refusal and return is counted.

#![forbid(unsafe_code)]

use perigee_sdk::limits::{Full, Limits, Pool};

#[test]
fn default_limits_are_valid() {
    let limits = Limits::default();
    assert_eq!(limits.validate(), Ok(()));
    assert_eq!(limits.handles_per_context, 64);
    // Two screens and one headless context fill the host exactly.
    let all = limits.ui_contexts * limits.ui_heap_bytes
        + limits.headless_contexts * limits.headless_heap_bytes;
    assert_eq!(all, limits.host_heap_bytes);

    let zero_handles = Limits {
        handles_per_context: 0,
        ..Limits::default()
    };
    let err = zero_handles
        .validate()
        .expect_err("zero handles_per_context");
    assert_eq!(err.name, "handles_per_context");
}

#[test]
fn impossible_limits_are_named() {
    type Change = fn(&mut Limits);
    let cases: [(&str, &str, Change); 13] = [
        ("surface_messages", "is zero", |l| l.surface_messages = 0),
        ("turn_ms", "is too large", |l| l.turn_ms = u64::MAX),
        ("turn_ms", "is too large", |l| {
            l.turn_ms = Limits::MAX_TURN_MS + 1;
            l.turn_elapsed_ms = Limits::MAX_TURN_ELAPSED_MS;
        }),
        ("turn_elapsed_ms", "is zero", |l| l.turn_elapsed_ms = 0),
        ("turn_elapsed_ms", "is too large", |l| {
            l.turn_elapsed_ms = Limits::MAX_TURN_ELAPSED_MS + 1
        }),
        ("turn_elapsed_ms", "is shorter than turn_ms", |l| {
            l.turn_elapsed_ms = l.turn_ms - 1
        }),
        ("first_turn_ms", "is zero", |l| l.first_turn_ms = 0),
        ("first_turn_ms", "is too large", |l| {
            l.first_turn_ms = Limits::MAX_TURN_MS + 1;
            l.first_turn_elapsed_ms = Limits::MAX_TURN_ELAPSED_MS;
        }),
        ("first_turn_elapsed_ms", "is too large", |l| {
            l.first_turn_elapsed_ms = Limits::MAX_TURN_ELAPSED_MS + 1
        }),
        (
            "first_turn_elapsed_ms",
            "is shorter than first_turn_ms",
            |l| l.first_turn_elapsed_ms = l.first_turn_ms - 1,
        ),
        ("wire_bytes", "is too large", |l| l.wire_bytes = usize::MAX),
        ("ui_heap_bytes", "is larger than", |l| {
            l.ui_heap_bytes = l.host_heap_bytes + 1
        }),
        ("workers_per_plugin", "is larger than", |l| {
            l.workers_per_plugin = 5
        }),
    ];
    for (name, why, change) in cases {
        let mut limits = Limits::default();
        change(&mut limits);
        let error = limits.validate().expect_err(name);
        assert_eq!(error.name, name);
        assert!(error.why.contains(why), "{error}");
    }
}

#[test]
fn a_host_can_set_both_turn_limits() {
    let limits = Limits::default();
    assert_eq!((limits.turn_ms, limits.turn_elapsed_ms), (250, 2_000));
    assert_eq!(
        (limits.first_turn_ms, limits.first_turn_elapsed_ms),
        (1_000, 5_000)
    );
    assert_eq!(limits.ui_heap_bytes, 24 * 1024 * 1024);
    assert_eq!(limits.host_heap_bytes, 64 * 1024 * 1024);
    for (turn_ms, turn_elapsed_ms) in [
        (1, 1),
        (500, 5_000),
        (Limits::MAX_TURN_MS, Limits::MAX_TURN_ELAPSED_MS),
    ] {
        let limits = Limits {
            turn_ms,
            turn_elapsed_ms,
            ..Limits::default()
        };
        assert_eq!(limits.validate(), Ok(()));
    }
}

#[test]
fn pools_fill_exactly_and_refuse_one_more() {
    let pool = Pool::new(10);
    let most = pool.reserve(7).expect("room for 7");
    assert_eq!(pool.reserve(4).err(), Some(Full));
    let rest = pool.reserve(3).expect("room for 3");
    assert_eq!((pool.used(), pool.peak(), pool.refused()), (10, 10, 1));
    drop(most);
    assert_eq!(pool.used(), 3);
    assert!(pool.reserve(7).is_ok());
    drop(rest);
    assert_eq!((pool.used(), pool.peak()), (0, 10));
}

#[test]
fn sums_cannot_overflow() {
    let pool = Pool::new(usize::MAX);
    let _one = pool.reserve(1).expect("room");
    assert_eq!(pool.reserve(usize::MAX).err(), Some(Full));
    assert_eq!(pool.used(), 1);
}

#[test]
fn parts_share_the_whole() {
    let host = Pool::new(10);
    let (one, two) = (host.split(8), host.split(8));
    let first = one.reserve(8).expect("its own limit");
    // It fits the part but not the whole, so neither keeps anything.
    assert_eq!(two.reserve(3).err(), Some(Full));
    assert_eq!((two.used(), host.used()), (0, 8));
    drop(first);
    let _second = two.reserve(8).expect("the whole is free again");
    assert_eq!((one.used(), host.used()), (0, 8));
}

#[test]
fn threads_never_exceed_the_limit() {
    let pool = Pool::new(100);
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                for amount in (1..40).cycle().take(2_000) {
                    if let Ok(reservation) = pool.reserve(amount) {
                        assert!(pool.used() <= pool.limit());
                        assert_eq!(reservation.amount(), amount);
                    }
                }
            });
        }
    });
    assert_eq!(pool.used(), 0);
    assert!(pool.peak() <= 100);
}

#[test]
fn plugin_allowances_fit_the_shared_host_and_resize_rolls_back() {
    use perigee_sdk::limits::PluginLimits;
    let mut limits = Limits::default();
    let settings = PluginLimits::default();
    assert_eq!(settings, limits.plugin_limits("@test/default"));
    for invalid in [
        PluginLimits {
            slots: limits.workers + 1,
            ..settings
        },
        PluginLimits {
            pending_bytes: limits.pending_bytes + 1,
            ..settings
        },
        PluginLimits {
            subscriptions: limits.subscriptions + 1,
            ..settings
        },
        PluginLimits {
            pending_bytes: 0,
            ..settings
        },
    ] {
        limits.plugins.insert("@test/small".into(), invalid);
        assert!(limits.validate().is_err());
    }
    let host = Pool::new(10);
    let plugin = host.split(9);
    let _other = host.reserve(5).unwrap();
    let mut held = plugin.reserve(3).unwrap();
    assert_eq!(held.resize(6), Err(Full));
    assert_eq!((held.amount(), plugin.used(), host.used()), (3, 3, 8));
    held.resize(5).unwrap();
    held.resize(1).unwrap();
    assert_eq!((plugin.used(), host.used()), (1, 6));
}

#[test]
fn memory_that_already_exists_is_charged_past_the_ceiling() {
    let host = Pool::new(10);
    let part = host.split(5);
    let held = part.charge(8);
    assert_eq!((held.amount(), part.used(), host.used()), (8, 8, 8));
    assert!(
        part.reserve(0).is_err(),
        "nothing fits until it is released"
    );
    let more = part.charge(4);
    assert_eq!((part.used(), host.used()), (12, 12));
    drop((held, more));
    assert_eq!((part.used(), host.used()), (0, 0));
}
