//! Plain data in and out of Luau. Functions, objects and cycles never cross.

use mlua::{Lua, Value as LuaValue};
use perigee_types::{Env, Value};

const MAX_DEPTH: usize = 16;

/// What can't cross, without the value itself.
pub fn read(value: &LuaValue) -> Result<Value, &'static str> {
    read_at(value, 0)
}

fn read_at(value: &LuaValue, depth: usize) -> Result<Value, &'static str> {
    if depth > MAX_DEPTH {
        return Err("it contains itself or nests too deeply");
    }
    Ok(match value {
        LuaValue::Nil => Value::Null,
        LuaValue::Boolean(value) => Value::Bool(*value),
        LuaValue::Integer(value) => Value::Number(*value as f64),
        LuaValue::Number(value) => Value::Number(*value),
        LuaValue::String(text) => {
            let text = text.to_str().map_err(|_| "its text isn't UTF-8")?;
            Value::Str(text.to_owned())
        }
        LuaValue::Table(table) => {
            if table.metatable().is_some() {
                return Err("it contains a table with a metatable");
            }
            let length = table.raw_len();
            let mut list = Vec::new();
            let mut fields = std::collections::BTreeMap::new();
            for pair in table.pairs::<LuaValue, LuaValue>() {
                let (key, value) = pair.map_err(|_| "its fields can't be read")?;
                match key {
                    LuaValue::String(key) if length == 0 => {
                        let key = key.to_str().map_err(|_| "a name in it isn't UTF-8")?;
                        fields.insert(key.to_owned(), read_at(&value, depth + 1)?);
                    }
                    // The array part comes first and in order.
                    LuaValue::Integer(key) if key == list.len() as i64 + 1 => {
                        list.push(read_at(&value, depth + 1)?);
                    }
                    LuaValue::Number(key) if key == list.len() as f64 + 1.0 => {
                        list.push(read_at(&value, depth + 1)?);
                    }
                    _ => return Err("it mixes a list with named fields, or has gaps"),
                }
            }
            if length > 0 {
                Value::List(list)
            } else {
                Value::Record(fields)
            }
        }
        LuaValue::Function(_) => return Err("it contains a function"),
        _ => return Err("it contains something that isn't plain data"),
    })
}

/// Frozen, because several readers share it.
pub fn write(lua: &Lua, value: &Value) -> mlua::Result<LuaValue> {
    Ok(match value {
        Value::Null => LuaValue::Nil,
        Value::Bool(value) => LuaValue::Boolean(*value),
        Value::Number(value) => LuaValue::Number(*value),
        Value::Str(text) => LuaValue::String(lua.create_string(text)?),
        Value::List(items) => {
            let table = lua.create_table_with_capacity(items.len(), 0)?;
            for (at, item) in items.iter().enumerate() {
                table.raw_set(at + 1, write(lua, item)?)?;
            }
            table.set_readonly(true);
            LuaValue::Table(table)
        }
        Value::Record(fields) => {
            let table = lua.create_table_with_capacity(0, fields.len())?;
            for (name, value) in fields {
                table.raw_set(name.as_str(), write(lua, value)?)?;
            }
            table.set_readonly(true);
            LuaValue::Table(table)
        }
    })
}

/// The parts of the environment that scripts can read. `lua/std/env.luau` expects these names.
pub fn environment(env: &Env) -> Value {
    use perigee_types::env::Contrast;

    let insets = &env.insets_px;
    let logical = |px: i32| Value::Number(f64::from(px.max(0)) / f64::from(env.density.max(0.1)));
    let contrast = match env.contrast {
        Contrast::Standard => "standard",
        Contrast::Medium => "medium",
        Contrast::High => "high",
    };
    Value::record([
        (
            "width",
            logical(env.viewport_px.0 - insets.start - insets.end),
        ),
        (
            "height",
            logical(env.viewport_px.1 - insets.top - insets.bottom),
        ),
        ("font_scale", Value::Number(f64::from(env.font_scale))),
        ("locale", env.locale.as_str().into()),
        ("rtl", Value::Bool(env.rtl)),
        ("contrast", contrast.into()),
        ("reduced_motion", Value::Bool(env.reduced_motion)),
        (
            "reduced_transparency",
            Value::Bool(env.reduced_transparency),
        ),
        (
            "differentiate_without_color",
            Value::Bool(env.differentiate_without_color),
        ),
    ])
}
