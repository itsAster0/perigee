use perigee_types::schema::PropSet;
use perigee_types::wire::NodeRecord;
use perigee_types::{
    BindingGen, ComponentId, EventSet, HandleLease, NodeId, PropId, PropValue, PxRect,
};

use crate::tree::{SURFACE, Tree};

impl Tree {
    /// Visits every committed node in snapshot order (parents before children, siblings in order)
    /// by reference so callers can encode snapshots without cloning `PropSet`s.
    pub fn visit_snapshot(
        &self,
        mut visit: impl FnMut(NodeId, ComponentId, Option<NodeId>, &PropSet, BindingGen, EventSet),
    ) {
        let mut next: Vec<NodeId> = Vec::with_capacity(self.len());
        next.extend(self.nodes[&SURFACE].children.iter().rev().copied());
        while let Some(id) = next.pop() {
            let node = &self.nodes[&id];
            visit(
                id,
                node.kind,
                node.parent.filter(|parent| *parent != SURFACE),
                &node.props,
                node.binding_gen,
                node.events,
            );
            next.extend(node.children.iter().rev().copied());
        }
    }

    /// The committed tree for a renderer that starts from nothing: parents before children,
    /// siblings in order. Whoever does the layout fills in the rectangles.
    pub fn snapshot(&self) -> Vec<NodeRecord> {
        let mut records = Vec::with_capacity(self.len());
        self.visit_snapshot(|id, kind, parent, props, binding_gen, events| {
            records.push(NodeRecord {
                id,
                kind,
                parent,
                props: props.clone(),
                binding_gen,
                events,
                rect: PxRect::default(),
                content: None,
                measure_rev: None,
            });
        });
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
