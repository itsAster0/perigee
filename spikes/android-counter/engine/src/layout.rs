//! Node tree plus Taffy in physical pixels. Produces wire ops.
use crate::vm::NodeOp;
use crate::wire::{BUTTON, Format, Op, Props, TEXT, VIEW, Value, encode_props, prop};
use std::collections::HashMap;
use taffy::prelude::*;

#[derive(Clone, Debug, PartialEq)]
pub struct Env {
    pub width: i32,
    pub height: i32,
    pub density: f32,
    pub font_scale: f32,
    /// Button padding and minimum size in pixels, reported by the platform.
    pub button: [i32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Width {
    MinContent,
    MaxContent,
    Exact(i32),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TextReq {
    pub text: String,
    /// 0 body, 1 title, 2 button label.
    pub role: i32,
    pub width: Width,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextSize {
    pub w: i32,
    pub h: i32,
    pub lines: i32,
}

/// Answers on the engine thread, in order. One call may carry many requests.
pub trait TextPort: Send + Sync {
    fn measure(&self, requests: &[TextReq]) -> Result<Vec<TextSize>, String>;
}

struct Node {
    taffy: NodeId,
    kind: u16,
    props: Props,
    children: Vec<u64>,
    parent: Option<u64>,
    rect: [i32; 4],
    binding: Option<(u32, u32)>,
}

pub struct Tree {
    taffy: TaffyTree<u64>,
    nodes: HashMap<u64, Node>,
    cache: HashMap<TextReq, TextSize>,
    pub prefetch: bool,
    pub format: Format,
    pub port_calls: u32,
    pub port_requests: u32,
    next_binding: u32,
    dirty_text: Vec<u64>,
}

pub const ROOT: u64 = 1;

impl Tree {
    pub fn new(format: Format) -> Self {
        let mut tree = Self {
            taffy: TaffyTree::new(),
            nodes: HashMap::new(),
            cache: HashMap::new(),
            prefetch: false,
            format,
            port_calls: 0,
            port_requests: 0,
            next_binding: 0,
            dirty_text: Vec::new(),
        };
        tree.taffy.disable_rounding();
        tree.create(ROOT, VIEW.kind);
        tree
    }

    fn create(&mut self, id: u64, kind: u16) {
        // `new_leaf_with_context` only fails on a broken tree.
        let taffy = self.taffy.new_leaf_with_context(Style::default(), id).expect("new leaf");
        self.nodes.insert(id, Node { taffy, kind, props: Props::new(), children: vec![], parent: None, rect: [0; 4], binding: None });
    }

    /// The handler for a press, if the binding is still current.
    pub fn handler(&self, id: u64, binding: u32) -> Option<u32> {
        self.nodes.get(&id)?.binding.filter(|b| b.0 == binding).map(|b| b.1)
    }

    pub fn binding(&self, id: u64) -> Option<u32> {
        self.nodes.get(&id)?.binding.map(|b| b.0)
    }

    pub fn find(&self, kind: u16) -> Vec<u64> {
        let mut ids: Vec<_> = self.nodes.iter().filter(|n| n.1.kind == kind).map(|n| *n.0).collect();
        ids.sort();
        ids
    }

    pub fn rect(&self, id: u64) -> [i32; 4] {
        self.nodes[&id].rect
    }

    pub fn text(&self, id: u64) -> String {
        match self.nodes[&id].props.get(&prop::TEXT) {
            Some(Value::Str(s)) => s.clone(),
            _ => String::new(),
        }
    }

    pub fn apply(&mut self, ops: Vec<NodeOp>, env: &Env) -> Vec<Op> {
        let mut out = Vec::with_capacity(ops.len());
        for op in ops {
            match op {
                NodeOp::Create { id, kind } => {
                    self.create(id, kind);
                    out.push(Op::Create { id, kind });
                }
                NodeOp::Set { id, props } => {
                    let Some(node) = self.nodes.get_mut(&id) else { continue };
                    let schema = match node.kind {
                        k if k == VIEW.kind => &VIEW,
                        k if k == TEXT.kind => &TEXT,
                        _ => &BUTTON,
                    };
                    out.push(Op::Set { id, format: self.format, payload: encode_props(self.format, schema, &props) });
                    node.props.extend(props);
                    self.restyle(id, env);
                }
                NodeOp::Insert { parent, id, index } => {
                    let (p, c) = (self.nodes[&parent].taffy, self.nodes[&id].taffy);
                    self.taffy.insert_child_at_index(p, index as usize, c).expect("insert");
                    if let Some(n) = self.nodes.get_mut(&parent) {
                        n.children.insert(index as usize, id);
                    }
                    if let Some(n) = self.nodes.get_mut(&id) {
                        n.parent = Some(parent);
                    }
                    out.push(Op::Insert { parent, id, index });
                }
                NodeOp::Bind { id, handler } => {
                    self.next_binding += 1;
                    if let Some(n) = self.nodes.get_mut(&id) {
                        n.binding = Some((self.next_binding, handler));
                    }
                    out.push(Op::Bind { id, binding: self.next_binding });
                }
            }
        }
        out
    }

    fn restyle(&mut self, id: u64, env: &Env) {
        let node = &self.nodes[&id];
        let num = |p| match node.props.get(&p) {
            Some(Value::Num(n)) => n * env.density,
            _ => 0.0,
        };
        let style = if id == ROOT {
            Style {
                size: Size { width: length(env.width as f32), height: length(env.height as f32) },
                flex_direction: FlexDirection::Column,
                ..Style::default()
            }
        } else if node.kind == VIEW.kind {
            let row = node.props.get(&prop::ROW) == Some(&Value::Bool(true));
            Style {
                flex_direction: if row { FlexDirection::Row } else { FlexDirection::Column },
                padding: Rect::length(num(prop::PADDING)),
                gap: Size::length(num(prop::GAP)),
                ..Style::default()
            }
        } else if node.kind == BUTTON.kind {
            let [h, v, min_w, min_h] = env.button.map(|n| n as f32);
            Style {
                align_self: Some(AlignItems::Start),
                padding: Rect { left: length(h), right: length(h), top: length(v), bottom: length(v) },
                min_size: Size { width: length(min_w), height: length(min_h) },
                ..Style::default()
            }
        } else {
            Style::default()
        };
        let text = node.kind != VIEW.kind;
        let taffy = node.taffy;
        self.taffy.set_style(taffy, style).expect("style");
        self.taffy.mark_dirty(taffy).expect("dirty");
        if text {
            self.dirty_text.push(id);
        }
    }

    pub fn env_changed(&mut self, env: &Env) {
        self.cache.clear();
        let ids: Vec<_> = self.nodes.keys().copied().collect();
        for id in ids {
            self.restyle(id, env);
        }
    }

    fn request(node: &Node, width: Width) -> TextReq {
        let text = match node.props.get(&prop::TEXT) {
            Some(Value::Str(s)) => s.clone(),
            _ => String::new(),
        };
        let role = match node.props.get(&prop::ROLE) {
            _ if node.kind == BUTTON.kind => 2,
            Some(Value::Int(r)) => *r,
            _ => 0,
        };
        TextReq { text, role, width }
    }

    /// Lays out and returns the rectangles that changed. Every text was measured at the exact
    /// pixel width it is placed at.
    pub fn layout(&mut self, port: &dyn TextPort) -> Result<Vec<Op>, String> {
        if self.cache.len() > 2048 {
            self.cache.clear();
        }
        if self.prefetch {
            let mut wanted: Vec<TextReq> = Vec::new();
            for id in &self.dirty_text {
                for width in [Width::MaxContent, Width::MinContent] {
                    let request = Self::request(&self.nodes[id], width);
                    if !self.cache.contains_key(&request) && !wanted.contains(&request) {
                        wanted.push(request);
                    }
                }
            }
            if !wanted.is_empty() {
                self.port_calls += 1;
                self.port_requests += wanted.len() as u32;
                let sizes = port.measure(&wanted)?;
                if sizes.len() != wanted.len() {
                    return Err("text port answered the wrong number of requests".into());
                }
                self.cache.extend(wanted.into_iter().zip(sizes));
            }
        }
        self.dirty_text.clear();
        let mut forced: HashMap<u64, i32> = HashMap::new();
        for pass in 0.. {
            let mut error = None;
            let root = self.nodes[&ROOT].taffy;
            let space = Size::MAX_CONTENT;
            let (nodes, cache) = (&self.nodes, &mut self.cache);
            let (calls, requests) = (&mut self.port_calls, &mut self.port_requests);
            let mut measure = |request: TextReq| -> TextSize {
                if let Some(size) = cache.get(&request) {
                    return *size;
                }
                *calls += 1;
                *requests += 1;
                match port.measure(std::slice::from_ref(&request)) {
                    Ok(sizes) if sizes.len() == 1 => {
                        cache.insert(request, sizes[0]);
                        sizes[0]
                    }
                    Ok(_) => TextSize { w: 0, h: 0, lines: 0 },
                    Err(e) => {
                        error.get_or_insert(e);
                        TextSize { w: 0, h: 0, lines: 0 }
                    }
                }
            };
            self.taffy
                .compute_layout_with_measure(root, space, |known, available, _, context, _| {
                    let Some(id) = context else { return Size::ZERO };
                    let node = &nodes[id];
                    if node.kind == VIEW.kind {
                        return Size::ZERO;
                    }
                    let natural = measure(Self::request(node, Width::MaxContent));
                    let limit = forced.get(id).map(|w| *w as f32).or(known.width).or(match available.width {
                        AvailableSpace::Definite(w) => Some(w),
                        AvailableSpace::MinContent => {
                            Some(measure(Self::request(node, Width::MinContent)).w as f32)
                        }
                        AvailableSpace::MaxContent => None,
                    });
                    // Known widths are filled; available widths only cap.
                    let width = match (known.width, limit) {
                        (Some(w), _) => w,
                        (None, Some(w)) => w.min(natural.w as f32),
                        (None, None) => natural.w as f32,
                    };
                    let exact = forced.get(id).copied().unwrap_or(width.round() as i32);
                    let size = measure(Self::request(node, Width::Exact(exact)));
                    Size { width, height: known.height.unwrap_or(size.h as f32) }
                })
                .map_err(|e| e.to_string())?;
            if let Some(e) = error {
                return Err(e);
            }
            // Snap absolute edges once, then derive local rectangles by subtraction.
            let mut places = Vec::new();
            let mut retry = false;
            let mut stack = vec![(ROOT, 0.0f32, 0.0f32, 0i32, 0i32)];
            while let Some((id, ox, oy, px, py)) = stack.pop() {
                let node = &self.nodes[&id];
                let l = self.taffy.layout(node.taffy).map_err(|e| e.to_string())?;
                let (ax, ay) = (ox + l.location.x, oy + l.location.y);
                let edge = |v: f32| v.round() as i32;
                let (x0, y0) = (edge(ax), edge(ay));
                let (x1, y1) = (edge(ax + l.size.width), edge(ay + l.size.height));
                let rect = [x0 - px, y0 - py, x1 - x0, y1 - y0];
                if node.kind != VIEW.kind {
                    let inner = rect[2] - edge(l.padding.left) - edge(l.padding.right);
                    let key = Self::request(node, Width::Exact(inner));
                    let used = forced.get(&id).copied().unwrap_or(l.content_box_width().round() as i32);
                    if !self.cache.contains_key(&key) || used != inner {
                        forced.insert(id, inner);
                        self.taffy.mark_dirty(node.taffy).map_err(|e| e.to_string())?;
                        retry = true;
                    }
                }
                stack.extend(node.children.iter().map(|c| (*c, ax, ay, x0, y0)));
                places.push((id, rect));
            }
            if !retry {
                let mut out = Vec::new();
                for (id, rect) in places {
                    if let Some(node) = self.nodes.get_mut(&id)
                        && node.rect != rect
                    {
                        node.rect = rect;
                        out.push(Op::Place { id, x: rect[0], y: rect[1], w: rect[2], h: rect[3] });
                    }
                }
                return Ok(out);
            }
            if pass == 2 {
                return Err("layout did not settle".into());
            }
        }
        unreachable!()
    }

    /// The whole committed tree, parents first.
    pub fn snapshot(&self) -> Vec<Op> {
        let mut ops = Vec::new();
        let mut stack = vec![(ROOT, None, 0u32)];
        while let Some((id, parent, index)) = stack.pop() {
            let node = &self.nodes[&id];
            let schema = [&VIEW, &TEXT, &BUTTON].into_iter().find(|s| s.kind == node.kind).unwrap_or(&VIEW);
            ops.push(Op::Create { id, kind: node.kind });
            if !node.props.is_empty() {
                ops.push(Op::Set { id, format: self.format, payload: encode_props(self.format, schema, &node.props) });
            }
            if let Some(parent) = parent {
                ops.push(Op::Insert { parent, id, index });
            }
            if let Some((binding, _)) = node.binding {
                ops.push(Op::Bind { id, binding });
            }
            let [x, y, w, h] = node.rect;
            ops.push(Op::Place { id, x, y, w, h });
            stack.extend(node.children.iter().enumerate().rev().map(|(i, c)| (*c, Some(id), i as u32)));
        }
        ops
    }
}
