//! Plain data in and out of Luau. Functions, objects and cycles never cross.
//!
//! Opaque [`HandleRef`] tokens cross only as sealed [`SealedHandle`] userdata and are accepted
//! back into Rust exclusively on explicitly allowed boundaries (`Host::set` and
//! `Host::call_module`).

use mlua::{Lua, MetaMethod, MultiValue, UserData, UserDataMethods, Value as LuaValue};
use perigee_types::schema::{Kind, MAX_TEXT};
use perigee_types::value::{Color, ColorPart, ColorRole, Length, Palette, Space};
use perigee_types::{Env, HandleRef, PropValue, Value, ValueBudget, ValueLimits};

const OPAQUE_HANDLE_ERROR: &str =
    "handles are opaque and cannot be inspected, concatenated, serialized, or printed";

/// Sealed opaque handle exposed to Luau.
///
/// Scripts may store handles, compare them for equality (`==`), pass them back to allowed host
/// boundaries, and call the methods that the module behind them published. They cannot inspect,
/// mutate, iterate, concatenate, or print them, and a name that isn't published fails like any
/// other look inside.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SealedHandle(pub HandleRef);

impl UserData for SealedHandle {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        let opaque = || Err::<LuaValue, _>(mlua::Error::runtime(OPAQUE_HANDLE_ERROR));
        methods.add_meta_method(MetaMethod::Index, |lua, this, name: LuaValue| {
            match crate::methods::find(lua, this.0.kind_hash, &name)? {
                LuaValue::Nil => Err(mlua::Error::runtime(OPAQUE_HANDLE_ERROR)),
                method => Ok(method),
            }
        });
        methods.add_meta_function(
            MetaMethod::NewIndex,
            move |_, _: (LuaValue, LuaValue, LuaValue)| opaque(),
        );
        methods.add_meta_function(MetaMethod::Concat, move |_, _: (LuaValue, LuaValue)| {
            opaque()
        });
        methods.add_meta_function(MetaMethod::ToString, move |_, _: LuaValue| {
            Err::<String, _>(mlua::Error::runtime(OPAQUE_HANDLE_ERROR))
        });
        methods.add_meta_function(MetaMethod::Iter, move |_, _: LuaValue| opaque());
        methods.add_meta_function(MetaMethod::Len, move |_, _: LuaValue| opaque());
        methods.add_meta_function(MetaMethod::Call, move |_, _: MultiValue| opaque());
        methods.add_meta_function(MetaMethod::Lt, move |_, _: (LuaValue, LuaValue)| {
            Err::<bool, _>(mlua::Error::runtime(OPAQUE_HANDLE_ERROR))
        });
        methods.add_meta_function(MetaMethod::Le, move |_, _: (LuaValue, LuaValue)| {
            Err::<bool, _>(mlua::Error::runtime(OPAQUE_HANDLE_ERROR))
        });
        methods.add_meta_function(MetaMethod::Eq, |_, (a, b): (LuaValue, LuaValue)| {
            let (LuaValue::UserData(a), LuaValue::UserData(b)) = (a, b) else {
                return Ok(false);
            };
            let (Ok(a), Ok(b)) = (a.borrow::<SealedHandle>(), b.borrow::<SealedHandle>()) else {
                return Ok(false);
            };
            Ok(a.0 == b.0)
        });
    }
}

/// Reads plain data out of Luau, rejecting embedded handles.
#[cfg(test)]
pub fn read_plain(value: &LuaValue) -> Result<Value, &'static str> {
    read_with(value, ValueLimits::SCRIPT)
}

/// Reads a value out of Luau on a boundary that permits [`SealedHandle`] tokens
/// (`Host::set` prop values and `Host::call_module` arguments).
pub fn read_allowing_handles(value: &LuaValue) -> Result<Value, &'static str> {
    read_with_handles(value, ValueLimits::SCRIPT, true)
}

/// Reads plain data out of Luau under custom [`ValueLimits`], rejecting embedded handles.
pub fn read_with(value: &LuaValue, limits: ValueLimits) -> Result<Value, &'static str> {
    read_with_handles(value, limits, false)
}

pub fn read_with_handles(
    value: &LuaValue,
    limits: ValueLimits,
    allow_handles: bool,
) -> Result<Value, &'static str> {
    let mut budget = limits.budget();
    read_at(value, 0, &mut budget, allow_handles)
}

fn read_at(
    value: &LuaValue,
    depth: usize,
    budget: &mut ValueBudget,
    allow_handles: bool,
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
        LuaValue::Buffer(buf) => {
            let bytes = buf.to_vec();
            budget
                .charge_bytes(bytes.len())
                .map_err(|_| "it is too large")?;
            Value::Bytes(bytes)
        }
        LuaValue::Table(table) => {
            budget
                .check_depth(depth)
                .map_err(|_| "it contains itself or nests too deeply")?;
            if table.metatable().is_some() {
                return Err("it contains a table with a metatable");
            }
            let length = table.raw_len();
            let mut list = if length > 0 {
                Vec::with_capacity(length.min(4096))
            } else {
                Vec::new()
            };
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
                        fields.insert(
                            key.to_owned(),
                            read_at(&value, depth + 1, budget, allow_handles)?,
                        );
                    }
                    // The array part comes first and in order.
                    LuaValue::Integer(key) if key == list.len() as i64 + 1 => {
                        list.push(read_at(&value, depth + 1, budget, allow_handles)?);
                    }
                    LuaValue::Number(key) if key == list.len() as f64 + 1.0 => {
                        list.push(read_at(&value, depth + 1, budget, allow_handles)?);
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
        LuaValue::UserData(ud) => {
            if let Ok(handle) = ud.borrow::<SealedHandle>() {
                if allow_handles {
                    Value::Handle(handle.0)
                } else {
                    return Err("handles cannot cross this boundary");
                }
            } else {
                return Err("it contains something that isn't plain data");
            }
        }
        LuaValue::Function(_) => return Err("it contains a function"),
        _ => return Err("it contains something that isn't plain data"),
    })
}

/// Adds the handle that a method was called on to the method's other arguments.
pub fn with_receiver(args: Value, field: String, handle: &LuaValue) -> Result<Value, String> {
    let handle = match handle {
        LuaValue::UserData(handle) => handle.borrow::<SealedHandle>().ok(),
        _ => None,
    };
    let Some(handle) = handle else {
        return Err("a method is called on its handle, with a colon".to_owned());
    };
    let mut fields = match args {
        Value::Null => Default::default(),
        Value::Record(fields) => fields,
        _ => return Err("a method takes its arguments in a table with names".to_owned()),
    };
    if fields.contains_key(&field) {
        return Err(format!(
            "the method already takes `{field}` from its handle"
        ));
    }
    fields.insert(field, Value::Handle(handle.0));
    Ok(Value::Record(fields))
}

/// Decodes common [`PropValue`] kinds directly from a [`LuaValue`] without allocating an
/// intermediate [`Value`] tree or [`BTreeMap`]. Returns `None` for any complex, handle, or
/// invalid value so the caller can fall back to the full validation and error-formatting path.
pub fn read_prop_fast(value: &LuaValue, kind: &Kind) -> Option<PropValue> {
    let prop = match (kind, value) {
        (Kind::Bool, LuaValue::Boolean(b)) => PropValue::Bool(*b),
        (Kind::Int { .. }, LuaValue::Integer(n)) => PropValue::Int(i32::try_from(*n).ok()?),
        (Kind::Int { .. }, LuaValue::Number(n)) => {
            if !n.is_finite()
                || n.fract() != 0.0
                || *n < f64::from(i32::MIN)
                || *n > f64::from(i32::MAX)
            {
                return None;
            }
            PropValue::Int(*n as i32)
        }
        (Kind::Number { .. }, LuaValue::Integer(n)) => PropValue::Number(*n as f64),
        (Kind::Number { .. }, LuaValue::Number(n)) => {
            if !n.is_finite() {
                return None;
            }
            PropValue::Number(*n)
        }
        (Kind::Str | Kind::Text, LuaValue::String(text)) => {
            let bytes = text.as_bytes();
            if bytes.len() > MAX_TEXT {
                return None;
            }
            let text = std::str::from_utf8(&bytes).ok()?;
            PropValue::Str(text.to_owned())
        }
        (Kind::Choice(names), LuaValue::String(text)) => {
            let bytes = text.as_bytes();
            let index = names.iter().position(|name| name.as_bytes() == &*bytes)?;
            PropValue::Choice(index as u16)
        }
        (Kind::Length { .. }, LuaValue::Integer(n)) => PropValue::Length(Length::Fixed(*n as f64)),
        (Kind::Length { .. }, LuaValue::Number(n)) => {
            if !n.is_finite() {
                return None;
            }
            PropValue::Length(Length::Fixed(*n))
        }
        (Kind::Length { .. }, LuaValue::String(text)) => {
            let bytes = text.as_bytes();
            let s = std::str::from_utf8(&bytes).ok()?;
            if s == "auto" {
                PropValue::Length(Length::Auto)
            } else {
                let pct: f64 = s.strip_suffix('%')?.parse().ok()?;
                if !pct.is_finite() {
                    return None;
                }
                PropValue::Length(Length::Percent(pct))
            }
        }
        (Kind::Length { .. }, LuaValue::Table(table)) => {
            if table.metatable().is_some() || table.raw_len() != 0 {
                return None;
            }
            PropValue::Length(Length::Space(read_space_fast(table)?))
        }
        (Kind::Color, LuaValue::Table(table)) => {
            if table.metatable().is_some() || table.raw_len() != 0 {
                return None;
            }
            PropValue::Color(read_color_fast(table)?)
        }
        _ => return None,
    };
    kind.check(&prop).ok()?;
    Some(prop)
}

fn read_space_fast(table: &mlua::Table) -> Option<Space> {
    let mut is_space = false;
    let mut found: Option<Space> = None;
    for pair in table.pairs::<LuaValue, LuaValue>() {
        let (LuaValue::String(k), LuaValue::String(v)) = pair.ok()? else {
            return None;
        };
        let kb = k.as_bytes();
        let vb = v.as_bytes();
        if &*kb == b"kind" {
            if &*vb != b"space" {
                return None;
            }
            is_space = true;
        } else if &*kb == b"id" {
            let id = std::str::from_utf8(&vb).ok()?;
            found = Space::ALL
                .iter()
                .find_map(|(name, space, _)| (*name == id).then_some(*space));
            found?;
        } else {
            return None;
        }
    }
    if is_space { found } else { None }
}

fn read_hex_fast(bytes: &[u8]) -> Option<u32> {
    let digits = bytes.strip_prefix(b"#")?;
    if digits.len() != 6 && digits.len() != 8 {
        return None;
    }
    let mut val = 0u32;
    for &b in digits {
        let nib = match b {
            b'0'..=b'9' => (b - b'0') as u32,
            b'a'..=b'f' => (b - b'a' + 10) as u32,
            b'A'..=b'F' => (b - b'A' + 10) as u32,
            _ => return None,
        };
        val = (val << 4) | nib;
    }
    Some(if digits.len() == 6 {
        0xFF00_0000 | val
    } else {
        (val >> 8) | ((val & 0xFF) << 24)
    })
}

fn read_color_fast(table: &mlua::Table) -> Option<Color> {
    let mut is_color = false;
    let mut role: Option<ColorRole> = None;
    let mut part: Option<ColorPart> = None;
    let mut light: Option<u32> = None;
    let mut dark: Option<u32> = None;
    let mut light_contrast: Option<u32> = None;
    let mut dark_contrast: Option<u32> = None;
    for pair in table.pairs::<LuaValue, LuaValue>() {
        let (LuaValue::String(k), v) = pair.ok()? else {
            return None;
        };
        if v.is_nil() {
            continue;
        }
        let LuaValue::String(v) = v else {
            return None;
        };
        let kb = k.as_bytes();
        let vb = v.as_bytes();
        match &*kb {
            b"kind" => {
                if &*vb != b"color" {
                    return None;
                }
                is_color = true;
            }
            b"role" => {
                let name = std::str::from_utf8(&vb).ok()?;
                role = ColorRole::ALL
                    .iter()
                    .find_map(|(known, r)| (*known == name).then_some(*r));
                role?;
            }
            b"part" => {
                part = match &*vb {
                    b"fill" => Some(ColorPart::Fill),
                    b"ink" => Some(ColorPart::Ink),
                    _ => return None,
                };
            }
            b"light" => light = Some(read_hex_fast(&vb)?),
            b"dark" => dark = Some(read_hex_fast(&vb)?),
            b"light_contrast" => light_contrast = Some(read_hex_fast(&vb)?),
            b"dark_contrast" => dark_contrast = Some(read_hex_fast(&vb)?),
            _ => return None,
        }
    }
    if !is_color {
        return None;
    }
    if let Some(role) = role {
        if light.is_some() || dark.is_some() || light_contrast.is_some() || dark_contrast.is_some()
        {
            return None;
        }
        return Some(Color::Role(role, part?));
    }
    if part.is_some() {
        return None;
    }
    let light = light?;
    let dark = dark?;
    Some(Color::Literal(Palette {
        light,
        dark,
        light_contrast: light_contrast.unwrap_or(light),
        dark_contrast: dark_contrast.unwrap_or(dark),
    }))
}

// With a heap limit, mlua's Table::raw_set creates two temporary C closures
// per write. Function::call reuses the builtin and mlua's protected error handler.
pub(crate) struct RawSet(pub mlua::Function);
use perigee_types::wire::{Scalar, ValueVisitor, WireError, WireInput};

struct Direct<'a, 'lua> {
    lua: &'lua Lua,
    raw: Option<mlua::Function>,
    keys: Option<std::collections::HashMap<&'a str, mlua::String>>,
}
struct ConversionError(mlua::Error);
impl From<WireError> for ConversionError {
    fn from(e: WireError) -> Self {
        Self(mlua::Error::runtime(e.to_string()))
    }
}
impl From<mlua::Error> for ConversionError {
    fn from(e: mlua::Error) -> Self {
        Self(e)
    }
}
impl<'a> ValueVisitor<'a> for Direct<'a, '_> {
    type Error = ConversionError;
    type Item = LuaValue;
    fn scalar(&mut self, s: Scalar<'a>) -> Result<LuaValue, ConversionError> {
        Ok(match s {
            Scalar::Null => LuaValue::Nil,
            Scalar::Number(n) => LuaValue::Number(n),
            Scalar::Bool(b) => LuaValue::Boolean(b),
            Scalar::Str(s) => LuaValue::String(self.lua.create_string(s)?),
            Scalar::Bytes(b) => LuaValue::Buffer(self.lua.create_buffer(b)?),
        })
    }
    fn start(&mut self, record: bool, count: usize) -> Result<LuaValue, ConversionError> {
        if !record && count >= 4 && self.keys.is_none() {
            self.keys = Some(std::collections::HashMap::with_capacity(8));
        }
        let (array, hash) = if record { (0, count) } else { (count, 0) };
        Ok(LuaValue::Table(
            self.lua.create_table_with_capacity(array, hash)?,
        ))
    }
    fn put(
        &mut self,
        target: &mut LuaValue,
        key: Option<&'a str>,
        index: usize,
        item: LuaValue,
    ) -> Result<(), ConversionError> {
        let table = target.as_table().expect("container");
        let raw = self.raw.as_ref();
        match (key, &mut self.keys) {
            (None, _) => set_field(raw, table, index + 1, item)?,
            (Some(name), None) => set_field(raw, table, name, item)?,
            (Some(name), Some(cache)) => {
                let key = if let Some(k) = cache.get(name) {
                    k.clone()
                } else {
                    let k = self.lua.create_string(name)?;
                    if cache.len() < 256 {
                        cache.insert(name, k.clone());
                    }
                    k
                };
                set_field(raw, table, key, item)?;
            }
        }
        Ok(())
    }
    fn finish(&mut self, target: &LuaValue) {
        target.as_table().expect("container").set_readonly(true);
    }
}
pub(crate) fn write_wire(lua: &Lua, input: &WireInput) -> mlua::Result<LuaValue> {
    let raw = lua.app_data_ref::<RawSet>().map(|f| f.0.clone());
    input
        .visit(&mut Direct {
            lua,
            raw,
            keys: None,
        })
        .map_err(|e| e.0)
}

fn set_field(
    set: Option<&mlua::Function>,
    table: &mlua::Table,
    key: impl mlua::IntoLua,
    value: LuaValue,
) -> mlua::Result<()> {
    match set {
        Some(set) => set.call((table, key, value)),
        None => table.raw_set(key, value),
    }
}

/// Frozen, because several readers share it.
pub fn write(lua: &Lua, value: &Value) -> mlua::Result<LuaValue> {
    let mut keys = None;
    let raw_set = lua.app_data_ref::<RawSet>().map(|f| f.0.clone());
    write_with_keys(lua, value, &mut keys, raw_set.as_ref())
}

fn write_with_keys<'a>(
    lua: &Lua,
    value: &'a Value,
    keys: &mut Option<std::collections::HashMap<&'a str, mlua::String>>,
    raw_set: Option<&mlua::Function>,
) -> mlua::Result<LuaValue> {
    Ok(match value {
        Value::Null => LuaValue::Nil,
        Value::Bool(value) => LuaValue::Boolean(*value),
        Value::Number(value) => LuaValue::Number(*value),
        Value::Str(text) => LuaValue::String(lua.create_string(text)?),
        Value::Bytes(bytes) => LuaValue::Buffer(lua.create_buffer(bytes)?),
        Value::Handle(href) => LuaValue::UserData(lua.create_userdata(SealedHandle(*href))?),
        Value::List(items) => {
            if items.len() >= 4 && keys.is_none() {
                *keys = Some(std::collections::HashMap::with_capacity(8));
            }
            let table = lua.create_table_with_capacity(items.len(), 0)?;
            for (at, item) in items.iter().enumerate() {
                set_field(
                    raw_set,
                    &table,
                    at + 1,
                    write_with_keys(lua, item, keys, raw_set)?,
                )?;
            }
            table.set_readonly(true);
            LuaValue::Table(table)
        }
        Value::Record(fields) => {
            let table = lua.create_table_with_capacity(0, fields.len())?;
            if keys.is_some() {
                for (name, value) in fields {
                    let key = {
                        let cache = keys.as_mut().expect("checked above");
                        if let Some(cached) = cache.get(name.as_str()) {
                            cached.clone()
                        } else {
                            let created = lua.create_string(name.as_str())?;
                            cache.insert(name.as_str(), created.clone());
                            created
                        }
                    };
                    set_field(
                        raw_set,
                        &table,
                        key,
                        write_with_keys(lua, value, keys, raw_set)?,
                    )?;
                }
            } else {
                for (name, value) in fields {
                    set_field(
                        raw_set,
                        &table,
                        name.as_str(),
                        write_with_keys(lua, value, keys, raw_set)?,
                    )?;
                }
            }
            table.set_readonly(true);
            LuaValue::Table(table)
        }
    })
}

/// The parts of the environment that scripts can read. `lua/std/env.luau` expects these names.
pub fn environment(
    env: &Env,
    system_density: f32,
    display_scale: f32,
    platform: perigee_types::schema::Platform,
) -> Value {
    use perigee_types::env::{AppState, Contrast};

    let insets = &env.insets_px;
    let logical = |px: i32| Value::Number(f64::from(px.max(0)) / f64::from(env.density.max(0.1)));
    let smallest_px = env.viewport_px.0.min(env.viewport_px.1).max(0);
    let smallest_width = f64::from(smallest_px) / f64::from(system_density.max(0.1));
    let contrast = match env.contrast {
        Contrast::Standard => "standard",
        Contrast::Medium => "medium",
        Contrast::High => "high",
    };
    let app_state = match env.app_state {
        AppState::Active => "active",
        AppState::Background => "background",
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
        ("viewport_width", logical(env.viewport_px.0)),
        ("viewport_height", logical(env.viewport_px.1)),
        ("smallest_width", Value::Number(smallest_width)),
        ("platform", platform.name().into()),
        ("display_scale", Value::Number(f64::from(display_scale))),
        (
            "insets",
            Value::record([
                ("top", logical(insets.top)),
                ("bottom", logical(insets.bottom)),
                ("start", logical(insets.start)),
                ("end", logical(insets.end)),
            ]),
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
        ("dark", Value::Bool(env.dark)),
        (
            "color_scheme",
            (if env.dark { "dark" } else { "light" }).into(),
        ),
        (
            "app_version",
            Value::record([
                ("name", env.app_version_name.as_str().into()),
                ("build", env.app_version_build.as_str().into()),
            ]),
        ),
        ("app_state", app_state.into()),
        ("is_24_hour", Value::Bool(env.is_24_hour)),
    ])
}

#[cfg(test)]
mod tests {
    use perigee_types::geometry::Edges;

    use super::*;

    #[test]
    fn bulk_conversion_limits_temporary_heap_and_freezes_nested_records() {
        let sandbox = crate::sandbox::Sandbox::new(
            8 << 20,
            1000,
            1000,
            std::sync::Arc::new(perigee_test::ManualClock::ticking(1)),
        )
        .unwrap();
        let rows = Value::List(
            (0..200)
                .map(|i| {
                    Value::record([
                        ("id", Value::Number(i as f64)),
                        ("label", Value::Str("row".into())),
                        ("missing", Value::Null),
                    ])
                })
                .collect(),
        );
        sandbox
            .enter(|lua| {
                lua.gc_collect()?;
                lua.gc_stop();
                let before = lua.used_memory();
                let result = write(lua, &rows)?;
                let allocated = lua.used_memory() - before;
                lua.gc_restart();

                let list = result.as_table().unwrap();
                assert!(list.is_readonly());
                let last: mlua::Table = list.raw_get(200)?;
                assert!(last.is_readonly());
                assert_eq!(last.raw_get::<i32>("id")?, 199);
                assert!(last.raw_get::<LuaValue>("missing")?.is_nil());
                assert_eq!(last.raw_get::<String>("label")?, "row");
                assert!(allocated < 112 * 1024, "allocated {allocated}");
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn numeric_fields_are_read_in_index_order() {
        let lua = Lua::new();
        let table = lua.create_table_with_capacity(0, 16).unwrap();
        for key in [3, 2, 1] {
            table.raw_set(key, key).unwrap();
        }
        let value = LuaValue::Table(table.clone());
        assert_eq!(
            read_plain(&value).unwrap(),
            Value::List(vec![
                Value::Number(1.0),
                Value::Number(2.0),
                Value::Number(3.0)
            ])
        );
        table.raw_set(2, LuaValue::Nil).unwrap();
        assert!(read_plain(&value).is_err());
    }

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
        let error = read_plain(&dag).expect_err("DAG exceeds entry budget");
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
        let error = read_plain(&dag).expect_err("DAG exceeds byte budget");
        assert!(error.contains("too large"), "{error}");
    }

    #[test]
    fn non_finite_numbers_are_rejected() {
        let lua = Lua::new();
        for expr in ["0 / 0", "math.huge", "-math.huge"] {
            let value: LuaValue = lua.load(format!("return {expr}")).eval().expect("eval");
            let error = read_plain(&value).expect_err("non-finite");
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
        let Value::Record(fields) =
            environment(&env, 2.0, 1.0, perigee_types::schema::Platform::Android)
        else {
            panic!("record");
        };
        assert_eq!(fields.get("width"), Some(&Value::Number(0.0)));
        assert_eq!(fields.get("height"), Some(&Value::Number(0.0)));
        assert_eq!(fields.get("smallest_width"), Some(&Value::Number(50.0)));
        assert_eq!(fields.get("platform"), Some(&Value::Str("android".into())));
    }

    #[test]
    fn sealed_handle_is_opaque_and_supports_equality_only() {
        let lua = Lua::new();
        let h1 = HandleRef {
            slot: 7,
            generation: 42,
            kind_hash: 0x1234_5678_9abc_def0,
        };
        let h2 = HandleRef {
            slot: 8,
            generation: 42,
            kind_hash: 0x1234_5678_9abc_def0,
        };
        let globals = lua.globals();
        globals
            .set("h1", write(&lua, &Value::Handle(h1)).expect("write h1"))
            .expect("set h1");
        globals
            .set(
                "h1_copy",
                write(&lua, &Value::Handle(h1)).expect("write h1_copy"),
            )
            .expect("set h1_copy");
        globals
            .set("h2", write(&lua, &Value::Handle(h2)).expect("write h2"))
            .expect("set h2");

        // Equality works without exposing internals (even across distinct userdata instances).
        lua.load(
            "assert(h1 == h1)
             assert(h1 == h1_copy)
             assert(not rawequal(h1, h1_copy))
             assert(h1 ~= h2)
             assert(h1 ~= nil)
             assert(h1 ~= 7)
             assert(h1 ~= 'handle')
             assert(h1 ~= {})
             assert(getmetatable(h1) == false)",
        )
        .exec()
        .expect("equality and locked metatable");

        // Every inspection, printing, iteration, mutation, ordering, and call operation fails.
        for expr in [
            "return h1.slot",
            "return h1['slot']",
            "return h1.generation",
            "return h1.kind_hash",
            "h1.slot = 1",
            "return h1 .. 'x'",
            "return 'x' .. h1",
            "return tostring(h1)",
            "return `{h1}`",
            "return #h1",
            "return h1()",
            "return h1:inspect()",
            "return pairs(h1)",
            "for _ in h1 do end",
            "return h1 < h2",
            "return h1 <= h2",
            "return h1 < 1",
            "return setmetatable(h1, {})",
        ] {
            let err = lua
                .load(expr)
                .exec()
                .expect_err(&format!("expected opaque handle error for `{expr}`"));
            let text = err.to_string();
            assert!(
                !text.contains("42") && !text.contains("123456789abcdef0"),
                "error leaked handle internals for `{expr}`: {text}"
            );
        }
    }

    #[test]
    fn read_plain_rejects_handles_and_read_allowing_handles_accepts_and_charges_budget() {
        let lua = Lua::new();
        let href = HandleRef {
            slot: 3,
            generation: 99,
            kind_hash: 0xdead_beef,
        };
        let lua_handle = write(&lua, &Value::Handle(href)).expect("write handle");

        // Plain-data conversion rejects top-level and nested handles.
        let err = read_plain(&lua_handle).expect_err("plain rejects top-level handle");
        assert_eq!(err, "handles cannot cross this boundary");

        let globals = lua.globals();
        globals.set("h", lua_handle.clone()).expect("set h");
        let nested: LuaValue = lua
            .load("return { controller = h, items = { 1, h } }")
            .eval()
            .expect("nested");
        let err = read_plain(&nested).expect_err("plain rejects nested handle");
        assert_eq!(err, "handles cannot cross this boundary");

        // Allowed boundary preserves exact HandleRef at top-level and inside tables/lists.
        assert_eq!(read_allowing_handles(&lua_handle), Ok(Value::Handle(href)));
        let parsed = read_allowing_handles(&nested).expect("allowed boundary accepts nested");
        assert_eq!(
            parsed,
            Value::record([
                ("controller", Value::Handle(href)),
                (
                    "items",
                    Value::List(vec![Value::Number(1.0), Value::Handle(href)])
                ),
            ])
        );

        // Handles charge 1 entry against ValueBudget (table=1 + 2 handles=3 > max_entries=2).
        let pair: LuaValue = lua.load("return { h, h }").eval().expect("pair");
        let tight = ValueLimits::new(16, 2, 1024);
        let err = read_with_handles(&pair, tight, true).expect_err("entry budget exceeded");
        assert!(err.contains("too many entries"), "{err}");
        let exact = ValueLimits::new(16, 3, 1024);
        assert_eq!(
            read_with_handles(&pair, exact, true),
            Ok(Value::List(vec![Value::Handle(href), Value::Handle(href)]))
        );
    }

    #[test]
    fn buffer_roundtrips_as_value_bytes_and_charges_budget() {
        let lua = Lua::new();
        let raw = vec![0x00, 0x01, 0x7f, 0x80, 0xfe, 0xff];
        let lua_val = write(&lua, &Value::Bytes(raw.clone())).expect("write bytes");
        assert_eq!(read_plain(&lua_val), Ok(Value::Bytes(raw.clone())));

        let tight = ValueLimits::new(4, 4, 4);
        assert_eq!(read_with(&lua_val, tight), Err("it is too large"));
    }
}

#[cfg(test)]
mod direct_tests {
    use super::*;
    use perigee_types::wire::WireInput;
    #[test]
    fn direct_roundtrip() {
        let lua = Lua::new();
        let row = Value::record([
            ("a", Value::Str("é".into())),
            ("b", Value::Bytes(vec![0, 255])),
            ("c", Value::Number(2.5)),
            ("d", Value::Bool(true)),
        ]);
        let value = Value::List(vec![row; 5]);
        let bytes = value.encode();
        for n in 0..bytes.len() {
            assert!(WireInput::new(bytes[..n].to_vec()).is_err());
        }
        let input = WireInput::new(bytes).unwrap();
        let out = write_wire(&lua, &input).unwrap();
        let table = out.as_table().unwrap();
        assert!(table.is_readonly());
        assert!(table.get::<mlua::Table>(1).unwrap().is_readonly());
        assert_eq!(read_plain(&out).unwrap(), value);
    }
}
