//! One envelope, two candidate property payloads. The envelope never names a component.
use std::collections::BTreeMap;

pub const PROTOCOL: u16 = 1;
pub const MAX_PROPS: usize = 64;
pub const MAX_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Bool(bool),
    Int(i32),
    Num(f32),
    Str(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Bool,
    Int,
    Num,
    Str,
}

impl Value {
    pub fn kind(&self) -> Kind {
        match self {
            Value::Bool(_) => Kind::Bool,
            Value::Int(_) => Kind::Int,
            Value::Num(_) => Kind::Num,
            Value::Str(_) => Kind::Str,
        }
    }
}

pub type Props = BTreeMap<u16, Value>;

/// A component as its plugin describes it. Field order is the wire order for `Format::Schema`.
#[derive(Clone, Debug)]
pub struct Schema {
    pub kind: u16,
    pub fields: &'static [(u16, Kind)],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// Count, then id, tag and value for each property.
    Tagged = 0,
    /// A presence bitmap, then the values in schema order. Unreadable without the schema.
    Schema = 1,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WireError {
    Truncated,
    TrailingBytes,
    TooLarge,
    BadUtf8,
    BadTag(u8),
    BadBool(u8),
    NotFinite,
    UnknownProp(u16),
    WrongType(u16),
    DuplicateProp(u16),
    UnknownFormat(u8),
    UnknownOp(u8),
    Protocol(u16),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Create { id: u64, kind: u16 },
    Set { id: u64, format: Format, payload: Vec<u8> },
    Insert { parent: u64, id: u64, index: u32 },
    Remove { id: u64 },
    Bind { id: u64, binding: u32 },
    Place { id: u64, x: i32, y: i32, w: i32, h: i32 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Batch {
    pub base_rev: u64,
    pub rev: u64,
    pub snapshot: bool,
    pub ops: Vec<Op>,
}

#[derive(Default)]
pub struct Writer(pub Vec<u8>);
impl Writer {
    pub fn u8(&mut self, v: u8) {
        self.0.push(v)
    }
    pub fn u16(&mut self, v: u16) {
        self.0.extend(v.to_le_bytes())
    }
    pub fn u32(&mut self, v: u32) {
        self.0.extend(v.to_le_bytes())
    }
    pub fn u64(&mut self, v: u64) {
        self.0.extend(v.to_le_bytes())
    }
    pub fn bytes(&mut self, v: &[u8]) {
        self.u32(v.len() as u32);
        self.0.extend(v)
    }
    fn value(&mut self, v: &Value) {
        match v {
            Value::Bool(b) => self.u8(*b as u8),
            Value::Int(i) => self.u32(*i as u32),
            Value::Num(n) => self.u32(n.to_bits()),
            Value::Str(s) => self.bytes(s.as_bytes()),
        }
    }
}

pub struct Reader<'a>(pub &'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], WireError> {
        // Checked before any allocation, so a huge length can't reserve memory.
        if n > self.0.len() {
            return Err(WireError::Truncated);
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N], WireError> {
        self.take(N)?.try_into().map_err(|_| WireError::Truncated)
    }
    pub fn u8(&mut self) -> Result<u8, WireError> {
        Ok(self.array::<1>()?[0])
    }
    pub fn u16(&mut self) -> Result<u16, WireError> {
        self.array().map(u16::from_le_bytes)
    }
    pub fn u32(&mut self) -> Result<u32, WireError> {
        self.array().map(u32::from_le_bytes)
    }
    pub fn u64(&mut self) -> Result<u64, WireError> {
        self.array().map(u64::from_le_bytes)
    }
    pub fn bytes(&mut self) -> Result<&'a [u8], WireError> {
        let n = self.u32()? as usize;
        if n > MAX_BYTES {
            return Err(WireError::TooLarge);
        }
        self.take(n)
    }
    fn value(&mut self, kind: Kind) -> Result<Value, WireError> {
        Ok(match kind {
            Kind::Bool => match self.u8()? {
                0 => Value::Bool(false),
                1 => Value::Bool(true),
                other => return Err(WireError::BadBool(other)),
            },
            Kind::Int => Value::Int(self.u32()? as i32),
            Kind::Num => {
                let n = f32::from_bits(self.u32()?);
                if !n.is_finite() {
                    return Err(WireError::NotFinite);
                }
                Value::Num(n)
            }
            Kind::Str => {
                Value::Str(std::str::from_utf8(self.bytes()?).map_err(|_| WireError::BadUtf8)?.to_owned())
            }
        })
    }
    pub fn finish(self) -> Result<(), WireError> {
        if self.0.is_empty() { Ok(()) } else { Err(WireError::TrailingBytes) }
    }
}

fn tag(kind: Kind) -> u8 {
    match kind {
        Kind::Bool => 1,
        Kind::Int => 2,
        Kind::Num => 3,
        Kind::Str => 4,
    }
}

pub fn encode_props(format: Format, schema: &Schema, props: &Props) -> Vec<u8> {
    let mut w = Writer::default();
    match format {
        Format::Tagged => {
            w.u16(props.len() as u16);
            for (id, value) in props {
                w.u16(*id);
                w.u8(tag(value.kind()));
                w.value(value);
            }
        }
        Format::Schema => {
            let mut bits = vec![0u8; schema.fields.len().div_ceil(8)];
            for (i, (id, _)) in schema.fields.iter().enumerate() {
                if props.contains_key(id) {
                    bits[i / 8] |= 1 << (i % 8);
                }
            }
            w.0.extend(bits);
            for (id, _) in schema.fields {
                if let Some(v) = props.get(id) {
                    w.value(v);
                }
            }
        }
    }
    w.0
}

pub fn decode_props(format: Format, schema: &Schema, payload: &[u8]) -> Result<Props, WireError> {
    if payload.len() > MAX_BYTES {
        return Err(WireError::TooLarge);
    }
    let mut r = Reader(payload);
    let mut props = Props::new();
    match format {
        Format::Tagged => {
            let count = r.u16()? as usize;
            if count > MAX_PROPS {
                return Err(WireError::TooLarge);
            }
            for _ in 0..count {
                let (id, t) = (r.u16()?, r.u8()?);
                let kind = [Kind::Bool, Kind::Int, Kind::Num, Kind::Str]
                    .into_iter()
                    .find(|k| tag(*k) == t)
                    .ok_or(WireError::BadTag(t))?;
                let expected = schema.fields.iter().find(|f| f.0 == id).ok_or(WireError::UnknownProp(id))?.1;
                if expected != kind {
                    return Err(WireError::WrongType(id));
                }
                let value = r.value(kind)?;
                if props.insert(id, value).is_some() {
                    return Err(WireError::DuplicateProp(id));
                }
            }
        }
        Format::Schema => {
            let bits = r.take(schema.fields.len().div_ceil(8))?.to_vec();
            for (i, set) in bits.iter().flat_map(|b| (0..8).map(move |n| b >> n & 1 == 1)).enumerate() {
                if set {
                    let (id, kind) = *schema.fields.get(i).ok_or(WireError::UnknownProp(i as u16))?;
                    props.insert(id, r.value(kind)?);
                }
            }
        }
    }
    r.finish()?;
    Ok(props)
}

pub fn encode_batch(batch: &Batch) -> Vec<u8> {
    let mut w = Writer::default();
    w.u16(PROTOCOL);
    w.u64(batch.base_rev);
    w.u64(batch.rev);
    w.u8(batch.snapshot as u8);
    w.u32(batch.ops.len() as u32);
    for op in &batch.ops {
        match op {
            Op::Create { id, kind } => {
                w.u8(1);
                w.u64(*id);
                w.u16(*kind);
            }
            Op::Set { id, format, payload } => {
                w.u8(2);
                w.u64(*id);
                w.u8(*format as u8);
                w.bytes(payload);
            }
            Op::Insert { parent, id, index } => {
                w.u8(3);
                w.u64(*parent);
                w.u64(*id);
                w.u32(*index);
            }
            Op::Remove { id } => {
                w.u8(4);
                w.u64(*id);
            }
            Op::Bind { id, binding } => {
                w.u8(5);
                w.u64(*id);
                w.u32(*binding);
            }
            Op::Place { id, x, y, w: width, h } => {
                w.u8(6);
                w.u64(*id);
                for v in [x, y, width, h] {
                    w.u32(*v as u32);
                }
            }
        }
    }
    w.0
}

pub fn decode_batch(bytes: &[u8]) -> Result<Batch, WireError> {
    let mut r = Reader(bytes);
    let protocol = r.u16()?;
    if protocol != PROTOCOL {
        return Err(WireError::Protocol(protocol));
    }
    let (base_rev, rev) = (r.u64()?, r.u64()?);
    let snapshot = r.u8()? == 1;
    let count = r.u32()? as usize;
    // The smallest op is nine bytes, so the claim must fit what is left.
    if count > r.0.len() / 9 {
        return Err(WireError::Truncated);
    }
    let mut ops = Vec::with_capacity(count);
    for _ in 0..count {
        ops.push(match r.u8()? {
            1 => Op::Create { id: r.u64()?, kind: r.u16()? },
            2 => Op::Set {
                id: r.u64()?,
                format: match r.u8()? {
                    0 => Format::Tagged,
                    1 => Format::Schema,
                    other => return Err(WireError::UnknownFormat(other)),
                },
                payload: r.bytes()?.to_vec(),
            },
            3 => Op::Insert { parent: r.u64()?, id: r.u64()?, index: r.u32()? },
            4 => Op::Remove { id: r.u64()? },
            5 => Op::Bind { id: r.u64()?, binding: r.u32()? },
            6 => Op::Place {
                id: r.u64()?,
                x: r.u32()? as i32,
                y: r.u32()? as i32,
                w: r.u32()? as i32,
                h: r.u32()? as i32,
            },
            other => return Err(WireError::UnknownOp(other)),
        });
    }
    r.finish()?;
    Ok(Batch { base_rev, rev, snapshot, ops })
}

// The two built-in components of this spike.
pub const VIEW: Schema = Schema { kind: 1, fields: &[(1, Kind::Num), (2, Kind::Num), (3, Kind::Bool)] };
pub const TEXT: Schema = Schema { kind: 2, fields: &[(1, Kind::Str), (2, Kind::Int)] };
pub const BUTTON: Schema = Schema { kind: 3, fields: &[(1, Kind::Str), (2, Kind::Int)] };
pub mod prop {
    pub const PADDING: u16 = 1;
    pub const GAP: u16 = 2;
    pub const ROW: u16 = 3;
    pub const TEXT: u16 = 1;
    pub const ROLE: u16 = 2;
}
