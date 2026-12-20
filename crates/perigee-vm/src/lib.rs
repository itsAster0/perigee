//! The ports between the engine and a script VM.
//!
//! Nothing here knows the language. A fake VM implements the same traits for tests.

#![forbid(unsafe_code)]

use std::fmt;
use std::sync::Arc;

use perigee_sdk::Scripts;
use perigee_sdk::limits::Reservation;
use perigee_types::error::{Diagnostic, FaultCode, Phase};
use perigee_types::pack::Program;
use perigee_types::schema::ComponentTable;
use perigee_types::{
    Clock, ComponentId, Env, EventId, EventSet, Fault, NodeId, OwnerId, PropId, Value,
};

/// Crosses to the engine thread, where it creates VMs that never leave it.
pub trait VmFactory: Send + Sync {
    /// The scripts it ships, which packs state a range for.
    fn std_version(&self) -> perigee_types::Version;

    fn create(&self, config: VmConfig) -> Result<Box<dyn ScriptVm>, VmFault>;
}

pub struct VmConfig {
    /// A hard ceiling, in force before any pack code runs. The context gives it back after its
    /// memory is gone, also when creation fails.
    pub heap: Reservation,
    /// Script time for one call.
    pub turn_ms: u64,
    pub clock: Arc<dyn Clock>,
    pub components: Arc<ComponentTable>,
    pub scripts: Arc<Scripts>,
    /// Extra checks that help an author and cost time.
    pub debug: bool,
}

/// One execution context. It belongs to the thread that created it.
///
/// After an error from any method the context is finished. The caller only drops it.
pub trait ScriptVm {
    /// Runs the program's entry and builds its screen.
    fn mount(&mut self, program: &Program, host: &mut dyn Host) -> Result<(), VmFault>;

    /// Handles one input completely, including everything that follows from it.
    fn dispatch(&mut self, input: &ScriptInput, host: &mut dyn Host) -> Result<(), VmFault>;

    /// Runs cleanups. The tree is released separately, so failures here change nothing.
    fn dispose(&mut self, host: &mut dyn Host);

    fn heap_bytes(&self) -> usize;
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
}

/// The tree, as scripts may change it. Nothing is visible until the engine commits the turn.
///
/// Every node belongs to an owner. Releasing an owner removes its nodes, handlers and nested
/// owners, whether they were published before or not.
pub trait Host {
    fn open_owner(&mut self, parent: OwnerId) -> Result<OwnerId, HostError>;
    fn release_owner(&mut self, owner: OwnerId) -> Result<(), HostError>;

    fn create(&mut self, owner: OwnerId, kind: ComponentId) -> Result<NodeId, HostError>;
    fn set(&mut self, id: NodeId, prop: PropId, value: &Value) -> Result<(), HostError>;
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
