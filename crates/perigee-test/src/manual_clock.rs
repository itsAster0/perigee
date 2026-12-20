use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};

use perigee_types::Clock;

/// Time that moves only when a test says so.
#[derive(Debug, Default)]
pub struct ManualClock {
    now: AtomicU64,
    step: u64,
    wall: AtomicI64,
}

impl ManualClock {
    pub fn new() -> Self {
        Self::default()
    }

    /// Also moves by `step` each time somebody looks, so that work appears to take time.
    pub fn ticking(step: u64) -> Self {
        Self {
            step,
            ..Self::default()
        }
    }

    pub fn advance(&self, ms: u64) {
        self.now.fetch_add(ms, Ordering::Relaxed);
    }

    /// As when the user sets the device's clock.
    pub fn move_wall(&self, ms: i64) {
        self.wall.fetch_add(ms, Ordering::Relaxed);
    }
}

impl Clock for ManualClock {
    fn monotonic_ms(&self) -> u64 {
        self.now.fetch_add(self.step, Ordering::Relaxed)
    }

    /// Starts on 1 January 2026.
    fn wall_ms(&self) -> i64 {
        let now = self.now.load(Ordering::Relaxed).cast_signed();
        1_767_225_600_000 + now + self.wall.load(Ordering::Relaxed)
    }
}
