//! What a component accepts, and the checks that every prop passes before it is stored.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;

use crate::ids::{AttachmentId, ComponentId, EventId, LeaseId, PropId};
use crate::shared::{self, Group};
use crate::value::{
    Color, ColorPart, ColorRole, HandleLease, HandleRef, Length, Palette, PropValue, Scope, Space,
    Span, Value, handle_kind_hash,
};
pub use crate::version::{Version, VersionRange};

/// Borrowed in generated code, owned when a tool reads a descriptor.
pub type Name = Cow<'static, str>;

pub type PropSet = BTreeMap<PropId, PropValue>;

/// Persistent properties on a node. Keep IDs sorted for deterministic snapshots.
/// Most nodes have only a few entries, so start with a single slot.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StoredProps(Vec<(PropId, PropValue)>);

impl StoredProps {
    fn position(&self, id: &PropId) -> Result<usize, usize> {
        self.0.binary_search_by_key(id, |(key, _)| *key)
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn iter(&self) -> impl ExactSizeIterator<Item = (&PropId, &PropValue)> {
        self.0.iter().map(|(k, v)| (k, v))
    }
    pub fn get(&self, id: &PropId) -> Option<&PropValue> {
        self.position(id).ok().map(|i| &self.0[i].1)
    }
    pub fn get_mut(&mut self, id: &PropId) -> Option<&mut PropValue> {
        self.position(id).ok().map(|i| &mut self.0[i].1)
    }
    pub fn contains_key(&self, id: &PropId) -> bool {
        self.position(id).is_ok()
    }
    pub fn insert(&mut self, id: PropId, value: PropValue) -> Option<PropValue> {
        match self.position(&id) {
            Ok(i) => Some(std::mem::replace(&mut self.0[i].1, value)),
            Err(i) => {
                if self.len() < 2 {
                    self.0.reserve_exact(1);
                }
                self.0.insert(i, (id, value));
                None
            }
        }
    }
    pub fn remove(&mut self, id: &PropId) -> Option<PropValue> {
        let i = self.position(id).ok()?;
        let old = self.0.remove(i).1;
        if self.len() <= self.0.capacity() / 4 {
            self.0.shrink_to_fit();
        }
        Some(old)
    }
    pub fn to_map(&self) -> PropSet {
        self.0.iter().cloned().collect()
    }
}

/// Bytes in one string, whether a prop or a span.
pub const MAX_TEXT: usize = 64 * 1024;
pub const MAX_SPANS: usize = 256;
pub const MAX_SCOPES: usize = 16;
/// Largest logical length accepted on a prop.
pub const MAX_LENGTH: f64 = 1_000_000.0;
/// Largest percentage accepted on a length prop.
pub const MAX_PERCENT: f64 = 10_000.0;

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Bool,
    Int {
        min: i32,
        max: i32,
    },
    Number {
        min: f64,
        max: f64,
    },
    Str,
    /// A string or a list of styled spans.
    Text,
    Choice(Vec<Name>),
    Color,
    Length {
        auto: bool,
        percent: bool,
        /// Offsets may be negative. Sizes and gaps may not.
        signed: bool,
    },
    /// Overrides from every `Theme` around the node.
    Scopes,
    /// Opaque controller handle issued by `provider` for `resource`.
    Handle {
        provider: Name,
        resource: Name,
    },
}

/// What has to run again after a change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Effect {
    /// Anything that may move or resize something. Also the answer when nobody said.
    #[default]
    Geometry,
    Paint,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PropSpec {
    pub id: PropId,
    pub name: Name,
    pub kind: Kind,
    /// Without one, a reset returns the prop to the platform's own choice.
    pub default: Option<PropValue>,
    pub required: bool,
    pub effect: Effect,
}

impl PropSpec {
    pub fn new(id: u16, name: impl Into<Name>, kind: Kind) -> Self {
        Self {
            id: PropId(id),
            name: name.into(),
            kind,
            default: None,
            required: false,
            effect: Effect::default(),
        }
    }

    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }

    pub fn paint(mut self) -> Self {
        self.effect = Effect::Paint;
        self
    }

    pub fn default(mut self, value: PropValue) -> Self {
        self.default = Some(value);
        self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct EventSpec {
    pub id: EventId,
    pub name: Name,
    pub payload: Vec<PropSpec>,
    /// It only makes sense for the layout it happened on, like a point that was touched.
    pub positional: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChildRule {
    None,
    One,
    Many,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TextRole {
    Body = 1,
    Title = 2,
    /// The platform's own label style inside controls.
    Label = 3,
    Display = 4,
    Headline = 5,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoleSource {
    Fixed(TextRole),
    /// A choice prop whose names are text roles.
    Prop(PropId),
}

/// Space that a native control adds around its label. The host measures it.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    /// The name in `Metrics`. The current variant is appended, as in `button.filled`.
    pub metric: Name,
    pub by: Option<PropId>,
    /// An optional choice that narrows the metric further, as in `button.filled.large`. A host
    /// that lacks the narrower metric falls back to the one without it.
    pub refine: Option<PropId>,
    /// An optional string or bool prop. When it is set (non-blank or `true`), a host metric named
    /// after it, as in `button.filled.icon`, wins over the one without it.
    pub with: Option<PropId>,
}

/// Predicate deciding when a container's native chrome inset applies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FrameWhen {
    /// Active when a boolean prop is `true`, or when a string prop is non-blank.
    Present(PropId),
    /// Active when a string prop has at least one non-blank item when split by the first
    /// matching delimiter in `delimiters` (in priority order), or as a single item if none appear.
    Delimited { prop: PropId, delimiters: Vec<Name> },
}

impl FrameWhen {
    /// The geometry prop evaluated by this predicate.
    pub fn prop(&self) -> PropId {
        match self {
            Self::Present(id) | Self::Delimited { prop: id, .. } => *id,
        }
    }

    /// Evaluates whether the container chrome inset is active for the prop's effective value.
    pub fn is_active(&self, value: Option<&PropValue>) -> bool {
        match (self, value) {
            (Self::Present(_), Some(PropValue::Bool(flag))) => *flag,
            (Self::Present(_), Some(PropValue::Str(text))) => !text.trim().is_empty(),
            (Self::Delimited { delimiters, .. }, Some(PropValue::Str(text))) => {
                match delimiters
                    .iter()
                    .find(|d| !d.is_empty() && text.contains(d.as_ref()))
                {
                    Some(delimiter) => text
                        .split(delimiter.as_ref())
                        .any(|part| !part.trim().is_empty()),
                    None => !text.trim().is_empty(),
                }
            }
            _ => false,
        }
    }
}

/// Native chrome space that a container reserves around its children. The host measures it.
#[derive(Clone, Debug, PartialEq)]
pub struct ContainerFrame {
    /// Base metric name in `Metrics`, such as `screen.bar` or `tabs.bar`.
    pub metric: Name,
    /// Optional predicate on a geometry prop enabling the chrome.
    /// When `None`, the inset always applies.
    pub when: Option<FrameWhen>,
    /// Optional geometry bool or choice prop selecting a variant suffix:
    /// choice props use `<metric>.<choice>`, bool props use `<metric>.<prop_name>` when `true`
    /// and `<metric>` when `false`.
    pub by: Option<PropId>,
    /// Optional geometry bool prop opting the surface root into full-viewport edge-to-edge layout
    /// (bypassing automatic `env.insets_px` subtraction so the screen manages insets via `ui.insets()`).
    pub edge_to_edge: Option<PropId>,
    /// Optional geometry bool prop that hides the chrome inset when `false` while keeping content mounted.
    pub visible: Option<PropId>,
    /// Optional geometry choice prop narrowing the metric, as in `tabs.bar.docked`. A host that
    /// lacks the narrower metric falls back to the one without it.
    pub refine: Option<PropId>,
    /// Optional geometry choice prop that, away from its first choice, draws the chrome over the
    /// children, so it reserves nothing. For chrome that moves out of the way by itself.
    pub over: Option<PropId>,
}

/// Which props decide the size of some text. Break strategy and hyphenation are missing on
/// purpose, because iOS can't set them.
#[derive(Clone, Debug, PartialEq)]
pub struct TextRecipe {
    pub text: PropId,
    pub role: RoleSource,
    pub size: Option<PropId>,
    pub weight: Option<PropId>,
    pub tracking: Option<PropId>,
    pub leading: Option<PropId>,
    pub direction: Option<PropId>,
    pub max_lines: Option<PropId>,
    pub ellipsis: Option<PropId>,
    pub tabular_nums: Option<PropId>,
    pub emphasized: Option<PropId>,
    pub frame: Option<Frame>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Measure {
    /// Layout decides from the children.
    Container,
    /// An out-of-flow modal/overlay container that defaults to `Position::Absolute` inset 0
    /// so it never consumes sibling flex flow space in its parent.
    Overlay,
    /// A container that reserves native chrome insets around its children from `Metrics`.
    FramedContainer(ContainerFrame),
    /// A container that its children may outgrow along one axis.
    Scroll {
        /// A choice between `vertical` and `horizontal`, in this order.
        axis: PropId,
    },
    Text(TextRecipe),
    /// A size from `Metrics`.
    Fixed(Name),
    /// A size from `Metrics`, narrowed by a choice as in `slider.large`. A host that lacks the
    /// narrower metric falls back to `metric`.
    FixedBy {
        metric: Name,
        by: PropId,
    },
    /// A square leaf sized by a numeric prop in logical units, falling back to `metric` from `Metrics`.
    FixedProp {
        metric: Name,
        size: PropId,
    },
    /// Native reports the size later. Until then it gets this width and height in logical units.
    /// Without them nothing is shown before the report.
    Island(Option<(f32, f32)>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum A11yRole {
    None,
    Text,
    Button,
    Image,
    Switch,
    Slider,
    TextField,
    List,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct A11ySpec {
    pub role: A11yRole,
    /// The prop read aloud when the author gives no label.
    pub name_from: Option<PropId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Platform {
    Android,
    Ios,
}

impl Platform {
    /// Stable lowercase platform name exposed to scripts via `ui.env.platform()`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Android => "android",
            Self::Ios => "ios",
        }
    }
}

/// The prop that picks a native look, and what to use where a look doesn't exist.
#[derive(Clone, Debug, PartialEq)]
pub struct Variants {
    pub prop: PropId,
    pub fallbacks: Vec<(Name, Name)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ComponentSpec {
    /// Permanent, such as `@perigee/button`.
    pub name: Name,
    pub version: Version,
    /// Changes whenever the descriptor changes in a way that matters to either side.
    pub fingerprint: u64,
    /// Shared fields that this component accepts.
    pub groups: Vec<Group>,
    pub props: Vec<PropSpec>,
    pub events: Vec<EventSpec>,
    pub children: ChildRule,
    pub measure: Measure,
    pub a11y: A11ySpec,
    pub platforms: Vec<Platform>,
    /// What any renderer's version of this control must do.
    pub behaviors: Vec<Name>,
    pub variants: Option<Variants>,
    /// Named grants required to mount or update this component.
    pub grants: Vec<Name>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Reason {
    Unknown,
    Missing,
    WrongType {
        expected: &'static str,
        found: &'static str,
    },
    NotFinite,
    OutOfRange,
    UnknownChoice(String),
    UnknownRole(String),
    TooLarge,
    Malformed(&'static str),
}

/// Names the prop and never its value, which may be private.
#[derive(Clone, Debug, PartialEq)]
pub struct SchemaError {
    pub component: Name,
    pub prop: String,
    pub reason: Reason,
}

impl fmt::Display for SchemaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} · {} · ", self.component, self.prop)?;
        match &self.reason {
            Reason::Unknown => f.write_str("no such prop"),
            Reason::Missing => f.write_str("required"),
            Reason::WrongType { expected, found } => {
                write!(f, "expected {expected}, received {found}")
            }
            Reason::NotFinite => f.write_str("not a finite number"),
            Reason::OutOfRange => f.write_str("out of range"),
            Reason::UnknownChoice(name) => write!(f, "`{name}` is not a choice"),
            Reason::UnknownRole(name) => write!(f, "no role is called `{name}`"),
            Reason::TooLarge => f.write_str("too large"),
            Reason::Malformed(what) => f.write_str(what),
        }
    }
}

impl std::error::Error for SchemaError {}

impl ComponentSpec {
    /// Finds a prop of its own, or a shared field from a group it accepts.
    pub fn prop(&self, id: PropId) -> Option<&PropSpec> {
        if id.0 < shared::FIRST {
            return self.props.iter().find(|prop| prop.id == id);
        }
        shared::field(id)
            .filter(|field| self.accepts(field.group))
            .map(|field| &field.prop)
    }

    pub fn prop_named(&self, name: &str) -> Option<&PropSpec> {
        self.props.iter().find(|prop| prop.name == name)
    }

    pub fn event(&self, id: EventId) -> Option<&EventSpec> {
        self.events.iter().find(|event| event.id == id)
    }

    pub fn accepts(&self, group: Group) -> bool {
        group.is_universal() || self.groups.contains(&group)
    }

    /// Turns a script's value into a typed one.
    pub fn read(&self, id: PropId, value: &Value) -> Result<PropValue, SchemaError> {
        let prop = self.known(id)?;
        prop.kind
            .read(value)
            .map_err(|reason| self.error(&prop.name, reason))
    }

    /// Checks a typed value that came from somewhere else, such as the wire.
    pub fn check(&self, id: PropId, value: &PropValue) -> Result<(), SchemaError> {
        let prop = self.known(id)?;
        prop.kind
            .check(value)
            .map_err(|reason| self.error(&prop.name, reason))
    }

    /// Checks that every required prop is present (when individual props were already validated).
    pub fn check_required(&self, props: &PropSet) -> Result<(), SchemaError> {
        self.check_required_by(|id| props.contains_key(id))
    }

    pub fn check_required_by(&self, present: impl Fn(&PropId) -> bool) -> Result<(), SchemaError> {
        match self
            .props
            .iter()
            .find(|prop| prop.required && !present(&prop.id))
        {
            Some(missing) => Err(self.error(&missing.name, Reason::Missing)),
            None => Ok(()),
        }
    }

    /// Every prop in the set is valid and none that is required is absent.
    pub fn check_complete(&self, props: &PropSet) -> Result<(), SchemaError> {
        for (id, value) in props {
            self.check(*id, value)?;
        }
        self.check_required(props)
    }

    /// The value in effect. `None` leaves the choice to the platform.
    pub fn value<'a>(&'a self, props: &'a PropSet, id: PropId) -> Option<&'a PropValue> {
        props.get(&id).or_else(|| self.prop(id)?.default.as_ref())
    }

    fn known(&self, id: PropId) -> Result<&PropSpec, SchemaError> {
        self.prop(id)
            .ok_or_else(|| self.error(&format!("#{}", id.0), Reason::Unknown))
    }

    pub fn error(&self, prop: &str, reason: Reason) -> SchemaError {
        SchemaError {
            component: self.name.clone(),
            prop: prop.to_owned(),
            reason,
        }
    }
}

impl EventSpec {
    /// Every field of the payload is declared, valid and, if required, present.
    pub fn check(&self, component: &ComponentSpec, payload: &PropSet) -> Result<(), SchemaError> {
        let error =
            |field: &str, reason| component.error(&format!("{}.{field}", self.name), reason);
        for (id, value) in payload {
            let field = self.payload.iter().find(|field| field.id == *id);
            let field = field.ok_or_else(|| error(&format!("#{}", id.0), Reason::Unknown))?;
            (field.kind.check(value)).map_err(|reason| error(&field.name, reason))?;
        }
        let mut required = self.payload.iter().filter(|field| field.required);
        match required.find(|field| !payload.contains_key(&field.id)) {
            Some(missing) => Err(error(&missing.name, Reason::Missing)),
            None => Ok(()),
        }
    }
}

impl Kind {
    /// The words used in error messages.
    pub fn describe(&self) -> &'static str {
        match self {
            Self::Bool => "boolean",
            Self::Int { .. } => "whole number",
            Self::Number { .. } => "number",
            Self::Str => "string",
            Self::Text => "string or spans",
            Self::Choice(_) => "one of its choices",
            Self::Color => "color",
            Self::Length { .. } => "length",
            Self::Scopes => "theme overrides",
            Self::Handle { .. } => "handle",
        }
    }

    fn wrong(&self, value: &Value) -> Reason {
        Reason::WrongType {
            expected: self.describe(),
            found: value.type_name(),
        }
    }

    pub fn read(&self, value: &Value) -> Result<PropValue, Reason> {
        let read = match (self, value) {
            (Self::Bool, Value::Bool(value)) => PropValue::Bool(*value),
            (Self::Int { .. }, Value::Number(value)) => {
                let whole = finite(*value)?;
                if whole.fract() != 0.0 {
                    return Err(self.wrong(&Value::Number(whole)));
                }
                if whole < f64::from(i32::MIN) || whole > f64::from(i32::MAX) {
                    return Err(Reason::OutOfRange);
                }
                PropValue::Int(whole as i32)
            }
            (Self::Number { .. }, Value::Number(value)) => PropValue::Number(*value),
            (Self::Str | Self::Text, Value::Str(text)) => PropValue::Str(text.clone()),
            (Self::Text, Value::List(spans)) => {
                if spans.len() > MAX_SPANS {
                    return Err(Reason::TooLarge);
                }
                PropValue::Spans(spans.iter().map(read_span).collect::<Result<_, _>>()?)
            }
            // Luau can't tell an empty list from an empty record.
            (Self::Text, Value::Record(fields)) if fields.is_empty() => PropValue::Spans(vec![]),
            (Self::Choice(names), Value::Str(text)) => {
                let index = names.iter().position(|name| name == text);
                PropValue::Choice(index.ok_or_else(|| Reason::UnknownChoice(bounded(text)))? as u16)
            }
            (Self::Color, Value::Record(fields)) => PropValue::Color(read_color(fields)?),
            (Self::Length { .. }, Value::Number(value)) => {
                PropValue::Length(Length::Fixed(finite(*value)?))
            }
            (Self::Length { .. }, Value::Str(text)) if text == "auto" => {
                PropValue::Length(Length::Auto)
            }
            (Self::Length { .. }, Value::Str(text)) => {
                let percent = text
                    .strip_suffix('%')
                    .and_then(|number| number.parse().ok());
                let percent = percent.ok_or(Reason::Malformed("expected \"auto\" or \"50%\""))?;
                PropValue::Length(Length::Percent(finite(percent)?))
            }
            (Self::Length { .. }, Value::Record(fields)) => {
                PropValue::Length(Length::Space(read_space(fields)?))
            }
            (Self::Scopes, Value::List(scopes)) => {
                if scopes.len() > MAX_SCOPES {
                    return Err(Reason::TooLarge);
                }
                PropValue::Scopes(scopes.iter().map(read_scope).collect::<Result<_, _>>()?)
            }
            (Self::Handle { provider, resource }, Value::Handle(href)) => {
                if href.kind_hash != handle_kind_hash(provider, resource) {
                    return Err(self.wrong(value));
                }
                // Placeholder lease for schema validation; `perigee-core` stamps an authorized
                // attachment-scoped lease via `Txn::set_validated` before committing.
                PropValue::Handle(HandleLease {
                    lease_id: LeaseId(u64::from(href.slot)),
                    attachment: AttachmentId(0),
                    kind_hash: href.kind_hash,
                    generation: href.generation,
                })
            }
            _ => return Err(self.wrong(value)),
        };
        self.check(&read)?;
        Ok(read)
    }

    /// The inverse of `read`, for values that `check` accepts.
    pub fn write(&self, value: &PropValue) -> Value {
        match value {
            PropValue::Bool(value) => Value::Bool(*value),
            PropValue::Int(value) => Value::Number(f64::from(*value)),
            PropValue::Number(value) => Value::Number(*value),
            PropValue::Str(text) => Value::Str(text.clone()),
            PropValue::Choice(index) => match self {
                Self::Choice(names) => names
                    .get(usize::from(*index))
                    .map_or(Value::Null, |name| name.as_ref().into()),
                _ => Value::Null,
            },
            PropValue::Color(color) => write_color(color),
            PropValue::Length(Length::Auto) => "auto".into(),
            PropValue::Length(Length::Fixed(value)) => Value::Number(*value),
            PropValue::Length(Length::Percent(value)) => Value::Str(format!("{value}%")),
            PropValue::Length(Length::Space(space)) => {
                let found = Space::ALL.iter().find(|(_, known, _)| known == space);
                let name = found.map_or("", |(name, _, _)| *name);
                Value::record([("kind", "space".into()), ("id", name.into())])
            }
            PropValue::Spans(spans) => Value::List(spans.iter().map(write_span).collect()),
            PropValue::Scopes(scopes) => Value::List(scopes.iter().map(write_scope).collect()),
            PropValue::Handle(lease) => Value::Handle(HandleRef {
                slot: u32::try_from(lease.lease_id.0).unwrap_or(0),
                generation: lease.generation,
                kind_hash: lease.kind_hash,
            }),
        }
    }

    pub fn check(&self, value: &PropValue) -> Result<(), Reason> {
        let in_range = match (self, value) {
            (Self::Bool, PropValue::Bool(_)) | (Self::Color, PropValue::Color(_)) => true,
            (Self::Int { min, max }, PropValue::Int(value)) => (min..=max).contains(&value),
            (Self::Number { min, max }, PropValue::Number(value)) => {
                (*min..=*max).contains(&finite(*value)?)
            }
            (Self::Str | Self::Text, PropValue::Str(text)) => {
                return fits(text.len(), MAX_TEXT);
            }
            (Self::Text, PropValue::Spans(spans)) => {
                for span in spans {
                    if let Some(size) = span.size {
                        let size = finite(size)?;
                        in_span_range(size > 0.0 && size <= MAX_LENGTH)?;
                    }
                    in_span_range(span.weight.is_none_or(|w| (100..=900).contains(&w)))?;
                }
                fits(spans.len(), MAX_SPANS)?;
                return fits(spans.iter().map(|span| span.text.len()).sum(), MAX_TEXT);
            }
            (Self::Choice(names), PropValue::Choice(index)) => usize::from(*index) < names.len(),
            (
                Self::Length {
                    auto,
                    percent,
                    signed,
                },
                PropValue::Length(length),
            ) => match length {
                Length::Auto => *auto,
                Length::Fixed(value) => {
                    let value = finite(*value)?;
                    (value >= 0.0 || *signed) && value.abs() <= MAX_LENGTH
                }
                Length::Percent(value) => {
                    let value = finite(*value)?;
                    *percent && (value >= 0.0 || *signed) && value.abs() <= MAX_PERCENT
                }
                Length::Space(_) => true,
            },
            (Self::Scopes, PropValue::Scopes(scopes)) => {
                return fits(scopes.len(), MAX_SCOPES);
            }
            (Self::Handle { provider, resource }, PropValue::Handle(lease)) => {
                if lease.kind_hash == handle_kind_hash(provider, resource) {
                    return Ok(());
                }
                return Err(Reason::WrongType {
                    expected: self.describe(),
                    found: value.type_name(),
                });
            }
            _ => {
                return Err(Reason::WrongType {
                    expected: self.describe(),
                    found: value.type_name(),
                });
            }
        };
        if in_range {
            Ok(())
        } else {
            Err(Reason::OutOfRange)
        }
    }
}

impl PropValue {
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::Bool(_) => "boolean",
            Self::Int(_) => "whole number",
            Self::Number(_) => "number",
            Self::Str(_) => "string",
            Self::Choice(_) => "choice",
            Self::Color(_) => "color",
            Self::Length(_) => "length",
            Self::Spans(_) => "spans",
            Self::Scopes(_) => "theme overrides",
            Self::Handle(_) => "handle",
        }
    }

    /// Returns `true` when this prop value matches `kind` (including handle `kind_hash`).
    pub fn kind_matches(&self, kind: &Kind) -> bool {
        match (kind, self) {
            (Kind::Bool, Self::Bool(_))
            | (Kind::Int { .. }, Self::Int(_))
            | (Kind::Number { .. }, Self::Number(_))
            | (Kind::Str, Self::Str(_))
            | (Kind::Text, Self::Str(_) | Self::Spans(_))
            | (Kind::Choice(_), Self::Choice(_))
            | (Kind::Color, Self::Color(_))
            | (Kind::Length { .. }, Self::Length(_))
            | (Kind::Scopes, Self::Scopes(_)) => true,
            (Kind::Handle { provider, resource }, Self::Handle(lease)) => {
                lease.kind_hash == handle_kind_hash(provider, resource)
            }
            _ => false,
        }
    }
}

fn finite(value: f64) -> Result<f64, Reason> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(Reason::NotFinite)
    }
}

fn fits(size: usize, limit: usize) -> Result<(), Reason> {
    if size <= limit {
        Ok(())
    } else {
        Err(Reason::TooLarge)
    }
}

fn in_span_range(ok: bool) -> Result<(), Reason> {
    if ok { Ok(()) } else { Err(Reason::OutOfRange) }
}

/// Enough of an unknown name to recognise it in a message.
fn bounded(text: &str) -> String {
    text[..text.floor_char_boundary(32)].to_owned()
}

type Fields = BTreeMap<String, Value>;

fn only(fields: &Fields, allowed: &[&str], message: &'static str) -> Result<(), Reason> {
    if fields.keys().all(|key| allowed.contains(&key.as_str())) {
        Ok(())
    } else {
        Err(Reason::Malformed(message))
    }
}

fn of_kind(fields: &Fields, kind: &str, message: &'static str) -> Result<(), Reason> {
    match fields.get("kind") {
        Some(Value::Str(found)) if found == kind => Ok(()),
        _ => Err(Reason::Malformed(message)),
    }
}

fn read_space(fields: &Fields) -> Result<Space, Reason> {
    const MESSAGE: &str = "expected a space such as ui.md";
    of_kind(fields, "space", MESSAGE)?;
    only(fields, &["kind", "id"], MESSAGE)?;
    let Some(Value::Str(id)) = fields.get("id") else {
        return Err(Reason::Malformed(MESSAGE));
    };
    Space::ALL
        .iter()
        .find_map(|(name, space, _)| (name == id).then_some(*space))
        .ok_or_else(|| Reason::UnknownRole(bounded(id)))
}

fn read_role(name: &str) -> Result<ColorRole, Reason> {
    ColorRole::ALL
        .iter()
        .find_map(|(known, role)| (*known == name).then_some(*role))
        .ok_or_else(|| Reason::UnknownRole(bounded(name)))
}

fn role_name(role: ColorRole) -> &'static str {
    let found = ColorRole::ALL.iter().find(|(_, known)| *known == role);
    found.map_or("", |(name, _)| name)
}

fn read_color(fields: &Fields) -> Result<Color, Reason> {
    const MESSAGE: &str = "expected a color such as ui.accent.fill";
    of_kind(fields, "color", MESSAGE)?;
    let text = |name: &str| match fields.get(name) {
        Some(Value::Str(text)) => Ok(Some(text.as_str())),
        None | Some(Value::Null) => Ok(None),
        Some(_) => Err(Reason::Malformed(MESSAGE)),
    };
    if let Some(role) = text("role")? {
        only(fields, &["kind", "role", "part"], MESSAGE)?;
        let part = match text("part")? {
            Some("fill") => ColorPart::Fill,
            Some("ink") => ColorPart::Ink,
            _ => return Err(Reason::Malformed(MESSAGE)),
        };
        return Ok(Color::Role(read_role(role)?, part));
    }
    only(
        fields,
        &["kind", "light", "dark", "light_contrast", "dark_contrast"],
        MESSAGE,
    )?;
    let hex = |name: &str| text(name)?.map(read_hex).transpose();
    const PAIRED: Reason = Reason::Malformed("a literal color needs light and dark");
    let light = hex("light")?.ok_or(PAIRED)?;
    let dark = hex("dark")?.ok_or(PAIRED)?;
    Ok(Color::Literal(Palette {
        light,
        dark,
        light_contrast: hex("light_contrast")?.unwrap_or(light),
        dark_contrast: hex("dark_contrast")?.unwrap_or(dark),
    }))
}

/// `#RRGGBB` or `#RRGGBBAA`, returned as `0xAARRGGBB`.
fn read_hex(text: &str) -> Result<u32, Reason> {
    let digits = text.strip_prefix('#').unwrap_or_default();
    let value = u32::from_str_radix(digits, 16).ok();
    match (digits.len(), value) {
        // `from_str_radix` takes a sign, which a color can't have.
        _ if digits.starts_with('+') => None,
        (6, Some(rgb)) => Some(0xFF00_0000 | rgb),
        (8, Some(rgba)) => Some(rgba.rotate_right(8)),
        _ => None,
    }
    .ok_or(Reason::Malformed("expected #RRGGBB or #RRGGBBAA"))
}

fn write_color(color: &Color) -> Value {
    match color {
        Color::Role(role, part) => Value::record([
            ("kind", "color".into()),
            ("role", role_name(*role).into()),
            (
                "part",
                match part {
                    ColorPart::Fill => "fill".into(),
                    ColorPart::Ink => "ink".into(),
                },
            ),
        ]),
        Color::Literal(palette) => {
            let hex = |argb: u32| Value::Str(format!("#{:08X}", argb.rotate_left(8)));
            Value::record([
                ("kind", "color".into()),
                ("light", hex(palette.light)),
                ("dark", hex(palette.dark)),
                ("light_contrast", hex(palette.light_contrast)),
                ("dark_contrast", hex(palette.dark_contrast)),
            ])
        }
    }
}

fn read_scope(value: &Value) -> Result<Scope, Reason> {
    let Value::Record(fields) = value else {
        return Err(Reason::Malformed("expected a table of role pairs"));
    };
    let mut scope = Scope::new();
    for (name, pair) in fields {
        const MESSAGE: &str = "a pair needs fill and ink colors";
        let role = read_role(name)?;
        let Value::Record(pair) = pair else {
            return Err(Reason::Malformed(MESSAGE));
        };
        only(pair, &["fill", "ink"], MESSAGE)?;
        let color = |name: &str| match pair.get(name) {
            Some(Value::Record(fields)) => read_color(fields),
            _ => Err(Reason::Malformed(MESSAGE)),
        };
        scope.insert(role, (color("fill")?, color("ink")?));
    }
    Ok(scope)
}

fn write_scope(scope: &Scope) -> Value {
    let pairs = scope.iter().map(|(role, (fill, ink))| {
        let pair = Value::record([("fill", write_color(fill)), ("ink", write_color(ink))]);
        (role_name(*role).to_owned(), pair)
    });
    Value::Record(pairs.collect())
}

fn read_span(value: &Value) -> Result<Span, Reason> {
    const MESSAGE: &str = "a span needs text, and may set size, weight, italic and color";
    let Value::Record(fields) = value else {
        return Err(Reason::Malformed(MESSAGE));
    };
    only(
        fields,
        &["text", "size", "weight", "italic", "color"],
        MESSAGE,
    )?;
    let mut span = Span::default();
    match fields.get("text") {
        Some(Value::Str(text)) => span.text.clone_from(text),
        _ => return Err(Reason::Malformed(MESSAGE)),
    }
    for (name, value) in fields {
        match (name.as_str(), value) {
            ("text", _) => {}
            ("size", Value::Number(size)) => span.size = Some(*size),
            ("weight", Value::Number(weight)) => {
                let whole = finite(*weight)?;
                in_span_range((100.0..=900.0).contains(&whole) && whole.fract() == 0.0)?;
                span.weight = Some(whole as u16);
            }
            ("italic", Value::Bool(italic)) => span.italic = *italic,
            ("color", Value::Record(fields)) => span.color = Some(read_color(fields)?),
            _ => return Err(Reason::Malformed(MESSAGE)),
        }
    }
    Ok(span)
}

fn write_span(span: &Span) -> Value {
    let mut fields = Fields::from([("text".to_owned(), Value::Str(span.text.clone()))]);
    let mut add = |name: &str, value: Value| fields.insert(name.to_owned(), value);
    if let Some(size) = span.size {
        add("size", Value::Number(size));
    }
    if let Some(weight) = span.weight {
        add("weight", Value::Number(f64::from(weight)));
    }
    if span.italic {
        add("italic", Value::Bool(true));
    }
    if let Some(color) = &span.color {
        add("color", write_color(color));
    }
    Value::Record(fields)
}

/// Every component in one build, with the compact IDs used on the wire.
#[derive(Clone, Debug, Default)]
pub struct ComponentTable {
    /// Sorted by name. The ID is the position plus one.
    specs: Vec<ComponentSpec>,
}

impl ComponentTable {
    /// The same set of components gets the same IDs, in whatever order plugins registered them.
    /// Fails with the name that appears twice.
    pub fn new(mut specs: Vec<ComponentSpec>) -> Result<Self, Name> {
        specs.sort_by(|a, b| a.name.cmp(&b.name));
        match specs.windows(2).find(|pair| pair[0].name == pair[1].name) {
            Some(pair) => Err(pair[0].name.clone()),
            None => Ok(Self { specs }),
        }
    }

    pub fn get(&self, id: ComponentId) -> Option<&ComponentSpec> {
        self.specs.get(usize::from(id.0).checked_sub(1)?)
    }

    pub fn find(&self, name: &str) -> Option<(ComponentId, &ComponentSpec)> {
        let found = self
            .specs
            .binary_search_by(|spec| spec.name.as_ref().cmp(name));
        found
            .ok()
            .map(|index| (Self::id(index), &self.specs[index]))
    }

    pub fn iter(&self) -> impl Iterator<Item = (ComponentId, &ComponentSpec)> {
        self.specs
            .iter()
            .enumerate()
            .map(|(index, spec)| (Self::id(index), spec))
    }

    fn id(index: usize) -> ComponentId {
        ComponentId(index as u16 + 1)
    }
}

/// One renderer's implementation of a component, as that renderer declares it.
#[derive(Clone, Debug, PartialEq)]
pub struct ProviderSpec {
    /// Distinct from the component's name, such as `@perigee/material-button`.
    pub id: Name,
    /// The set of matching controls it belongs to, such as `@perigee/material`.
    pub design: Name,
    pub component: Name,
    pub fingerprint: u64,
    pub behaviors: Vec<Name>,
    pub variants: Vec<Name>,
}

/// Why a provider can't draw a component.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Gap {
    Component,
    Fingerprint,
    Behavior(Name),
    Variant(Name),
}

impl fmt::Display for Gap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Component => f.write_str("draws a different component"),
            Self::Fingerprint => f.write_str("was built from a different descriptor"),
            Self::Behavior(name) => write!(f, "lacks the behavior `{name}`"),
            Self::Variant(name) => write!(f, "lacks the variant `{name}`"),
        }
    }
}

impl ProviderSpec {
    /// Every gap, so a host can fix them in one go.
    pub fn gaps(&self, spec: &ComponentSpec) -> Vec<Gap> {
        if self.component != spec.name {
            return vec![Gap::Component];
        }
        let mut gaps = Vec::new();
        if self.fingerprint != spec.fingerprint {
            gaps.push(Gap::Fingerprint);
        }
        let missing = spec
            .behaviors
            .iter()
            .filter(|b| !self.behaviors.contains(b));
        gaps.extend(missing.cloned().map(Gap::Behavior));
        if let Some(variants) = &spec.variants
            && let Some(Kind::Choice(names)) = spec.prop(variants.prop).map(|prop| &prop.kind)
        {
            let missing = names
                .iter()
                .filter(|name| self.resolve_variant(variants, name).is_none());
            gaps.extend(missing.cloned().map(Gap::Variant));
        }
        gaps
    }

    /// The look to draw for a requested one. Only a declared fallback may replace it.
    pub fn resolve_variant<'a>(
        &'a self,
        variants: &'a Variants,
        name: &'a Name,
    ) -> Option<&'a Name> {
        if self.variants.contains(name) {
            return Some(name);
        }
        let declared = variants.fallbacks.iter().find(|(from, _)| from == name);
        declared
            .map(|(_, to)| to)
            .filter(|to| self.variants.contains(to))
    }
}

#[cfg(test)]
mod storage_tests {
    use super::*;

    #[test]
    fn compact_props_follow_map_order_and_release_empty_storage() {
        let mut stored = StoredProps::default();
        let mut map = PropSet::new();
        for i in (0..48).rev().chain(0..48) {
            let value = PropValue::Int(i as i32);
            assert_eq!(
                stored.insert(PropId(i), value.clone()),
                map.insert(PropId(i), value)
            );
            assert!(stored.iter().eq(map.iter()));
            if map.len() == 1 {
                assert_eq!(stored.0.capacity(), 1);
            }
        }
        let original = stored.clone();
        for i in (0..48).step_by(2).chain((1..48).step_by(2)) {
            assert_eq!(stored.remove(&PropId(i)), map.remove(&PropId(i)));
            assert!(stored.iter().eq(map.iter()));
        }
        assert_eq!(stored.0.capacity(), 0);
        assert_eq!(original.len(), 48);
    }
}
