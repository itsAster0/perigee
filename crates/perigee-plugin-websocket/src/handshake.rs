//! The HTTP exchange that opens a WebSocket, without any I/O.

use perigee_sdk::{SocketError, SocketErrorKind};

use crate::url::SocketUrl;

/// More than any server needs for its answer.
pub const MAX_HEAD: usize = 16 * 1024;

const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// Headers that belong to the connection. A caller can't set them.
pub fn is_reserved(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.starts_with("sec-websocket-")
        || matches!(
            &*name,
            "host" | "connection" | "upgrade" | "content-length" | "transfer-encoding"
        )
}

/// A name or a protocol, as RFC 9110 defines a token.
pub fn is_token(text: &str) -> bool {
    !text.is_empty()
        && (text.bytes())
            .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte))
}

pub fn request(
    url: &SocketUrl,
    key: &str,
    protocols: &[String],
    headers: &[(String, String)],
) -> Vec<u8> {
    let mut out = format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n",
        url.target,
        url.authority()
    );
    if !protocols.is_empty() {
        out += &format!("Sec-WebSocket-Protocol: {}\r\n", protocols.join(", "));
    }
    for (name, value) in headers {
        out += &format!("{name}: {value}\r\n");
    }
    out += "\r\n";
    out.into_bytes()
}

/// Splits a complete head from the bytes after it.
pub fn split_head(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let end = bytes.windows(4).position(|four| four == b"\r\n\r\n")?;
    Some((&bytes[..end], &bytes[end + 4..]))
}

/// Name and value of each header, without the first line.
pub fn headers(head: &str) -> impl Iterator<Item = (&str, &str)> {
    (head.split("\r\n").skip(1))
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name, value.trim()))
}

fn broken(message: &'static str) -> SocketError {
    SocketError::new(SocketErrorKind::Protocol, message)
}

/// Checks the server's answer and returns the protocol it picked.
pub fn check(head: &[u8], key: &str, offered: &[String]) -> Result<Option<String>, SocketError> {
    let head = str::from_utf8(head).map_err(|_| broken("the server's answer isn't HTTP"))?;
    let status = (head.strip_prefix("HTTP/1.1 "))
        .and_then(|rest| rest.get(..3))
        .and_then(|status| status.parse::<u16>().ok())
        .ok_or(broken("the server's answer isn't HTTP"))?;
    if status != 101 {
        let refused = SocketErrorKind::Refused(status);
        return Err(SocketError::new(refused, "the server refused a WebSocket"));
    }
    let all = |wanted: &'static str| {
        headers(head)
            .filter(move |(name, _)| name.eq_ignore_ascii_case(wanted))
            .map(|(_, value)| value)
    };
    let lists = |name, word: &str| {
        all(name)
            .flat_map(|value| value.split(','))
            .any(|part| part.trim().eq_ignore_ascii_case(word))
    };
    if !lists("upgrade", "websocket") || !lists("connection", "upgrade") {
        return Err(broken("the server didn't switch to WebSocket"));
    }
    if !all("sec-websocket-accept").eq([accept(key).as_str()]) {
        return Err(broken("the server's answer belongs to another request"));
    }
    if all("sec-websocket-extensions").any(|value| !value.is_empty()) {
        return Err(broken("the server uses an extension that nobody asked for"));
    }
    let mut picked = all("sec-websocket-protocol");
    match (picked.next(), picked.next()) {
        (None, _) => Ok(None),
        (Some(one), None) if offered.iter().any(|offer| offer == one) => Ok(Some(one.to_owned())),
        _ => Err(broken("the server picked a protocol that nobody offered")),
    }
}

/// The answer that proves a server read this key.
pub fn accept(key: &str) -> String {
    base64(&sha1(format!("{key}{GUID}").as_bytes()))
}

pub fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let group = (0..3).fold(0, |group, n| {
            group << 8 | u32::from(chunk.get(n).copied().unwrap_or(0))
        });
        for n in 0..4 {
            let index = (group >> (18 - 6 * n) & 0x3F) as usize;
            out.push(if n <= chunk.len() {
                char::from(ALPHABET[index])
            } else {
                '='
            });
        }
    }
    out
}

/// RFC 3174. The protocol only uses it to tell servers apart that don't speak WebSocket.
fn sha1(input: &[u8]) -> [u8; 20] {
    let mut state: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];
    let mut data = input.to_vec();
    data.push(0x80);
    data.resize(data.len().next_multiple_of(64), 0);
    if data.len() - input.len() < 9 {
        data.resize(data.len() + 64, 0);
    }
    let length = data.len() - 8;
    data[length..].copy_from_slice(&(input.len() as u64 * 8).to_be_bytes());
    for block in data.as_chunks::<64>().0 {
        let mut words = [0u32; 80];
        for (word, bytes) in words.iter_mut().zip(block.as_chunks::<4>().0) {
            *word = u32::from_be_bytes(*bytes);
        }
        for n in 16..80 {
            words[n] = (words[n - 3] ^ words[n - 8] ^ words[n - 14] ^ words[n - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = state;
        for (n, word) in words.iter().enumerate() {
            let (mix, constant) = match n {
                0..20 => ((b & c) | (!b & d), 0x5A82_7999),
                20..40 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..60 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let next = (a.rotate_left(5))
                .wrapping_add(mix)
                .wrapping_add(e)
                .wrapping_add(constant)
                .wrapping_add(*word);
            (e, d, c, b, a) = (d, c, b.rotate_left(30), a, next);
        }
        for (sum, add) in state.iter_mut().zip([a, b, c, d, e]) {
            *sum = sum.wrapping_add(add);
        }
    }
    let mut out = [0; 20];
    for (bytes, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(state) {
        *bytes = word.to_be_bytes();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";

    fn answer(lines: &[&str]) -> Result<Option<String>, SocketErrorKind> {
        let head = lines.join("\r\n");
        check(head.as_bytes(), KEY, &["chat".into(), "v2".into()]).map_err(|error| error.kind)
    }

    #[test]
    fn hashes_match_their_standards() {
        let hex = |bytes: [u8; 20]| bytes.map(|byte| format!("{byte:02x}")).concat();
        assert_eq!(
            hex(sha1(b"abc")),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(hex(sha1(b"")), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        let two_blocks = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
        assert_eq!(
            hex(sha1(two_blocks)),
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
        );
        // Every length around the padding.
        for length in 54..=65 {
            assert_ne!(sha1(&vec![0; length]), sha1(&vec![0; length + 1]));
        }
        for (plain, encoded) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v")] {
            assert_eq!(base64(plain.as_bytes()), encoded);
        }
        // Section 1.3 of RFC 6455.
        assert_eq!(accept(KEY), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    }

    #[test]
    fn accepts_only_a_complete_switch() {
        let ok = [
            "HTTP/1.1 101 Switching Protocols",
            "upgrade: WebSocket",
            "Connection: keep-alive, Upgrade",
            "Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=",
        ];
        assert_eq!(answer(&ok), Ok(None));
        let with = |line| answer(&[&ok[..], &[line]].concat());
        let chat = with("Sec-WebSocket-Protocol: chat");
        assert_eq!(chat, Ok(Some("chat".into())));
        for line in [
            "Sec-WebSocket-Protocol: other",
            "Sec-WebSocket-Protocol: chat, v2",
            "Sec-WebSocket-Extensions: permessage-deflate",
            "Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=",
        ] {
            assert_eq!(with(line), Err(SocketErrorKind::Protocol), "{line}");
        }
        for missing in 1..ok.len() {
            let mut lines = ok.to_vec();
            lines.remove(missing);
            assert_eq!(answer(&lines), Err(SocketErrorKind::Protocol));
        }
        assert_eq!(
            answer(&["HTTP/1.1 403 Forbidden"]),
            Err(SocketErrorKind::Refused(403))
        );
        assert_eq!(answer(&["SSH-2.0"]), Err(SocketErrorKind::Protocol));
    }
}
