//! A Taffy node for every attached UI node, and the rectangles the renderer has.

use std::collections::BTreeSet;
use std::sync::Arc;

use perigee_types::env::Metrics;
use perigee_types::geometry::Edges;
use perigee_types::schema::{
    ComponentTable, ContainerFrame, Effect, Kind, Measure, RoleSource, StoredProps, TextRecipe,
    TextRole,
};
use perigee_types::text::{
    Finite, MeasureError, MetricSpan, MetricsKey, TextContent, TextDirection, TextPort, TextStyle,
    TextWidth,
};
use perigee_types::wire::{Changes, MAX_TEXT_BATCH, NodeRecord, Op};
use perigee_types::{
    ComponentId, Env, MeasureRev, MemoryPressure, NodeId, PropId, PropValue, PxRect,
};
use taffy::prelude::{AlignItems, Dimension, FlexDirection, Size, Style, TaffyMaxContent};

use crate::cache::{CacheLimits, Measured, TextCache};
use crate::measure::{Content, Island, Leaf, LeafKind, Measurer, Text, TextKey};
use crate::snap::Edge;
use crate::style::{Flow, Parent, Props};
use crate::{
    FastMap, FastSet, IslandOutcome, IslandReport, LayoutFault, MAX_ISLAND_PX, Recovery, Stats,
    snap,
};

type Taffy = taffy::TaffyTree<Leaf>;
type Result<T> = std::result::Result<T, LayoutFault>;

const PASSES: usize = 2;

// Leave a little room for incremental inserts, counting the synthetic surface too.
fn initial_capacity(ops: &[Op]) -> Option<usize> {
    let nodes = ops
        .iter()
        .filter(|op| matches!(op, Op::Create { .. }))
        .count();
    (nodes >= 32).then(|| nodes + nodes.div_ceil(16) + 1)
}

enum Settled {
    Yes,
    No,
    /// Some text was narrower than its parent had been told.
    Capped,
}

struct Node {
    taffy: taffy::NodeId,
    kind: ComponentId,
    /// Only what can move or resize something.
    props: StoredProps,
    parent: NodeId,
    children: Vec<NodeId>,
    placed: Option<Placed>,
    flow: Option<Flow>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Placed {
    rect: PxRect,
    content: Option<(i32, i32)>,
    measure_rev: Option<MeasureRev>,
}

#[derive(Clone, Copy, Default)]
struct Axis {
    start: f64,
    start_px: i32,
    end: Edge,
    /// Where the next child may begin: here, or at the end of the previous one.
    last: Edge,
}
impl Axis {
    fn child(&self, location: f32, size: f32) -> Result<Self> {
        let start = self.start + f64::from(location);
        let first = Edge::touching(start, self.last)?;
        // All of a tiny parent minus its padding can be less than nothing.
        let size = f64::from(size.max(0.0));
        let end = if size.fract() == 0.0 {
            // Text never loses a pixel, because its last line could go with it.
            first.plus(size)?
        } else {
            Edge::touching(start + size, self.end)?
        };
        Ok(Self {
            start,
            start_px: first.px,
            end,
            last: first,
        })
    }
}
struct Above {
    x: Axis,
    y: Axis,
    /// Its place in the result, if it scrolls.
    scroll: Option<usize>,
}

/// Lists that every pass fills again.
#[derive(Default)]
struct Scratch {
    places: Vec<Spot>,
    above: Vec<Above>,
    next: Vec<(NodeId, usize)>,
}

impl Scratch {
    /// Gives back what a much larger screen needed.
    fn trim(&mut self) {
        let keep = (self.places.len() * 2).max(256);
        self.places.shrink_to(keep);
        self.above.shrink_to(keep);
        self.next.shrink_to(keep);
    }
}

/// Where one node goes in a pass, with what the later steps would look up again.
struct Spot {
    id: NodeId,
    taffy: taffy::NodeId,
    place: Placed,
    text: bool,
    /// Differs from the last published place, or may still come to.
    moved: bool,
}

/// The part of the environment that layout depends on.
#[derive(Clone, Debug, PartialEq)]
struct Surroundings {
    area: PxRect,
    density: f32,
    key: Arc<MetricsKey>,
    metrics: Arc<Metrics>,
}

pub struct Layout {
    components: Arc<ComponentTable>,
    taffy: Taffy,
    surface: taffy::NodeId,
    roots: Vec<NodeId>,
    nodes: FastMap<NodeId, Node>,
    /// Live island nodes (allows O(1) early-out in `propagate_to_islands` when empty).
    islands: BTreeSet<NodeId>,
    /// Window overlays occupy a child slot in the UI tree but not in their Taffy parent.
    window_modals: BTreeSet<NodeId>,
    /// Only framed containers with an edge-to-edge property can affect the viewport.
    edge_candidates: BTreeSet<NodeId>,
    /// Their styles have to be built again.
    pending: BTreeSet<NodeId>,
    /// Islands whose external constraints (ancestor geometry or surface area) changed.
    invalidated_islands: BTreeSet<NodeId>,
    /// Islands without any size.
    waiting: BTreeSet<NodeId>,
    /// Texts with a `cap` from the last update.
    capped: BTreeSet<NodeId>,
    /// Text leaves whose content or width constraints changed since the last measurement batch.
    dirty_texts: BTreeSet<NodeId>,
    /// Definite-width text leaves whose content changed without style/structural changes; if
    /// re-measuring at their existing box width produces identical height and baselines, Taffy
    /// layout can be skipped completely.
    deferred_text_checks: Vec<(NodeId, i32, Measured)>,
    /// Active provider selection ID included in `MetricsKey`.
    selection: u64,
    /// Monotonic counter for island `MeasureRev`.
    next_measure_rev: u64,
    now: Option<Surroundings>,
    /// What the rectangles in `placed` were made for.
    placed_for: Option<Surroundings>,
    /// The last attempt failed, so even an unchanged tree has something to publish.
    failed: bool,
    cache: TextCache,
    stats: Stats,
    scratch: Scratch,
}

impl Layout {
    pub fn new(components: Arc<ComponentTable>, limits: CacheLimits) -> Self {
        let mut taffy = Taffy::with_capacity(1);
        taffy.disable_rounding();
        let surface = (taffy.new_leaf(Style::default())).expect("Taffy never refuses a new node");
        Self {
            components,
            taffy,
            surface,
            roots: Vec::new(),
            nodes: FastMap::default(),
            islands: BTreeSet::new(),
            window_modals: BTreeSet::new(),
            edge_candidates: BTreeSet::new(),
            pending: BTreeSet::new(),
            invalidated_islands: BTreeSet::new(),
            waiting: BTreeSet::new(),
            capped: BTreeSet::new(),
            dirty_texts: BTreeSet::new(),
            deferred_text_checks: Vec::new(),
            selection: 0,
            next_measure_rev: 0,
            now: None,
            placed_for: None,
            failed: false,
            cache: TextCache::new(limits),
            stats: Stats::default(),
            scratch: Scratch::default(),
        }
    }

    /// Sets the active provider selection ID used in [`MetricsKey`] to isolate caches across
    /// provider swaps even when control metric sizes match.
    pub fn set_selection(&mut self, selection: u64) {
        self.selection = selection;
    }

    pub fn selection(&self) -> u64 {
        self.selection
    }

    /// Current measurement revision for an island node, or `None` for non-islands / unknown nodes.
    pub fn island_measure_rev(&self, id: NodeId) -> Option<MeasureRev> {
        let node = self.nodes.get(&id)?;
        let leaf = self.taffy.get_node_context(node.taffy)?;
        match &leaf.kind {
            LeafKind::Island(island) => Some(island.measure_rev),
            _ => None,
        }
    }

    fn mint_measure_rev(&mut self) -> MeasureRev {
        self.next_measure_rev += 1;
        MeasureRev(self.next_measure_rev)
    }

    fn is_island(&self, kind: ComponentId) -> bool {
        self.components
            .get(kind)
            .is_some_and(|spec| matches!(spec.measure, Measure::Island(_)))
    }

    /// True for full-window modal overlays (`@perigee/sheet`, `@perigee/dialog`) that always size
    /// and present against the root surface viewport even when nested inside a smaller parent or
    /// another modal.
    fn is_window_modal(&self, kind: ComponentId) -> bool {
        self.components.get(kind).is_some_and(|spec| {
            matches!(spec.measure, Measure::Overlay)
                && matches!(spec.name.as_ref(), "@perigee/sheet" | "@perigee/dialog")
        })
    }

    /// Computes the horizontal content width in physical pixels for `@perigee/dialog`, matching
    /// `PerigeeDialogView` on Android and iOS (`cardW = min(clamp(w - 48dp, 240dp, 560dp), w - 32dp)`,
    /// `contentW = clamp(cardW - 48dp, 0, 512dp)`).
    fn dialog_content_width_px(viewport_w_px: i32, density: f32) -> i32 {
        if viewport_w_px <= 0 || !density.is_finite() || density <= 0.0 {
            return 0;
        }
        let d = f64::from(density);
        let w_dp = f64::from(viewport_w_px) / d;
        let max_w = (w_dp - 48.0).clamp(240.0, 560.0);
        let card_w = max_w.min((w_dp - 32.0).max(0.0));
        let content_w_dp = (card_w - 48.0).clamp(0.0, 512.0);
        snap::nearest(content_w_dp * d).clamp(0, viewport_w_px)
    }

    /// Returns a `Place` for every rectangle that changed, parents first. The changes count as
    /// taken even after a fault, so never pass them again.
    pub fn apply(&mut self, changes: &Changes, env: &Env, text: &dyn TextPort) -> Result<Vec<Op>> {
        let result = self.update(changes, env, text);
        self.failed = result.is_err();
        if result.is_ok() {
            self.placed_for.clone_from(&self.now);
        }
        result
    }

    fn update(&mut self, changes: &Changes, env: &Env, text: &dyn TextPort) -> Result<Vec<Op>> {
        // Only replace the pristine tree. Subsequent turns keep node IDs, styles and caches.
        if self.now.is_none()
            && self.nodes.is_empty()
            && let Some(capacity) = initial_capacity(&changes.ops)
        {
            let mut taffy = Taffy::with_capacity(capacity);
            taffy.disable_rounding();
            self.surface = taffy.new_leaf(Style::default()).expect("new surface");
            self.taffy = taffy;
        }
        for op in &changes.ops {
            self.change(op)?;
        }
        let known = |id: &&NodeId| self.nodes.contains_key(id);
        self.pending
            .extend(changes.dirty.geometry.iter().filter(known));
        self.surround(env);
        self.restyle()?;
        self.check_deferred_texts(text)?;
        if let Some(island) = self.waiting.first() {
            return Err(LayoutFault::AwaitingIsland(*island));
        }
        let clean = !self.failed && !self.taffy.dirty(self.surface).unwrap_or(true);
        if clean || self.roots.is_empty() {
            return Ok(Vec::new());
        }
        self.uncap();
        self.pre_measure(text)?;
        let mut left = PASSES;
        let mut may_cap = true;
        while left > 0 {
            self.compute(text)?;
            let mut scratch = std::mem::take(&mut self.scratch);
            let done = self.place(&mut scratch, text, may_cap);
            scratch.trim();
            self.scratch = scratch;
            let (settled, ops) = done?;
            match settled {
                Settled::Yes => return Ok(ops),
                // Comes on top of the passes, once.
                Settled::Capped => may_cap = false,
                Settled::No => left -= 1,
            }
        }
        Err(LayoutFault::NoConvergence)
    }

    fn node(&self, id: NodeId) -> Result<&Node> {
        self.nodes.get(&id).ok_or(LayoutFault::UnknownNode(id))
    }

    fn node_mut(&mut self, id: NodeId) -> Result<&mut Node> {
        self.nodes.get_mut(&id).ok_or(LayoutFault::UnknownNode(id))
    }

    fn change(&mut self, op: &Op) -> Result<()> {
        match op {
            Op::Create { id, kind } => {
                let spec = self
                    .components
                    .get(*kind)
                    .ok_or(LayoutFault::UnknownNode(*id))?;
                if self.nodes.contains_key(id) {
                    return Err(LayoutFault::UnknownNode(*id));
                }
                let taffy = self.taffy.new_leaf(Style::default());
                let node = Node {
                    taffy: taffy.expect("Taffy never refuses a new node"),
                    kind: *kind,
                    props: StoredProps::default(),
                    parent: NodeId::SURFACE,
                    children: Vec::new(),
                    placed: None,
                    flow: None,
                };
                if self.is_island(*kind) {
                    self.islands.insert(*id);
                }
                if self.is_window_modal(*kind) {
                    self.window_modals.insert(*id);
                }
                if matches!(&spec.measure, Measure::FramedContainer(frame) if frame.edge_to_edge.is_some())
                {
                    self.edge_candidates.insert(*id);
                }
                self.nodes.insert(*id, node);
                self.pending.insert(*id);
            }
            Op::Set { id, props } => {
                let node = self
                    .nodes
                    .get_mut(id)
                    .ok_or(LayoutFault::UnknownNode(*id))?;
                let spec = self.components.get(node.kind);
                let moves = |prop: &PropId| {
                    let prop = spec.and_then(|spec| spec.prop(*prop));
                    prop.is_none_or(|prop| prop.effect == Effect::Geometry)
                };
                let moving = props.iter().filter(|(prop, _)| moves(prop));
                for (prop, value) in moving {
                    node.props.insert(*prop, value.clone());
                }
            }
            Op::SetText { id, prop, text } => {
                let node = self
                    .nodes
                    .get_mut(id)
                    .ok_or(LayoutFault::UnknownNode(*id))?;
                let spec = self.components.get(node.kind);
                let moves = spec
                    .and_then(|spec| spec.prop(*prop))
                    .is_none_or(|p| p.effect == Effect::Geometry);
                if moves {
                    // Reuse the buffer for edits of similar size, but release large old bodies.
                    match node.props.get_mut(prop) {
                        Some(PropValue::Str(previous))
                            if previous.capacity() <= text.len().saturating_mul(2) =>
                        {
                            previous.clone_from(text);
                        }
                        _ => {
                            node.props.insert(*prop, PropValue::Str(text.clone()));
                        }
                    }
                }
            }
            Op::Reset { id, prop } => {
                self.node_mut(*id)?.props.remove(prop);
            }
            Op::Insert { parent, id, index } => self.attach(*parent, *id, *index)?,
            Op::Move { parent, id, index } => {
                self.detach(*id)?;
                self.attach(*parent, *id, *index)?;
            }
            Op::Remove { id } => {
                self.detach(*id)?;
                self.drop_branch(*id);
            }
            Op::Bind { .. } | Op::Place { .. } | Op::ShiftChildren { .. } => {}
        }
        Ok(())
    }

    /// The Taffy node and the list of children.
    fn parent(&mut self, id: NodeId) -> Result<(taffy::NodeId, &mut Vec<NodeId>)> {
        if id == NodeId::SURFACE {
            return Ok((self.surface, &mut self.roots));
        }
        let node = self.node_mut(id)?;
        Ok((node.taffy, &mut node.children))
    }

    fn attach(&mut self, parent: NodeId, id: NodeId, index: u32) -> Result<()> {
        let (child, is_modal) = {
            let node = self.node(id)?;
            (node.taffy, self.is_window_modal(node.kind))
        };
        let index = index as usize;
        if is_modal {
            let (_, children) = self.parent(parent)?;
            if index > children.len() {
                return Err(LayoutFault::UnknownNode(id));
            }
            children.insert(index, id);
            self.taffy
                .add_child(self.surface, child)
                .expect("surface accepts portaled modal");
        } else {
            let taffy_index = {
                let children: &[NodeId] = if parent == NodeId::SURFACE {
                    &self.roots
                } else {
                    &self.node(parent)?.children
                };
                if index > children.len() {
                    return Err(LayoutFault::UnknownNode(id));
                }
                if self.window_modals.is_empty() {
                    index
                } else {
                    children[..index]
                        .iter()
                        .filter(|c| !self.window_modals.contains(c))
                        .count()
                }
            };
            let (above, children) = self.parent(parent)?;
            children.insert(index, id);
            (self.taffy.insert_child_at_index(above, taffy_index, child))
                .expect("the lists are the same");
        }
        self.node_mut(id)?.parent = parent;
        // Its style depends on the parent.
        self.pending.insert(id);
        Ok(())
    }

    fn detach(&mut self, id: NodeId) -> Result<()> {
        let (parent, child, is_modal) = {
            let node = self.node(id)?;
            (node.parent, node.taffy, self.is_window_modal(node.kind))
        };
        let (above, children) = self.parent(parent)?;
        let at = children.iter().position(|child| *child == id);
        children.remove(at.ok_or(LayoutFault::UnknownNode(id))?);
        let taffy_parent = if is_modal { self.surface } else { above };
        (self.taffy.remove_child(taffy_parent, child)).expect("the lists are the same");
        Ok(())
    }

    /// Taffy forgets only the node it is given, so every node below has to be named too.
    fn drop_branch(&mut self, id: NodeId) {
        let mut doomed = vec![id];
        while let Some(cur) = doomed.pop() {
            self.pending.remove(&cur);
            self.islands.remove(&cur);
            self.window_modals.remove(&cur);
            self.edge_candidates.remove(&cur);
            self.invalidated_islands.remove(&cur);
            self.waiting.remove(&cur);
            self.capped.remove(&cur);
            self.dirty_texts.remove(&cur);
            if let Some(node) = self.nodes.remove(&cur) {
                // Descendant window modals were attached directly to `self.surface` in Taffy.
                if cur != id && self.is_window_modal(node.kind) {
                    let _ = self.taffy.remove_child(self.surface, node.taffy);
                }
                doomed.extend(node.children);
                (self.taffy.remove(node.taffy)).expect("every node has its own in Taffy");
            }
        }
    }

    fn has_edge_to_edge(&self) -> bool {
        self.edge_candidates.iter().any(|id| {
            let node = &self.nodes[id];
            let Some(spec) = self.components.get(node.kind) else {
                return false;
            };
            let Measure::FramedContainer(frame) = &spec.measure else {
                return false;
            };
            let Some(prop_id) = frame.edge_to_edge else {
                return false;
            };
            let value = node
                .props
                .get(&prop_id)
                .or_else(|| spec.prop(prop_id).and_then(|p| p.default.as_ref()));
            matches!(value, Some(PropValue::Bool(true)))
        })
    }

    fn surround(&mut self, env: &Env) {
        let (insets, (width, height)) = (env.insets_px, env.viewport_px);
        let edge_to_edge = self.has_edge_to_edge();
        let area = if edge_to_edge {
            PxRect {
                x: 0,
                y: 0,
                w: width.max(0),
                h: height.max(0),
            }
        } else {
            PxRect {
                x: insets.start,
                y: insets.top,
                w: (width
                    .saturating_sub(insets.start)
                    .saturating_sub(insets.end))
                .max(0),
                h: (height
                    .saturating_sub(insets.top)
                    .saturating_sub(insets.bottom))
                .max(0),
            }
        };
        if let Some(current) = &self.now
            && current.area == area
            && current.density == env.density
            && current.key.density == Finite::from(env.density)
            && current.key.font_scale == Finite::from(env.font_scale)
            && current.key.font_rev == env.font_rev
            && current.key.generation == env.metrics.generation
            && current.key.rtl == env.rtl
            && current.key.selection == self.selection
            && current.key.locale == env.locale
            && (Arc::ptr_eq(&current.metrics, &env.metrics) || current.metrics == env.metrics)
        {
            return;
        }
        let key = MetricsKey {
            density: env.density.into(),
            font_scale: env.font_scale.into(),
            font_rev: env.font_rev,
            generation: env.metrics.generation,
            locale: env.locale.clone(),
            rtl: env.rtl,
            selection: self.selection,
        };
        let same_key = (self.now.as_ref()).filter(|now| *now.key == key);
        let now = Surroundings {
            area,
            density: env.density,
            key: same_key.map_or_else(|| Arc::new(key), |now| now.key.clone()),
            metrics: env.metrics.clone(),
        };
        let before = self.now.replace(now);
        let now = self.now.as_ref().expect("it was just set");
        let area_changed = before.as_ref().map(|before| before.area) != Some(now.area);
        if area_changed {
            let style = Style {
                size: Size {
                    width: Dimension::length(now.area.w as f32),
                    height: Dimension::length(now.area.h as f32),
                },
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::STRETCH,
                ..Style::default()
            };
            (self.taffy.set_style(self.surface, style)).expect("the surface always exists");
            if before.is_some() {
                if !self.islands.is_empty() {
                    self.invalidated_islands
                        .extend(self.islands.iter().copied());
                    self.pending.extend(self.islands.iter().copied());
                }
                let dialogs: Vec<NodeId> = self
                    .nodes
                    .iter()
                    .filter(|(_, node)| {
                        self.components
                            .get(node.kind)
                            .is_some_and(|spec| spec.name.as_ref() == "@perigee/dialog")
                    })
                    .map(|(id, _)| *id)
                    .collect();
                self.pending.extend(dialogs);
                let texts: Vec<NodeId> = self
                    .nodes
                    .iter()
                    .filter(|(_, node)| {
                        self.taffy
                            .get_node_context(node.taffy)
                            .is_some_and(|leaf| matches!(leaf.kind, LeafKind::Text(_)))
                    })
                    .map(|(id, _)| *id)
                    .collect();
                self.dirty_texts.extend(texts);
            }
        }
        let same = before.is_some_and(|before| {
            before.density == now.density
                && before.key == now.key
                && (Arc::ptr_eq(&before.metrics, &now.metrics) || before.metrics == now.metrics)
        });
        if !same {
            self.pending.extend(self.nodes.keys());
        }
    }

    /// Propagates geometry changes on ancestor nodes to descendant island nodes so their
    /// measurement revisions advance when ancestor layout constraints change.
    fn propagate_to_islands(&mut self) {
        if self.islands.is_empty() || self.pending.is_empty() {
            return;
        }
        let mut affected = Vec::new();
        for &island in &self.islands {
            let mut cur = self.nodes.get(&island).map(|n| n.parent);
            while let Some(parent) = cur {
                if parent == NodeId::SURFACE {
                    break;
                }
                if self.pending.contains(&parent) {
                    affected.push(island);
                    break;
                }
                cur = self.nodes.get(&parent).map(|n| n.parent);
            }
        }
        self.invalidated_islands.extend(affected.iter().copied());
        self.pending.extend(affected);
    }

    /// Passes only real differences to Taffy, which keeps everything else it knows.
    fn restyle(&mut self) -> Result<()> {
        self.propagate_to_islands();
        let mut first = None;
        let mut left = BTreeSet::new();
        while let Some(id) = self.pending.pop_first() {
            if let Err(fault) = self.restyle_one(id) {
                first.get_or_insert(fault);
                left.insert(id);
            }
        }
        self.pending = left;
        first.map_or(Ok(()), Err)
    }

    fn restyle_one(&mut self, id: NodeId) -> Result<()> {
        let now = self.now.as_ref().expect("the surroundings come first");
        let node = self.nodes.get(&id).ok_or(LayoutFault::UnknownNode(id))?;
        let spec = self
            .components
            .get(node.kind)
            .ok_or(LayoutFault::UnknownNode(id))?;
        let props = Props {
            spec,
            set: &node.props,
            density: now.density,
        };
        let parent = match self.nodes.get(&node.parent) {
            Some(above) => {
                let spec = self.components.get(above.kind);
                let spec = spec.ok_or(LayoutFault::UnknownNode(node.parent))?;
                let set = &above.props;
                Parent::Node(Props { set, spec, ..props }.flow())
            }
            None => Parent::Surface,
        };
        let controls = Controls { id, now };
        let (taffy, flow, node_parent) = (node.taffy, props.flow(), node.parent);
        let (leaf, frame) = match &spec.measure {
            Measure::Container | Measure::Scroll { .. } => (None, Edges::default()),
            Measure::Overlay => {
                let frame = if spec.name.as_ref() == "@perigee/dialog" {
                    let content_w = Self::dialog_content_width_px(now.area.w, now.density);
                    Edges {
                        start: 0,
                        top: 0,
                        end: (now.area.w - content_w).max(0),
                        bottom: 0,
                    }
                } else {
                    Edges::default()
                };
                (None, frame)
            }
            Measure::FramedContainer(frame) => (None, controls.container_frame(&props, frame)?),
            Measure::Fixed(metric) => {
                let size = controls.find(metric)?.min;
                let (width, height) = (size.0 as f32, size.1 as f32);
                (Some(LeafKind::Sized(width, height)), Edges::default())
            }
            Measure::FixedBy { metric, by } => {
                let choice = match props.spec.prop(*by).map(|p| &p.kind) {
                    Some(Kind::Choice(names)) => names.get(usize::from(props.choice(*by))),
                    _ => None,
                };
                // A narrower metric such as `slider.large` wins when the host has one.
                let narrow = choice.map(|choice| format!("{metric}.{choice}"));
                let size = match narrow {
                    Some(narrow) if now.metrics.controls.contains_key(narrow.as_str()) => {
                        controls.find(&narrow)?.min
                    }
                    _ => controls.find(metric)?.min,
                };
                let (width, height) = (size.0 as f32, size.1 as f32);
                (Some(LeafKind::Sized(width, height)), Edges::default())
            }
            Measure::FixedProp { metric, size } => {
                let fallback = controls.find(metric)?.min;
                let side_px = props
                    .number(*size)
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .map(|dp| {
                        let scaled = (dp * f64::from(now.density)).clamp(0.0, snap::MAX_PX);
                        snap::nearest(scaled) as f32
                    });
                let (width, height) = match side_px {
                    Some(px) => (px, px),
                    None => (fallback.0 as f32, fallback.1 as f32),
                };
                (Some(LeafKind::Sized(width, height)), Edges::default())
            }
            Measure::Island(estimate) => {
                let px = |length: f32| {
                    let scaled = f64::from(length) * f64::from(now.density);
                    let bounded = if scaled.is_finite() {
                        scaled.clamp(0.0, snap::MAX_PX)
                    } else {
                        0.0
                    };
                    snap::nearest(bounded) as f32
                };
                let style = props.style(parent, Edges::default());
                let new_estimate = estimate.map(|(width, height)| (px(width), px(height)));
                let new_key = now.key.clone();
                let node_props = node.props.clone();
                let forced = self.invalidated_islands.remove(&id);
                let keep = !forced
                    && self
                        .taffy
                        .get_node_context(taffy)
                        .is_some_and(|old| match &old.kind {
                            LeafKind::Island(old_island) => {
                                old_island.key == new_key
                                    && old_island.estimate == new_estimate
                                    && old_island.props == node_props
                                    && *old_island.style == style
                                    && old_island.parent == node_parent
                            }
                            _ => false,
                        });
                let old_style = self.taffy.style(taffy).expect("the node exists");
                if *old_style != style {
                    self.taffy
                        .set_style(taffy, style.clone())
                        .expect("the node exists");
                }
                if !keep {
                    let measure_rev = self.mint_measure_rev();
                    let island = Island {
                        measure_rev,
                        key: new_key,
                        estimate: new_estimate,
                        props: node_props,
                        style: Box::new(style),
                        parent: node_parent,
                        reported: None,
                    };
                    let leaf = Leaf {
                        node: id,
                        kind: LeafKind::Island(island),
                    };
                    (self.taffy.set_node_context(taffy, Some(leaf))).expect("the node exists");
                }
                self.await_island(id, taffy);
                return Ok(());
            }
            Measure::Text(recipe) => {
                let (text, frame) = controls.text(&props, recipe)?;
                (Some(LeafKind::Text(text)), frame)
            }
        };
        let style = props.style(parent, frame);

        // Children of a scrolling node depend on its axis — only re-queue them when flow changes.
        let prev_flow = self.node(id)?.flow;
        if let Some(node) = self.nodes.get_mut(&id) {
            node.flow = Some(flow);
        }
        if flow.scroll.is_some() && prev_flow != Some(flow) {
            let children = self.node(id)?.children.clone();
            self.pending.extend(children);
        }
        let old = self.taffy.style(taffy).expect("the node exists");
        let style_changed = *old != style;
        if style_changed {
            self.taffy.set_style(taffy, style).expect("the node exists");
        }
        if let Some(kind) = leaf {
            match kind {
                LeafKind::Text(new_text) => {
                    let unchanged = self
                        .taffy
                        .get_node_context(taffy)
                        .is_some_and(|old| matches!(&old.kind, LeafKind::Text(t) if t.content == new_text.content && t.min == new_text.min));
                    if !unchanged {
                        // Fast path: if style didn't change and this text leaf has a definite known
                        // box width matching its last layout, update content in-place without marking
                        // Taffy dirty yet; `check_deferred_texts` will measure it in one batch and
                        // skip Taffy completely if height & baselines are unchanged.
                        let can_defer = !style_changed
                            && !self.failed
                            && self.taffy.get_node_context(taffy).is_some_and(|old| {
                                matches!(
                                    &old.kind,
                                    LeafKind::Text(t)
                                        if t.cap.is_none()
                                            && t.min == new_text.min
                                            && t.last.is_some()
                                )
                            });
                        let deferred = if can_defer {
                            let old_last = self.taffy.get_node_context(taffy).and_then(|old| {
                                match &old.kind {
                                    LeafKind::Text(t) => t.last,
                                    _ => None,
                                }
                            });
                            if let Some((old_w, old_measured)) = old_last
                                && self.known_text_width(id, &new_text) == Some(old_w)
                            {
                                if let Some(Leaf {
                                    kind: LeafKind::Text(old_text),
                                    ..
                                }) = self.taffy.get_node_context_mut(taffy)
                                {
                                    old_text.content = new_text.content.clone();
                                    old_text.last = None;
                                    self.deferred_text_checks.push((id, old_w, old_measured));
                                    true
                                } else {
                                    false
                                }
                            } else {
                                false
                            }
                        } else {
                            false
                        };
                        if !deferred {
                            let leaf = Leaf {
                                node: id,
                                kind: LeafKind::Text(new_text),
                            };
                            (self.taffy.set_node_context(taffy, Some(leaf)))
                                .expect("the node exists");
                            self.dirty_texts.insert(id);
                        }
                    } else if style_changed {
                        self.dirty_texts.insert(id);
                    }
                }
                other => {
                    let old = self.taffy.get_node_context(taffy);
                    if !old.is_some_and(|old| old.kind.same(&other)) {
                        let leaf = Leaf {
                            node: id,
                            kind: other,
                        };
                        (self.taffy.set_node_context(taffy, Some(leaf))).expect("the node exists");
                    }
                }
            }
            self.await_island(id, taffy);
        }
        Ok(())
    }

    fn await_island(&mut self, id: NodeId, taffy: taffy::NodeId) {
        let leaf = self.taffy.get_node_context(taffy);
        match leaf.map(|leaf| &leaf.kind) {
            Some(LeafKind::Island(island)) if island.size().is_none() => self.waiting.insert(id),
            _ => self.waiting.remove(&id),
        };
    }

    /// Read-only check of whether an [`IslandReport`] is valid and whether it would change
    /// effective geometry, without mutating layout state.
    pub fn check_island_report(&self, report: &IslandReport) -> IslandOutcome {
        let Some(node) = self.nodes.get(&report.node) else {
            return IslandOutcome::Rejected;
        };
        let leaf = self.taffy.get_node_context(node.taffy);
        let Some(LeafKind::Island(island)) = leaf.map(|leaf| &leaf.kind) else {
            return IslandOutcome::Rejected;
        };
        let newer = island.reported.is_none_or(|(seq, _)| report.seq > seq);
        let fits = |px| (0..=MAX_ISLAND_PX).contains(&px);
        let real = fits(report.size_px.0) && fits(report.size_px.1);
        if !newer || !real || island.key != report.key || island.measure_rev != report.measure_rev {
            return IslandOutcome::Rejected;
        }
        let next = Some((report.size_px.0 as f32, report.size_px.1 as f32));
        if island.size() != next {
            IslandOutcome::Changed
        } else {
            IslandOutcome::Unchanged
        }
    }

    /// Takes a size from native for the next `apply`. Returns whether it was accepted and whether
    /// effective geometry changed.
    pub fn apply_island_report(&mut self, report: &IslandReport) -> IslandOutcome {
        let Some(node) = self.nodes.get(&report.node) else {
            return IslandOutcome::Rejected;
        };
        let taffy = node.taffy;
        let leaf = self.taffy.get_node_context_mut(taffy);
        let Some(LeafKind::Island(island)) = leaf.map(|leaf| &mut leaf.kind) else {
            return IslandOutcome::Rejected;
        };
        let newer = island.reported.is_none_or(|(seq, _)| report.seq > seq);
        let fits = |px| (0..=MAX_ISLAND_PX).contains(&px);
        let real = fits(report.size_px.0) && fits(report.size_px.1);
        if !newer || !real || island.key != report.key || island.measure_rev != report.measure_rev {
            return IslandOutcome::Rejected;
        }
        let before = island.size();
        island.reported = Some((report.seq, report.size_px));
        let changed = island.size() != before;
        if changed {
            self.taffy.mark_dirty(taffy).expect("the node exists");
        }
        self.await_island(report.node, taffy);
        if changed {
            IslandOutcome::Changed
        } else {
            IslandOutcome::Unchanged
        }
    }

    /// Takes a size from native for the next `apply`. Returns false for a report that came too
    /// late, or makes no sense.
    pub fn report_island(&mut self, report: &IslandReport) -> bool {
        self.apply_island_report(report) != IslandOutcome::Rejected
    }

    /// There may be more room now.
    fn uncap(&mut self) {
        for id in std::mem::take(&mut self.capped) {
            let taffy = self.nodes[&id].taffy;
            let leaf = self.taffy.get_node_context_mut(taffy);
            if let Some(LeafKind::Text(text)) = leaf.map(|leaf| &mut leaf.kind)
                && text.cap.take().is_some()
            {
                self.taffy.mark_dirty(taffy).expect("the node exists");
                self.dirty_texts.insert(id);
            }
        }
    }

    /// Computes the definite pixel width that Taffy will pass to a stretched or fixed-width text
    /// leaf, or `None` if its width depends on content sizing (`MaxContent`).
    fn known_text_width(&self, id: NodeId, text: &Text) -> Option<i32> {
        let area_width = self.now.as_ref()?.area.w as f32;
        let mut cur = id;
        let mut inset = 0.0_f32;
        loop {
            let node = self.nodes.get(&cur)?;
            let style = self.taffy.style(node.taffy).ok()?;
            let padding =
                style.padding.left.into_raw().value() + style.padding.right.into_raw().value();
            let border =
                style.border.left.into_raw().value() + style.border.right.into_raw().value();
            inset += padding + border;

            if style.aspect_ratio.is_some() {
                return None;
            }
            let size_w = style.size.width.into_raw();
            if size_w.tag() == taffy::CompactLength::LENGTH_TAG {
                if !style.min_size.width.is_auto() || !style.max_size.width.is_auto() {
                    return None;
                }
                let inner = (size_w.value() - inset).max(0.0);
                return Some(text.target(inner));
            }
            if !style.size.width.is_auto()
                || style.position != taffy::Position::Relative
                || !style.min_size.width.is_auto()
            {
                return None;
            }
            let max_w = style.max_size.width.into_raw();
            if !style.max_size.width.is_auto()
                && !(max_w.tag() == taffy::CompactLength::PERCENT_TAG && max_w.value() == 1.0)
            {
                return None;
            }

            let margin =
                style.margin.left.into_raw().value() + style.margin.right.into_raw().value();
            inset += margin;

            if node.parent == NodeId::SURFACE {
                if !self.roots.contains(&cur) {
                    return None;
                }
                let align = style.align_self.unwrap_or(AlignItems::STRETCH);
                if align != AlignItems::STRETCH {
                    return None;
                }
                let inner = (area_width - inset).max(0.0);
                return Some(text.target(inner));
            }
            let parent = self.nodes.get(&node.parent)?;
            let parent_style = self.taffy.style(parent.taffy).ok()?;
            if parent_style.flex_direction != FlexDirection::Column
                || parent_style.overflow.x == taffy::Overflow::Scroll
                || parent_style.flex_wrap != taffy::FlexWrap::NoWrap
            {
                return None;
            }
            let align = style.align_self.unwrap_or(parent_style.align_items);
            if align != AlignItems::STRETCH {
                return None;
            }
            cur = node.parent;
        }
    }

    /// Determines which [`TextWidth`] queries Taffy will issue for this text leaf during layout.
    fn pre_measure_widths(
        &self,
        id: NodeId,
        text: &Text,
    ) -> (Option<TextWidth>, Option<TextWidth>) {
        if let Some(px) = self.known_text_width(id, text) {
            return (Some(TextWidth::Definite(px)), None);
        }
        let Some(node) = self.nodes.get(&id) else {
            return (None, None);
        };
        let Ok(style) = self.taffy.style(node.taffy) else {
            return (None, None);
        };
        if node.parent != NodeId::SURFACE
            && let Some(parent) = self.nodes.get(&node.parent)
            && let Ok(parent_style) = self.taffy.style(parent.taffy)
            && parent_style.flex_direction == FlexDirection::Row
        {
            let needs_min = style.position == taffy::Position::Relative
                && style.min_size.width.is_auto()
                && style.flex_shrink > 0.0
                && parent_style.overflow.x != taffy::Overflow::Scroll;
            if style.flex_grow > 0.0 && !style.flex_basis.is_auto() {
                return (needs_min.then_some(TextWidth::MinContent), None);
            }
            return (
                needs_min.then_some(TextWidth::MinContent),
                Some(TextWidth::MaxContent),
            );
        }
        (Some(TextWidth::MaxContent), None)
    }

    /// Batch-measures definite-width text leaves whose content changed without style/structural
    /// edits, marking Taffy dirty only for leaves whose height or baselines actually changed.
    fn check_deferred_texts(&mut self, port: &dyn TextPort) -> Result<()> {
        if self.deferred_text_checks.is_empty() {
            return Ok(());
        }
        let mut checks = std::mem::take(&mut self.deferred_text_checks);
        let capacity = checks.len().min(MAX_TEXT_BATCH);
        let mut nodes = Vec::with_capacity(capacity);
        let mut requests = Vec::with_capacity(capacity);
        let mut seen = FastSet::with_capacity_and_hasher(capacity, Default::default());
        for &(id, width_px, _) in &checks {
            let Some(node) = self.nodes.get(&id) else {
                continue;
            };
            let Some(LeafKind::Text(text)) = self
                .taffy
                .get_node_context(node.taffy)
                .map(|leaf| &leaf.kind)
            else {
                continue;
            };
            let request = TextKey {
                content: text.content.clone(),
                width: TextWidth::Definite(width_px),
            };
            if self.cache.get(&request).is_some() || !seen.insert(request.clone()) {
                continue;
            }
            nodes.push(id);
            requests.push(request);
        }
        if !requests.is_empty() {
            for (node_chunk, req_chunk) in nodes
                .chunks(MAX_TEXT_BATCH)
                .zip(requests.chunks(MAX_TEXT_BATCH))
            {
                self.stats.port_calls += 1;
                let measured_batch = port
                    .measure_batch(&req_chunk.iter().map(TextKey::request).collect::<Vec<_>>())
                    .map_err(|error| LayoutFault::Measure {
                        node: node_chunk[0],
                        error,
                    })
                    .and_then(|metrics| {
                        if metrics.len() != req_chunk.len() {
                            return Err(LayoutFault::Measure {
                                node: node_chunk[0],
                                error: MeasureError::Failed,
                            });
                        }
                        let mut checked = Vec::with_capacity(metrics.len());
                        for (&node, metric) in node_chunk.iter().zip(metrics.iter()) {
                            checked.push(
                                crate::measure::check(metric)
                                    .map_err(|error| LayoutFault::Measure { node, error })?,
                            );
                        }
                        Ok(checked)
                    });
                match measured_batch {
                    Ok(checked) => {
                        for (request, measured) in req_chunk.iter().zip(checked) {
                            self.cache.insert(request.clone(), measured);
                        }
                    }
                    Err(fault) => {
                        for &(id, _, _) in &checks {
                            if let Some(taffy) = self.nodes.get(&id).map(|n| n.taffy) {
                                self.taffy.mark_dirty(taffy).expect("the node exists");
                                self.dirty_texts.insert(id);
                            }
                        }
                        return Err(fault);
                    }
                }
            }
        }
        let surface_dirty = self.failed || self.taffy.dirty(self.surface).unwrap_or(true);
        let mut any_dirty = false;
        for (id, width_px, old_measured) in checks.drain(..) {
            let Some(taffy) = self.nodes.get(&id).map(|n| n.taffy) else {
                continue;
            };
            let request = match self.taffy.get_node_context(taffy).map(|leaf| &leaf.kind) {
                Some(LeafKind::Text(text)) => TextKey {
                    content: text.content.clone(),
                    width: TextWidth::Definite(width_px),
                },
                _ => continue,
            };
            let Some(new_measured) = self.cache.get(&request) else {
                self.taffy.mark_dirty(taffy).expect("the node exists");
                self.dirty_texts.insert(id);
                any_dirty = true;
                continue;
            };
            if let Some(Leaf {
                kind: LeafKind::Text(text),
                ..
            }) = self.taffy.get_node_context_mut(taffy)
            {
                text.last = Some((width_px, new_measured));
            }
            let geometry_changed = new_measured.height != old_measured.height
                || new_measured.first != old_measured.first
                || new_measured.last != old_measured.last
                || (surface_dirty && new_measured != old_measured);
            if geometry_changed {
                self.taffy.mark_dirty(taffy).expect("the node exists");
                self.dirty_texts.insert(id);
                any_dirty = true;
            }
        }
        // Reuse only a bounded scratch buffer; drop exceptional high-water allocations.
        if checks.capacity() <= 256 {
            self.deferred_text_checks = checks;
        }
        if !surface_dirty && !any_dirty {
            self.stats.passes += 1;
        }
        Ok(())
    }

    /// Pre-measures dirty, uncached text leaves in a single batched host call before Taffy runs.
    fn pre_measure(&mut self, port: &dyn TextPort) -> Result<()> {
        if self.dirty_texts.is_empty() {
            return Ok(());
        }
        let mut nodes = Vec::new();
        let mut requests = Vec::new();
        let mut seen = FastSet::default();
        for &id in &self.dirty_texts {
            let Some(node) = self.nodes.get(&id) else {
                continue;
            };
            if self.taffy.parent(node.taffy).is_none() {
                continue;
            }
            let Some(LeafKind::Text(text)) = self
                .taffy
                .get_node_context(node.taffy)
                .map(|leaf| &leaf.kind)
            else {
                continue;
            };
            let (first, second) = self.pre_measure_widths(id, text);
            for width in [first, second].into_iter().flatten() {
                let request = TextKey {
                    content: text.content.clone(),
                    width,
                };
                if self.cache.get(&request).is_some() || !seen.insert(request.clone()) {
                    continue;
                }
                nodes.push(id);
                requests.push(request);
            }
        }
        if !requests.is_empty() {
            for (node_chunk, req_chunk) in nodes
                .chunks(MAX_TEXT_BATCH)
                .zip(requests.chunks(MAX_TEXT_BATCH))
            {
                self.stats.port_calls += 1;
                let metrics = port
                    .measure_batch(&req_chunk.iter().map(TextKey::request).collect::<Vec<_>>())
                    .map_err(|error| LayoutFault::Measure {
                        node: node_chunk[0],
                        error,
                    })?;
                if metrics.len() != req_chunk.len() {
                    return Err(LayoutFault::Measure {
                        node: node_chunk[0],
                        error: MeasureError::Failed,
                    });
                }
                for ((&node, request), metric) in
                    node_chunk.iter().zip(req_chunk.iter()).zip(metrics.iter())
                {
                    let measured = crate::measure::check(metric)
                        .map_err(|error| LayoutFault::Measure { node, error })?;
                    self.cache.insert(request.clone(), measured);
                }
            }
        }
        self.dirty_texts.clear();
        Ok(())
    }

    fn compute(&mut self, text: &dyn TextPort) -> Result<()> {
        self.stats.passes += 1;
        let mut measurer = Measurer {
            port: text,
            cache: &mut self.cache,
            stats: &mut self.stats,
            fault: None,
            spoiled: Vec::new(),
        };
        (self.taffy)
            .compute_layout_with_measure(
                self.surface,
                Size::MAX_CONTENT,
                |inputs, id, leaf, style| measurer.leaf(inputs, id, leaf, style),
            )
            .expect("Taffy reports no errors here");
        let (fault, spoiled) = (measurer.fault, measurer.spoiled);
        for id in spoiled {
            self.taffy.mark_dirty(id).expect("the node exists");
        }
        fault.map_or(Ok(()), Err)
    }

    fn place(
        &mut self,
        scratch: &mut Scratch,
        text: &dyn TextPort,
        may_cap: bool,
    ) -> Result<(Settled, Vec<Op>)> {
        self.snapped(scratch)?;
        let places = &scratch.places;
        let settled = self.settle(places, text, may_cap)?;
        let ops = if matches!(settled, Settled::Yes) {
            self.publish(places)
        } else {
            Vec::new()
        };
        Ok((settled, ops))
    }

    /// Snaps every absolute edge once. Sizes and local positions are differences between edges.
    fn snapped(&self, scratch: &mut Scratch) -> Result<()> {
        let area = self.now.as_ref().map(|now| now.area).unwrap_or_default();
        let outside = |start: i32| Axis {
            start: start.into(),
            ..Axis::default()
        };
        let Scratch {
            places,
            above,
            next,
        } = scratch;
        places.clear();
        above.clear();
        next.clear();
        places.reserve(self.nodes.len());
        above.push(Above {
            x: outside(area.x),
            y: outside(area.y),
            scroll: None,
        });
        next.extend(self.roots.iter().rev().map(|id| (*id, 0)));
        while let Some((id, parent)) = next.pop() {
            let node = self.node(id)?;
            let layout = self.taffy.layout(node.taffy).expect("the node exists");
            let is_modal = self.is_window_modal(node.kind);
            let (x, y, rect) = if is_modal {
                // Window modals are portaled directly onto the root surface so nested modals
                // fill the viewport and never perturb their logical parent's flow or scroll bounds.
                let surface_x = Axis {
                    start: above[0].x.start,
                    start_px: above[0].x.start_px,
                    end: Edge::default(),
                    last: Edge::default(),
                };
                let surface_y = Axis {
                    start: above[0].y.start,
                    start_px: above[0].y.start_px,
                    end: Edge::default(),
                    last: Edge::default(),
                };
                let x = surface_x.child(layout.location.x, layout.size.width)?;
                let y = surface_y.child(layout.location.y, layout.size.height)?;
                let rect = PxRect {
                    x: x.start_px.saturating_sub(surface_x.start_px),
                    y: y.start_px.saturating_sub(surface_y.start_px),
                    w: x.end.px.saturating_sub(x.start_px).max(0),
                    h: y.end.px.saturating_sub(y.start_px).max(0),
                };
                (x, y, rect)
            } else {
                let parent = &mut above[parent];
                let x = parent.x.child(layout.location.x, layout.size.width)?;
                let y = parent.y.child(layout.location.y, layout.size.height)?;
                (parent.x.last, parent.y.last) = (x.end, y.end);
                let rect = PxRect {
                    x: x.start_px.saturating_sub(parent.x.start_px),
                    y: y.start_px.saturating_sub(parent.y.start_px),
                    w: x.end.px.saturating_sub(x.start_px).max(0),
                    h: y.end.px.saturating_sub(y.start_px).max(0),
                };
                let whole = |length: f32| snap::nearest(length.into());
                if let Some(scroll) = parent.scroll
                    && let Placed { content, .. } = &mut places[scroll].place
                    && let Some((width, height)) = content
                {
                    *width = (*width).max(
                        rect.x
                            .saturating_add(rect.w)
                            .saturating_add(whole(layout.margin.right)),
                    );
                    *height = (*height).max(
                        rect.y
                            .saturating_add(rect.h)
                            .saturating_add(whole(layout.margin.bottom)),
                    );
                }
                (x, y, rect)
            };
            let spec = self.components.get(node.kind);
            let scrolls = spec.is_some_and(|it| matches!(it.measure, Measure::Scroll { .. }));
            let scroll = scrolls.then_some(places.len());
            let (measure_rev, text) = match self.taffy.get_node_context(node.taffy) {
                Some(leaf) => match &leaf.kind {
                    LeafKind::Island(island) => (Some(island.measure_rev), false),
                    LeafKind::Text(_) => (None, true),
                    LeafKind::Sized(..) => (None, false),
                },
                None => (None, false),
            };
            let place = Placed {
                rect,
                content: scrolls.then_some((0, 0)),
                measure_rev,
            };
            places.push(Spot {
                id,
                taffy: node.taffy,
                place,
                text,
                // The content's size isn't known yet.
                moved: scrolls || node.placed != Some(place),
            });
            if !node.children.is_empty() {
                next.extend(node.children.iter().rev().map(|id| (*id, above.len())));
                above.push(Above { x, y, scroll });
            }
        }
        for Spot { taffy, place, .. } in places.iter_mut() {
            if let Some((width, height)) = &mut place.content {
                let layout = self.taffy.layout(*taffy);
                let layout = layout.expect("the node exists");
                let end = |padding: f32, border: f32| {
                    snap::nearest(f64::from(padding) + f64::from(border))
                };
                *width = (*width).saturating_add(end(layout.padding.right, layout.border.right));
                *height =
                    (*height).saturating_add(end(layout.padding.bottom, layout.border.bottom));
                *width = (*width).max(place.rect.w);
                *height = (*height).max(place.rect.h);
            }
        }
        Ok(())
    }

    /// Text has to be measured at the width it is drawn at, and get the height for it.
    fn settle(&mut self, places: &[Spot], port: &dyn TextPort, may_cap: bool) -> Result<Settled> {
        // Pre-batch any uncached exact widths needed by `settle` so wrapped/resized texts don't
        // fall back to N unbatched FFI `port.measure()` calls.
        let mut batch_nodes: Vec<NodeId> = Vec::new();
        let mut batch_requests: Vec<TextKey> = Vec::new();
        let mut batch_seen: FastSet<TextKey> = FastSet::default();
        for Spot {
            id, taffy, place, ..
        } in places.iter().filter(|spot| spot.text)
        {
            let taffy = *taffy;
            let layout = *self.taffy.layout(taffy).expect("the node exists");
            let Some(LeafKind::Text(text)) =
                self.taffy.get_node_context(taffy).map(|leaf| &leaf.kind)
            else {
                continue;
            };
            let around = layout.padding.horizontal_axis_sum() + layout.border.horizontal_axis_sum();
            let drawn = place
                .rect
                .w
                .saturating_sub(snap::nearest(around.into()))
                .max(0);
            let width = (layout.size.width - around).max(0.0);
            let used = text.target(width);
            for w in [used, drawn] {
                if let Some((at, _)) = text.last
                    && at == w
                {
                    continue;
                }
                let req = TextKey {
                    content: text.content.clone(),
                    width: TextWidth::Definite(w),
                };
                if self.cache.get(&req).is_none() && batch_seen.insert(req.clone()) {
                    batch_nodes.push(*id);
                    batch_requests.push(req);
                }
            }
        }
        if !batch_requests.is_empty() {
            for (node_chunk, req_chunk) in batch_nodes
                .chunks(MAX_TEXT_BATCH)
                .zip(batch_requests.chunks(MAX_TEXT_BATCH))
            {
                self.stats.port_calls += 1;
                let metrics = port
                    .measure_batch(&req_chunk.iter().map(TextKey::request).collect::<Vec<_>>())
                    .map_err(|error| LayoutFault::Measure {
                        node: node_chunk[0],
                        error,
                    })?;
                if metrics.len() != req_chunk.len() {
                    return Err(LayoutFault::Measure {
                        node: node_chunk[0],
                        error: MeasureError::Failed,
                    });
                }
                for ((&node, request), metric) in
                    node_chunk.iter().zip(req_chunk.iter()).zip(metrics.iter())
                {
                    let measured = crate::measure::check(metric)
                        .map_err(|error| LayoutFault::Measure { node, error })?;
                    self.cache.insert(request.clone(), measured);
                }
            }
        }

        let mut measurer = Measurer {
            port,
            cache: &mut self.cache,
            stats: &mut self.stats,
            fault: None,
            spoiled: Vec::new(),
        };
        let mut changed = Vec::new();
        for Spot {
            id, taffy, place, ..
        } in places.iter().filter(|spot| spot.text)
        {
            let taffy = *taffy;
            let layout = *self.taffy.layout(taffy).expect("the node exists");
            let leaf = self.taffy.get_node_context_mut(taffy);
            let Some(LeafKind::Text(text)) = leaf.map(|leaf| &mut leaf.kind) else {
                continue;
            };
            let around = layout.padding.horizontal_axis_sum() + layout.border.horizontal_axis_sum();
            let drawn = place
                .rect
                .w
                .saturating_sub(snap::nearest(around.into()))
                .max(0);
            let width = (layout.size.width - around).max(0.0);
            let used = text.target(width);
            let (old, new) = if used == drawn {
                let m = measurer.exact(*id, text, drawn);
                (m, m)
            } else {
                let old = measurer.exact(*id, text, used);
                let new = measurer.exact(*id, text, drawn);
                text.fit = Some(drawn);
                (old, new)
            };
            let above = layout.padding.vertical_axis_sum() + layout.border.vertical_axis_sum();
            let short = layout.size.height - above < new.height as f32;
            if short && may_cap {
                text.cap = Some(width);
                self.capped.insert(*id);
                changed.push(taffy);
            } else if (old.height, old.first) != (new.height, new.first) {
                changed.push(taffy);
            }
        }
        let fault = measurer.fault;
        let settled = match (changed.is_empty(), self.capped.is_empty()) {
            (true, _) => Settled::Yes,
            (false, false) if may_cap => Settled::Capped,
            (false, _) => Settled::No,
        };
        for taffy in changed {
            self.taffy.mark_dirty(taffy).expect("the node exists");
        }
        fault.map_or(Ok(settled), Err)
    }

    fn publish(&mut self, places: &[Spot]) -> Vec<Op> {
        let mut deltas: FastMap<NodeId, (Option<Placed>, Placed)> = FastMap::default();
        let mut changed_order: Vec<NodeId> = Vec::new();
        for &Spot { id, place, .. } in places.iter().filter(|spot| spot.moved) {
            let node = self.nodes.get_mut(&id).expect("it was just placed");
            if node.placed != Some(place) {
                let prev = node.placed;
                node.placed = Some(place);
                deltas.insert(id, (prev, place));
                changed_order.push(id);
            }
        }
        if changed_order.is_empty() {
            return Vec::new();
        }
        // Compress consecutive runs of >= 4 children of the same parent that only translated by an
        // identical (dx, dy) into a single `Op::ShiftChildren` (collapsing ~200 Place ops on list
        // reorder or line-wrapping edit into one 24-byte op).
        let mut ops = Vec::with_capacity(changed_order.len().min(32));
        let mut emitted: FastSet<NodeId> = FastSet::default();
        let mut checked_parents: FastSet<NodeId> = FastSet::default();
        for &id in &changed_order {
            if emitted.contains(&id) {
                continue;
            }
            let parent = self.nodes[&id].parent;
            if checked_parents.insert(parent) {
                let siblings: &[NodeId] = if parent == NodeId::SURFACE {
                    &self.roots
                } else {
                    &self.nodes[&parent].children
                };
                if siblings.len() >= 4 {
                    let mut i = 0;
                    while i < siblings.len() {
                        let sid = siblings[i];
                        let shift = deltas.get(&sid).and_then(|(prev, next)| {
                            let old = (*prev)?;
                            if old.rect.w == next.rect.w
                                && old.rect.h == next.rect.h
                                && old.content == next.content
                                && old.measure_rev == next.measure_rev
                            {
                                let dx = next.rect.x.checked_sub(old.rect.x)?;
                                let dy = next.rect.y.checked_sub(old.rect.y)?;
                                (dx != 0 || dy != 0).then_some((dx, dy))
                            } else {
                                None
                            }
                        });
                        if let Some((dx, dy)) = shift {
                            let start = i;
                            let mut end = i + 1;
                            while end < siblings.len() {
                                let eid = siblings[end];
                                let same_shift = deltas.get(&eid).is_some_and(|(prev, next)| {
                                    prev.is_some_and(|old| {
                                        old.rect.w == next.rect.w
                                            && old.rect.h == next.rect.h
                                            && old.content == next.content
                                            && old.measure_rev == next.measure_rev
                                            && next.rect.x.checked_sub(old.rect.x) == Some(dx)
                                            && next.rect.y.checked_sub(old.rect.y) == Some(dy)
                                    })
                                });
                                if !same_shift {
                                    break;
                                }
                                end += 1;
                            }
                            let count = end - start;
                            if count >= 4 {
                                // Emit the parent's own Place first if it also changed.
                                if parent != NodeId::SURFACE
                                    && emitted.insert(parent)
                                    && let Some(&(_, p_place)) = deltas.get(&parent)
                                {
                                    ops.push(Op::Place {
                                        id: parent,
                                        rect: p_place.rect,
                                        content: p_place.content,
                                        measure_rev: p_place.measure_rev,
                                    });
                                }
                                for &cid in &siblings[start..end] {
                                    emitted.insert(cid);
                                }
                                ops.push(Op::ShiftChildren {
                                    parent,
                                    start: start as u32,
                                    count: count as u32,
                                    dx,
                                    dy,
                                });
                            }
                            i = end;
                        } else {
                            i += 1;
                        }
                    }
                    if emitted.contains(&id) {
                        continue;
                    }
                }
            }
            let &(_, place) = deltas.get(&id).expect("in changed_order");
            emitted.insert(id);
            ops.push(Op::Place {
                id,
                rect: place.rect,
                content: place.content,
                measure_rev: place.measure_rev,
            });
        }
        ops
    }

    /// Returns the published rectangle, scroll content extent and island measure revision for `id`.
    pub fn placed(&self, id: NodeId) -> (PxRect, Option<(i32, i32)>, Option<MeasureRev>) {
        match self.nodes.get(&id).and_then(|node| node.placed) {
            Some(Placed {
                rect,
                content,
                measure_rev,
            }) => (rect, content, measure_rev),
            None => (PxRect::default(), None, None),
        }
    }

    /// Adds the published rectangles to a snapshot of the tree.
    pub fn fill(&self, records: &mut [NodeRecord]) {
        for record in records {
            let placed = self.nodes.get(&record.id).and_then(|node| node.placed);
            if let Some(Placed {
                rect,
                content,
                measure_rev,
            }) = placed
            {
                (record.rect, record.content, record.measure_rev) = (rect, content, measure_rev);
            }
        }
    }

    /// After a fault. The old frame may stay only if it still fits the surface and its fonts, and
    /// the caller still vouches for its data and grants.
    pub fn recovery(&self, data_is_valid: bool) -> Recovery {
        if data_is_valid && self.placed_for.is_some() && self.placed_for == self.now {
            Recovery::KeepFrame
        } else {
            Recovery::NativeFallback
        }
    }

    /// The key that reports and requests have to match.
    pub fn metrics_key(&self) -> Option<&Arc<MetricsKey>> {
        self.now.as_ref().map(|now| &now.key)
    }

    pub fn stats(&self) -> Stats {
        self.stats
    }

    /// Entries and estimated bytes of measured text.
    pub fn cache_use(&self) -> (usize, usize) {
        (self.cache.len(), self.cache.bytes())
    }

    /// Sheds cached text measurements in response to host memory pressure.
    pub fn trim_memory(&mut self, pressure: MemoryPressure) {
        self.cache.trim(pressure);
        self.deferred_text_checks.shrink_to_fit();
    }

    pub fn len(&self) -> usize {
        debug_assert_eq!(self.taffy.total_node_count(), self.nodes.len() + 1);
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }
}

impl LeafKind {
    /// Nothing that decides the size differs, so what is known about it can stay.
    fn same(&self, new: &Self) -> bool {
        match (self, new) {
            (Self::Text(old), Self::Text(new)) => old.content == new.content && old.min == new.min,
            (Self::Sized(w, h), Self::Sized(new_w, new_h)) => (w, h) == (new_w, new_h),
            (Self::Island(old), Self::Island(new)) => {
                old.key == new.key && old.estimate == new.estimate
            }
            _ => false,
        }
    }
}

/// Native sizes in whole pixels, as the platform rounds them.
struct Control {
    inset: Edges<i32>,
    min: (i32, i32),
}

struct Controls<'a> {
    id: NodeId,
    now: &'a Surroundings,
}

impl Controls<'_> {
    fn find(&self, metric: &str) -> Result<Control> {
        let found = self.now.metrics.controls.get(metric);
        let control = found.ok_or_else(|| LayoutFault::MissingMetric {
            node: self.id,
            metric: metric.to_owned(),
        })?;
        let px = |length: f32| -> Result<i32> {
            let scaled = f64::from(length) * f64::from(self.now.density);
            if scaled.is_finite() && (0.0..=snap::MAX_PX).contains(&scaled) {
                Ok(snap::nearest(scaled))
            } else {
                Err(LayoutFault::OutOfRange)
            }
        };
        Ok(Control {
            inset: Edges {
                start: px(control.inset.start)?,
                top: px(control.inset.top)?,
                end: px(control.inset.end)?,
                bottom: px(control.inset.bottom)?,
            },
            min: (px(control.min_width)?, px(control.min_height)?),
        })
    }

    fn container_frame(&self, props: &Props<'_>, frame: &ContainerFrame) -> Result<Edges<i32>> {
        if frame.visible.is_some_and(|id| !props.flag(id))
            || frame.over.is_some_and(|id| props.choice(id) != 0)
        {
            return Ok(Edges::default());
        }
        let active = match &frame.when {
            None => true,
            Some(when) => when.is_active(props.get(when.prop())),
        };
        if !active {
            return Ok(Edges::default());
        }
        let metric = match frame.by {
            None => frame.metric.as_ref().to_owned(),
            Some(id) => match props.spec.prop(id) {
                Some(prop) => match &prop.kind {
                    Kind::Choice(names) => {
                        let choice = names
                            .get(usize::from(props.choice(id)))
                            .map_or("", |it| it.as_ref());
                        format!("{}.{}", frame.metric, choice)
                    }
                    Kind::Bool => {
                        if props.flag(id) {
                            format!("{}.{}", frame.metric, prop.name)
                        } else {
                            frame.metric.as_ref().to_owned()
                        }
                    }
                    _ => frame.metric.as_ref().to_owned(),
                },
                None => frame.metric.as_ref().to_owned(),
            },
        };
        // A narrower metric such as `tabs.bar.docked` wins when the host has one.
        let metric = match frame
            .refine
            .and_then(|id| match props.spec.prop(id).map(|p| &p.kind) {
                Some(Kind::Choice(names)) => names.get(usize::from(props.choice(id))),
                _ => None,
            }) {
            Some(choice) => {
                let narrow = format!("{metric}.{choice}");
                if self.now.metrics.controls.contains_key(narrow.as_str()) {
                    narrow
                } else {
                    metric
                }
            }
            None => metric,
        };
        Ok(self.find(&metric)?.inset)
    }

    fn text(&self, props: &Props<'_>, recipe: &TextRecipe) -> Result<(Text, Edges<i32>)> {
        let name = |id: PropId| {
            let names = match props.spec.prop(id).map(|prop| &prop.kind) {
                Some(Kind::Choice(names)) => names.as_slice(),
                _ => &[],
            };
            names.get(usize::from(props.choice(id))).map_or("", |it| it)
        };
        let control = recipe.frame.as_ref().map(|frame| {
            let base = match frame.by {
                Some(by) => format!("{}.{}", frame.metric, name(by)),
                None => frame.metric.clone().into_owned(),
            };
            // A narrower metric such as `button.filled.large` wins when the host has one.
            let refined = match frame.refine {
                Some(refine) => {
                    let narrow = format!("{base}.{}", name(refine));
                    if self.now.metrics.controls.contains_key(narrow.as_str()) {
                        narrow
                    } else {
                        base
                    }
                }
                None => base,
            };
            // So does one for a set extra, such as `button.filled.large.icon`.
            let set = frame.with.and_then(|id| {
                let on = match props.get(id) {
                    Some(PropValue::Str(text)) => !text.trim().is_empty(),
                    Some(PropValue::Bool(on)) => *on,
                    _ => false,
                };
                let prop = props.spec.prop(id)?;
                on.then(|| format!("{refined}.{}", prop.name))
            });
            match set {
                Some(wider) if self.now.metrics.controls.contains_key(wider.as_str()) => wider,
                _ => refined,
            }
        });
        let frame = (control.as_deref()).map(|metric| self.find(metric));
        let frame = frame.transpose()?;

        let number = |id: Option<PropId>| id.and_then(|id| props.number(id)).map(Finite::new);
        let int = |id: Option<PropId>| match id.and_then(|id| props.get(id)) {
            Some(PropValue::Int(value)) => Some(*value),
            _ => None,
        };
        let role = match recipe.role {
            RoleSource::Fixed(role) => role,
            RoleSource::Prop(id) => match name(id) {
                "title" => TextRole::Title,
                "label" => TextRole::Label,
                "display" => TextRole::Display,
                "headline" => TextRole::Headline,
                _ => TextRole::Body,
            },
        };
        let spans = match props.get(recipe.text) {
            Some(PropValue::Str(text)) => vec![MetricSpan {
                text: text.clone(),
                size: None,
                weight: None,
                italic: false,
            }],
            Some(PropValue::Spans(spans)) => spans.iter().map(MetricSpan::from).collect(),
            _ => Vec::new(),
        };
        let content = TextContent {
            spans,
            style: TextStyle {
                role,
                control: control.map(Arc::from),
                size: number(recipe.size),
                weight: int(recipe.weight).and_then(|weight| u16::try_from(weight).ok()),
                tracking: number(recipe.tracking),
                leading: number(recipe.leading),
                direction: match recipe.direction.map_or("", name) {
                    "ltr" => TextDirection::Ltr,
                    "rtl" => TextDirection::Rtl,
                    _ => TextDirection::Content,
                },
                ellipsis: recipe.ellipsis.is_none_or(|id| props.flag(id)),
                tabular_nums: recipe.tabular_nums.is_some_and(|id| props.flag(id)),
                emphasized: recipe.emphasized.is_some_and(|id| props.flag(id)),
            },
            max_lines: int(recipe.max_lines),
            key: self.now.key.clone(),
        };
        let min = frame.as_ref().map(|frame| {
            let (width, height) = frame.min;
            let inset = &frame.inset;
            (
                width
                    .saturating_sub(inset.start)
                    .saturating_sub(inset.end)
                    .max(0),
                height
                    .saturating_sub(inset.top)
                    .saturating_sub(inset.bottom)
                    .max(0),
            )
        });
        Ok((
            Text::new(Content::new(Arc::new(content)), min),
            frame.map(|frame| frame.inset).unwrap_or_default(),
        ))
    }
}

#[cfg(test)]
mod capacity_tests {
    use super::*;
    #[test]
    fn initial_capacity_counts_creates_not_updates() {
        let mut ops = vec![Op::Remove { id: NodeId(1) }; 300];
        assert_eq!(initial_capacity(&ops), None);
        ops.extend((1..=600).map(|n| Op::Create {
            id: NodeId(n),
            kind: ComponentId(1),
        }));
        let capacity = initial_capacity(&ops).unwrap();
        assert!((601..=680).contains(&capacity));
    }
}
