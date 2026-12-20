use std::collections::BTreeSet;

use perigee_types::error::{Diagnostic, FaultCode};
use perigee_types::{ComponentId, EventSet, Fault, NodeId, OwnerId, PropId, Value};
use perigee_vm::{Host, HostError};

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    OpenOwner(OwnerId, OwnerId),
    ReleaseOwner(OwnerId),
    Create(NodeId, OwnerId, ComponentId),
    Set(NodeId, PropId, Value),
    Reset(NodeId, PropId),
    Bind(NodeId, EventSet),
    Place(NodeId, NodeId, Option<NodeId>),
    Remove(NodeId),
}

/// Accepts every change and writes it down.
#[derive(Debug, Default)]
pub struct RecordingHost {
    pub changes: Vec<Change>,
    pub reports: Vec<(Fault, Diagnostic)>,
    pub warnings: Vec<String>,
    pub requested_turns: usize,
    /// The next change fails with this, once.
    pub refuse: Option<(FaultCode, &'static str)>,
    /// Active grants reported by [`Host::has_grant`].
    pub grants: BTreeSet<String>,
    /// Modules refused by [`Host::check_module_access`] with [`FaultCode::Denied`].
    pub denied_modules: BTreeSet<String>,
    nodes: u64,
    owners: u64,
}

impl RecordingHost {
    fn record(&mut self, change: Change) -> Result<(), HostError> {
        if let Some((code, message)) = self.refuse.take() {
            return Err(HostError::new(code, message));
        }
        self.changes.push(change);
        Ok(())
    }
}

impl Host for RecordingHost {
    fn open_owner(&mut self, parent: OwnerId) -> Result<OwnerId, HostError> {
        let id = OwnerId(self.owners + 1);
        self.record(Change::OpenOwner(id, parent))?;
        self.owners += 1;
        Ok(id)
    }

    fn release_owner(&mut self, owner: OwnerId) -> Result<(), HostError> {
        self.record(Change::ReleaseOwner(owner))
    }

    fn create(&mut self, owner: OwnerId, kind: ComponentId) -> Result<NodeId, HostError> {
        let id = NodeId(self.nodes + 1);
        self.record(Change::Create(id, owner, kind))?;
        self.nodes += 1;
        Ok(id)
    }

    fn set(&mut self, id: NodeId, prop: PropId, value: &Value) -> Result<(), HostError> {
        self.record(Change::Set(id, prop, value.clone()))
    }

    fn reset(&mut self, id: NodeId, prop: PropId) -> Result<(), HostError> {
        self.record(Change::Reset(id, prop))
    }

    fn bind(&mut self, id: NodeId, events: EventSet) -> Result<(), HostError> {
        self.record(Change::Bind(id, events))
    }

    fn place(
        &mut self,
        parent: NodeId,
        id: NodeId,
        before: Option<NodeId>,
    ) -> Result<(), HostError> {
        self.record(Change::Place(parent, id, before))
    }

    fn remove(&mut self, id: NodeId) -> Result<(), HostError> {
        self.record(Change::Remove(id))
    }

    fn report(&mut self, fault: Fault, diagnostic: Diagnostic) {
        self.reports.push((fault, diagnostic));
    }

    fn warn(&mut self, message: &str) {
        self.warnings.push(message.to_owned());
    }

    fn request_turn(&mut self) {
        self.requested_turns += 1;
    }

    fn check_module_access(&self, module: &str) -> Result<(), HostError> {
        if self.denied_modules.contains(module) {
            return Err(HostError::new(
                FaultCode::Denied,
                format!("access to {module} denied"),
            ));
        }
        Ok(())
    }

    fn has_grant(&self, grant: &str) -> bool {
        self.grants.contains(grant)
    }
}
