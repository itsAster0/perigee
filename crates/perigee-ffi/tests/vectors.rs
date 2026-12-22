//! Writes down the protocol for other languages, and fails when it changes by accident.

mod describe;
#[path = "../../perigee-core/tests/common/mod.rs"]
mod engine;

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use describe::*;
use engine::{Client, PAD, Rig, env};
use perigee_builtins::components::button;
use perigee_types::env::{AppState, Contrast, ControlMetrics, Metrics};
use perigee_types::geometry::Edges;
use perigee_types::schema::{PropSet, TextRole};
use perigee_types::text::*;
use perigee_types::value::*;
use perigee_types::wire::*;
use perigee_types::*;
use serde_json::{Value as Json, json};

fn unchanged(file: &str, now: Vec<Json>) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/vectors");
    let path = path.join(file);
    let mut text = serde_json::to_string_pretty(&now).expect("plain data");
    text.push('\n');
    if std::env::var_os("UPDATE_VECTORS").is_some() {
        fs::write(&path, &text).expect("write the vectors");
    }
    let saved = fs::read_to_string(&path).expect("the vectors are in the repository");
    assert!(saved == text, "{file} no longer matches. Is that intended?");
}

const TARGET: Target = Target {
    surface: SurfaceId(7),
    mount_gen: MountGen(3),
    attachment: AttachmentId(0x0102_0304_0506_0708),
};

/// One property of each kind, under numbers that no built-in explains.
fn every_prop() -> PropSet {
    let palette = Palette {
        light: 0xff11_2233,
        dark: 0xffcc_ddee,
        light_contrast: 0xff00_0000,
        dark_contrast: 0xffff_ffff,
    };
    let props = [
        PropValue::Bool(true),
        PropValue::Int(-5),
        PropValue::Number(2.5),
        PropValue::Str("వార్త 👋".to_owned()),
        PropValue::Choice(3),
        PropValue::Color(Color::Role(ColorRole::Critical, ColorPart::Ink)),
        PropValue::Color(Color::Literal(palette)),
        PropValue::Length(Length::Auto),
        PropValue::Length(Length::Fixed(12.5)),
        PropValue::Length(Length::Percent(50.0)),
        PropValue::Length(Length::Space(Space::Md)),
        PropValue::Spans(vec![
            Span {
                text: "plain ".to_owned(),
                size: None,
                weight: None,
                italic: false,
                color: None,
            },
            Span {
                text: "loud".to_owned(),
                size: Some(20.0),
                weight: Some(700),
                italic: true,
                color: Some(Color::Role(ColorRole::Accent, ColorPart::Fill)),
            },
        ]),
        PropValue::Scopes(scopes()),
    ];
    (1..).map(PropId).zip(props).collect()
}

/// Every plain prop plus a provider-authorized controller handle lease (renderer-only).
fn every_renderer_prop() -> PropSet {
    let mut props = every_prop();
    let next = PropId(props.len() as u16 + 1);
    props.insert(
        next,
        PropValue::Handle(HandleLease {
            lease_id: LeaseId(7),
            attachment: TARGET.attachment,
            kind_hash: handle_kind_hash("@test/media", "player"),
            generation: 3,
        }),
    );
    props
}

fn full_env() -> Env {
    Env {
        viewport_px: (1080, 2400),
        insets_px: Edges {
            start: 1,
            top: 63,
            end: 2,
            bottom: 126,
        },
        density: 2.625,
        font_scale: 1.3,
        locale: "te-IN".to_owned(),
        rtl: true,
        contrast: Contrast::High,
        reduced_motion: true,
        reduced_transparency: false,
        differentiate_without_color: true,
        font_rev: 2,
        theme_rev: 3,
        metrics: Arc::new(Metrics {
            generation: 4,
            controls: [(
                "button.filled".to_owned(),
                ControlMetrics {
                    inset: Edges {
                        start: 24.0,
                        top: 8.0,
                        end: 24.0,
                        bottom: 8.0,
                    },
                    min_width: 58.0,
                    min_height: 40.0,
                },
            )]
            .into(),
        }),
        dark: false,
        app_version_name: String::new(),
        app_version_build: String::new(),
        app_state: AppState::Background,
        is_24_hour: true,
    }
}

fn to_renderer() -> Vec<(&'static str, ToRenderer)> {
    let (root, leaf) = (NodeId(1), NodeId(2));
    let rect = PxRect {
        x: -4,
        y: 8,
        w: 1080,
        h: 2400,
    };
    let mut events = EventSet::default();
    events.insert(EventId(1));
    events.insert(EventId(32));
    let ops = vec![
        Op::Create {
            id: leaf,
            kind: ComponentId(9),
        },
        Op::Set {
            id: leaf,
            props: every_renderer_prop(),
        },
        Op::Reset {
            id: leaf,
            prop: PropId(3),
        },
        Op::Bind {
            id: leaf,
            binding_gen: BindingGen(4),
            events,
        },
        Op::Insert {
            parent: root,
            id: leaf,
            index: 0,
        },
        Op::Move {
            parent: root,
            id: leaf,
            index: 1,
        },
        Op::Place {
            id: leaf,
            rect,
            content: Some((1080, 9000)),
            measure_rev: Some(MeasureRev(5)),
        },
        Op::ShiftChildren {
            parent: root,
            start: 1,
            count: 4,
            dx: 0,
            dy: 96,
        },
        Op::SetText {
            id: leaf,
            prop: PropId(1),
            text: "quick update".to_owned(),
        },
        Op::Remove { id: leaf },
    ];
    let batch = |ops| {
        ToRenderer::Batch(Batch {
            target: TARGET,
            base_rev: Rev(41),
            rev: Rev(42),
            env_rev: EnvRev(6),
            ops,
        })
    };
    let record = |id, parent, props, measure_rev| NodeRecord {
        id,
        kind: ComponentId(2),
        parent,
        props,
        binding_gen: BindingGen(4),
        events,
        rect,
        content: None,
        measure_rev,
    };
    let snapshot = |nodes| {
        ToRenderer::Snapshot(Snapshot {
            target: TARGET,
            rev: Rev(42),
            env_rev: EnvRev(6),
            nodes,
        })
    };
    vec![
        ("every operation and value", batch(ops)),
        ("a new palette changes no node", batch(vec![])),
        (
            "a snapshot",
            snapshot(vec![
                record(root, None, PropSet::new(), None),
                record(leaf, Some(root), every_renderer_prop(), Some(MeasureRev(5))),
            ]),
        ),
        ("an empty snapshot", snapshot(vec![])),
    ]
}

fn to_engine() -> Vec<(&'static str, ToEngine)> {
    let control = |kind| {
        ToEngine::Control(Control {
            target: TARGET,
            kind,
            seen: Rev(41),
        })
    };
    vec![
        (
            "an event with a payload",
            ToEngine::Event(Event {
                target: TARGET,
                node: NodeId(2),
                binding_gen: BindingGen(4),
                observed_rev: Rev(42),
                name: EventId(1),
                seq: 8,
                payload: every_prop(),
            }),
        ),
        (
            "an ack",
            ToEngine::Ack(Ack {
                target: TARGET,
                rev: Rev(42),
            }),
        ),
        ("attach", control(ControlKind::Attach)),
        ("detach", control(ControlKind::Detach)),
        ("resync", control(ControlKind::Resync)),
        ("healthy", control(ControlKind::ConfirmHealthy)),
        (
            "an environment",
            ToEngine::Env(EnvUpdate {
                target: TARGET,
                env_rev: EnvRev(6),
                env: full_env(),
            }),
        ),
        (
            "island_report",
            ToEngine::IslandReport(IslandReport {
                target: TARGET,
                node: NodeId(2),
                env_rev: EnvRev(6),
                measure_rev: MeasureRev(5),
                seq: 9,
                width_px: 320,
                height_px: 180,
            }),
        ),
    ]
}

fn text_request() -> TextRequest {
    TextRequest {
        content: Arc::new(TextContent {
            spans: vec![MetricSpan {
                text: "Save".to_owned(),
                size: Some(Finite::new(18.5)),
                weight: None,
                italic: true,
            }],
            style: TextStyle {
                role: TextRole::Label,
                control: Some("button.filled".into()),
                size: None,
                weight: Some(500),
                tracking: Some(Finite::new(0.5)),
                leading: None,
                direction: TextDirection::Rtl,
                ellipsis: true,
                tabular_nums: false,
                emphasized: false,
            },
            max_lines: Some(2),
            key: Arc::new(MetricsKey {
                density: Finite::new(2.625),
                font_scale: Finite::new(1.5),
                font_rev: 2,
                generation: 4,
                locale: "te-IN".to_owned(),
                rtl: true,
                selection: 0x0102_0304_0506_0708,
            }),
        }),
        width: TextWidth::Definite(320),
    }
}

fn good(kind: &str, name: &str, bytes: &[u8], value: Json) -> Json {
    json!({ "type": kind, "name": name, "bytes": hex(bytes), "value": value })
}

#[test]
fn vectors_roundtrip() {
    let mut all = Vec::new();
    for (name, message) in to_renderer() {
        let bytes = message.encode();
        assert_eq!(ToRenderer::decode(&bytes).as_ref(), Ok(&message));
        all.push(good(
            "to_renderer",
            name,
            &bytes,
            renderer_message(&message),
        ));
    }
    for (name, message) in to_engine() {
        let bytes = message.encode();
        assert_eq!(ToEngine::decode(&bytes).as_ref(), Ok(&message));
        all.push(good("to_engine", name, &bytes, engine_message(&message)));
    }
    let env = full_env();
    assert_eq!(Env::decode(&env.encode()).as_ref(), Ok(&env));
    all.push(good(
        "env",
        "surroundings",
        &env.encode(),
        environment(&env),
    ));
    let data = Value::record([
        ("flag", Value::Bool(true)),
        ("list", Value::List(vec![Value::Number(1.5), Value::Null])),
        ("name", Value::Str("Ada".to_owned())),
        ("nested", Value::record([("x", Value::Number(-1.0))])),
    ]);
    assert_eq!(Value::decode(&data.encode()).as_ref(), Ok(&data));
    all.push(good("value", "host data", &data.encode(), host_data(&data)));

    let request = text_request();
    let widths = [
        ("a definite width", request.width),
        ("the narrowest width", TextWidth::MinContent),
        ("any width", TextWidth::MaxContent),
    ];
    for (name, width) in widths {
        let request = TextRequest {
            width,
            ..request.clone()
        };
        assert_eq!(
            TextRequest::decode(&request.encode()).as_ref(),
            Ok(&request)
        );
        all.push(good(
            "text_request",
            name,
            &request.encode(),
            text(&request),
        ));
    }
    let metrics = TextMetrics {
        w_px: 310,
        h_px: 88,
        baselines: vec![30.25, 74.25],
        line_ends: vec![3, 6],
        lines: 2,
        overflow: true,
    };
    assert_eq!(
        TextMetrics::decode(&metrics.encode()).as_ref(),
        Ok(&metrics)
    );
    all.push(good(
        "text_metrics",
        "two lines",
        &metrics.encode(),
        size(&metrics),
    ));
    all.extend(malformed());
    unchanged("messages.json", all);
}

/// Every component has these props, so a renderer knows them without a descriptor.
#[test]
fn shared_fields_are_listed() {
    let fields = perigee_types::shared::fields().iter().map(|field| {
        json!({
            "id": field.prop.id.0,
            "name": field.prop.name,
            "group": lower(field.group),
            "kind": field.prop.kind.describe(),
        })
    });
    unchanged("shared.json", fields.collect());
}

fn malformed() -> Vec<Json> {
    let whole = to_renderer()[0].1.encode();
    let change = |at: usize, byte: u8| {
        let mut bytes = whole.clone();
        bytes[at] = byte;
        bytes
    };
    // Version, tag, target, two revisions and one of the environment come before the count.
    let count = 2 + 1 + 16 + 24;
    let mut cases = vec![
        ("another version", change(0, 99), "protocol"),
        ("an unknown message", change(2, 9), "unknown_tag"),
        (
            "an unknown operation",
            change(count + 4, 200),
            "unknown_tag",
        ),
        ("more entries than bytes", change(count + 1, 1), "truncated"),
        (
            "more entries than allowed",
            change(count + 3, 255),
            "too_large",
        ),
        ("nothing", vec![], "truncated"),
        ("only a version", whole[..2].to_vec(), "truncated"),
        ("half of it", whole[..whole.len() / 2].to_vec(), "truncated"),
        (
            "one byte short",
            whole[..whole.len() - 1].to_vec(),
            "truncated",
        ),
    ];
    cases.push((
        "one byte too many",
        [&whole[..], &[0]].concat(),
        "trailing_bytes",
    ));
    let bad = |(name, bytes, expected): (&str, Vec<u8>, &str)| {
        let error = ToRenderer::decode(&bytes).expect_err(name);
        assert_eq!(wire_error(&error), expected, "{name}");
        json!({ "type": "to_renderer", "name": name, "bytes": hex(&bytes), "error": expected })
    };
    let mut all: Vec<Json> = cases.into_iter().map(bad).collect();

    // ToEngine::Event carrying PropValue::Handle must be rejected at the wire boundary.
    let event_with_handle = ToEngine::Event(Event {
        target: TARGET,
        node: NodeId(2),
        binding_gen: BindingGen(4),
        observed_rev: Rev(42),
        name: EventId(1),
        seq: 9,
        payload: PropSet::from([(
            PropId(1),
            PropValue::Handle(HandleLease {
                lease_id: LeaseId(7),
                attachment: TARGET.attachment,
                kind_hash: handle_kind_hash("@test/media", "player"),
                generation: 3,
            }),
        )]),
    })
    .encode();
    let err = ToEngine::decode(&event_with_handle).expect_err("event handle must be refused");
    assert_eq!(err, WireError::HandleNotAllowed);
    assert_eq!(wire_error(&err), "handle_not_allowed");
    all.push(json!({
        "type": "to_engine",
        "name": "an event with a handle",
        "bytes": hex(&event_with_handle),
        "error": "handle_not_allowed",
    }));

    all
}

/// Notes what passes between an engine and a renderer that behaves.
struct Session {
    rig: Rig,
    client: Client,
    steps: Vec<Json>,
}

impl Session {
    fn new() -> Self {
        let rig = Rig::new();
        let mount = rig.engine.handle.mount(rig.request(1)).expect("room");
        let client = Client::new(&rig, mount);
        let mut session = Self {
            rig,
            client,
            steps: vec![],
        };
        session.attach(env());
        session
    }

    fn send(&mut self, step: &str, message: ToEngine) {
        let bytes = message.encode();
        self.steps.push(json!({ step: hex(&bytes) }));
        self.rig.engine.handle.receive(&bytes).expect("accepted");
        self.rig.settle();
    }

    fn attach(&mut self, env: Env) {
        self.client.attach(env.clone());
        let target = self.client.target;
        let messages = [
            ToEngine::Control(Control {
                target,
                kind: ControlKind::Attach,
                seen: Rev(0),
            }),
            ToEngine::Env(EnvUpdate {
                target,
                env_rev: self.client.env_rev,
                env,
            }),
        ];
        // The client has sent both already.
        let bytes: Vec<_> = messages.iter().map(|it| hex(&it.encode())).collect();
        self.steps.push(json!({ "attach": bytes }));
        self.rig.settle();
    }

    fn tell(&mut self, command: &str) {
        self.steps.push(json!({ "tell": command }));
        self.rig.tell(self.client.mount, command);
    }

    fn arrive(&mut self) {
        for message in self.client.take() {
            self.steps.push(json!({ "engine": hex(&message.encode()) }));
            self.client.apply(message);
        }
        let ack = Ack {
            target: self.client.target,
            rev: self.client.rev,
        };
        self.send("ack", ToEngine::Ack(ack));
    }

    fn lose(&mut self) {
        for message in self.client.take() {
            self.steps.push(json!({ "lost": hex(&message.encode()) }));
        }
    }

    /// The messages arrive, but one before them is missing.
    fn arrive_after_gap(&mut self) {
        let mut seen = self.client.rev;
        for message in self.client.take() {
            self.steps.push(json!({ "engine": hex(&message.encode()) }));
            if let ToRenderer::Batch(batch) = message {
                seen = batch.rev;
            }
        }
        let control = Control {
            target: self.client.target,
            kind: ControlKind::Resync,
            seen,
        };
        self.send("resync", ToEngine::Control(control));
    }

    fn touch(&mut self, step: &str, name: &str) {
        let event = self.client.event(name);
        self.send(step, ToEngine::Event(event));
    }

    fn look(&mut self) {
        let nodes: Vec<_> = self.client.mirror.records().iter().map(node).collect();
        self.steps.push(json!({ "nodes": nodes }));
    }

    fn end(self, name: &str) -> Json {
        json!({ "name": name, "steps": self.steps })
    }
}

#[test]
fn sessions_are_the_same_for_every_renderer() {
    let mut all = Vec::new();

    let mut session = Session::new();
    session.arrive();
    session.look();
    let healthy = Control {
        target: session.client.target,
        kind: ControlKind::ConfirmHealthy,
        seen: session.client.rev,
    };
    session.send("healthy", ToEngine::Control(healthy));
    for _ in 0..2 {
        session.touch("press", button::NAME);
        session.arrive();
    }
    session.touch("tap", PAD);
    session.tell("rows:2");
    session.arrive();
    session.tell("churn:1");
    session.arrive();
    session.look();
    all.push(session.end("presses and lists"));

    let mut session = Session::new();
    session.arrive();
    session.tell("set:lost");
    session.lose();
    session.tell("set:after the gap");
    session.arrive_after_gap();
    session.arrive();
    session.touch("press", button::NAME);
    session.arrive();
    session.look();
    all.push(session.end("a gap brings a snapshot"));

    let mut session = Session::new();
    session.arrive();
    session.touch("press", button::NAME);
    session.lose();
    session.attach(Env {
        viewport_px: (800, 400),
        ..env()
    });
    session.arrive();
    session.look();
    session.touch("press", button::NAME);
    session.arrive();
    session.look();
    all.push(session.end("another renderer takes over"));

    let mut session = Session::new();
    session.arrive();
    let target = session.client.target;
    session.client.env_rev.0 += 1;
    let update = EnvUpdate {
        target,
        env_rev: session.client.env_rev,
        env: Env {
            theme_rev: 1,
            ..env()
        },
    };
    session.send("environment", ToEngine::Env(update));
    session.arrive();
    session.look();
    all.push(session.end("a new palette"));

    unchanged("sessions.json", all);
}
