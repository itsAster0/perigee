//! Pure-Rust RFC 3986 URL encoding, `application/x-www-form-urlencoded`, Base64/Base64URL,
//! and hexadecimal helpers.

const HEX_UPPER: &[u8; 16] = b"0123456789ABCDEF";
const HEX_LOWER: &[u8; 16] = b"0123456789abcdef";

const B64_STD: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const B64_URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// Percent-encodes UTF-8 bytes according to RFC 3986 unreserved characters.
pub fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        if is_rfc3986_unreserved(b) {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX_UPPER[(b >> 4) as usize] as char);
            out.push(HEX_UPPER[(b & 0x0F) as usize] as char);
        }
    }
    out
}

/// Decodes an RFC 3986 percent-encoded UTF-8 string.
pub fn url_decode(input: &str) -> Result<String, &'static str> {
    percent_decode_bytes(input, false)
}

/// Encodes ordered `(name, value)` pairs as `application/x-www-form-urlencoded`.
pub fn form_encode(pairs: &[(String, String)]) -> String {
    let mut out = String::new();
    for (idx, (name, value)) in pairs.iter().enumerate() {
        if idx > 0 {
            out.push('&');
        }
        push_form_component(&mut out, name);
        out.push('=');
        push_form_component(&mut out, value);
    }
    out
}

/// Decodes an `application/x-www-form-urlencoded` string into ordered `(name, value)` pairs.
pub fn form_decode(input: &str) -> Result<Vec<(String, String)>, &'static str> {
    if input.is_empty() {
        return Ok(Vec::new());
    }
    let mut pairs = Vec::new();
    for part in input.split('&') {
        if part.is_empty() {
            continue;
        }
        let (raw_name, raw_val) = part.split_once('=').unwrap_or((part, ""));
        let name = percent_decode_bytes(raw_name, true)?;
        let value = percent_decode_bytes(raw_val, true)?;
        pairs.push((name, value));
    }
    Ok(pairs)
}

fn push_form_component(out: &mut String, input: &str) {
    for &b in input.as_bytes() {
        if is_rfc3986_unreserved(b) {
            out.push(b as char);
        } else if b == b' ' {
            out.push('+');
        } else {
            out.push('%');
            out.push(HEX_UPPER[(b >> 4) as usize] as char);
            out.push(HEX_UPPER[(b & 0x0F) as usize] as char);
        }
    }
}

fn is_rfc3986_unreserved(b: u8) -> bool {
    matches!(b, b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~')
}

fn percent_decode_bytes(input: &str, plus_as_space: bool) -> Result<String, &'static str> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                if i + 2 >= bytes.len() {
                    return Err("truncated percent escape");
                }
                let hi = hex_nibble(bytes[i + 1]).ok_or("invalid percent escape")?;
                let lo = hex_nibble(bytes[i + 2]).ok_or("invalid percent escape")?;
                out.push((hi << 4) | lo);
                i += 3;
            }
            b'+' if plus_as_space => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).map_err(|_| "decoded bytes are not valid UTF-8")
}

/// Encodes bytes as Base64 (standard padded when `url_safe == false`, URL-safe unpadded when `true`).
pub fn base64_encode(input: &[u8], url_safe: bool) -> String {
    let alphabet = if url_safe { B64_URL } else { B64_STD };
    let pad = !url_safe;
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
        out.push(alphabet[((n >> 18) & 0x3F) as usize] as char);
        out.push(alphabet[((n >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(alphabet[((n >> 6) & 0x3F) as usize] as char);
        } else if pad {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(alphabet[(n & 0x3F) as usize] as char);
        } else if pad {
            out.push('=');
        }
    }
    out
}

/// Decodes Base64 (standard or URL-safe, accepting padded or unpadded trailing quantum).
pub fn base64_decode(input: &str, url_safe: bool) -> Result<Vec<u8>, &'static str> {
    let filtered: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if filtered.is_empty() {
        return Ok(Vec::new());
    }
    // Strip up to 2 trailing '=' padding chars, validating alignment.
    let (body, pad_count) = if let Some(stripped) = filtered.strip_suffix(b"==") {
        (stripped, 2usize)
    } else if let Some(stripped) = filtered.strip_suffix(b"=") {
        (stripped, 1usize)
    } else {
        (filtered.as_slice(), 0usize)
    };
    if pad_count > 0 && !(body.len() + pad_count).is_multiple_of(4) {
        return Err("invalid base64 padding length");
    }
    if body.len() % 4 == 1 {
        return Err("invalid base64 length");
    }

    let val = |b: u8| -> Result<u8, &'static str> {
        match b {
            b'A'..=b'Z' => Ok(b - b'A'),
            b'a'..=b'z' => Ok(b - b'a' + 26),
            b'0'..=b'9' => Ok(b - b'0' + 52),
            b'+' if !url_safe => Ok(62),
            b'/' if !url_safe => Ok(63),
            b'-' if url_safe => Ok(62),
            b'_' if url_safe => Ok(63),
            _ => Err("invalid base64 character"),
        }
    };

    let mut out = Vec::with_capacity(body.len() * 3 / 4);
    let (chunks, rem) = body.as_chunks::<4>();
    for chunk in chunks {
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;
        let c = val(chunk[2])?;
        let d = val(chunk[3])?;
        out.push((a << 2) | (b >> 4));
        out.push((b << 4) | (c >> 2));
        out.push((c << 6) | d);
    }
    match rem.len() {
        0 => {}
        2 => {
            let a = val(rem[0])?;
            let b = val(rem[1])?;
            out.push((a << 2) | (b >> 4));
        }
        3 => {
            let a = val(rem[0])?;
            let b = val(rem[1])?;
            let c = val(rem[2])?;
            out.push((a << 2) | (b >> 4));
            out.push((b << 4) | (c >> 2));
        }
        _ => return Err("invalid base64 remainder"),
    }
    Ok(out)
}

/// Encodes arbitrary bytes as lowercase hexadecimal.
pub fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX_LOWER[(b >> 4) as usize] as char);
        out.push(HEX_LOWER[(b & 0x0F) as usize] as char);
    }
    out
}

/// Decodes a hexadecimal string into raw bytes.
pub fn hex_decode(input: &str) -> Result<Vec<u8>, &'static str> {
    let bytes = input.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return Err("hex string must have even length");
    }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        let hi = hex_nibble(pair[0]).ok_or("invalid hex character")?;
        let lo = hex_nibble(pair[1]).ok_or("invalid hex character")?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
