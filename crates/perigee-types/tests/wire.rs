//! Messages survive the trip unchanged, and damaged ones are refused.

#![forbid(unsafe_code)]

use std::sync::Arc;

use perigee_types::env::{AppState, Contrast, ControlMetrics, Metrics};
use perigee_types::geometry::Edges;
use perigee_types::schema::{
    A11yRole, A11ySpec, ChildRule, ComponentSpec, EventSpec, Kind, MAX_TEXT, Measure, Platform,
    PropSet, PropSpec, SchemaError, TextRole, Version,
};
use perigee_types::shared;
use perigee_types::text::{
    Finite, MetricSpan, MetricsKey, TextContent, TextDirection, TextMetrics, TextRequest,
    TextStyle, TextWidth,
};
use perigee_types::value::{
    Color, ColorPart, ColorRole, Length, Palette, PropValue, Scope, Space, Span,
};
use perigee_types::wire::*;
use perigee_types::*;

const TARGET: Target = Target {
    surface: SurfaceId(7),
    mount_gen: MountGen(3),
    attachment: AttachmentId(0x0102_0304_0506_0708),
};
const RATE: PropId = PropId(1);
const RATED: EventId = EventId(1);
const STARS: PropId = PropId(1);

/// A component that Perigee has never heard of.
fn rating() -> ComponentSpec {
    let mut rated = EventSpec {
        id: RATED,
        name: "on_rate".into(),
        payload: vec![PropSpec::new(
            STARS.0,
            "stars",
            Kind::Int { min: 0, max: 5 },
        )],
        positional: false,
    };
    rated.payload[0].required = true;
    ComponentSpec {
        name: "@acme/rating".into(),
        version: Version::new(1, 0),
        fingerprint: 42,
        groups: vec![shared::Group::Item],
        props: vec![PropSpec::new(RATE.0, "rate", Kind::Number { min: 0.0, max: 5.0 }).required()],
        events: vec![rated],
        children: ChildRule::None,
        measure: Measure::Fixed("rating".into()),
        a11y: A11ySpec {
            role: A11yRole::Slider,
            name_from: None,
        },
        platforms: vec![Platform::Android],
        behaviors: vec![],
        variants: None,
        grants: vec![],
    }
}

fn every_value() -> PropSet {
    let campus = Color::Literal(Palette {
        light: 0xFF10_2030,
        dark: 0xFFA0_B0C0,
        light_contrast: 0xFF00_0000,
        dark_contrast: 0xFFFF_FFFF,
    });
    let nested = vec![
        Scope::from([(
            ColorRole::Accent,
            (campus, Color::Role(ColorRole::Surface, ColorPart::Ink)),
        )]),
        // Nested inside it, clearing nothing, and still a scope of its own.
        Scope::new(),
        Scope::from([(
            ColorRole::Accent,
            (
                Color::Role(ColorRole::Critical, ColorPart::Fill),
                Color::Role(ColorRole::Critical, ColorPart::Ink),
            ),
        )]),
    ];
    let span = Span {
        text: "अ bold".to_owned(),
        size: Some(17.5),
        weight: Some(700),
        italic: true,
        color: Some(campus),
    };
    let values = [
        PropValue::Bool(true),
        PropValue::Int(-5),
        PropValue::Number(0.1),
        PropValue::Str("héllo".to_owned()),
        PropValue::Choice(3),
        PropValue::Color(Color::Role(ColorRole::Accent, ColorPart::Fill)),
        PropValue::Length(Length::Auto),
        PropValue::Length(Length::Percent(50.0)),
        PropValue::Length(Length::Space(Space::Md)),
        PropValue::Length(Length::Fixed(12.0)),
        PropValue::Spans(vec![span, Span::default()]),
        PropValue::Scopes(nested),
        PropValue::Handle(HandleLease {
            lease_id: LeaseId(11),
            attachment: AttachmentId(22),
            kind_hash: handle_kind_hash("@acme/maps", "controller"),
            generation: 33,
        }),
    ];
    (1..).map(PropId).zip(values).collect()
}

fn batch() -> ToRenderer {
    let (parent, id) = (NodeId(1), NodeId(u64::MAX));
    let rect = PxRect {
        x: -4,
        y: 0,
        w: 1080,
        h: 48,
    };
    ToRenderer::Batch(Batch {
        target: TARGET,
        base_rev: Rev(8),
        rev: Rev(9),
        env_rev: EnvRev(2),
        ops: vec![
            Op::Create {
                id,
                kind: ComponentId(5),
            },
            Op::Set {
                id,
                props: every_value(),
            },
            Op::Reset {
                id,
                prop: shared::id::GROW,
            },
            Op::Insert {
                parent,
                id,
                index: 0,
            },
            Op::Move {
                parent,
                id,
                index: 2,
            },
            Op::Bind {
                id,
                binding_gen: BindingGen(4),
                events: EventSet(0x8000_0001),
            },
            Op::Place {
                id,
                rect,
                content: None,
                measure_rev: None,
            },
            Op::Place {
                id,
                rect,
                content: Some((1080, 9000)),
                measure_rev: Some(MeasureRev(7)),
            },
            Op::Remove { id },
        ],
    })
}

fn snapshot() -> ToRenderer {
    let root = NodeRecord {
        id: NodeId(1),
        kind: ComponentId(4),
        parent: None,
        props: PropSet::new(),
        binding_gen: BindingGen(0),
        events: EventSet::default(),
        rect: PxRect::default(),
        content: None,
        measure_rev: None,
    };
    let child = NodeRecord {
        id: NodeId(2),
        parent: Some(NodeId(1)),
        props: every_value(),
        binding_gen: BindingGen(6),
        events: EventSet(1),
        measure_rev: Some(MeasureRev(3)),
        ..root.clone()
    };
    ToRenderer::Snapshot(Snapshot {
        target: TARGET,
        rev: Rev(9),
        env_rev: EnvRev(2),
        nodes: vec![root, child],
    })
}

fn to_engine() -> Vec<ToEngine> {
    let metrics = Metrics {
        generation: 3,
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
    };
    let mut messages = vec![
        ToEngine::Event(Event {
            target: TARGET,
            node: NodeId(2),
            binding_gen: BindingGen(6),
            observed_rev: Rev(9),
            name: RATED,
            seq: 11,
            payload: PropSet::from([(STARS, PropValue::Int(4))]),
        }),
        ToEngine::Ack(Ack {
            target: TARGET,
            rev: Rev(9),
        }),
        ToEngine::Env(EnvUpdate {
            target: TARGET,
            env_rev: EnvRev(3),
            env: Env {
                viewport_px: (1080, 2400),
                insets_px: Edges {
                    start: 0,
                    top: 63,
                    end: 0,
                    bottom: 44,
                },
                density: 2.625,
                font_scale: 1.3,
                locale: "ar-EG".to_owned(),
                rtl: true,
                contrast: Contrast::High,
                reduced_motion: true,
                metrics: Arc::new(metrics),
                app_state: AppState::Background,
                is_24_hour: true,
                ..Env::default()
            },
        }),
        ToEngine::IslandReport(IslandReport {
            target: TARGET,
            node: NodeId(2),
            env_rev: EnvRev(3),
            measure_rev: MeasureRev(5),
            seq: 11,
            width_px: 320,
            height_px: 180,
        }),
    ];
    for kind in [
        ControlKind::Attach,
        ControlKind::Detach,
        ControlKind::Resync,
        ControlKind::ConfirmHealthy,
    ] {
        messages.push(ToEngine::Control(Control {
            target: TARGET,
            kind,
            seen: Rev(7),
        }));
    }
    messages
}

#[test]
fn batch_wire_roundtrip() {
    for message in [batch(), snapshot()] {
        assert_eq!(ToRenderer::decode(&message.encode()), Ok(message));
    }
    for message in to_engine() {
        assert_eq!(ToEngine::decode(&message.encode()), Ok(message));
    }
}

#[test]
fn plugin_props_and_events_pass_without_shared_changes() {
    let spec = rating();
    let props = PropSet::from([
        (RATE, PropValue::Number(4.5)),
        (shared::id::GROW, PropValue::Number(1.0)),
    ]);
    let set = ToRenderer::Batch(Batch {
        target: TARGET,
        base_rev: Rev(0),
        rev: Rev(1),
        env_rev: EnvRev(0),
        ops: vec![Op::Set {
            id: NodeId(1),
            props: props.clone(),
        }],
    });
    assert_eq!(ToRenderer::decode(&set.encode()), Ok(set));
    assert_eq!(spec.check_complete(&props), Ok(()));
    let event = spec.event(RATED).expect("the declared event");
    let stars = |value| event.check(&spec, &PropSet::from([(STARS, value)]));
    assert_eq!(stars(PropValue::Int(4)), Ok(()));
    let error: SchemaError = stars(PropValue::Int(6)).expect_err("six stars");
    assert_eq!(error.prop, "on_rate.stars");
    assert!(event.check(&spec, &PropSet::new()).is_err());
}

#[test]
fn every_truncation_is_refused() {
    let messages = [batch().encode(), snapshot().encode()];
    for bytes in &messages {
        for end in 0..bytes.len() {
            let error = ToRenderer::decode(&bytes[..end]).expect_err("a cut message");
            assert_eq!(error, WireError::Truncated, "cut at {end}");
        }
        let longer = [bytes.as_slice(), &[0]].concat();
        assert_eq!(ToRenderer::decode(&longer), Err(WireError::TrailingBytes));
    }
    for message in to_engine() {
        let bytes = message.encode();
        for end in 0..bytes.len() {
            assert_eq!(
                ToEngine::decode(&bytes[..end]),
                Err(WireError::Truncated),
                "cut at {end}"
            );
        }
    }
}

/// A changed byte may still be a valid message. It must never panic, and what decodes must
/// encode to the same bytes, or two sides could disagree about one message.
#[test]
fn every_corrupted_byte_is_refused_or_exact() {
    for bytes in [batch().encode(), snapshot().encode()] {
        for index in 0..bytes.len() {
            for value in [0, 1, 0x7F, 0xFF, bytes[index] ^ 1] {
                let mut damaged = bytes.clone();
                damaged[index] = value;
                if let Ok(message) = ToRenderer::decode(&damaged) {
                    assert_eq!(message.encode(), damaged, "byte {index} = {value}");
                }
            }
        }
    }
}

#[test]
fn protocol_mismatch_is_named() {
    let mut bytes = batch().encode();
    bytes[0] += 1;
    let found = PROTOCOL_VERSION + 1;
    assert_eq!(
        ToRenderer::decode(&bytes),
        Err(WireError::Protocol {
            expected: PROTOCOL_VERSION,
            found
        })
    );
}

#[test]
fn huge_counts_are_refused_before_reading() {
    let empty = ToRenderer::Batch(Batch {
        target: TARGET,
        base_rev: Rev(0),
        rev: Rev(1),
        env_rev: EnvRev(0),
        ops: vec![],
    });
    let mut bytes = empty.encode();
    let at = bytes.len() - 4;
    bytes[at..].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(ToRenderer::decode(&bytes), Err(WireError::TooLarge));
    bytes[at..].copy_from_slice(&1000_u32.to_le_bytes());
    assert_eq!(ToRenderer::decode(&bytes), Err(WireError::Truncated));
    let long = vec![0; MAX_MESSAGE + 1];
    assert_eq!(ToRenderer::decode(&long), Err(WireError::TooLarge));
}

/// Changing this means changing `PROTOCOL_VERSION` and every renderer.
#[test]
fn bytes_are_pinned() {
    let ack = ToEngine::Ack(Ack {
        target: TARGET,
        rev: Rev(9),
    });
    let expected = [
        5, 0, // protocol
        2, // ack
        7, 0, 0, 0, // surface
        3, 0, 0, 0, // mount
        8, 7, 6, 5, 4, 3, 2, 1, // attachment
        9, 0, 0, 0, 0, 0, 0, 0, // revision
    ];
    assert_eq!(ack.encode(), expected);
    let report = ToEngine::IslandReport(IslandReport {
        target: TARGET,
        node: NodeId(2),
        env_rev: EnvRev(3),
        measure_rev: MeasureRev(4),
        seq: 5,
        width_px: 320,
        height_px: 180,
    });
    let expected_report = [
        5, 0, // protocol
        5, // island report
        7, 0, 0, 0, // surface
        3, 0, 0, 0, // mount
        8, 7, 6, 5, 4, 3, 2, 1, // attachment
        2, 0, 0, 0, 0, 0, 0, 0, // node
        3, 0, 0, 0, 0, 0, 0, 0, // env_rev
        4, 0, 0, 0, 0, 0, 0, 0, // measure_rev
        5, 0, 0, 0, 0, 0, 0, 0, // seq
        64, 1, 0, 0, // width_px (320)
        180, 0, 0, 0, // height_px (180)
    ];
    assert_eq!(report.encode(), expected_report);
}

fn nested(depth: usize) -> Value {
    (0..depth).fold(Value::Null, |inside, _| Value::List(vec![inside]))
}

#[test]
fn host_messages_roundtrip() {
    let request = TextRequest {
        content: Arc::new(TextContent {
            spans: vec![MetricSpan {
                text: "వార్త".to_owned(),
                size: Some(Finite::new(18.5)),
                weight: Some(600),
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
                font_scale: Finite::new(1.3),
                font_rev: 3,
                generation: 4,
                locale: "te-IN".to_owned(),
                rtl: false,
                selection: 42,
            }),
        }),
        width: TextWidth::Definite(320),
    };
    assert_eq!(TextRequest::decode(&request.encode()), Ok(request));
    let metrics = TextMetrics {
        w_px: 310,
        h_px: 88,
        baselines: vec![30.25, 74.25],
        line_ends: vec![3, 6],
        lines: 2,
        overflow: true,
    };
    let bytes = metrics.encode();
    assert_eq!(TextMetrics::decode(&bytes), Ok(metrics));
    for end in 0..bytes.len() {
        assert!(TextMetrics::decode(&bytes[..end]).is_err());
    }
    let value = Value::record([
        ("bytes", Value::Bytes(vec![0x00, 0xff, 0xfe, 0x80])),
        ("count", Value::Number(3.0)),
        ("done", Value::Bool(true)),
        (
            "items",
            Value::List(vec![Value::Str("a".to_owned()), Value::Null]),
        ),
        ("nested", Value::record([("x", Value::Null)])),
    ]);
    let bytes = value.encode();
    assert_eq!(Value::decode(&bytes), Ok(value));
    for end in 0..bytes.len() {
        assert!(Value::decode(&bytes[..end]).is_err());
    }
    let tiny = ValueLimits::new(4, 4, 2);
    assert_eq!(
        Value::decode_with(&Value::Bytes(vec![1, 2, 3]).encode(), MAX_MESSAGE, tiny),
        Err(WireError::TooLarge)
    );
}

#[test]
fn host_data_has_a_depth() {
    let deepest = nested(32);
    assert_eq!(Value::decode(&deepest.encode()), Ok(deepest));
    let refused = Value::decode(&nested(33).encode());
    assert_eq!(refused, Err(WireError::TooLarge));
}

#[test]
fn host_data_enforces_aggregate_entries_and_bytes() {
    // Many small lists stay under the per-container cap, but exceed the aggregate entry limit.
    let chunk = Value::List(vec![Value::Null; 200]);
    let wide = Value::List(vec![chunk; 60]);
    let encoded = wide.encode();
    assert!(encoded.len() < MAX_MESSAGE);
    assert_eq!(Value::decode(&encoded), Err(WireError::TooLarge));

    // Many strings stay under MAX_TEXT each, but exceed the aggregate byte limit.
    let big_str = Value::Str("a".repeat(MAX_TEXT));
    let many_strings = Value::List(vec![big_str; 40]);
    let encoded = many_strings.encode();
    assert!(encoded.len() < MAX_MESSAGE);
    assert_eq!(Value::decode(&encoded), Err(WireError::TooLarge));

    // Record keys count toward aggregate bytes too.
    let mut fields = std::collections::BTreeMap::new();
    for i in 0..40 {
        fields.insert(format!("{i:04}{}", "k".repeat(MAX_TEXT - 4)), Value::Null);
    }
    let many_keys = Value::Record(fields);
    assert_eq!(Value::decode(&many_keys.encode()), Err(WireError::TooLarge));

    // Custom tight limits work via decode_with and ValueLimits::check.
    let small = Value::List(vec![Value::Str("hello".into()), Value::Number(1.0)]);
    let tight = ValueLimits::new(4, 3, 5);
    assert_eq!(tight.check(&small), Ok(()));
    assert_eq!(
        Value::decode_with(&small.encode(), MAX_MESSAGE, tight),
        Ok(small.clone())
    );
    assert_eq!(
        ValueLimits::new(4, 2, 5).check(&small),
        Err(ValueError::TooManyEntries)
    );
    assert_eq!(
        Value::decode_with(&small.encode(), MAX_MESSAGE, ValueLimits::new(4, 2, 5)),
        Err(WireError::TooLarge)
    );
    assert_eq!(
        ValueLimits::new(4, 10, 4).check(&small),
        Err(ValueError::TooLarge)
    );
    assert_eq!(
        ValueLimits::WIRE.check(&Value::Number(f64::NAN)),
        Err(ValueError::NotFinite)
    );
    assert_eq!(
        ValueLimits::WIRE.check(&Value::Number(f64::INFINITY)),
        Err(ValueError::NotFinite)
    );
}

#[test]
fn handles_roundtrip_on_props_but_are_refused_on_events_and_host_data() {
    let kind_hash = handle_kind_hash("@acme/maps", "controller");
    assert_ne!(kind_hash, handle_kind_hash("@acme/maps", "other"));
    assert_ne!(kind_hash, handle_kind_hash("@other/maps", "controller"));

    let lease = HandleLease {
        lease_id: LeaseId(9),
        attachment: AttachmentId(4),
        kind_hash,
        generation: 7,
    };
    let batch = ToRenderer::Batch(Batch {
        target: TARGET,
        base_rev: Rev(0),
        rev: Rev(1),
        env_rev: EnvRev(0),
        ops: vec![Op::Set {
            id: NodeId(1),
            props: PropSet::from([(PropId(1), PropValue::Handle(lease))]),
        }],
    });
    assert_eq!(ToRenderer::decode(&batch.encode()), Ok(batch));

    let event = ToEngine::Event(Event {
        target: TARGET,
        node: NodeId(1),
        binding_gen: BindingGen(1),
        observed_rev: Rev(1),
        name: EventId(1),
        seq: 1,
        payload: PropSet::from([(PropId(1), PropValue::Handle(lease))]),
    });
    assert_eq!(
        ToEngine::decode(&event.encode()),
        Err(WireError::HandleNotAllowed)
    );

    let href = HandleRef {
        slot: 2,
        generation: 7,
        kind_hash,
    };
    let handle_val = Value::Handle(href);
    let nested = Value::record([("items", Value::List(vec![handle_val.clone()]))]);
    assert_eq!(handle_val.type_name(), "handle");
    assert!(handle_val.contains_handle());
    assert!(nested.contains_handle());
    assert!(!Value::record([("ok", Value::Bool(true))]).contains_handle());

    // ValueLimits::check allows handles (charged as 1 entry); check_plain rejects them.
    assert_eq!(ValueLimits::SCRIPT.check(&nested), Ok(()));
    assert_eq!(
        ValueLimits::new(4, 2, 64)
            .check(&Value::List(vec![handle_val.clone(), handle_val.clone()])),
        Err(ValueError::TooManyEntries)
    );
    assert_eq!(
        ValueLimits::SCRIPT.check_plain(&handle_val),
        Err(ValueError::HandleNotAllowed)
    );
    assert_eq!(
        ValueLimits::SCRIPT.check_plain(&nested),
        Err(ValueError::HandleNotAllowed)
    );

    // Host-data wire boundary rejects handles on both try_encode and decode.
    assert_eq!(handle_val.try_encode(), Err(WireError::HandleNotAllowed));
    assert_eq!(nested.try_encode(), Err(WireError::HandleNotAllowed));
    assert_eq!(
        Value::decode(&handle_val.encode()),
        Err(WireError::HandleNotAllowed)
    );
    assert_eq!(
        Value::decode(&nested.encode()),
        Err(WireError::HandleNotAllowed)
    );
}

#[test]
fn pack_manifest_grants_roundtrip() {
    use perigee_types::pack::{FORMAT_VERSION, PackKind, PackManifest};

    assert_eq!(FORMAT_VERSION, 3);
    let manifest = PackManifest {
        id: "cards".to_owned(),
        version: Version::new(1, 0),
        kind: PackKind::Code,
        entry: Some("main.luau".to_owned()),
        api: "0.1..1.0".parse().unwrap(),
        sdk: "0.1..1.0".parse().unwrap(),
        std: "0.1..1.0".parse().unwrap(),
        components: Default::default(),
        platform_components: Default::default(),
        optional_components: Default::default(),
        modules: Default::default(),
        optional: Default::default(),
        grants: vec!["camera.use".to_owned(), "location.read".to_owned()],
        codegen: Default::default(),
        files: vec![],
    };
    assert_eq!(PackManifest::decode(&manifest.encode()), Ok(manifest));
}

#[test]
fn text_batches_roundtrip_and_refuse_malformed() {
    let key = Arc::new(MetricsKey {
        density: Finite::new(2.625),
        font_scale: Finite::new(1.0),
        font_rev: 2,
        generation: 5,
        locale: "en-US".to_owned(),
        rtl: false,
        selection: 9,
    });
    let first = TextRequest {
        content: Arc::new(TextContent {
            spans: vec![MetricSpan {
                text: "Hello".to_owned(),
                size: None,
                weight: None,
                italic: false,
            }],
            style: TextStyle {
                role: TextRole::Body,
                control: None,
                size: None,
                weight: None,
                tracking: None,
                leading: None,
                direction: TextDirection::Content,
                ellipsis: true,
                tabular_nums: false,
                emphasized: false,
            },
            max_lines: None,
            key: key.clone(),
        }),
        width: TextWidth::MaxContent,
    };
    let second = TextRequest {
        content: Arc::new(TextContent {
            spans: vec![MetricSpan {
                text: "వార్త".to_owned(),
                size: Some(Finite::new(16.0)),
                weight: Some(700),
                italic: true,
            }],
            style: TextStyle {
                role: TextRole::Title,
                control: Some("button.filled".into()),
                size: Some(Finite::new(18.0)),
                weight: Some(600),
                tracking: Some(Finite::new(0.25)),
                leading: Some(Finite::new(22.0)),
                direction: TextDirection::Rtl,
                ellipsis: false,
                tabular_nums: true,
                emphasized: true,
            },
            max_lines: Some(3),
            key,
        }),
        width: TextWidth::Definite(240),
    };

    // Empty batches roundtrip cleanly.
    let empty_reqs = TextRequest::encode_batch(&[]);
    assert_eq!(TextRequest::decode_batch(&empty_reqs), Ok(vec![]));
    let empty_metrics = TextMetrics::encode_batch(&[]);
    assert_eq!(TextMetrics::decode_batch(&empty_metrics), Ok(vec![]));

    // Multi-item batches roundtrip cleanly, and every truncation / trailing byte is refused.
    let requests = vec![first, second];
    let req_bytes = TextRequest::encode_batch(&requests);
    assert_eq!(TextRequest::decode_batch(&req_bytes), Ok(requests));
    for end in 0..req_bytes.len() {
        assert_eq!(
            TextRequest::decode_batch(&req_bytes[..end]),
            Err(WireError::Truncated),
            "request batch cut at {end}"
        );
    }
    let trailing_req = [req_bytes.as_slice(), &[0]].concat();
    assert_eq!(
        TextRequest::decode_batch(&trailing_req),
        Err(WireError::TrailingBytes)
    );

    let metrics = vec![
        TextMetrics {
            w_px: 40,
            h_px: 20,
            baselines: vec![15.0],
            line_ends: vec![5],
            lines: 1,
            overflow: false,
        },
        TextMetrics {
            w_px: 240,
            h_px: 64,
            baselines: vec![20.5, 52.5],
            line_ends: vec![4, 8],
            lines: 2,
            overflow: true,
        },
    ];
    let met_bytes = TextMetrics::encode_batch(&metrics);
    assert_eq!(TextMetrics::decode_batch(&met_bytes), Ok(metrics));
    for end in 0..met_bytes.len() {
        assert_eq!(
            TextMetrics::decode_batch(&met_bytes[..end]),
            Err(WireError::Truncated),
            "metrics batch cut at {end}"
        );
    }
    let trailing_met = [met_bytes.as_slice(), &[0]].concat();
    assert_eq!(
        TextMetrics::decode_batch(&trailing_met),
        Err(WireError::TrailingBytes)
    );

    // Protocol version mismatch and over-limit counts are refused.
    let mut bad_ver = empty_reqs.clone();
    bad_ver[0] += 1;
    assert_eq!(
        TextRequest::decode_batch(&bad_ver),
        Err(WireError::Protocol {
            expected: PROTOCOL_VERSION,
            found: PROTOCOL_VERSION + 1,
        })
    );
    let mut too_many = PROTOCOL_VERSION.to_le_bytes().to_vec();
    too_many.extend(((MAX_TEXT_BATCH as u32) + 1).to_le_bytes());
    assert_eq!(
        TextRequest::decode_batch(&too_many),
        Err(WireError::TooLarge)
    );
    assert_eq!(
        TextMetrics::decode_batch(&too_many),
        Err(WireError::TooLarge)
    );
    let mut truncated_count = PROTOCOL_VERSION.to_le_bytes().to_vec();
    truncated_count.extend(10_u32.to_le_bytes());
    assert_eq!(
        TextRequest::decode_batch(&truncated_count),
        Err(WireError::Truncated)
    );
    assert_eq!(
        TextMetrics::decode_batch(&truncated_count),
        Err(WireError::Truncated)
    );
}

#[test]
fn stored_snapshot_matches_map_encoding() {
    let message = snapshot();
    let ToRenderer::Snapshot(s) = &message else {
        unreachable!()
    };
    let mut encoder = SnapshotEncoder::begin(s.target, s.rev, s.env_rev, s.nodes.len());
    for n in &s.nodes {
        let mut stored = perigee_types::schema::StoredProps::default();
        for (id, value) in n.props.iter().rev() {
            stored.insert(*id, value.clone());
        }
        encoder.push_node(
            n.id,
            n.kind,
            n.parent,
            &stored,
            n.binding_gen,
            n.events,
            n.rect,
            n.content,
            n.measure_rev,
        );
    }
    assert_eq!(encoder.finish(), message.encode());
}
