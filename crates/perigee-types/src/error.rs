//! Failures in the form that is safe to show. Details stay in separate diagnostics.

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FaultCode {
    Script,
    InvalidProp,
    InvalidChild,
    DuplicateKey,
    Limit,
    Denied,
    InvalidArgument,
    StaleHandle,
    Cancelled,
    Deadline,
    Unavailable,
    Internal,
}

impl FaultCode {
    const ALL: [Self; 12] = [
        Self::Script,
        Self::InvalidProp,
        Self::InvalidChild,
        Self::DuplicateKey,
        Self::Limit,
        Self::Denied,
        Self::InvalidArgument,
        Self::StaleHandle,
        Self::Cancelled,
        Self::Deadline,
        Self::Unavailable,
        Self::Internal,
    ];

    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|code| code.name() == name)
    }

    /// The stable name that scripts see.
    pub fn name(self) -> &'static str {
        match self {
            Self::Script => "script",
            Self::InvalidProp => "invalid_prop",
            Self::InvalidChild => "invalid_child",
            Self::DuplicateKey => "duplicate_key",
            Self::Limit => "limit",
            Self::Denied => "denied",
            Self::InvalidArgument => "invalid_argument",
            Self::StaleHandle => "stale_handle",
            Self::Cancelled => "cancelled",
            Self::Deadline => "deadline",
            Self::Unavailable => "unavailable",
            Self::Internal => "internal",
        }
    }
}

/// What was running.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Phase {
    Setup,
    Getter,
    Effect,
    Event,
    Task,
    Subscription,
    Layout,
    Renderer,
}

impl Phase {
    const ALL: [Self; 8] = [
        Self::Setup,
        Self::Getter,
        Self::Effect,
        Self::Event,
        Self::Task,
        Self::Subscription,
        Self::Layout,
        Self::Renderer,
    ];

    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|phase| phase.name() == name)
    }

    /// The stable name that scripts see.
    pub fn name(self) -> &'static str {
        match self {
            Self::Setup => "setup",
            Self::Getter => "getter",
            Self::Effect => "effect",
            Self::Event => "event",
            Self::Task => "task",
            Self::Subscription => "subscription",
            Self::Layout => "layout",
            Self::Renderer => "renderer",
        }
    }
}

/// All a fallback screen gets. It holds no message, value or source line, so it can't leak one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fault {
    pub code: FaultCode,
    pub phase: Phase,
    /// Finds the matching [`Diagnostic`]. It carries no meaning of its own.
    pub incident: u64,
}

impl Fault {
    /// A new incident, with the message kept apart.
    pub fn new(code: FaultCode, phase: Phase, message: &str) -> (Self, Diagnostic) {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let incident = NEXT.fetch_add(1, Ordering::Relaxed);
        let fault = Self {
            code,
            phase,
            incident,
        };
        (fault, Diagnostic::new(incident, message))
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (code, phase) = (self.code.name(), self.phase.name());
        write!(f, "{code} in {phase} ({:016x})", self.incident)
    }
}

impl std::error::Error for Fault {}

/// For logs and developer tools. Never reaches a script or a fallback.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub incident: u64,
    message: String,
}

impl Diagnostic {
    pub const MAX_BYTES: usize = 1024;

    pub fn new(incident: u64, message: &str) -> Self {
        let end = message.floor_char_boundary(Self::MAX_BYTES);
        Self {
            incident,
            message: message[..end].to_owned(),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}
