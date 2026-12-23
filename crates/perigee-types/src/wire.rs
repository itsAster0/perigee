//! The messages between the engine and its host, and their bytes.
//!
//! The format is little-endian and never names a component's props, so a plugin adds its own
//! without changes here. Every length is checked against what is left before anything is
//! allocated. Decoding proves that a message is well formed. Only `ComponentSpec::check` proves
//! that its props are right.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use crate::env::{AppState, Contrast, ControlMetrics, Env, Metrics};
use crate::geometry::{Edges, PxRect};
use crate::ids::{
    AttachmentId, BindingGen, ComponentId, EnvRev, EventId, EventSet, LeaseId, MeasureRev,
    MountGen, NodeId, PropId, Rev, SurfaceId,
};
use crate::schema::{MAX_SCOPES, MAX_SPANS, MAX_TEXT, PropSet, TextRole};
use crate::text::{
    Finite, MetricSpan, MetricsKey, TextContent, TextDirection, TextMetrics, TextRequest,
    TextStyle, TextWidth,
};
use crate::value::{
    Color, ColorPart, ColorRole, HandleLease, Length, Palette, PropValue, Scope, Space, Span,
    Value, ValueBudget, ValueLimits,
};

/// Leads every message. Increase it with every change to the bytes. A renderer with another number is refused.
pub const PROTOCOL_VERSION: u16 = 5;

/// One encoded message.
pub const MAX_MESSAGE: usize = 8 * 1024 * 1024;

/// Maximum items in one batched text measurement message.
pub const MAX_TEXT_BATCH: usize = 4096;

/// The renderer connection that a message belongs to. Anything from a retired one is dropped.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Target {
    pub surface: SurfaceId,
    pub mount_gen: MountGen,
    pub attachment: AttachmentId,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Create {
        id: NodeId,
        kind: ComponentId,
    },
    Set {
        id: NodeId,
        props: PropSet,
    },
    Reset {
        id: NodeId,
        prop: PropId,
    },
    Insert {
        parent: NodeId,
        id: NodeId,
        index: u32,
    },
    /// The index counts after the node has left its old place.
    Move {
        parent: NodeId,
        id: NodeId,
        index: u32,
    },
    /// Takes the children along.
    Remove {
        id: NodeId,
    },
    /// Publishes which events have handlers, together with the generation they belong to.
    Bind {
        id: NodeId,
        binding_gen: BindingGen,
        events: EventSet,
    },
    Place {
        id: NodeId,
        rect: PxRect,
        /// How far the children of a scrolling node reach, with its padding. Never less than `rect`.
        content: Option<(i32, i32)>,
        /// Engine-issued measurement revision for island nodes (`None` for non-islands).
        measure_rev: Option<MeasureRev>,
    },
    /// Shifts `place.rect` by `(dx, dy)` on `parent`'s children `start .. start + count` without
    /// changing their sizes, scroll content extents, or island measurement revisions.
    ShiftChildren {
        parent: NodeId,
        start: u32,
        count: u32,
        dx: i32,
        dy: i32,
    },
    /// Sets a single string prop without encoding a `PropSet` map header.
    SetText {
        id: NodeId,
        prop: PropId,
        text: String,
    },
}

/// What a turn changed, for layout and the renderer alike.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Changes {
    pub ops: Vec<Op>,
    pub dirty: DirtySet,
}

/// Live nodes whose own size or place may have changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DirtySet {
    pub geometry: BTreeSet<NodeId>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Batch {
    pub target: Target,
    /// The revision this one builds on. The renderer asks for a snapshot if it has another.
    pub base_rev: Rev,
    pub rev: Rev,
    pub env_rev: EnvRev,
    pub ops: Vec<Op>,
}

/// Everything about one node, so a renderer can start from nothing.
#[derive(Clone, Debug, PartialEq)]
pub struct NodeRecord {
    pub id: NodeId,
    pub kind: ComponentId,
    /// Listed before its children. `None` for the root.
    pub parent: Option<NodeId>,
    pub props: PropSet,
    pub binding_gen: BindingGen,
    pub events: EventSet,
    pub rect: PxRect,
    /// As in `Op::Place`.
    pub content: Option<(i32, i32)>,
    /// As in `Op::Place`.
    pub measure_rev: Option<MeasureRev>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub target: Target,
    pub rev: Rev,
    pub env_rev: EnvRev,
    /// Parents before children, siblings in order.
    pub nodes: Vec<NodeRecord>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ToRenderer {
    Batch(Batch),
    Snapshot(Snapshot),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub target: Target,
    pub node: NodeId,
    pub binding_gen: BindingGen,
    /// What was on screen when it happened.
    pub observed_rev: Rev,
    pub name: EventId,
    /// Counts up within one attachment and binding.
    pub seq: u64,
    pub payload: PropSet,
}

/// The renderer published this revision. It says nothing about what the user has seen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ack {
    pub target: Target,
    pub rev: Rev,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlKind {
    /// Wants a full snapshot first.
    Attach,
    Detach,
    /// Lost its place, and stays paused until a snapshot arrives.
    Resync,
    /// The host saw a usable root on screen.
    ConfirmHealthy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Control {
    pub target: Target,
    pub kind: ControlKind,
    /// The newest revision that arrived, published or not. It tells a repeated request from one
    /// that follows a failed repair.
    pub seen: Rev,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EnvUpdate {
    pub target: Target,
    pub env_rev: EnvRev,
    pub env: Env,
}

/// Measured pixel size of an island node reported asynchronously by the renderer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IslandReport {
    pub target: Target,
    pub node: NodeId,
    pub env_rev: EnvRev,
    pub measure_rev: MeasureRev,
    pub seq: u64,
    pub width_px: i32,
    pub height_px: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ToEngine {
    Event(Event),
    Ack(Ack),
    Control(Control),
    Env(EnvUpdate),
    IslandReport(IslandReport),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WireError {
    Protocol { expected: u16, found: u16 },
    Truncated,
    TrailingBytes,
    TooLarge,
    NotUtf8,
    NotFinite,
    UnorderedKeys,
    EmptyRange,
    HandleNotAllowed,
    UnknownTag { what: &'static str, tag: u8 },
}

impl fmt::Display for WireError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Protocol { expected, found } => {
                write!(f, "version {found}, but this side speaks {expected}")
            }
            Self::Truncated => f.write_str("message ends too early"),
            Self::TrailingBytes => f.write_str("bytes after the end of the message"),
            Self::TooLarge => f.write_str("message over its limit"),
            Self::NotUtf8 => f.write_str("text is not UTF-8"),
            Self::NotFinite => f.write_str("number is not finite"),
            Self::UnorderedKeys => f.write_str("keys out of order"),
            Self::EmptyRange => f.write_str("a version range that nothing fits"),
            Self::HandleNotAllowed => f.write_str("handles cannot cross this wire boundary"),
            Self::UnknownTag { what, tag } => write!(f, "unknown {what} {tag}"),
        }
    }
}

impl std::error::Error for WireError {}

pub(crate) type Result<T> = std::result::Result<T, WireError>;

#[derive(Default)]
pub(crate) struct Writer(Vec<u8>);

pub(crate) struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    pub(crate) fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(count).ok_or(WireError::Truncated)?;
        self.0 = rest;
        Ok(head)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        let (head, rest) = self.0.split_first_chunk().ok_or(WireError::Truncated)?;
        self.0 = rest;
        Ok(*head)
    }

    /// A count of items that each take at least `smallest` bytes, so a lie can't reserve memory.
    pub(crate) fn count(&mut self, smallest: usize, limit: usize) -> Result<usize> {
        let count = u32::read(self)? as usize;
        if count > limit {
            return Err(WireError::TooLarge);
        }
        if count > self.0.len() / smallest {
            return Err(WireError::Truncated);
        }
        Ok(count)
    }
}

/// Symmetric by construction: each type writes and reads its fields in one place.
pub(crate) trait Wire: Sized {
    fn write(&self, out: &mut Writer);
    fn read(input: &mut Reader<'_>) -> Result<Self>;
}

macro_rules! wire_numbers {
    ($($type:ty)*) => {$(
        impl Wire for $type {
            fn write(&self, out: &mut Writer) {
                out.0.extend(self.to_le_bytes());
            }
            fn read(input: &mut Reader<'_>) -> Result<Self> {
                input.array().map(Self::from_le_bytes)
            }
        }
    )*};
}
wire_numbers!(u8 u16 u32 u64 i32);

macro_rules! wire_floats {
    ($($type:ty)*) => {$(
        impl Wire for $type {
            fn write(&self, out: &mut Writer) {
                out.0.extend(self.to_le_bytes());
            }
            fn read(input: &mut Reader<'_>) -> Result<Self> {
                let value = input.array().map(Self::from_le_bytes)?;
                if value.is_finite() { Ok(value) } else { Err(WireError::NotFinite) }
            }
        }
    )*};
}
wire_floats!(f32 f64);

macro_rules! wire_structs {
    ($($type:ident { $($field:ident),* })*) => {$(
        impl Wire for $type {
            fn write(&self, out: &mut Writer) {
                $(self.$field.write(out);)*
            }
            fn read(input: &mut Reader<'_>) -> Result<Self> {
                Ok(Self { $($field: Wire::read(input)?),* })
            }
        }
    )*};
}

macro_rules! wire_ids {
    ($($type:ident)*) => {$(
        impl Wire for $type {
            fn write(&self, out: &mut Writer) {
                self.0.write(out);
            }
            fn read(input: &mut Reader<'_>) -> Result<Self> {
                Wire::read(input).map(Self)
            }
        }
    )*};
}

/// Enums as one byte, then the fields of the variant.
macro_rules! wire_enums {
    ($($type:ident, $what:literal { $($tag:literal => $variant:ident $({ $($field:ident),* })? $(($($item:ident),*))?,)* })*) => {$(
        impl Wire for $type {
            fn write(&self, out: &mut Writer) {
                match self {
                    $(Self::$variant $({ $($field),* })? $(($($item),*))? => {
                        <u8 as Wire>::write(&$tag, out);
                        $($($field.write(out);)*)?
                        $($($item.write(out);)*)?
                    })*
                }
            }
            fn read(input: &mut Reader<'_>) -> Result<Self> {
                Ok(match u8::read(input)? {
                    $($tag => {
                        $($(let $field = Wire::read(input)?;)*)?
                        $($(let $item = Wire::read(input)?;)*)?
                        Self::$variant $({ $($field),* })? $(($($item),*))?
                    })*
                    tag => return Err(WireError::UnknownTag { what: $what, tag }),
                })
            }
        }
    )*};
}

pub(crate) use {wire_enums, wire_structs};

wire_ids! {
    NodeId SurfaceId MountGen AttachmentId BindingGen Rev EnvRev MeasureRev ComponentId PropId EventId EventSet LeaseId
}

wire_structs! {
    PxRect { x, y, w, h }
    Target { surface, mount_gen, attachment }
    HandleLease { lease_id, attachment, kind_hash, generation }
    Palette { light, dark, light_contrast, dark_contrast }
    Span { text, size, weight, italic, color }
    NodeRecord { id, kind, parent, props, binding_gen, events, rect, content, measure_rev }
    Batch { target, base_rev, rev, env_rev, ops }
    Snapshot { target, rev, env_rev, nodes }
    Ack { target, rev }
    Control { target, kind, seen }
    EnvUpdate { target, env_rev, env }
    IslandReport { target, node, env_rev, measure_rev, seq, width_px, height_px }
    ControlMetrics { inset, min_width, min_height }
    Metrics { generation, controls }
    Env {
        viewport_px, insets_px, density, font_scale, locale, rtl, contrast, reduced_motion,
        reduced_transparency, differentiate_without_color, font_rev, theme_rev, metrics,
        dark, app_version_name, app_version_build, app_state, is_24_hour
    }
    MetricSpan { text, size, weight, italic }
    TextStyle { role, control, size, weight, tracking, leading, direction, ellipsis, tabular_nums, emphasized }
    MetricsKey { density, font_scale, font_rev, generation, locale, rtl, selection }
    TextContent { spans, style, max_lines, key }
    TextRequest { content, width }
    TextMetrics { w_px, h_px, baselines, line_ends, lines, overflow }
}

wire_enums! {
    Contrast, "contrast" { 0 => Standard, 1 => Medium, 2 => High, }
    AppState, "app state" { 0 => Active, 1 => Background, }
    ColorRole, "color role" {
        1 => Surface,
        2 => Accent,
        3 => Critical,
        4 => Secondary,
        5 => Tertiary,
        6 => SurfaceLowest,
        7 => SurfaceLow,
        8 => SurfaceContainer,
        9 => SurfaceHigh,
        10 => SurfaceHighest,
        11 => Outline,
        12 => AccentContainer,
        13 => SecondaryContainer,
        14 => TertiaryContainer,
        15 => SurfaceVariant,
        16 => OutlineVariant,
    }
    ColorPart, "color part" { 1 => Fill, 2 => Ink, }
    Color, "color" { 1 => Role(role, part), 2 => Literal(palette), }
    Space, "space" { 1 => Xs, 2 => Sm, 3 => Md, 4 => Lg, 5 => Xl, }
    Length, "length" { 0 => Auto, 1 => Fixed(value), 2 => Percent(value), 3 => Space(space), }
    PropValue, "value" {
        1 => Bool(value),
        2 => Int(value),
        3 => Number(value),
        4 => Str(value),
        5 => Choice(value),
        6 => Color(value),
        7 => Length(value),
        8 => Spans(value),
        9 => Scopes(value),
        10 => Handle(value),
    }
    Op, "operation" {
        1 => Create { id, kind },
        2 => Set { id, props },
        3 => Reset { id, prop },
        4 => Insert { parent, id, index },
        5 => Move { parent, id, index },
        6 => Remove { id },
        7 => Bind { id, binding_gen, events },
        8 => Place { id, rect, content, measure_rev },
        9 => ShiftChildren { parent, start, count, dx, dy },
        10 => SetText { id, prop, text },
    }
    TextRole, "text role" { 1 => Body, 2 => Title, 3 => Label, 4 => Display, 5 => Headline, }
    TextDirection, "direction" { 0 => Content, 1 => Ltr, 2 => Rtl, }
    TextWidth, "width" { 0 => Definite(width), 1 => MinContent, 2 => MaxContent, }
    ControlKind, "control" { 1 => Attach, 2 => Detach, 3 => Resync, 4 => ConfirmHealthy, }
    ToRenderer, "message" { 1 => Batch(value), 2 => Snapshot(value), }
    ToEngine, "message" {
        1 => Event(value),
        2 => Ack(value),
        3 => Control(value),
        4 => Env(value),
        5 => IslandReport(value),
    }
}

impl Wire for Event {
    fn write(&self, out: &mut Writer) {
        self.target.write(out);
        self.node.write(out);
        self.binding_gen.write(out);
        self.observed_rev.write(out);
        self.name.write(out);
        self.seq.write(out);
        self.payload.write(out);
    }

    fn read(input: &mut Reader<'_>) -> Result<Self> {
        let target = Wire::read(input)?;
        let node = Wire::read(input)?;
        let binding_gen = Wire::read(input)?;
        let observed_rev = Wire::read(input)?;
        let name = Wire::read(input)?;
        let seq = Wire::read(input)?;
        let payload: PropSet = Wire::read(input)?;
        if payload
            .values()
            .any(|value| matches!(value, PropValue::Handle(_)))
        {
            return Err(WireError::HandleNotAllowed);
        }
        Ok(Self {
            target,
            node,
            binding_gen,
            observed_rev,
            name,
            seq,
            payload,
        })
    }
}

impl Wire for bool {
    fn write(&self, out: &mut Writer) {
        out.0.push(u8::from(*self));
    }
    fn read(input: &mut Reader<'_>) -> Result<Self> {
        match u8::read(input)? {
            0 => Ok(false),
            1 => Ok(true),
            tag => Err(WireError::UnknownTag {
                what: "boolean",
                tag,
            }),
        }
    }
}

impl Wire for String {
    fn write(&self, out: &mut Writer) {
        (self.len() as u32).write(out);
        out.0.extend(self.as_bytes());
    }
    fn read(input: &mut Reader<'_>) -> Result<Self> {
        let length = input.count(1, MAX_TEXT)?;
        let text = std::str::from_utf8(input.take(length)?).map_err(|_| WireError::NotUtf8)?;
        Ok(text.to_owned())
    }
}

impl<T: Wire> Wire for Option<T> {
    fn write(&self, out: &mut Writer) {
        self.is_some().write(out);
        if let Some(value) = self {
            value.write(out);
        }
    }
    fn read(input: &mut Reader<'_>) -> Result<Self> {
        bool::read(input)?.then(|| T::read(input)).transpose()
    }
}

impl<T: Wire> Wire for Edges<T> {
    fn write(&self, out: &mut Writer) {
        for edge in [&self.start, &self.top, &self.end, &self.bottom] {
            edge.write(out);
        }
    }
    fn read(input: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            start: T::read(input)?,
            top: T::read(input)?,
            end: T::read(input)?,
            bottom: T::read(input)?,
        })
    }
}

impl<A: Wire, B: Wire> Wire for (A, B) {
    fn write(&self, out: &mut Writer) {
        self.0.write(out);
        self.1.write(out);
    }
    fn read(input: &mut Reader<'_>) -> Result<Self> {
        Ok((A::read(input)?, B::read(input)?))
    }
}

impl<T: Wire> Wire for Arc<T> {
    fn write(&self, out: &mut Writer) {
        self.as_ref().write(out);
    }
    fn read(input: &mut Reader<'_>) -> Result<Self> {
        T::read(input).map(Self::new)
    }
}

impl Wire for Arc<str> {
    fn write(&self, out: &mut Writer) {
        out.bytes(self.as_bytes());
    }
    fn read(input: &mut Reader<'_>) -> Result<Self> {
        String::read(input).map(Self::from)
    }
}

impl Wire for Finite {
    fn write(&self, out: &mut Writer) {
        self.get().write(out);
    }
    fn read(input: &mut Reader<'_>) -> Result<Self> {
        f64::read(input).map(Self::new)
    }
}

impl Wire for Value {
    fn write(&self, out: &mut Writer) {
        let tag = |tag: u8, out: &mut Writer| tag.write(out);
        match self {
            Self::Null => tag(0, out),
            Self::Bool(value) => {
                tag(1, out);
                value.write(out);
            }
            Self::Number(value) => {
                tag(2, out);
                value.write(out);
            }
            Self::Str(value) => {
                tag(3, out);
                value.write(out);
            }
            Self::List(items) => {
                tag(4, out);
                (items.len() as u32).write(out);
                items.iter().for_each(|item| item.write(out));
            }
            Self::Record(fields) => {
                tag(5, out);
                fields.write(out);
            }
            Self::Handle(_) => {
                // Handles never cross host-data wire boundaries; tag 6 is rejected on decode.
                tag(6, out);
            }
            Self::Bytes(bytes) => {
                tag(7, out);
                let len = u32::try_from(bytes.len()).expect("value bytes exceed u32::MAX");
                len.write(out);
                out.0.extend_from_slice(bytes);
            }
        }
    }
    fn read(input: &mut Reader<'_>) -> Result<Self> {
        let mut budget = ValueLimits::WIRE.budget();
        read_value(input, 0, &mut budget)
    }
}

impl Value {
    /// Encodes plain host data, refusing any value containing an opaque handle.
    pub fn try_encode(&self) -> Result<Vec<u8>> {
        if self.contains_handle() {
            return Err(WireError::HandleNotAllowed);
        }
        Ok(self.encode())
    }

    pub fn decode_with(bytes: &[u8], limit: usize, limits: ValueLimits) -> Result<Self> {
        if bytes.len() > limit {
            return Err(WireError::TooLarge);
        }
        let mut input = Reader(bytes);
        let found = u16::read(&mut input)?;
        if found != PROTOCOL_VERSION {
            return Err(WireError::Protocol {
                expected: PROTOCOL_VERSION,
                found,
            });
        }
        let mut budget = limits.budget();
        let value = read_value(&mut input, 0, &mut budget)?;
        if input.0.is_empty() {
            Ok(value)
        } else {
            Err(WireError::TrailingBytes)
        }
    }
}

fn read_value_string<'a>(input: &mut Reader<'a>, budget: &mut ValueBudget) -> Result<&'a str> {
    let limit = MAX_TEXT.min(budget.remaining_bytes());
    let length = input.count(1, limit)?;
    budget
        .charge_bytes(length)
        .map_err(|_| WireError::TooLarge)?;
    let text = std::str::from_utf8(input.take(length)?).map_err(|_| WireError::NotUtf8)?;
    Ok(text)
}

fn read_value_bytes<'a>(input: &mut Reader<'a>, budget: &mut ValueBudget) -> Result<&'a [u8]> {
    let limit = MAX_MESSAGE.min(budget.remaining_bytes());
    let length = input.count(1, limit)?;
    budget
        .charge_bytes(length)
        .map_err(|_| WireError::TooLarge)?;
    input.take(length)
}

/// A validated, immutable host update. Validation precedes mailbox replacement.
#[derive(Debug)]
pub struct WireInput(Vec<u8>);
impl WireInput {
    pub fn new(bytes: Vec<u8>) -> Result<Self> {
        if bytes.len() > MAX_MESSAGE {
            return Err(WireError::TooLarge);
        }
        let mut reader = Reader(&bytes);
        let found = u16::read(&mut reader)?;
        if found != PROTOCOL_VERSION {
            return Err(WireError::Protocol {
                expected: PROTOCOL_VERSION,
                found,
            });
        }
        visit(
            &mut reader,
            0,
            &mut ValueLimits::WIRE.budget(),
            &mut Validate,
        )?;
        if !reader.0.is_empty() {
            return Err(WireError::TrailingBytes);
        }
        Ok(Self(bytes))
    }
    pub fn capacity(&self) -> usize {
        self.0.capacity()
    }
    pub fn decode(&self) -> Result<Value> {
        Value::decode(&self.0)
    }
    pub fn visit<'a, V: ValueVisitor<'a>>(
        &'a self,
        v: &mut V,
    ) -> std::result::Result<V::Item, V::Error> {
        visit(
            &mut Reader(&self.0[2..]),
            0,
            &mut ValueLimits::WIRE.budget(),
            v,
        )
    }
}

pub enum Scalar<'a> {
    Null,
    Bool(bool),
    Number(f64),
    Str(&'a str),
    Bytes(&'a [u8]),
}
pub trait ValueVisitor<'a> {
    type Item;
    type Error: From<WireError>;
    fn scalar(&mut self, s: Scalar<'a>) -> std::result::Result<Self::Item, Self::Error>;
    fn start(&mut self, record: bool, count: usize)
    -> std::result::Result<Self::Item, Self::Error>;
    fn put(
        &mut self,
        target: &mut Self::Item,
        key: Option<&'a str>,
        index: usize,
        item: Self::Item,
    ) -> std::result::Result<(), Self::Error>;
    fn finish(&mut self, _target: &Self::Item) {}
}
struct Validate;
impl ValueVisitor<'_> for Validate {
    type Item = ();
    type Error = WireError;
    fn scalar(&mut self, _: Scalar<'_>) -> Result<()> {
        Ok(())
    }
    fn start(&mut self, _: bool, _: usize) -> Result<()> {
        Ok(())
    }
    fn put(&mut self, _: &mut (), _: Option<&str>, _: usize, _: ()) -> Result<()> {
        Ok(())
    }
}
struct Owned;
impl ValueVisitor<'_> for Owned {
    type Item = Value;
    type Error = WireError;
    fn scalar(&mut self, s: Scalar<'_>) -> Result<Value> {
        Ok(match s {
            Scalar::Null => Value::Null,
            Scalar::Bool(x) => Value::Bool(x),
            Scalar::Number(x) => Value::Number(x),
            Scalar::Str(x) => Value::Str(x.to_owned()),
            Scalar::Bytes(x) => Value::Bytes(x.to_vec()),
        })
    }
    fn start(&mut self, record: bool, count: usize) -> Result<Value> {
        Ok(if record {
            Value::Record(BTreeMap::new())
        } else {
            Value::List(Vec::with_capacity(count.min(64)))
        })
    }
    fn put(&mut self, target: &mut Value, key: Option<&str>, _: usize, item: Value) -> Result<()> {
        match (target, key) {
            (Value::List(v), None) => v.push(item),
            (Value::Record(m), Some(k)) => {
                m.insert(k.to_owned(), item);
            }
            _ => unreachable!(),
        }
        Ok(())
    }
}
fn read_value(input: &mut Reader<'_>, depth: usize, budget: &mut ValueBudget) -> Result<Value> {
    visit(input, depth, budget, &mut Owned)
}
fn visit<'a, V: ValueVisitor<'a>>(
    input: &mut Reader<'a>,
    depth: usize,
    budget: &mut ValueBudget,
    v: &mut V,
) -> std::result::Result<V::Item, V::Error> {
    budget.charge_entry().map_err(|_| WireError::TooLarge)?;
    let scalar = match u8::read(input)? {
        0 => Scalar::Null,
        1 => Scalar::Bool(bool::read(input)?),
        2 => Scalar::Number(f64::read(input)?),
        3 => Scalar::Str(read_value_string(input, budget)?),
        tag @ (4 | 5) => {
            budget.check_depth(depth).map_err(|_| WireError::TooLarge)?;
            let record = tag == 5;
            let count = input.count(if record { 5 } else { 1 }, budget.remaining_entries())?;
            let mut target = v.start(record, count)?;
            let mut last = None;
            for index in 0..count {
                if record {
                    let key = read_value_string(input, budget)?;
                    if last.is_some_and(|prev| prev >= key) {
                        return Err(WireError::UnorderedKeys.into());
                    }
                    last = Some(key);
                }
                let item = visit(input, depth + 1, budget, v)?;
                v.put(&mut target, last, index, item)?;
            }
            v.finish(&target);
            return Ok(target);
        }
        6 => return Err(WireError::HandleNotAllowed.into()),
        7 => Scalar::Bytes(read_value_bytes(input, budget)?),
        tag => return Err(WireError::UnknownTag { what: "data", tag }.into()),
    };
    v.scalar(scalar)
}
/// How many entries a collection may have, and the fewest bytes one entry takes.
pub(crate) trait Listed {
    const LIMIT: usize;
    const SMALLEST: usize;
    fn reserve_for_write(_items: &[Self], _out: &mut Writer)
    where
        Self: Sized,
    {
    }
}

impl Listed for Op {
    fn reserve_for_write(items: &[Self], out: &mut Writer) {
        if items.len() < 16 {
            return;
        }
        // Text edits have a variable payload and a fixed tag, node, prop and length.
        let mut bytes = 0usize;
        for item in items {
            let size = match item {
                Op::SetText { text, .. } => 15usize.saturating_add(text.len()),
                Op::Place { .. } => 40,
                _ => 24,
            };
            bytes = bytes.saturating_add(size);
        }
        out.0.reserve_exact(bytes.min(MAX_MESSAGE));
    }
    const LIMIT: usize = MAX_MESSAGE;
    const SMALLEST: usize = 9;
}

impl Listed for NodeRecord {
    const LIMIT: usize = MAX_MESSAGE;
    const SMALLEST: usize = 41;
}

impl Listed for Span {
    const LIMIT: usize = MAX_SPANS;
    const SMALLEST: usize = 8;
}

impl Listed for Scope {
    const LIMIT: usize = MAX_SCOPES;
    const SMALLEST: usize = 4;
}

impl Listed for MetricSpan {
    const LIMIT: usize = MAX_SPANS;
    const SMALLEST: usize = 7;
}

/// Text has at most one line for each byte.
impl Listed for f32 {
    const LIMIT: usize = MAX_TEXT;
    const SMALLEST: usize = 4;
}

impl Listed for u32 {
    const LIMIT: usize = MAX_TEXT;
    const SMALLEST: usize = 4;
}

impl Listed for TextRequest {
    const LIMIT: usize = MAX_TEXT_BATCH;
    const SMALLEST: usize = 53;
}

impl Listed for TextMetrics {
    const LIMIT: usize = MAX_TEXT_BATCH;
    const SMALLEST: usize = 21;
}

impl<T: Wire + Listed> Wire for Vec<T> {
    fn write(&self, out: &mut Writer) {
        (self.len() as u32).write(out);
        T::reserve_for_write(self, out);
        for item in self {
            item.write(out);
        }
    }
    fn read(input: &mut Reader<'_>) -> Result<Self> {
        let count = input.count(T::SMALLEST, T::LIMIT)?;
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            out.push(T::read(input)?);
        }
        Ok(out)
    }
}

/// Keys must ascend, so each map has exactly one encoding and no duplicates.
impl<K: Wire + Ord, V: Wire> Wire for BTreeMap<K, V> {
    fn write(&self, out: &mut Writer) {
        (self.len() as u32).write(out);
        for (key, value) in self {
            key.write(out);
            value.write(out);
        }
    }
    fn read(input: &mut Reader<'_>) -> Result<Self> {
        let count = input.count(2, 1024)?;
        read_map(input, count, V::read)
    }
}

fn read_map<K: Wire + Ord, V>(
    input: &mut Reader<'_>,
    count: usize,
    read: impl Fn(&mut Reader<'_>) -> Result<V>,
) -> Result<BTreeMap<K, V>> {
    let mut map = BTreeMap::new();
    for _ in 0..count {
        let key = K::read(input)?;
        if map.last_key_value().is_some_and(|(last, _)| *last >= key) {
            return Err(WireError::UnorderedKeys);
        }
        map.insert(key, read(input)?);
    }
    Ok(map)
}

impl Writer {
    pub(crate) fn with_capacity(capacity: usize) -> Self {
        Self(Vec::with_capacity(capacity))
    }

    pub(crate) fn bytes(&mut self, bytes: &[u8]) {
        (bytes.len() as u32).write(self);
        self.0.extend_from_slice(bytes);
    }
}

/// The format's version goes first, so a reader knows at once whether to go on.
pub(crate) fn encode<T: Wire>(version: u16, message: &T) -> Vec<u8> {
    let mut out = Writer::with_capacity(256);
    version.write(&mut out);
    message.write(&mut out);
    out.0
}

pub(crate) fn decode<T: Wire>(version: u16, limit: usize, bytes: &[u8]) -> Result<T> {
    if bytes.len() > limit {
        return Err(WireError::TooLarge);
    }
    let mut input = Reader(bytes);
    let found = u16::read(&mut input)?;
    if found != version {
        return Err(WireError::Protocol {
            expected: version,
            found,
        });
    }
    let message = T::read(&mut input)?;
    if input.0.is_empty() {
        Ok(message)
    } else {
        Err(WireError::TrailingBytes)
    }
}

macro_rules! messages {
    ($($type:ident)*) => {$(
        impl $type {
            pub fn encode(&self) -> Vec<u8> {
                encode(PROTOCOL_VERSION, self)
            }

            pub fn decode(bytes: &[u8]) -> Result<Self> {
                decode(PROTOCOL_VERSION, MAX_MESSAGE, bytes)
            }
        }
    )*};
}
messages!(ToRenderer ToEngine Env Value TextRequest TextMetrics);

/// Streaming encoder for [`ToRenderer::Snapshot`] that borrows each node's [`PropSet`]
/// directly without cloning into intermediate [`NodeRecord`] structs.
pub struct SnapshotEncoder {
    out: Writer,
    count_offset: usize,
    count: u32,
}

/// Both representations iterate in ascending property ID order.
pub enum SnapshotProps<'a> {
    Map(&'a PropSet),
    Stored(&'a crate::schema::StoredProps),
}
impl<'a> From<&'a PropSet> for SnapshotProps<'a> {
    fn from(props: &'a PropSet) -> Self {
        Self::Map(props)
    }
}
impl<'a> From<&'a crate::schema::StoredProps> for SnapshotProps<'a> {
    fn from(props: &'a crate::schema::StoredProps) -> Self {
        Self::Stored(props)
    }
}

impl SnapshotEncoder {
    pub fn begin(target: Target, rev: Rev, env_rev: EnvRev, expected_nodes: usize) -> Self {
        let mut out = Writer::with_capacity(expected_nodes.saturating_mul(96).saturating_add(64));
        PROTOCOL_VERSION.write(&mut out);
        2u8.write(&mut out);
        target.write(&mut out);
        rev.write(&mut out);
        env_rev.write(&mut out);
        let count_offset = out.0.len();
        0u32.write(&mut out);
        Self {
            out,
            count_offset,
            count: 0,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn push_node<'a>(
        &mut self,
        id: NodeId,
        kind: ComponentId,
        parent: Option<NodeId>,
        props: impl Into<SnapshotProps<'a>>,
        binding_gen: BindingGen,
        events: EventSet,
        rect: PxRect,
        content: Option<(i32, i32)>,
        measure_rev: Option<MeasureRev>,
    ) {
        id.write(&mut self.out);
        kind.write(&mut self.out);
        parent.write(&mut self.out);
        match props.into() {
            SnapshotProps::Map(map) => map.write(&mut self.out),
            SnapshotProps::Stored(props) => {
                (props.len() as u32).write(&mut self.out);
                for (id, value) in props.iter() {
                    id.write(&mut self.out);
                    value.write(&mut self.out);
                }
            }
        }
        binding_gen.write(&mut self.out);
        events.write(&mut self.out);
        rect.write(&mut self.out);
        content.write(&mut self.out);
        measure_rev.write(&mut self.out);
        self.count += 1;
    }

    pub fn finish(mut self) -> Vec<u8> {
        let bytes = self.count.to_le_bytes();
        self.out.0[self.count_offset..self.count_offset + 4].copy_from_slice(&bytes);
        self.out.0
    }
}

impl TextRequest {
    pub fn encode_batch(requests: &[Self]) -> Vec<u8> {
        let mut out = Writer::with_capacity(requests.len().saturating_mul(96).saturating_add(16));
        PROTOCOL_VERSION.write(&mut out);
        (requests.len() as u32).write(&mut out);
        for request in requests {
            request.write(&mut out);
        }
        out.0
    }

    pub fn decode_batch(bytes: &[u8]) -> Result<Vec<Self>> {
        decode(PROTOCOL_VERSION, MAX_MESSAGE, bytes)
    }
}

impl TextMetrics {
    pub fn encode_batch(metrics: &[Self]) -> Vec<u8> {
        let mut out = Writer::with_capacity(metrics.len().saturating_mul(32).saturating_add(16));
        PROTOCOL_VERSION.write(&mut out);
        (metrics.len() as u32).write(&mut out);
        for item in metrics {
            item.write(&mut out);
        }
        out.0
    }

    pub fn decode_batch(bytes: &[u8]) -> Result<Vec<Self>> {
        decode(PROTOCOL_VERSION, MAX_MESSAGE, bytes)
    }
}

#[cfg(test)]
mod batch_storage {
    use super::*;
    #[test]
    fn text_batch_avoids_geometric_buffer_slack() {
        let ops: Vec<_> = (0..200)
            .map(|_| Op::SetText {
                id: NodeId(1),
                prop: PropId(1),
                text: "x".repeat(170),
            })
            .collect();
        let mut out = Writer::with_capacity(256);
        ops.write(&mut out);
        assert_eq!(Vec::<Op>::read(&mut Reader(&out.0)).unwrap(), ops);
        assert!(out.0.capacity() <= out.0.len() + 256);
    }
}
