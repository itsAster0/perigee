use engine::wire::*;

/// A chip from a plugin the facade has never heard of.
const CHIP: Schema = Schema {
    kind: 4097,
    fields: &[(1, Kind::Str), (2, Kind::Bool), (3, Kind::Num), (9, Kind::Int)],
};
const FORMATS: [Format; 2] = [Format::Tagged, Format::Schema];

fn chip() -> Props {
    Props::from([
        (1, Value::Str("Filter 👋 వార్త".into())),
        (2, Value::Bool(true)),
        (3, Value::Num(1.5)),
        (9, Value::Int(-7)),
    ])
}

#[test]
fn unknown_component_crosses_the_same_envelope() {
    for format in FORMATS {
        let batch = Batch {
            base_rev: 1,
            rev: 2,
            snapshot: false,
            ops: vec![
                Op::Create { id: 5, kind: CHIP.kind },
                Op::Set { id: 5, format, payload: encode_props(format, &CHIP, &chip()) },
                Op::Insert { parent: 1, id: 5, index: 0 },
                Op::Bind { id: 5, binding: 3 },
                Op::Place { id: 5, x: -1, y: 2, w: 300, h: 40 },
                Op::Remove { id: 5 },
            ],
        };
        let back = decode_batch(&encode_batch(&batch)).unwrap();
        assert_eq!(back, batch);
        let Op::Set { payload, .. } = &back.ops[1] else { panic!() };
        assert_eq!(decode_props(format, &CHIP, payload).unwrap(), chip());
    }
}

#[test]
fn partial_updates_and_empty_props_roundtrip() {
    for format in FORMATS {
        for props in [Props::new(), Props::from([(9, Value::Int(4))])] {
            assert_eq!(decode_props(format, &CHIP, &encode_props(format, &CHIP, &props)).unwrap(), props);
        }
    }
}

#[test]
fn every_truncation_is_rejected() {
    for format in FORMATS {
        let payload = encode_props(format, &CHIP, &chip());
        for n in 0..payload.len() {
            assert!(decode_props(format, &CHIP, &payload[..n]).is_err(), "{format:?} cut at {n}");
        }
        let mut long = payload.clone();
        long.push(0);
        assert_eq!(decode_props(format, &CHIP, &long), Err(WireError::TrailingBytes));
        let bytes = encode_batch(&Batch {
            base_rev: 0,
            rev: 1,
            snapshot: true,
            ops: vec![Op::Set { id: 1, format, payload }, Op::Remove { id: 1 }],
        });
        for n in 0..bytes.len() {
            assert!(decode_batch(&bytes[..n]).is_err(), "batch cut at {n}");
        }
    }
}

#[test]
fn bad_values_are_rejected() {
    let tagged = |bytes: &[u8]| decode_props(Format::Tagged, &CHIP, bytes);
    assert_eq!(tagged(&[1, 0, 99, 0, 1, 1]), Err(WireError::UnknownProp(99)));
    assert_eq!(tagged(&[1, 0, 2, 0, 2, 1, 0, 0, 0]), Err(WireError::WrongType(2)));
    assert_eq!(tagged(&[1, 0, 2, 0, 9, 1]), Err(WireError::BadTag(9)));
    assert_eq!(tagged(&[1, 0, 2, 0, 1, 7]), Err(WireError::BadBool(7)));
    assert_eq!(tagged(&[2, 0, 2, 0, 1, 1, 2, 0, 1, 1]), Err(WireError::DuplicateProp(2)));
    assert_eq!(tagged(&[255, 255]), Err(WireError::TooLarge));
    let mut nan = vec![1, 0, 3, 0, 3];
    nan.extend(f32::NAN.to_bits().to_le_bytes());
    assert_eq!(tagged(&nan), Err(WireError::NotFinite));
    // A length of 4 GiB must fail before anything is allocated.
    assert_eq!(tagged(&[1, 0, 1, 0, 4, 255, 255, 255, 255]), Err(WireError::TooLarge));
    assert_eq!(tagged(&[1, 0, 1, 0, 4, 2, 0, 0, 0, 0xff, 0xfe]), Err(WireError::BadUtf8));
    // Schema format: a bit beyond the last field.
    assert_eq!(decode_props(Format::Schema, &CHIP, &[0b1_0000]), Err(WireError::UnknownProp(4)));
}

/// The schema format can't see this by itself, which is why both sides compare fingerprints first.
#[test]
fn schema_drift_is_visible_only_in_tagged_payloads() {
    const NEWER: Schema = Schema { kind: 4097, fields: &[(1, Kind::Str), (3, Kind::Num), (2, Kind::Bool), (9, Kind::Int)] };
    let props = Props::from([(9, Value::Int(1)), (2, Value::Bool(true))]);
    assert_eq!(decode_props(Format::Tagged, &NEWER, &encode_props(Format::Tagged, &CHIP, &props)).unwrap(), props);
    let confused = decode_props(Format::Schema, &NEWER, &encode_props(Format::Schema, &CHIP, &props));
    assert_ne!(confused, Ok(props));
}

#[test]
fn batch_headers_are_checked() {
    assert_eq!(decode_batch(&[9, 0]), Err(WireError::Protocol(9)));
    let mut bytes = encode_batch(&Batch { base_rev: 0, rev: 1, snapshot: false, ops: vec![] });
    let n = bytes.len();
    bytes[n - 4..].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(decode_batch(&bytes), Err(WireError::Truncated));
}
