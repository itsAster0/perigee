//! Pure-Rust URL parsing, form URL-encoding, and base64 helpers (zero external deps).

use std::collections::BTreeMap;

/// Parsed HTTP/HTTPS URL components used by [`crate::HttpPolicy`] and [`crate::CookieStore`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedUrl {
    pub raw: String,
    pub scheme: String,
    pub host: String,
    pub port: Option<u16>,
    pub path: String,
}

impl ParsedUrl {
    /// Parses an absolute `http://` or `https://` URL, rejecting credentials, whitespace,
    /// control characters, or malformed hosts/ports.
    pub fn parse(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err("URL must not be empty".into());
        }
        if trimmed.bytes().any(|b| b <= 0x20 || b == 0x7F) {
            return Err("URL contains whitespace or control characters".into());
        }
        let Some((scheme_raw, rest)) = trimmed.split_once("://") else {
            return Err("URL must include scheme (https:// or http://)".into());
        };
        let scheme = scheme_raw.to_ascii_lowercase();
        if scheme != "https" && scheme != "http" {
            return Err(format!("unsupported URL scheme `{scheme}`"));
        }
        let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let authority = &rest[..authority_end];
        if authority.is_empty() {
            return Err("URL is missing host".into());
        }
        if authority.contains('@') {
            return Err("URL userinfo credentials are not permitted".into());
        }
        let (host_raw, port) = if let Some(bracket_rest) = authority.strip_prefix('[') {
            let Some((ipv6, after)) = bracket_rest.split_once(']') else {
                return Err("unclosed IPv6 host literal".into());
            };
            let port = if let Some(port_str) = after.strip_prefix(':') {
                Some(
                    port_str
                        .parse::<u16>()
                        .map_err(|_| "invalid URL port".to_owned())?,
                )
            } else if after.is_empty() {
                None
            } else {
                return Err("invalid host authority".into());
            };
            (ipv6, port)
        } else if let Some((h, port_str)) = authority.rsplit_once(':') {
            let p = port_str
                .parse::<u16>()
                .map_err(|_| "invalid URL port".to_owned())?;
            (h, Some(p))
        } else {
            (authority, None)
        };
        let host = host_raw.to_ascii_lowercase();
        if host.is_empty() || host.starts_with('.') || host.ends_with('.') || host.contains("..") {
            return Err("invalid URL host".into());
        }
        let tail = &rest[authority_end..];
        let path_end = tail.find(['?', '#']).unwrap_or(tail.len());
        let path_part = &tail[..path_end];
        let path = if path_part.is_empty() {
            "/".to_owned()
        } else {
            path_part.to_owned()
        };
        Ok(Self {
            raw: trimmed.to_owned(),
            scheme,
            host,
            port,
            path,
        })
    }

    pub fn is_https(&self) -> bool {
        self.scheme == "https"
    }

    pub fn is_localhost(&self) -> bool {
        matches!(self.host.as_str(), "localhost" | "127.0.0.1" | "::1")
    }
}

/// Encodes a key/value map as `application/x-www-form-urlencoded` bytes.
pub fn encode_form_urlencoded(fields: &BTreeMap<String, String>) -> Vec<u8> {
    let mut out = String::new();
    for (idx, (k, v)) in fields.iter().enumerate() {
        if idx > 0 {
            out.push('&');
        }
        push_form_component(&mut out, k);
        out.push('=');
        push_form_component(&mut out, v);
    }
    out.into_bytes()
}

fn push_form_component(out: &mut String, input: &str) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for &b in input.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            _ => {
                out.push('%');
                out.push(HEX[(b >> 4) as usize] as char);
                out.push(HEX[(b & 0x0F) as usize] as char);
            }
        }
    }
}

const B64_ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn encode_base64(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 {
            u32::from(chunk[1])
        } else {
            0
        };
        let b2 = if chunk.len() > 2 {
            u32::from(chunk[2])
        } else {
            0
        };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64_ALPHABET[((n >> 18) & 0x3F) as usize] as char);
        out.push(B64_ALPHABET[((n >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(B64_ALPHABET[((n >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(B64_ALPHABET[(n & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

pub fn decode_base64(input: &str) -> Result<Vec<u8>, &'static str> {
    let bytes: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    if !bytes.len().is_multiple_of(4) {
        return Err("invalid base64 length");
    }
    let val = |b: u8| -> Result<u8, &'static str> {
        match b {
            b'A'..=b'Z' => Ok(b - b'A'),
            b'a'..=b'z' => Ok(b - b'a' + 26),
            b'0'..=b'9' => Ok(b - b'0' + 52),
            b'+' => Ok(62),
            b'/' => Ok(63),
            _ => Err("invalid base64 character"),
        }
    };
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for (idx, chunk) in bytes.as_chunks::<4>().0.iter().enumerate() {
        let is_last = (idx + 1) * 4 == bytes.len();
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;
        if chunk[2] == b'=' {
            if !is_last || chunk[3] != b'=' {
                return Err("invalid base64 padding");
            }
            out.push((a << 2) | (b >> 4));
        } else if chunk[3] == b'=' {
            if !is_last {
                return Err("invalid base64 padding");
            }
            let c = val(chunk[2])?;
            out.push((a << 2) | (b >> 4));
            out.push((b << 4) | (c >> 2));
        } else {
            let c = val(chunk[2])?;
            let d = val(chunk[3])?;
            out.push((a << 2) | (b >> 4));
            out.push((b << 4) | (c >> 2));
            out.push((c << 6) | d);
        }
    }
    Ok(out)
}

/// Extracts a filename from an HTTP `Content-Disposition` header, preferring RFC 5987
/// `filename*=UTF-8''...` over `filename="..."` or unquoted `filename=...`.
pub fn parse_content_disposition_filename(header: &str) -> Option<String> {
    let mut ext_name: Option<String> = None;
    let mut plain_name: Option<String> = None;

    for part in split_parameters(header).skip(1) {
        let Some((raw_key, raw_val)) = part.split_once('=') else {
            continue;
        };
        let key = raw_key.trim();
        let val = raw_val.trim();
        if key.eq_ignore_ascii_case("filename*") {
            // RFC 5987 format: charset'language'percent-encoded-value
            if let Some((_, after_charset)) = val.split_once('\'')
                && let Some((_, encoded)) = after_charset.split_once('\'')
                && let Some(decoded) = percent_decode_utf8(encoded.trim_matches('"'))
                && !decoded.trim().is_empty()
            {
                ext_name = Some(decoded);
            }
        } else if key.eq_ignore_ascii_case("filename") {
            let unquoted = if let Some(inner) = val.strip_prefix('"') {
                // The closing quote may be missing.
                unescape_quoted_string(inner.strip_suffix('"').unwrap_or(inner))
            } else {
                val.to_owned()
            };
            if !unquoted.trim().is_empty() {
                plain_name = Some(unquoted);
            }
        }
    }

    ext_name.or(plain_name)
}

/// Splits a header value at each `;` that isn't inside a quoted string.
fn split_parameters(header: &str) -> impl Iterator<Item = &str> {
    let (mut quoted, mut escaped) = (false, false);
    header.split(move |c| {
        let literal = escaped;
        escaped = quoted && !literal && c == '\\';
        if c == '"' && !literal {
            quoted = !quoted;
        }
        c == ';' && !quoted
    })
}

/// Extracts the last non-empty decoded path segment from a URL as a fallback download filename.
pub fn url_fallback_filename(url: &str) -> Option<String> {
    let without_frag = url.split_once('#').map_or(url, |(b, _)| b);
    let without_query = without_frag
        .split_once('?')
        .map_or(without_frag, |(b, _)| b);
    let after_scheme = without_query
        .split_once("://")
        .map_or(without_query, |(_, rest)| rest);
    let path = after_scheme.split_once('/').map(|(_, p)| p)?;
    let last = path.rsplit('/').find(|seg| !seg.is_empty())?;
    let decoded = percent_decode_utf8(last).unwrap_or_else(|| last.to_owned());
    let trimmed = decoded.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

fn unescape_quoted_string(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\'
            && let Some(escaped) = chars.next()
        {
            out.push(escaped);
            continue;
        }
        out.push(ch);
    }
    out
}

fn percent_decode_utf8(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16)?;
            let lo = (bytes[i + 2] as char).to_digit(16)?;
            out.push(((hi << 4) | lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::parse_content_disposition_filename;

    #[test]
    fn quoted_file_names_may_hold_separators() {
        let cases = [
            (r#"attachment; filename="Q1; final.pdf""#, "Q1; final.pdf"),
            (
                r#"attachment; filename="a\"; b.pdf"; size=3"#,
                r#"a"; b.pdf"#,
            ),
            (
                r#"attachment; x="filename=no.pdf; y"; filename=yes.pdf"#,
                "yes.pdf",
            ),
            (r#"attachment; filename="a=b.pdf""#, "a=b.pdf"),
            (
                r#"attachment; filename="plain.pdf"; filename*=UTF-8''caf%C3%A9%3B.pdf"#,
                "café;.pdf",
            ),
            (r#"attachment; filename="open; end.pdf"#, "open; end.pdf"),
        ];
        for (header, expected) in cases {
            assert_eq!(
                parse_content_disposition_filename(header).as_deref(),
                Some(expected),
                "{header}"
            );
        }
    }
}
