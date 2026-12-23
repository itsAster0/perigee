//! Hides what looks like a secret in free text. It is a safety net, because no pattern knows every
//! secret. The rules err on the side of hiding too much.

pub(crate) const HIDDEN: &str = "[hidden]";

/// Parts of names, in lower case and without `_` and `-`.
const SECRET_NAMES: &[&str] = &[
    "password",
    "passwd",
    "passphrase",
    "passcode",
    "pwd",
    "secret",
    "token",
    "authorization",
    "credential",
    "cookie",
    "apikey",
    "privatekey",
    "sessionid",
    "csrf",
    "xsrf",
    "captcha",
];
/// Too short to look for inside other names.
const SHORT_NAMES: &[&str] = &["otp", "pin", "auth", "sid"];

pub(crate) fn is_secret_name(name: &str) -> bool {
    let name: String = (name.chars())
        .filter(|c| !matches!(c, '_' | '-'))
        .map(|c| c.to_ascii_lowercase())
        .collect();
    SHORT_NAMES.contains(&&*name) || SECRET_NAMES.iter().any(|part| name.contains(part))
}

/// Hides user info, queries and fragments of URLs, values after names such as `password` or
/// `Cookie`, bearer and basic credentials, JSON web tokens and private keys.
///
/// A quoted value ends at its quote. Any other one ends with the line.
pub fn scrub(text: &str) -> String {
    let text = match text.find("-----BEGIN") {
        Some(start) if text[start..].contains("PRIVATE KEY") => {
            format!("{}{HIDDEN}", &text[..start])
        }
        _ => text.to_owned(),
    };
    words(&urls(&text))
}

fn urls(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (before, url) = rest.split_at(at + 3);
        out.push_str(before);
        let ends = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '`');
        let (url, after) = url.split_at(url.find(ends).unwrap_or(url.len()));
        let path = url.find(['/', '?', '#']).unwrap_or(url.len());
        // A password may hold a `/`, so the last `@` before the query counts.
        let query = url.find(['?', '#']).unwrap_or(url.len());
        let shown = match url[..query].rfind('@') {
            Some(at) if at < path || url[..path].contains(':') => {
                out.push_str(HIDDEN);
                &url[at..query]
            }
            _ => &url[..query],
        };
        out.push_str(shown);
        if query < url.len() {
            out.push_str(&url[query..=query]);
            out.push_str(HIDDEN);
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

fn words(text: &str) -> String {
    let in_word = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-');
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(in_word) {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let (word, after) = rest.split_at(rest.find(|c| !in_word(c)).unwrap_or(rest.len()));
        if word.starts_with("eyJ") && word.len() >= 16 {
            out.push_str(HIDDEN);
            let token = |c: char| !in_word(c) && c != '.';
            rest = &after[after.find(token).unwrap_or(after.len())..];
            continue;
        }
        out.push_str(word);
        rest = after;
        let gap = if is_secret_name(word) {
            separator(after)
        } else if word.eq_ignore_ascii_case("bearer") {
            credentials(after, 6)
        } else if word.eq_ignore_ascii_case("basic") {
            credentials(after, 16)
        } else {
            None
        };
        let Some(gap) = gap else { continue };
        let (gap, value) = after.split_at(gap);
        out.push_str(gap);
        out.push_str(HIDDEN);
        rest = &value[end_of(value)..];
    }
    out.push_str(rest);
    out
}

/// The length of what stands between a name and its value, as in `=`, `: ` or `", "`.
fn separator(after: &str) -> Option<usize> {
    let unquoted = after.trim_start_matches(['"', '\'', '\\', ']', ')']);
    let sign = unquoted.trim_start();
    let quoted = unquoted.len() < after.len();
    let value = sign
        .strip_prefix("=>")
        .or_else(|| sign.strip_prefix(['=', ':']))
        .or_else(|| sign.strip_prefix(',').filter(|_| quoted))?;
    let value = value.trim_start_matches([' ', '\t']);
    (!value.is_empty()).then(|| after.len() - value.len())
}

/// Tells `Bearer 8f3…` from "a bearer of news". A word of only small letters counts from `plain`
/// letters on.
fn credentials(after: &str, plain: usize) -> Option<usize> {
    let value = after.trim_start_matches([' ', '\t']);
    let token = value.split_whitespace().next()?;
    let mixed = token.chars().any(|c| !c.is_ascii_lowercase());
    let least = if mixed { 6 } else { plain };
    (value.len() < after.len() && token.len() >= least).then(|| after.len() - value.len())
}

fn end_of(value: &str) -> usize {
    let line = value.find(['\n', '\r']).unwrap_or(value.len());
    let bytes = value.as_bytes();
    // JSON inside JSON has `\"` for a quote.
    let escaped = bytes.starts_with(b"\\\"");
    let open = usize::from(escaped);
    let Some(&quote @ (b'"' | b'\'')) = bytes.get(open) else {
        return line;
    };
    let mut at = open + 1;
    while at < bytes.len() {
        match bytes[at] {
            b'\\' if escaped && bytes.get(at + 1) == Some(&quote) => return at + 2,
            b'\\' => at += 2,
            byte if byte == quote && !escaped => return at + 1,
            _ => at += 1,
        }
    }
    value.len()
}

pub(crate) fn cut(mut text: String, most: usize) -> String {
    if text.len() > most {
        text.truncate(text.floor_char_boundary(most - '…'.len_utf8()));
        text.push('…');
    }
    // What is stored is counted by its length.
    text.shrink_to_fit();
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_hidden_and_the_rest_stays() {
        let cases = [
            ("step one", "step one"),
            (
                "resolved api.example.org in 12 ms",
                "resolved api.example.org in 12 ms",
            ),
            ("password=hunter two, retry 3", "password=[hidden]"),
            (
                "Password : hunter2\nnext line",
                "Password : [hidden]\nnext line",
            ),
            (
                r#"{"user_password":"a\"b","n":1}"#,
                r#"{"user_password":[hidden],"n":1}"#,
            ),
            (
                r#""{\"token\":\"abc\",\"n\":1}""#,
                r#""{\"token\":[hidden],\"n\":1}""#,
            ),
            (r#"Login { pwd: Some("x"), n: 1 }"#, "Login { pwd: [hidden]"),
            (
                r#"[("set-cookie", "ID=5; Path=/"), ("a", "b")]"#,
                r#"[("set-cookie", [hidden]), ("a", "b")]"#,
            ),
            ("Cookie: a=1; b=2", "Cookie: [hidden]"),
            ("sent Bearer 8f3kd0 then", "sent Bearer [hidden]"),
            ("sent Bearer abcdefghijklmnop", "sent Bearer [hidden]"),
            (
                "authorized with bearer abcdef",
                "authorized with bearer [hidden]",
            ),
            ("Basic abcdefghijklmnop", "Basic [hidden]"),
            ("a bearer of news", "a bearer of news"),
            ("basic checks passed", "basic checks passed"),
            (
                "got eyJhbGciOiJIUzI1NiJ9.eyJzdWIi.c2ln-_x ok",
                "got [hidden] ok",
            ),
            (
                "GET https://a.org/x?id=5&k=v done",
                "GET https://a.org/x?[hidden] done",
            ),
            (
                "GET https://me:pa/ss@a.org/x#frag",
                "GET https://[hidden]@a.org/x#[hidden]",
            ),
            ("GET https://a.org/@me/feed", "GET https://a.org/@me/feed"),
            ("key -----BEGIN RSA PRIVATE KEY-----\nMII", "key [hidden]"),
            ("the token was refused", "the token was refused"),
            ("pin=1234", "pin=[hidden]"),
            ("spinner: on", "spinner: on"),
            ("password=", "password="),
            ("пароль password=ключ", "пароль password=[hidden]"),
        ];
        for (text, expected) in cases {
            assert_eq!(scrub(text), expected, "{text}");
        }
    }

    #[test]
    fn odd_text_is_cut_at_a_character() {
        for text in [
            "",
            "\\",
            "token=\\",
            "token=\"é",
            "token='\\é",
            "://",
            "a://@",
            "eyJ",
            "token:\\\"é",
        ] {
            scrub(text);
        }
        assert_eq!(cut("ééé".into(), 6), "ééé");
        assert_eq!(cut("éééé".into(), 6), "é…");
    }

    /// The book counts the bytes of a text, not what was allocated for it.
    #[test]
    fn a_cut_text_keeps_no_spare_memory() {
        assert!(cut("a".repeat(1024 * 1024), 128).capacity() <= 128);
        let mut short = String::with_capacity(1024 * 1024);
        short.push('a');
        assert!(cut(short, 128).capacity() <= 128);
    }
}
