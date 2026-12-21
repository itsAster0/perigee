use std::collections::BTreeMap;

use perigee_types::wire::{NodeRecord, Op};
use perigee_types::{BindingGen, EventSet, NodeId, PxRect};

const SURFACE: NodeId = NodeId::SURFACE;

/// A renderer that only keeps what it was told. It panics on anything a real one would have to
/// refuse.
#[derive(Debug, Default)]
pub struct Mirror {
    nodes: BTreeMap<NodeId, NodeRecord>,
    children: BTreeMap<NodeId, Vec<NodeId>>,
}

impl Mirror {
    pub fn from_snapshot(records: &[NodeRecord]) -> Self {
        let mut mirror = Self::default();
        for record in records {
            mirror.nodes.insert(record.id, record.clone());
            mirror.children_of(record.parent).push(record.id);
        }
        mirror
    }

    fn children_of(&mut self, parent: Option<NodeId>) -> &mut Vec<NodeId> {
        self.children.entry(parent.unwrap_or(SURFACE)).or_default()
    }

    fn node(&mut self, id: NodeId) -> &mut NodeRecord {
        self.nodes.get_mut(&id).expect("the node exists")
    }

    pub fn apply(&mut self, ops: &[Op]) {
        for op in ops {
            self.apply_one(op);
        }
        let placed: usize = self.children.values().map(Vec::len).sum();
        assert_eq!(placed, self.nodes.len(), "every node has its place");
    }

    fn apply_one(&mut self, op: &Op) {
        match op.clone() {
            Op::Create { id, kind } => {
                let record = NodeRecord {
                    id,
                    kind,
                    parent: None,
                    props: BTreeMap::new(),
                    binding_gen: BindingGen::default(),
                    events: EventSet::default(),
                    rect: PxRect::default(),
                    content: None,
                    measure_rev: None,
                };
                assert!(self.nodes.insert(id, record).is_none(), "{id:?} is new");
            }
            Op::Set { id, props } => self.node(id).props.extend(props),
            Op::SetText { id, prop, text } => {
                self.node(id)
                    .props
                    .insert(prop, perigee_types::PropValue::Str(text));
            }
            Op::Reset { id, prop } => {
                let removed = self.node(id).props.remove(&prop);
                assert!(removed.is_some(), "{id:?} has {prop:?}");
            }
            Op::Insert { parent, id, index } => {
                assert!(!self.is_placed(id), "{id:?} isn't placed yet");
                self.insert(parent, id, index);
            }
            Op::Move { parent, id, index } => {
                assert!(self.is_placed(id), "{id:?} is placed");
                self.detach(id);
                self.insert(parent, id, index);
            }
            Op::Remove { id } => {
                self.detach(id);
                let mut doomed = vec![id];
                while let Some(id) = doomed.pop() {
                    assert!(self.nodes.remove(&id).is_some(), "{id:?} exists");
                    doomed.extend(self.children.remove(&id).unwrap_or_default());
                }
            }
            Op::Bind {
                id,
                binding_gen,
                events,
            } => {
                let node = self.node(id);
                assert!(binding_gen > node.binding_gen, "generations only grow");
                (node.binding_gen, node.events) = (binding_gen, events);
            }
            Op::Place {
                id,
                rect,
                content,
                measure_rev,
            } => {
                let node = self.node(id);
                (node.rect, node.content, node.measure_rev) = (rect, content, measure_rev);
            }
            Op::ShiftChildren {
                parent,
                start,
                count,
                dx,
                dy,
            } => {
                let ids: Vec<NodeId> = {
                    let list = self.children.get(&parent).expect("parent has children");
                    let s = start as usize;
                    let e = s + count as usize;
                    assert!(e <= list.len(), "shift range out of bounds");
                    list[s..e].to_vec()
                };
                for id in ids {
                    let node = self.node(id);
                    node.rect.x += dx;
                    node.rect.y += dy;
                }
            }
        }
    }

    fn is_placed(&self, id: NodeId) -> bool {
        self.children.values().any(|list| list.contains(&id))
    }

    fn detach(&mut self, id: NodeId) {
        let lists = self.children.values_mut();
        let list = lists.into_iter().find(|list| list.contains(&id));
        list.expect("it has a place").retain(|child| *child != id);
    }

    fn insert(&mut self, parent: NodeId, id: NodeId, index: u32) {
        let mut above = Some(parent);
        while let Some(node) = above.filter(|node| *node != SURFACE) {
            assert_ne!(node, id, "a node never contains itself");
            above = self.node(node).parent;
        }
        let parent = Some(parent).filter(|parent| *parent != SURFACE);
        self.node(id).parent = parent;
        self.children_of(parent).insert(index as usize, id);
    }

    /// In the same order as a snapshot.
    pub fn records(&self) -> Vec<NodeRecord> {
        let none = Vec::new();
        let children = |id: NodeId| self.children.get(&id).unwrap_or(&none).iter().rev();
        let mut records = Vec::new();
        let mut next: Vec<_> = children(SURFACE).collect();
        while let Some(id) = next.pop() {
            records.push(self.nodes[id].clone());
            next.extend(children(*id));
        }
        records
    }
}
