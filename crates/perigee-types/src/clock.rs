//! The engine's only source of time, plus a process-wide host UTC offset registry so plugins
//! such as `@perigee/util` work out of the box on platforms without `/etc/localtime` (Android/iOS).

use std::sync::atomic::{AtomicI32, Ordering};

/// Standard `HostConfig` / `PerigeeHostConfig` entry key carrying the platform UTC offset in minutes.
pub const HOST_UTC_OFFSET_MINUTES_KEY: &str = "perigee.utc_offset_minutes";

/// Standard `HostConfig` / `PerigeeHostConfig` entry key carrying the platform IANA timezone ID.
pub const HOST_TIMEZONE_ID_KEY: &str = "perigee.timezone_id";

const UNSET_UTC_OFFSET: i32 = i32::MIN;
const MAX_UTC_OFFSET_MINUTES: i32 = 14 * 60;

static HOST_UTC_OFFSET_MINUTES: AtomicI32 = AtomicI32::new(UNSET_UTC_OFFSET);

/// Records the host platform's current UTC offset in minutes (e.g. `+330` for IST, `-300` for EST).
///
/// Called automatically by `PerigeeEngine::start_with_host_config` / `PerigeeHostConfig::apply_host_defaults`
/// and may be refreshed on timezone change broadcasts.
pub fn set_host_utc_offset_minutes(offset_minutes: i32) {
    let clamped = offset_minutes.clamp(-MAX_UTC_OFFSET_MINUTES, MAX_UTC_OFFSET_MINUTES);
    HOST_UTC_OFFSET_MINUTES.store(clamped, Ordering::Relaxed);
}

/// Clears any previously registered host UTC offset (primarily for tests).
pub fn clear_host_utc_offset_minutes() {
    HOST_UTC_OFFSET_MINUTES.store(UNSET_UTC_OFFSET, Ordering::Relaxed);
}

/// Returns the host platform's registered UTC offset in minutes, if set.
pub fn host_utc_offset_minutes() -> Option<i32> {
    let value = HOST_UTC_OFFSET_MINUTES.load(Ordering::Relaxed);
    (value != UNSET_UTC_OFFSET).then_some(value)
}

pub trait Clock: Send + Sync {
    /// For budgets, deadlines and timers. Never goes backwards.
    fn monotonic_ms(&self) -> u64;
    /// The same clock with a finer step, for measurements. Whole milliseconds unless the clock
    /// can do better.
    fn monotonic_us(&self) -> u64 {
        self.monotonic_ms().saturating_mul(1_000)
    }
    /// CPU time that the calling thread has used, for script budgets. Compare only values read on
    /// one thread. Slower to read than `monotonic_ms`.
    fn thread_cpu_ms(&self) -> u64;
    /// The same clock with a finer step, for measurements. Whole milliseconds unless the clock
    /// can do better.
    fn thread_cpu_us(&self) -> u64 {
        self.thread_cpu_ms().saturating_mul(1_000)
    }
    /// For timestamps that an app shows or stores. The user can change it at any moment.
    fn wall_ms(&self) -> i64;
}
