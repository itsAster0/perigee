//! Checks a pack the way CI does: generated code first, then types, bytecode, and style keys.

use std::collections::{BTreeMap, BTreeSet, HashSet};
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
    // (Luau's solver width-subtypes extra keys inside style function returns). It does the same to
    // the props of a component, so those are checked against the generated types too.
    let valid_style_keys = valid_style_key_set();
    let mut props = PropTypes::new(app.modules_dir());
    let mut errors = Vec::new();
    for file in &files {
        let source =
            fs::read_to_string(file).map_err(|error| format!("{}: {error}", file.display()))?;
        if let Err(err) = perigee_luau::compile_source(&source) {
            errors.push(format!("{}: compile error: {err}", file.display()));
        }
        check_style_keys(file, &source, &valid_style_keys, &mut errors);
        check_component_props(file, &source, &mut props, &mut errors);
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
    /// A quoted string without escapes, as in `require("@perigee/std")`.
    Text(String),
    /// `==`, `~=`, `<=` or `>=`.
    Comparison,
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
            let start = i + 1;
            i = string_end(bytes, start, quote, &mut line);
            let text = source.get(start..i.saturating_sub(1)).unwrap_or_default();
            out.push(Token {
                kind: if quote == b'`' || text.contains('\\') {
                    TokenKind::Other
                } else {
                    TokenKind::Text(text.to_owned())
                },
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
                kind: TokenKind::Comparison,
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

/// The index after the string whose text begins at `at`.
fn string_end(bytes: &[u8], mut at: usize, quote: u8, line: &mut usize) -> usize {
    while let Some(&byte) = bytes.get(at) {
        at += 1;
        match byte {
            b'\\' => {
                *line += usize::from(bytes.get(at) == Some(&b'\n'));
                at += 1;
            }
            b'\n' => *line += 1,
            b'{' if quote == b'`' => at = hole_end(bytes, at, line),
            _ if byte == quote => return at,
            _ => {}
        }
    }
    bytes.len()
}

/// The index after the `}` of an expression inside `` `...` ``, which may hold strings itself.
fn hole_end(bytes: &[u8], mut at: usize, line: &mut usize) -> usize {
    let mut depth = 1usize;
    while let Some(&byte) = bytes.get(at) {
        at += 1;
        match byte {
            b'"' | b'\'' | b'`' => at = string_end(bytes, at, byte, line),
            b'\n' => *line += 1,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return at;
                }
            }
            _ => {}
        }
    }
    bytes.len()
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

/// The open blocks of a piece of code, fed one token after the other.
#[derive(Default)]
struct Blocks {
    open: Vec<Block>,
    /// The last `then` or `else` was one of an `if` expression, so an expression follows.
    in_expression: bool,
}

enum Block {
    /// Closed by `end`, or `until` for a `repeat`.
    Statement,
    If,
    /// `if a then b else c` as a value. It has no `end`, and its last branch opens nothing.
    IfExpression,
}

impl Blocks {
    fn take(&mut self, tokens: &[Token], at: usize) {
        let TokenKind::Ident(word) = &tokens[at].kind else {
            return;
        };
        match word.as_str() {
            // `for` and `while` have a `do`.
            "function" | "do" | "repeat" => self.open.push(Block::Statement),
            "if" => self.open.push(if self.starts_expression(tokens, at) {
                Block::IfExpression
            } else {
                Block::If
            }),
            "then" => self.in_expression = matches!(self.open.last(), Some(Block::IfExpression)),
            "else" => {
                self.in_expression = matches!(self.open.last(), Some(Block::IfExpression));
                if self.in_expression {
                    self.open.pop();
                }
            }
            "end" | "until" => {
                self.open.pop();
            }
            _ => {}
        }
    }

    /// Whether what stands before `at` still needs a value.
    fn starts_expression(&self, tokens: &[Token], at: usize) -> bool {
        let Some(before) = at.checked_sub(1).map(|before| &tokens[before]) else {
            return false;
        };
        match &before.kind {
            TokenKind::Ident(word) => match word.as_str() {
                "then" | "else" => self.in_expression,
                "return" | "and" | "or" | "not" | "in" | "if" | "elseif" | "while" | "until" => {
                    true
                }
                _ => false,
            },
            TokenKind::Comparison => true,
            // `x :: Array<T>` can end the statement before.
            TokenKind::Symbol('>') => !ends_type(tokens, at - 1),
            // `...` is a value and `..` needs one.
            TokenKind::Symbol('.') => {
                !(at >= 3 && tokens[at - 3..at].iter().all(|t| is_sym(t, '.')))
            }
            TokenKind::Symbol(sign) => !matches!(sign, ')' | ']' | '}' | ';' | '?'),
            TokenKind::Text(_) | TokenKind::Other => false,
        }
    }
}

/// Whether the `>` at `close` ends a type, as in `x :: Array<T>`, and doesn't compare.
fn ends_type(tokens: &[Token], close: usize) -> bool {
    let name = |at: usize| matches!(&tokens[at].kind, TokenKind::Ident(word) if !is_keyword(word));
    let Some(open) = type_arguments_start(tokens, close) else {
        return false;
    };
    // Back over the name, as in `module.Name`.
    let Some(mut start) = open.checked_sub(1).filter(|&at| name(at)) else {
        return false;
    };
    while start >= 2 && is_sym(&tokens[start - 1], '.') && name(start - 2) {
        start -= 2;
    }
    let Some(before) = start.checked_sub(1) else {
        return false;
    };
    match tokens[before].kind {
        TokenKind::Symbol(':' | '|' | '&') => true,
        TokenKind::Symbol('>') => is_arrow(tokens, before),
        // `type Name = Array<T>`, where the name may have parameters.
        TokenKind::Symbol('=') => {
            let named = before.checked_sub(1).and_then(|at| {
                if is_sym(&tokens[at], '>') {
                    type_arguments_start(tokens, at)?.checked_sub(1)
                } else {
                    Some(at)
                }
            });
            named.is_some_and(|at| at > 0 && name(at) && is_ident(&tokens[at - 1], "type"))
        }
        _ => false,
    }
}

/// The `<` that the `>` at `close` closes, if only a type can stand between them.
fn type_arguments_start(tokens: &[Token], close: usize) -> Option<usize> {
    let mut depth = 0usize;
    for at in (0..=close).rev() {
        match &tokens[at].kind {
            TokenKind::Symbol('>') if !is_arrow(tokens, at) => depth += 1,
            TokenKind::Symbol('<') => depth = depth.checked_sub(1)?,
            TokenKind::Symbol('+' | '*' | '/' | '%' | '^' | '#' | ';') | TokenKind::Comparison => {
                return None;
            }
            TokenKind::Ident(word) if is_keyword(word) => return None,
            _ => {}
        }
        if depth == 0 {
            return Some(at);
        }
    }
    None
}

fn is_arrow(tokens: &[Token], at: usize) -> bool {
    is_sym(&tokens[at], '>') && at > 0 && is_sym(&tokens[at - 1], '-')
}

/// Words that a type never holds. `typeof(…)` may hold any expression, but rarely does.
fn is_keyword(word: &str) -> bool {
    matches!(
        word,
        "and"
            | "break"
            | "do"
            | "else"
            | "elseif"
            | "end"
            | "for"
            | "function"
            | "if"
            | "in"
            | "local"
            | "not"
            | "or"
            | "repeat"
            | "return"
            | "then"
            | "until"
            | "while"
    )
}

/// The index after the `end` of the function whose keyword is at `function`.
fn function_end(tokens: &[Token], function: usize) -> usize {
    let mut blocks = Blocks::default();
    for at in function..tokens.len() {
        blocks.take(tokens, at);
        if blocks.open.is_empty() {
            return at + 1;
        }
    }
    tokens.len()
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
            let end = check_style_function_body(file, &tokens, i, body_start, valid, errors);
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
    check_style_function_body(file, tokens, func_idx, i, valid, errors)
}

/// Checks the tables that the function at `func_idx` returns itself, not those of functions in it.
fn check_style_function_body(
    file: &Path,
    tokens: &[Token],
    func_idx: usize,
    body_start: usize,
    valid: &HashSet<&'static str>,
    errors: &mut Vec<String>,
) -> usize {
    let end = function_end(tokens, func_idx);
    let mut i = body_start;
    while i < end {
        if is_ident(&tokens[i], "function") {
            i = function_end(tokens, i);
            continue;
        }
        if !is_ident(&tokens[i], "return") {
            i += 1;
            continue;
        }
        i += 1;
        if i < end && is_sym(&tokens[i], '{') {
            i = check_style_table(file, tokens, i, valid, errors);
        } else if i < end && is_ident(&tokens[i], "if") {
            // `return if cond then { ... } else { ... }`.
            let mut parens = 0usize;
            while i < end {
                if is_sym(&tokens[i], '(') {
                    parens += 1;
                } else if is_sym(&tokens[i], ')') {
                    parens = parens.saturating_sub(1);
                } else if parens == 0
                    && (is_ident(&tokens[i], "then") || is_ident(&tokens[i], "else"))
                    && i + 1 < end
                    && is_sym(&tokens[i + 1], '{')
                {
                    i = check_style_table(file, tokens, i + 1, valid, errors);
                    continue;
                } else if parens == 0
                    && ["end", "local", "return"]
                        .iter()
                        .any(|word| is_ident(&tokens[i], word))
                {
                    break;
                }
                i += 1;
            }
        }
    }
    end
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
    let (keys, end) = literal_keys(tokens, open_brace);
    for (key, line) in keys {
        if !valid.contains(key) {
            errors.push(format!(
                "{}:{line}: unknown style key `{key}`",
                file.display()
            ));
        }
    }
    end
}

/// The top-level `ident = expr` keys of the table that starts at `open_brace`, with their lines,
/// and the index after its `}`.
fn literal_keys(tokens: &[Token], open_brace: usize) -> (Vec<(&str, usize)>, usize) {
    let mut keys = Vec::new();
    let end = table_entries(tokens, open_brace, |at| {
        if let TokenKind::Ident(key) = &tokens[at].kind
            && tokens.get(at + 1).is_some_and(|next| is_sym(next, '='))
        {
            keys.push((key.as_str(), tokens[at].line));
        }
    });
    (keys, end)
}

/// Calls `entry` with the first token of each entry of a table or table type. Returns the index
/// after its `}`.
fn table_entries(tokens: &[Token], open_brace: usize, mut entry: impl FnMut(usize)) -> usize {
    let mut depth = 0usize;
    let mut starts = false;
    let mut at = open_brace;
    while let Some(token) = tokens.get(at) {
        if starts && !is_sym(token, '}') {
            entry(at);
        }
        starts = false;
        match &token.kind {
            TokenKind::Symbol('{' | '(' | '[') => {
                depth += 1;
                starts = at == open_brace;
            }
            TokenKind::Symbol('}' | ')' | ']') => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return at + 1;
                }
            }
            TokenKind::Symbol(',' | ';') => starts = depth == 1,
            // The commas and semicolons of its statements separate no entries.
            TokenKind::Ident(word) if word == "function" => {
                at = function_end(tokens, at);
                continue;
            }
            _ => {}
        }
        at += 1;
    }
    tokens.len()
}

/// The props that each component takes, read from the types of the generated modules. What it
/// can't read has no answer, and then nothing is checked.
struct PropTypes {
    folder: PathBuf,
    modules: BTreeMap<String, Vec<Token>>,
    known: BTreeMap<(String, String), Option<BTreeSet<String>>>,
}

impl PropTypes {
    fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            modules: BTreeMap::new(),
            known: BTreeMap::new(),
        }
    }

    /// `module` is an import such as `@perigee/std`.
    fn of(&mut self, module: &str, component: &str) -> Option<&BTreeSet<String>> {
        let key = (module.to_owned(), component.to_owned());
        if !self.known.contains_key(&key) {
            let props = self.component(module, component);
            self.known.insert(key.clone(), props);
        }
        self.known.get(&key)?.as_ref()
    }

    fn load(&mut self, module: &str) -> Vec<Token> {
        if let Some(tokens) = self.modules.get(module) {
            return tokens.clone();
        }
        let path = module
            .strip_prefix('@')
            .map(|name| self.folder.join(format!("{name}.luau")));
        let source = path.and_then(|path| fs::read_to_string(path).ok());
        let tokens = tokenize_luau(&source.unwrap_or_default());
        self.modules.insert(module.to_owned(), tokens.clone());
        tokens
    }

    /// The props type of `X` is `XProps`. A module that only passes `X` on may not export it.
    fn component(&mut self, module: &str, component: &str) -> Option<BTreeSet<String>> {
        let tokens = self.load(module);
        let name = format!("{component}Props");
        if type_body(&tokens, &name).is_some() {
            return self.record(module, &name, 0);
        }
        let from = tokens.windows(5).find_map(|at| match &at[2].kind {
            TokenKind::Ident(from)
                if is_ident(&at[0], component)
                    && is_sym(&at[1], '=')
                    && is_sym(&at[3], '.')
                    && is_ident(&at[4], component) =>
            {
                Some(from.clone())
            }
            _ => None,
        })?;
        let from = imports(&tokens).remove(&from)?;
        self.record(&from, &name, 0)
    }

    /// The fields of a record type, an alias of one, or an intersection of these.
    fn record(&mut self, module: &str, name: &str, depth: usize) -> Option<BTreeSet<String>> {
        if depth > 8 {
            return None;
        }
        let tokens = self.load(module);
        let mut at = type_body(&tokens, name)?;
        let mut fields = BTreeSet::new();
        loop {
            match &tokens.get(at)?.kind {
                TokenKind::Symbol('{') => {
                    let mut closed = true;
                    at = table_entries(&tokens, at, |mut entry| {
                        let word = |at: usize| match tokens.get(at).map(|token| &token.kind) {
                            Some(TokenKind::Ident(word)) => Some(word.as_str()),
                            _ => None,
                        };
                        if matches!(word(entry), Some("read" | "write"))
                            && !next_is(&tokens, entry, ':')
                        {
                            entry += 1;
                        }
                        match word(entry) {
                            Some(field) => {
                                fields.insert(field.to_owned());
                            }
                            // Children have numbers. Any other index allows names not listed here.
                            None => closed &= word(entry + 1) == Some("number"),
                        }
                    });
                    if !closed {
                        return None;
                    }
                }
                TokenKind::Ident(first) => {
                    let (from, name) = if next_is(&tokens, at, '.') {
                        let TokenKind::Ident(name) = &tokens.get(at + 2)?.kind else {
                            return None;
                        };
                        at += 2;
                        (imports(&tokens).remove(first)?, name)
                    } else {
                        (module.to_owned(), first)
                    };
                    fields.extend(self.record(&from, name, depth + 1)?);
                    at += 1;
                }
                _ => return None,
            }
            match tokens.get(at) {
                Some(next) if is_sym(next, '&') => at += 1,
                Some(next) if ['|', '?', '<'].iter().any(|ch| is_sym(next, *ch)) => return None,
                _ => return Some(fields),
            }
        }
    }
}

fn next_is(tokens: &[Token], at: usize, ch: char) -> bool {
    tokens.get(at + 1).is_some_and(|next| is_sym(next, ch))
}

/// The index after `type name =` or `type name<...> =`.
fn type_body(tokens: &[Token], name: &str) -> Option<usize> {
    let found = (tokens.windows(2))
        .position(|pair| is_ident(&pair[0], "type") && is_ident(&pair[1], name))?;
    let mut at = found + 2;
    if is_sym(tokens.get(at)?, '<') {
        at += tokens[at..].iter().position(|token| is_sym(token, '>'))? + 1;
    }
    is_sym(tokens.get(at)?, '=').then_some(at + 1)
}

/// `local name = require("@scope/module")`. A name that the file declares twice is left out.
fn imports(tokens: &[Token]) -> BTreeMap<String, String> {
    let mut found = BTreeMap::new();
    let mut declared = BTreeSet::new();
    for (at, token) in tokens.iter().enumerate() {
        let Some(TokenKind::Ident(name)) = tokens.get(at + 1).map(|next| &next.kind) else {
            continue;
        };
        if !is_ident(token, "local") {
            continue;
        }
        if !declared.insert(name.clone()) {
            found.remove(name);
            continue;
        }
        if let Some([equals, require, open, path, ..]) = tokens.get(at + 2..)
            && is_sym(equals, '=')
            && is_ident(require, "require")
            && is_sym(open, '(')
            && let TokenKind::Text(path) = &path.kind
        {
            found.insert(name.clone(), path.clone());
        }
    }
    found
}

/// Checks the literal keys of `ui.X({ ... })`, for `X` of any generated module. A table that is
/// cast with `::` is left alone.
fn check_component_props(
    file: &Path,
    source: &str,
    props: &mut PropTypes,
    errors: &mut Vec<String>,
) {
    let tokens = tokenize_luau(source);
    let imports = imports(&tokens);
    for (at, window) in tokens.windows(4).enumerate() {
        let (TokenKind::Ident(namespace), TokenKind::Ident(component)) =
            (&window[0].kind, &window[2].kind)
        else {
            continue;
        };
        if !is_sym(&window[1], '.') || at > 0 && is_sym(&tokens[at - 1], '.') {
            continue;
        }
        let open = at + 3 + usize::from(is_sym(&window[3], '('));
        if !tokens.get(open).is_some_and(|token| is_sym(token, '{')) {
            continue;
        }
        let Some(module) = imports.get(namespace) else {
            continue;
        };
        let (keys, end) = literal_keys(&tokens, open);
        if tokens.get(end).is_some_and(|token| is_sym(token, ':')) {
            continue;
        }
        let Some(valid) = props.of(module, component) else {
            continue;
        };
        for (key, line) in keys {
            if !valid.contains(key) {
                errors.push(format!(
                    "{}:{line}: {component} has no prop `{key}`",
                    file.display()
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(source: &str) -> Vec<String> {
        let tokens = tokenize_luau(source);
        let (keys, end) = literal_keys(&tokens, 0);
        assert_eq!(end, tokens.len(), "{source}");
        keys.into_iter().map(|(key, _)| key.to_owned()).collect()
    }

    /// Each body once hid or invented an entry, or could.
    #[test]
    fn a_function_body_adds_no_keys_and_hides_none_after_it() {
        let bodies = [
            "local a, b = 1, 2",
            "a, b = b, a",
            "a = 1; b = 2; return a",
            "do local a, b = 1, 2 end a, b = b, a",
            "for i, v in t do a, b = b, a end a, b = 1, 2",
            "for i = 1, 3 do a, b = b, a end",
            "while x do a, b = b, a end a, b = 1, 2",
            "repeat a, b = b, a until if x then y else z a, b = 1, 2",
            "if x then a, b = b, a elseif y then a, b = 1, 2 else a, b = 3, 4 end a, b = 1, 2",
            "if x then if y then a, b = b, a end end a, b = 1, 2",
            "if x then else if y then a, b = b, a end end a, b = 1, 2",
            "local a, b = if x then 1 else 2, 3 a, b = b, a",
            "local a = if x then if y then 1 else 2 elseif z then 3 else if w then 4 else 5 a, b = 1, 2",
            "if x then local a = if y then 1 else 2 else a, b = 1, 2 end a, b = 1, 2",
            "if if x then y else z then a, b = 1, 2 end a, b = 1, 2",
            "local a = x and if y then 1 else 2 local c = x == if y then 1 else 2 a, b = 1, 2",
            "local a = `n` .. if y then 1 else 2 a, b = 1, 2",
            "local a = 1 + if y then 1 else 2 a, b = 1, 2",
            "local a = ... if y then a, b = 1, 2 end a, b = 1, 2",
            "local a = x :: Array<T>\nif y then a, b = 1, 2 end a, b = 1, 2",
            "local a = 3 >\nif y then 1 else 2 a, b = 1, 2",
            "local a = b < c local d = e >\nif y then 1 else 2 a, b = 1, 2",
            "local a = f(b < c, d >\nif y then 1 else 2) a, b = 1, 2",
            "a = b < c, d >\nif y then 1 else 2 a, b = 1, 2",
            "local a = x :: Array<T> if y then a, b = 1, 2 end a, b = 1, 2",
            "local a = x :: m.Map<string, { Array<() -> T?> }>\nif y then a, b = 1, 2 end a, b = 1, 2",
            "type A = Array<T>\nif y then a, b = 1, 2 end a, b = 1, 2",
            "type A<T = B<C>> = Array<T>\nif y then a, b = 1, 2 end a, b = 1, 2",
            "local a: Array<T> = b < c, d >\nif y then 1 else 2 a, b = 1, 2",
            "type A<T> = Array<T>\nif y then a, b = 1, 2 end a, b = 1, 2",
            "local a: Array<T>\nif y then a, b = 1, 2 end a, b = 1, 2",
            "local a = x :: T | Array<'k'>\nif y then a, b = 1, 2 end a, b = 1, 2",
            "local function f(): Array<T> if y then a, b = 1, 2 end end a, b = 1, 2",
            "local a = 'x' if y then a, b = 1, 2 end a, b = 1, 2",
            "local function f() a, b = 1, 2 end a, b = 1, 2",
            "g(function() a, b = 1, 2 end, function() end) a, b = 1, 2",
            "return function() a, b = 1, 2 end",
            "return { a = 1, b = 2 }",
            "local a = `{f(`end {x}`)} end` a, b = 1, 2",
            "local a = 'end' --[[ end ]] a, b = 1, 2 -- end\n",
        ];
        for body in bodies {
            for (open, close) in [("", ""), ("(", ")()")] {
                let source =
                    format!("{{ first = {open}function(p, q) {body} end{close}, last = 1 }}");
                assert_eq!(keys(&source), ["first", "last"], "{source}");
            }
        }
    }

    /// Real code has more forms than the test above.
    #[test]
    fn the_blocks_of_every_shipped_file_are_balanced() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut files = Vec::new();
        for folder in ["lua", "samples/cards/lua", "samples/tracker/lua"] {
            sources(&root.join(folder), &mut files).expect("a folder");
        }
        assert!(files.len() > 20);
        for file in files {
            let tokens = tokenize_luau(&fs::read_to_string(&file).expect("a file"));
            let mut blocks = Blocks::default();
            for at in 0..tokens.len() {
                let word = |name| is_ident(&tokens[at], name);
                let closes = word("end") || word("until");
                assert!(
                    !closes || matches!(blocks.open.last(), Some(Block::Statement | Block::If)),
                    "{}:{}: nothing to end",
                    file.display(),
                    tokens[at].line
                );
                blocks.take(&tokens, at);
            }
            assert!(
                blocks.open.is_empty(),
                "{}: a block is open",
                file.display()
            );
        }
    }
}
