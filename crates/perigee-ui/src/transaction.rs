use std::collections::BTreeMap;
use std::sync::Arc;

use perigee_types::error::FaultCode;
use perigee_types::schema::{ChildRule, ComponentSpec, Reason};
use perigee_types::wire::Changes;
use perigee_types::{
    BindingGen, ComponentId, EventId, EventSet, NodeId, OwnerId, PropId, PropValue, Value,
};

use crate::owner::Owner;
use crate::tree::{Node, SURFACE, Tree, UiFault};

/// Changes that become visible together or not at all. Dropping it undoes them.
pub struct Txn<'a> {
    pub(crate) tree: &'a mut Tree,
    pub(crate) before: BTreeMap<NodeId, Before>,
    pub(crate) undo: Vec<Undo>,
    committed: bool,
}

/// Keep the original value for the common case of one property changing.
/// A second kind of change promotes the entry to a complete snapshot.
pub(crate) enum Before {
    Created,
    Replaced(PropId, PropValue),
    Full(Node),
}

/// How to take back a change to the owners.
pub(crate) enum Undo {
    Opened(OwnerId),
    Released(OwnerId, Owner),
    Created(NodeId, OwnerId),
    Removed(NodeId, OwnerId),
}

impl<'a> Txn<'a> {
    pub(crate) fn new(tree: &'a mut Tree) -> Self {
        Self {
            tree,
            before: BTreeMap::new(),
            undo: Vec::new(),
            committed: false,
        }
    }

    pub fn commit(mut self) -> Changes {
        self.committed = true;
        self.changes()
    }

    pub fn abort(self) {}

    pub fn create(&mut self, owner: OwnerId, kind: ComponentId) -> Result<NodeId, UiFault> {
        if self.tree.components.get(kind).is_none() {
            let message = format!("no component #{}", kind.0);
            return Err(UiFault::new(FaultCode::InvalidArgument, message));
        }
        if self.tree.len() >= self.tree.limits.nodes {
            let message = format!("more than {} nodes", self.tree.limits.nodes);
            return Err(UiFault::new(FaultCode::Limit, message));
        }
        let id = self
            .tree
            .last_node
            .0
            .checked_add(1)
            .map(NodeId)
            .ok_or_else(|| UiFault::new(FaultCode::Limit, "too many nodes"))?;
        self.owner(owner)?.nodes.insert(id);
        self.undo.push(Undo::Created(id, owner));
        self.tree.last_node = id;
        self.before.insert(id, Before::Created);
        let node = Node {
            kind,
            owner,
            ..Node::default()
        };
        self.tree.nodes.insert(id, node);
        Ok(id)
    }

    pub fn owner_of(&self, id: NodeId) -> Option<OwnerId> {
        self.tree.owner_of(id)
    }

    pub fn component_of(&self, id: NodeId) -> Option<ComponentId> {
        self.tree.component_of(id)
    }

    pub fn is_owner_ancestor(&self, ancestor: OwnerId, descendant: OwnerId) -> bool {
        self.tree.is_owner_ancestor(ancestor, descendant)
    }

    pub fn set(&mut self, id: NodeId, prop: PropId, value: &Value) -> Result<(), UiFault> {
        let value = self.spec(id)?.read(prop, value)?;
        self.store(id, prop, value);
        Ok(())
    }

    /// Sets a pre-validated typed prop value (such as a provider-authorized [`PropValue::Handle`]).
    ///
    /// Still verifies that `id` exists and `value` satisfies the component schema.
    pub fn set_validated(
        &mut self,
        id: NodeId,
        prop: PropId,
        value: PropValue,
    ) -> Result<(), UiFault> {
        self.spec(id)?.check(prop, &value)?;
        self.store(id, prop, value);
        Ok(())
    }

    fn store(&mut self, id: NodeId, prop: PropId, value: PropValue) {
        use std::collections::btree_map::Entry;

        let node = self.tree.nodes.get_mut(&id).expect("validated node");
        if let Some(current) = node.props.get(&prop) {
            if current == &value {
                return;
            }
            match self.before.entry(id) {
                Entry::Vacant(entry) => {
                    let old = Arc::make_mut(&mut node.props).insert(prop, value);
                    entry.insert(Before::Replaced(prop, old.expect("existing property")));
                    return;
                }
                Entry::Occupied(entry) if matches!(entry.get(), Before::Replaced(key, _) if *key == prop) =>
                {
                    Arc::make_mut(&mut node.props).insert(prop, value);
                    return;
                }
                _ => {}
            }
        }
        Arc::make_mut(&mut self.change(id).props).insert(prop, value);
    }

    pub fn reset(&mut self, id: NodeId, prop: PropId) -> Result<(), UiFault> {
        let spec = self.spec(id)?;
        match spec.prop(prop) {
            None => return Err(spec.error(&format!("#{}", prop.0), Reason::Unknown).into()),
            Some(prop) if prop.required => {
                return Err(spec.error(&prop.name, Reason::Missing).into());
            }
            Some(_) => {}
        }
        if self.node(id)?.props.contains_key(&prop) {
            Arc::make_mut(&mut self.change(id).props).remove(&prop);
        }
        Ok(())
    }

    /// Always starts a new generation, so nothing aimed at the old handlers reaches the new ones.
    pub fn bind(&mut self, id: NodeId, events: EventSet) -> Result<(), UiFault> {
        let spec = self.spec(id)?;
        let unknown = (0..u32::BITS).find(|bit| {
            events.0 & (1 << bit) != 0 && spec.event(EventId(*bit as u8 + 1)).is_none()
        });
        if let Some(bit) = unknown {
            let name = format!("event #{}", bit + 1);
            return Err(spec.error(&name, Reason::Unknown).into());
        }
        let next = self
            .node(id)?
            .binding_gen
            .0
            .checked_add(1)
            .map(BindingGen)
            .ok_or_else(|| UiFault::new(FaultCode::Limit, "too many bindings"))?;
        let node = self.change(id);
        node.binding_gen = next;
        node.events = events;
        Ok(())
    }

    /// Adds a node that isn't in the tree yet, before `before` or at the end.
    pub fn insert(
        &mut self,
        parent: NodeId,
        id: NodeId,
        before: Option<NodeId>,
    ) -> Result<(), UiFault> {
        if self.node(id)?.parent.is_some() {
            let message = "it is already in the tree";
            return Err(UiFault::new(FaultCode::InvalidChild, message));
        }
        self.place(parent, id, before)
    }

    /// Takes a node to another place, with everything in it.
    pub fn move_(
        &mut self,
        parent: NodeId,
        id: NodeId,
        before: Option<NodeId>,
    ) -> Result<(), UiFault> {
        if self.node(id)?.parent.is_none() {
            let message = "it isn't in the tree yet";
            return Err(UiFault::new(FaultCode::InvalidChild, message));
        }
        self.place(parent, id, before)
    }

    /// Inserts or moves, whichever it takes.
    pub fn place(
        &mut self,
        parent: NodeId,
        id: NodeId,
        before: Option<NodeId>,
    ) -> Result<(), UiFault> {
        let invalid = |message: &str| Err(UiFault::new(FaultCode::InvalidChild, message));
        let spec = self.spec(id)?;
        let props = &self.node(id)?.props;
        spec.check_required_by(|key| props.contains_key(key))?;
        let old = self.node(id)?.parent;
        let (siblings_len, before_pos) = {
            let siblings = &self.parent(parent)?.children;
            let pos = if let Some(target) = before {
                if target == id {
                    return invalid("the place is next to a node that isn't there");
                }
                match siblings.iter().position(|child| *child == target) {
                    Some(at) => Some(at),
                    None => return invalid("the place is next to a node that isn't there"),
                }
            } else {
                None
            };
            (siblings.len(), pos)
        };
        let others = siblings_len - usize::from(old == Some(parent));
        if parent == SURFACE {
            if others > 0 {
                return invalid("a screen has one root");
            }
        } else {
            let into = self.spec(parent)?;
            match into.children {
                ChildRule::Many => {}
                ChildRule::One if others == 0 => {}
                ChildRule::One => return invalid(&format!("{} takes one child", into.name)),
                ChildRule::None => {
                    let name = self.spec(id)?.name.clone();
                    return invalid(&format!("{} can't contain {name}", into.name));
                }
            }
        }
        self.check_depth(parent, id)?;

        let mut adjusted_pos = before_pos;
        if let Some(old_parent) = old {
            if old_parent == parent {
                let children = Arc::make_mut(&mut self.change(parent).children);
                if let Some(removed_at) = children.iter().rposition(|child| *child == id) {
                    children.remove(removed_at);
                    if let Some(pos) = adjusted_pos.as_mut()
                        && removed_at < *pos
                    {
                        *pos -= 1;
                    }
                }
            } else {
                self.detach(old_parent, id);
            }
        }
        let children = Arc::make_mut(&mut self.change(parent).children);
        match adjusted_pos {
            Some(at) => children.insert(at, id),
            None => children.push(id),
        }
        self.change(id).parent = Some(parent);
        Ok(())
    }

    /// Walks up to find cycles, and down to find how deep the new part goes.
    fn check_depth(&self, parent: NodeId, id: NodeId) -> Result<(), UiFault> {
        let limit = self.tree.limits.depth;
        let deep = || UiFault::new(FaultCode::Limit, format!("more than {limit} levels"));
        let mut depth = 0;
        let mut above = Some(parent);
        while let Some(node) = above.filter(|node| *node != SURFACE) {
            if node == id {
                let message = "a node can't contain itself";
                return Err(UiFault::new(FaultCode::InvalidChild, message));
            }
            depth += 1;
            if depth >= limit {
                return Err(deep());
            }
            above = self.node(node)?.parent;
        }
        if above.is_none() {
            // Otherwise a renderer would have to forget a node that still exists.
            if self.is_attached(id) {
                let message = "it can't move into a node that isn't in the tree yet";
                return Err(UiFault::new(FaultCode::InvalidChild, message));
            }
            // The new part gets its check when it is attached.
            return Ok(());
        }
        // Fast path: leaf node (zero allocations).
        if self.tree.nodes[&id].children.is_empty() {
            return if depth + 1 > limit {
                Err(deep())
            } else {
                Ok(())
            };
        }
        let mut level = vec![id];
        let mut next_level = Vec::new();
        while !level.is_empty() {
            depth += 1;
            if depth > limit {
                return Err(deep());
            }
            next_level.clear();
            for node_id in &level {
                next_level.extend_from_slice(&self.tree.nodes[node_id].children);
            }
            std::mem::swap(&mut level, &mut next_level);
        }
        Ok(())
    }

    /// Looks from the end, because scripts let go of the newest first.
    fn detach(&mut self, parent: NodeId, id: NodeId) {
        let children = Arc::make_mut(&mut self.change(parent).children);
        if let Some(at) = children.iter().rposition(|child| *child == id) {
            children.remove(at);
        }
    }

    fn is_attached(&self, mut id: NodeId) -> bool {
        while let Some(parent) = self.tree.nodes[&id].parent {
            id = parent;
        }
        id == SURFACE
    }

    /// Takes everything inside along, whoever owns it.
    pub fn remove(&mut self, id: NodeId) -> Result<(), UiFault> {
        if let Some(parent) = self.node(id)?.parent {
            self.detach(parent, id);
        }
        let mut doomed = vec![id];
        while let Some(id) = doomed.pop() {
            self.change(id);
            let Some(node) = self.tree.nodes.remove(&id) else {
                continue;
            };
            doomed.extend(&*node.children);
            if let Some(owner) = self.tree.owners.get_mut(&node.owner) {
                owner.nodes.remove(&id);
                self.undo.push(Undo::Removed(id, node.owner));
            }
        }
        Ok(())
    }

    fn node(&self, id: NodeId) -> Result<&Node, UiFault> {
        let node = self.tree.nodes.get(&id).filter(|_| id != SURFACE);
        node.ok_or_else(|| UiFault::new(FaultCode::StaleHandle, "the node is gone"))
    }

    fn parent(&self, id: NodeId) -> Result<&Node, UiFault> {
        let node = self.tree.nodes.get(&id);
        node.ok_or_else(|| UiFault::new(FaultCode::StaleHandle, "the parent is gone"))
    }

    fn spec(&self, id: NodeId) -> Result<&ComponentSpec, UiFault> {
        let kind = self.node(id)?.kind;
        Ok((self.tree.components.get(kind)).expect("`create` checked the component"))
    }

    /// A node that exists, after noting how it was.
    fn change(&mut self, id: NodeId) -> &mut Node {
        let node = self.tree.nodes.get_mut(&id).expect("the caller looked");
        let before = self
            .before
            .entry(id)
            .or_insert_with(|| Before::Full(node.clone()));
        if let Before::Replaced(prop, old) = before {
            let mut original = node.clone();
            Arc::make_mut(&mut original.props).insert(*prop, old.clone());
            *before = Before::Full(original);
        }
        node
    }
}

impl Drop for Txn<'_> {
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        for (id, node) in std::mem::take(&mut self.before) {
            match node {
                Before::Full(node) => {
                    self.tree.nodes.insert(id, node);
                }
                Before::Created => {
                    self.tree.nodes.remove(&id);
                }
                Before::Replaced(prop, old) => {
                    let node = self.tree.nodes.get_mut(&id).expect("unchanged structure");
                    Arc::make_mut(&mut node.props).insert(prop, old);
                }
            };
        }
        let owners = &mut self.tree.owners;
        for undo in self.undo.drain(..).rev() {
            match undo {
                Undo::Opened(id) => {
                    if let Some(parent) = owners.remove(&id).map(|owner| owner.parent)
                        && let Some(parent) = owners.get_mut(&parent)
                    {
                        parent.owners.remove(&id);
                    }
                }
                Undo::Released(id, owner) => {
                    if let Some(parent) = owners.get_mut(&owner.parent) {
                        parent.owners.insert(id);
                    }
                    owners.insert(id, owner);
                }
                Undo::Created(node, owner) => {
                    if let Some(owner) = owners.get_mut(&owner) {
                        owner.nodes.remove(&node);
                    }
                }
                Undo::Removed(node, owner) => {
                    if let Some(owner) = owners.get_mut(&owner) {
                        owner.nodes.insert(node);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use perigee_types::schema::{
        A11yRole, A11ySpec, ChildRule, ComponentSpec, ComponentTable, EventSpec, Measure, Version,
    };

    use super::*;
    use crate::tree::{MOUNT, UiLimits};

    fn test_tree() -> (Tree, ComponentId) {
        let spec = ComponentSpec {
            name: "@test/box".into(),
            version: Version::new(1, 0),
            fingerprint: 1,
            groups: vec![],
            props: vec![],
            events: vec![EventSpec {
                id: EventId(1),
                name: "on_press".into(),
                payload: vec![],
                positional: false,
            }],
            children: ChildRule::Many,
            measure: Measure::Container,
            a11y: A11ySpec {
                role: A11yRole::None,
                name_from: None,
            },
            platforms: vec![],
            behaviors: vec![],
            variants: None,
            grants: vec![],
        };
        let table = Arc::new(ComponentTable::new(vec![spec]).expect("unique"));
        let id = table.find("@test/box").expect("present").0;
        let tree = Tree::new(
            table,
            UiLimits {
                nodes: 10,
                depth: 10,
            },
        );
        (tree, id)
    }

    #[test]
    fn monotonic_counters_return_limit_instead_of_overflowing() {
        let (mut tree, kind) = test_tree();
        tree.last_owner = OwnerId(u64::MAX);
        assert_eq!(
            tree.begin().open_owner(MOUNT).expect_err("exhausted").code,
            FaultCode::Limit
        );

        tree.last_owner = MOUNT;
        tree.last_node = NodeId(u64::MAX);
        assert_eq!(
            tree.begin()
                .create(MOUNT, kind)
                .expect_err("exhausted")
                .code,
            FaultCode::Limit
        );

        tree.last_node = SURFACE;
        let mut txn = tree.begin();
        let node = txn.create(MOUNT, kind).expect("node");
        txn.commit();
        tree.nodes.get_mut(&node).expect("present").binding_gen = BindingGen(u32::MAX);
        assert_eq!(
            tree.begin()
                .bind(node, EventSet(1))
                .expect_err("exhausted")
                .code,
            FaultCode::Limit
        );
    }
}
