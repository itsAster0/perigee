//! Compares the tree with how it was before the transaction.

use std::collections::BTreeSet;

use perigee_types::NodeId;
use perigee_types::schema::{Effect, PropSet};
use perigee_types::wire::{Changes, DirtySet, Op};

use crate::transaction::{Before, Txn};
use crate::tree::{Node, SURFACE};
use crate::{FastMap, FastSet};

/// Child lists as the renderer has them, while operations are added.
type Seen = FastMap<NodeId, Vec<NodeId>>;

impl Txn<'_> {
    /// Nodes that aren't attached to the surface stay out of it until they are. From then on
    /// they stay attached until they are removed.
    pub(crate) fn changes(&mut self) -> Changes {
        // Replacements produce at most one operation each. Avoid growing the
        // buffer repeatedly on bulk updates or reserving for whole removed subtrees.
        let replacements = self
            .before
            .values()
            .filter(|v| matches!(v, Before::Replaced(..)))
            .count();
        let mut ops = Vec::with_capacity(replacements);
        let mut geometry = BTreeSet::new();

        let mut parents = Vec::new();
        let mut seen = Seen::default();
        for (id, before) in &self.before {
            let before = match before {
                Before::Replaced(prop, old) => {
                    let now = &self.tree.nodes[id];
                    let value = now.props.get(prop).expect("changed property");
                    if now.published && value != old {
                        ops.push(match value {
                            perigee_types::PropValue::Str(text) => Op::SetText {
                                id: *id,
                                prop: *prop,
                                text: text.clone(),
                            },
                            _ => Op::Set {
                                id: *id,
                                props: [(*prop, value.clone())].into(),
                            },
                        });
                        if self
                            .tree
                            .components
                            .get(now.kind)
                            .and_then(|spec| spec.prop(*prop))
                            .is_none_or(|spec| spec.effect == Effect::Geometry)
                        {
                            geometry.insert(*id);
                        }
                    }
                    continue;
                }
                Before::Full(node) if node.published => node,
                _ => continue,
            };
            if let Some(now) = self.tree.nodes.get(id) {
                self.update(*id, before, now, &mut ops, &mut geometry);
                if before.children != now.children {
                    seen.insert(*id, before.children.to_vec());
                    parents.push(*id);
                }
            }
        }
        self.publish(&mut parents, &mut ops, &mut geometry);

        // From the top, so that a node never goes into one that is still inside it.
        parents.sort_by_cached_key(|id| (self.depth(*id), *id));
        for parent in parents {
            self.arrange(parent, &mut seen, &mut ops);
            geometry.insert(parent);
        }
        for (id, before) in &self.before {
            let gone = |id: &NodeId| !self.tree.nodes.contains_key(id);
            if let Before::Full(Node {
                published: true,
                parent: Some(parent),
                ..
            }) = before
                && gone(id)
                && !gone(parent)
            {
                ops.push(Op::Remove { id: *id });
            }
        }
        geometry.remove(&SURFACE);
        Changes {
            ops,
            dirty: DirtySet { geometry },
        }
    }

    fn update(
        &self,
        id: NodeId,
        before: &Node,
        now: &Node,
        ops: &mut Vec<Op>,
        geometry: &mut BTreeSet<NodeId>,
    ) {
        let mut moves = false;
        let spec = self.tree.components.get(now.kind);
        let mut note = |prop| {
            let prop = spec.and_then(|spec| spec.prop(prop));
            moves |= prop.is_none_or(|prop| prop.effect == Effect::Geometry);
        };
        let mut single_text: Option<(perigee_types::PropId, &str)> = None;
        let mut props: Option<PropSet> = None;
        for (prop, value) in now.props.iter() {
            if before.props.get(prop) != Some(value) {
                note(*prop);
                if props.is_none()
                    && single_text.is_none()
                    && let perigee_types::PropValue::Str(text) = value
                {
                    single_text = Some((*prop, text.as_str()));
                } else {
                    let map = props.get_or_insert_with(|| {
                        let mut m = PropSet::new();
                        if let Some((prev_prop, prev_text)) = single_text.take() {
                            m.insert(
                                prev_prop,
                                perigee_types::PropValue::Str(prev_text.to_owned()),
                            );
                        }
                        m
                    });
                    map.insert(*prop, value.clone());
                }
            }
        }
        if let Some((prop, text)) = single_text {
            ops.push(Op::SetText {
                id,
                prop,
                text: text.to_owned(),
            });
        } else if let Some(props) = props {
            ops.push(Op::Set { id, props });
        }
        for (prop, _) in before.props.iter() {
            if !now.props.contains_key(prop) {
                note(*prop);
                ops.push(Op::Reset { id, prop: *prop });
            }
        }
        if before.binding_gen != now.binding_gen {
            ops.push(bind(id, now));
        }
        if moves {
            geometry.insert(id);
        }
    }

    /// Creates every node that came into view. Their children are arranged like all others.
    fn publish(
        &mut self,
        parents: &mut Vec<NodeId>,
        ops: &mut Vec<Op>,
        geometry: &mut BTreeSet<NodeId>,
    ) {
        let nodes = &mut self.tree.nodes;
        let mut next: Vec<NodeId> = (parents.iter())
            .flat_map(|id| nodes[id].children.iter().copied())
            .collect();
        next.reverse();
        while let Some(id) = next.pop() {
            let node = nodes.get_mut(&id).expect("children exist");
            if node.published {
                continue;
            }
            node.published = true;
            let kind = node.kind;
            ops.push(Op::Create { id, kind });
            if node.props.len() == 1
                && let Some((&prop, perigee_types::PropValue::Str(text))) = node.props.iter().next()
            {
                ops.push(Op::SetText {
                    id,
                    prop,
                    text: text.clone(),
                });
            } else if !node.props.is_empty() {
                let props = node.props.to_map();
                ops.push(Op::Set { id, props });
            }
            if node.binding_gen.0 > 0 {
                ops.push(bind(id, node));
            }
            geometry.insert(id);
            if !node.children.is_empty() {
                parents.push(id);
                next.extend(node.children.iter().rev());
            }
        }
    }

    fn depth(&self, mut id: NodeId) -> usize {
        let mut depth = 0;
        while let Some(parent) = self.tree.nodes[&id].parent {
            id = parent;
            depth += 1;
        }
        depth
    }

    /// Moves as few children as possible. Those that are gone stay in between until the end.
    fn arrange(&self, parent: NodeId, seen: &mut Seen, ops: &mut Vec<Op>) {
        let goal = &self.tree.nodes[&parent].children;
        let mut now = seen.remove(&parent).unwrap_or_default();
        if now.is_empty() {
            // Fast path for newly populated parents (initial mount / new container):
            // emit sequential inserts/moves with zero HashMap / LIS overhead.
            let mut inserted = Vec::with_capacity(goal.len());
            for (at, &id) in goal.iter().enumerate() {
                let moved = self.leave(id, parent, seen);
                inserted.push(id);
                let index = at as u32;
                ops.push(if moved {
                    Op::Move { parent, id, index }
                } else {
                    Op::Insert { parent, id, index }
                });
            }
            seen.insert(parent, inserted);
            return;
        }
        let mut places: FastMap<NodeId, usize> =
            FastMap::with_capacity_and_hasher(now.len(), Default::default());
        for (at, &id) in now.iter().enumerate() {
            places.insert(id, at);
        }
        let stay = longest_run(goal, &places);
        // Where the next child belongs.
        let mut at = 0;
        for &id in goal.iter() {
            if stay.contains(&id) {
                while now[at] != id {
                    at += 1;
                }
            } else {
                let moved = if places.contains_key(&id) {
                    let old = now.iter().position(|child| *child == id);
                    let old = old.expect("it was listed above");
                    now.remove(old);
                    at -= usize::from(old < at);
                    true
                } else {
                    self.leave(id, parent, seen)
                };
                now.insert(at, id);
                let index = at as u32;
                ops.push(if moved {
                    Op::Move { parent, id, index }
                } else {
                    Op::Insert { parent, id, index }
                });
            }
            at += 1;
        }
        seen.insert(parent, now);
    }

    /// Takes a node out of its former parent, if the renderer has it.
    fn leave(&self, id: NodeId, to: NodeId, seen: &mut Seen) -> bool {
        let Some(Before::Full(before)) = self.before.get(&id) else {
            return false;
        };
        let Some(old) = before.parent.filter(|old| before.published && *old != to) else {
            return false;
        };
        if let Some(children) = seen.get_mut(&old) {
            children.retain(|child| *child != id);
        }
        true
    }
}

fn bind(id: NodeId, node: &Node) -> Op {
    Op::Bind {
        id,
        binding_gen: node.binding_gen,
        events: node.events,
    }
}

/// The most children that can stay because they are already in the right order.
fn longest_run(goal: &[NodeId], places: &FastMap<NodeId, usize>) -> FastSet<NodeId> {
    let old: Vec<(NodeId, usize)> = (goal.iter())
        .filter_map(|id| Some((*id, *places.get(id)?)))
        .collect();
    // For each length, the run that ends earliest. Each entry links back to the one before it.
    let mut ends: Vec<usize> = Vec::new();
    let mut back: Vec<Option<usize>> = Vec::with_capacity(old.len());
    for (index, (_, place)) in old.iter().enumerate() {
        let length = ends.partition_point(|end| old[*end].1 < *place);
        back.push(length.checked_sub(1).map(|shorter| ends[shorter]));
        if length == ends.len() {
            ends.push(index);
        } else {
            ends[length] = index;
        }
    }
    let mut run = FastSet::with_capacity_and_hasher(ends.len(), Default::default());
    let mut next = ends.last().copied();
    while let Some(index) = next {
        run.insert(old[index].0);
        next = back[index];
    }
    run
}
