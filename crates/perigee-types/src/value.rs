//! Untyped values from scripts, and the typed values that props hold.

use std::collections::BTreeMap;
use std::fmt;

/// Bounds on untyped data crossing the wire or a script boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ValueLimits {
    /// Maximum container nesting depth.
    pub max_depth: usize,
    /// Maximum total values across the whole tree.
    pub max_entries: usize,
    /// Maximum total UTF-8 string bytes (string values and record keys) across the whole tree.
    pub max_bytes: usize,
}

/// Why an untyped value failed validation against [`ValueLimits`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueError {
    TooDeep,
    TooManyEntries,
    TooLarge,
    NotFinite,
}

impl fmt::Display for ValueError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooDeep => f.write_str("it contains itself or nests too deeply"),
            Self::TooManyEntries => f.write_str("it has too many entries"),
            Self::TooLarge => f.write_str("it is too large"),
            Self::NotFinite => f.write_str("it contains a number that isn't finite"),
        }
    }
}

impl std::error::Error for ValueError {}

impl ValueLimits {
    /// Default bounds for host data decoded from the wire.
    pub const WIRE: Self = Self {
        max_depth: 32,
        max_entries: 10_000,
        max_bytes: 2 * 1024 * 1024,
    };

    /// Default bounds for plain data read out of scripts.
    pub const SCRIPT: Self = Self {
        max_depth: 16,
        max_entries: 10_000,
        max_bytes: 256 * 1024,
    };

    pub const fn new(max_depth: usize, max_entries: usize, max_bytes: usize) -> Self {
        Self {
            max_depth,
            max_entries,
            max_bytes,
        }
    }

    pub const fn budget(self) -> ValueBudget {
        ValueBudget::new(self)
    }

    /// Checks a value already in memory against these limits, including finite numbers.
    pub fn check(self, value: &Value) -> Result<(), ValueError> {
        let mut budget = self.budget();
        check_value(value, 0, &mut budget)
    }
}

impl Default for ValueLimits {
    fn default() -> Self {
        Self::WIRE
    }
}

/// Tracks aggregate depth, entry count and string bytes while building or checking a [`Value`].
#[derive(Clone, Copy, Debug)]
pub struct ValueBudget {
    limits: ValueLimits,
    entries: usize,
    bytes: usize,
}

impl ValueBudget {
    pub const fn new(limits: ValueLimits) -> Self {
        Self {
            limits,
            entries: 0,
            bytes: 0,
        }
    }

    pub fn check_depth(&self, depth: usize) -> Result<(), ValueError> {
        if depth < self.limits.max_depth {
            Ok(())
        } else {
            Err(ValueError::TooDeep)
        }
    }

    pub fn charge_entry(&mut self) -> Result<(), ValueError> {
        let next = self
            .entries
            .checked_add(1)
            .ok_or(ValueError::TooManyEntries)?;
        if next > self.limits.max_entries {
            return Err(ValueError::TooManyEntries);
        }
        self.entries = next;
        Ok(())
    }

    pub fn charge_bytes(&mut self, len: usize) -> Result<(), ValueError> {
        let next = self.bytes.checked_add(len).ok_or(ValueError::TooLarge)?;
        if next > self.limits.max_bytes {
            return Err(ValueError::TooLarge);
        }
        self.bytes = next;
        Ok(())
    }

    pub fn check_number(value: f64) -> Result<f64, ValueError> {
        if value.is_finite() {
            Ok(value)
        } else {
            Err(ValueError::NotFinite)
        }
    }

    pub fn remaining_entries(&self) -> usize {
        self.limits.max_entries.saturating_sub(self.entries)
    }

    pub fn remaining_bytes(&self) -> usize {
        self.limits.max_bytes.saturating_sub(self.bytes)
    }
}

fn check_value(value: &Value, depth: usize, budget: &mut ValueBudget) -> Result<(), ValueError> {
    budget.charge_entry()?;
    match value {
        Value::Null | Value::Bool(_) => Ok(()),
        Value::Number(number) => ValueBudget::check_number(*number).map(|_| ()),
        Value::Str(text) => budget.charge_bytes(text.len()),
        Value::List(items) => {
            budget.check_depth(depth)?;
            for item in items {
                check_value(item, depth + 1, budget)?;
            }
            Ok(())
        }
        Value::Record(fields) => {
            budget.check_depth(depth)?;
            for (key, value) in fields {
                budget.charge_bytes(key.len())?;
                check_value(value, depth + 1, budget)?;
            }
            Ok(())
        }
    }
}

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
