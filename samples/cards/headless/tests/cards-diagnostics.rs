//! What the checks on a device look at.

#![forbid(unsafe_code)]

mod common;

use common::engine::Client;
use common::*;
use perigee_types::value::PropValue;
use perigee_types::*;

fn command(name: &str) -> Value {
    Value::record([("command", Value::Str(name.to_owned()))])
}

fn scopes(client: &Client, what: &str) -> Option<PropValue> {
    let card = showing(client, what).parent.expect("a card around it");
    let card = record(client, card).expect("there");
    card.props.get(&PropId(0xA001)).cloned()
}

#[test]
fn one_card_follows_two_themes() {
    let (mut rig, mut client) = start(command("none"));
    press(&mut rig, &mut client, "preview none");
    let ids = |client: &Client| -> Vec<_> {
        client.mirror.records().iter().map(|node| node.id).collect()
    };
    let before = ids(&client);
    let reset = scopes(&client, "preview preview");

    let ops = press(&mut rig, &mut client, "Preview campus");
    assert_kept(&ops);
    let campus = scopes(&client, "preview preview");
    assert_ne!(campus, reset);
    assert_eq!(scopes(&client, "parent preview"), None);

    // A new palette around it changes no node, and nobody runs again.
    let night = Env {
        theme_rev: 1,
        ..phone()
    };
    rig.world.text.take();
    client.set_env(night);
    assert_eq!(turn(&mut rig, &mut client), []);
    assert!(rig.world.text.take().is_empty(), "nothing was measured");
    assert_eq!(client.shown_env, client.env_rev);
    assert_eq!(scopes(&client, "preview preview"), campus);

    let ops = press(&mut rig, &mut client, "Use parent theme");
    assert_kept(&ops);
    assert_eq!(scopes(&client, "preview preview"), reset);
    assert_eq!(ids(&client), before, "every node stayed");
    showing(&client, "setups 2, command none");
}

#[test]
fn larger_font_moves_the_neighbour() {
    let (mut rig, mut client) = start(command("none"));
    let below = showing(&client, "setups 2, command none");
    client.set_env(Env {
        font_rev: 4,
        ..phone()
    });
    let ops = turn(&mut rig, &mut client);
    assert!(sets(&ops).is_empty());
    let moved = record(&client, below.id).expect("the same node");
    assert!(moved.rect.y > below.rect.y);
}

#[test]
fn failures_end_the_screen() {
    let (mut rig, client) = start(command("none"));
    let handle = &rig.engine.handle;
    handle
        .update_input(client.mount, command("fail"))
        .expect("room");
    rig.settle();
    let events = rig.events(client.mount);
    assert_eq!(events, ["failed Effect Script"]);
}
