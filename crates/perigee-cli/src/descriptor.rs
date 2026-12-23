//! Component and module descriptors, from JSON to checked specs.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use perigee_types::pack::{MAX_GRANT_NAME_BYTES, MAX_GRANTS, is_valid_grant_name};
use perigee_types::schema::{
    A11yRole, A11ySpec, ChildRule, ComponentSpec, ContainerFrame, Effect, EventSpec, Frame,
    FrameWhen, Kind, Measure, Name, Platform, PropSpec, RoleSource, TextRecipe, TextRole, Variants,
};
use perigee_types::shared::{self, Group};
use perigee_types::{
    EventId, EventSet, ModuleLimits, ModuleOpSpec, ModuleSpec, NativeRequirementKind, OpMode,
    PropId, StreamMode, Value,
};
use serde::Deserialize;

use crate::Result;

/// A component, with what only the generator needs.
pub struct Component {
    /// The Luau constructor, such as `Button`.
    pub luau: String,
    pub doc: String,
    pub spec: ComponentSpec,
    /// CLI-level target platforms (`android`, `ios`, `desktop`). Empty means all platforms.
    pub platforms: Vec<PlatformJson>,
    /// Notes for authors, keyed by prop or event name.
    pub docs: BTreeMap<String, String>,
}

impl Component {
    pub fn supports_platform(&self, target: PlatformJson) -> bool {
        self.platforms.is_empty() || self.platforms.contains(&target)
    }
}

/// A parsed module descriptor, with typed argument/result schemas for codegen.
pub struct Module {
    pub spec: ModuleSpec,
    /// CLI-level target platforms (`android`, `ios`, `desktop`). Empty means all platforms.
    pub platforms: Vec<PlatformJson>,
    pub ops: Vec<ModuleOp>,
}

impl Module {
    /// `echo` in `@example/echo`.
    pub fn short_name(&self) -> &str {
        self.spec
            .name
            .split('/')
            .next_back()
            .unwrap_or(self.spec.name.as_ref())
    }

    pub fn supports_platform(&self, target: PlatformJson) -> bool {
        self.platforms.is_empty() || self.platforms.contains(&target)
    }
}

/// One operation in a module descriptor, carrying its `ModuleOpSpec` plus typed schemas.
pub struct ModuleOp {
    pub spec: ModuleOpSpec,
    pub args: Vec<ModuleField>,
    pub result: Option<ModuleType>,
    pub example: Option<String>,
}

/// One named argument or record field in a module descriptor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModuleField {
    pub name: String,
    pub kind: ModuleType,
    pub required: bool,
    pub doc: String,
}

/// Plain-data schema type for module operation arguments and results.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModuleType {
    Null,
    Bool,
    Int,
    Number,
    String,
    Bytes,
    Any,
    Choice(Vec<String>),
    List(Box<ModuleType>),
    Map(Box<ModuleType>),
    Optional(Box<ModuleType>),
    Record(Vec<ModuleField>),
    Handle { provider: String, resource: String },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Descriptor {
    component: String,
    luau: String,
    version: String,
    #[serde(default)]
    doc: String,
    #[serde(default)]
    style: Vec<String>,
    children: Children,
    measure: MeasureJson,
    a11y: A11yJson,
    #[serde(default)]
    behaviors: Vec<String>,
    variants: Option<VariantsJson>,
    /// All of the plugin's platforms, unless listed.
    platforms: Option<Vec<PlatformJson>>,
    #[serde(default)]
    grants: Vec<String>,
    #[serde(default)]
    props: Vec<PropJson>,
    #[serde(default)]
    events: Vec<EventJson>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Children {
    None,
    One,
    Many,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlatformJson {
    Android,
    Ios,
    Desktop,
}

impl PlatformJson {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Android => "android",
            Self::Ios => "ios",
            Self::Desktop => "desktop",
        }
    }

    pub const fn runtime(self) -> Option<Platform> {
        match self {
            Self::Android => Some(Platform::Android),
            Self::Ios => Some(Platform::Ios),
            Self::Desktop => None,
        }
    }
}

impl fmt::Display for PlatformJson {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequirementKindJson {
    Permission,
    ManifestEntry,
    Dependency,
    Receiver,
    Lifecycle,
    UsageDescription,
    Entitlement,
}

impl RequirementKindJson {
    pub const fn name(self) -> &'static str {
        self.to_native().name()
    }

    pub const fn to_native(self) -> NativeRequirementKind {
        match self {
            Self::Permission => NativeRequirementKind::Permission,
            Self::ManifestEntry => NativeRequirementKind::ManifestEntry,
            Self::Dependency => NativeRequirementKind::Dependency,
            Self::Receiver => NativeRequirementKind::Receiver,
            Self::Lifecycle => NativeRequirementKind::Lifecycle,
            Self::UsageDescription => NativeRequirementKind::UsageDescription,
            Self::Entitlement => NativeRequirementKind::Entitlement,
        }
    }
}

impl fmt::Display for RequirementKindJson {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// One platform build or wiring requirement declared in `plugin.json` or accepted in `perigee.json`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequirementJson {
    pub platform: PlatformJson,
    pub kind: RequirementKindJson,
    pub name: String,
    #[serde(default)]
    pub value: Option<String>,
}

impl RequirementJson {
    pub fn validate(&self) -> Result<()> {
        if self.name.trim().is_empty() {
            return Err(format!("requirement `{}` name cannot be empty", self.kind));
        }
        Ok(())
    }
}

impl fmt::Display for RequirementJson {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.value {
            Some(value) => write!(f, "{} {} {}={value}", self.platform, self.kind, self.name),
            None => write!(f, "{} {} {}", self.platform, self.kind, self.name),
        }
    }
}

enum MeasureJson {
    Container,
    Overlay,
    FramedContainer(ContainerFrameJson),
    Scroll(ScrollJson),
    Text(Box<TextJson>),
    Fixed(FixedJson),
    Island(Option<EstimateJson>),
}

impl<'de> Deserialize<'de> for MeasureJson {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error;
        let value = serde_json::Value::deserialize(deserializer)?;
        match value {
            serde_json::Value::String(tag) => match tag.as_str() {
                "container" => Ok(Self::Container),
                "overlay" => Ok(Self::Overlay),
                "island" => Ok(Self::Island(None)),
                other => Err(D::Error::custom(format!("unknown measure `{other}`"))),
            },
            serde_json::Value::Object(_) => {
                #[derive(Deserialize)]
                #[serde(rename_all = "snake_case", deny_unknown_fields)]
                enum Tagged {
                    Container(ContainerFrameJson),
                    Scroll(ScrollJson),
                    Text(Box<TextJson>),
                    Fixed(FixedJson),
                    Island(IslandJson),
                }
                match serde_json::from_value::<Tagged>(value).map_err(D::Error::custom)? {
                    Tagged::Container(frame) => Ok(Self::FramedContainer(frame)),
                    Tagged::Scroll(scroll) => Ok(Self::Scroll(scroll)),
                    Tagged::Text(text) => Ok(Self::Text(text)),
                    Tagged::Fixed(fixed) => Ok(Self::Fixed(fixed)),
                    Tagged::Island(island) => {
                        let estimate = island.into_estimate().map_err(D::Error::custom)?;
                        Ok(Self::Island(estimate))
                    }
                }
            }
            _ => Err(D::Error::custom("measure must be a string or an object")),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ContainerFrameJson {
    metric: String,
    when: Option<FrameWhenJson>,
    by: Option<String>,
    edge_to_edge: Option<String>,
    visible: Option<String>,
    refine: Option<String>,
    over: Option<String>,
}

enum FrameWhenJson {
    Prop(String),
    Delimited {
        prop: String,
        delimiters: Vec<String>,
    },
}

impl<'de> Deserialize<'de> for FrameWhenJson {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error;
        let value = serde_json::Value::deserialize(deserializer)?;
        match value {
            serde_json::Value::String(name) => Ok(Self::Prop(name)),
            serde_json::Value::Object(_) => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Delimited {
                    prop: String,
                    delimiters: Vec<String>,
                }
                let Delimited { prop, delimiters } =
                    serde_json::from_value(value).map_err(D::Error::custom)?;
                Ok(Self::Delimited { prop, delimiters })
            }
            _ => Err(D::Error::custom(
                "container frame `when` must be a prop name or `{ prop, delimiters }`",
            )),
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum FixedJson {
    Name(String),
    Object(FixedObjectJson),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FixedObjectJson {
    metric: String,
    size: Option<String>,
    by: Option<String>,
}

impl FixedJson {
    fn metric(&self) -> &str {
        match self {
            Self::Name(name) => name,
            Self::Object(obj) => &obj.metric,
        }
    }

    fn size(&self) -> Option<&str> {
        match self {
            Self::Name(_) => None,
            Self::Object(obj) => obj.size.as_deref(),
        }
    }

    fn by(&self) -> Option<&str> {
        match self {
            Self::Name(_) => None,
            Self::Object(obj) => obj.by.as_deref(),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScrollJson {
    axis: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IslandJson {
    estimate: Option<EstimateJson>,
    width: Option<f32>,
    height: Option<f32>,
}

impl IslandJson {
    fn into_estimate(self) -> std::result::Result<Option<EstimateJson>, &'static str> {
        match (self.estimate, self.width, self.height) {
            (Some(estimate), None, None) => Ok(Some(estimate)),
            (None, Some(width), Some(height)) => Ok(Some(EstimateJson { width, height })),
            (None, None, None) => Ok(None),
            (Some(_), Some(_), _) | (Some(_), _, Some(_)) => {
                Err("island cannot set both `estimate` and `width`/`height`")
            }
            (None, Some(_), None) | (None, None, Some(_)) => {
                Err("island estimate needs both `width` and `height`")
            }
        }
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct EstimateJson {
    width: f32,
    height: f32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TextJson {
    text: String,
    role: RoleJson,
    size: Option<String>,
    weight: Option<String>,
    tracking: Option<String>,
    leading: Option<String>,
    direction: Option<String>,
    max_lines: Option<String>,
    ellipsis: Option<String>,
    tabular_nums: Option<String>,
    emphasized: Option<String>,
    frame: Option<FrameJson>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum RoleJson {
    Fixed(String),
    Prop(String),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FrameJson {
    metric: String,
    by: Option<String>,
    refine: Option<String>,
    with: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct A11yJson {
    role: String,
    name_from: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VariantsJson {
    prop: String,
    #[serde(default)]
    fallbacks: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PropJson {
    id: u16,
    name: String,
    #[serde(rename = "type")]
    kind: KindJson,
    provider: Option<String>,
    resource: Option<String>,
    #[serde(default)]
    required: bool,
    default: Option<serde_json::Value>,
    /// Geometry unless the descriptor says that nothing moves.
    #[serde(default)]
    effect: EffectJson,
    #[serde(default)]
    doc: String,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum EffectJson {
    #[default]
    Geometry,
    Paint,
}

enum KindJson {
    Bool,
    String,
    Text,
    Color,
    HandleTag,
    Handle {
        provider: String,
        resource: String,
    },
    Choice(Vec<String>),
    Int {
        min: i32,
        max: i32,
    },
    Number {
        min: f64,
        max: f64,
    },
    Length {
        auto: bool,
        percent: bool,
        signed: bool,
    },
}

impl<'de> Deserialize<'de> for KindJson {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error;
        let value = serde_json::Value::deserialize(deserializer)?;
        match value {
            serde_json::Value::String(name) => match name.as_str() {
                "bool" => Ok(Self::Bool),
                "string" => Ok(Self::String),
                "text" => Ok(Self::Text),
                "color" => Ok(Self::Color),
                "handle" => Ok(Self::HandleTag),
                "int" => Ok(Self::Int {
                    min: i32::MIN,
                    max: i32::MAX,
                }),
                "number" => Ok(Self::Number {
                    min: f64::MIN,
                    max: f64::MAX,
                }),
                other => Err(D::Error::custom(format!("unknown type `{other}`"))),
            },
            serde_json::Value::Object(_) => {
                #[derive(Deserialize)]
                #[serde(rename_all = "snake_case", deny_unknown_fields)]
                enum Tagged {
                    Choice(Vec<String>),
                    Handle {
                        provider: String,
                        resource: String,
                    },
                    Int {
                        min: Option<i32>,
                        max: Option<i32>,
                    },
                    Number {
                        min: Option<f64>,
                        max: Option<f64>,
                    },
                    Length {
                        #[serde(default)]
                        auto: bool,
                        #[serde(default)]
                        percent: bool,
                        #[serde(default)]
                        signed: bool,
                    },
                }
                match serde_json::from_value::<Tagged>(value).map_err(D::Error::custom)? {
                    Tagged::Choice(names) => Ok(Self::Choice(names)),
                    Tagged::Handle { provider, resource } => {
                        Ok(Self::Handle { provider, resource })
                    }
                    Tagged::Int { min, max } => Ok(Self::Int {
                        min: min.unwrap_or(i32::MIN),
                        max: max.unwrap_or(i32::MAX),
                    }),
                    Tagged::Number { min, max } => Ok(Self::Number {
                        min: min.unwrap_or(f64::MIN),
                        max: max.unwrap_or(f64::MAX),
                    }),
                    Tagged::Length {
                        auto,
                        percent,
                        signed,
                    } => Ok(Self::Length {
                        auto,
                        percent,
                        signed,
                    }),
                }
            }
            _ => Err(D::Error::custom("type must be a string or an object")),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EventJson {
    id: u8,
    name: String,
    #[serde(default, alias = "fields")]
    payload: Vec<PropJson>,
    #[serde(default)]
    positional: bool,
    #[serde(default)]
    doc: String,
}

/// Fails with the reason alone. The caller knows the file.
pub fn parse(text: &str, scope: &str, platforms: &[PlatformJson]) -> Result<Component> {
    let json: Descriptor = serde_json::from_str(text).map_err(|error| error.to_string())?;
    qualified(&json.component)?;
    if json.component.split('/').next() != Some(scope) {
        return Err(format!("`{}` must be in {scope}", json.component));
    }
    let letters = |text: &str| text.chars().all(|c| c.is_ascii_alphanumeric());
    if !json.luau.starts_with(|c: char| c.is_ascii_uppercase()) || !letters(&json.luau) {
        return Err(format!("`{}` isn't a constructor name", json.luau));
    }
    validate_grants(&json.grants)?;
    let mut docs = BTreeMap::new();
    let mut names = BTreeSet::from(["style".to_owned(), "a11y".to_owned()]);
    let props = props(&json.props, &mut names, &mut docs, true)?;
    let mut events = Vec::new();
    for event in &json.events {
        member(&event.name, &mut names)?;
        docs.insert(event.name.clone(), event.doc.clone());
        if !(1..=EventSet::MAX).contains(&event.id) {
            return Err(format!("event `{}` needs an ID from 1 to 32", event.name));
        }
        if events.iter().any(|e: &EventSpec| e.id.0 == event.id) {
            return Err(format!("event ID {} is used twice", event.id));
        }
        events.push(EventSpec {
            id: EventId(event.id),
            name: event.name.clone().into(),
            payload: self::props(
                &event.payload,
                &mut BTreeSet::new(),
                &mut BTreeMap::new(),
                false,
            )?,
            positional: event.positional,
        });
    }
    let find = Find(&props);
    let variants = match &json.variants {
        Some(variants) => Some(find.variants(variants)?),
        None => None,
    };
    let spec = ComponentSpec {
        name: json.component.into(),
        version: json.version.parse()?,
        fingerprint: fingerprint(text)?,
        groups: json
            .style
            .iter()
            .map(|name| {
                let group = Group::STYLE.iter().find(|(known, _)| known == name);
                group
                    .map(|(_, group)| *group)
                    .ok_or_else(|| format!("no style group is called `{name}`"))
            })
            .collect::<Result<_>>()?,
        children: match json.children {
            Children::None => ChildRule::None,
            Children::One => ChildRule::One,
            Children::Many => ChildRule::Many,
        },
        measure: find.measure(&json.measure)?,
        a11y: A11ySpec {
            role: a11y_role(&json.a11y.role)?,
            name_from: find.optional(json.a11y.name_from.as_ref(), "text", is_text)?,
        },
        platforms: {
            let cli_platforms = match &json.platforms {
                Some(listed) => listed.as_slice(),
                None => platforms,
            };
            if cli_platforms.is_empty() {
                vec![Platform::Android, Platform::Ios]
            } else {
                cli_platforms.iter().filter_map(|p| p.runtime()).collect()
            }
        },
        behaviors: json.behaviors.into_iter().map(Name::from).collect(),
        variants,
        grants: json.grants.into_iter().map(Name::from).collect(),
        props,
        events,
    };
    let cli_platforms = match json.platforms {
        Some(listed) => listed,
        None => platforms.to_vec(),
    };
    Ok(Component {
        luau: json.luau,
        doc: json.doc,
        spec,
        platforms: cli_platforms,
        docs,
    })
}

/// Validates a list of grant names: printable ASCII without whitespace, bounded, and unique.
pub(crate) fn validate_grants(grants: &[String]) -> Result<()> {
    if grants.len() > MAX_GRANTS {
        return Err(format!("too many grants (limit is {MAX_GRANTS})"));
    }
    let mut seen = BTreeSet::new();
    for grant in grants {
        if grant.is_empty() {
            return Err("grant name cannot be empty".to_owned());
        }
        if !is_valid_grant_name(grant) {
            return Err(format!(
                "invalid grant name `{grant}` (must be printable ASCII without whitespace and at most {MAX_GRANT_NAME_BYTES} bytes)"
            ));
        }
        if !seen.insert(grant.as_str()) {
            return Err(format!("duplicate grant `{grant}`"));
        }
    }
    Ok(())
}

fn validate_handle(provider: &str, resource: &str) -> Result<()> {
    qualified(provider)?;
    let valid_resource = !resource.is_empty()
        && resource.starts_with(|c: char| c.is_ascii_lowercase())
        && resource
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
    if !valid_resource {
        return Err(format!(
            "`{resource}` isn't a valid handle resource name such as `session`"
        ));
    }
    Ok(())
}

/// `@scope/name`, in lower case.
pub fn qualified(name: &str) -> Result<()> {
    let part = |text: &str| {
        text.starts_with(|c: char| c.is_ascii_lowercase())
            && (text.chars()).all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    };
    let parts = name.strip_prefix('@').and_then(|rest| rest.split_once('/'));
    match parts {
        Some((scope, name)) if part(scope) && part(name) => Ok(()),
        _ => Err(format!("`{name}` isn't a name such as `@acme/chip`")),
    }
}

/// Ignores documentation and spacing. Anything else changes what one side may send.
fn fingerprint(text: &str) -> Result<u64> {
    fn strip(value: &mut serde_json::Value) {
        match value {
            serde_json::Value::Object(fields) => {
                fields.remove("doc");
                fields.values_mut().for_each(strip);
            }
            serde_json::Value::Array(items) => items.iter_mut().for_each(strip),
            _ => {}
        }
    }
    let mut value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    strip(&mut value);
    let hash = blake3::hash(value.to_string().as_bytes());
    let (head, _) = hash.as_bytes().split_at(8);
    let number = head.iter().fold(0, |sum, byte| sum << 8 | u64::from(*byte));
    // One bit less, so that it is the same positive number in Kotlin and Swift.
    Ok(number >> 1)
}

fn member(name: &str, taken: &mut BTreeSet<String>) -> Result<()> {
    // Authors write member names as bare table keys.
    const KEYWORDS: &[&str] = &[
        "and", "break", "do", "else", "elseif", "end", "false", "for", "function", "if", "in",
        "local", "nil", "not", "or", "repeat", "return", "then", "true", "until", "while",
    ];
    if KEYWORDS.contains(&name) {
        return Err(format!("`{name}` is a Luau keyword"));
    }
    word(name, taken)
}

fn word(name: &str, taken: &mut BTreeSet<String>) -> Result<()> {
    let valid = name.starts_with(|c: char| c.is_ascii_lowercase())
        && (name.chars()).all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if !valid {
        return Err(format!("`{name}` isn't a name such as `max_lines`"));
    }
    if !taken.insert(name.to_owned()) {
        return Err(format!("`{name}` is used twice"));
    }
    Ok(())
}

fn props(
    list: &[PropJson],
    names: &mut BTreeSet<String>,
    docs: &mut BTreeMap<String, String>,
    allow_handles: bool,
) -> Result<Vec<PropSpec>> {
    let mut props: Vec<PropSpec> = Vec::new();
    for prop in list {
        member(&prop.name, names)?;
        docs.insert(prop.name.clone(), prop.doc.clone());
        if prop.id == 0 || prop.id >= shared::FIRST {
            return Err(format!("`{}` needs an ID from 1 to 32767", prop.name));
        }
        if let Some(other) = props.iter().find(|other| other.id.0 == prop.id) {
            return Err(format!(
                "`{}` and `{}` both use ID {}",
                other.name, prop.name, prop.id
            ));
        }
        let kind = match (&prop.kind, &prop.provider, &prop.resource) {
            (KindJson::HandleTag, Some(provider), Some(resource)) => {
                validate_handle(provider, resource)
                    .map_err(|error| format!("`{}`: {error}", prop.name))?;
                Kind::Handle {
                    provider: Cow::Owned(provider.clone()),
                    resource: Cow::Owned(resource.clone()),
                }
            }
            (KindJson::HandleTag, _, _) => {
                return Err(format!(
                    "`{}`: handle prop requires `provider` and `resource`",
                    prop.name
                ));
            }
            (KindJson::Handle { provider, resource }, None, None) => {
                validate_handle(provider, resource)
                    .map_err(|error| format!("`{}`: {error}", prop.name))?;
                Kind::Handle {
                    provider: Cow::Owned(provider.clone()),
                    resource: Cow::Owned(resource.clone()),
                }
            }
            (KindJson::Handle { .. }, _, _) => {
                return Err(format!(
                    "`{}`: handle prop cannot set `provider` or `resource` both inside `type` and on the prop",
                    prop.name
                ));
            }
            (_, Some(_), _) | (_, _, Some(_)) => {
                return Err(format!(
                    "`{}`: `provider` and `resource` are only valid on `handle` props",
                    prop.name
                ));
            }
            (other, None, None) => kind(other)?,
        };
        if !allow_handles && matches!(kind, Kind::Handle { .. }) {
            return Err(format!("event payload `{}` cannot be a handle", prop.name));
        }
        let mut spec = PropSpec::new(prop.id, prop.name.clone(), kind);
        spec.required = prop.required;
        if let EffectJson::Paint = prop.effect {
            spec.effect = Effect::Paint;
        }
        if let Some(default) = &prop.default {
            if matches!(spec.kind, Kind::Handle { .. }) {
                return Err(format!("handle prop `{}` cannot have a default", prop.name));
            }
            if prop.required {
                return Err(format!("`{}` is required, so it has no default", prop.name));
            }
            let read = spec.kind.read(&value(default));
            let invalid = |reason| format!("the default of `{}` is invalid: {reason:?}", prop.name);
            spec.default = Some(read.map_err(invalid)?);
        }
        props.push(spec);
    }
    Ok(props)
}

fn kind(json: &KindJson) -> Result<Kind> {
    Ok(match json {
        KindJson::Bool => Kind::Bool,
        KindJson::String => Kind::Str,
        KindJson::Text => Kind::Text,
        KindJson::Color => Kind::Color,
        KindJson::HandleTag | KindJson::Handle { .. } => {
            unreachable!("handle props are resolved in props()")
        }
        KindJson::Choice(names) => {
            let mut taken = BTreeSet::new();
            for name in names {
                word(name, &mut taken)?;
            }
            if names.is_empty() {
                return Err("a choice needs at least one name".to_owned());
            }
            Kind::Choice(names.iter().cloned().map(Name::from).collect())
        }
        KindJson::Int { min, max } if min <= max => Kind::Int {
            min: *min,
            max: *max,
        },
        KindJson::Number { min, max } if min <= max => Kind::Number {
            min: *min,
            max: *max,
        },
        KindJson::Int { .. } | KindJson::Number { .. } => {
            return Err("min is greater than max".to_owned());
        }
        KindJson::Length {
            auto,
            percent,
            signed,
        } => Kind::Length {
            auto: *auto,
            percent: *percent,
            signed: *signed,
        },
    })
}

fn value(json: &serde_json::Value) -> Value {
    match json {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::Bool(value) => Value::Bool(*value),
        serde_json::Value::Number(value) => Value::Number(value.as_f64().unwrap_or(f64::NAN)),
        serde_json::Value::String(text) => Value::Str(text.clone()),
        serde_json::Value::Array(items) => Value::List(items.iter().map(value).collect()),
        serde_json::Value::Object(fields) => {
            Value::Record(fields.iter().map(|(k, v)| (k.clone(), value(v))).collect())
        }
    }
}

fn a11y_role(name: &str) -> Result<A11yRole> {
    Ok(match name {
        "none" => A11yRole::None,
        "text" => A11yRole::Text,
        "button" => A11yRole::Button,
        "image" => A11yRole::Image,
        "switch" => A11yRole::Switch,
        "slider" => A11yRole::Slider,
        "text_field" => A11yRole::TextField,
        "list" => A11yRole::List,
        _ => return Err(format!("no accessibility role is called `{name}`")),
    })
}

fn text_role(name: &str) -> Result<TextRole> {
    Ok(match name {
        "body" => TextRole::Body,
        "title" => TextRole::Title,
        "label" => TextRole::Label,
        "display" => TextRole::Display,
        "headline" => TextRole::Headline,
        _ => return Err(format!("no text role is called `{name}`")),
    })
}

fn is_text(kind: &Kind) -> bool {
    matches!(kind, Kind::Str | Kind::Text)
}

fn is_number(kind: &Kind) -> bool {
    matches!(kind, Kind::Number { .. })
}

fn is_int(kind: &Kind) -> bool {
    matches!(kind, Kind::Int { .. })
}

fn is_choice(kind: &Kind) -> bool {
    matches!(kind, Kind::Choice(_))
}

/// Looks up props that other parts of the descriptor name.
struct Find<'a>(&'a [PropSpec]);

impl Find<'_> {
    fn prop(&self, name: &str, what: &str, fits: fn(&Kind) -> bool) -> Result<&PropSpec> {
        let prop = self.0.iter().find(|prop| prop.name == name);
        let prop = prop.ok_or_else(|| format!("no prop is called `{name}`"))?;
        if fits(&prop.kind) {
            Ok(prop)
        } else {
            let found = prop.kind.describe();
            Err(format!("`{name}` is a {found}, but must be a {what}"))
        }
    }

    fn optional(
        &self,
        name: Option<&String>,
        what: &str,
        fits: fn(&Kind) -> bool,
    ) -> Result<Option<PropId>> {
        name.map(|name| self.prop(name, what, fits).map(|prop| prop.id))
            .transpose()
    }

    fn measure(&self, json: &MeasureJson) -> Result<Measure> {
        Ok(match json {
            MeasureJson::Container => Measure::Container,
            MeasureJson::Overlay => Measure::Overlay,
            MeasureJson::FramedContainer(frame) => {
                if frame.metric.trim().is_empty() {
                    return Err("a container frame metric name cannot be empty".to_owned());
                }
                let when = match &frame.when {
                    Some(FrameWhenJson::Prop(name)) => {
                        let prop = self.prop(name, "string or boolean", |kind| {
                            matches!(kind, Kind::Str | Kind::Bool)
                        })?;
                        if prop.effect != Effect::Geometry {
                            return Err(format!(
                                "`{name}` controls container chrome and must have geometry effect"
                            ));
                        }
                        Some(FrameWhen::Present(prop.id))
                    }
                    Some(FrameWhenJson::Delimited {
                        prop: name,
                        delimiters,
                    }) => {
                        let prop = self.prop(name, "string", |kind| matches!(kind, Kind::Str))?;
                        if prop.effect != Effect::Geometry {
                            return Err(format!(
                                "`{name}` controls container chrome and must have geometry effect"
                            ));
                        }
                        if delimiters.is_empty() {
                            return Err(
                                "delimited container frame requires at least one delimiter"
                                    .to_owned(),
                            );
                        }
                        let mut seen = BTreeSet::new();
                        for delimiter in delimiters {
                            if delimiter.is_empty() {
                                return Err("container frame delimiter cannot be empty".to_owned());
                            }
                            if !seen.insert(delimiter.as_str()) {
                                return Err(format!(
                                    "duplicate container frame delimiter `{delimiter}`"
                                ));
                            }
                        }
                        Some(FrameWhen::Delimited {
                            prop: prop.id,
                            delimiters: delimiters.iter().cloned().map(Name::from).collect(),
                        })
                    }
                    None => None,
                };
                let by = match &frame.by {
                    Some(name) => {
                        let prop = self.prop(name, "boolean or choice", |kind| {
                            matches!(kind, Kind::Bool | Kind::Choice(_))
                        })?;
                        if prop.effect != Effect::Geometry {
                            return Err(format!(
                                "`{name}` selects container chrome metrics and must have geometry effect"
                            ));
                        }
                        Some(prop.id)
                    }
                    None => None,
                };
                let edge_to_edge = match &frame.edge_to_edge {
                    Some(name) => {
                        let prop = self.prop(name, "boolean", |kind| matches!(kind, Kind::Bool))?;
                        if prop.effect != Effect::Geometry {
                            return Err(format!(
                                "`{name}` controls edge-to-edge layout and must have geometry effect"
                            ));
                        }
                        Some(prop.id)
                    }
                    None => None,
                };
                let visible = match &frame.visible {
                    Some(name) => {
                        let prop = self.prop(name, "boolean", |kind| matches!(kind, Kind::Bool))?;
                        if prop.effect != Effect::Geometry {
                            return Err(format!(
                                "`{name}` controls container chrome visibility and must have geometry effect"
                            ));
                        }
                        Some(prop.id)
                    }
                    None => None,
                };
                let refine = match &frame.refine {
                    Some(name) => {
                        let prop = self.prop(name, "choice", is_choice)?;
                        if prop.effect != Effect::Geometry {
                            return Err(format!(
                                "`{name}` refines container chrome metrics and must have geometry effect"
                            ));
                        }
                        Some(prop.id)
                    }
                    None => None,
                };
                let over = match &frame.over {
                    Some(name) => {
                        let prop = self.prop(name, "choice", is_choice)?;
                        if prop.effect != Effect::Geometry {
                            return Err(format!(
                                "`{name}` lets container chrome cover content and must have geometry effect"
                            ));
                        }
                        Some(prop.id)
                    }
                    None => None,
                };
                Measure::FramedContainer(ContainerFrame {
                    metric: frame.metric.clone().into(),
                    when,
                    by,
                    edge_to_edge,
                    visible,
                    refine,
                    over,
                })
            }
            MeasureJson::Fixed(fixed) => {
                let metric = fixed.metric();
                if metric.trim().is_empty() {
                    return Err("a fixed metric name cannot be empty".to_owned());
                }
                match (fixed.size(), fixed.by()) {
                    (Some(_), Some(_)) => {
                        return Err("a fixed size takes `size` or `by`, not both".to_owned());
                    }
                    (Some(prop_name), None) => {
                        let prop = self.prop(prop_name, "number", is_number)?;
                        Measure::FixedProp {
                            metric: metric.to_owned().into(),
                            size: prop.id,
                        }
                    }
                    (None, Some(prop_name)) => {
                        let prop = self.prop(prop_name, "choice", is_choice)?;
                        if prop.effect != Effect::Geometry {
                            return Err(format!(
                                "`{prop_name}` narrows a fixed size and must have geometry effect"
                            ));
                        }
                        Measure::FixedBy {
                            metric: metric.to_owned().into(),
                            by: prop.id,
                        }
                    }
                    (None, None) => Measure::Fixed(metric.to_owned().into()),
                }
            }
            MeasureJson::Scroll(scroll) => {
                let axis = self.prop(&scroll.axis, "choice", is_choice)?;
                let Kind::Choice(names) = &axis.kind else {
                    unreachable!("it was just checked")
                };
                if *names != ["vertical", "horizontal"] || axis.default.is_none() {
                    return Err(format!(
                        "`{}` must choose between `vertical` and `horizontal`, with a default",
                        scroll.axis
                    ));
                }
                Measure::Scroll { axis: axis.id }
            }
            MeasureJson::Island(estimate) => {
                let size = estimate.map(|size| (size.width, size.height));
                let fits = |size: f32| size.is_finite() && size >= 0.0;
                if size.is_some_and(|(width, height)| !fits(width) || !fits(height)) {
                    return Err("an estimate can't be negative".to_owned());
                }
                Measure::Island(size)
            }
            MeasureJson::Text(text) => Measure::Text(TextRecipe {
                text: self.prop(&text.text, "text", is_text)?.id,
                role: match &text.role {
                    RoleJson::Fixed(name) => RoleSource::Fixed(text_role(name)?),
                    RoleJson::Prop(name) => {
                        let prop = self.prop(name, "choice", is_choice)?;
                        if let Kind::Choice(names) = &prop.kind {
                            for name in names {
                                text_role(name)?;
                            }
                        }
                        if prop.default.is_none() {
                            return Err(format!("`{name}` needs a default"));
                        }
                        RoleSource::Prop(prop.id)
                    }
                },
                size: self.optional(text.size.as_ref(), "number", is_number)?,
                weight: self.optional(text.weight.as_ref(), "whole number", is_int)?,
                tracking: self.optional(text.tracking.as_ref(), "number", is_number)?,
                leading: self.optional(text.leading.as_ref(), "number", is_number)?,
                direction: self.optional(text.direction.as_ref(), "choice", is_choice)?,
                max_lines: self.optional(text.max_lines.as_ref(), "whole number", is_int)?,
                ellipsis: self.optional(text.ellipsis.as_ref(), "boolean", |kind| {
                    matches!(kind, Kind::Bool)
                })?,
                tabular_nums: self.optional(text.tabular_nums.as_ref(), "boolean", |kind| {
                    matches!(kind, Kind::Bool)
                })?,
                emphasized: self.optional(text.emphasized.as_ref(), "boolean", |kind| {
                    matches!(kind, Kind::Bool)
                })?,
                frame: match &text.frame {
                    Some(frame) => Some(Frame {
                        metric: frame.metric.clone().into(),
                        by: self.optional(frame.by.as_ref(), "choice", is_choice)?,
                        refine: match &frame.refine {
                            Some(name) => {
                                let prop = self.prop(name, "choice", is_choice)?;
                                if prop.effect != Effect::Geometry {
                                    return Err(format!(
                                        "`{name}` refines control metrics and must have geometry effect"
                                    ));
                                }
                                Some(prop.id)
                            }
                            None => None,
                        },
                        with: match &frame.with {
                            Some(name) => {
                                let prop = self.prop(name, "string or boolean", |kind| {
                                    matches!(kind, Kind::Str | Kind::Bool)
                                })?;
                                if prop.effect != Effect::Geometry {
                                    return Err(format!(
                                        "`{name}` selects control metrics and must have geometry effect"
                                    ));
                                }
                                Some(prop.id)
                            }
                            None => None,
                        },
                    }),
                    None => None,
                },
            }),
        })
    }

    fn variants(&self, json: &VariantsJson) -> Result<Variants> {
        let prop = self.prop(&json.prop, "choice", is_choice)?;
        let Kind::Choice(names) = &prop.kind else {
            unreachable!("`prop` accepts only choices here");
        };
        for name in json.fallbacks.iter().flat_map(|(from, to)| [from, to]) {
            if !names.iter().any(|known| known == name) {
                return Err(format!("`{name}` isn't a choice of `{}`", json.prop));
            }
        }
        Ok(Variants {
            prop: prop.id,
            fallbacks: (json.fallbacks.iter())
                .map(|(from, to)| (from.clone().into(), to.clone().into()))
                .collect(),
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ModuleDescriptorJson {
    module: String,
    version: String,
    #[serde(default)]
    doc: String,
    #[serde(default)]
    platforms: Vec<PlatformJson>,
    #[serde(default)]
    grants: Vec<String>,
    limits: Option<ModuleLimitsJson>,
    #[serde(default)]
    ops: Vec<ModuleOpJson>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ModuleLimitsJson {
    max_arg_bytes: Option<usize>,
    max_result_bytes: Option<usize>,
    max_queue_items: Option<usize>,
    max_queue_bytes: Option<usize>,
    default_timeout_ms: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ModuleOpJson {
    id: u16,
    name: String,
    mode: String,
    #[serde(default)]
    args: Option<BTreeMap<String, serde_json::Value>>,
    #[serde(default)]
    result: Option<serde_json::Value>,
    #[serde(default)]
    grants: Vec<String>,
    timeout_ms: Option<u64>,
    #[serde(default)]
    doc: String,
    #[serde(default)]
    example: Option<String>,
    /// The argument whose handle this is a method of.
    receiver: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ModuleFieldObjJson {
    #[serde(rename = "type")]
    kind: serde_json::Value,
    provider: Option<String>,
    resource: Option<String>,
    required: Option<bool>,
    optional: Option<bool>,
    #[serde(default)]
    doc: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ModuleHandleObjJson {
    provider: String,
    resource: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ModuleTypedHandleJson {
    #[serde(rename = "type")]
    kind: String,
    provider: String,
    resource: String,
}

pub(crate) fn pascal(name: &str) -> String {
    let mut out = String::new();
    for part in name.split(['_', '-']) {
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            out.push(first.to_ascii_uppercase());
            out.extend(chars);
        }
    }
    out
}

fn check_rust_name(name: &str, taken: &mut BTreeSet<String>) -> Result<()> {
    let ident = pascal(name);
    if !taken.insert(ident.clone()) {
        return Err(format!(
            "`{name}` generates the same Rust name `{ident}` as another entry"
        ));
    }
    Ok(())
}

/// Parses and validates a versioned module descriptor JSON.
pub fn parse_module(text: &str, scope: &str) -> Result<Module> {
    let json: ModuleDescriptorJson =
        serde_json::from_str(text).map_err(|error| error.to_string())?;
    qualified(&json.module)?;
    if matches!(
        json.module.split('/').next_back(),
        Some("self" | "super" | "crate")
    ) {
        return Err(format!("reserved Rust module name `{}`", json.module));
    }
    if json.module.split('/').next() != Some(scope) {
        return Err(format!("`{}` must be in {scope}", json.module));
    }
    validate_grants(&json.grants)?;
    let version = json.version.parse()?;
    let defaults = ModuleLimits::default();
    let limits = match json.limits {
        Some(raw) => ModuleLimits {
            max_arg_bytes: raw.max_arg_bytes.unwrap_or(defaults.max_arg_bytes),
            max_result_bytes: raw.max_result_bytes.unwrap_or(defaults.max_result_bytes),
            max_queue_items: raw.max_queue_items.unwrap_or(defaults.max_queue_items),
            max_queue_bytes: raw.max_queue_bytes.unwrap_or(defaults.max_queue_bytes),
            default_timeout_ms: raw
                .default_timeout_ms
                .unwrap_or(defaults.default_timeout_ms),
        },
        None => defaults,
    };
    if let Err(reason) = limits.validate() {
        return Err(format!("invalid limits: {reason}"));
    }

    let mut op_names = BTreeSet::new();
    let mut rust_names = BTreeSet::new();
    let mut op_ids: BTreeMap<u16, String> = BTreeMap::new();
    let mut op_specs = Vec::with_capacity(json.ops.len());
    let mut ops = Vec::with_capacity(json.ops.len());
    for raw in json.ops {
        if matches!(
            raw.name.as_str(),
            "self" | "super" | "crate" | "on_session_change"
        ) {
            return Err(format!("op `{}` is a reserved Rust name", raw.name));
        }
        member(&raw.name, &mut op_names)?;

        if raw.id == 0 {
            return Err(format!("op `{}`: ID must be at least 1", raw.name));
        }
        if let Some(other) = op_ids.insert(raw.id, raw.name.clone()) {
            return Err(format!(
                "ops `{other}` and `{}` both use op ID {}",
                raw.name, raw.id
            ));
        }
        let mode = match raw.mode.as_str() {
            "sync" => OpMode::Sync,
            "async" => OpMode::Async,
            "state" => OpMode::Stream(StreamMode::State),
            "ordered" => OpMode::Stream(StreamMode::Ordered),
            other => {
                return Err(format!(
                    "op `{}`: invalid mode `{other}` (expected sync, async, state, or ordered)",
                    raw.name
                ));
            }
        };
        if raw.timeout_ms == Some(0) {
            return Err(format!("op `{}`: timeout_ms must be positive", raw.name));
        }
        validate_grants(&raw.grants).map_err(|error| format!("op `{}`: {error}", raw.name))?;
        let args = match raw.args {
            Some(fields) => parse_module_fields(&fields)
                .map_err(|error| format!("op `{}` args: {error}", raw.name))?,
            None => Vec::new(),
        };
        let result = match raw.result {
            Some(value) => Some(
                parse_module_type(&value)
                    .map_err(|error| format!("op `{}` result: {error}", raw.name))?,
            ),
            None => None,
        };
        let prefix = pascal(&raw.name);
        let arg_name = format!("{prefix}Args");
        check_rust_name(&arg_name, &mut rust_names)?;
        check_field_names(&arg_name, &args, &mut rust_names)?;
        let result_name = format!("{prefix}Result");
        check_rust_name(&result_name, &mut rust_names)?;
        match &result {
            Some(ModuleType::Record(fields)) => {
                check_field_names(&result_name, fields, &mut rust_names)?
            }
            Some(kind @ (ModuleType::List(_) | ModuleType::Map(_) | ModuleType::Optional(_))) => {
                check_type_name(&format!("{result_name}Item"), kind, &mut rust_names)?
            }
            _ => {}
        }
        let mut op_spec = ModuleOpSpec::new(raw.id, raw.name.clone(), mode);
        if !raw.doc.is_empty() {
            op_spec = op_spec.doc(raw.doc);
        }
        for grant in raw.grants {
            op_spec = op_spec.grant(grant);
        }
        if let Some(timeout_ms) = raw.timeout_ms {
            op_spec = op_spec.timeout_ms(timeout_ms);
        }
        if let Some(arg) = raw.receiver {
            let resource = receiver_resource(&json.module, &arg, &args)
                .map_err(|error| format!("op `{}`: {error}", raw.name))?;
            check_rust_name(&format!("{prefix}MethodArgs"), &mut rust_names)?;
            op_spec = op_spec.receiver(arg, resource);
        }
        op_specs.push(op_spec.clone());
        ops.push(ModuleOp {
            spec: op_spec,
            args,
            result,
            example: raw.example,
        });
    }

    let runtime_platforms = if json.platforms.is_empty() {
        Vec::new()
    } else {
        json.platforms.iter().filter_map(|p| p.runtime()).collect()
    };
    let spec = ModuleSpec {
        name: json.module.into(),
        version,
        doc: json.doc,
        platforms: runtime_platforms,
        grants: json.grants,
        ops: op_specs,
        limits,
    };
    Ok(Module {
        spec,
        platforms: json.platforms,
        ops,
    })
}

/// The kind of handle that a method belongs to. A module publishes methods on its own only.
fn receiver_resource(module: &str, arg: &str, args: &[ModuleField]) -> Result<String> {
    let Some(field) = args.iter().find(|field| field.name == arg) else {
        return Err(format!("receiver `{arg}` isn't one of its arguments"));
    };
    let ModuleType::Handle { provider, resource } = &field.kind else {
        return Err(format!("receiver `{arg}` must be a handle"));
    };
    if !field.required {
        return Err(format!("receiver `{arg}` must be required"));
    }
    if provider != module {
        return Err(format!(
            "receiver `{arg}` is a handle of {provider}, which alone can add methods to it"
        ));
    }
    Ok(resource.clone())
}

// Nested type names share the operation's namespace. A field named a_b can
// collide with a nested field b under a.
fn check_field_names(
    prefix: &str,
    fields: &[ModuleField],
    taken: &mut BTreeSet<String>,
) -> Result<()> {
    for field in fields {
        check_type_name(
            &format!("{prefix}{}", pascal(&field.name)),
            &field.kind,
            taken,
        )?;
    }
    Ok(())
}

fn check_type_name(name: &str, kind: &ModuleType, taken: &mut BTreeSet<String>) -> Result<()> {
    match kind {
        ModuleType::List(inner) | ModuleType::Map(inner) | ModuleType::Optional(inner) => {
            check_type_name(name, inner, taken)
        }
        ModuleType::Record(fields) => {
            check_rust_name(name, taken)?;
            check_field_names(name, fields, taken)
        }
        ModuleType::Choice(_) => check_rust_name(name, taken),
        _ => Ok(()),
    }
}

fn parse_module_fields(fields: &BTreeMap<String, serde_json::Value>) -> Result<Vec<ModuleField>> {
    let mut taken = BTreeSet::new();
    let mut out = Vec::with_capacity(fields.len());
    for (name, raw) in fields {
        member(name, &mut taken)?;
        if matches!(name.as_str(), "self" | "super" | "crate") {
            return Err(format!("field `{name}` is a reserved Rust name"));
        }
        let (mut kind, mut required, doc) = if let Some(obj) = raw.as_object()
            && obj.contains_key("type")
        {
            let parsed: ModuleFieldObjJson = serde_json::from_value(raw.clone())
                .map_err(|error| format!("field `{name}`: {error}"))?;
            if let (Some(req), Some(opt)) = (parsed.required, parsed.optional)
                && req == opt
            {
                return Err(format!(
                    "field `{name}` sets conflicting `required` and `optional`"
                ));
            }
            let required = match (parsed.required, parsed.optional) {
                (Some(req), _) => req,
                (None, Some(opt)) => !opt,
                (None, None) => true,
            };
            let kind = if parsed.kind.as_str() == Some("handle") {
                let (Some(provider), Some(resource)) = (parsed.provider, parsed.resource) else {
                    return Err(format!(
                        "field `{name}`: handle type requires `provider` and `resource`"
                    ));
                };
                validate_handle(&provider, &resource)
                    .map_err(|error| format!("field `{name}`: {error}"))?;
                ModuleType::Handle { provider, resource }
            } else {
                if parsed.provider.is_some() || parsed.resource.is_some() {
                    return Err(format!(
                        "field `{name}`: `provider` and `resource` are only valid when `type` is `\"handle\"`"
                    ));
                }
                parse_module_type(&parsed.kind)
                    .map_err(|error| format!("field `{name}`: {error}"))?
            };
            (kind, required, parsed.doc)
        } else {
            let kind =
                parse_module_type(raw).map_err(|error| format!("field `{name}`: {error}"))?;
            (kind, true, String::new())
        };
        while let ModuleType::Optional(inner) = kind {
            required = false;
            kind = *inner;
        }
        out.push(ModuleField {
            name: name.clone(),
            kind,
            required,
            doc,
        });
    }
    Ok(out)
}

fn parse_module_type(value: &serde_json::Value) -> Result<ModuleType> {
    match value {
        serde_json::Value::String(name) => match name.as_str() {
            "null" | "unit" | "void" => Ok(ModuleType::Null),
            "bool" | "boolean" => Ok(ModuleType::Bool),
            "int" => Ok(ModuleType::Int),
            "number" => Ok(ModuleType::Number),
            "string" => Ok(ModuleType::String),
            "bytes" => Ok(ModuleType::Bytes),
            "any" | "value" => Ok(ModuleType::Any),
            "handle" => Err("handle type requires `provider` and `resource`".to_owned()),
            other => Err(format!("unknown type `{other}`")),
        },
        serde_json::Value::Object(map) if map.contains_key("type") => {
            let parsed: ModuleTypedHandleJson =
                serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
            if parsed.kind != "handle" {
                return Err(format!("unknown type `{}`", parsed.kind));
            }
            validate_handle(&parsed.provider, &parsed.resource)?;
            Ok(ModuleType::Handle {
                provider: parsed.provider,
                resource: parsed.resource,
            })
        }
        serde_json::Value::Object(map) if map.len() == 1 => {
            let (tag, inner) = map.iter().next().expect("checked length 1");
            match tag.as_str() {
                "handle" => {
                    let parsed: ModuleHandleObjJson =
                        serde_json::from_value(inner.clone()).map_err(|error| error.to_string())?;
                    validate_handle(&parsed.provider, &parsed.resource)?;
                    Ok(ModuleType::Handle {
                        provider: parsed.provider,
                        resource: parsed.resource,
                    })
                }
                "list" | "array" => Ok(ModuleType::List(Box::new(parse_module_type(inner)?))),
                "map" => Ok(ModuleType::Map(Box::new(parse_module_type(inner)?))),
                "optional" => {
                    let mut inner = parse_module_type(inner)?;
                    while let ModuleType::Optional(nested) = inner {
                        inner = *nested;
                    }
                    Ok(ModuleType::Optional(Box::new(inner)))
                }
                "choice" => {
                    let items = inner
                        .as_array()
                        .ok_or_else(|| "choice must be a list of strings".to_owned())?;
                    if items.is_empty() {
                        return Err("a choice needs at least one name".to_owned());
                    }
                    let mut taken = BTreeSet::new();
                    let mut names = Vec::with_capacity(items.len());
                    let mut rust_names = BTreeSet::new();
                    for item in items {
                        let name = item
                            .as_str()
                            .ok_or_else(|| "choice entries must be strings".to_owned())?;
                        word(name, &mut taken)?;
                        if pascal(name) == "Self" {
                            return Err(format!("choice `{name}` is a reserved Rust name"));
                        }
                        check_rust_name(name, &mut rust_names)?;
                        names.push(name.to_owned());
                    }
                    Ok(ModuleType::Choice(names))
                }
                "record" => {
                    let obj = inner
                        .as_object()
                        .ok_or_else(|| "record must be an object of fields".to_owned())?;
                    let ordered: BTreeMap<String, serde_json::Value> =
                        obj.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
                    Ok(ModuleType::Record(parse_module_fields(&ordered)?))
                }
                other => Err(format!("unknown type form `{other}`")),
            }
        }
        _ => Err("expected a type name or single-key type object".to_owned()),
    }
}
