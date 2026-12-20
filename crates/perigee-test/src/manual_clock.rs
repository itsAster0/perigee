use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};

use perigee_types::Clock;

/// Time that moves only when a test says so.
#[derive(Debug, Default)]
pub struct ManualClock {
    now: AtomicU64,
    cpu: AtomicU64,
    cpu_looks: AtomicU64,
    step: u64,
    wall: AtomicI64,
}

impl ManualClock {
    pub fn new() -> Self {
        Self::default()
    }

    /// Also moves by `step` each time somebody looks, so that work appears to keep the CPU busy.
    pub fn ticking(step: u64) -> Self {
        Self {
            step,
            ..Self::default()
        }
    }

    /// Time passes without using the CPU.
    pub fn advance(&self, ms: u64) {
        self.now.fetch_add(ms, Ordering::Relaxed);
    }

    /// Time passes and all of it is spent on the CPU.
    pub fn work(&self, ms: u64) {
        self.advance(ms);
        self.cpu.fetch_add(ms, Ordering::Relaxed);
    }

    /// How often somebody asked for the CPU time, which is slow on a real device.
    pub fn cpu_looks(&self) -> u64 {
        self.cpu_looks.load(Ordering::Relaxed)
    }

    /// As when the user sets the device's clock.
    pub fn move_wall(&self, ms: i64) {
        self.wall.fetch_add(ms, Ordering::Relaxed);
    }
}

impl Clock for ManualClock {
    fn monotonic_ms(&self) -> u64 {
        self.cpu.fetch_add(self.step, Ordering::Relaxed);
        self.now.fetch_add(self.step, Ordering::Relaxed)
    }

    fn thread_cpu_ms(&self) -> u64 {
        self.cpu_looks.fetch_add(1, Ordering::Relaxed);
        self.cpu.load(Ordering::Relaxed)
    }

    /// Starts on 1 January 2026.
    fn wall_ms(&self) -> i64 {
        let now = self.now.load(Ordering::Relaxed).cast_signed();
        1_767_225_600_000 + now + self.wall.load(Ordering::Relaxed)
    }
}
