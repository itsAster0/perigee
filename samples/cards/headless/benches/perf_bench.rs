//! Headless release-mode engine micro/macro benchmark for Perigee Cards.
//!
//! Run with:
//! `cargo bench -p cards-headless --bench perf_bench`

#![forbid(unsafe_code)]

#[path = "../tests/common/mod.rs"]
mod common;

use std::collections::BTreeMap;
use std::time::Instant;
use std::{fs, path::PathBuf};

use common::engine::{Client, Rig, World, controls};
use common::*;
use perigee_builtins::{BundledAssets, Components};
use perigee_core::{EngineBuilder, EngineConfig, Limits, MountKind, MountRequest};
use perigee_luau::LuauFactory;
use perigee_types::schema::Platform;
use perigee_types::schema::PropSet;
use perigee_types::wire::Event;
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

fn scaled_data(count: usize) -> Vec<Card> {
    let base = data();
    (0..count)
        .map(|i| {
            let src = &base[i % base.len()];
            Card {
                id: (i + 1) as u32,
                title: format!("Card {}", i + 1),
                body: src.body.clone(),
            }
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

fn bundle_bytes() -> Vec<u8> {
    let path = std::env::var_os("PERIGEE_BUNDLE")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../android/assets/cards.bundle")
        });
    fs::read(path).expect("bundle file")
}

fn make_release_rig(bytes: Vec<u8>) -> Rig {
    let limits = Limits {
        nodes: 16_384,
        ui_heap_bytes: 32 << 20,
        host_heap_bytes: 64 << 20,
        surface_bytes: 4 << 20,
        engine_bytes: 8 << 20,
        wire_bytes: 16 << 20,
        ..Limits::default()
    };
    let world = World::new(limits);
    let builder = EngineBuilder::new(EngineConfig {
        admission: world.admission.clone(),
        platform: Platform::Android,
        renderer: Some(perigee_core::Renderer {
            controls: controls()
                .controls
                .into_iter()
                .filter(|it| &*it.component != engine::PAD)
                .collect(),
            ..controls()
        }),
        debug: false,
    })
    .vm_factory(LuauFactory::new())
    .plugin(Components)
    .plugin(BundledAssets::new(bytes))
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
    Rig {
        world,
        bundle,
        engine,
    }
}

fn mount_and_settle(rig: &mut Rig, surface: u32, input: Value) -> Client {
    let mount = rig
        .engine
        .handle
        .mount(MountRequest {
            surface: SurfaceId(surface),
            kind: MountKind::Ui,
            bundle: rig.bundle.clone(),
            env: phone(),
            input: Some(input),
        })
        .expect("mount");
    let mut client = Client::new(rig, mount);
    client.attach(phone());
    rig.settle();
    client.publish();
    rig.settle();
    client
}

fn median_us(mut samples: Vec<f64>) -> (f64, f64, f64) {
    samples.sort_by(|a, b| a.total_cmp(b));
    let n = samples.len();
    let med = samples[n / 2];
    let p95 = samples[(n * 95 / 100).min(n - 1)];
    let min = samples[0];
    (med, p95, min)
}

#[expect(
    clippy::disallowed_methods,
    reason = "wall-clock benchmark timer for headless perf bench target"
)]
fn bench_engine_suite() {
    let bytes = bundle_bytes();
    let cards_200 = data();
    let cards_1000 = scaled_data(1000);
    let feed_200 = feed(&cards_200);
    let feed_1000 = feed(&cards_1000);

    // 1. load_bundle
    let mut load_samples = Vec::new();
    for _ in 0..10 {
        let rig = make_release_rig(bytes.clone());
        let t0 = Instant::now();
        let _ = rig
            .engine
            .handle
            .load_bundle(&BTreeMap::new())
            .expect("load");
        load_samples.push(t0.elapsed().as_secs_f64() * 1e6);
    }

    // 2. warm mount 200 cards + teardown (with stage breakdown)
    let mut rig = make_release_rig(bytes.clone());
    let mut mount200_samples = Vec::new();
    let mut teardown200_samples = Vec::new();
    let mut mount_only_us = Vec::new();
    let mut attach_settle_us = Vec::new();
    let mut client_publish_us = Vec::new();
    for i in 1..=12u32 {
        let input = feed_200.clone();
        let t0 = Instant::now();
        let mount = rig
            .engine
            .handle
            .mount(MountRequest {
                surface: SurfaceId(i),
                kind: MountKind::Ui,
                bundle: rig.bundle.clone(),
                env: phone(),
                input: Some(input),
            })
            .expect("mount");
        let mut client = Client::new(&rig, mount);
        client.attach(phone());
        let t1 = Instant::now();
        rig.settle();
        let t2 = Instant::now();
        client.publish();
        rig.settle();
        let t3 = Instant::now();
        if i > 2 {
            mount200_samples.push(t3.duration_since(t0).as_secs_f64() * 1e6);
            mount_only_us.push(t1.duration_since(t0).as_secs_f64() * 1e6);
            attach_settle_us.push(t2.duration_since(t1).as_secs_f64() * 1e6);
            client_publish_us.push(t3.duration_since(t2).as_secs_f64() * 1e6);
        }
        let t4 = Instant::now();
        rig.engine.handle.dispose(client.mount).expect("dispose");
        rig.settle();
        let dt_tear = t4.elapsed().as_secs_f64() * 1e6;
        if i > 2 {
            teardown200_samples.push(dt_tear);
        }
    }
    println!(
        "mount_200 breakdown: enqueue={:.1}us, engine_settle={:.1}us, client_publish={:.1}us",
        median_us(mount_only_us).0,
        median_us(attach_settle_us).0,
        median_us(client_publish_us).0,
    );

    // 3. warm mount 1000 cards + teardown (exposes O(N^2))
    let mut mount1000_samples = Vec::new();
    let mut teardown1000_samples = Vec::new();
    for i in 100..=105u32 {
        let input = feed_1000.clone();
        let t0 = Instant::now();
        let client = mount_and_settle(&mut rig, i, input);
        let dt = t0.elapsed().as_secs_f64() * 1e6;
        if i > 100 {
            mount1000_samples.push(dt);
        }
        let t1 = Instant::now();
        rig.engine.handle.dispose(client.mount).expect("dispose");
        rig.settle();
        let dt_tear = t1.elapsed().as_secs_f64() * 1e6;
        if i > 100 {
            teardown1000_samples.push(dt_tear);
        }
    }

    // 4. Mounted 200-card screen for steady-state updates
    let mut client = mount_and_settle(&mut rig, 200, feed_200.clone());
    let add_record = showing(&client, "Add");

    // 4a. Tap Add (500 iterations)
    let mut tap_samples = Vec::new();
    for step in 0..500u64 {
        let t0 = Instant::now();
        let seq = step + 1;
        client
            .send(Event {
                target: client.target,
                node: add_record.id,
                binding_gen: add_record.binding_gen,
                observed_rev: client.rev,
                name: EventId(1),
                seq,
                payload: PropSet::new(),
            })
            .expect("press");
        let ops = turn(&mut rig, &mut client);
        assert!(!ops.is_empty());
        if step >= 20 {
            tap_samples.push(t0.elapsed().as_secs_f64() * 1e6);
        }
    }

    // 4b. Single-card edit delta (200 iterations)
    let mut edit_samples = Vec::new();
    for step in 1..=220usize {
        let idx = step * 37 % cards_200.len();
        let mut c = cards_200[idx].clone();
        c.body = format!("{} Update {step}.", c.body);
        let delta = edit_delta(step, &c);
        let t0 = Instant::now();
        let ops = tell(&mut rig, &mut client, delta);
        assert!(!ops.is_empty());
        if step > 20 {
            edit_samples.push(t0.elapsed().as_secs_f64() * 1e6);
        }
    }

    // 4c. Reorder delta (move last to front, 200 iterations)
    let mut reorder_samples = Vec::new();
    for step in 1..=220usize {
        let delta = reorder_delta(step + 1000, cards_200.len(), 1);
        let t0 = Instant::now();
        let ops = tell(&mut rig, &mut client, delta);
        assert!(!ops.is_empty());
        if step > 20 {
            reorder_samples.push(t0.elapsed().as_secs_f64() * 1e6);
        }
    }

    // 4d. Bulk 200-card full update (40 iterations)
    let mut bulk_samples = Vec::new();
    let mut bulk_cards = cards_200.clone();
    for step in 1..=45usize {
        for (i, card) in bulk_cards.iter_mut().enumerate() {
            card.body = format!("{} Update {step}.", cards_200[i].body);
        }
        let val = feed(&bulk_cards);
        let t0 = Instant::now();
        let ops = tell(&mut rig, &mut client, val);
        assert!(!ops.is_empty());
        if step > 5 {
            bulk_samples.push(t0.elapsed().as_secs_f64() * 1e6);
        }
    }

    // 4e. Font scale toggle 1.0 <-> 1.3 (40 iterations)
    let mut font_samples = Vec::new();
    let mut env = phone();
    for step in 1..=45usize {
        env.font_scale = if step % 2 == 1 { 1.3 } else { 1.0 };
        let mut metrics = (*env.metrics).clone();
        metrics.generation += 1;
        env.metrics = std::sync::Arc::new(metrics);
        let t0 = Instant::now();
        client.set_env(env.clone());
        let ops = turn(&mut rig, &mut client);
        assert!(!ops.is_empty());
        if step > 5 {
            font_samples.push(t0.elapsed().as_secs_f64() * 1e6);
        }
    }

    let rows = [
        ("load_bundle", load_samples),
        ("mount_200_warm", mount200_samples),
        ("teardown_200", teardown200_samples),
        ("mount_1000_warm", mount1000_samples),
        ("teardown_1000", teardown1000_samples),
        ("tap_add", tap_samples),
        ("edit_1_card", edit_samples),
        ("reorder_200", reorder_samples),
        ("bulk_200", bulk_samples),
        ("font_scale_200", font_samples),
    ];
    println!("\n=== PERIGEE RUST ENGINE HEADLESS BENCHMARK (release, us) ===");
    println!(
        "{:<18} {:>10} {:>10} {:>10}",
        "benchmark", "median_us", "p95_us", "min_us"
    );
    for (name, samples) in rows {
        let (med, p95, min) = median_us(samples);
        println!("{:<18} {:>10.1} {:>10.1} {:>10.1}", name, med, p95, min);
    }
}

const VIRTUAL_LIST_LUAU: &str = r##"
local ui = require("@perigee/std")

type Card = { read id: number, read title: string, read body: string }
type Input = { read op: string?, read count: number?, read card: Card? }

local card_style: ui.ViewStyle = {
	padding = 12,
	gap = 4,
	radius = 12,
	clip = true,
	background = { kind = "color", light = "#ECE6F0", dark = "#2B2930" },
}

local SAMPLE_BODY = "This card exercises layout, typography, and reactive binding inside a virtualized list window."

local App: ui.Screen<Input> = function(input)
	local items_ref: { Card } = {}
	local positions: { [number]: number } = {}
	local vlist = ui.virtual_list.create({
		key = function(c: Card): ui.RowKey return c.id end,
		estimate_height_px = 112,
		width_px = 368,
		metrics_gen = 1,
		max_rows = 24,
	})
	vlist.update_viewport({ viewport_top = 0, viewport_height = 720 })

	ui.effect(function()
		local msg = input()
		if msg.op == "edit" and msg.card then
			local c = msg.card
			local at = positions[c.id]
			if at then
				local next_list = table.clone(items_ref)
				next_list[at] = c
				items_ref = next_list
				vlist.set_items(items_ref)
			end
		elseif msg.count then
			local n = msg.count
			local built = table.create(n) :: { Card }
			table.clear(positions)
			for i = 1, n do
				built[i] = { id = i, title = `Card {i}`, body = SAMPLE_BODY }
				positions[i] = i
			end
			items_ref = built
			vlist.set_items(items_ref)
		end
	end)

	return ui.View({
		style = { grow = 1, padding = 16, gap = 8, background = ui.surface.fill },
		vlist.render({
			style = { grow = 1, basis = 0 },
			overscan = 2,
			render = function(card)
				return ui.View({
					style = card_style,
					ui.Text({ text = function() return card().title end, size = 16, weight = 500 }),
					ui.Text({ text = function() return card().body end }),
				})
			end,
		}),
	})
end

return App
"##;

fn virtual_list_bundle_bytes() -> Vec<u8> {
    use perigee_pack::{PackSource, bundle};
    use perigee_types::pack::{PackKind, PackManifest};

    let range = |text: &str| text.parse().expect("valid version range");
    let manifest = PackManifest {
        id: "@bench/virtual-cards".to_owned(),
        version: Version::new(1, 0),
        kind: PackKind::Code,
        entry: Some("main.luau".to_owned()),
        api: range("0.1..1.0"),
        sdk: range("0.1..1.0"),
        std: range("0.1..1.0"),
        components: BTreeMap::new(),
        platform_components: Default::default(),
        optional_components: Default::default(),
        modules: BTreeMap::new(),
        optional: BTreeMap::new(),
        grants: vec![],
        codegen: Default::default(),
        files: vec![],
    };
    let built = bundle(
        "@bench/virtual-cards",
        vec![PackSource {
            manifest,
            files: vec![(
                "main.luau".to_owned(),
                VIRTUAL_LIST_LUAU.as_bytes().to_vec(),
            )],
        }],
    );
    built.encode()
}

#[expect(
    clippy::disallowed_methods,
    reason = "wall-clock benchmark timer for headless perf bench target"
)]
fn bench_virtual_list_suite() {
    use perigee_builtins::components::list;

    let bytes = virtual_list_bundle_bytes();
    let cards_1000 = scaled_data(1000);
    let feed_1000 = Value::record([("count", Value::Number(1000.0))]);
    let feed_10000 = Value::record([("count", Value::Number(10_000.0))]);

    let mut rig = make_release_rig(bytes);

    // 1. Virtualized mount 1,000 cards (compare against eager mount_1000_warm!)
    let mut vmount1k = Vec::new();
    for i in 1..=8u32 {
        let input = feed_1000.clone();
        let t0 = Instant::now();
        let client = mount_and_settle(&mut rig, i, input);
        let dt = t0.elapsed().as_secs_f64() * 1e6;
        if i > 2 {
            vmount1k.push(dt);
        }
        rig.engine.handle.dispose(client.mount).expect("dispose");
        rig.settle();
    }

    // 2. Virtualized mount 10,000 cards
    let mut vmount10k = Vec::new();
    for i in 50..=55u32 {
        let input = feed_10000.clone();
        let t0 = Instant::now();
        let client = mount_and_settle(&mut rig, i, input);
        let dt = t0.elapsed().as_secs_f64() * 1e6;
        if i > 50 {
            vmount10k.push(dt);
        }
        rig.engine.handle.dispose(client.mount).expect("dispose");
        rig.settle();
    }

    // 3. Steady-state scroll & edit on 10,000-card virtualized list
    let mut client = mount_and_settle(&mut rig, 200, feed_10000.clone());
    let list_node = client
        .mirror
        .records()
        .into_iter()
        .find(|r| r.props.contains_key(&list::CONTENT_EXTENT))
        .expect("List node mounted");
    let mounted_node_count = client.mirror.records().len();

    let send_viewport = |rig: &mut Rig, client: &mut Client, seq: u64, top_px: i32| {
        let mut payload = PropSet::new();
        payload.insert(PropId(1), PropValue::Int(top_px));
        payload.insert(PropId(2), PropValue::Int(720));
        payload.insert(PropId(3), PropValue::Number(0.0));
        payload.insert(PropId(4), PropValue::Number(1.0));
        payload.insert(PropId(5), PropValue::Int(2));
        payload.insert(PropId(6), PropValue::Int(0));
        client
            .send(Event {
                target: client.target,
                node: list_node.id,
                binding_gen: list_node.binding_gen,
                observed_rev: client.rev,
                name: list::ON_VIEWPORT,
                seq,
                payload,
            })
            .expect("viewport");
        turn(rig, client)
    };

    // 3a. Scroll within the same prefetch window (O(1) no-op fast path!)
    let _ = send_viewport(&mut rig, &mut client, 1, 200);
    let mut scroll_noop = Vec::new();
    for step in 0..120u64 {
        let top = 200 + ((step % 5) as i32) * 4;
        let t0 = Instant::now();
        let _ops = send_viewport(&mut rig, &mut client, step + 2, top);
        if step >= 20 {
            scroll_noop.push(t0.elapsed().as_secs_f64() * 1e6);
        }
    }

    // 3b. Scroll advancing window by 1 row (recycles 1 cell per step across 10,000 cards!)
    let mut scroll_step = Vec::new();
    for step in 0..120u64 {
        let top = 500 + (step as i32) * 112;
        let t0 = Instant::now();
        let _ops = send_viewport(&mut rig, &mut client, step + 200, top);
        if step >= 20 {
            scroll_step.push(t0.elapsed().as_secs_f64() * 1e6);
        }
    }

    // 3c. Single visible card edit on 1,000-card virtualized list
    let mut client1k = mount_and_settle(&mut rig, 201, feed_1000.clone());
    let mut vedit_1k = Vec::new();
    for step in 1..=80usize {
        let mut c = cards_1000[step % 6].clone();
        c.body = format!("{} Update {step}.", c.body);
        let delta = edit_delta(step, &c);
        let t0 = Instant::now();
        let _ops = tell(&mut rig, &mut client1k, delta);
        if step > 10 {
            vedit_1k.push(t0.elapsed().as_secs_f64() * 1e6);
        }
    }

    let rows = [
        ("vlist_mount_1000", vmount1k),
        ("vlist_mount_10000", vmount10k),
        ("vlist_scroll_noop", scroll_noop),
        ("vlist_scroll_step", scroll_step),
        ("vlist_edit_1k", vedit_1k),
    ];
    println!(
        "\n=== PERIGEE VIRTUALIZED ui.List BENCHMARK (release, us; mounted_nodes_for_10k={mounted_node_count}) ==="
    );
    println!(
        "{:<18} {:>10} {:>10} {:>10}",
        "benchmark", "median_us", "p95_us", "min_us"
    );
    for (name, samples) in rows {
        let (med, p95, min) = median_us(samples);
        println!("{:<18} {:>10.1} {:>10.1} {:>10.1}", name, med, p95, min);
    }
}

fn main() {
    let args: Vec<String> = std::env::args()
        .skip(1)
        .filter(|arg| arg != "--bench")
        .collect();
    let run_engine = args.is_empty() || args.iter().any(|arg| arg.contains("engine"));
    let run_vlist = args.is_empty() || args.iter().any(|arg| arg.contains("virtual"));
    if run_engine {
        bench_engine_suite();
    }
    if run_vlist {
        bench_virtual_list_suite();
    }
}
