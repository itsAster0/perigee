//! The sample's own screen.

#![forbid(unsafe_code)]

mod common;

use std::collections::BTreeMap;
use std::{fs, path::PathBuf};

use common::engine::Client;
use common::show::Names;
use common::*;
use perigee_core::{MountKind, MountRequest};
use perigee_types::wire::*;
use perigee_types::*;

#[derive(Clone)]
struct Card {
    id: u32,
    title: String,
    body: String,
}

fn data() -> Vec<Card> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/cards.json");
    let json: serde_json::Value =
        serde_json::from_slice(&fs::read(path).expect("the data")).expect("JSON");
    let text = |card: &serde_json::Value, name: &str| card[name].as_str().expect("text").to_owned();
    (json.as_array().expect("a list").iter())
        .map(|card| Card {
            id: card["id"].as_u64().expect("a number") as u32,
            title: text(card, "title"),
            body: text(card, "body"),
        })
        .collect()
}

fn card_value(card: &Card) -> Value {
    Value::record([
        ("id", Value::Number(f64::from(card.id))),
        ("title", Value::Str(card.title.clone())),
        ("body", Value::Str(card.body.clone())),
    ])
}

fn feed(cards: &[Card]) -> Value {
    Value::record([("cards", Value::List(cards.iter().map(card_value).collect()))])
}

fn edit_delta(seq: usize, card: &Card) -> Value {
    Value::record([
        ("op", Value::Str("edit".to_owned())),
        ("seq", Value::Number(seq as f64)),
        ("card", card_value(card)),
    ])
}

fn reorder_delta(seq: usize, from: usize, to: usize) -> Value {
    Value::record([
        ("op", Value::Str("reorder".to_owned())),
        ("seq", Value::Number(seq as f64)),
        ("from", Value::Number(from as f64)),
        ("to", Value::Number(to as f64)),
    ])
}

fn assert_no_tree_change(ops: &[Op]) {
    let allowed = |op: &Op| {
        matches!(
            op,
            Op::Set { .. }
                | Op::SetText { .. }
                | Op::Reset { .. }
                | Op::Bind { .. }
                | Op::Place { .. }
                | Op::ShiftChildren { .. }
        )
    };
    assert!(ops.iter().all(allowed), "{ops:?}");
}

fn first_card_texts(client: &Client) -> (String, String) {
    let records = client.mirror.records();
    let scroll = records
        .iter()
        .find(|node| node.content.is_some())
        .expect("a scroll container");
    let first_card = records
        .iter()
        .find(|node| node.parent == Some(scroll.id))
        .expect("first card view");
    let mut texts = records
        .iter()
        .filter(|node| node.parent == Some(first_card.id))
        .map(|node| text(node).expect("card text").to_owned());
    let title = texts.next().expect("first card title");
    let body = texts.next().expect("first card body");
    (title, body)
}

fn first_card_title(client: &Client) -> String {
    first_card_texts(client).0
}

/// The host's updates, as in the sample app.
fn tick(cards: &mut [Card], original: &[Card], tick: usize) {
    let id = (tick * 37 % original.len() + 1) as u32;
    let card = cards.iter_mut().find(|card| card.id == id).expect("there");
    card.body = format!("{} Update {tick}.", original[id as usize - 1].body);
}

#[test]
fn cards_headless_snapshot() {
    let original = data()[..5].to_vec();
    let (mut rig, mut client) = start(feed(&original));
    let names = Names::new();
    let mut shown = String::new();
    let mut depths = BTreeMap::new();
    for node in client.mirror.records() {
        let depth = node.parent.map_or(0, |parent| depths[&parent] + 1);
        depths.insert(node.id, depth);
        shown += &(names.node(&node, depth) + "\n");
    }
    let mut cards = original.clone();
    for step in 1..=5 {
        rig.world.clock.advance(500);
        tick(&mut cards, &original, step);
        let before = client.mirror.records();
        let ops = tell(&mut rig, &mut client, feed(&cards));
        let after = client.mirror.records();
        let kind = |id| {
            let mut all = after.iter().chain(&before);
            all.find(|node| node.id == id).expect("a known node").kind
        };
        shown += &format!("\nafter {} ms\n", step * 500);
        for op in &ops {
            shown += &(names.op(op, &kind) + "\n");
        }
    }
    insta::with_settings!({
        snapshot_path => "../../snapshots",
        prepend_module_to_snapshot => false,
        omit_expression => true,
    }, { insta::assert_snapshot!("cards", shown) });
}

#[test]
fn press_changes_only_what_shows_it() {
    let cards = data();
    let (mut rig, mut client) = start(feed(&cards));
    let header = showing(&client, "Cards").id;
    let ops = press(&mut rig, &mut client, &cards[16].title);
    assert_kept(&ops);
    assert_eq!(sets(&ops), [header]);
    assert_eq!(showing(&client, "Card 17").id, header);
    let ops = press(&mut rig, &mut client, "Clear");
    assert_eq!(sets(&ops), [header]);
    assert_eq!(showing(&client, "Cards").id, header);

    let count = showing(&client, "Count: 0").id;
    for now in 1..=2 {
        let ops = press(&mut rig, &mut client, "Add");
        assert_kept(&ops);
        assert_eq!(sets(&ops), [count]);
        assert_eq!(showing(&client, &format!("Count: {now}")).id, count);
    }
}

#[test]
fn screens_select_for_themselves() {
    let cards = data();
    let (mut rig, mut first) = start(feed(&cards));
    let mount = rig.engine.handle.mount(MountRequest {
        surface: SurfaceId(2),
        kind: MountKind::Ui,
        bundle: rig.bundle.clone(),
        env: phone(),
        input: Some(feed(&cards)),
    });
    let mut second = Client::new(&rig, mount.expect("room"));
    second.attach(phone());
    rig.settle();
    second.publish();
    rig.settle();
    press(&mut rig, &mut first, &cards[2].title);
    press(&mut rig, &mut second, &cards[4].title);
    showing(&first, "Card 3");
    showing(&second, "Card 5");
}

#[test]
fn list_changes_keep_what_stays() {
    let mut cards = data();
    let (mut rig, mut client) = start(feed(&cards));
    press(&mut rig, &mut client, &cards[6].title);
    let header = showing(&client, "Card 7").id;

    // Other text under the same ID.
    let title = showing(&client, &cards[6].title).id;
    cards[6].title = "Moved to Friday".to_owned();
    let ops = tell(&mut rig, &mut client, feed(&cards));
    assert_eq!(sets(&ops), [title]);
    showing(&client, "Card 7");

    // Another order.
    let last = cards.pop().expect("cards");
    cards.insert(0, last);
    let ops = tell(&mut rig, &mut client, feed(&cards));
    assert_eq!(sets(&ops), []);
    let moves = ops
        .iter()
        .filter(|op| matches!(op, Op::Move { .. }))
        .count();
    assert_eq!(moves, 1, "one card moved");
    assert_eq!(showing(&client, "Moved to Friday").id, title);
    showing(&client, "Card 7");

    // The same data again costs nothing.
    assert_eq!(tell(&mut rig, &mut client, feed(&cards)), []);

    // The selected card goes away.
    cards.retain(|card| card.id != 7);
    let ops = tell(&mut rig, &mut client, feed(&cards));
    let removed = ops
        .iter()
        .filter(|op| matches!(op, Op::Remove { .. }))
        .count();
    assert_eq!(removed, 1);
    assert_eq!(sets(&ops), [header]);
    assert_eq!(showing(&client, "Cards").id, header);
    assert!(record(&client, title).is_none());
}

#[test]
fn delta_edit_updates_one_card_and_keeps_selection() {
    let original = data();
    let mut cards = original.clone();
    let (mut rig, mut client) = start(feed(&cards));

    press(&mut rig, &mut client, &cards[6].title);
    showing(&client, "Card 7");

    // Edit a different card via delta.
    tick(&mut cards, &original, 1);
    let edited_id = (37 % original.len() + 1) as u32;
    let edited = cards
        .iter()
        .find(|card| card.id == edited_id)
        .expect("edited card")
        .clone();
    let ops = tell(&mut rig, &mut client, edit_delta(1, &edited));
    assert_no_tree_change(&ops);
    let body_node = showing(&client, &edited.body).id;
    assert_eq!(sets(&ops), [body_node]);
    showing(&client, "Card 7");

    // Repeating the same card content is a no-op.
    assert_eq!(tell(&mut rig, &mut client, edit_delta(2, &edited)), []);

    // Editing the selected card keeps it selected.
    cards[6].title = "Moved to Friday".to_owned();
    let selected_title_node = showing(&client, &original[6].title).id;
    let ops = tell(&mut rig, &mut client, edit_delta(3, &cards[6]));
    assert_no_tree_change(&ops);
    assert_eq!(sets(&ops), [selected_title_node]);
    assert_eq!(showing(&client, "Moved to Friday").id, selected_title_node);
    showing(&client, "Card 7");
}

#[test]
fn delta_reorder_moves_card_and_keeps_selection() {
    let original = data();
    let mut cards = original.clone();
    let (mut rig, mut client) = start(feed(&cards));

    press(&mut rig, &mut client, &cards[6].title);
    showing(&client, "Card 7");

    // Move last card to front (1-based indices).
    let last = cards.pop().expect("cards");
    cards.insert(0, last);
    let ops = tell(&mut rig, &mut client, reorder_delta(1, cards.len(), 1));
    assert_eq!(sets(&ops), []);
    let moves = ops
        .iter()
        .filter(|op| matches!(op, Op::Move { .. }))
        .count();
    assert_eq!(moves, 1, "one card moved");
    assert_eq!(first_card_title(&client), cards[0].title);
    showing(&client, "Card 7");

    // A second identical-index reorder with a new seq must also apply.
    let last = cards.pop().expect("cards");
    cards.insert(0, last);
    let ops = tell(&mut rig, &mut client, reorder_delta(2, cards.len(), 1));
    assert_eq!(sets(&ops), []);
    let moves = ops
        .iter()
        .filter(|op| matches!(op, Op::Move { .. }))
        .count();
    assert_eq!(moves, 1, "second card moved");
    assert_eq!(first_card_title(&client), cards[0].title);
    showing(&client, "Card 7");

    // A no-op reorder costs nothing.
    assert_eq!(tell(&mut rig, &mut client, reorder_delta(3, 1, 1)), []);

    // Editing a moved card after reorder still finds its updated position.
    cards[0].body = format!("{} Edited after reorder.", cards[0].body);
    let ops = tell(&mut rig, &mut client, edit_delta(4, &cards[0]));
    assert_no_tree_change(&ops);
    let body_node = showing(&client, &cards[0].body).id;
    assert_eq!(sets(&ops), [body_node]);
    showing(&client, "Card 7");
}

#[test]
fn bulk_full_update_after_deltas_keeps_selection() {
    let original = data();
    let mut cards = original.clone();
    let (mut rig, mut client) = start(feed(&cards));

    press(&mut rig, &mut client, &cards[6].title);
    let header = showing(&client, "Card 7").id;

    // Apply both delta kinds first.
    let last = cards.pop().expect("cards");
    cards.insert(0, last);
    tell(&mut rig, &mut client, reorder_delta(1, cards.len(), 1));

    cards[0].body = format!("{} Update 2.", original[cards[0].id as usize - 1].body);
    tell(&mut rig, &mut client, edit_delta(2, &cards[0]));

    // Now send a full bulk update changing every card's body.
    for card in &mut cards {
        card.body = format!("{} Update 3.", original[card.id as usize - 1].body);
    }
    let ops = tell(&mut rig, &mut client, feed(&cards));
    assert_no_tree_change(&ops);
    assert_eq!(sets(&ops).len(), cards.len());
    assert_eq!(
        first_card_texts(&client),
        (cards[0].title.clone(), cards[0].body.clone())
    );
    showing(&client, "Card 7");

    // Removing the selected card via full list still clears selection.
    cards.retain(|card| card.id != 7);
    let ops = tell(&mut rig, &mut client, feed(&cards));
    assert_eq!(sets(&ops), [header]);
    assert_eq!(showing(&client, "Cards").id, header);
}
