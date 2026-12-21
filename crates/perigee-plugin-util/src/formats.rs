//! Pure-Rust RFC 4180 CSV/TSV parse & encode, URL query-string helpers, and linear-time HTML
//! entity escape/unescape (zero regex, zero external dependencies).

use perigee_types::ModuleFault;

use crate::encoding::{form_decode, url_encode};

/// Parses RFC 4180 CSV/TSV text into rows of string cells, enforcing row and cell limits.
pub fn csv_parse(
    input: &str,
    delimiter: u8,
    trim_empty_trailing: bool,
    max_rows: usize,
    max_cells: usize,
) -> Result<Vec<Vec<String>>, ModuleFault> {
    if delimiter == b'"' || delimiter == b'\r' || delimiter == b'\n' || !delimiter.is_ascii() {
        return Err(ModuleFault::invalid_argument(
            "delimiter must be a single printable or tab ASCII byte (not quote or newline)",
        ));
    }
    if input.is_empty() {
        return Ok(Vec::new());
    }

    let bytes = input.as_bytes();
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut cell = String::new();
    let mut cells_total = 0usize;
    let mut i = 0usize;
    let mut at_field_start = true;
    let mut saw_field_in_row = false;

    while i < bytes.len() {
        if at_field_start && bytes[i] == b'"' {
            saw_field_in_row = true;
            at_field_start = false;
            i += 1;
            let mut closed = false;
            while i < bytes.len() {
                if bytes[i] == b'"' {
                    if i + 1 < bytes.len() && bytes[i + 1] == b'"' {
                        cell.push('"');
                        i += 2;
                    } else {
                        i += 1;
                        closed = true;
                        break;
                    }
                } else {
                    let ch = input[i..].chars().next().expect("valid utf8");
                    cell.push(ch);
                    i += ch.len_utf8();
                }
            }
            if !closed {
                return Err(ModuleFault::invalid_argument(
                    "unterminated quoted CSV field",
                ));
            }
            if i < bytes.len() && bytes[i] != delimiter && bytes[i] != b'\r' && bytes[i] != b'\n' {
                return Err(ModuleFault::invalid_argument(
                    "unexpected character after closing CSV quote",
                ));
            }
            continue;
        }

        if bytes[i] == delimiter {
            cells_total += 1;
            if cells_total > max_cells {
                return Err(ModuleFault::limit("CSV exceeds max_cells"));
            }
            row.push(std::mem::take(&mut cell));
            saw_field_in_row = true;
            at_field_start = true;
            i += 1;
            continue;
        }

        if bytes[i] == b'\r' || bytes[i] == b'\n' {
            cells_total += 1;
            if cells_total > max_cells {
                return Err(ModuleFault::limit("CSV exceeds max_cells"));
            }
            row.push(std::mem::take(&mut cell));
            if rows.len() >= max_rows {
                return Err(ModuleFault::limit("CSV exceeds max_rows"));
            }
            rows.push(std::mem::take(&mut row));
            if bytes[i] == b'\r' && i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                i += 2;
            } else {
                i += 1;
            }
            at_field_start = true;
            saw_field_in_row = false;
            continue;
        }

        saw_field_in_row = true;
        at_field_start = false;
        let ch = input[i..].chars().next().expect("valid utf8");
        cell.push(ch);
        i += ch.len_utf8();
    }

    if saw_field_in_row || (!trim_empty_trailing && !rows.is_empty()) {
        cells_total += 1;
        if cells_total > max_cells {
            return Err(ModuleFault::limit("CSV exceeds max_cells"));
        }
        row.push(cell);
        if rows.len() >= max_rows {
            return Err(ModuleFault::limit("CSV exceeds max_rows"));
        }
        rows.push(row);
    }

    Ok(rows)
}

/// Encodes rows of string cells as RFC 4180 CSV/TSV, enforcing an output byte cap.
pub fn csv_encode(
    rows: &[Vec<String>],
    delimiter: u8,
    crlf: bool,
    max_output_bytes: usize,
) -> Result<String, ModuleFault> {
    if delimiter == b'"' || delimiter == b'\r' || delimiter == b'\n' || !delimiter.is_ascii() {
        return Err(ModuleFault::invalid_argument(
            "delimiter must be a single printable or tab ASCII byte (not quote or newline)",
        ));
    }
    let delim_ch = delimiter as char;
    let line_end = if crlf { "\r\n" } else { "\n" };
    let mut out = String::new();

    for (row_idx, row) in rows.iter().enumerate() {
        if row_idx > 0 {
            out.push_str(line_end);
        }
        for (col_idx, field) in row.iter().enumerate() {
            if col_idx > 0 {
                out.push(delim_ch);
            }
            let needs_quote = field
                .bytes()
                .any(|b| b == delimiter || b == b'"' || b == b'\n' || b == b'\r');
            if needs_quote {
                out.push('"');
                for ch in field.chars() {
                    if ch == '"' {
                        out.push_str("\"\"");
                    } else {
                        out.push(ch);
                    }
                }
                out.push('"');
            } else {
                out.push_str(field);
            }
            if out.len() > max_output_bytes {
                return Err(ModuleFault::limit("encoded CSV exceeds max_input_bytes"));
            }
        }
    }

    if out.len() > max_output_bytes {
        return Err(ModuleFault::limit("encoded CSV exceeds max_input_bytes"));
    }
    Ok(out)
}

/// Parses a query string (`"a=1&b=2"`, `"?a=1&b=2"`, or a full URL `"https://host/p?a=1#frag"`).
pub fn query_parse(input: &str) -> Result<Vec<(String, String)>, &'static str> {
    let without_frag = input.split_once('#').map_or(input, |(before, _)| before);
    let query = if let Some((_, after_q)) = without_frag.split_once('?') {
        after_q
    } else if without_frag.contains("://") {
        // Full URL with no `?` query string.
        return Ok(Vec::new());
    } else {
        without_frag
    };
    form_decode(query)
}

/// Builds an RFC 3986 percent-encoded query string, optionally appending it to `base_url` while
/// preserving any existing query string and `#fragment`.
pub fn query_build(pairs: &[(String, String)], base_url: Option<&str>) -> String {
    let mut encoded = String::new();
    for (idx, (name, value)) in pairs.iter().enumerate() {
        if idx > 0 {
            encoded.push('&');
        }
        encoded.push_str(&url_encode(name));
        encoded.push('=');
        encoded.push_str(&url_encode(value));
    }

    let Some(base) = base_url else {
        return encoded;
    };
    if encoded.is_empty() {
        return base.to_owned();
    }

    let (before_frag, frag) = match base.split_once('#') {
        Some((b, f)) => (b, Some(f)),
        None => (base, None),
    };
    let sep = if let Some((_, existing_q)) = before_frag.split_once('?') {
        if existing_q.is_empty() || existing_q.ends_with('&') {
            ""
        } else {
            "&"
        }
    } else {
        "?"
    };
    let mut out = String::with_capacity(base.len() + encoded.len() + 2);
    out.push_str(before_frag);
    out.push_str(sep);
    out.push_str(&encoded);
    if let Some(f) = frag {
        out.push('#');
        out.push_str(f);
    }
    out
}

/// Escapes HTML special characters (`&`, `<`, `>`, `"`, `'`) in a single linear pass.
pub fn html_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

/// Decodes HTML named, decimal (`&#NNN;`), and hexadecimal (`&#xHHH;`) character references in a
/// single linear pass (zero regex, zero backtracking). Unrecognized or malformed sequences are left
/// intact.
pub fn html_unescape(input: &str) -> String {
    if !input.contains('&') {
        return input.to_owned();
    }
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'&' {
            // Look ahead at most 16 bytes for a `;` terminator.
            let max_end = (i + 18).min(bytes.len());
            if let Some(rel_semi) = bytes[i + 1..max_end].iter().position(|&b| b == b';') {
                let entity = &input[i + 1..i + 1 + rel_semi];
                if let Some(decoded) = decode_html_entity(entity) {
                    out.push(decoded);
                    i = i + 2 + rel_semi;
                    continue;
                }
            }
        }
        let ch = input[i..].chars().next().expect("valid utf8");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn decode_html_entity(entity: &str) -> Option<char> {
    if let Some(num) = entity.strip_prefix('#') {
        let code = if let Some(hex) = num.strip_prefix('x').or_else(|| num.strip_prefix('X')) {
            if hex.is_empty() || hex.len() > 8 {
                return None;
            }
            u32::from_str_radix(hex, 16).ok()?
        } else {
            if num.is_empty() || num.len() > 10 {
                return None;
            }
            num.parse::<u32>().ok()?
        };
        return Some(html_numeric_codepoint(code));
    }
    NAMED_ENTITIES
        .binary_search_by_key(&entity, |&(name, _)| name)
        .ok()
        .map(|idx| NAMED_ENTITIES[idx].1)
}

/// Maps numeric character references following the HTML5 replacement table for NUL/Windows-1252 C1
/// controls and out-of-range/surrogate scalars.
fn html_numeric_codepoint(code: u32) -> char {
    match code {
        0x00 => '\u{FFFD}',
        0x80 => '\u{20AC}',
        0x82 => '\u{201A}',
        0x83 => '\u{0192}',
        0x84 => '\u{201E}',
        0x85 => '\u{2026}',
        0x86 => '\u{2020}',
        0x87 => '\u{2021}',
        0x88 => '\u{02C6}',
        0x89 => '\u{2030}',
        0x8A => '\u{0160}',
        0x8B => '\u{2039}',
        0x8C => '\u{0152}',
        0x8E => '\u{017D}',
        0x91 => '\u{2018}',
        0x92 => '\u{2019}',
        0x93 => '\u{201C}',
        0x94 => '\u{201D}',
        0x95 => '\u{2022}',
        0x96 => '\u{2013}',
        0x97 => '\u{2014}',
        0x98 => '\u{02DC}',
        0x99 => '\u{2122}',
        0x9A => '\u{0161}',
        0x9B => '\u{203A}',
        0x9C => '\u{0153}',
        0x9E => '\u{017E}',
        0x9F => '\u{0178}',
        other => char::from_u32(other).unwrap_or('\u{FFFD}'),
    }
}

/// Sorted table of common HTML5 named character references for O(log N) binary search.
const NAMED_ENTITIES: &[(&str, char)] = &[
    ("AMP", '&'),
    ("COPY", '\u{00A9}'),
    ("GT", '>'),
    ("LT", '<'),
    ("QUOT", '"'),
    ("REG", '\u{00AE}'),
    ("acute", '\u{00B4}'),
    ("amp", '&'),
    ("apos", '\''),
    ("brvbar", '\u{00A6}'),
    ("bull", '\u{2022}'),
    ("cedil", '\u{00B8}'),
    ("cent", '\u{00A2}'),
    ("check", '\u{2713}'),
    ("copy", '\u{00A9}'),
    ("curren", '\u{00A4}'),
    ("dagger", '\u{2020}'),
    ("darr", '\u{2193}'),
    ("deg", '\u{00B0}'),
    ("divide", '\u{00F7}'),
    ("emsp", '\u{2003}'),
    ("ensp", '\u{2002}'),
    ("euro", '\u{20AC}'),
    ("frac12", '\u{00BD}'),
    ("frac14", '\u{00BC}'),
    ("frac34", '\u{00BE}'),
    ("gt", '>'),
    ("harr", '\u{2194}'),
    ("hellip", '\u{2026}'),
    ("iexcl", '\u{00A1}'),
    ("iquest", '\u{00BF}'),
    ("laquo", '\u{00AB}'),
    ("larr", '\u{2190}'),
    ("ldquo", '\u{201C}'),
    ("lsquo", '\u{2018}'),
    ("lt", '<'),
    ("macr", '\u{00AF}'),
    ("mdash", '\u{2014}'),
    ("micro", '\u{00B5}'),
    ("middot", '\u{00B7}'),
    ("minus", '\u{2212}'),
    ("nbsp", '\u{00A0}'),
    ("ndash", '\u{2013}'),
    ("not", '\u{00AC}'),
    ("ordf", '\u{00AA}'),
    ("ordm", '\u{00BA}'),
    ("para", '\u{00B6}'),
    ("permil", '\u{2030}'),
    ("plusmn", '\u{00B1}'),
    ("pound", '\u{00A3}'),
    ("prime", '\u{2032}'),
    ("quot", '"'),
    ("raquo", '\u{00BB}'),
    ("rarr", '\u{2192}'),
    ("rdquo", '\u{201D}'),
    ("reg", '\u{00AE}'),
    ("rsquo", '\u{2019}'),
    ("sbquo", '\u{201A}'),
    ("sect", '\u{00A7}'),
    ("shy", '\u{00AD}'),
    ("sup1", '\u{00B9}'),
    ("sup2", '\u{00B2}'),
    ("sup3", '\u{00B3}'),
    ("thinsp", '\u{2009}'),
    ("times", '\u{00D7}'),
    ("trade", '\u{2122}'),
    ("uarr", '\u{2191}'),
    ("uml", '\u{00A8}'),
    ("yen", '\u{00A5}'),
    ("zwj", '\u{200D}'),
    ("zwnj", '\u{200C}'),
];
