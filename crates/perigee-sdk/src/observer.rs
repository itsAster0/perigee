//! Public contracts for diagnostic and lifecycle observers.
//!
//! Observers receive only safe IDs, fault codes, names from the code and timings — never private
//! user values.

use std::sync::Arc;
use std::time::Duration;

use perigee_types::error::FaultCode;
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

/// What an observer wants measured. The engine measures nothing that nobody asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Interests {
    /// Builds, events, effects, tasks, subscriptions, module calls and `ui.span`.
    pub spans: bool,
    /// The CPU time of spans as well. Reading it is a call into the system, twice for a span.
    pub cpu: bool,
    /// How often to note the running Lua functions, while Lua runs. Of several observers, the
    /// shortest interval counts for all.
    pub samples: Option<Duration>,
}

impl Interests {
    pub const NONE: Self = Self {
        spans: false,
        cpu: false,
        samples: None,
    };

    /// Shorter ones would measure the measuring.
    pub const MIN_SAMPLE_INTERVAL: Duration = Duration::from_millis(1);

    /// Everything that either of the two wants.
    #[must_use]
    pub fn or(self, other: Self) -> Self {
        Self {
            spans: self.spans || other.spans,
            cpu: self.cpu || other.cpu,
            samples: match (self.samples, other.samples) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            },
        }
    }
}

/// The pack and the context that something was measured in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Origin {
    pub pack: Arc<str>,
    pub context: ContextGen,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SpanKind {
    /// Building part of the tree: the mount, a branch such as what `ui.Show` renders, or a row. A
    /// page of a navigation stack is named `nav.` and its route.
    Build,
    /// An event handler.
    Event,
    Effect,
    /// What a spawned task did up to its next `ui.await` or its end.
    Task,
    /// A callback of a subscription.
    Subscription,
    /// A turn that was stopped before any of the others began, named after its reason, such as
    /// `data` or `env`, and the function that ran.
    Turn,
    /// One call of a module operation.
    Module,
    /// `ui.span` in a script.
    Custom,
}

impl SpanKind {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Build => "build",
            Self::Event => "event",
            Self::Effect => "effect",
            Self::Task => "task",
            Self::Subscription => "subscription",
            Self::Turn => "turn",
            Self::Module => "module",
            Self::Custom => "custom",
        }
    }

    pub fn named(name: &str) -> Option<Self> {
        [
            Self::Build,
            Self::Event,
            Self::Effect,
            Self::Task,
            Self::Subscription,
            Self::Turn,
            Self::Module,
            Self::Custom,
        ]
        .into_iter()
        .find(|kind| kind.name() == name)
    }
}

/// One finished piece of work. Spans nest, so their times can't be added up across kinds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub origin: Origin,
    pub kind: SpanKind,
    /// `main.luau:12 load` for a function, `@acme/marks.fetch` for a module operation, or the name
    /// that `ui.span` was given. It comes from the code, never from data.
    pub name: Arc<str>,
    /// On the engine's monotonic clock.
    pub started_us: u64,
    /// Time spent running, on the engine thread or on a worker.
    pub run_us: u64,
    /// The CPU time in `run_us`, which is what the limits of a turn count. The rest went to a disk,
    /// a network, a lock or other threads. Absent if no observer asked. A job that still ran when
    /// nobody waited any more is left out.
    pub cpu_us: Option<u64>,
    /// Time spent waiting: for a worker, a deferred reply, a turn to deliver it, or in `ui.await`.
    pub wait_us: u64,
    /// Why it failed.
    pub fault: Option<FaultCode>,
}

/// A Lua function, by where it was written.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Frame {
    /// A file of the pack, or a script of the engine or a plugin, such as `@perigee/nav`.
    pub source: Arc<str>,
    /// Absent for anonymous functions.
    pub function: Option<Arc<str>>,
    /// Where the function starts. 0 is the top level of the file.
    pub line: u32,
}

/// What ran at some of the sampling points of a turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stack {
    /// Indexes into [`Samples::frames`] with the line that ran, innermost first. A deep stack
    /// lacks its outermost functions.
    pub frames: Vec<(u32, u32)>,
    /// At how many sampling points this was found.
    pub count: u32,
}

/// The sampling points of one turn.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Samples {
    pub interval_us: u64,
    pub frames: Vec<Frame>,
    pub stacks: Vec<Stack>,
    /// Sampling points without a stack: the turn ended first, or it had too many different ones.
    pub unknown: u32,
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
    /// A stage of a turn: `perigee.vm`, `perigee.layout`, `perigee.encode` or `perigee.deliver`,
    /// with the CPU time in it.
    fn on_trace(&self, _span: &str, _duration_us: u64, _cpu_us: u64) {}

    /// Asked on the engine thread before every turn, so it can change at any time and must return
    /// at once.
    fn interests(&self) -> Interests {
        Interests::NONE
    }
    /// Only for an observer that wants spans.
    fn on_span(&self, _span: &Span) {}
    /// Only for an observer that wants samples.
    fn on_samples(&self, _origin: &Origin, _samples: &Samples) {}
}
