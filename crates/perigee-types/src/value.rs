//! Untyped values from scripts, and the typed values that props hold.

use std::collections::BTreeMap;

/// What can cross between a script and Rust. It never holds a function or a VM reference.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Number(f64),
    Str(String),
    List(Vec<Value>),
    Record(BTreeMap<String, Value>),
}

impl Value {
    /// Builds a record from its fields.
    pub fn record<const N: usize>(fields: [(&str, Value); N]) -> Self {
        Self::Record(fields.map(|(name, value)| (name.to_owned(), value)).into())
    }

    pub fn type_name(&self) -> &'static str {
        match self {
            Self::Null => "nil",
            Self::Bool(_) => "boolean",
            Self::Number(_) => "number",
            Self::Str(_) => "string",
            Self::List(_) => "list",
            Self::Record(_) => "table",
        }
    }
}

impl From<&str> for Value {
    fn from(text: &str) -> Self {
        Self::Str(text.to_owned())
    }
}

/// A palette entry that always has a background and its readable foreground.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ColorRole {
    Surface = 1,
    Accent = 2,
    Critical = 3,
}

impl ColorRole {
    pub const ALL: [(&'static str, Self); 3] = [
        ("surface", Self::Surface),
        ("accent", Self::Accent),
        ("critical", Self::Critical),
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ColorPart {
    Fill = 1,
    Ink = 2,
}

/// One colour for each appearance, as `0xAARRGGBB`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub light: u32,
    pub dark: u32,
    pub light_contrast: u32,
    pub dark_contrast: u32,
}

/// A role stays a name until the renderer draws it, so a new palette changes no node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Color {
    Role(ColorRole, ColorPart),
    Literal(Palette),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Space {
    Xs = 1,
    Sm = 2,
    Md = 3,
    Lg = 4,
    Xl = 5,
}

impl Space {
    pub const ALL: [(&'static str, Self, f32); 5] = [
        ("xs", Self::Xs, 4.0),
        ("sm", Self::Sm, 8.0),
        ("md", Self::Md, 12.0),
        ("lg", Self::Lg, 16.0),
        ("xl", Self::Xl, 24.0),
    ];

    /// In logical units. Layout resolves it, so a renderer never needs to.
    pub fn logical(self) -> f32 {
        let found = Self::ALL.iter().find(|(_, space, _)| *space == self);
        found.map_or(0.0, |(_, _, size)| *size)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Length {
    Auto,
    /// Logical units.
    Fixed(f64),
    /// Of the parent, where 100 is all of it.
    Percent(f64),
    Space(Space),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Span {
    pub text: String,
    pub size: Option<f64>,
    pub weight: Option<u16>,
    pub italic: bool,
    pub color: Option<Color>,
}

/// The pairs that one `Theme` replaces. Roles inside them refer to the enclosing scope, so a
/// cycle can't be written.
pub type Scope = BTreeMap<ColorRole, (Color, Color)>;

/// A prop that passed validation.
#[derive(Clone, Debug, PartialEq)]
pub enum PropValue {
    Bool(bool),
    Int(i32),
    Number(f64),
    Str(String),
    /// Position in the descriptor's list of choices.
    Choice(u16),
    Color(Color),
    Length(Length),
    Spans(Vec<Span>),
    /// Outermost first. An empty scope still counts, because it can gain entries later.
    Scopes(Vec<Scope>),
}
