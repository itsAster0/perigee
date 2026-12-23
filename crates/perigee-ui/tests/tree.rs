//! Which changes the tree accepts, and what a committed one tells the renderer.

#![forbid(unsafe_code)]

mod common;

use common::{MOUNT, kind, limited, tree, view};
use perigee_builtins::components::{text, view as view_spec};
use perigee_test::Mirror;
use perigee_types::error::FaultCode;
use perigee_types::shared::id;
use perigee_types::wire::Op;
use perigee_types::{BindingGen, ComponentId, EventSet, NodeId, OwnerId, PropValue, Value};
use perigee_ui::{SURFACE, Tree, Txn, UiFault, UiLimits};

const PRESS: EventSet = EventSet(1);

fn label(txn: &mut Txn<'_>, owner: OwnerId, words: &str) -> NodeId {
    let id = txn.create(owner, kind("@perigee/text")).expect("a text");
    txn.set(id, text::TEXT, &words.into()).expect("its words");
    id
}

/// A root with three texts, committed.
fn three() -> (Tree, NodeId, [NodeId; 3]) {
    let mut tree = tree();
    let mut txn = tree.begin();
    let root = view(&mut txn, MOUNT);
    txn.insert(SURFACE, root, None).expect("a root");
    let texts = ["a", "b", "c"].map(|words| {
        let id = label(&mut txn, MOUNT, words);
        txn.insert(root, id, None).expect("room");
        id
    });
    txn.commit();
    (tree, root, texts)
}

fn code<T: std::fmt::Debug>(result: Result<T, UiFault>) -> FaultCode {
    result.expect_err("refused").code
}

#[test]
fn a_new_tree_is_created_from_the_top() {
    let mut tree = tree();
    let mut txn = tree.begin();
    // The way scripts build: children first.
    let words = label(&mut txn, MOUNT, "hi");
    let root = view(&mut txn, MOUNT);
    txn.bind(root, PRESS).expect("views have on_press");
    txn.place(root, words, None).expect("room");
    txn.place(SURFACE, root, None).expect("a root");
    let changes = txn.commit();
    let expected = [
        Op::Create {
            id: root,
            kind: kind("@perigee/view"),
        },
        Op::Bind {
            id: root,
            binding_gen: BindingGen(1),
            events: PRESS,
        },
        Op::Create {
            id: words,
            kind: kind("@perigee/text"),
        },
        Op::SetText {
            id: words,
            prop: text::TEXT,
            text: "hi".into(),
        },
        Op::Insert {
            parent: SURFACE,
            id: root,
            index: 0,
        },
        Op::Insert {
            parent: root,
            id: words,
            index: 0,
        },
    ];
    assert_eq!(changes.ops, expected);
    assert_eq!(changes.dirty.geometry, [words, root].into());
}

#[test]
fn aborted_txn_leaves_no_trace() {
    let (mut tree, root, [a, b, c]) = three();
    let before = tree.snapshot();
    let mut txn = tree.begin();
    let owner = txn.open_owner(MOUNT).expect("an owner");
    let extra = label(&mut txn, owner, "d");
    txn.insert(root, extra, Some(a)).expect("room");
    txn.set(a, text::TEXT, &"changed".into()).expect("valid");
    txn.reset(root, view_spec::DISABLED).expect("nothing to do");
    txn.bind(root, PRESS).expect("valid");
    txn.remove(b).expect("there");
    txn.move_(root, c, Some(a)).expect("there");
    txn.abort();
    assert_eq!(tree.snapshot(), before);

    // Neither do owners: releasing the mount still finds every node, and the new one is gone.
    let mut txn = tree.begin();
    assert_eq!(code(txn.open_owner(owner)), FaultCode::StaleHandle);
    assert_eq!(code(txn.remove(extra)), FaultCode::StaleHandle);
    txn.remove(b).expect("still there");
    txn.release_owner(MOUNT).expect("the mount");
    drop(txn);
    assert_eq!(tree.snapshot(), before);
    let changes = tree.dispose_owner(MOUNT).expect("the mount");
    assert_eq!(changes.ops, [Op::Remove { id: root }]);
    assert!(tree.is_empty());
}

#[test]
fn abort_subtree_preserves_sibling_changes() {
    let (mut tree, root, [a, _, c]) = three();
    let mut txn = tree.begin();
    txn.set(a, text::TEXT, &"healthy".into()).expect("valid");
    let attempt = txn.open_owner(MOUNT).expect("an owner");
    let inner = txn.open_owner(attempt).expect("an owner");
    let panel = view(&mut txn, attempt);
    let words = label(&mut txn, inner, "staged");
    txn.bind(panel, PRESS).expect("valid");
    txn.place(panel, words, None).expect("room");
    txn.place(root, panel, Some(c)).expect("room");
    txn.release_owner(attempt).expect("the attempt failed");
    let fallback = txn.open_owner(MOUNT).expect("an owner");
    let sorry = label(&mut txn, fallback, "sorry");
    txn.place(root, sorry, Some(c)).expect("room");

    let changes = txn.commit();
    let touched = |op: &Op| !matches!(op, Op::Create { id, .. } if *id != sorry);
    assert!(changes.ops.iter().all(touched), "{:?}", changes.ops);
    assert_eq!(changes.ops.len(), 4, "set, create, set, insert");
    assert_eq!(tree.binding(panel), None);
    let mut txn = tree.begin();
    assert_eq!(code(txn.open_owner(inner)), FaultCode::StaleHandle);
}

#[test]
fn a_failed_turn_takes_its_nested_fallback_along() {
    let (mut tree, root, [a, ..]) = three();
    let before = tree.snapshot();
    let mut txn = tree.begin();
    let outer = txn.open_owner(MOUNT).expect("an owner");
    let attempt = txn.open_owner(outer).expect("an owner");
    let broken = view(&mut txn, attempt);
    txn.place(root, broken, None).expect("room");
    txn.release_owner(attempt).expect("the inner part failed");
    let fallback = txn.open_owner(outer).expect("an owner");
    let sorry = label(&mut txn, fallback, "sorry");
    txn.place(root, sorry, None).expect("room");
    txn.release_owner(outer)
        .expect("then the outer part failed");
    txn.set(a, text::TEXT, &"healthy".into()).expect("valid");
    let changes = txn.commit();
    assert_eq!(
        changes.ops,
        [Op::SetText {
            id: a,
            prop: text::TEXT,
            text: "healthy".into(),
        }]
    );
    assert_eq!(tree.len(), before.len());
    let mut txn = tree.begin();
    for owner in [outer, attempt, fallback] {
        assert_eq!(code(txn.open_owner(owner)), FaultCode::StaleHandle);
    }
}

#[test]
fn cycle_rejected() {
    let mut tree = tree();
    let mut txn = tree.begin();
    let [a, b, c] = [(); 3].map(|()| view(&mut txn, MOUNT));
    txn.place(SURFACE, a, None).expect("a root");
    txn.place(a, b, None).expect("room");
    txn.place(b, c, None).expect("room");
    assert_eq!(code(txn.move_(c, b, None)), FaultCode::InvalidChild);
    assert_eq!(code(txn.move_(b, b, None)), FaultCode::InvalidChild);
    let [x, y] = [(); 2].map(|()| view(&mut txn, MOUNT));
    txn.place(x, y, None).expect("room");
    assert_eq!(code(txn.place(y, x, None)), FaultCode::InvalidChild);
}

#[test]
fn dangling_parent_rejected() {
    let (mut tree, root, [a, b, c]) = three();
    let mut txn = tree.begin();
    let extra = label(&mut txn, MOUNT, "d");
    let gone = view(&mut txn, MOUNT);
    txn.remove(gone).expect("there");
    assert_eq!(code(txn.insert(gone, extra, None)), FaultCode::StaleHandle);
    assert_eq!(
        code(txn.insert(NodeId(99), extra, None)),
        FaultCode::StaleHandle
    );
    assert_eq!(
        code(txn.insert(root, NodeId(99), None)),
        FaultCode::StaleHandle
    );
    assert_eq!(code(txn.remove(SURFACE)), FaultCode::StaleHandle);
    // Next to something that isn't in that parent, or next to itself.
    txn.remove(b).expect("there");
    for before in [b, gone, root, extra] {
        let result = txn.insert(root, extra, Some(before));
        assert_eq!(code(result), FaultCode::InvalidChild);
    }
    assert_eq!(code(txn.insert(root, a, None)), FaultCode::InvalidChild);
    assert_eq!(code(txn.move_(root, extra, None)), FaultCode::InvalidChild);
    let unplaced = view(&mut txn, MOUNT);
    assert_eq!(code(txn.move_(unplaced, c, None)), FaultCode::InvalidChild);
}

#[test]
fn child_rule_enforced() {
    let (mut tree, _, [a, ..]) = three();
    let mut txn = tree.begin();
    let child = view(&mut txn, MOUNT);
    let fault = txn
        .insert(a, child, None)
        .expect_err("a text has no children");
    assert_eq!(fault.code, FaultCode::InvalidChild);
    assert_eq!(fault.message, "@perigee/text can't contain @perigee/view");
    assert_eq!(
        code(txn.insert(SURFACE, child, None)),
        FaultCode::InvalidChild
    );
}

#[test]
fn props_are_checked_before_they_are_stored() {
    let (mut tree, root, [a, ..]) = three();
    let before = tree.snapshot();
    let mut txn = tree.begin();
    let private = Value::Str("secret".into());
    let fault = txn
        .set(root, view_spec::DISABLED, &private)
        .expect_err("not a boolean");
    assert_eq!(fault.code, FaultCode::InvalidProp);
    assert!(!fault.message.contains("secret"), "{fault}");
    assert_eq!(
        code(txn.set(a, id::ROW_GAP, &Value::Number(1.0))),
        FaultCode::InvalidProp
    );
    assert_eq!(code(txn.reset(a, text::TEXT)), FaultCode::InvalidProp);
    assert_eq!(code(txn.bind(a, PRESS)), FaultCode::InvalidProp);
    assert_eq!(
        code(txn.create(MOUNT, ComponentId(99))),
        FaultCode::InvalidArgument
    );
    let empty = txn.create(MOUNT, kind("@perigee/text")).expect("a text");
    let fault = txn.place(root, empty, None).expect_err("no words");
    assert_eq!(fault.message, "@perigee/text · text · required");
    txn.commit();
    assert_eq!(tree.snapshot(), before);
}

#[test]
fn limits_hold() {
    let mut tree = limited(UiLimits { nodes: 6, depth: 3 });
    let mut txn = tree.begin();
    let [a, b, c, d] = [(); 4].map(|()| view(&mut txn, MOUNT));
    txn.place(SURFACE, a, None).expect("level 1");
    txn.place(c, d, None).expect("nobody sees it yet");
    txn.place(b, c, None).expect("nobody sees it yet");
    assert_eq!(code(txn.place(a, b, None)), FaultCode::Limit);
    txn.place(a, c, None).expect("levels 2 and 3");
    let e = view(&mut txn, MOUNT);
    assert_eq!(code(txn.place(d, e, None)), FaultCode::Limit);
    view(&mut txn, MOUNT);
    let one_more = txn.create(MOUNT, kind("@perigee/view"));
    assert_eq!(code(one_more), FaultCode::Limit);
    txn.remove(e).expect("there");
    view(&mut txn, MOUNT);
}

#[test]
fn node_ids_never_reused() {
    let mut tree = tree();
    let mut txn = tree.begin();
    let first = view(&mut txn, MOUNT);
    txn.abort();
    let mut txn = tree.begin();
    let second = view(&mut txn, MOUNT);
    txn.remove(second).expect("there");
    let third = view(&mut txn, MOUNT);
    assert!(first < second && second < third);
}

#[test]
fn handler_replacement_emits_bind_even_when_props_are_equal() {
    let (mut tree, root, _) = three();
    for generation in 1..4 {
        let mut txn = tree.begin();
        txn.bind(root, PRESS).expect("valid");
        let changes = txn.commit();
        let bind = Op::Bind {
            id: root,
            binding_gen: BindingGen(generation),
            events: PRESS,
        };
        assert_eq!(changes.ops, [bind]);
        assert!(changes.dirty.geometry.is_empty());
    }
}

#[test]
fn equal_values_and_undone_changes_emit_nothing() {
    let (mut tree, root, [a, b, _]) = three();
    let mut txn = tree.begin();
    txn.set(a, text::TEXT, &"a".into()).expect("valid");
    txn.set(b, text::TEXT, &"other".into()).expect("valid");
    txn.set(b, text::TEXT, &"b".into()).expect("valid");
    txn.move_(root, b, Some(a)).expect("there");
    txn.move_(root, a, Some(b)).expect("and back");
    let changes = txn.commit();
    assert_eq!(changes, Default::default());
}

#[test]
fn only_geometry_asks_for_layout() {
    let (mut tree, root, [a, ..]) = three();
    let mut txn = tree.begin();
    let color = Value::record([
        ("kind", "color".into()),
        ("role", "accent".into()),
        ("part", "ink".into()),
    ]);
    txn.set(a, text::COLOR, &color).expect("valid");
    txn.set(root, view_spec::DISABLED, &Value::Bool(true))
        .expect("valid");
    let changes = txn.commit();
    assert_eq!(changes.ops.len(), 2);
    assert!(changes.dirty.geometry.is_empty());

    let mut txn = tree.begin();
    txn.set(a, text::SIZE, &Value::Number(20.0)).expect("valid");
    txn.reset(a, text::COLOR).expect("valid");
    let changes = txn.commit();
    assert_eq!(changes.dirty.geometry, [a].into());
}

#[test]
fn reordering_moves_as_little_as_possible() {
    let (mut tree, root, [a, b, c]) = three();
    let mut mirror = Mirror::from_snapshot(&tree.snapshot());
    let mut txn = tree.begin();
    txn.move_(root, c, Some(a)).expect("there");
    let changes = txn.commit();
    let expected = Op::Move {
        parent: root,
        id: c,
        index: 0,
    };
    assert_eq!(changes.ops, [expected]);
    assert_eq!(changes.dirty.geometry, [root].into());
    mirror.apply(&changes.ops);

    // Everything placed again, in an order that only one node has to change for.
    let mut txn = tree.begin();
    for id in [a, b, c] {
        txn.place(root, id, None).expect("there");
    }
    let changes = txn.commit();
    assert_eq!(changes.ops.len(), 1);
    mirror.apply(&changes.ops);
    assert_eq!(mirror.records(), tree.snapshot());
}

#[test]
fn parent_and_child_can_trade_places() {
    let mut tree = tree();
    let mut txn = tree.begin();
    let [root, a, b] = [(); 3].map(|()| view(&mut txn, MOUNT));
    txn.place(SURFACE, root, None).expect("a root");
    txn.place(root, a, None).expect("room");
    txn.place(a, b, None).expect("room");
    let mut mirror = Mirror::default();
    mirror.apply(&txn.commit().ops);
    let mut txn = tree.begin();
    txn.move_(root, b, None).expect("out of it");
    txn.move_(b, a, None).expect("and into it");
    mirror.apply(&txn.commit().ops);
    assert_eq!(mirror.records(), tree.snapshot());
}

#[test]
fn dispose_owner_removes_subtree_and_handlers() {
    let (mut tree, root, [a, ..]) = three();
    let mut txn = tree.begin();
    let branch = txn.open_owner(MOUNT).expect("an owner");
    let row = txn.open_owner(branch).expect("an owner");
    let panel = view(&mut txn, branch);
    let words = label(&mut txn, row, "row");
    // Another scope's node inside this one goes along, and one elsewhere goes by itself.
    let guest = label(&mut txn, MOUNT, "guest");
    let elsewhere = label(&mut txn, row, "elsewhere");
    txn.bind(panel, PRESS).expect("valid");
    txn.place(panel, words, None).expect("room");
    txn.place(panel, guest, None).expect("room");
    txn.place(root, panel, None).expect("room");
    txn.place(root, elsewhere, None).expect("room");
    txn.commit();
    assert_eq!(tree.binding(panel).expect("published").events, PRESS);

    let changes = tree.dispose_owner(branch).expect("alive");
    let removed = [Op::Remove { id: panel }, Op::Remove { id: elsewhere }];
    assert_eq!(changes.ops, removed);
    assert_eq!(changes.dirty.geometry, [root].into());
    assert_eq!(tree.binding(panel), None);
    assert!(tree.binding(a).is_some());
    assert_eq!(tree.len(), 4);
    assert_eq!(code(tree.dispose_owner(branch)), FaultCode::StaleHandle);
    assert_eq!(code(tree.dispose_owner(row)), FaultCode::StaleHandle);
}

#[test]
fn unplaced_nodes_stay_private() {
    let (mut tree, root, _) = three();
    let mut txn = tree.begin();
    let panel = view(&mut txn, MOUNT);
    let words = label(&mut txn, MOUNT, "later");
    txn.place(panel, words, None).expect("room");
    assert_eq!(txn.commit(), Default::default());
    assert_eq!(tree.binding(panel), None);
    let mut mirror = Mirror::from_snapshot(&tree.snapshot());
    let mut txn = tree.begin();
    txn.place(root, panel, None).expect("room");
    mirror.apply(&txn.commit().ops);
    assert_eq!(mirror.records(), tree.snapshot());
    assert!(tree.binding(words).is_some());
}

#[test]
fn releasing_mount_twice_does_not_panic() {
    let (mut tree, root, _) = three();
    let mut txn = tree.begin();
    let child = txn.open_owner(MOUNT).expect("child owner");
    let grandchild = txn.open_owner(child).expect("grandchild owner");
    let nested = label(&mut txn, grandchild, "nested");
    txn.place(root, nested, None).expect("room");
    txn.commit();

    // Aborting a mount release restores child owners cleanly.
    {
        let mut txn = tree.begin();
        txn.release_owner(MOUNT).expect("first release");
        txn.release_owner(MOUNT)
            .expect("second release in same txn");
        txn.abort();
    }
    assert!(!tree.is_empty());

    // Committing a mount release twice succeeds cleanly without panicking.
    let first = tree.dispose_owner(MOUNT).expect("first dispose");
    assert_eq!(first.ops, [Op::Remove { id: root }]);
    assert!(tree.is_empty());

    let second = tree.dispose_owner(MOUNT).expect("second dispose");
    assert!(second.ops.is_empty());
    assert!(tree.is_empty());

    let mut txn = tree.begin();
    assert_eq!(code(txn.open_owner(child)), FaultCode::StaleHandle);
    assert_eq!(code(txn.open_owner(grandchild)), FaultCode::StaleHandle);
}

#[test]
fn owner_ancestry_set_validated_and_handle_lease_queries() {
    use std::sync::Arc;

    use perigee_types::schema::{
        A11yRole, A11ySpec, ChildRule, ComponentSpec, ComponentTable, Kind, Measure, PropSpec,
        Version,
    };
    use perigee_types::{AttachmentId, HandleLease, LeaseId, PropId, handle_kind_hash};

    const CONTROLLER: PropId = PropId(1);
    let kind_hash = handle_kind_hash("@acme/maps", "controller");
    let map_spec = ComponentSpec {
        name: "@acme/map".into(),
        version: Version::new(1, 0),
        fingerprint: 11,
        groups: vec![],
        props: vec![
            PropSpec::new(
                CONTROLLER.0,
                "controller",
                Kind::Handle {
                    provider: "@acme/maps".into(),
                    resource: "controller".into(),
                },
            )
            .paint(),
        ],
        events: vec![],
        children: ChildRule::None,
        measure: Measure::Island(Some((100.0, 100.0))),
        a11y: A11ySpec {
            role: A11yRole::None,
            name_from: None,
        },
        platforms: vec![],
        behaviors: vec![],
        variants: None,
        grants: vec!["maps.use".into()],
    };
    let table = Arc::new(ComponentTable::new(vec![map_spec]).expect("unique"));
    let map_kind = table.find("@acme/map").expect("present").0;
    let mut tree = Tree::new(
        table,
        UiLimits {
            nodes: 32,
            depth: 16,
        },
    );

    let mut txn = tree.begin();
    let parent_scope = txn.open_owner(MOUNT).expect("parent scope");
    let child_scope = txn.open_owner(parent_scope).expect("child scope");
    let sibling_scope = txn.open_owner(MOUNT).expect("sibling scope");
    let map_node = txn.create(child_scope, map_kind).expect("map node");

    assert_eq!(txn.owner_of(SURFACE), None);
    assert_eq!(txn.owner_of(map_node), Some(child_scope));
    assert_eq!(txn.component_of(map_node), Some(map_kind));
    assert!(txn.is_owner_ancestor(MOUNT, child_scope));
    assert!(txn.is_owner_ancestor(parent_scope, child_scope));
    assert!(txn.is_owner_ancestor(child_scope, child_scope));
    assert!(!txn.is_owner_ancestor(sibling_scope, child_scope));
    assert!(!txn.is_owner_ancestor(child_scope, parent_scope));

    // set_validated rejects a handle with mismatched kind_hash.
    let wrong_lease = HandleLease {
        lease_id: LeaseId(1),
        attachment: AttachmentId(1),
        kind_hash: handle_kind_hash("@acme/maps", "other"),
        generation: 1,
    };
    assert_eq!(
        code(txn.set_validated(map_node, CONTROLLER, PropValue::Handle(wrong_lease))),
        FaultCode::InvalidProp
    );

    // Valid authorized lease succeeds and emits Op::Set on commit.
    let lease = HandleLease {
        lease_id: LeaseId(7),
        attachment: AttachmentId(2),
        kind_hash,
        generation: 42,
    };
    txn.set_validated(map_node, CONTROLLER, PropValue::Handle(lease))
        .expect("authorized lease");
    txn.place(SURFACE, map_node, None).expect("root");
    let changes = txn.commit();
    assert!(changes.ops.iter().any(|op| matches!(
        op,
        Op::Set { id, props } if *id == map_node && props.get(&CONTROLLER) == Some(&PropValue::Handle(lease))
    )));

    assert_eq!(tree.owner_of(map_node), Some(child_scope));
    assert_eq!(tree.handle_props(), vec![(map_node, CONTROLLER, lease)]);
    assert_eq!(
        tree.nodes_with_handle(42, kind_hash),
        vec![(map_node, CONTROLLER)]
    );
    assert!(tree.nodes_with_handle(99, kind_hash).is_empty());

    // snapshot_with_leases rewrites leases for a new attachment, or strips revoked handles.
    let rewritten = tree.snapshot_with_leases(|id, prop, old| {
        assert_eq!((id, prop, old), (map_node, CONTROLLER, lease));
        Some(HandleLease {
            lease_id: LeaseId(8),
            attachment: AttachmentId(3),
            ..old
        })
    });
    assert_eq!(
        rewritten[0].props.get(&CONTROLLER),
        Some(&PropValue::Handle(HandleLease {
            lease_id: LeaseId(8),
            attachment: AttachmentId(3),
            kind_hash,
            generation: 42,
        }))
    );

    let stripped = tree.snapshot_with_leases(|_, _, _| None);
    assert!(!stripped[0].props.contains_key(&CONTROLLER));
}

#[test]
fn replacing_a_property_keeps_its_map_and_coalesces_writes() {
    let (mut tree, _, [a, _, _]) = three();
    let address = |tree: &Tree| {
        let mut ptr = None;
        tree.visit_stored_snapshot(|id, _, _, props, _, _| {
            if id == a {
                ptr = Some(std::ptr::from_ref(props));
            }
        });
        ptr.unwrap()
    };
    let original = address(&tree);
    let mut txn = tree.begin();
    txn.set_validated(a, text::TEXT, PropValue::Str("first".into()))
        .unwrap();
    txn.set(a, text::TEXT, &"last".into()).unwrap();
    let changes = txn.commit();
    assert_eq!(
        changes.ops,
        [Op::SetText {
            id: a,
            prop: text::TEXT,
            text: "last".into()
        }]
    );
    assert_eq!(changes.dirty.geometry, [a].into());
    assert_eq!(address(&tree), original);
}

#[test]
fn replacing_a_property_then_editing_or_removing_restores_original_on_abort() {
    let (mut tree, _, [a, b, c]) = three();
    let before = tree.snapshot();
    let mut txn = tree.begin();
    for id in [a, b, c] {
        txn.set(id, text::TEXT, &"new".into()).unwrap();
    }
    txn.set(a, text::SIZE, &Value::Number(20.0)).unwrap();
    txn.remove(b).unwrap();
    txn.abort();
    assert_eq!(tree.snapshot(), before);
    let mut txn = tree.begin();
    txn.set(a, text::TEXT, &"new".into()).unwrap();
    txn.set(a, text::SIZE, &Value::Number(20.0)).unwrap();
    let changes = txn.commit();
    assert!(matches!(&changes.ops[..], [Op::Set { id, props }] if *id == a && props.len() == 2));
}
