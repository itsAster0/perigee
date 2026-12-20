//! Values are checked once, against the descriptor, and errors name the prop.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};

use perigee_types::error::{Diagnostic, FaultCode, Phase};
use perigee_types::schema::*;
use perigee_types::shared::{self, Group, SHORTHANDS};
use perigee_types::value::{Color, ColorPart, ColorRole, Length, Space};
use perigee_types::*;

const TITLE: PropId = PropId(1);
const LINES: PropId = PropId(2);
const LOOK: PropId = PropId(3);

fn spec(name: &'static str) -> ComponentSpec {
    ComponentSpec {
        name: name.into(),
        version: Version::new(1, 0),
        fingerprint: 7,
        groups: vec![Group::Container, Group::Item, Group::Decoration],
        props: vec![
            PropSpec::new(TITLE.0, "title", Kind::Text).required(),
            PropSpec::new(LINES.0, "max_lines", Kind::Int { min: 1, max: 1000 })
                .default(PropValue::Int(3)),
            PropSpec::new(
                LOOK.0,
                "variant",
                Kind::Choice(vec!["filled".into(), "glass".into()]),
            ),
        ],
        events: vec![EventSpec {
            id: EventId(1),
            name: "on_press".into(),
            payload: vec![],
            positional: false,
        }],
        children: ChildRule::Many,
        measure: Measure::Container,
        a11y: A11ySpec {
            role: A11yRole::Button,
            name_from: Some(TITLE),
        },
        platforms: vec![Platform::Android, Platform::Ios],
        behaviors: vec!["press".into(), "focus".into()],
        variants: Some(Variants {
            prop: LOOK,
            fallbacks: vec![("glass".into(), "filled".into())],
        }),
        grants: vec![],
    }
}

fn card() -> ComponentSpec {
    spec("@acme/card")
}

fn reason(id: PropId, value: Value) -> Reason {
    card()
        .read(id, &value)
        .expect_err("an invalid value")
        .reason
}

fn color(role: &str, part: &str) -> Value {
    Value::record([
        ("kind", "color".into()),
        ("role", role.into()),
        ("part", part.into()),
    ])
}

fn space(id: &str) -> Value {
    Value::record([("kind", "space".into()), ("id", id.into())])
}

#[test]
fn view_defaults_roundtrip() {
    let mut seen = 0;
    for field in shared::fields() {
        let Some(default) = &field.prop.default else {
            continue;
        };
        let name = &field.prop.name;
        let written = field.prop.kind.write(default);
        assert_eq!(
            field.prop.kind.read(&written).as_ref(),
            Ok(default),
            "{name}"
        );
        seen += 1;
    }
    assert!(seen > 30, "only {seen} defaults");
}

#[test]
fn reset_restores_default() {
    let spec = card();
    let mut props = PropSet::new();
    assert_eq!(spec.value(&props, LINES), Some(&PropValue::Int(3)));
    props.insert(LINES, PropValue::Int(1));
    assert_eq!(spec.value(&props, LINES), Some(&PropValue::Int(1)));
    props.remove(&LINES);
    assert_eq!(spec.value(&props, LINES), Some(&PropValue::Int(3)));
    // Nothing in the descriptor, so the platform decides.
    assert_eq!(spec.value(&props, LOOK), None);
}

#[test]
fn invalid_prop_rejected() {
    let spec = card();
    let unknown = spec.read(PropId(99), &Value::Null).expect_err("unknown");
    assert_eq!(
        (unknown.prop.as_str(), &unknown.reason),
        ("#99", &Reason::Unknown)
    );

    let wrong = spec
        .read(TITLE, &Value::Number(3.0))
        .expect_err("wrong type");
    assert_eq!(
        wrong.to_string(),
        "@acme/card · title · expected string or spans, received number"
    );

    for number in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let value = Value::Number(number);
        for id in [shared::id::OPACITY, shared::id::WIDTH, LINES] {
            let error = spec.read(id, &value).expect_err("not finite");
            assert_eq!(error.reason, Reason::NotFinite);
            assert!(!error.prop.starts_with('#'), "{}", error.prop);
        }
    }
    assert_eq!(reason(LINES, Value::Number(0.0)), Reason::OutOfRange);
    assert_eq!(reason(LINES, Value::Number(1e12)), Reason::OutOfRange);
    assert!(matches!(
        reason(LINES, Value::Number(1.5)),
        Reason::WrongType { .. }
    ));
    assert_eq!(
        reason(LOOK, "shiny".into()),
        Reason::UnknownChoice("shiny".to_owned())
    );
    let long = Value::Str("x".repeat(MAX_TEXT + 1));
    assert_eq!(reason(TITLE, long), Reason::TooLarge);
}

/// The same rules hold for values that skip `read`, such as those from the wire.
#[test]
fn typed_values_are_checked_too() {
    let spec = card();
    let cases = [
        (LOOK, PropValue::Choice(2)),
        (LINES, PropValue::Int(0)),
        (LINES, PropValue::Number(2.0)),
        (TITLE, PropValue::Bool(true)),
        (shared::id::OPACITY, PropValue::Number(1.1)),
        (shared::id::GROW, PropValue::Number(f64::NAN)),
        (shared::id::ROW_GAP, PropValue::Length(Length::Auto)),
        (shared::id::ROW_GAP, PropValue::Length(Length::Fixed(-1.0))),
        (shared::id::WIDTH, PropValue::Length(Length::Percent(-1.0))),
    ];
    for (id, value) in cases {
        assert!(spec.check(id, &value).is_err(), "{id:?} accepted {value:?}");
    }
    let offset = PropValue::Length(Length::Fixed(-1.0));
    assert_eq!(spec.check(shared::id::INSET_START, &offset), Ok(()));
}

#[test]
fn required_props_must_be_there() {
    let missing = card()
        .check_complete(&PropSet::new())
        .expect_err("no title");
    assert_eq!(
        (missing.prop.as_str(), missing.reason),
        ("title", Reason::Missing)
    );
}

#[test]
fn shared_fields_need_their_group() {
    let mut spec = card();
    spec.groups = vec![Group::Item];
    assert!(spec.prop(shared::id::WIDTH).is_some());
    assert!(spec.prop(shared::id::PADDING_TOP).is_none());
    assert!(spec.prop(shared::id::A11Y_LABEL).is_some());
    assert!(spec.prop(shared::id::THEME).is_some());
}

#[test]
fn lengths_take_numbers_spaces_percentages_and_auto() {
    let read = |value| card().read(shared::id::WIDTH, &value);
    let length = |length| Ok(PropValue::Length(length));
    assert_eq!(read(Value::Number(0.0)), length(Length::Fixed(0.0)));
    assert_eq!(
        read(Value::Number(MAX_LENGTH)),
        length(Length::Fixed(MAX_LENGTH))
    );
    assert_eq!(read("50%".into()), length(Length::Percent(50.0)));
    assert_eq!(read("auto".into()), length(Length::Auto));
    assert_eq!(read(space("md")), length(Length::Space(Space::Md)));
    assert_eq!(Space::Md.logical(), 12.0);
    for bad in ["50", "%", "inf%", "wide"] {
        assert!(read(bad.into()).is_err(), "{bad}");
    }
    assert_eq!(
        reason(shared::id::WIDTH, Value::Number(MAX_LENGTH + 1.0)),
        Reason::OutOfRange
    );
    assert_eq!(
        reason(shared::id::WIDTH, Value::Number(1e30)),
        Reason::OutOfRange
    );
    assert_eq!(
        reason(shared::id::INSET_START, Value::Number(-MAX_LENGTH - 1.0)),
        Reason::OutOfRange
    );
    assert_eq!(
        card().read(shared::id::INSET_START, &Value::Number(-MAX_LENGTH)),
        length(Length::Fixed(-MAX_LENGTH))
    );
    assert_eq!(
        reason(
            shared::id::WIDTH,
            format!("{}%", MAX_PERCENT + 1.0).as_str().into()
        ),
        Reason::OutOfRange
    );
    assert_eq!(
        reason(shared::id::WIDTH, space("huge")),
        Reason::UnknownRole("huge".to_owned())
    );
}

#[test]
fn colors_stay_symbolic_and_kinds_never_mix() {
    let spec = card();
    let background = shared::id::BACKGROUND;
    let fill = spec.read(background, &color("accent", "fill"));
    let role = Color::Role(ColorRole::Accent, ColorPart::Fill);
    assert_eq!(fill, Ok(PropValue::Color(role)));
    assert!(matches!(
        reason(shared::id::PADDING_TOP, color("accent", "fill")),
        Reason::Malformed(_)
    ));
    assert!(matches!(
        reason(background, space("md")),
        Reason::Malformed(_)
    ));
    assert_eq!(
        reason(background, color("brand", "fill")),
        Reason::UnknownRole("brand".to_owned())
    );
    assert!(matches!(
        reason(background, color("accent", "edge")),
        Reason::Malformed(_)
    ));
}

#[test]
fn literal_colors_need_both_appearances() {
    let literal = |fields: &[(&str, &str)]| {
        let mut record = BTreeMap::from([("kind".to_owned(), Value::from("color"))]);
        record.extend(
            fields
                .iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).into())),
        );
        card().read(shared::id::BACKGROUND, &Value::Record(record))
    };
    let Ok(PropValue::Color(Color::Literal(palette))) =
        literal(&[("light", "#102030"), ("dark", "#A0B0C080")])
    else {
        panic!("a valid literal was refused");
    };
    assert_eq!((palette.light, palette.dark), (0xFF10_2030, 0x80A0_B0C0));
    assert_eq!(palette.light_contrast, palette.light);
    for bad in [
        &[("light", "#102030")][..],
        &[("light", "#102030"), ("dark", "black")],
        &[("light", "#+10203"), ("dark", "#000000")],
        &[
            ("light", "#102030"),
            ("dark", "#000000"),
            ("glow", "#000000"),
        ],
    ] {
        assert!(literal(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn nested_scopes_roundtrip_and_malformed_pairs_fail() {
    let spec = card();
    let pair = |fill, ink| Value::record([("fill", fill), ("ink", ink)]);
    let critical = || pair(color("critical", "fill"), color("critical", "ink"));
    let nested = Value::List(vec![
        Value::record([("accent", critical())]),
        Value::record([]),
        Value::record([("surface", critical()), ("accent", critical())]),
    ]);
    let read = spec.read(shared::id::THEME, &nested).expect("valid scopes");
    assert_eq!(Kind::Scopes.write(&read), nested);

    let scope = |name: &str, value| {
        let scopes = Value::List(vec![Value::record([(name, value)])]);
        spec.read(shared::id::THEME, &scopes)
            .expect_err("a bad scope")
            .reason
    };
    assert_eq!(
        scope("brand", critical()),
        Reason::UnknownRole("brand".to_owned())
    );
    let half = Value::record([("fill", color("accent", "fill"))]);
    assert!(matches!(scope("accent", half), Reason::Malformed(_)));
    let swapped = pair(space("md"), color("accent", "ink"));
    assert!(matches!(scope("accent", swapped), Reason::Malformed(_)));
    assert!(matches!(
        scope("accent", color("accent", "fill")),
        Reason::Malformed(_)
    ));

    let deep = Value::List(vec![Value::record([]); MAX_SCOPES + 1]);
    assert_eq!(reason(shared::id::THEME, deep), Reason::TooLarge);
}

#[test]
fn spans_are_checked_one_by_one() {
    let span = |extra: &[(&str, Value)]| {
        let mut fields = BTreeMap::from([("text".to_owned(), Value::from("a"))]);
        fields.extend(
            extra
                .iter()
                .map(|(key, value)| ((*key).to_owned(), value.clone())),
        );
        card().read(TITLE, &Value::List(vec![Value::Record(fields)]))
    };
    let styled = [
        ("size", Value::Number(20.0)),
        ("weight", Value::Number(700.0)),
        ("italic", Value::Bool(true)),
        ("color", color("accent", "ink")),
    ];
    let read = span(&styled).expect("a valid span");
    assert_eq!(Kind::Text.read(&Kind::Text.write(&read)), Ok(read));
    for bad in [
        ("wieght", Value::Number(700.0)),
        ("weight", Value::Number(50.0)),
        ("weight", Value::Number(f64::NAN)),
        ("size", Value::Number(0.0)),
        ("color", Value::from("#102030")),
    ] {
        assert!(span(std::slice::from_ref(&bad)).is_err(), "{bad:?}");
    }
}

#[test]
fn effects_default_to_geometry() {
    assert_eq!(PropSpec::new(1, "odd", Kind::Bool).effect, Effect::Geometry);
    let effect = |id| shared::field(id).expect("a shared field").prop.effect;
    assert_eq!(effect(shared::id::BACKGROUND), Effect::Paint);
    assert_eq!(effect(shared::id::RADIUS), Effect::Paint);
    assert_eq!(effect(shared::id::BORDER_WIDTH), Effect::Geometry);
    assert_eq!(effect(shared::id::THEME), Effect::Paint);
}

#[test]
fn shared_ids_are_sorted_unique_and_reserved() {
    let ids: Vec<u16> = shared::fields()
        .iter()
        .map(|field| field.prop.id.0)
        .collect();
    assert!(ids.is_sorted_by(|a, b| a < b), "{ids:?}");
    assert!(ids.iter().all(|id| *id >= shared::FIRST));
    let mut names = BTreeSet::new();
    for field in shared::fields() {
        // Authors write these as bare table keys.
        assert!(!["end", "in", "repeat"].contains(&field.prop.name.as_ref()));
        assert!(names.insert((field.group as u8, field.prop.name.clone())));
        assert_eq!(
            shared::field(field.prop.id).map(|f| &f.prop.name),
            Some(&field.prop.name)
        );
    }
    for shorthand in SHORTHANDS {
        assert!(names.insert((shorthand.group as u8, shorthand.name.into())));
        for id in shorthand.fields {
            assert_eq!(shared::field(*id).map(|f| f.group), Some(shorthand.group));
        }
    }
}

#[test]
fn component_ids_ignore_registration_order() {
    let names = ["@acme/card", "@perigee/view", "@acme/badge"];
    let mut specs: Vec<_> = names.map(spec).into();
    let table = ComponentTable::new(specs.clone()).expect("unique names");
    specs.reverse();
    let reversed = ComponentTable::new(specs.clone()).expect("unique names");
    for name in names {
        let (id, found) = table.find(name).expect("a registered component");
        assert_eq!(found.name, name);
        assert_eq!(reversed.find(name).map(|(id, _)| id), Some(id));
        assert_eq!(table.get(id).map(|spec| &spec.name), Some(&found.name));
    }
    assert!(table.get(ComponentId(0)).is_none());
    assert!(table.get(ComponentId(4)).is_none());
    specs.push(spec("@acme/badge"));
    assert_eq!(
        ComponentTable::new(specs).err().as_deref(),
        Some("@acme/badge")
    );
}

#[test]
fn provider_gaps_are_all_reported() {
    let spec = card();
    let good = ProviderSpec {
        id: "@acme/compose-card".into(),
        design: "@acme/compose".into(),
        component: spec.name.clone(),
        fingerprint: spec.fingerprint,
        behaviors: spec.behaviors.clone(),
        variants: vec!["filled".into()],
    };
    // Glass is missing but has a declared fallback.
    assert_eq!(good.gaps(&spec), []);
    let variants = spec.variants.as_ref().expect("variants");
    let glass: Name = "glass".into();
    assert_eq!(
        good.resolve_variant(variants, &glass).map(Name::as_ref),
        Some("filled")
    );

    let bad = ProviderSpec {
        fingerprint: 8,
        behaviors: vec!["press".into()],
        variants: vec!["glass".into()],
        ..good.clone()
    };
    assert_eq!(
        bad.gaps(&spec),
        [
            Gap::Fingerprint,
            Gap::Behavior("focus".into()),
            Gap::Variant("filled".into())
        ]
    );
    let other = ProviderSpec {
        component: "@acme/badge".into(),
        ..good
    };
    assert_eq!(other.gaps(&spec), [Gap::Component]);
}

#[test]
fn versions_have_one_spelling() {
    assert_eq!("1.12".parse(), Ok(Version::new(1, 12)));
    assert!(Version::new(1, 9) < Version::new(1, 12));
    for bad in ["1", "01.0", "+1.0", "1.0.0", "1.x", "70000.0", ""] {
        assert!(bad.parse::<Version>().is_err(), "{bad}");
    }
}

#[test]
fn ranges_include_the_first_and_exclude_the_last() {
    let range: VersionRange = "1.2..2.0".parse().expect("a range");
    let contains = |text: &str| range.contains(text.parse().expect("a version"));
    assert!(contains("1.2") && contains("1.99"));
    assert!(!contains("1.1") && !contains("2.0"));
    assert_eq!(VersionRange::compatible(Version::new(1, 2)), range);
    assert_eq!(range.to_string(), "1.2..2.0");
    for bad in ["1.0", "2.0..1.0", "1.0..1.0", "1.0..", "1.0...2.0"] {
        assert!(bad.parse::<VersionRange>().is_err(), "{bad}");
    }
}

#[test]
fn faults_carry_no_private_text() {
    let fault = Fault {
        code: FaultCode::Script,
        phase: Phase::Getter,
        incident: 0xAB,
    };
    assert_eq!(fault.to_string(), "script in getter (00000000000000ab)");
    let long = "é".repeat(Diagnostic::MAX_BYTES);
    let kept = Diagnostic::new(0xAB, &long);
    assert_eq!(kept.message().len(), Diagnostic::MAX_BYTES);
}

#[test]
fn event_sets_ignore_ids_out_of_range() {
    let mut events = EventSet::default();
    for id in [1, 32] {
        events.insert(EventId(id));
        assert!(events.contains(EventId(id)));
    }
    let before = events;
    for id in [0, 33, 255] {
        events.insert(EventId(id));
        assert!(!events.contains(EventId(id)));
    }
    assert_eq!(events, before);
    events.remove(EventId(1));
    assert_eq!(events, EventSet(1 << 31));
}

#[test]
fn handle_kind_validates_provider_and_resource_hash() {
    let kind = Kind::Handle {
        provider: "@acme/maps".into(),
        resource: "controller".into(),
    };
    let good_hash = handle_kind_hash("@acme/maps", "controller");
    let bad_hash = handle_kind_hash("@acme/maps", "camera");

    let good = HandleRef {
        slot: 3,
        generation: 9,
        kind_hash: good_hash,
    };
    let lease = kind.read(&Value::Handle(good)).expect("matching handle");
    assert_eq!(
        lease,
        PropValue::Handle(HandleLease {
            lease_id: LeaseId(3),
            attachment: AttachmentId(0),
            kind_hash: good_hash,
            generation: 9,
        })
    );
    assert!(lease.kind_matches(&kind));
    assert_eq!(kind.check(&lease), Ok(()));
    assert_eq!(kind.write(&lease), Value::Handle(good));

    let wrong_kind = HandleRef {
        slot: 3,
        generation: 9,
        kind_hash: bad_hash,
    };
    assert!(matches!(
        kind.read(&Value::Handle(wrong_kind)),
        Err(Reason::WrongType {
            expected: "handle",
            found: "handle",
        })
    ));
    assert!(matches!(
        kind.read(&Value::Str("not-a-handle".into())),
        Err(Reason::WrongType {
            expected: "handle",
            found: "string",
        })
    ));
    let wrong_lease = PropValue::Handle(HandleLease {
        lease_id: LeaseId(1),
        attachment: AttachmentId(2),
        kind_hash: bad_hash,
        generation: 9,
    });
    assert!(!wrong_lease.kind_matches(&kind));
    assert!(matches!(
        kind.check(&wrong_lease),
        Err(Reason::WrongType {
            expected: "handle",
            found: "handle",
        })
    ));
}

#[test]
fn frame_when_evaluates_present_and_delimited_predicates() {
    let present = FrameWhen::Present(PropId(1));
    assert_eq!(present.prop(), PropId(1));
    assert!(!present.is_active(None));
    assert!(!present.is_active(Some(&PropValue::Bool(false))));
    assert!(present.is_active(Some(&PropValue::Bool(true))));
    assert!(!present.is_active(Some(&PropValue::Str("".into()))));
    assert!(!present.is_active(Some(&PropValue::Str("   \t\n ".into()))));
    assert!(present.is_active(Some(&PropValue::Str("Details".into()))));
    assert!(present.is_active(Some(&PropValue::Str("|||".into()))));
    assert!(!present.is_active(Some(&PropValue::Int(1))));

    let delimited = FrameWhen::Delimited {
        prop: PropId(2),
        delimiters: vec!["|".into(), ",".into()],
    };
    assert_eq!(delimited.prop(), PropId(2));
    assert!(!delimited.is_active(None));
    assert!(!delimited.is_active(Some(&PropValue::Bool(true))));
    for inactive in ["", "   ", "|||", " |  | ", " , , ", ",,"] {
        assert!(
            !delimited.is_active(Some(&PropValue::Str(inactive.into()))),
            "expected `{inactive}` to be inactive"
        );
    }
    for active in ["Cards", "One, Two", "|Valid|", "Cards|Settings", ",|,"] {
        assert!(
            delimited.is_active(Some(&PropValue::Str(active.into()))),
            "expected `{active}` to be active"
        );
    }

    // Custom delimiter priority and defensive handling of empty delimiter entries.
    let custom = FrameWhen::Delimited {
        prop: PropId(3),
        delimiters: vec!["".into(), ";".into(), "/".into()],
    };
    assert!(!custom.is_active(Some(&PropValue::Str(";;;".into()))));
    assert!(!custom.is_active(Some(&PropValue::Str(" / / ".into()))));
    assert!(custom.is_active(Some(&PropValue::Str("/;/".into()))));
    assert!(custom.is_active(Some(&PropValue::Str("Alpha / Beta".into()))));
    assert!(custom.is_active(Some(&PropValue::Str("Solo".into()))));

    // Empty delimiter list falls back to non-blank string.
    let no_delims = FrameWhen::Delimited {
        prop: PropId(4),
        delimiters: vec![],
    };
    assert!(!no_delims.is_active(Some(&PropValue::Str("   ".into()))));
    assert!(no_delims.is_active(Some(&PropValue::Str("|||".into()))));
}
