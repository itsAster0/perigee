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

fn feed(cards: &[Card]) -> Value {
    let card = |card: &Card| {
        Value::record([
            ("id", Value::Number(f64::from(card.id))),
            ("title", Value::Str(card.title.clone())),
            ("body", Value::Str(card.body.clone())),
        ])
    };
    Value::record([("cards", Value::List(cards.iter().map(card).collect()))])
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
