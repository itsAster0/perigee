//! Checks a pack the way CI does: generated code first, then types, bytecode, and style keys.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::app::App;
use crate::outputs::Mode;
use crate::{Result, plugin};

pub fn check(path: &Path) -> Result<()> {
    let app = App::around(path)?;
    app.pack(path)?;
    // Types from a stale descriptor would prove nothing.
    for plugin in app.plugins.values() {
        plugin::generate(&plugin.root, None, Mode::Check)?;
    }
    app.generate(None, Mode::Check)?;

    let mut files = Vec::new();
    sources(path, &mut files)?;
    files.extend(app.dependency_sources(path)?);
    if files.is_empty() {
        return Err(format!("{} has no Luau files", path.display()));
    }
    // Not `--formatter=plain`, which reports errors and still exits with zero.
    let status = Command::new("luau-analyze")
        .arg("--mode=strict")
        .args(&files)
        .status()
        .map_err(|error| format!("luau-analyze: {error}. `mise install` provides it"))?;
    if !status.success() {
        return Err(format!("{} has type errors", path.display()));
    }

    // Also run the Luau bytecode compiler (catches >200 local register limits and syntax/codegen
    // errors that luau-analyze does not check) and verify literal keys in style tables/functions
    // (Luau's solver width-subtypes extra keys inside style function returns).
    let valid_style_keys = valid_style_key_set();
    let mut errors = Vec::new();
    for file in &files {
        let source =
            fs::read_to_string(file).map_err(|error| format!("{}: {error}", file.display()))?;
        if let Err(err) = perigee_luau::compile_source(&source) {
            errors.push(format!("{}: compile error: {err}", file.display()));
        }
        check_style_keys(file, &source, &valid_style_keys, &mut errors);
    }
    if !errors.is_empty() {
        for err in &errors {
            eprintln!("{err}");
        }
        return Err(format!(
            "{} failed check ({} error{})",
            path.display(),
            errors.len(),
            if errors.len() == 1 { "" } else { "s" }
        ));
    }
    Ok(())
}

pub(crate) fn sources(path: &Path, found: &mut Vec<PathBuf>) -> Result<()> {
    let describe = |error: std::io::Error| format!("{}: {error}", path.display());
    if path.is_dir() {
        let mut entries: Vec<_> = fs::read_dir(path)
            .and_then(|entries| entries.map(|entry| Ok(entry?.path())).collect())
            .map_err(describe)?;
        entries.sort();
        for entry in entries {
            sources(&entry, found)?;
        }
    } else if path
        .extension()
        .is_some_and(|extension| extension == "luau")
    {
        found.push(path.to_owned());
    }
    Ok(())
}

fn valid_style_key_set() -> HashSet<&'static str> {
    let mut keys = HashSet::new();
    for field in perigee_types::shared::fields() {
        if !field.group.is_universal() {
            keys.insert(field.prop.name.as_ref());
        }
    }
    for shorthand in perigee_types::shared::SHORTHANDS {
        keys.insert(shorthand.name);
    }
    keys
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum TokenKind {
    Ident(String),
    Symbol(char),
    Other,
}

#[derive(Clone, Debug)]
struct Token {
    kind: TokenKind,
    line: usize,
}

fn tokenize_luau(source: &str) -> Vec<Token> {
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut line = 1usize;
    let mut out = Vec::new();

    while i < len {
        let b = bytes[i];
        if b == b'\n' {
            line += 1;
            i += 1;
            continue;
        }
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        // Comments: `--` line comment or `--[=[ ... ]=]` long comment.
        if b == b'-' && i + 1 < len && bytes[i + 1] == b'-' {
            i += 2;
            if let Some(end) = skip_long_bracket(bytes, i, &mut line) {
                i = end;
            } else {
                while i < len && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            continue;
        }
        // Long string `[=[ ... ]=]`.
        if b == b'['
            && let Some(end) = skip_long_bracket(bytes, i, &mut line)
        {
            out.push(Token {
                kind: TokenKind::Other,
                line,
            });
            i = end;
            continue;
        }
        // Quoted strings `"..."`, `'...'`, or interpolated `` `...` ``.
        if b == b'"' || b == b'\'' || b == b'`' {
            let quote = b;
            let start_line = line;
            i += 1;
            while i < len {
                let c = bytes[i];
                if c == b'\\' {
                    i += 1;
                    if i < len {
                        if bytes[i] == b'\n' {
                            line += 1;
                        }
                        i += 1;
                    }
                    continue;
                }
                if c == b'\n' {
                    line += 1;
                }
                if c == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            out.push(Token {
                kind: TokenKind::Other,
                line: start_line,
            });
            continue;
        }
        // Identifiers / keywords.
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let text = String::from_utf8_lossy(&bytes[start..i]).into_owned();
            out.push(Token {
                kind: TokenKind::Ident(text),
                line,
            });
            continue;
        }
        // Numbers.
        if b.is_ascii_digit() {
            while i < len
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.' || bytes[i] == b'_')
            {
                i += 1;
            }
            out.push(Token {
                kind: TokenKind::Other,
                line,
            });
            continue;
        }
        // Multi-char comparison operators so `==`, `~=`, `<=`, `>=` are never mistaken for `=`.
        if matches!(b, b'=' | b'~' | b'<' | b'>') && i + 1 < len && bytes[i + 1] == b'=' {
            out.push(Token {
                kind: TokenKind::Other,
                line,
            });
            i += 2;
            continue;
        }
        out.push(Token {
            kind: TokenKind::Symbol(b as char),
            line,
        });
        i += 1;
    }
    out
}

fn skip_long_bracket(bytes: &[u8], start: usize, line: &mut usize) -> Option<usize> {
    let len = bytes.len();
    if start >= len || bytes[start] != b'[' {
        return None;
    }
    let mut eq = 0usize;
    let mut j = start + 1;
    while j < len && bytes[j] == b'=' {
        eq += 1;
        j += 1;
    }
    if j >= len || bytes[j] != b'[' {
        return None;
    }
    j += 1;
    while j < len {
        if bytes[j] == b'\n' {
            *line += 1;
        }
        if bytes[j] == b']' {
            let mut k = j + 1;
            let mut matched = 0usize;
            while k < len && bytes[k] == b'=' && matched < eq {
                matched += 1;
                k += 1;
            }
            if matched == eq && k < len && bytes[k] == b']' {
                return Some(k + 1);
            }
        }
        j += 1;
    }
    Some(len)
}

fn is_ident(tok: &Token, name: &str) -> bool {
    matches!(&tok.kind, TokenKind::Ident(s) if s == name)
}

fn is_sym(tok: &Token, ch: char) -> bool {
    matches!(tok.kind, TokenKind::Symbol(c) if c == ch)
}

/// Validates literal identifier keys inside `style = { ... }` and `style = function(...) ... return { ... } end`
/// (plus functions explicitly returning a `*Style` type).
fn check_style_keys(
    file: &Path,
    source: &str,
    valid: &HashSet<&'static str>,
    errors: &mut Vec<String>,
) {
    let tokens = tokenize_luau(source);
    let n = tokens.len();
    let mut i = 0;
    while i < n {
        // Case 1: `style = { ... }` or `style = function(...) ... end`
        if is_ident(&tokens[i], "style") && i + 2 < n && is_sym(&tokens[i + 1], '=') {
            // Skip `local style = ...` unless it's a typed `*Style` function handled below.
            let is_local_decl = i > 0 && is_ident(&tokens[i - 1], "local");
            if !is_local_decl {
                if is_sym(&tokens[i + 2], '{') {
                    let end = check_style_table(file, &tokens, i + 2, valid, errors);
                    i = end;
                    continue;
                }
                if is_ident(&tokens[i + 2], "function") {
                    let end = check_style_function(file, &tokens, i + 2, valid, errors);
                    i = end;
                    continue;
                }
            }
        }
        // Case 2: `function ...(...): [mod.]*Style ... end`
        if is_ident(&tokens[i], "function")
            && let Some(body_start) = style_typed_function_body_start(&tokens, i)
        {
            let end = check_style_function_body(file, &tokens, body_start, valid, errors);
            i = end;
            continue;
        }
        i += 1;
    }
}

/// If `tokens[func_idx]` starts a function whose return annotation ends with `Style`
/// (e.g. `: ui.ViewStyle` or `: TextStyle`), returns the token index immediately after the
/// return type annotation.
fn style_typed_function_body_start(tokens: &[Token], func_idx: usize) -> Option<usize> {
    let n = tokens.len();
    let mut i = func_idx + 1;
    // Skip optional function name (`foo`, `a.b`, `a:b`) and generic list `<...>`.
    while i < n && !is_sym(&tokens[i], '(') {
        if is_ident(&tokens[i], "end") {
            return None;
        }
        i += 1;
    }
    if i >= n {
        return None;
    }
    // Skip parameter list `(...)`.
    let mut paren = 0usize;
    while i < n {
        if is_sym(&tokens[i], '(') {
            paren += 1;
        } else if is_sym(&tokens[i], ')') {
            paren -= 1;
            if paren == 0 {
                i += 1;
                break;
            }
        }
        i += 1;
    }
    if i >= n || !is_sym(&tokens[i], ':') {
        return None;
    }
    i += 1;
    // Match `[ident.]*Ident` where the final identifier ends with `Style` (and optional `?`).
    let mut last_ident: Option<&str> = None;
    while i < n {
        if let TokenKind::Ident(ref name) = tokens[i].kind {
            last_ident = Some(name.as_str());
            i += 1;
            if i < n && is_sym(&tokens[i], '.') {
                i += 1;
                continue;
            }
            if i < n && is_sym(&tokens[i], '?') {
                i += 1;
            }
            break;
        } else {
            return None;
        }
    }
    let name = last_ident?;
    if name.ends_with("Style") && name != "PressableStateStyle" {
        Some(i)
    } else {
        None
    }
}

fn check_style_function(
    file: &Path,
    tokens: &[Token],
    func_idx: usize,
    valid: &HashSet<&'static str>,
    errors: &mut Vec<String>,
) -> usize {
    let n = tokens.len();
    let mut i = func_idx + 1;
    while i < n && !is_sym(&tokens[i], '(') {
        i += 1;
    }
    let mut paren = 0usize;
    while i < n {
        if is_sym(&tokens[i], '(') {
            paren += 1;
        } else if is_sym(&tokens[i], ')') {
            paren -= 1;
            if paren == 0 {
                i += 1;
                break;
            }
        }
        i += 1;
    }
    // Skip optional `: ReturnType`.
    if i < n && is_sym(&tokens[i], ':') {
        i += 1;
        while i < n {
            if matches!(tokens[i].kind, TokenKind::Ident(_)) {
                i += 1;
                if i < n && is_sym(&tokens[i], '.') {
                    i += 1;
                    continue;
                }
                if i < n && is_sym(&tokens[i], '?') {
                    i += 1;
                }
                break;
            } else {
                break;
            }
        }
    }
    check_style_function_body(file, tokens, i, valid, errors)
}

fn check_style_function_body(
    file: &Path,
    tokens: &[Token],
    body_start: usize,
    valid: &HashSet<&'static str>,
    errors: &mut Vec<String>,
) -> usize {
    let n = tokens.len();
    let mut i = body_start;
    let mut depth = 1usize; // enclosing `function ... end`
    let mut nested_fn_depth = 0usize;
    while i < n && depth > 0 {
        if is_ident(&tokens[i], "function") {
            depth += 1;
            nested_fn_depth += 1;
            i += 1;
            continue;
        }
        if is_ident(&tokens[i], "do") {
            depth += 1;
            i += 1;
            continue;
        }
        if is_ident(&tokens[i], "if") {
            // Only statement `if` opens a block closed by `end`; expression `if ... then ... else ...`
            // does not have an `end`. Distinguish by checking the previous token: statement `if`
            // is preceded by a block opener/newline-equivalent keyword or `;`, not `return`/`=`/`(`/`,`/`{`.
            let is_expr_if = i > 0
                && (is_ident(&tokens[i - 1], "return")
                    || is_ident(&tokens[i - 1], "else")
                    || is_ident(&tokens[i - 1], "elseif")
                    || is_sym(&tokens[i - 1], '=')
                    || is_sym(&tokens[i - 1], '(')
                    || is_sym(&tokens[i - 1], ',')
                    || is_sym(&tokens[i - 1], '{'));
            if !is_expr_if {
                depth += 1;
            }
            i += 1;
            continue;
        }
        if is_ident(&tokens[i], "end") {
            depth -= 1;
            if nested_fn_depth > 0 && depth == 1 {
                nested_fn_depth = 0;
            }
            i += 1;
            continue;
        }
        if nested_fn_depth == 0 && is_ident(&tokens[i], "return") {
            let mut j = i + 1;
            if j < n && is_sym(&tokens[j], '{') {
                i = check_style_table(file, tokens, j, valid, errors);
                continue;
            }
            // Also support `return if cond then { ... } else { ... }`.
            if j < n && is_ident(&tokens[j], "if") {
                let mut parens = 0usize;
                while j < n {
                    if is_sym(&tokens[j], '(') {
                        parens += 1;
                    } else if is_sym(&tokens[j], ')') {
                        parens = parens.saturating_sub(1);
                    } else if parens == 0
                        && (is_ident(&tokens[j], "then") || is_ident(&tokens[j], "else"))
                        && j + 1 < n
                        && is_sym(&tokens[j + 1], '{')
                    {
                        j = check_style_table(file, tokens, j + 1, valid, errors);
                        continue;
                    } else if parens == 0
                        && (is_ident(&tokens[j], "end")
                            || is_ident(&tokens[j], "local")
                            || is_ident(&tokens[j], "return"))
                    {
                        break;
                    }
                    j += 1;
                }
                i = j;
                continue;
            }
        }
        i += 1;
    }
    i
}

/// Checks top-level literal `ident = expr` keys inside the `{ ... }` table starting at `open_brace`.
/// Returns the index immediately after the matching `}`.
fn check_style_table(
    file: &Path,
    tokens: &[Token],
    open_brace: usize,
    valid: &HashSet<&'static str>,
    errors: &mut Vec<String>,
) -> usize {
    let n = tokens.len();
    let mut i = open_brace + 1;
    let mut brace_depth = 1usize;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut at_entry_start = true;

    while i < n && brace_depth > 0 {
        match &tokens[i].kind {
            TokenKind::Symbol('{') => {
                brace_depth += 1;
                at_entry_start = false;
            }
            TokenKind::Symbol('}') => {
                brace_depth -= 1;
                if brace_depth == 0 {
                    return i + 1;
                }
            }
            TokenKind::Symbol('(') => {
                paren_depth += 1;
                at_entry_start = false;
            }
            TokenKind::Symbol(')') => {
                paren_depth = paren_depth.saturating_sub(1);
            }
            TokenKind::Symbol('[') => {
                bracket_depth += 1;
                at_entry_start = false;
            }
            TokenKind::Symbol(']') => {
                bracket_depth = bracket_depth.saturating_sub(1);
            }
            TokenKind::Symbol(',' | ';')
                if brace_depth == 1 && paren_depth == 0 && bracket_depth == 0 =>
            {
                at_entry_start = true;
            }
            TokenKind::Ident(key)
                if at_entry_start
                    && brace_depth == 1
                    && paren_depth == 0
                    && bracket_depth == 0
                    && i + 1 < n
                    && is_sym(&tokens[i + 1], '=') =>
            {
                if !valid.contains(key.as_str()) {
                    errors.push(format!(
                        "{}:{}: unknown style key `{key}`",
                        file.display(),
                        tokens[i].line
                    ));
                }
                at_entry_start = false;
                i += 2;
                continue;
            }
            _ => {
                at_entry_start = false;
            }
        }
        i += 1;
    }
    i
}
