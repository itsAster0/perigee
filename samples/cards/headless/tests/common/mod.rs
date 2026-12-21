//! Runs a pack with the real engine and Luau, and a fake renderer and clock.

#![allow(dead_code, reason = "each test file uses its own part")]

#[path = "../../../../../crates/perigee-core/tests/common/mod.rs"]
pub mod engine;
pub mod show;

use std::collections::BTreeMap;
use std::{env, fs};

use engine::{Client, Rig, World, controls};
use perigee_builtins::{BundledAssets, Components, components};
use perigee_core::{EngineBuilder, EngineConfig, Limits, MountKind, MountRequest};
use perigee_luau::LuauFactory;
use perigee_types::env::{ControlMetrics, Metrics};
use perigee_types::geometry::Edges;
use perigee_types::schema::Platform;
use perigee_types::wire::*;
use perigee_types::*;

fn bundle() -> Vec<u8> {
    let path = env::var_os("PERIGEE_BUNDLE");
    let path = path.expect("start this with `perigee test <pack>`");
    fs::read(path).expect("the bundle that perigee built")
}

pub fn phone() -> Env {
    let button = ControlMetrics {
        inset: Edges {
            start: 24.0,
            top: 8.0,
            end: 24.0,
            bottom: 8.0,
        },
        min_width: 58.0,
        min_height: 40.0,
    };
    Env {
        viewport_px: (400, 800),
        metrics: std::sync::Arc::new(Metrics {
            generation: 1,
            controls: ["filled", "tonal", "outlined", "plain"]
                .map(|variant| (format!("button.{variant}"), button))
                .into(),
        }),
        ..Env::default()
    }
}

pub fn start(input: Value) -> (Rig, Client) {
    let world = World::new(Limits::default());
    let builder = EngineBuilder::new(EngineConfig {
        admission: world.admission.clone(),
        platform: Platform::Android,
        renderer: Some(perigee_core::Renderer {
            // All but the engine's own test component.
            controls: controls()
                .controls
                .into_iter()
                .filter(|it| &*it.component != engine::PAD)
                .collect(),
            ..controls()
        }),
        debug: true,
    })
    .vm_factory(LuauFactory::new())
    .plugin(Components)
    .plugin(BundledAssets::new(bundle()))
    .provider(BundledAssets::PROVIDER)
    .text_port(world.text.clone())
    .batch_sink(world.sink.clone())
    .observer(world.events.clone())
    .clock(world.clock.clone());
    let engine = builder.build().expect("it fits").manual();
    let bundle = engine
        .handle
        .load_bundle(&BTreeMap::new())
        .expect("a good bundle");
    let mut rig = Rig {
        world,
        bundle: bundle.clone(),
        engine,
    };
    let mount = rig.engine.handle.mount(MountRequest {
        surface: SurfaceId(1),
        kind: MountKind::Ui,
        bundle,
        env: phone(),
        input: Some(input),
    });
    let mut client = Client::new(&rig, mount.expect("room"));
    client.attach(phone());
    rig.settle();
    client.publish();
    rig.settle();
    assert_eq!(
        rig.events(client.mount),
        ["started", "firstframeapplied"],
        "the screen works"
    );
    (rig, client)
}

/// What one batch did, in the order it did it.
pub fn turn(rig: &mut Rig, client: &mut Client) -> Vec<Op> {
    rig.settle();
    let mut ops = Vec::new();
    for message in client.take() {
        if let ToRenderer::Batch(batch) = &message {
            ops.extend(batch.ops.clone());
        }
        client.apply(message);
    }
    client.ack(client.rev).expect("current");
    rig.settle();
    assert!(client.take().is_empty(), "the screen came to rest");
    ops
}

pub fn tell(rig: &mut Rig, client: &mut Client, input: Value) -> Vec<Op> {
    let handle = &rig.engine.handle;
    handle.update_input(client.mount, input).expect("room");
    turn(rig, client)
}

pub fn text(node: &NodeRecord) -> Option<&str> {
    let name = [&components::text::TEXT, &components::button::LABEL];
    name.iter().find_map(|id| match node.props.get(id) {
        Some(PropValue::Str(text)) => Some(text.as_str()),
        _ => None,
    })
}

/// The node that shows exactly this.
pub fn showing(client: &Client, what: &str) -> NodeRecord {
    let records = client.mirror.records();
    let mut found = records.into_iter().filter(|node| text(node) == Some(what));
    let node = found
        .next()
        .unwrap_or_else(|| panic!("nothing shows {what:?}"));
    assert!(found.next().is_none(), "{what:?} is there twice");
    node
}

pub fn record(client: &Client, id: NodeId) -> Option<NodeRecord> {
    client
        .mirror
        .records()
        .into_iter()
        .find(|node| node.id == id)
}

/// A press on the text or on whatever around it takes presses, as on a real screen.
pub fn press(rig: &mut Rig, client: &mut Client, what: &str) -> Vec<Op> {
    let mut node = showing(client, what);
    while node.binding_gen.0 == 0 {
        node = record(client, node.parent.expect("something takes it")).expect("a parent");
    }
    let event = client.press_node(&node);
    client.send(event).expect("room");
    turn(rig, client)
}

pub fn sets(ops: &[Op]) -> Vec<NodeId> {
    let set = |op: &Op| match op {
        Op::Set { id, .. } | Op::SetText { id, .. } => Some(*id),
        _ => None,
    };
    ops.iter().filter_map(set).collect()
}

/// No change to the tree, only to properties and places.
pub fn assert_kept(ops: &[Op]) {
    let kept = |op: &Op| {
        matches!(
            op,
            Op::Set { .. }
                | Op::SetText { .. }
                | Op::Reset { .. }
                | Op::Place { .. }
                | Op::ShiftChildren { .. }
        )
    };
    assert!(ops.iter().all(kept), "{ops:?}");
}
