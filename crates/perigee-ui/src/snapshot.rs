use perigee_types::PxRect;
use perigee_types::wire::NodeRecord;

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
}
