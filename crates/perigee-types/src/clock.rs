//! The engine's only source of time.

pub trait Clock: Send + Sync {
    /// For budgets, deadlines and timers. Never goes backwards.
    fn monotonic_ms(&self) -> u64;
    /// CPU time that the calling thread has used, for script budgets. Compare only values read on
    /// one thread. Slower to read than `monotonic_ms`.
    fn thread_cpu_ms(&self) -> u64;
    /// For timestamps that an app shows or stores. The user can change it at any moment.
    fn wall_ms(&self) -> i64;
}
