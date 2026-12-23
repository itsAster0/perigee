use std::fmt;
use std::sync::Arc;

use perigee_types::error::FaultCode;
use perigee_types::schema::{ComponentTable, SchemaError, StoredProps};
use perigee_types::wire::Changes;
use perigee_types::{
    BindingGen, ComponentId, EventSet, HandleLease, NodeId, OwnerId, PropId, PropValue,
};

use crate::FastMap;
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
    pub props: Arc<StoredProps>,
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
    pub(crate) nodes: FastMap<NodeId, Node>,
    pub(crate) owners: FastMap<OwnerId, Owner>,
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
        let mut nodes = FastMap::default();
        nodes.insert(SURFACE, surface);
        let mut owners = FastMap::default();
        owners.insert(MOUNT, Owner::default());
        Self {
            components,
            limits,
            nodes,
            owners,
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

    /// The scope that owns `id`, or `None` if `id` is the surface or no longer exists.
    pub fn owner_of(&self, id: NodeId) -> Option<OwnerId> {
        self.nodes
            .get(&id)
            .filter(|_| id != SURFACE)
            .map(|node| node.owner)
    }

    /// The component kind of `id`, or `None` if `id` is the surface or no longer exists.
    pub fn component_of(&self, id: NodeId) -> Option<ComponentId> {
        self.nodes
            .get(&id)
            .filter(|_| id != SURFACE)
            .map(|node| node.kind)
    }

    /// Returns `true` when `ancestor` is `descendant` or an enclosing ancestor scope in this tree.
    pub fn is_owner_ancestor(&self, ancestor: OwnerId, mut descendant: OwnerId) -> bool {
        if !self.owners.contains_key(&ancestor) || !self.owners.contains_key(&descendant) {
            return false;
        }
        loop {
            if descendant == ancestor {
                return true;
            }
            if descendant == MOUNT {
                return false;
            }
            let Some(owner) = self.owners.get(&descendant) else {
                return false;
            };
            descendant = owner.parent;
        }
    }

    /// Returns every live `(node, prop, lease)` holding a [`PropValue::Handle`], sorted by `(node, prop)`.
    pub fn handle_props(&self) -> Vec<(NodeId, PropId, HandleLease)> {
        let mut found = Vec::new();
        for (&id, node) in &self.nodes {
            if id == SURFACE {
                continue;
            }
            for (&prop, value) in node.props.iter() {
                if let PropValue::Handle(lease) = value {
                    found.push((id, prop, *lease));
                }
            }
        }
        found.sort_by_key(|(id, prop, _)| (*id, *prop));
        found
    }

    /// Returns every live `(node, prop)` bound to the handle identified by `(generation, kind_hash)`.
    pub fn nodes_with_handle(&self, generation: u64, kind_hash: u64) -> Vec<(NodeId, PropId)> {
        let mut found = Vec::new();
        for (&id, node) in &self.nodes {
            if id == SURFACE {
                continue;
            }
            for (&prop, value) in node.props.iter() {
                if let PropValue::Handle(lease) = value
                    && lease.generation == generation
                    && lease.kind_hash == kind_hash
                {
                    found.push((id, prop));
                }
            }
        }
        found.sort();
        found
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
