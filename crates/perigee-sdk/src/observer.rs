//! Public contracts for diagnostic and lifecycle observers.
//!
//! Observers receive only safe IDs, fault codes and span timings — never private user values.

use perigee_types::{
    ContextGen, Fault, GrantEpoch, MemoryPressure, MountGen, SessionGen, SurfaceId,
};

/// Safe lifecycle transitions emitted by the engine. Contains no dynamic strings or private data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleEvent {
    MountStarted {
        surface: SurfaceId,
        mount: MountGen,
        context: ContextGen,
    },
    FirstFrameApplied {
        surface: SurfaceId,
        mount: MountGen,
    },
    MountHealthy {
        surface: SurfaceId,
        mount: MountGen,
    },
    MountFailed {
        surface: SurfaceId,
        mount: MountGen,
        fault: Fault,
    },
    HeadlessStarted {
        context: ContextGen,
    },
    HeadlessCompleted {
        context: ContextGen,
    },
    HeadlessFailed {
        context: ContextGen,
        fault: Fault,
    },
    Disposed {
        surface: SurfaceId,
        mount: MountGen,
        context: ContextGen,
    },
    SessionChanged {
        session: SessionGen,
    },
    GrantRevoked {
        context: ContextGen,
        epoch: GrantEpoch,
    },
    SessionRetired {
        session: SessionGen,
    },
    MemoryPressure {
        level: MemoryPressure,
    },
}

/// Plugin-registered telemetry or diagnostic observer.
///
/// Observers must not block the engine thread; implementations should bound internal work and
/// handle errors locally.
pub trait Observer: Send + Sync {
    /// Qualified, unique observer identifier (e.g. `@acme/telemetry`).
    fn id(&self) -> &str;

    fn on_fault(&self, _fault: Fault) {}
    fn on_lifecycle(&self, _event: LifecycleEvent) {}
    fn on_trace(&self, _span: &str, _duration_us: u64) {}
}
