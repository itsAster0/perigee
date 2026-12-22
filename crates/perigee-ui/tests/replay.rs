//! A renderer that follows the operations always ends up with the same tree.

#![forbid(unsafe_code)]

mod common;

use common::{MOUNT, kind, tree, view};
use perigee_builtins::components::{text, view as view_spec};
use perigee_test::Mirror;
use perigee_types::shared::id::{BACKGROUND, THEME};
use perigee_types::value::{Color, ColorPart, ColorRole};
use perigee_types::wire::{NodeRecord, Op};
use perigee_types::{EventSet, NodeId, OwnerId, PropValue, Value};
use perigee_ui::{SURFACE, Tree, Txn};
use proptest::prelude::*;

/// Numbers pick from whatever exists at that point, so most steps do something.
#[derive(Clone, Debug)]
enum Step {
    View(usize),
    Text(usize, u8),
    Words(usize, u8),
    Color(usize, bool),
    Disable(usize, bool),
    Bind(usize),
    Place(usize, usize, usize),
    /// Places the children of a visible node again, in an order that the numbers decide. Some
    /// go to another node instead.
    Shuffle(usize, Vec<u8>),
    Remove(usize),
    OpenOwner(usize),
    ReleaseOwner(usize),
}

fn step() -> impl Strategy<Value = Step> {
    let pick = 0..1_000_usize;
    prop_oneof![
        4 => pick.clone().prop_map(Step::View),
        4 => (pick.clone(), 0..4_u8).prop_map(|(owner, words)| Step::Text(owner, words)),
        2 => (pick.clone(), 0..4_u8).prop_map(|(id, words)| Step::Words(id, words)),
        1 => (pick.clone(), prop::bool::ANY).prop_map(|(id, on)| Step::Color(id, on)),
        1 => (pick.clone(), prop::bool::ANY).prop_map(|(id, on)| Step::Disable(id, on)),
        1 => pick.clone().prop_map(Step::Bind),
        12 => (pick.clone(), pick.clone(), pick.clone()).prop_map(|(a, b, c)| Step::Place(a, b, c)),
        4 => (pick.clone(), prop::collection::vec(0..20_u8, 8))
            .prop_map(|(id, order)| Step::Shuffle(id, order)),
        1 => pick.clone().prop_map(Step::Remove),
        2 => pick.clone().prop_map(Step::OpenOwner),
        1 => pick.prop_map(Step::ReleaseOwner),
    ]
}

/// Refused steps are part of it. They must not leave anything half done.
fn replay(
    txn: &mut Txn<'_>,
    nodes: &mut Vec<NodeId>,
    owners: &mut Vec<OwnerId>,
    visible: &[NodeRecord],
    steps: &[Step],
) {
    let color = Value::record([
        ("kind", "color".into()),
        ("role", "accent".into()),
        ("part", "ink".into()),
    ]);
    for step in steps {
        let node = |pick: &usize| nodes[pick % nodes.len()];
        let owner = |pick: &usize| owners[pick % owners.len()];
        let words = |pick: &u8| Value::Str("word ".repeat(usize::from(*pick)));
        match step {
            Step::View(pick) => nodes.extend(txn.create(owner(pick), kind("@perigee/view"))),
            Step::Text(pick, text) => {
                let id = txn.create(owner(pick), kind("@perigee/text"));
                if let Ok(id) = id {
                    txn.set(id, text::TEXT, &words(text)).expect("valid");
                    nodes.push(id);
                }
            }
            Step::Words(id, text) => drop(txn.set(node(id), text::TEXT, &words(text))),
            Step::Color(id, true) => drop(txn.set(node(id), text::COLOR, &color)),
            Step::Color(id, false) => drop(txn.reset(node(id), text::COLOR)),
            Step::Disable(id, on) => {
                drop(txn.set(node(id), view_spec::DISABLED, &Value::Bool(*on)));
            }
            Step::Bind(id) => drop(txn.bind(node(id), EventSet(1))),
            Step::Place(parent, id, before) => {
                let before = Some(node(before)).filter(|id| *id != SURFACE);
                let placed = txn.place(node(parent), node(id), before);
                if placed.is_err() {
                    drop(txn.place(node(parent), node(id), None));
                }
            }
            Step::Shuffle(_, _) if visible.is_empty() => {}
            Step::Shuffle(pick, order) => {
                let parent = visible[pick % visible.len()].id;
                let children = visible.iter().filter(|node| node.parent == Some(parent));
                let mut children: Vec<_> = children.zip(order).collect();
                children.sort_by_key(|(_, order)| **order);
                for (child, order) in children {
                    let other = visible[usize::from(*order) % visible.len()].id;
                    let to = if order % 5 == 0 { other } else { parent };
                    drop(txn.place(to, child.id, None));
                }
            }
            Step::Remove(id) => drop(txn.remove(node(id))),
            Step::OpenOwner(parent) => owners.extend(txn.open_owner(owner(parent))),
            // The mount lives as long as the test.
            Step::ReleaseOwner(id) if owner(id) != MOUNT => drop(txn.release_owner(owner(id))),
            Step::ReleaseOwner(_) => {}
        }
    }
}

/// Something to start from, since random steps rarely build a tree with a root.
fn plant(tree: &mut Tree, nodes: &mut Vec<NodeId>) -> Vec<Op> {
    let mut txn = tree.begin();
    let mut parents = vec![SURFACE];
    for children in [1, 3, 9] {
        let level: Vec<_> = (0..children).map(|_| view(&mut txn, MOUNT)).collect();
        for (at, id) in level.iter().enumerate() {
            let parent = parents[at % parents.len()];
            txn.place(parent, *id, None).expect("room");
        }
        nodes.extend(&level);
        parents = level;
    }
    txn.commit().ops
}

proptest! {
    #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn replaying_ops_reproduces_tree(
        turns in prop::collection::vec((prop::collection::vec(step(), 1..25), 0..5_u8), 1..8),
    ) {
        let mut tree = tree();
        let (mut nodes, mut owners) = (vec![], vec![MOUNT]);
        let mut mirror = Mirror::default();
        mirror.apply(&plant(&mut tree, &mut nodes));
        for (steps, dice) in turns {
            let before = tree.snapshot();
            let size = tree.len();
            let mut txn = tree.begin();
            replay(&mut txn, &mut nodes, &mut owners, &before, &steps);
            if dice == 0 {
                txn.abort();
                prop_assert_eq!(tree.snapshot(), before);
                prop_assert_eq!(tree.len(), size);
            } else {
                let changes = txn.commit();
                mirror.apply(&changes.ops);
                for id in &changes.dirty.geometry {
                    prop_assert!(tree.binding(*id).is_some(), "only live nodes are dirty");
                }
                prop_assert_eq!(mirror.records(), tree.snapshot());
            }
        }
        let changes = tree.dispose_owner(MOUNT).expect("the mount");
        mirror.apply(&changes.ops);
        prop_assert_eq!(mirror.records(), vec![]);
        prop_assert!(tree.is_empty());
    }
}

fn scope(role: ColorRole, light: &str) -> Value {
    let name = match role {
        ColorRole::Surface => "surface",
        ColorRole::Accent => "accent",
        ColorRole::Critical => "critical",
        ColorRole::Secondary => "secondary",
        ColorRole::Tertiary => "tertiary",
        ColorRole::SurfaceLowest => "surface_lowest",
        ColorRole::SurfaceLow => "surface_low",
        ColorRole::SurfaceContainer => "surface_container",
        ColorRole::SurfaceHigh => "surface_high",
        ColorRole::SurfaceHighest => "surface_highest",
        ColorRole::Outline => "outline",
        ColorRole::AccentContainer => "accent_container",
        ColorRole::SecondaryContainer => "secondary_container",
        ColorRole::TertiaryContainer => "tertiary_container",
        ColorRole::SurfaceVariant => "surface_variant",
        ColorRole::OutlineVariant => "outline_variant",
    };
    let color = || {
        Value::record([
            ("kind", "color".into()),
            ("light", light.into()),
            ("dark", light.into()),
        ])
    };
    let pair = Value::record([("fill", color()), ("ink", color())]);
    Value::List(vec![Value::record([(name, pair)])])
}

/// The color that a renderer finds for a role: the nearest override, or the theme's own.
fn resolve(records: &[NodeRecord], id: NodeId, role: ColorRole) -> Option<u32> {
    let mut next = Some(id);
    while let Some(id) = next {
        let node = records.iter().find(|node| node.id == id)?;
        if let Some(PropValue::Scopes(scopes)) = node.props.get(&THEME)
            && let Some((Color::Literal(fill), _)) =
                scopes.iter().rev().find_map(|scope| scope.get(&role))
        {
            return Some(fill.light);
        }
        next = node.parent;
    }
    None
}

#[test]
fn roles_resolve_the_same_after_every_recovery() {
    let mut tree = tree();
    let mut txn = tree.begin();
    let [root, outer, inner, leaf] = [(); 4].map(|()| view(&mut txn, MOUNT));
    txn.place(SURFACE, root, None).expect("a root");
    txn.place(root, outer, None).expect("room");
    txn.place(outer, inner, None).expect("room");
    txn.place(inner, leaf, None).expect("room");
    let accent = |light| scope(ColorRole::Accent, light);
    txn.set(outer, THEME, &accent("#111111")).expect("valid");
    txn.set(inner, THEME, &accent("#222222")).expect("valid");
    let fill = Value::record([
        ("kind", "color".into()),
        ("role", "accent".into()),
        ("part", "fill".into()),
    ]);
    txn.set(leaf, BACKGROUND, &fill).expect("valid");
    let mut mirror = Mirror::default();
    mirror.apply(&txn.commit().ops);

    let check = |tree: &Tree, mirror: &Mirror, accent: Option<u32>| {
        let records = tree.snapshot();
        assert_eq!(mirror.records(), records);
        for records in [&records, &Mirror::from_snapshot(&records).records()] {
            assert_eq!(resolve(records, leaf, ColorRole::Accent), accent);
            assert_eq!(resolve(records, leaf, ColorRole::Critical), None);
        }
        let background = &records.last().expect("the leaf").props;
        let role = PropValue::Color(Color::Role(ColorRole::Accent, ColorPart::Fill));
        assert!(
            background.values().any(|value| *value == role),
            "still a role"
        );
    };
    check(&tree, &mirror, Some(0xFF22_2222));

    // Clearing the inner one uncovers the outer one, and only repaints.
    let mut txn = tree.begin();
    txn.reset(inner, THEME).expect("valid");
    let changes = txn.commit();
    assert!(changes.dirty.geometry.is_empty());
    mirror.apply(&changes.ops);
    check(&tree, &mirror, Some(0xFF11_1111));

    // Out of the outer scope, and then back while its color changes.
    let mut txn = tree.begin();
    txn.move_(root, inner, None).expect("room");
    mirror.apply(&txn.commit().ops);
    check(&tree, &mirror, None);
    let mut txn = tree.begin();
    txn.move_(outer, inner, None).expect("room");
    txn.set(outer, THEME, &accent("#333333")).expect("valid");
    mirror.apply(&txn.commit().ops);
    check(&tree, &mirror, Some(0xFF33_3333));

    // A failed attempt inside, with its own scope, and a bad reference, both without a trace.
    let mut txn = tree.begin();
    let attempt = txn.open_owner(MOUNT).expect("an owner");
    let staged = view(&mut txn, attempt);
    txn.set(staged, THEME, &accent("#444444")).expect("valid");
    txn.place(inner, staged, None).expect("room");
    let unknown = Value::List(vec![Value::record([("brand", Value::Null)])]);
    txn.set(inner, THEME, &unknown).expect_err("no such role");
    txn.release_owner(attempt).expect("alive");
    let changes = txn.commit();
    assert_eq!(changes, Default::default());
    check(&tree, &mirror, Some(0xFF33_3333));
}
