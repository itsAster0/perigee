//! A real tree in front of the layout, and a mirror that keeps what a renderer would have.

#![allow(dead_code, reason = "each test file uses its own part")]

use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};

use perigee_builtins::components;
use perigee_layout::{CacheLimits, Layout, LayoutFault};
use perigee_test::{FakeMeasurer, Mirror};
use perigee_types::env::{ControlMetrics, Metrics};
use perigee_types::geometry::Edges;
use perigee_types::schema::{
    A11yRole, A11ySpec, ChildRule, ComponentSpec, ComponentTable, Kind, Measure, PropSpec, Version,
};
use perigee_types::shared::{Group, id};
use perigee_types::wire::{Changes, NodeRecord, Op};
use perigee_types::{ComponentId, Env, NodeId, OwnerId, PropId, PxRect, Value};
use perigee_ui::{Tree, Txn, UiLimits};

pub const SURFACE: NodeId = NodeId::SURFACE;

pub const CACHE: CacheLimits = CacheLimits {
    entries: 1024,
    bytes: 2 << 20,
};

/// Measured in task 4b, in logical units.
pub fn controls(generation: u32) -> Arc<Metrics> {
    let button = |sides| ControlMetrics {
        inset: Edges {
            start: sides,
            top: 8.0,
            end: sides,
            bottom: 8.0,
        },
        min_width: 58.0,
        min_height: 40.0,
    };
    let fixed = ControlMetrics {
        inset: Edges::default(),
        min_width: 52.0,
        min_height: 32.0,
    };
    let controls = [
        ("button.filled", button(24.0)),
        ("button.tonal", button(24.0)),
        ("button.outlined", button(24.0)),
        ("button.plain", button(12.0)),
        ("switch", fixed),
    ];
    Arc::new(Metrics {
        generation,
        controls: BTreeMap::from(controls.map(|(name, it)| (name.to_owned(), it))),
    })
}

pub fn env(width: i32, height: i32, density: f32) -> Env {
    Env {
        viewport_px: (width, height),
        density,
        metrics: controls(1),
        ..Env::default()
    }
}

fn leaf(name: &'static str, measure: Measure) -> ComponentSpec {
    ComponentSpec {
        name: name.into(),
        version: Version { major: 1, minor: 0 },
        fingerprint: 1,
        groups: vec![Group::Item],
        props: vec![],
        events: vec![],
        children: ChildRule::None,
        measure,
        a11y: A11ySpec {
            role: A11yRole::None,
            name_from: None,
        },
        platforms: vec![],
        behaviors: vec![],
        variants: None,
        grants: vec![],
    }
}

static TABLE: LazyLock<Arc<ComponentTable>> = LazyLock::new(|| {
    let mut specs = components::components();
    specs.push(leaf("switch", Measure::Fixed("switch".into())));
    let mut map = leaf("map", Measure::Island(Some((100.0, 50.0))));
    map.props = vec![
        PropSpec::new(1, "query", Kind::Str),
        PropSpec::new(2, "tint", Kind::Color).paint(),
    ];
    specs.push(map);
    specs.push(leaf("strict map", Measure::Island(None)));
    Arc::new(ComponentTable::new(specs).expect("unique names"))
});

pub struct Stage {
    pub tree: Tree,
    pub layout: Layout,
    pub port: FakeMeasurer,
    pub env: Env,
    /// Has only what was published.
    pub mirror: Mirror,
    /// Committed by the tree while layout failed.
    held: Vec<Op>,
}

pub type Result<T> = std::result::Result<T, LayoutFault>;

impl Stage {
    pub fn new(env: Env) -> Self {
        Self::with_cache(env, CACHE)
    }

    pub fn with_cache(env: Env, cache: CacheLimits) -> Self {
        let table = TABLE.clone();
        let limits = UiLimits {
            nodes: 20_000,
            depth: 100,
        };
        Self {
            tree: Tree::new(table.clone(), limits),
            layout: Layout::new(table, cache),
            port: FakeMeasurer::default(),
            env,
            mirror: Mirror::default(),
            held: Vec::new(),
        }
    }

    /// Returns the operations of the layout alone.
    pub fn edit<T>(&mut self, edit: impl FnOnce(&mut Txn<'_>) -> T) -> Result<(T, Vec<Op>)> {
        let mut txn = self.tree.begin();
        let value = edit(&mut txn);
        let changes = txn.commit();
        let places = self.layout.apply(&changes, &self.env, &self.port);
        self.held.extend(changes.ops);
        let places = places?;
        assert!(
            places
                .iter()
                .all(|op| matches!(op, Op::Place { .. } | Op::ShiftChildren { .. }))
        );
        self.mirror.apply(&std::mem::take(&mut self.held));
        self.mirror.apply(&places);
        assert_eq!(self.layout.len(), self.tree.len());
        let mut records = self.tree.snapshot();
        self.layout.fill(&mut records);
        assert_eq!(records, self.mirror.records(), "a snapshot shows the same");
        Ok((value, places))
    }

    pub fn build<T>(&mut self, edit: impl FnOnce(&mut Txn<'_>) -> T) -> T {
        self.edit(edit).expect("a layout").0
    }

    /// Lays out again without touching the tree.
    pub fn again(&mut self) -> Result<Vec<Op>> {
        self.edit(|_| ()).map(|(_, places)| places)
    }

    pub fn record(&self, id: NodeId) -> NodeRecord {
        let records = self.mirror.records();
        let found = records.into_iter().find(|record| record.id == id);
        found.expect("the node is on screen")
    }

    /// `x, y, w, h`
    pub fn rect(&self, id: NodeId) -> (i32, i32, i32, i32) {
        let PxRect { x, y, w, h } = self.record(id).rect;
        (x, y, w, h)
    }
}

pub fn kind(name: &str) -> ComponentId {
    TABLE.find(name).expect("a component").0
}

/// The changes that build a whole tree at once.
pub fn from_records(records: &[NodeRecord]) -> Changes {
    let mut changes = Changes::default();
    let mut sizes = BTreeMap::new();
    for record in records {
        let (id, parent) = (record.id, record.parent.unwrap_or(SURFACE));
        let index = sizes.entry(parent).or_insert(0_u32);
        let (kind, props) = (record.kind, record.props.clone());
        changes.ops.extend([
            Op::Create { id, kind },
            Op::Set { id, props },
            Op::Insert {
                parent,
                id,
                index: *index,
            },
        ]);
        *index += 1;
        changes.dirty.geometry.insert(id);
    }
    changes
}

pub type Style<'a> = &'a [(PropId, Value)];

pub fn node(txn: &mut Txn<'_>, parent: NodeId, kind: &str, style: Style<'_>) -> NodeId {
    let node = txn.create(OwnerId(0), self::kind(kind)).expect("room");
    for (prop, value) in style {
        txn.set(node, *prop, value).expect("a valid prop");
    }
    txn.insert(parent, node, None).expect("a place");
    node
}

pub fn view(txn: &mut Txn<'_>, parent: NodeId, style: Style<'_>) -> NodeId {
    node(txn, parent, "@perigee/view", style)
}

pub fn text(txn: &mut Txn<'_>, parent: NodeId, words: &str, style: Style<'_>) -> NodeId {
    let mut all = vec![(components::text::TEXT, words.into())];
    all.extend_from_slice(style);
    node(txn, parent, "@perigee/text", &all)
}

pub fn button(txn: &mut Txn<'_>, parent: NodeId, label: &str, style: Style<'_>) -> NodeId {
    let mut all = vec![(components::button::LABEL, label.into())];
    all.extend_from_slice(style);
    node(txn, parent, "@perigee/button", &all)
}

pub fn row() -> (PropId, Value) {
    (id::DIRECTION, "row".into())
}

pub fn n(value: f64) -> Value {
    Value::Number(value)
}
