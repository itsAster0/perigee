use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use perigee_types::error::FaultCode;
use perigee_types::schema::{ComponentTable, PropSet, SchemaError};
use perigee_types::wire::Changes;
use perigee_types::{BindingGen, ComponentId, EventSet, NodeId, OwnerId};

use crate::owner::Owner;
use crate::transaction::Txn;

/// The parent of the root. It is not a node itself.
pub const SURFACE: NodeId = NodeId::SURFACE;
/// The mount, which owns everything.
pub(crate) const MOUNT: OwnerId = OwnerId(0);

/// A refused change. The tree is as it was before.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiFault {
    pub code: FaultCode,
    /// Names props and components, never their values.
    pub message: String,
}

impl UiFault {
    pub(crate) fn new(code: FaultCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl From<SchemaError> for UiFault {
    fn from(error: SchemaError) -> Self {
        Self::new(FaultCode::InvalidProp, error.to_string())
    }
}

impl fmt::Display for UiFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for UiFault {}

#[derive(Clone, Copy, Debug)]
pub struct UiLimits {
    pub nodes: usize,
    /// The root has depth 1.
    pub depth: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Node {
    pub kind: ComponentId,
    pub owner: OwnerId,
    /// `None` until it is placed.
    pub parent: Option<NodeId>,
    /// Shared with the copy that a transaction keeps, until one of them changes.
    pub children: Arc<Vec<NodeId>>,
    pub props: Arc<PropSet>,
    pub binding_gen: BindingGen,
    pub events: EventSet,
    /// A renderer knows it.
    pub published: bool,
}

/// Where an event of a node goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Binding {
    pub kind: ComponentId,
    pub generation: BindingGen,
    pub events: EventSet,
}

pub struct Tree {
    pub(crate) components: Arc<ComponentTable>,
    pub(crate) limits: UiLimits,
    /// Includes an entry for the surface, which only has children.
    pub(crate) nodes: HashMap<NodeId, Node>,
    pub(crate) owners: HashMap<OwnerId, Owner>,
    /// The last ones given out. They only grow, also when a transaction is aborted.
    pub(crate) last_node: NodeId,
    pub(crate) last_owner: OwnerId,
}

impl Tree {
    pub fn new(components: Arc<ComponentTable>, limits: UiLimits) -> Self {
        let surface = Node {
            published: true,
            ..Node::default()
        };
        Self {
            components,
            limits,
            nodes: HashMap::from([(SURFACE, surface)]),
            owners: HashMap::from([(MOUNT, Owner::default())]),
            last_node: SURFACE,
            last_owner: MOUNT,
        }
    }

    pub fn begin(&mut self) -> Txn<'_> {
        Txn::new(self)
    }

    /// Removes everything that belongs to an owner, and commits.
    pub fn dispose_owner(&mut self, owner: OwnerId) -> Result<Changes, UiFault> {
        let mut txn = self.begin();
        txn.release_owner(owner)?;
        Ok(txn.commit())
    }

    /// `None` for a node that is gone, or that no renderer has seen.
    pub fn binding(&self, id: NodeId) -> Option<Binding> {
        let node = self.nodes.get(&id).filter(|_| id != SURFACE)?;
        node.published.then_some(Binding {
            kind: node.kind,
            generation: node.binding_gen,
            events: node.events,
        })
    }

    pub fn components(&self) -> &Arc<ComponentTable> {
        &self.components
    }

    /// All nodes, also those that aren't placed.
    pub fn len(&self) -> usize {
        self.nodes.len() - 1
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
