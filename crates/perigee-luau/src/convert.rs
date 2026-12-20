//! Plain data in and out of Luau. Functions, objects and cycles never cross.

use mlua::{Lua, Value as LuaValue};
use perigee_types::{Env, Value, ValueBudget, ValueLimits};

/// What can't cross, without the value itself.
pub fn read(value: &LuaValue) -> Result<Value, &'static str> {
    read_with(value, ValueLimits::SCRIPT)
}

pub fn read_with(value: &LuaValue, limits: ValueLimits) -> Result<Value, &'static str> {
    let mut budget = limits.budget();
    read_at(value, 0, &mut budget)
}

fn read_at(
    value: &LuaValue,
    depth: usize,
    budget: &mut ValueBudget,
) -> Result<Value, &'static str> {
    budget
        .charge_entry()
        .map_err(|_| "it has too many entries")?;
    Ok(match value {
        LuaValue::Nil => Value::Null,
        LuaValue::Boolean(value) => Value::Bool(*value),
        LuaValue::Integer(value) => Value::Number(*value as f64),
        LuaValue::Number(value) => {
            let value = ValueBudget::check_number(*value)
                .map_err(|_| "it contains a number that isn't finite")?;
            Value::Number(value)
        }
        LuaValue::String(text) => {
            let bytes = text.as_bytes();
            budget
                .charge_bytes(bytes.len())
                .map_err(|_| "it is too large")?;
            let text = std::str::from_utf8(&bytes).map_err(|_| "its text isn't UTF-8")?;
            Value::Str(text.to_owned())
        }
        LuaValue::Table(table) => {
            budget
                .check_depth(depth)
                .map_err(|_| "it contains itself or nests too deeply")?;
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
                        let key_bytes = key.as_bytes();
                        budget
                            .charge_bytes(key_bytes.len())
                            .map_err(|_| "it is too large")?;
                        let key = std::str::from_utf8(&key_bytes)
                            .map_err(|_| "a name in it isn't UTF-8")?;
                        fields.insert(key.to_owned(), read_at(&value, depth + 1, budget)?);
                    }
                    // The array part comes first and in order.
                    LuaValue::Integer(key) if key == list.len() as i64 + 1 => {
                        list.push(read_at(&value, depth + 1, budget)?);
                    }
                    LuaValue::Number(key) if key == list.len() as f64 + 1.0 => {
                        list.push(read_at(&value, depth + 1, budget)?);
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
            logical(
                env.viewport_px
                    .0
                    .saturating_sub(insets.start)
                    .saturating_sub(insets.end),
            ),
        ),
        (
            "height",
            logical(
                env.viewport_px
                    .1
                    .saturating_sub(insets.top)
                    .saturating_sub(insets.bottom),
            ),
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

#[cfg(test)]
mod tests {
    use perigee_types::geometry::Edges;

    use super::*;

    #[test]
    fn dag_is_rejected_without_expanding() {
        let lua = Lua::new();
        let dag: LuaValue = lua
            .load(
                "local t = { 1, 2 }
                 for _ = 1, 15 do
                     t = { t, t }
                 end
                 return t",
            )
            .eval()
            .expect("valid Luau");
        let error = read(&dag).expect_err("DAG exceeds entry budget");
        assert!(error.contains("too many entries"), "{error}");
    }

    #[test]
    fn string_dag_is_rejected_by_byte_budget() {
        let lua = Lua::new();
        let dag: LuaValue = lua
            .load(
                "local s = string.rep('a', 4096)
                 local t = { s, s }
                 for _ = 1, 8 do
                     t = { t, t }
                 end
                 return t",
            )
            .eval()
            .expect("valid Luau");
        let error = read(&dag).expect_err("DAG exceeds byte budget");
        assert!(error.contains("too large"), "{error}");
    }

    #[test]
    fn non_finite_numbers_are_rejected() {
        let lua = Lua::new();
        for expr in ["0 / 0", "math.huge", "-math.huge"] {
            let value: LuaValue = lua.load(format!("return {expr}")).eval().expect("eval");
            let error = read(&value).expect_err("non-finite");
            assert!(error.contains("finite"), "{expr}: {error}");
        }
    }

    #[test]
    fn huge_insets_saturate_to_zero() {
        let env = Env {
            viewport_px: (100, 200),
            insets_px: Edges {
                start: i32::MAX,
                top: i32::MAX,
                end: i32::MAX,
                bottom: i32::MAX,
            },
            density: 2.0,
            ..Env::default()
        };
        let Value::Record(fields) = environment(&env) else {
            panic!("record");
        };
        assert_eq!(fields.get("width"), Some(&Value::Number(0.0)));
        assert_eq!(fields.get("height"), Some(&Value::Number(0.0)));
    }
}
