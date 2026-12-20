//! End-to-end island measurement protocol, queueing, invalidation and oscillation recovery.

#![forbid(unsafe_code)]

mod common;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use common::{Events, Journal, Offer, Sink, controls, env, pack};
use perigee_builtins::{Components, components};
use perigee_core::*;
use perigee_layout::MAX_ISLAND_PX;
use perigee_sdk::limits::Limits;
use perigee_sdk::*;
use perigee_test::{FakeFactory, FakeMeasurer, ManualClock, Mirror, Script};
use perigee_types::pack::Program;
use perigee_types::schema::*;
use perigee_types::shared::{Group, id};
use perigee_types::wire::*;
use perigee_types::*;
use perigee_vm::{Host, ScriptInput, VmConfig, VmFault};

const ISLAND_COMP: &str = "@test/map";
const ISLAND_QUERY: PropId = PropId(1);
const ISLAND_TINT: PropId = PropId(2);
const ROOT: OwnerId = OwnerId(0);

struct MapPlugin;

impl Plugin for MapPlugin {
    fn id(&self) -> &str {
        "@test/map-plugin"
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar<'_>) -> Result<(), PluginError> {
        registrar.component(ComponentSpec {
            name: ISLAND_COMP.into(),
            version: Version::new(1, 0),
            fingerprint: 11,
            groups: vec![Group::Item],
            props: vec![
                PropSpec::new(ISLAND_QUERY.0, "query", Kind::Str),
                PropSpec::new(ISLAND_TINT.0, "tint", Kind::Color).paint(),
            ],
            events: vec![],
            children: ChildRule::None,
            measure: Measure::Island(Some((100.0, 50.0))),
            a11y: A11ySpec {
                role: A11yRole::None,
                name_from: None,
            },
            platforms: vec![Platform::Android, Platform::Ios],
            behaviors: vec![],
            variants: None,
            grants: vec![],
        });
        Ok(())
    }
}

struct IslandScreen {
    components: Arc<ComponentTable>,
    root: NodeId,
    map: NodeId,
    below: NodeId,
}

impl IslandScreen {
    fn make(&self, host: &mut dyn Host, name: &str) -> NodeId {
        let (kind, _) = self.components.find(name).expect("registered");
        host.create(ROOT, kind).expect("room")
    }
}

impl Script for IslandScreen {
    fn mount(&mut self, _program: &Program, host: &mut dyn Host) -> Result<(), VmFault> {
        self.root = self.make(host, components::view::NAME);
        host.set(self.root, id::ALIGN, &"start".into())
            .expect("align");
        self.map = self.make(host, ISLAND_COMP);
        host.set(self.map, ISLAND_QUERY, &"initial".into())
            .expect("query");
        self.below = self.make(host, components::text::NAME);
        host.set(self.below, components::text::TEXT, &"below".into())
            .expect("text");
        host.place(self.root, self.map, None).expect("place map");
        host.place(self.root, self.below, None)
            .expect("place below");
        host.place(NodeId::SURFACE, self.root, None)
            .expect("place root");
        Ok(())
    }

    fn dispatch(&mut self, input: &ScriptInput, host: &mut dyn Host) -> Result<(), VmFault> {
        let ScriptInput::Data(Value::Str(command)) = input else {
            return Ok(());
        };
        if self.root == NodeId::SURFACE {
            return Ok(());
        }
        let (verb, rest) = command.split_once(':').unwrap_or((command, ""));
        match verb {
            "query" => {
                host.set(self.map, ISLAND_QUERY, &Value::Str(rest.to_owned()))
                    .expect("query");
            }
            "tint" => {
                let color = Value::record([
                    ("kind", "color".into()),
                    ("role", rest.into()),
                    ("part", "fill".into()),
                ]);
                host.set(self.map, ISLAND_TINT, &color).expect("tint");
            }
            "remove" => {
                host.remove(self.map).expect("remove map");
            }
            "text" => {
                host.set(
                    self.below,
                    components::text::TEXT,
                    &Value::Str(rest.to_owned()),
                )
                .expect("text");
            }
            _ => {}
        }
        Ok(())
    }

    fn dispose(&mut self, _host: &mut dyn Host) {}
}

struct IslandRig {
    engine: Manual,
    handle: EngineHandle,
    sink: Arc<TestSink>,
    events: Arc<Events>,
    mount: MountId,
    target: Target,
    mirror: Mirror,
    rev: Rev,
    env_rev: EnvRev,
}

#[derive(Default)]
struct TestSink(Mutex<Vec<(Target, Vec<u8>)>>);

impl BatchSink for TestSink {
    fn deliver(&self, target: Target, message: Vec<u8>) -> Result<(), SinkError> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((target, message));
        Ok(())
    }
}

impl TestSink {
    fn take(&self, target: Target) -> Vec<ToRenderer> {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let (mine, rest): (Vec<_>, Vec<_>) = all.drain(..).partition(|(to, _)| *to == target);
        *all = rest;
        mine.into_iter()
            .map(|(_, bytes)| ToRenderer::decode(&bytes).expect("valid v2"))
            .collect()
    }
}

impl IslandRig {
    fn new(limits: Limits) -> Self {
        let admission = Admission::new(limits).expect("limits");
        let offer = Offer::default();
        offer.set(pack("island"));
        let mut renderer = controls();
        renderer.controls.push(ProviderSpec {
            id: "@test/map.test".into(),
            design: "@test/design".into(),
            component: ISLAND_COMP.into(),
            fingerprint: 11,
            behaviors: vec![],
            variants: vec![],
        });
        let sink = Arc::new(TestSink::default());
        let events = Arc::new(Events::default());
        let text = Arc::new(FakeMeasurer::default());
        let clock = Arc::new(ManualClock::default());
        let factory = FakeFactory::new(|config: &VmConfig| {
            Ok(Box::new(IslandScreen {
                components: config.components.clone(),
                root: NodeId::SURFACE,
                map: NodeId::SURFACE,
                below: NodeId::SURFACE,
            }) as Box<dyn Script>)
        });
        let engine = EngineBuilder::new(EngineConfig {
            admission,
            platform: Platform::Android,
            renderer: Some(renderer),
            debug: true,
        })
        .vm_factory(factory)
        .plugin(Components)
        .plugin(MapPlugin)
        .plugin(offer)
        .provider("@test/offer")
        .text_port(text)
        .batch_sink(sink.clone())
        .observer(events.clone())
        .clock(clock)
        .build()
        .expect("engine")
        .manual();
        let handle = engine.handle.clone();
        let bundle = handle.load_bundle(&BTreeMap::new()).expect("bundle");
        let mount = handle
            .mount(MountRequest {
                surface: SurfaceId(1),
                kind: MountKind::Ui,
                bundle,
                env: env(),
                input: None,
            })
            .expect("mount");
        let mut rig = Self {
            engine,
            handle,
            sink,
            events,
            mount,
            target: Target {
                surface: mount.surface,
                mount_gen: mount.mount_gen,
                attachment: AttachmentId(0),
            },
            mirror: Mirror::default(),
            rev: Rev(0),
            env_rev: EnvRev(0),
        };
        rig.attach(env());
        rig.engine.settle();
        rig.publish();
        rig.engine.settle();
        rig.events.take(mount);
        rig
    }

    fn attach(&mut self, e: Env) {
        self.target.attachment.0 += 1;
        self.rev = Rev(0);
        self.mirror = Mirror::default();
        self.handle
            .send(ToEngine::Control(Control {
                target: self.target,
                kind: ControlKind::Attach,
                seen: Rev(0),
            }))
            .expect("attach");
        self.set_env(e);
    }

    fn set_env(&mut self, e: Env) {
        self.env_rev.0 += 1;
        self.handle
            .send(ToEngine::Env(EnvUpdate {
                target: self.target,
                env_rev: self.env_rev,
                env: e,
            }))
            .expect("env");
    }

    fn publish(&mut self) -> usize {
        let messages = self.sink.take(self.target);
        let count = messages.len();
        for message in messages {
            match message {
                ToRenderer::Snapshot(s) => {
                    self.mirror = Mirror::from_snapshot(&s.nodes);
                    self.rev = s.rev;
                }
                ToRenderer::Batch(b) => {
                    assert_eq!(b.base_rev, self.rev);
                    self.mirror.apply(&b.ops);
                    self.rev = b.rev;
                }
            }
        }
        if count > 0 {
            self.handle
                .send(ToEngine::Ack(Ack {
                    target: self.target,
                    rev: self.rev,
                }))
                .expect("ack");
        }
        count
    }

    fn map_node(&self) -> NodeRecord {
        self.mirror
            .records()
            .into_iter()
            .find(|n| n.measure_rev.is_some())
            .expect("island node")
    }

    fn below_node(&self) -> NodeRecord {
        self.mirror
            .records()
            .into_iter()
            .find(|n| {
                n.measure_rev.is_none()
                    && matches!(
                        n.props.get(&components::text::TEXT),
                        Some(PropValue::Str(_))
                    )
            })
            .expect("below text")
    }

    fn send_report(
        &self,
        node: NodeId,
        env_rev: EnvRev,
        measure_rev: MeasureRev,
        seq: u64,
        w: i32,
        h: i32,
    ) -> Result<(), Refused> {
        self.handle.send(ToEngine::IslandReport(IslandReport {
            target: self.target,
            node,
            env_rev,
            measure_rev,
            seq,
            width_px: w,
            height_px: h,
        }))
    }

    fn tell(&mut self, command: &str) {
        self.handle
            .update_input(self.mount, Value::Str(command.to_owned()))
            .expect("input");
        self.engine.settle();
    }
}

#[test]
fn island_estimate_coalescing_rejection_and_unchanged_skip() {
    let mut rig = IslandRig::new(Limits::default());
    let map = rig.map_node();
    assert_eq!(
        map.rect,
        PxRect {
            x: 0,
            y: 0,
            w: 100,
            h: 50
        }
    );
    let rev1 = map.measure_rev.expect("island has measure_rev");
    assert_eq!(rig.below_node().rect.y, 50);

    // Out-of-range dimensions are refused before touching any slot.
    assert_eq!(
        rig.send_report(map.id, rig.env_rev, rev1, 1, -1, 50),
        Err(Refused::Invalid("island dimensions out of range"))
    );
    assert_eq!(
        rig.send_report(map.id, rig.env_rev, rev1, 1, 100, MAX_ISLAND_PX + 1),
        Err(Refused::Invalid("island dimensions out of range"))
    );
    assert_eq!(rig.handle.usage().queued_bytes.used, 0);

    // Report matching the current estimate schedules no relayout and sends no batch.
    rig.send_report(map.id, rig.env_rev, rev1, 1, 100, 50)
        .expect("accepted");
    rig.engine.settle();
    assert_eq!(rig.publish(), 0, "unchanged geometry produces no batch");

    // Coalesce multiple queued reports for the same island to the newest valid one,
    // and reject stale / reordered / invalid reports BEFORE replacing the pending valid report.
    rig.send_report(map.id, rig.env_rev, rev1, 2, 120, 80)
        .expect("valid #2");
    let queued_after_one = rig.handle.usage().queued_bytes.used;
    assert!(queued_after_one > 0);
    // Coalesce in place with seq 4: byte usage stays constant!
    rig.send_report(map.id, rig.env_rev, rev1, 4, 150, 90)
        .expect("valid #4");
    assert_eq!(rig.handle.usage().queued_bytes.used, queued_after_one);
    // Stale seq 3 and invalid out-of-range report must NOT overwrite pending valid seq 4!
    rig.send_report(map.id, rig.env_rev, rev1, 3, 200, 200)
        .expect("stale ignored");
    assert_eq!(
        rig.send_report(map.id, rig.env_rev, rev1, 5, -5, 10),
        Err(Refused::Invalid("island dimensions out of range"))
    );
    rig.engine.settle();
    assert_eq!(rig.publish(), 1);
    assert_eq!(
        rig.map_node().rect,
        PxRect {
            x: 0,
            y: 0,
            w: 150,
            h: 90
        },
        "coalesced seq 4 won and was not overwritten by stale or invalid reports"
    );
    assert_eq!(rig.below_node().rect.y, 90);
    assert_eq!(rig.handle.usage().queued_bytes.used, 0);
}

#[test]
fn island_reports_cleared_on_detach_and_node_removal_and_stale_rev_rejected() {
    let mut rig = IslandRig::new(Limits::default());
    let map = rig.map_node();
    let rev1 = map.measure_rev.expect("rev1");
    let old_target = rig.target;
    let old_env_rev = rig.env_rev;

    // Queue a report then detach: queued bytes must drop to zero and report must not apply.
    rig.send_report(map.id, old_env_rev, rev1, 1, 200, 120)
        .expect("queued");
    assert!(rig.handle.usage().queued_bytes.used > 0);
    rig.handle
        .send(ToEngine::Control(Control {
            target: old_target,
            kind: ControlKind::Detach,
            seen: rig.rev,
        }))
        .expect("detach");
    assert_eq!(rig.handle.usage().queued_bytes.used, 0);
    assert_eq!(
        rig.send_report(map.id, old_env_rev, rev1, 2, 200, 120),
        Err(Refused::Retired)
    );
    rig.engine.settle();

    // Reattach on the same mount.
    rig.attach(env());
    rig.engine.settle();
    assert_eq!(rig.publish(), 1);
    assert_eq!(
        rig.map_node().rect,
        PxRect {
            x: 0,
            y: 0,
            w: 100,
            h: 50
        }
    );

    // Apply a reported size, then perform a paint-only update: measure_rev & reported size stay!
    let rev = rig.map_node().measure_rev.expect("rev");
    rig.send_report(map.id, rig.env_rev, rev, 1, 140, 85)
        .expect("report");
    rig.engine.settle();
    assert_eq!(rig.publish(), 1);
    assert_eq!(
        rig.map_node().rect,
        PxRect {
            x: 0,
            y: 0,
            w: 140,
            h: 85
        }
    );

    rig.tell("tint:accent");
    assert_eq!(rig.publish(), 1);
    assert_eq!(rig.map_node().measure_rev, Some(rev));
    assert_eq!(
        rig.map_node().rect,
        PxRect {
            x: 0,
            y: 0,
            w: 140,
            h: 85
        }
    );

    // Palette-only env change also preserves measure_rev and reported size.
    rig.set_env(Env {
        theme_rev: 1,
        ..env()
    });
    rig.engine.settle();
    assert_eq!(rig.publish(), 1);
    assert_eq!(rig.map_node().measure_rev, Some(rev));
    assert_eq!(
        rig.map_node().rect,
        PxRect {
            x: 0,
            y: 0,
            w: 140,
            h: 85
        }
    );

    // Content prop change advances measure_rev; report for old rev is rejected!
    rig.tell("query:coffee");
    assert_eq!(rig.publish(), 1);
    let rev2 = rig.map_node().measure_rev.expect("rev2");
    assert!(rev2 > rev);
    assert_eq!(
        rig.map_node().rect,
        PxRect {
            x: 0,
            y: 0,
            w: 100,
            h: 50
        }
    );
    rig.send_report(map.id, rig.env_rev, rev, 2, 300, 300)
        .expect("queued");
    rig.engine.settle();
    assert_eq!(rig.publish(), 0, "stale measure_rev report ignored");

    // Removing the island clears its pending report immediately.
    rig.send_report(map.id, rig.env_rev, rev2, 1, 180, 110)
        .expect("queued before remove");
    assert!(rig.handle.usage().queued_bytes.used > 0);
    rig.tell("remove:");
    assert_eq!(rig.handle.usage().queued_bytes.used, 0);
    assert_eq!(rig.publish(), 1);
}

#[test]
fn island_oscillation_triggers_layout_recovery_until_inputs_change() {
    let mut rig = IslandRig::new(Limits::default());
    let map = rig.map_node();
    let rev = map.measure_rev.expect("rev");

    // Up to 4 consecutive island-driven relayouts succeed.
    for step in 1..=4_u64 {
        let h = if step % 2 == 1 { 80 } else { 120 };
        rig.send_report(map.id, rig.env_rev, rev, step, 100, h)
            .expect("report");
        rig.engine.settle();
        assert_eq!(rig.publish(), 1, "relayout #{step} should succeed");
        rig.engine.settle();
    }
    assert!(rig.events.take(rig.mount).is_empty());
    assert_eq!(
        rig.map_node().rect,
        PxRect {
            x: 0,
            y: 0,
            w: 100,
            h: 120
        }
    );

    // 5th consecutive island-driven relayout without any non-island input change triggers recovery!
    rig.send_report(map.id, rig.env_rev, rev, 5, 100, 80)
        .expect("report 5");
    rig.engine.settle();
    assert_eq!(
        rig.publish(),
        0,
        "oscillating candidate discarded, no batch emitted"
    );
    assert_eq!(rig.events.take(rig.mount), ["blocked KeepFrame"]);
    assert_eq!(
        rig.map_node().rect,
        PxRect {
            x: 0,
            y: 0,
            w: 100,
            h: 120
        }
    );

    // Further oscillating island reports while blocked are ignored.
    rig.send_report(map.id, rig.env_rev, rev, 6, 100, 95)
        .expect("report 6");
    rig.engine.settle();
    assert_eq!(rig.publish(), 0);

    // Changing a real input resets the oscillation guard and resumes layout!
    rig.tell("text:updated");
    assert_eq!(rig.events.take(rig.mount), ["resumed"]);
    assert_eq!(rig.publish(), 1);
    rig.engine.settle();

    // After resume, a fresh island report works again.
    rig.send_report(map.id, rig.env_rev, rev, 7, 130, 75)
        .expect("report after resume");
    rig.engine.settle();
    assert_eq!(rig.publish(), 1);
    assert_eq!(
        rig.map_node().rect,
        PxRect {
            x: 0,
            y: 0,
            w: 130,
            h: 75
        }
    );
}

#[test]
fn island_mailbox_enforces_message_and_byte_limits() {
    let limits = Limits {
        surface_messages: 1,
        ..Limits::default()
    };
    let rig = IslandRig::new(limits);
    let map = rig.map_node();
    let rev = map.measure_rev.expect("rev");

    // First island takes the one message slot.
    rig.send_report(map.id, rig.env_rev, rev, 1, 120, 60)
        .expect("fits");
    // Coalescing on the same island still succeeds without consuming a second slot!
    rig.send_report(map.id, rig.env_rev, rev, 2, 130, 70)
        .expect("coalesces into existing slot");
    // A second distinct node is refused because the 1-message limit is full.
    assert_eq!(
        rig.send_report(NodeId(999), rig.env_rev, rev, 1, 50, 50),
        Err(Refused::Full)
    );
    // Keep unused warning away for Journal/Sink if needed.
    let _ = Journal::default();
    let _ = Sink::waiting;
}
