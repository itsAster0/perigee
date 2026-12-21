//! Unicode-aware case folding, text normalization, and natural string comparison (pure Rust, zero
//! external dependencies).

use std::cmp::Ordering;

/// Performs Unicode case folding suitable for case-insensitive matching and sorting.
///
/// Uses Rust's built-in Unicode lowercase tables plus full multi-character folds (`ß`/`ẞ` → `"ss"`,
/// final sigma `ς` → `σ`, Kelvin `K` → `k`, long s `ſ` → `s`, micro `µ` → `μ`, Turkish `İ` → `i`).
pub fn case_fold(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        push_case_folded(&mut out, ch);
    }
    out
}

pub(crate) fn push_case_folded(out: &mut String, ch: char) {
    if ch.is_ascii() {
        out.push(ch.to_ascii_lowercase());
        return;
    }
    match ch {
        '\u{00DF}' | '\u{1E9E}' => out.push_str("ss"), // ß, ẞ
        '\u{0130}' => out.push('i'),                   // İ (Latin capital I with dot above)
        '\u{017F}' => out.push('s'),                   // ſ (Latin small long s)
        '\u{00B5}' => out.push('\u{03BC}'),            // µ -> μ
        '\u{03C2}' => out.push('\u{03C3}'),            // ς -> σ
        '\u{212A}' => out.push('k'),                   // K (Kelvin sign)
        '\u{212B}' => out.push('\u{00E5}'),            // Å (Angstrom sign) -> å
        '\u{FB00}' => out.push_str("ff"),
        '\u{FB01}' => out.push_str("fi"),
        '\u{FB02}' => out.push_str("fl"),
        '\u{FB03}' => out.push_str("ffi"),
        '\u{FB04}' => out.push_str("ffl"),
        '\u{FB05}' | '\u{FB06}' => out.push_str("st"),
        other => {
            for lower in other.to_lowercase() {
                if lower == '\u{03C2}' {
                    out.push('\u{03C3}');
                } else {
                    out.push(lower);
                }
            }
        }
    }
}

/// Normalizes text with configurable trimming, Unicode whitespace collapsing, Unicode case
/// folding, and Latin diacritic folding/stripping.
pub fn normalize_text(
    input: &str,
    trim: bool,
    collapse_whitespace: bool,
    fold_case: bool,
    strip_diacritics: bool,
) -> String {
    let src = if trim { input.trim() } else { input };
    let mut out = String::with_capacity(src.len());
    let mut prev_space = false;

    for ch in src.chars() {
        if collapse_whitespace && ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
            continue;
        }
        prev_space = false;

        if strip_diacritics {
            if is_combining_diacritic(ch) {
                continue;
            }
            if let Some(folded) = strip_latin_diacritic(ch) {
                if fold_case {
                    for c in folded.chars() {
                        push_case_folded(&mut out, c);
                    }
                } else {
                    out.push_str(folded);
                }
                continue;
            }
        }

        if fold_case {
            push_case_folded(&mut out, ch);
        } else {
            out.push(ch);
        }
    }

    if trim && collapse_whitespace && out.ends_with(' ') {
        out.pop();
    }
    out
}

fn is_combining_diacritic(ch: char) -> bool {
    matches!(
        ch,
        '\u{0300}'..='\u{036F}'
            | '\u{1AB0}'..='\u{1AFF}'
            | '\u{1DC0}'..='\u{1DFF}'
            | '\u{20D0}'..='\u{20FF}'
            | '\u{FE20}'..='\u{FE2F}'
    )
}

/// Maps common precomposed Latin-1 / Latin Extended-A characters to base ASCII letters.
fn strip_latin_diacritic(ch: char) -> Option<&'static str> {
    Some(match ch {
        'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' | 'Ā' | 'Ă' | 'Ą' => "A",
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => "a",
        'Æ' => "AE",
        'æ' => "ae",
        'Ç' | 'Ć' | 'Ĉ' | 'Ċ' | 'Č' => "C",
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => "c",
        'Ð' | 'Ď' | 'Đ' => "D",
        'ð' | 'ď' | 'đ' => "d",
        'È' | 'É' | 'Ê' | 'Ë' | 'Ē' | 'Ĕ' | 'Ė' | 'Ę' | 'Ě' => "E",
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
        'Ĝ' | 'Ğ' | 'Ġ' | 'Ģ' => "G",
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
        'Ĥ' | 'Ħ' => "H",
        'ĥ' | 'ħ' => "h",
        'Ì' | 'Í' | 'Î' | 'Ï' | 'Ĩ' | 'Ī' | 'Ĭ' | 'Į' | 'İ' => "I",
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => "i",
        'Ĵ' => "J",
        'ĵ' => "j",
        'Ķ' => "K",
        'ķ' => "k",
        'Ĺ' | 'Ļ' | 'Ľ' | 'Ŀ' | 'Ł' => "L",
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => "l",
        'Ñ' | 'Ń' | 'Ņ' | 'Ň' => "N",
        'ñ' | 'ń' | 'ņ' | 'ň' => "n",
        'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'Ø' | 'Ō' | 'Ŏ' | 'Ő' => "O",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => "o",
        'Œ' => "OE",
        'œ' => "oe",
        'Ŕ' | 'Ŗ' | 'Ř' => "R",
        'ŕ' | 'ŗ' | 'ř' => "r",
        'Ś' | 'Ŝ' | 'Ş' | 'Š' | 'Ș' => "S",
        'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => "s",
        'ß' => "ss",
        'ẞ' => "SS",
        'Ţ' | 'Ť' | 'Ŧ' | 'Ț' => "T",
        'ţ' | 'ť' | 'ŧ' | 'ț' => "t",
        'Ù' | 'Ú' | 'Û' | 'Ü' | 'Ũ' | 'Ū' | 'Ŭ' | 'Ů' | 'Ű' | 'Ų' => "U",
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => "u",
        'Ŵ' => "W",
        'ŵ' => "w",
        'Ý' | 'Ÿ' | 'Ŷ' => "Y",
        'ý' | 'ÿ' | 'ŷ' => "y",
        'Ź' | 'Ż' | 'Ž' => "Z",
        'ź' | 'ż' | 'ž' => "z",
        _ => return None,
    })
}

/// Compares two strings using natural ordering for embedded ASCII digit runs (`"Item 2" < "Item 10"`).
///
/// Arbitrary-length digit runs are compared by value without integer overflow; ties in numeric value
/// break by fewer leading zeros (`"1" < "01"`), and non-digit runs use Unicode case folding when
/// `case_sensitive` is `false`.
pub fn natural_compare(a: &str, b: &str, case_sensitive: bool) -> Ordering {
    if case_sensitive {
        natural_compare_raw(a, b)
    } else {
        let fa = case_fold(a);
        let fb = case_fold(b);
        natural_compare_raw(&fa, &fb)
    }
}

/// Compares two pre-folded (or exact) strings using natural ordering on embedded ASCII digit runs.
pub(crate) fn natural_compare_raw(a: &str, b: &str) -> Ordering {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let mut ia = 0usize;
    let mut ib = 0usize;
    let mut leading_zero_tie: Ordering = Ordering::Equal;

    while ia < ab.len() && ib < bb.len() {
        let da = ab[ia].is_ascii_digit();
        let db = bb[ib].is_ascii_digit();
        if da && db {
            let start_a = ia;
            while ia < ab.len() && ab[ia].is_ascii_digit() {
                ia += 1;
            }
            let start_b = ib;
            while ib < bb.len() && bb[ib].is_ascii_digit() {
                ib += 1;
            }
            let run_a = &ab[start_a..ia];
            let run_b = &bb[start_b..ib];
            let trim_a = trim_leading_zeros(run_a);
            let trim_b = trim_leading_zeros(run_b);

            let num_ord = trim_a
                .len()
                .cmp(&trim_b.len())
                .then_with(|| trim_a.cmp(trim_b));
            if num_ord != Ordering::Equal {
                return num_ord;
            }
            if leading_zero_tie == Ordering::Equal {
                // Fewer leading zeros orders first ("1" before "01").
                leading_zero_tie = run_a.len().cmp(&run_b.len());
            }
        } else {
            let ca = next_char(a, ia);
            let cb = next_char(b, ib);
            if ca != cb {
                return ca.cmp(&cb);
            }
            ia += ca.len_utf8();
            ib += cb.len_utf8();
        }
    }

    ab.len()
        .saturating_sub(ia)
        .cmp(&bb.len().saturating_sub(ib))
        .then(leading_zero_tie)
}

fn trim_leading_zeros(digits: &[u8]) -> &[u8] {
    let first_nonzero = digits
        .iter()
        .position(|&b| b != b'0')
        .unwrap_or(digits.len());
    &digits[first_nonzero..]
}

fn next_char(s: &str, byte_idx: usize) -> char {
    s[byte_idx..].chars().next().unwrap_or('\0')
}
