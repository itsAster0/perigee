//! Reads rows straight out of JSON text, without a tree in between.

use std::fmt;

use perigee_sdk::CancelFlag;
use perigee_types::ModuleFault;
use serde::de::{DeserializeSeed, Deserializer, Error, IgnoredAny, MapAccess, SeqAccess, Visitor};

use crate::rows::{Cell, Draft, FieldKind};

pub struct Shape {
    /// Sorted.
    pub names: Vec<String>,
    pub kinds: Vec<FieldKind>,
}

const CANCELLED: &str = "loading was cancelled";

/// The rows of the array at `path`, such as `data.items`.
pub fn rows(
    text: &str,
    path: Option<&str>,
    shape: &Shape,
    cancel: &CancelFlag,
) -> Result<Vec<Draft>, ModuleFault> {
    let path: Vec<&str> = path.map_or_else(Vec::new, |path| path.split('.').collect());
    let mut json = serde_json::Deserializer::from_str(text);
    let at = At {
        path: &path,
        shape,
        cancel,
    };
    let found = at.deserialize(&mut json).and_then(|rows| {
        json.end()?;
        Ok(rows)
    });
    match found {
        Ok(Some(rows)) => Ok(rows),
        Ok(None) => Err(ModuleFault::invalid_argument(
            "the JSON has nothing at `path`",
        )),
        Err(_) if cancel.is_cancelled() => Err(ModuleFault::cancelled(CANCELLED)),
        Err(_) => Err(ModuleFault::invalid_argument(
            "the JSON isn't a list of rows with these fields",
        )),
    }
}

struct At<'a> {
    path: &'a [&'a str],
    shape: &'a Shape,
    cancel: &'a CancelFlag,
}

impl<'de> DeserializeSeed<'de> for At<'_> {
    type Value = Option<Vec<Draft>>;

    fn deserialize<D: Deserializer<'de>>(self, json: D) -> Result<Self::Value, D::Error> {
        if self.path.is_empty() {
            json.deserialize_seq(self)
        } else {
            json.deserialize_map(self)
        }
    }
}

impl<'de> Visitor<'de> for At<'_> {
    type Value = Option<Vec<Draft>>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a list of rows")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut rows = Vec::new();
        while let Some(row) = seq.next_element_seed(Row(self.shape))? {
            if rows.len() % 256 == 0 && self.cancel.is_cancelled() {
                return Err(A::Error::custom(CANCELLED));
            }
            rows.push(row);
        }
        Ok(Some(rows))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut found = None;
        while let Some(name) = map.next_key::<String>()? {
            if name == self.path[0] {
                found = map.next_value_seed(At {
                    path: &self.path[1..],
                    ..self
                })?;
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(found)
    }
}

struct Row<'a>(&'a Shape);

impl<'de> DeserializeSeed<'de> for Row<'_> {
    type Value = Draft;

    fn deserialize<D: Deserializer<'de>>(self, json: D) -> Result<Draft, D::Error> {
        json.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for Row<'_> {
    type Value = Draft;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a row")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Draft, A::Error> {
        let mut draft = vec![None; self.0.names.len()];
        while let Some(at) = map.next_key_seed(Name(self.0))? {
            match at {
                Some(at) => draft[at] = Some(map.next_value_seed(self.0.kinds[at])?),
                None => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(draft)
    }
}

/// Which column a name is, without a copy of the name.
struct Name<'a>(&'a Shape);

impl<'de> DeserializeSeed<'de> for Name<'_> {
    type Value = Option<usize>;

    fn deserialize<D: Deserializer<'de>>(self, json: D) -> Result<Self::Value, D::Error> {
        json.deserialize_identifier(self)
    }
}

impl Visitor<'_> for Name<'_> {
    type Value = Option<usize>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a name")
    }

    fn visit_str<E: Error>(self, name: &str) -> Result<Self::Value, E> {
        Ok((self.0.names)
            .binary_search_by(|known| known.as_str().cmp(name))
            .ok())
    }
}

impl<'de> DeserializeSeed<'de> for FieldKind {
    type Value = Cell;

    fn deserialize<D: Deserializer<'de>>(self, json: D) -> Result<Cell, D::Error> {
        json.deserialize_any(self)
    }
}

impl Visitor<'_> for FieldKind {
    type Value = Cell;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a value of the field's type")
    }

    fn visit_unit<E: Error>(self) -> Result<Cell, E> {
        Ok(Cell::Null)
    }

    fn visit_bool<E: Error>(self, value: bool) -> Result<Cell, E> {
        match self {
            Self::Boolean => Ok(Cell::Bool(value)),
            _ => Err(E::invalid_type(serde::de::Unexpected::Bool(value), &self)),
        }
    }

    fn visit_i64<E: Error>(self, value: i64) -> Result<Cell, E> {
        self.visit_f64(value as f64)
    }

    fn visit_u64<E: Error>(self, value: u64) -> Result<Cell, E> {
        self.visit_f64(value as f64)
    }

    fn visit_f64<E: Error>(self, value: f64) -> Result<Cell, E> {
        match self {
            Self::Number if value.is_finite() => Ok(Cell::Number(value)),
            _ => Err(E::custom("not a number field")),
        }
    }

    fn visit_str<E: Error>(self, value: &str) -> Result<Cell, E> {
        match self {
            Self::String => Ok(Cell::Str(value.into())),
            _ => Err(E::custom("not a text field")),
        }
    }
}
