//! Finds what a Luau file imports without running it.

/// The names that a file passes to `require`, or the line of a call that can't be read ahead.
pub fn imports(source: &str) -> Result<Vec<String>, usize> {
    let mut tokens = Tokens {
        rest: source,
        line: 1,
        holes: Vec::new(),
    };
    let mut found = Vec::new();
    let mut before = Token::End;
    loop {
        let token = tokens.next();
        match token {
            Token::End => return Ok(found),
            Token::Name("require") if !matches!(before, Token::Symbol('.' | ':')) => {
                let line = tokens.line;
                let next = tokens.next();
                let table_key = matches!(before, Token::Symbol('{' | ',' | ';'))
                    && matches!(next, Token::Assign);
                let type_key = matches!(
                    before,
                    Token::Symbol('{' | ',' | ';') | Token::Name("read" | "write")
                ) && matches!(next, Token::Symbol(':'));
                if table_key || type_key {
                    before = next;
                    continue;
                }
                let name = match next {
                    Token::Text(name) => Some(name),
                    Token::Symbol('(') => match (tokens.next(), tokens.next()) {
                        (Token::Text(name), Token::Symbol(')')) => Some(name),
                        _ => None,
                    },
                    _ => None,
                };
                // Covers computed names and `local load = require`.
                found.push(name.ok_or(line)?.to_owned());
                before = Token::End;
            }
            _ => before = token,
        }
    }
}

#[derive(Clone, Copy)]
enum Token<'a> {
    Name(&'a str),
    /// A plain string. Escapes are left alone, because no module name needs one.
    Text(&'a str),
    /// A single `=`, as opposed to `==`.
    Assign,
    Symbol(char),
    Other,
    End,
}

struct Tokens<'a> {
    rest: &'a str,
    line: usize,
    /// For each interpolated string around this point, the braces open inside its hole.
    holes: Vec<usize>,
}

impl<'a> Tokens<'a> {
    fn next(&mut self) -> Token<'a> {
        loop {
            let start = self.rest.trim_start();
            self.skip(self.rest.len() - start.len());
            let Some(first) = start.chars().next() else {
                return Token::End;
            };
            if let Some(comment) = start.strip_prefix("--") {
                let length = long_bracket(comment)
                    .unwrap_or_else(|| comment.find('\n').unwrap_or(comment.len()));
                self.skip(2 + length);
            } else if let Some(length) = long_bracket(start) {
                self.skip(length);
                return Token::Symbol('[');
            } else if matches!(first, '"' | '\'') {
                let length = string(start, first);
                self.skip(length);
                return Token::Text(start[..length].trim_matches(first));
            } else if first == '`' {
                self.skip(1);
                self.interpolated();
                return Token::Symbol(first);
            } else if first.is_ascii_alphabetic() || first == '_' {
                let end = start.find(|c: char| !c.is_ascii_alphanumeric() && c != '_');
                let length = end.unwrap_or(start.len());
                self.skip(length);
                return Token::Name(&start[..length]);
            } else if start.starts_with("==") {
                self.skip(2);
                return Token::Other;
            } else if first == '=' {
                self.skip(1);
                return Token::Assign;
            } else {
                self.skip(first.len_utf8());
                match (first, self.holes.last_mut()) {
                    ('{', Some(open)) => *open += 1,
                    ('}', Some(0)) => {
                        self.holes.pop();
                        self.interpolated();
                    }
                    ('}', Some(open)) => *open -= 1,
                    _ => {}
                }
                return Token::Symbol(first);
            }
        }
    }

    /// Skips the text of an interpolated string, up to its end or the code in its next hole.
    fn interpolated(&mut self) {
        let mut escaped = false;
        for (at, c) in self.rest.char_indices() {
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '`' => return self.skip(at + 1),
                '{' => {
                    self.holes.push(0);
                    return self.skip(at + 1);
                }
                _ => {}
            }
        }
        self.skip(self.rest.len());
    }

    fn skip(&mut self, length: usize) {
        self.line += self.rest[..length].matches('\n').count();
        self.rest = &self.rest[length..];
    }
}

/// The length of `[[...]]` or `[=[...]=]` at the start of the text.
fn long_bracket(text: &str) -> Option<usize> {
    let inner = text.strip_prefix('[')?;
    let level = inner.len() - inner.trim_start_matches('=').len();
    inner[level..].strip_prefix('[')?;
    let close = format!("]{}]", "=".repeat(level));
    Some(text.find(&close).map_or(text.len(), |at| at + close.len()))
}

fn string(text: &str, quote: char) -> usize {
    let mut escaped = false;
    for (at, c) in text.char_indices().skip(1) {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            _ if c == quote => return at + 1,
            _ => {}
        }
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::imports;

    #[test]
    fn literal_calls_are_found_in_any_branch() {
        let source = r#"
            local ui = require("@perigee/std")
            local x = require "./card"
            if wide then return require('./wide') end
            local text = `{require("./hole")} isn't {({ a = 1 }).a} a require(x) \`{require("./deep")}`
            local after = require("./after")
        "#;
        let found = imports(source).expect("only literal calls");
        let expected = [
            "@perigee/std",
            "./card",
            "./wide",
            "./hole",
            "./deep",
            "./after",
        ];
        assert_eq!(found, expected);
    }

    #[test]
    fn text_and_comments_are_not_calls() {
        let source = r#"
            -- require(nothing)
            --[[ require(nothing)
            ]]
            local a = "require(nothing) \" require(nothing)"
            local b = [==[ require(nothing) ]] ]==]
            loader.require(name)
            local required = 1
        "#;
        assert_eq!(imports(source), Ok(vec![]));
    }

    #[test]
    fn computed_calls_name_their_line() {
        for call in [
            "require(name)",
            "local load = require",
            "require(\"./a\" .. name)",
            "pcall(require, \"./a\")",
            "local x = { require }",
            "local x = { require == true }",
            "local x = { require = require(name) }",
        ] {
            assert_eq!(imports(&format!("\n\n{call}\n")), Err(3), "{call}");
        }
    }

    #[test]
    fn table_keys_and_members_named_require_are_not_calls() {
        let source = r#"
            local a = { require = true }
            local b = { x = 1, require = "no", y = 2 }
            local c = { x = 1; require = 2 }
            local d = { require = require("./real") }
            local e = obj.require(name)
            local f = obj:require(name)
            local g = obj.require("./not-an-import")
            local h = obj:require("./not-an-import")
            type Config = { require: boolean, read require: string }
        "#;
        assert_eq!(imports(source), Ok(vec!["./real".to_owned()]));
    }
}
