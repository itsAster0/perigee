//! Limits refuse before anything is allocated, and every refusal and return is counted.

#![forbid(unsafe_code)]

use perigee_sdk::limits::{Full, Limits, Pool};

#[test]
fn default_limits_are_valid() {
    let limits = Limits::default();
    assert_eq!(limits.validate(), Ok(()));
    // Two screens and one headless context fill the host exactly.
    let all = limits.ui_contexts * limits.ui_heap_bytes
        + limits.headless_contexts * limits.headless_heap_bytes;
    assert_eq!(all, limits.host_heap_bytes);
}

#[test]
fn impossible_limits_are_named() {
    type Change = fn(&mut Limits);
    let cases: [(&str, &str, Change); 5] = [
        ("surface_messages", "is zero", |l| l.surface_messages = 0),
        ("turn_ms", "is too large", |l| l.turn_ms = u64::MAX),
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
