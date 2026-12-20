//! Bounded JSON <-> [`perigee_types::Value`] conversion enforcing size, depth, entry,
//! and finite-number limits.

use std::collections::BTreeMap;

use perigee_types::{ModuleFault, Value};

/// Decodes a JSON string into a [`Value`], enforcing byte ceiling and nesting depth.
pub fn json_decode_bounded(
    text: &str,
    max_bytes: usize,
    max_depth: usize,
) -> Result<Value, ModuleFault> {
    if text.len() > max_bytes {
        return Err(ModuleFault::limit("JSON input exceeds max_json_bytes"));
    }
    let parsed: serde_json::Value = serde_json::from_str(text)
        .map_err(|_| ModuleFault::invalid_argument("malformed JSON input"))?;
    let mut entries = 0usize;
    let max_entries = (max_bytes / 2).max(1024);
    json_to_value(parsed, 0, max_depth, &mut entries, max_entries)
}

/// Encodes a [`Value`] into compact or pretty JSON, enforcing byte ceiling and nesting depth.
pub fn json_encode_bounded(
    value: &Value,
    pretty: bool,
    max_bytes: usize,
    max_depth: usize,
) -> Result<String, ModuleFault> {
    let json_val = value_to_json(value, 0, max_depth)?;
    let encoded = if pretty {
        serde_json::to_string_pretty(&json_val)
    } else {
        serde_json::to_string(&json_val)
    }
    .map_err(|_| ModuleFault::invalid_argument("failed to serialize JSON"))?;
    if encoded.len() > max_bytes {
        return Err(ModuleFault::limit("JSON output exceeds max_json_bytes"));
    }
    Ok(encoded)
}

fn json_to_value(
    val: serde_json::Value,
    depth: usize,
    max_depth: usize,
    entries: &mut usize,
    max_entries: usize,
) -> Result<Value, ModuleFault> {
    *entries += 1;
    if *entries > max_entries {
        return Err(ModuleFault::limit("JSON value has too many entries"));
    }
    match val {
        serde_json::Value::Null => Ok(Value::Null),
        serde_json::Value::Bool(b) => Ok(Value::Bool(b)),
        serde_json::Value::Number(n) => {
            let f = n
                .as_f64()
                .ok_or_else(|| ModuleFault::invalid_argument("JSON number out of f64 range"))?;
            if !f.is_finite() {
                return Err(ModuleFault::invalid_argument("JSON number is not finite"));
            }
            Ok(Value::Number(f))
        }
        serde_json::Value::String(s) => Ok(Value::Str(s)),
        serde_json::Value::Array(items) => {
            if depth >= max_depth {
                return Err(ModuleFault::limit("JSON exceeds max_json_depth"));
            }
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(json_to_value(
                    item,
                    depth + 1,
                    max_depth,
                    entries,
                    max_entries,
                )?);
            }
            Ok(Value::List(out))
        }
        serde_json::Value::Object(map) => {
            if depth >= max_depth {
                return Err(ModuleFault::limit("JSON exceeds max_json_depth"));
            }
            let mut out = BTreeMap::new();
            for (k, v) in map {
                out.insert(
                    k,
                    json_to_value(v, depth + 1, max_depth, entries, max_entries)?,
                );
            }
            Ok(Value::Record(out))
        }
    }
}

fn value_to_json(
    val: &Value,
    depth: usize,
    max_depth: usize,
) -> Result<serde_json::Value, ModuleFault> {
    match val {
        Value::Null => Ok(serde_json::Value::Null),
        Value::Bool(b) => Ok(serde_json::Value::Bool(*b)),
        Value::Number(n) => {
            if !n.is_finite() {
                return Err(ModuleFault::invalid_argument(
                    "non-finite number cannot be encoded as JSON",
                ));
            }
            // Emit exact integers without trailing `.0` when lossless in i64 range.
            if n.fract() == 0.0 && *n >= -9_007_199_254_740_992.0 && *n <= 9_007_199_254_740_992.0 {
                Ok(serde_json::Value::Number(serde_json::Number::from(
                    *n as i64,
                )))
            } else {
                serde_json::Number::from_f64(*n)
                    .map(serde_json::Value::Number)
                    .ok_or_else(|| ModuleFault::invalid_argument("invalid JSON number"))
            }
        }
        Value::Str(s) => Ok(serde_json::Value::String(s.clone())),
        Value::Handle(_) => Err(ModuleFault::invalid_argument(
            "opaque handles cannot be encoded as JSON",
        )),
        Value::List(items) => {
            if depth >= max_depth {
                return Err(ModuleFault::limit("JSON exceeds max_json_depth"));
            }
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(value_to_json(item, depth + 1, max_depth)?);
            }
            Ok(serde_json::Value::Array(out))
        }
        Value::Record(fields) => {
            if depth >= max_depth {
                return Err(ModuleFault::limit("JSON exceeds max_json_depth"));
            }
            let mut out = serde_json::Map::with_capacity(fields.len());
            for (k, v) in fields {
                out.insert(k.clone(), value_to_json(v, depth + 1, max_depth)?);
            }
            Ok(serde_json::Value::Object(out))
        }
    }
}
