//! The ports between the engine and a script VM.
//!
//! Nothing here knows the language. A fake VM implements the same traits for tests.

#![forbid(unsafe_code)]

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use perigee_sdk::limits::Reservation;
use perigee_sdk::{Interests, Samples, Scripts, SpanKind};
use perigee_types::error::{Diagnostic, FaultCode, Phase};
use perigee_types::pack::Program;
use perigee_types::schema::{ComponentTable, Platform};
use perigee_types::{
    Clock, ComponentId, Env, EventId, EventSet, Fault, HandleMethods, NodeId, OpId, OwnerId,
    PropId, PropValue, StreamId, StreamMode, TaskId, Value, ValueLimits,
};

/// Crosses to the engine thread, where it creates VMs that never leave it.
pub trait VmFactory: Send + Sync {
    /// The scripts it ships, which packs state a range for.
    fn std_version(&self) -> perigee_types::Version;

    fn create(&self, config: VmConfig) -> Result<Box<dyn ScriptVm>, VmFault>;

    /// What can be done before the first context needs it, whatever the bundle.
    fn prepare(&self, _scripts: &Arc<Scripts>) -> Option<Background> {
        None
    }

    /// Called once a bundle was accepted, before anything mounts it. It may read files, because
    /// hosts load bundles on a worker thread. The rest goes to the background.
    fn prepare_program(&self, _program: &Program) -> Option<Background> {
        None
    }

    /// Frees what it can make again.
    fn trim(&self) {}
}

/// Work that goes on while contexts run, on a thread of its own. Nothing depends on it: a context
/// does for itself what isn't ready. It ends soon after the flag is set.
pub type Background = Box<dyn FnOnce(&AtomicBool) + Send>;

pub struct VmConfig {
    /// A hard ceiling, in force before any pack code runs. The context gives it back after its
    /// memory is gone, also when creation fails.
    pub heap: Reservation,
    /// CPU time for one steady-state call.
    pub turn_ms: u64,
    /// How long one steady-state call may last in all.
    pub turn_elapsed_ms: u64,
    /// Optional CPU time budget for the initial mount turn (defaults to `turn_ms` when `None`).
    pub first_turn_ms: Option<u64>,
    /// Optional wall-clock ceiling for the initial mount turn (defaults to `turn_elapsed_ms` when `None`).
    pub first_turn_elapsed_ms: Option<u64>,
    pub clock: Arc<dyn Clock>,
    pub components: Arc<ComponentTable>,
    pub scripts: Arc<Scripts>,
    /// What scripts can call on handles.
    pub methods: Arc<HandleMethods>,
    /// Extra checks that help an author and cost time.
    pub debug: bool,
}

/// One execution context. It belongs to the thread that created it.
///
/// After an error from any method the context is finished. The caller only drops it.
pub trait ScriptVm {
    /// Runs the program's entry and builds its screen.
    fn mount(&mut self, program: &Program, host: &mut dyn Host) -> Result<(), VmFault>;

    /// Backends may consume validated updates without constructing an owned value.
    fn dispatch_wire(
        &mut self,
        input: &perigee_types::wire::WireInput,
        host: &mut dyn Host,
    ) -> Result<(), VmFault> {
        let value = input.decode().map_err(|_| {
            VmFault::new(
                FaultCode::Internal,
                Phase::Effect,
                "invalid validated input",
            )
        })?;
        self.dispatch(&ScriptInput::Data(value), host)
    }

    /// Handles one input completely, including everything that follows from it.
    fn dispatch(&mut self, input: &ScriptInput, host: &mut dyn Host) -> Result<(), VmFault>;

    /// Runs cleanups. The tree is released separately, so failures here change nothing.
    fn dispose(&mut self, host: &mut dyn Host);

    /// Exports a bounded state snapshot from a live mounted context before a live pack swap.
    /// Returns `None` if no exporter was registered or export failed/exceeded bounds.
    fn export_state(&mut self, _host: &mut dyn Host) -> Option<Value> {
        None
    }

    /// Delivers a bounded state snapshot exported from a previous context before `mount`.
    fn restore(&mut self, _state: &Value, _host: &mut dyn Host) -> Result<(), VmFault> {
        Ok(())
    }

    fn heap_bytes(&self) -> usize;

    /// The time for each later turn. Called between turns.
    fn limit_turns(&mut self, _turn_ms: u64, _turn_elapsed_ms: u64) {}

    /// What to measure from now on. Nothing, unless this is called. Called between turns.
    fn measure(&mut self, _interests: Interests) {}

    /// What was sampled since the last call.
    fn take_samples(&mut self) -> Option<Samples> {
        None
    }
}

/// Work that a script has finished, as the runtime reports it to [`Host::span`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptSpan {
    pub kind: SpanKind,
    pub name: String,
    /// From [`Host::clock_us`].
    pub started_us: u64,
    /// The part since then that it waited in `ui.await`.
    pub wait_us: u64,
    /// CPU time of the rest, from [`Host::cpu_us`].
    pub cpu_us: Option<u64>,
    pub fault: Option<FaultCode>,
}

/// Subscription update delivered from the engine to a VM context.
#[derive(Clone, Debug, PartialEq)]
pub enum StreamEvent {
    Snapshot {
        version: u64,
        value: Value,
    },
    Patch {
        base: u64,
        version: u64,
        value: Value,
    },
    Items(Vec<Value>),
    RefreshError(Fault),
    Closed(Option<Fault>),
}

/// Immediate result returned by [`Host::call_module`].
#[derive(Clone, Debug, PartialEq)]
pub enum ModuleCallOutcome {
    Ready(Value),
    Pending(TaskId),
    Stream {
        id: StreamId,
        mode: StreamMode,
        initial: Option<(u64, Value)>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum ScriptInput {
    /// The engine already checked the target, the binding and the payload.
    Event {
        node: NodeId,
        event: EventId,
        payload: Value,
    },
    /// The host's newest data for this mount. It may also come before `mount`, so that the
    /// first screen already has it.
    Data(Value),
    /// Like `Data`, it may come first.
    Env(Arc<Env>),
    /// The turn that `Host::request_turn` asked for.
    Again,
    /// Completion of a pending async module call.
    TaskResolved {
        task: TaskId,
        owner: OwnerId,
        result: Result<Value, Fault>,
    },
    /// Delivery of a state or ordered subscription update.
    StreamUpdate {
        stream: StreamId,
        owner: OwnerId,
        event: StreamEvent,
    },
}

/// The tree, as scripts may change it. Nothing is visible until the engine commits the turn.
///
/// Every node belongs to an owner. Releasing an owner removes its nodes, handlers and nested
/// owners, whether they were published before or not.
pub trait Host {
    fn open_owner(&mut self, parent: OwnerId) -> Result<OwnerId, HostError>;
    fn release_owner(&mut self, owner: OwnerId) -> Result<(), HostError>;

    fn create(&mut self, owner: OwnerId, kind: ComponentId) -> Result<NodeId, HostError>;
    /// Component kind of a live node, if known. Used by VM adapters to decode props directly
    /// into [`PropValue`] without materializing an intermediate [`Value`] tree.
    fn component_of(&self, _id: NodeId) -> Option<ComponentId> {
        None
    }
    fn set(&mut self, id: NodeId, prop: PropId, value: &Value) -> Result<(), HostError>;
    /// Fast path for setting an already-typed, non-handle [`PropValue`].
    fn set_prop(&mut self, _id: NodeId, _prop: PropId, _value: PropValue) -> Result<(), HostError> {
        Err(HostError::new(
            FaultCode::Internal,
            "typed prop writes are not supported by this host",
        ))
    }
    fn reset(&mut self, id: NodeId, prop: PropId) -> Result<(), HostError>;
    /// Says which events have handlers now. Calling it retires every press on the old ones.
    fn bind(&mut self, id: NodeId, events: EventSet) -> Result<(), HostError>;
    /// Adds a new node, or moves one that is already there. `NodeId(0)` as the parent is the
    /// surface. Without `before` it goes last.
    fn place(
        &mut self,
        parent: NodeId,
        id: NodeId,
        before: Option<NodeId>,
    ) -> Result<(), HostError>;
    fn remove(&mut self, id: NodeId) -> Result<(), HostError>;

    /// A failure that a script boundary contained. The mount goes on.
    fn report(&mut self, fault: Fault, diagnostic: Diagnostic);

    /// Advice for the author, in debug contexts only.
    fn warn(&mut self, message: &str);

    /// Asks for a [`ScriptInput::Again`] once this turn is committed.
    fn request_turn(&mut self);

    /// Read-only feature query for whether an optional or required module is available here.
    fn has_module(&self, _module: &str) -> bool {
        false
    }

    /// Checks whether this execution context is permitted to require `module` (e.g. grant check).
    fn check_module_access(&self, _module: &str) -> Result<(), HostError> {
        Ok(())
    }

    /// Read-only query for whether this execution context currently holds `grant`.
    fn has_grant(&self, _grant: &str) -> bool {
        false
    }

    /// Invokes a module operation owned by `owner`.
    fn call_module(
        &mut self,
        _owner: OwnerId,
        _module: &str,
        _op: OpId,
        _args: Value,
        _timeout_ms: Option<u64>,
    ) -> Result<ModuleCallOutcome, HostError> {
        Err(HostError::new(
            FaultCode::Unavailable,
            "modules unavailable",
        ))
    }

    /// Returns the argument value limits for `module` so the VM adapter enforces the module's
    /// configured `max_arg_bytes` ceiling instead of clamping to the default `ValueLimits::SCRIPT`.
    fn module_arg_limits(&self, _module: &str) -> ValueLimits {
        ValueLimits::SCRIPT
    }

    /// Cancels a pending async module call.
    fn cancel_task(&mut self, _task: TaskId) {}

    /// Closes an active subscription and retires its delivery rights.
    fn close_stream(&mut self, _stream: StreamId) {}

    /// Requests a fresh full snapshot on a state subscription after a patch version gap.
    fn request_stream_snapshot(&mut self, _stream: StreamId) {}

    /// Schedules an engine-owned timer owned by `owner` that resolves after `delay_ms`
    /// monotonic milliseconds with the current wall-clock Unix milliseconds.
    ///
    /// When `pause_when_detached` is true (e.g. `ui.clock`), the timer pauses while a UI surface
    /// has no active renderer attachment and fires on re-attach if already due.
    fn schedule_timer(
        &mut self,
        _owner: OwnerId,
        _delay_ms: u64,
        _pause_when_detached: bool,
    ) -> Result<TaskId, HostError> {
        Err(HostError::new(
            FaultCode::Unavailable,
            "timers are not available in this host",
        ))
    }

    /// Current wall-clock Unix timestamp in milliseconds from the engine clock.
    fn wall_ms(&self) -> i64 {
        0
    }

    /// The clock for [`Host::span`].
    fn clock_us(&self) -> u64 {
        0
    }

    /// CPU time of the engine thread for [`Host::span`], if somebody wants it.
    fn cpu_us(&self) -> Option<u64> {
        None
    }

    /// Notes a span that ends now. Only while spans are measured.
    fn span(&mut self, _span: ScriptSpan) {}

    /// Target platform this host is running on.
    fn platform(&self) -> Platform {
        Platform::Android
    }

    /// Original unscaled host display density (before any reactive surface `display_scale`).
    fn system_density(&self) -> Option<f32> {
        None
    }

    /// Current surface-root reactive display scale multiplier (default `1.0`).
    fn display_scale(&self) -> f32 {
        1.0
    }

    /// Sets the surface-root reactive display density multiplier (clamped to `0.5..=3.0`).
    fn set_display_scale(&mut self, _scale: f32) -> Result<(), HostError> {
        Ok(())
    }
}

/// A refused change. Nothing happened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostError {
    pub code: FaultCode,
    /// Names props and components, never their values.
    pub message: String,
}

impl HostError {
    pub fn new(code: FaultCode, message: impl fmt::Display) -> Self {
        Self {
            code,
            message: message.to_string(),
        }
    }
}

impl fmt::Display for HostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for HostError {}

/// The end of a context.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VmFault {
    pub fault: Fault,
    pub diagnostic: Diagnostic,
}

impl VmFault {
    pub fn new(code: FaultCode, phase: Phase, message: &str) -> Self {
        let (fault, diagnostic) = Fault::new(code, phase, message);
        Self { fault, diagnostic }
    }
}

impl fmt::Display for VmFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.fault.fmt(f)
    }
}

impl std::error::Error for VmFault {}
