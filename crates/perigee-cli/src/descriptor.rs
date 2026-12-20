//! Component descriptors, from JSON to a checked `ComponentSpec`.

use std::collections::{BTreeMap, BTreeSet};

use perigee_types::schema::{
    A11yRole, A11ySpec, ChildRule, ComponentSpec, Effect, EventSpec, Frame, Kind, Measure, Name,
    Platform, PropSpec, RoleSource, TextRecipe, TextRole, Variants,
};
use perigee_types::shared::{self, Group};
use perigee_types::{EventId, EventSet, PropId, Value};
use serde::Deserialize;

use crate::Result;

/// A component, with what only the generator needs.
pub struct Component {
    /// The Luau constructor, such as `Button`.
    pub luau: String,
    pub doc: String,
    pub spec: ComponentSpec,
    /// Notes for authors, keyed by prop or event name.
    pub docs: BTreeMap<String, String>,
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

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlatformJson {
    Android,
    Ios,
}

impl From<PlatformJson> for Platform {
    fn from(platform: PlatformJson) -> Self {
        match platform {
            PlatformJson::Android => Self::Android,
            PlatformJson::Ios => Self::Ios,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum MeasureJson {
    Container,
    Scroll(ScrollJson),
    Text(Box<TextJson>),
    Fixed(String),
    Island(IslandJson),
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

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum KindJson {
    Bool,
    String,
    Text,
    Color,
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
        #[serde(default)]
        auto: bool,
        #[serde(default)]
        percent: bool,
        #[serde(default)]
        signed: bool,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EventJson {
    id: u8,
    name: String,
    #[serde(default)]
    payload: Vec<PropJson>,
    #[serde(default)]
    positional: bool,
    #[serde(default)]
    doc: String,
}

/// Fails with the reason alone. The caller knows the file.
pub fn parse(text: &str, scope: &str, platforms: &[Platform]) -> Result<Component> {
    let json: Descriptor = serde_json::from_str(text).map_err(|error| error.to_string())?;
    qualified(&json.component)?;
    if json.component.split('/').next() != Some(scope) {
        return Err(format!("`{}` must be in {scope}", json.component));
    }
    let letters = |text: &str| text.chars().all(|c| c.is_ascii_alphanumeric());
    if !json.luau.starts_with(|c: char| c.is_ascii_uppercase()) || !letters(&json.luau) {
        return Err(format!("`{}` isn't a constructor name", json.luau));
    }
    let mut docs = BTreeMap::new();
    let mut names = BTreeSet::from(["style".to_owned(), "a11y".to_owned()]);
    let props = props(&json.props, &mut names, &mut docs)?;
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
            payload: self::props(&event.payload, &mut BTreeSet::new(), &mut BTreeMap::new())?,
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
        platforms: match json.platforms {
            Some(listed) => listed.into_iter().map(Platform::from).collect(),
            None => platforms.to_vec(),
        },
        behaviors: json.behaviors.into_iter().map(Name::from).collect(),
        variants,
        props,
        events,
    };
    Ok(Component {
        luau: json.luau,
        doc: json.doc,
        spec,
        docs,
    })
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
        let mut spec = PropSpec::new(prop.id, prop.name.clone(), kind(&prop.kind)?);
        spec.required = prop.required;
        if let EffectJson::Paint = prop.effect {
            spec.effect = Effect::Paint;
        }
        if let Some(default) = &prop.default {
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
            MeasureJson::Fixed(metric) => Measure::Fixed(metric.clone().into()),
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
            MeasureJson::Island(island) => {
                let size = island.estimate.map(|size| (size.width, size.height));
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
                frame: match &text.frame {
                    Some(frame) => Some(Frame {
                        metric: frame.metric.clone().into(),
                        by: self.optional(frame.by.as_ref(), "choice", is_choice)?,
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
