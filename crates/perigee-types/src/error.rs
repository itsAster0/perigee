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
    /// Waited too long in a queue and never ran.
    Dropped,
    Deadline,
    Unavailable,
    /// This platform can't do it, so trying again won't help.
    Unsupported,
    Internal,
}

impl FaultCode {
    const ALL: [Self; 14] = [
        Self::Script,
        Self::InvalidProp,
        Self::InvalidChild,
        Self::DuplicateKey,
        Self::Limit,
        Self::Denied,
        Self::InvalidArgument,
        Self::StaleHandle,
        Self::Cancelled,
        Self::Dropped,
        Self::Deadline,
        Self::Unavailable,
        Self::Unsupported,
        Self::Internal,
    ];

    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|code| code.name() == name)
    }

    /// The stable name that scripts see.
    pub const fn name(self) -> &'static str {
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
            Self::Dropped => "dropped",
            Self::Deadline => "deadline",
            Self::Unavailable => "unavailable",
            Self::Unsupported => "unsupported",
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
    pub const fn name(self) -> &'static str {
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

    /// A new incident whose diagnostic carries only static structural text and never dynamic data.
    pub fn new_redacted(
        code: FaultCode,
        phase: Phase,
        static_detail: &'static str,
    ) -> (Self, Diagnostic) {
        Self::new(code, phase, static_detail)
    }

    /// Converts a [`ModuleFault`] into a safe [`Fault`] and [`Diagnostic`] pair.
    pub fn from_module(fault: ModuleFault, phase: Phase) -> (Self, Diagnostic) {
        Self::new_redacted(fault.code, phase, fault.detail)
    }

    /// Safe user- and log-facing summary derived strictly from code, phase and incident ID.
    pub fn safe_message(&self) -> String {
        self.to_string()
    }

    /// Stable code name safe for fallbacks and metrics.
    pub const fn safe_summary(&self) -> &'static str {
        self.code.name()
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (code, phase) = (self.code.name(), self.phase.name());
        write!(f, "{code} in {phase} ({:016x})", self.incident)
    }
}

impl std::error::Error for Fault {}

/// A module failure carrying only a stable [`FaultCode`] and static structural metadata.
///
/// Accepting `&'static str` prevents arbitrary dynamic arguments or private user values from
/// entering module errors, diagnostics, fallback text or logs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ModuleFault {
    pub code: FaultCode,
    pub detail: &'static str,
}

impl ModuleFault {
    pub const fn new(code: FaultCode, detail: &'static str) -> Self {
        Self { code, detail }
    }

    pub const fn denied(detail: &'static str) -> Self {
        Self::new(FaultCode::Denied, detail)
    }

    pub const fn invalid_argument(detail: &'static str) -> Self {
        Self::new(FaultCode::InvalidArgument, detail)
    }

    pub const fn stale_handle(detail: &'static str) -> Self {
        Self::new(FaultCode::StaleHandle, detail)
    }

    pub const fn cancelled(detail: &'static str) -> Self {
        Self::new(FaultCode::Cancelled, detail)
    }

    pub const fn deadline(detail: &'static str) -> Self {
        Self::new(FaultCode::Deadline, detail)
    }

    pub const fn limit(detail: &'static str) -> Self {
        Self::new(FaultCode::Limit, detail)
    }

    pub const fn unavailable(detail: &'static str) -> Self {
        Self::new(FaultCode::Unavailable, detail)
    }

    /// This platform or OS version never offers it, so asking again is pointless.
    pub const fn unsupported(detail: &'static str) -> Self {
        Self::new(FaultCode::Unsupported, detail)
    }

    pub const fn internal(detail: &'static str) -> Self {
        Self::new(FaultCode::Internal, detail)
    }

    /// Converts this module fault into a safe [`Fault`] and [`Diagnostic`] pair.
    pub fn into_fault(self, phase: Phase) -> (Fault, Diagnostic) {
        Fault::from_module(self, phase)
    }
}

impl fmt::Display for ModuleFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.detail.is_empty() {
            f.write_str(self.code.name())
        } else {
            write!(f, "{}: {}", self.code.name(), self.detail)
        }
    }
}

impl std::error::Error for ModuleFault {}

/// Safe structural replacement text for diagnostics whose raw source may hold private values.
pub fn redact_text(code: FaultCode, phase: Phase) -> String {
    format!("{} in {} [redacted]", code.name(), phase.name())
}

/// Static message for caught panics so panic payloads never leak private data.
pub const fn safe_panic_message(phase: Phase) -> &'static str {
    match phase {
        Phase::Setup => "panic in setup",
        Phase::Getter => "panic in getter",
        Phase::Effect => "panic in effect",
        Phase::Event => "panic in event",
        Phase::Task => "panic in task",
        Phase::Subscription => "panic in subscription",
        Phase::Layout => "panic in layout",
        Phase::Renderer => "panic in renderer",
    }
}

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

    /// Builds a diagnostic from static structural text only.
    pub fn from_static(incident: u64, detail: &'static str) -> Self {
        Self::new(incident, detail)
    }

    /// Builds a redacted diagnostic that omits any dynamic source text.
    pub fn redacted(incident: u64, code: FaultCode, phase: Phase) -> Self {
        Self::new(incident, &redact_text(code, phase))
    }

    /// Returns a redacted copy of this diagnostic with all dynamic content stripped.
    pub fn redact(&self, code: FaultCode, phase: Phase) -> Self {
        Self::redacted(self.incident, code, phase)
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}
