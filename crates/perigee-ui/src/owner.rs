use std::collections::BTreeSet;

use perigee_types::error::FaultCode;
use perigee_types::{NodeId, OwnerId};

use crate::transaction::{Txn, Undo};
use crate::tree::{MOUNT, UiFault};

/// A scope in a script, as far as the tree cares.
#[derive(Debug, Default)]
pub(crate) struct Owner {
    pub parent: OwnerId,
    pub nodes: BTreeSet<NodeId>,
    pub owners: BTreeSet<OwnerId>,
}

impl Txn<'_> {
    pub fn open_owner(&mut self, parent: OwnerId) -> Result<OwnerId, UiFault> {
        let id = self
            .tree
            .last_owner
            .0
            .checked_add(1)
            .map(OwnerId)
            .ok_or_else(|| UiFault::new(FaultCode::Limit, "too many owners"))?;
        self.owner(parent)?.owners.insert(id);
        self.tree.last_owner = id;
        let owner = Owner {
            parent,
            ..Owner::default()
        };
        self.tree.owners.insert(id, owner);
        self.undo.push(Undo::Opened(id));
        Ok(id)
    }

    /// Removes its nodes, its handlers and every owner inside it.
    pub fn release_owner(&mut self, id: OwnerId) -> Result<(), UiFault> {
        let parent = self.owner(id)?.parent;
        let mut inside = vec![id];
        let mut next = 0;
        while let Some(owner) = inside.get(next) {
            inside.extend(&self.tree.owners[owner].owners);
            next += 1;
        }
        for id in &inside {
            // Reverse order so detaching from a parent's `children` Vec hits the tail in O(1).
            let nodes: Vec<NodeId> = self.tree.owners[id].nodes.iter().rev().copied().collect();
            for node in nodes {
                // Removing an earlier one may have taken this one along.
                if self.tree.nodes.contains_key(&node) {
                    self.remove(node)?;
                }
            }
        }
        if id == MOUNT {
            // The mount itself stays, so that a later change fails cleanly.
            self.owner(MOUNT)?.owners.clear();
            inside.remove(0);
        } else {
            self.owner(parent)?.owners.remove(&id);
        }
        // Children last, so undoing in reverse puts parents back first.
        for id in inside.iter().rev() {
            if let Some(owner) = self.tree.owners.remove(id) {
                self.undo.push(Undo::Released(*id, owner));
            }
        }
        Ok(())
    }

    pub(crate) fn owner(&mut self, id: OwnerId) -> Result<&mut Owner, UiFault> {
        let owner = self.tree.owners.get_mut(&id);
        owner.ok_or_else(|| UiFault::new(FaultCode::StaleHandle, "its scope was released"))
    }
}
