//! The engine's only source of time.

pub trait Clock: Send + Sync {
    /// For budgets, deadlines and timers. Never goes backwards.
    fn monotonic_ms(&self) -> u64;
    /// For timestamps that an app shows or stores. The user can change it at any moment.
    fn wall_ms(&self) -> i64;
}
