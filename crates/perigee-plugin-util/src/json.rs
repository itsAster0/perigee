//! Bounded JSON <-> [`perigee_types::Value`] conversion with cooperative worker cancellation and
//! path projection (`json_pick`) so packs materialize only the subtrees they need.

use std::collections::BTreeMap;

use perigee_sdk::CancelFlag;
use perigee_types::{ModuleFault, Value};

const MAX_PICK_PATHS: usize = 256;

/// Decodes a JSON string into a [`Value`], enforcing byte ceiling and nesting depth.
pub fn json_decode_bounded(
    text: &str,
    max_bytes: usize,
    max_depth: usize,
) -> Result<Value, ModuleFault> {
    json_decode_cancellable(text, None, max_bytes, max_depth, None)
}

/// Decodes a JSON string and projects only the requested dot/wildcard paths (`"user.name"`,
/// `"items.*.id"`, `"items.0.title"`) into a [`Value`], skipping unrequested subtrees.
pub fn json_pick_bounded(
    text: &str,
    paths: &[String],
    max_bytes: usize,
    max_depth: usize,
) -> Result<Value, ModuleFault> {
    json_decode_cancellable(text, Some(paths), max_bytes, max_depth, None)
}

/// Decodes (and optionally projects) JSON with cooperative cancellation checks for worker threads.
pub fn json_decode_cancellable(
    text: &str,
    paths: Option<&[String]>,
    max_bytes: usize,
    max_depth: usize,
    cancel: Option<&CancelFlag>,
) -> Result<Value, ModuleFault> {
    check_cancel(cancel)?;
    if text.len() > max_bytes {
        return Err(ModuleFault::limit("JSON input exceeds max_json_bytes"));
    }
    let trie = match paths {
        Some(paths) => Some(PathTrie::compile(paths, max_depth)?),
        None => None,
    };
    let parsed: serde_json::Value = serde_json::from_str(text)
        .map_err(|_| ModuleFault::invalid_argument("malformed JSON input"))?;
    check_cancel(cancel)?;

    let mut entries = 0usize;
    let max_entries = (max_bytes / 2).max(1024);
    match trie {
        Some(trie) => project_json(
            &parsed,
            &trie,
            0,
            max_depth,
            &mut entries,
            max_entries,
            cancel,
        )
        .map(|opt| opt.unwrap_or(Value::Null)),
        None => json_to_value(parsed, 0, max_depth, &mut entries, max_entries, cancel),
    }
}

/// Encodes a [`Value`] into compact or pretty JSON, enforcing byte ceiling and nesting depth.
pub fn json_encode_bounded(
    value: &Value,
    pretty: bool,
    max_bytes: usize,
    max_depth: usize,
) -> Result<String, ModuleFault> {
    json_encode_cancellable(value, pretty, max_bytes, max_depth, None)
}

/// Encodes a [`Value`] into JSON with cooperative cancellation checks for worker threads.
pub fn json_encode_cancellable(
    value: &Value,
    pretty: bool,
    max_bytes: usize,
    max_depth: usize,
    cancel: Option<&CancelFlag>,
) -> Result<String, ModuleFault> {
    check_cancel(cancel)?;
    let mut visited = 0usize;
    let json_val = value_to_json(value, 0, max_depth, &mut visited, cancel)?;
    check_cancel(cancel)?;
    let encoded = if pretty {
        serde_json::to_string_pretty(&json_val)
    } else {
        serde_json::to_string(&json_val)
    }
    .map_err(|_| ModuleFault::invalid_argument("failed to serialize JSON"))?;
    check_cancel(cancel)?;
    if encoded.len() > max_bytes {
        return Err(ModuleFault::limit("JSON output exceeds max_json_bytes"));
    }
    Ok(encoded)
}

fn check_cancel(cancel: Option<&CancelFlag>) -> Result<(), ModuleFault> {
    if cancel.is_some_and(CancelFlag::is_cancelled) {
        return Err(ModuleFault::cancelled("JSON task cancelled"));
    }
    Ok(())
}

#[derive(Default)]
struct PathTrie {
    /// If true, keep the entire subtree rooted at this node.
    keep_all: bool,
    /// Named object fields (or stringified array index) -> child trie.
    fields: BTreeMap<String, PathTrie>,
    /// Wildcard `*` applied to every array element or object value -> child trie.
    wildcard: Option<Box<PathTrie>>,
}

impl PathTrie {
    fn compile(paths: &[String], max_depth: usize) -> Result<Self, ModuleFault> {
        if paths.len() > MAX_PICK_PATHS {
            return Err(ModuleFault::limit("json_pick exceeds maximum path count"));
        }
        let mut root = Self::default();
        for path in paths {
            let trimmed = path.trim();
            if trimmed.is_empty() {
                return Err(ModuleFault::invalid_argument(
                    "json_pick path cannot be empty",
                ));
            }
            if trimmed == "*" || trimmed == "$" {
                root.keep_all = true;
                continue;
            }
            let segments: Vec<&str> = trimmed.split('.').collect();
            if segments.len() > max_depth {
                return Err(ModuleFault::limit("json_pick path exceeds max_json_depth"));
            }
            if segments.iter().any(|s| s.is_empty()) {
                return Err(ModuleFault::invalid_argument(
                    "json_pick path contains empty segment",
                ));
            }
            root.insert(&segments);
        }
        Ok(root)
    }

    fn insert(&mut self, segments: &[&str]) {
        if self.keep_all {
            return;
        }
        let Some((&head, tail)) = segments.split_first() else {
            self.keep_all = true;
            return;
        };
        if head == "*" {
            let child = self
                .wildcard
                .get_or_insert_with(|| Box::new(Self::default()));
            child.insert(tail);
        } else {
            let child = self.fields.entry(head.to_owned()).or_default();
            child.insert(tail);
        }
    }
}

fn project_json(
    val: &serde_json::Value,
    trie: &PathTrie,
    depth: usize,
    max_depth: usize,
    entries: &mut usize,
    max_entries: usize,
    cancel: Option<&CancelFlag>,
) -> Result<Option<Value>, ModuleFault> {
    if (*entries).is_multiple_of(64) {
        check_cancel(cancel)?;
    }
    if trie.keep_all {
        return json_ref_to_value(val, depth, max_depth, entries, max_entries, cancel).map(Some);
    }
    match val {
        serde_json::Value::Object(map) => {
            if depth >= max_depth {
                return Err(ModuleFault::limit("JSON exceeds max_json_depth"));
            }
            let mut out = BTreeMap::new();
            if let Some(wild) = trie.wildcard.as_deref() {
                for (k, v) in map {
                    let child_trie = trie.fields.get(k);
                    if let Some(projected) = project_with_optional_wildcard(
                        v,
                        child_trie,
                        Some(wild),
                        depth + 1,
                        max_depth,
                        entries,
                        max_entries,
                        cancel,
                    )? {
                        out.insert(k.clone(), projected);
                    }
                }
            } else {
                for (field, child_trie) in &trie.fields {
                    if let Some(v) = map.get(field)
                        && let Some(projected) = project_json(
                            v,
                            child_trie,
                            depth + 1,
                            max_depth,
                            entries,
                            max_entries,
                            cancel,
                        )?
                    {
                        out.insert(field.clone(), projected);
                    }
                }
            }
            if out.is_empty() {
                Ok(None)
            } else {
                *entries += 1;
                if *entries > max_entries {
                    return Err(ModuleFault::limit("JSON value has too many entries"));
                }
                Ok(Some(Value::Record(out)))
            }
        }
        serde_json::Value::Array(items) => {
            if depth >= max_depth {
                return Err(ModuleFault::limit("JSON exceeds max_json_depth"));
            }
            if let Some(wild) = trie.wildcard.as_deref() {
                let mut out = Vec::with_capacity(items.len());
                for (idx, item) in items.iter().enumerate() {
                    let specific = trie.fields.get(&idx.to_string());
                    let projected = project_with_optional_wildcard(
                        item,
                        specific,
                        Some(wild),
                        depth + 1,
                        max_depth,
                        entries,
                        max_entries,
                        cancel,
                    )?;
                    out.push(projected.unwrap_or(Value::Null));
                }
                *entries += 1;
                if *entries > max_entries {
                    return Err(ModuleFault::limit("JSON value has too many entries"));
                }
                Ok(Some(Value::List(out)))
            } else {
                // Specific numeric indices requested (e.g. `items.0.id`, `items.2.name`).
                let mut indexed: Vec<(usize, Value)> = Vec::new();
                for (seg, child_trie) in &trie.fields {
                    let Ok(idx) = seg.parse::<usize>() else {
                        continue;
                    };
                    if let Some(item) = items.get(idx)
                        && let Some(projected) = project_json(
                            item,
                            child_trie,
                            depth + 1,
                            max_depth,
                            entries,
                            max_entries,
                            cancel,
                        )?
                    {
                        indexed.push((idx, projected));
                    }
                }
                if indexed.is_empty() {
                    return Ok(None);
                }
                indexed.sort_by_key(|(idx, _)| *idx);
                *entries += 1;
                if *entries > max_entries {
                    return Err(ModuleFault::limit("JSON value has too many entries"));
                }
                Ok(Some(Value::List(
                    indexed.into_iter().map(|(_, v)| v).collect(),
                )))
            }
        }
        _ => Ok(None),
    }
}

#[allow(clippy::too_many_arguments)]
fn project_with_optional_wildcard(
    val: &serde_json::Value,
    specific: Option<&PathTrie>,
    wildcard: Option<&PathTrie>,
    depth: usize,
    max_depth: usize,
    entries: &mut usize,
    max_entries: usize,
    cancel: Option<&CancelFlag>,
) -> Result<Option<Value>, ModuleFault> {
    match (specific, wildcard) {
        (Some(s), Some(w)) => {
            let a = project_json(val, s, depth, max_depth, entries, max_entries, cancel)?;
            let b = project_json(val, w, depth, max_depth, entries, max_entries, cancel)?;
            Ok(match (a, b) {
                (Some(Value::Record(mut ra)), Some(Value::Record(rb))) => {
                    for (k, v) in rb {
                        ra.entry(k).or_insert(v);
                    }
                    Some(Value::Record(ra))
                }
                (Some(va), _) => Some(va),
                (None, vb) => vb,
            })
        }
        (Some(s), None) => project_json(val, s, depth, max_depth, entries, max_entries, cancel),
        (None, Some(w)) => project_json(val, w, depth, max_depth, entries, max_entries, cancel),
        (None, None) => Ok(None),
    }
}

fn json_ref_to_value(
    val: &serde_json::Value,
    depth: usize,
    max_depth: usize,
    entries: &mut usize,
    max_entries: usize,
    cancel: Option<&CancelFlag>,
) -> Result<Value, ModuleFault> {
    *entries += 1;
    if *entries > max_entries {
        return Err(ModuleFault::limit("JSON value has too many entries"));
    }
    if (*entries).is_multiple_of(64) {
        check_cancel(cancel)?;
    }
    match val {
        serde_json::Value::Null => Ok(Value::Null),
        serde_json::Value::Bool(b) => Ok(Value::Bool(*b)),
        serde_json::Value::Number(n) => {
            let f = n
                .as_f64()
                .ok_or_else(|| ModuleFault::invalid_argument("JSON number out of f64 range"))?;
            if !f.is_finite() {
                return Err(ModuleFault::invalid_argument("JSON number is not finite"));
            }
            Ok(Value::Number(f))
        }
        serde_json::Value::String(s) => Ok(Value::Str(s.clone())),
        serde_json::Value::Array(items) => {
            if depth >= max_depth {
                return Err(ModuleFault::limit("JSON exceeds max_json_depth"));
            }
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(json_ref_to_value(
                    item,
                    depth + 1,
                    max_depth,
                    entries,
                    max_entries,
                    cancel,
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
                    k.clone(),
                    json_ref_to_value(v, depth + 1, max_depth, entries, max_entries, cancel)?,
                );
            }
            Ok(Value::Record(out))
        }
    }
}

fn json_to_value(
    val: serde_json::Value,
    depth: usize,
    max_depth: usize,
    entries: &mut usize,
    max_entries: usize,
    cancel: Option<&CancelFlag>,
) -> Result<Value, ModuleFault> {
    *entries += 1;
    if *entries > max_entries {
        return Err(ModuleFault::limit("JSON value has too many entries"));
    }
    if (*entries).is_multiple_of(64) {
        check_cancel(cancel)?;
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
                    cancel,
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
                    json_to_value(v, depth + 1, max_depth, entries, max_entries, cancel)?,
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
    visited: &mut usize,
    cancel: Option<&CancelFlag>,
) -> Result<serde_json::Value, ModuleFault> {
    *visited += 1;
    if (*visited).is_multiple_of(64) {
        check_cancel(cancel)?;
    }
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
        Value::Bytes(_) => Err(ModuleFault::invalid_argument(
            "binary bytes cannot be encoded as JSON",
        )),
        Value::Handle(_) => Err(ModuleFault::invalid_argument(
            "opaque handles cannot be encoded as JSON",
        )),
        Value::List(items) => {
            if depth >= max_depth {
                return Err(ModuleFault::limit("JSON exceeds max_json_depth"));
            }
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(value_to_json(item, depth + 1, max_depth, visited, cancel)?);
            }
            Ok(serde_json::Value::Array(out))
        }
        Value::Record(fields) => {
            if depth >= max_depth {
                return Err(ModuleFault::limit("JSON exceeds max_json_depth"));
            }
            let mut out = serde_json::Map::with_capacity(fields.len());
            for (k, v) in fields {
                out.insert(
                    k.clone(),
                    value_to_json(v, depth + 1, max_depth, visited, cancel)?,
                );
            }
            Ok(serde_json::Value::Object(out))
        }
    }
}
