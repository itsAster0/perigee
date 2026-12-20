use perigee_types::wire::NodeRecord;
use perigee_types::{HandleLease, NodeId, PropId, PropValue, PxRect};

use crate::tree::{SURFACE, Tree};

impl Tree {
    /// The committed tree for a renderer that starts from nothing: parents before children,
    /// siblings in order. Whoever does the layout fills in the rectangles.
    pub fn snapshot(&self) -> Vec<NodeRecord> {
        let mut records = Vec::with_capacity(self.len());
        let mut next: Vec<_> = self.nodes[&SURFACE].children.iter().rev().collect();
        while let Some(id) = next.pop() {
            let node = &self.nodes[id];
            records.push(NodeRecord {
                id: *id,
                kind: node.kind,
                parent: node.parent.filter(|parent| *parent != SURFACE),
                props: (*node.props).clone(),
                binding_gen: node.binding_gen,
                events: node.events,
                rect: PxRect::default(),
                content: None,
                measure_rev: None,
            });
            next.extend(node.children.iter().rev());
        }
        records
    }

    /// Like [`Tree::snapshot`], allowing the caller to rewrite each [`HandleLease`] (for example,
    /// to stamp fresh attachment-scoped leases on reattach, rotation or repair).
    /// Returning `None` removes the handle prop from that snapshot record.
    pub fn snapshot_with_leases(
        &self,
        mut rewrite: impl FnMut(NodeId, PropId, HandleLease) -> Option<HandleLease>,
    ) -> Vec<NodeRecord> {
        let mut records = self.snapshot();
        for record in &mut records {
            let mut removed = Vec::new();
            for (&prop, value) in &mut record.props {
                if let PropValue::Handle(lease) = value {
                    match rewrite(record.id, prop, *lease) {
                        Some(updated) => *lease = updated,
                        None => removed.push(prop),
                    }
                }
            }
            for prop in removed {
                record.props.remove(&prop);
            }
        }
        records
    }
}
