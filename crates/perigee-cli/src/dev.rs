//! Debug-only hot-reload and inspector WebSocket server (`perigee dev`).
//!
//! Pure safe Rust implementing RFC 6455 WebSocket framing and RFC 3174 SHA-1 with zero extra
//! dependencies. This lives only in the developer CLI and is never compiled into shipped apps.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime};

use perigee_types::pack::Installed;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::app::App;
use crate::outputs::Mode;
use crate::{Result, check, pack, plugin};

/// RFC 6455 Section 1.3 handshake GUID.
const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// Maximum HTTP upgrade header size accepted from a WebSocket client.
const MAX_HTTP_HEADER_BYTES: usize = 16 * 1024;

/// Maximum WebSocket frame or assembled message payload (matches `MAX_BUNDLE_BYTES`).
const MAX_WS_FRAME_BYTES: usize = 16 * 1024 * 1024;

/// Maximum RFC 6455 control frame payload length.
const MAX_CONTROL_PAYLOAD: usize = 125;

/// Default port for `perigee dev`.
pub const DEFAULT_PORT: u16 = 8089;

// ---------------------------------------------------------------------------
// RFC 3174 SHA-1 (used exclusively for RFC 6455 Sec-WebSocket-Accept)
// ---------------------------------------------------------------------------

/// Computes the 20-byte RFC 3174 SHA-1 digest of `input`.
pub fn sha1(input: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;

    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut msg = Vec::with_capacity((input.len() + 9).div_ceil(64) * 64);
    msg.extend_from_slice(input);
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for (i, &word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(word);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }

        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut out = [0u8; 20];
    out[0..4].copy_from_slice(&h0.to_be_bytes());
    out[4..8].copy_from_slice(&h1.to_be_bytes());
    out[8..12].copy_from_slice(&h2.to_be_bytes());
    out[12..16].copy_from_slice(&h3.to_be_bytes());
    out[16..20].copy_from_slice(&h4.to_be_bytes());
    out
}

// ---------------------------------------------------------------------------
// RFC 4648 Base64
// ---------------------------------------------------------------------------

const B64_TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Encodes `input` as standard padded Base64.
pub fn base64_encode(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        let n = (u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2);
        out.push(B64_TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(B64_TABLE[((n >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(B64_TABLE[((n >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(B64_TABLE[(n & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Decodes standard padded Base64.
pub fn base64_decode(input: &str) -> Result<Vec<u8>> {
    let bytes = input.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return Err("invalid base64 length".to_owned());
    }
    let val = |b: u8| -> Result<u8> {
        match b {
            b'A'..=b'Z' => Ok(b - b'A'),
            b'a'..=b'z' => Ok(b - b'a' + 26),
            b'0'..=b'9' => Ok(b - b'0' + 52),
            b'+' => Ok(62),
            b'/' => Ok(63),
            _ => Err(format!("invalid base64 byte 0x{b:02x}")),
        }
    };
    let mut out = Vec::with_capacity((bytes.len() / 4) * 3);
    for (idx, chunk) in bytes.as_chunks::<4>().0.iter().enumerate() {
        let is_last = (idx + 1) * 4 == bytes.len();
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;
        match (chunk[2], chunk[3]) {
            (b'=', b'=') if is_last => {
                out.push((a << 2) | (b >> 4));
            }
            (c, b'=') if is_last => {
                let c = val(c)?;
                out.push((a << 2) | (b >> 4));
                out.push((b << 4) | (c >> 2));
            }
            (c, d) => {
                let c = val(c)?;
                let d = val(d)?;
                out.push((a << 2) | (b >> 4));
                out.push((b << 4) | (c >> 2));
                out.push((c << 6) | d);
            }
        }
    }
    Ok(out)
}

/// Computes the RFC 6455 `Sec-WebSocket-Accept` header value for `key`.
pub fn websocket_accept(key: &str) -> String {
    let mut buf = Vec::with_capacity(key.len() + WS_GUID.len());
    buf.extend_from_slice(key.trim().as_bytes());
    buf.extend_from_slice(WS_GUID.as_bytes());
    base64_encode(&sha1(&buf))
}

// ---------------------------------------------------------------------------
// RFC 6455 WebSocket Framing
// ---------------------------------------------------------------------------

/// A decoded WebSocket message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WsMessage {
    Text(String),
    Binary(Vec<u8>),
    Ping(Vec<u8>),
    Pong(Vec<u8>),
    Close(Option<u16>, String),
}

fn read_http_headers<R: BufRead>(reader: &mut R) -> io::Result<Vec<String>> {
    let mut lines = Vec::new();
    let mut total = 0usize;
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "connection closed during HTTP handshake",
            ));
        }
        total = total.saturating_add(n);
        if total > MAX_HTTP_HEADER_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "HTTP handshake headers exceed limit",
            ));
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            return Ok(lines);
        }
        lines.push(trimmed.to_owned());
    }
}

fn parse_headers(lines: &[String]) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            map.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
        }
    }
    map
}

enum HandshakeError {
    BadRequest,
    Forbidden,
}

fn read_server_handshake(
    reader: &mut BufReader<TcpStream>,
) -> std::result::Result<String, HandshakeError> {
    let lines = read_http_headers(reader).map_err(|_| HandshakeError::BadRequest)?;
    let request_line = lines.first().ok_or(HandshakeError::BadRequest)?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let _path = parts.next().unwrap_or("");
    let version = parts.next().unwrap_or("");
    if method != "GET" || !version.starts_with("HTTP/1.") {
        return Err(HandshakeError::BadRequest);
    }
    // Native dev tools and debug hosts send no Origin header. Reject any browser Origin
    // (including `null` or duplicate headers) to block cross-site WebSocket hijacking.
    let has_origin = lines[1..].iter().any(|line| {
        line.split_once(':')
            .is_some_and(|(k, _)| k.trim().eq_ignore_ascii_case("origin"))
    });
    if has_origin {
        return Err(HandshakeError::Forbidden);
    }
    let headers = parse_headers(&lines[1..]);
    let upgrade_ok = headers
        .get("upgrade")
        .is_some_and(|v| v.eq_ignore_ascii_case("websocket"));
    let connection_ok = headers.get("connection").is_some_and(|v| {
        v.split(',')
            .any(|token| token.trim().eq_ignore_ascii_case("upgrade"))
    });
    let version_ok = headers
        .get("sec-websocket-version")
        .is_some_and(|v| v.trim() == "13");
    let key = headers
        .get("sec-websocket-key")
        .map(String::as_str)
        .filter(|k| !k.trim().is_empty())
        .ok_or(HandshakeError::BadRequest)?;
    if !upgrade_ok || !connection_ok || !version_ok {
        return Err(HandshakeError::BadRequest);
    }
    let accept = websocket_accept(key);
    Ok(format!(
        "HTTP/1.1 101 Switching Protocols\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Accept: {accept}\r\n\r\n"
    ))
}

fn read_raw_frame<R: Read>(reader: &mut R, expect_masked: bool) -> io::Result<(bool, u8, Vec<u8>)> {
    let mut head = [0u8; 2];
    reader.read_exact(&mut head)?;
    let fin = (head[0] & 0x80) != 0;
    let rsv = head[0] & 0x70;
    if rsv != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "non-zero RSV bits in WebSocket frame",
        ));
    }
    let opcode = head[0] & 0x0F;
    let masked = (head[1] & 0x80) != 0;
    if masked != expect_masked {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            if expect_masked {
                "client frame must be masked"
            } else {
                "server frame must not be masked"
            },
        ));
    }
    let len_code = head[1] & 0x7F;
    let payload_len: usize = match len_code {
        0..=125 => usize::from(len_code),
        126 => {
            let mut ext = [0u8; 2];
            reader.read_exact(&mut ext)?;
            usize::from(u16::from_be_bytes(ext))
        }
        127 => {
            let mut ext = [0u8; 8];
            reader.read_exact(&mut ext)?;
            let raw = u64::from_be_bytes(ext);
            usize::try_from(raw)
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "frame too large"))?
        }
        _ => unreachable!(),
    };
    let is_control = (opcode & 0x08) != 0;
    if is_control && (!fin || payload_len > MAX_CONTROL_PAYLOAD) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid WebSocket control frame",
        ));
    }
    if payload_len > MAX_WS_FRAME_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "WebSocket frame exceeds limit",
        ));
    }
    let mask_key = if masked {
        let mut key = [0u8; 4];
        reader.read_exact(&mut key)?;
        Some(key)
    } else {
        None
    };
    let mut payload = vec![0u8; payload_len];
    reader.read_exact(&mut payload)?;
    if let Some(key) = mask_key {
        for (i, byte) in payload.iter_mut().enumerate() {
            *byte ^= key[i % 4];
        }
    }
    Ok((fin, opcode, payload))
}

fn decode_close(payload: &[u8]) -> io::Result<WsMessage> {
    if payload.is_empty() {
        return Ok(WsMessage::Close(None, String::new()));
    }
    if payload.len() < 2 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "truncated close payload",
        ));
    }
    let code = u16::from_be_bytes([payload[0], payload[1]]);
    let reason = std::str::from_utf8(&payload[2..])
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "close reason is not UTF-8"))?
        .to_owned();
    Ok(WsMessage::Close(Some(code), reason))
}

/// Reads the next complete WebSocket message, handling fragmentation and interleaved control frames.
///
/// Any control frame interleaved inside a fragmented data message is dispatched immediately via
/// `on_control`.
fn read_ws_message<R: Read, F: FnMut(WsMessage) -> io::Result<()>>(
    reader: &mut R,
    expect_masked: bool,
    mut on_control: F,
) -> io::Result<WsMessage> {
    let mut pending_opcode: Option<u8> = None;
    let mut assembled = Vec::new();
    loop {
        let (fin, opcode, payload) = read_raw_frame(reader, expect_masked)?;
        match opcode {
            0x8 => {
                let msg = decode_close(&payload)?;
                if pending_opcode.is_none() {
                    return Ok(msg);
                }
                on_control(msg)?;
                return Err(io::Error::new(
                    io::ErrorKind::ConnectionAborted,
                    "closed mid-message",
                ));
            }
            0x9 => {
                let msg = WsMessage::Ping(payload);
                if pending_opcode.is_none() {
                    return Ok(msg);
                }
                on_control(msg)?;
            }
            0xA => {
                let msg = WsMessage::Pong(payload);
                if pending_opcode.is_none() {
                    return Ok(msg);
                }
                on_control(msg)?;
            }
            0x1 | 0x2 => {
                if pending_opcode.is_some() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "new data frame before previous fragmented message finished",
                    ));
                }
                if fin {
                    return finish_data_message(opcode, payload);
                }
                pending_opcode = Some(opcode);
                assembled = payload;
            }
            0x0 => {
                let Some(initial_opcode) = pending_opcode else {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "unexpected continuation frame",
                    ));
                };
                if assembled.len().saturating_add(payload.len()) > MAX_WS_FRAME_BYTES {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "fragmented message exceeds limit",
                    ));
                }
                assembled.extend_from_slice(&payload);
                if fin {
                    return finish_data_message(initial_opcode, assembled);
                }
            }
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("unknown WebSocket opcode 0x{opcode:x}"),
                ));
            }
        }
    }
}

fn finish_data_message(opcode: u8, payload: Vec<u8>) -> io::Result<WsMessage> {
    match opcode {
        0x1 => {
            let text = String::from_utf8(payload).map_err(|_| {
                io::Error::new(io::ErrorKind::InvalidData, "text frame is not UTF-8")
            })?;
            Ok(WsMessage::Text(text))
        }
        0x2 => Ok(WsMessage::Binary(payload)),
        _ => unreachable!(),
    }
}

fn write_ws_frame<W: Write>(
    writer: &mut W,
    opcode: u8,
    payload: &[u8],
    mask_key: Option<[u8; 4]>,
) -> io::Result<()> {
    let mut header = Vec::with_capacity(14);
    header.push(0x80 | (opcode & 0x0F));
    let mask_bit = if mask_key.is_some() { 0x80 } else { 0x00 };
    let len = payload.len();
    if len <= 125 {
        header.push(mask_bit | (len as u8));
    } else if len <= usize::from(u16::MAX) {
        header.push(mask_bit | 126);
        header.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        header.push(mask_bit | 127);
        header.extend_from_slice(&(len as u64).to_be_bytes());
    }
    if let Some(key) = mask_key {
        header.extend_from_slice(&key);
        writer.write_all(&header)?;
        let mut masked = payload.to_vec();
        for (i, byte) in masked.iter_mut().enumerate() {
            *byte ^= key[i % 4];
        }
        writer.write_all(&masked)?;
    } else {
        writer.write_all(&header)?;
        writer.write_all(payload)?;
    }
    writer.flush()
}

fn write_ws_message<W: Write>(
    writer: &mut W,
    message: &WsMessage,
    mask_key: Option<[u8; 4]>,
) -> io::Result<()> {
    match message {
        WsMessage::Text(text) => write_ws_frame(writer, 0x1, text.as_bytes(), mask_key),
        WsMessage::Binary(bytes) => write_ws_frame(writer, 0x2, bytes, mask_key),
        WsMessage::Ping(bytes) => write_ws_frame(writer, 0x9, bytes, mask_key),
        WsMessage::Pong(bytes) => write_ws_frame(writer, 0xA, bytes, mask_key),
        WsMessage::Close(code, reason) => {
            let mut payload = Vec::new();
            if let Some(code) = code {
                payload.extend_from_slice(&code.to_be_bytes());
                payload.extend_from_slice(reason.as_bytes());
            }
            write_ws_frame(writer, 0x8, &payload, mask_key)
        }
    }
}

/// Pure-Rust RFC 6455 WebSocket client for debug tooling and deterministic tests.
pub struct WsClient {
    reader: BufReader<TcpStream>,
    writer: TcpStream,
    mask_seq: u32,
}

impl WsClient {
    /// Connects to a WebSocket server at `addr` and completes the RFC 6455 handshake.
    pub fn connect(addr: SocketAddr) -> Result<Self> {
        let mut stream = TcpStream::connect(addr).map_err(|e| format!("connect {addr}: {e}"))?;
        let _ = stream.set_nodelay(true);
        let key = "dGhlIHNhbXBsZSBub25jZQ==";
        let expected_accept = websocket_accept(key);
        let request = format!(
            "GET / HTTP/1.1\r\n\
             Host: {addr}\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: {key}\r\n\
             Sec-WebSocket-Version: 13\r\n\r\n"
        );
        stream
            .write_all(request.as_bytes())
            .and_then(|()| stream.flush())
            .map_err(|e| format!("handshake write: {e}"))?;

        let writer = stream
            .try_clone()
            .map_err(|e| format!("clone stream: {e}"))?;
        let mut reader = BufReader::new(stream);
        let lines = read_http_headers(&mut reader).map_err(|e| format!("handshake read: {e}"))?;
        let status = lines.first().map(String::as_str).unwrap_or("");
        if !status.contains(" 101 ") {
            return Err(format!("expected HTTP 101, got `{status}`"));
        }
        let headers = parse_headers(&lines[1..]);
        let accept = headers.get("sec-websocket-accept").map(String::as_str);
        if accept != Some(expected_accept.as_str()) {
            return Err(format!(
                "Sec-WebSocket-Accept mismatch: expected {expected_accept}, got {accept:?}"
            ));
        }
        Ok(Self {
            reader,
            writer,
            mask_seq: 0x37FA_213D,
        })
    }

    /// Sets an optional read timeout on the underlying socket.
    pub fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        self.reader.get_ref().set_read_timeout(timeout)
    }

    fn next_mask(&mut self) -> [u8; 4] {
        self.mask_seq = self
            .mask_seq
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        self.mask_seq.to_be_bytes()
    }

    /// Sends a masked RFC 6455 client frame.
    pub fn send(&mut self, message: &WsMessage) -> io::Result<()> {
        let mask = self.next_mask();
        write_ws_message(&mut self.writer, message, Some(mask))
    }

    /// Sends a JSON text message.
    pub fn send_json(&mut self, value: &Value) -> io::Result<()> {
        self.send(&WsMessage::Text(value.to_string()))
    }

    /// Reads the next WebSocket message from the server.
    pub fn recv(&mut self) -> io::Result<WsMessage> {
        let mask = self.next_mask();
        let writer = &mut self.writer;
        read_ws_message(&mut self.reader, false, |control| {
            if let WsMessage::Ping(data) = control {
                write_ws_message(writer, &WsMessage::Pong(data), Some(mask))?;
            }
            Ok(())
        })
    }

    /// Reads the next text frame and parses it as JSON.
    pub fn recv_json(&mut self) -> Result<Value> {
        match self.recv().map_err(|e| e.to_string())? {
            WsMessage::Text(text) => serde_json::from_str(&text).map_err(|e| e.to_string()),
            other => Err(format!("expected JSON text frame, got {other:?}")),
        }
    }

    /// Sends a Close frame and reads the peer's Close acknowledgement.
    pub fn close(mut self) -> io::Result<WsMessage> {
        self.send(&WsMessage::Close(Some(1000), "bye".to_owned()))?;
        self.recv()
    }
}

// ---------------------------------------------------------------------------
// DevSession: Validation & Bundle State
// ---------------------------------------------------------------------------

/// A validated, verified pack bundle ready for debug hot reload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidBuild {
    pub revision: u64,
    pub hash: String,
    pub bundle: Vec<u8>,
}

/// Which validation gate rejected a pack update.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RejectedPhase {
    Syntax,
    Imports,
    Compatibility,
}

impl RejectedPhase {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Syntax => "syntax",
            Self::Imports => "imports",
            Self::Compatibility => "compatibility",
        }
    }
}

/// A rejected pack update. The client keeps the last working build visible and marks it stale.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rejection {
    pub phase: RejectedPhase,
    pub message: String,
    pub stale: bool,
    pub last_valid_hash: Option<String>,
}

/// Result of evaluating a pack on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReloadOutcome {
    Reload(ValidBuild),
    Rejected(Rejection),
}

impl ReloadOutcome {
    /// Serializes this outcome into the JSON event broadcast over the dev WebSocket.
    pub fn to_event_json(&self) -> Value {
        match self {
            Self::Reload(build) => json!({
                "kind": "reload",
                "revision": build.revision,
                "hash": build.hash,
                "stale": false,
                "bundle_base64": base64_encode(&build.bundle),
            }),
            Self::Rejected(rej) => json!({
                "kind": "rejected",
                "stale": rej.stale,
                "phase": rej.phase.as_str(),
                "message": rej.message,
                "last_valid_hash": rej.last_valid_hash,
            }),
        }
    }
}

/// Evaluates pack edits using the same checks as `perigee check` and `perigee pack build`,
/// preserving the last working build whenever an edit is rejected.
pub struct DevSession {
    pack_path: PathBuf,
    installed: Option<Installed>,
    last_valid: Option<ValidBuild>,
    stale: bool,
    revision: u64,
}

impl DevSession {
    /// Starts a dev session for the pack folder at `pack_path`.
    pub fn new(pack_path: impl Into<PathBuf>) -> Self {
        Self {
            pack_path: pack_path.into(),
            installed: None,
            last_valid: None,
            stale: false,
            revision: 0,
        }
    }

    /// Starts a dev session verifying pack compatibility against an explicit `Installed` set.
    pub fn with_installed(pack_path: impl Into<PathBuf>, installed: Installed) -> Self {
        Self {
            pack_path: pack_path.into(),
            installed: Some(installed),
            last_valid: None,
            stale: false,
            revision: 0,
        }
    }

    pub fn pack_path(&self) -> &Path {
        &self.pack_path
    }

    pub fn last_valid(&self) -> Option<&ValidBuild> {
        self.last_valid.as_ref()
    }

    pub fn is_stale(&self) -> bool {
        self.stale
    }

    /// Validates the pack on disk (imports, generated schemas, strict Luau, bundle compatibility).
    pub fn evaluate(&mut self) -> ReloadOutcome {
        match self.try_build() {
            Ok((hash, bundle)) => {
                self.revision += 1;
                let build = ValidBuild {
                    revision: self.revision,
                    hash,
                    bundle,
                };
                self.last_valid = Some(build.clone());
                self.stale = false;
                ReloadOutcome::Reload(build)
            }
            Err((phase, message)) => {
                self.stale = true;
                ReloadOutcome::Rejected(Rejection {
                    phase,
                    message,
                    stale: true,
                    last_valid_hash: self.last_valid.as_ref().map(|b| b.hash.clone()),
                })
            }
        }
    }

    fn try_build(&self) -> std::result::Result<(String, Vec<u8>), (RejectedPhase, String)> {
        let app = App::around(&self.pack_path).map_err(|e| (classify_load_error(&e), e))?;
        app.pack(&self.pack_path)
            .map_err(|e| (classify_load_error(&e), e))?;

        for plugin in app.plugins.values() {
            plugin::generate(&plugin.root, None, Mode::Check)
                .map_err(|e| (RejectedPhase::Compatibility, e))?;
        }
        app.generate(None, Mode::Check)
            .map_err(|e| (classify_selection_error(&e), e))?;

        let mut files = Vec::new();
        check::sources(&self.pack_path, &mut files)
            .map_err(|e| (RejectedPhase::Compatibility, e))?;
        files.extend(
            app.dependency_sources(&self.pack_path)
                .map_err(|e| (RejectedPhase::Compatibility, e))?,
        );
        if files.is_empty() {
            return Err((
                RejectedPhase::Syntax,
                format!("{} has no Luau files", self.pack_path.display()),
            ));
        }

        let output = Command::new("luau-analyze")
            .arg("--mode=strict")
            .args(&files)
            .output()
            .map_err(|error| {
                (
                    RejectedPhase::Syntax,
                    format!("luau-analyze: {error}. `mise install` provides it"),
                )
            })?;
        if !output.status.success() {
            let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
            let stderr = String::from_utf8_lossy(&output.stderr);
            if !stderr.is_empty() {
                if !combined.is_empty() && !combined.ends_with('\n') {
                    combined.push('\n');
                }
                combined.push_str(&stderr);
            }
            let message = combined.trim().to_owned();
            let message = if message.is_empty() {
                format!("{} has syntax or type errors", self.pack_path.display())
            } else {
                message
            };
            return Err((RejectedPhase::Syntax, message));
        }

        let candidate = pack::bundle_candidate(&app, &self.pack_path)
            .map_err(|e| (RejectedPhase::Compatibility, e))?;
        let installed = match &self.installed {
            Some(explicit) => explicit.clone(),
            None => pack::installed(&app),
        };
        let snapshot = perigee_pack::verify(candidate.clone(), &installed)
            .map_err(|e| (RejectedPhase::Compatibility, e.to_string()))?;
        let hash = snapshot.hash().to_string();
        let bundle = candidate.encode();
        Ok((hash, bundle))
    }
}

fn classify_load_error(message: &str) -> RejectedPhase {
    if message.contains("`require` needs a literal name")
        || message.contains("doesn't exist")
        || message.contains("leaves the pack")
    {
        RejectedPhase::Imports
    } else {
        RejectedPhase::Compatibility
    }
}

fn classify_selection_error(message: &str) -> RejectedPhase {
    if message.contains("no plugin provides")
        || message.contains("can't import")
        || message.contains("imports ")
    {
        RejectedPhase::Imports
    } else {
        RejectedPhase::Compatibility
    }
}

// ---------------------------------------------------------------------------
// DevServer: Multi-client WebSocket Hot-Reload & Inspector Hub
// ---------------------------------------------------------------------------

struct ClientSlot {
    writer: Arc<Mutex<TcpStream>>,
}

struct ServerState {
    session: DevSession,
    last_event: Option<Value>,
    clients: HashMap<u64, ClientSlot>,
    host_id: Option<u64>,
    inspection_snapshot: Option<Value>,
    pending_inspections: HashMap<String, u64>,
    next_inspect_seq: u64,
}

impl ServerState {
    fn new(session: DevSession) -> Self {
        Self {
            session,
            last_event: None,
            clients: HashMap::new(),
            host_id: None,
            inspection_snapshot: None,
            pending_inspections: HashMap::new(),
            next_inspect_seq: 0,
        }
    }
}

/// Loopback WebSocket server for debug hot reload and live tree/style/task inspection.
pub struct DevServer {
    addr: SocketAddr,
    state: Arc<Mutex<ServerState>>,
    shutdown: Arc<AtomicBool>,
    accept_thread: Option<JoinHandle<()>>,
    client_threads: Arc<Mutex<Vec<JoinHandle<()>>>>,
}

impl DevServer {
    /// Binds the debug WebSocket server to `addr` (e.g. `127.0.0.1:0` or `127.0.0.1:8089`).
    pub fn bind(session: DevSession, addr: SocketAddr) -> Result<Self> {
        let listener =
            TcpListener::bind(addr).map_err(|e| format!("bind dev server on {addr}: {e}"))?;
        let local_addr = listener
            .local_addr()
            .map_err(|e| format!("dev server local_addr: {e}"))?;

        let state = Arc::new(Mutex::new(ServerState::new(session)));
        let shutdown = Arc::new(AtomicBool::new(false));
        let client_threads: Arc<Mutex<Vec<JoinHandle<()>>>> = Arc::new(Mutex::new(Vec::new()));
        let next_client_id = Arc::new(AtomicU64::new(1));

        let accept_state = Arc::clone(&state);
        let accept_shutdown = Arc::clone(&shutdown);
        let accept_clients = Arc::clone(&client_threads);
        let accept_thread = thread::spawn(move || {
            for incoming in listener.incoming() {
                if accept_shutdown.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(stream) = incoming else {
                    if accept_shutdown.load(Ordering::SeqCst) {
                        break;
                    }
                    continue;
                };
                if accept_shutdown.load(Ordering::SeqCst) {
                    let _ = stream.shutdown(Shutdown::Both);
                    break;
                }
                let id = next_client_id.fetch_add(1, Ordering::Relaxed);
                let st = Arc::clone(&accept_state);
                let sd = Arc::clone(&accept_shutdown);
                let handle = thread::spawn(move || handle_client(id, stream, st, sd));
                if let Ok(mut list) = accept_clients.lock() {
                    list.push(handle);
                }
            }
        });

        Ok(Self {
            addr: local_addr,
            state,
            shutdown,
            accept_thread: Some(accept_thread),
            client_threads,
        })
    }

    /// Returns the actual bound socket address (useful when bound to port `0`).
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// Re-evaluates the pack and broadcasts `"reload"` or `"rejected"` to all connected clients.
    pub fn reload(&self) -> ReloadOutcome {
        let (outcome, event, writers) = {
            let mut guard = self.state.lock().expect("server state lock");
            let outcome = guard.session.evaluate();
            let event = outcome.to_event_json();
            guard.last_event = Some(event.clone());
            let writers: Vec<Arc<Mutex<TcpStream>>> = guard
                .clients
                .values()
                .map(|c| Arc::clone(&c.writer))
                .collect();
            (outcome, event, writers)
        };
        let frame = WsMessage::Text(event.to_string());
        for writer in writers {
            let _ = send_to_writer(&writer, &frame);
        }
        outcome
    }

    /// Returns the last validated build, if any.
    pub fn last_valid(&self) -> Option<ValidBuild> {
        self.state
            .lock()
            .expect("server state lock")
            .session
            .last_valid()
            .cloned()
    }

    /// Returns true if the latest reload attempt was rejected and clients hold a stale build.
    pub fn is_stale(&self) -> bool {
        self.state
            .lock()
            .expect("server state lock")
            .session
            .is_stale()
    }

    /// Stores the latest host inspection payload (tree, props, rects, constraints, semantics,
    /// signal dependencies, winning style layers, pending tasks).
    pub fn set_inspection_snapshot(&self, snapshot: Value) {
        self.state
            .lock()
            .expect("server state lock")
            .inspection_snapshot = Some(snapshot);
    }

    /// Returns the latest stored host inspection payload, if any.
    pub fn inspection_snapshot(&self) -> Option<Value> {
        self.state
            .lock()
            .expect("server state lock")
            .inspection_snapshot
            .clone()
    }

    /// Gracefully closes the listener and all client sockets, waiting for threads to exit.
    pub fn shutdown(mut self) {
        self.stop();
    }

    fn stop(&mut self) {
        if self.shutdown.swap(true, Ordering::SeqCst) {
            return;
        }
        // Wake the blocking `listener.incoming()` call without sleeping.
        let _ = TcpStream::connect(self.addr);
        if let Ok(mut guard) = self.state.lock() {
            for (_, slot) in guard.clients.drain() {
                if let Ok(stream) = slot.writer.lock() {
                    let _ = stream.shutdown(Shutdown::Both);
                }
            }
        }
        if let Some(handle) = self.accept_thread.take() {
            let _ = handle.join();
        }
        if let Ok(mut threads) = self.client_threads.lock() {
            for handle in threads.drain(..) {
                let _ = handle.join();
            }
        }
    }
}

impl Drop for DevServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn send_to_writer(writer: &Arc<Mutex<TcpStream>>, message: &WsMessage) -> io::Result<()> {
    let mut stream = writer.lock().expect("client writer lock");
    write_ws_message(&mut *stream, message, None)
}

fn handle_client(
    id: u64,
    stream: TcpStream,
    state: Arc<Mutex<ServerState>>,
    shutdown: Arc<AtomicBool>,
) {
    let _ = stream.set_nodelay(true);
    let Ok(writer_raw) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream);
    let response = match read_server_handshake(&mut reader) {
        Ok(resp) => resp,
        Err(HandshakeError::Forbidden) => {
            let mut w = writer_raw;
            let _ = w.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n");
            let _ = w.flush();
            return;
        }
        Err(HandshakeError::BadRequest) => {
            let mut w = writer_raw;
            let _ = w.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n");
            let _ = w.flush();
            return;
        }
    };

    let writer = Arc::new(Mutex::new(writer_raw));
    // Register the client BEFORE sending 101 so that once the client's `connect()` returns,
    // any subsequent `server.reload()` is guaranteed to reach it.
    let initial_event = {
        let mut w_lock = writer.lock().expect("client writer lock");
        let initial_event = {
            let mut guard = state.lock().expect("server state lock");
            guard.clients.insert(
                id,
                ClientSlot {
                    writer: Arc::clone(&writer),
                },
            );
            guard.last_event.clone()
        };
        if w_lock
            .write_all(response.as_bytes())
            .and_then(|()| w_lock.flush())
            .is_err()
        {
            drop(w_lock);
            cleanup_client(id, &state);
            return;
        }
        if let Some(ref event) = initial_event
            && write_ws_message(&mut *w_lock, &WsMessage::Text(event.to_string()), None).is_err()
        {
            drop(w_lock);
            cleanup_client(id, &state);
            return;
        }
        initial_event
    };
    let _ = initial_event;

    loop {
        if shutdown.load(Ordering::SeqCst) {
            break;
        }
        let control_writer = Arc::clone(&writer);
        let message = match read_ws_message(&mut reader, true, |control| match control {
            WsMessage::Ping(data) => send_to_writer(&control_writer, &WsMessage::Pong(data)),
            WsMessage::Close(_, _) => send_to_writer(
                &control_writer,
                &WsMessage::Close(Some(1000), String::new()),
            ),
            _ => Ok(()),
        }) {
            Ok(msg) => msg,
            Err(_) => break,
        };

        match message {
            WsMessage::Ping(data) => {
                if send_to_writer(&writer, &WsMessage::Pong(data)).is_err() {
                    break;
                }
            }
            WsMessage::Pong(_) => {}
            WsMessage::Close(_, _) => {
                let _ = send_to_writer(&writer, &WsMessage::Close(Some(1000), String::new()));
                break;
            }
            WsMessage::Binary(bytes) => {
                let hash = blake3::hash(&bytes).to_hex().to_string();
                let ack = json!({
                    "kind": "binary_ack",
                    "len": bytes.len(),
                    "hash": hash,
                });
                if send_to_writer(&writer, &WsMessage::Text(ack.to_string())).is_err() {
                    break;
                }
            }
            WsMessage::Text(text) => {
                if handle_text_message(id, &text, &writer, &state).is_err() {
                    break;
                }
            }
        }
    }

    cleanup_client(id, &state);
}

fn cleanup_client(id: u64, state: &Arc<Mutex<ServerState>>) {
    if let Ok(mut guard) = state.lock() {
        guard.clients.remove(&id);
        if guard.host_id == Some(id) {
            guard.host_id = None;
        }
        guard
            .pending_inspections
            .retain(|_, requester| *requester != id);
    }
}

fn handle_text_message(
    client_id: u64,
    text: &str,
    writer: &Arc<Mutex<TcpStream>>,
    state: &Arc<Mutex<ServerState>>,
) -> io::Result<()> {
    let value: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(error) => {
            let err = json!({ "kind": "error", "message": format!("invalid JSON: {error}") });
            return send_to_writer(writer, &WsMessage::Text(err.to_string()));
        }
    };
    let kind = value.get("kind").and_then(Value::as_str).unwrap_or("");
    match kind {
        "host_hello" => {
            state.lock().expect("server state lock").host_id = Some(client_id);
            let ack = json!({ "kind": "host_ack" });
            send_to_writer(writer, &WsMessage::Text(ack.to_string()))
        }
        "reload_error" => {
            let code = value
                .get("code")
                .and_then(Value::as_str)
                .unwrap_or("reload");
            let message = value
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("client refused reload");
            match value.get("revision").and_then(Value::as_u64) {
                Some(rev) => eprintln!("client refused reload #{rev} [{code}]: {message}"),
                None => eprintln!("client refused reload [{code}]: {message}"),
            }
            Ok(())
        }
        "reload_ack" => Ok(()),
        "inspect_snapshot" => {
            let payload = value.get("payload").cloned().unwrap_or(Value::Null);
            state.lock().expect("server state lock").inspection_snapshot = Some(payload);
            let ack = json!({ "kind": "inspect_ack" });
            send_to_writer(writer, &WsMessage::Text(ack.to_string()))
        }
        "inspect_response" => {
            let req_id = value
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let payload = value.get("payload").cloned().unwrap_or(Value::Null);
            let target_writer = {
                let mut guard = state.lock().expect("server state lock");
                guard.inspection_snapshot = Some(payload.clone());
                guard
                    .pending_inspections
                    .remove(&req_id)
                    .and_then(|requester| guard.clients.get(&requester))
                    .map(|slot| Arc::clone(&slot.writer))
            };
            if let Some(target) = target_writer {
                let reply = json!({
                    "kind": "inspect_result",
                    "id": req_id,
                    "payload": payload,
                });
                let _ = send_to_writer(&target, &WsMessage::Text(reply.to_string()));
            }
            Ok(())
        }
        "inspect" => {
            let cached_only = value
                .get("cached")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let sections = value.get("sections").cloned().unwrap_or_else(|| {
                json!([
                    "tree",
                    "props",
                    "rects",
                    "constraints",
                    "semantics",
                    "dependencies",
                    "styles",
                    "tasks"
                ])
            });
            let action = {
                let mut guard = state.lock().expect("server state lock");
                let req_id = match value.get("id").and_then(Value::as_str) {
                    Some(id) if !id.is_empty() => id.to_owned(),
                    _ => {
                        guard.next_inspect_seq += 1;
                        format!("inspect-{}", guard.next_inspect_seq)
                    }
                };
                if !cached_only
                    && let Some(host_id) = guard.host_id
                    && host_id != client_id
                    && let Some(host) = guard.clients.get(&host_id)
                {
                    let host_writer = Arc::clone(&host.writer);
                    guard.pending_inspections.insert(req_id.clone(), client_id);
                    Ok((host_writer, req_id, sections))
                } else {
                    Err((req_id, guard.inspection_snapshot.clone()))
                }
            };
            match action {
                Ok((host_writer, req_id, sections)) => {
                    let forward = json!({
                        "kind": "inspect_request",
                        "id": req_id,
                        "sections": sections,
                    });
                    if send_to_writer(&host_writer, &WsMessage::Text(forward.to_string())).is_err()
                    {
                        let fallback = {
                            let mut guard = state.lock().expect("server state lock");
                            guard.pending_inspections.remove(&req_id);
                            guard.inspection_snapshot.clone()
                        };
                        let reply = inspect_cached_reply(&req_id, fallback);
                        return send_to_writer(writer, &WsMessage::Text(reply.to_string()));
                    }
                    Ok(())
                }
                Err((req_id, snapshot)) => {
                    let reply = inspect_cached_reply(&req_id, snapshot);
                    send_to_writer(writer, &WsMessage::Text(reply.to_string()))
                }
            }
        }
        "get_bundle" => {
            let bundle = state
                .lock()
                .expect("server state lock")
                .session
                .last_valid()
                .map(|b| b.bundle.clone());
            match bundle {
                Some(bytes) => send_to_writer(writer, &WsMessage::Binary(bytes)),
                None => {
                    let err = json!({ "kind": "error", "message": "no valid bundle available" });
                    send_to_writer(writer, &WsMessage::Text(err.to_string()))
                }
            }
        }
        "sync" => {
            let last = state.lock().expect("server state lock").last_event.clone();
            if let Some(event) = last {
                send_to_writer(writer, &WsMessage::Text(event.to_string()))
            } else {
                let status = json!({ "kind": "status", "ready": false });
                send_to_writer(writer, &WsMessage::Text(status.to_string()))
            }
        }
        "reload" => {
            let (event, writers) = {
                let mut guard = state.lock().expect("server state lock");
                let outcome = guard.session.evaluate();
                let event = outcome.to_event_json();
                guard.last_event = Some(event.clone());
                let writers: Vec<Arc<Mutex<TcpStream>>> = guard
                    .clients
                    .values()
                    .map(|c| Arc::clone(&c.writer))
                    .collect();
                (event, writers)
            };
            let frame = WsMessage::Text(event.to_string());
            for w in writers {
                let _ = send_to_writer(&w, &frame);
            }
            Ok(())
        }
        other => {
            let err =
                json!({ "kind": "error", "message": format!("unknown message kind `{other}`") });
            send_to_writer(writer, &WsMessage::Text(err.to_string()))
        }
    }
}

fn inspect_cached_reply(req_id: &str, snapshot: Option<Value>) -> Value {
    match snapshot {
        Some(payload) => json!({
            "kind": "inspect_result",
            "id": req_id,
            "payload": payload,
        }),
        None => json!({
            "kind": "inspect_result",
            "id": req_id,
            "error": "no debug host inspection data available",
        }),
    }
}

// ---------------------------------------------------------------------------
// CLI entry point (`perigee dev <pack> [--port <port>] [--once]`)
// ---------------------------------------------------------------------------

/// Runs `perigee dev`.
pub fn run(path: &Path, port: u16, once: bool) -> Result<()> {
    if once {
        let mut session = DevSession::new(path);
        return match session.evaluate() {
            ReloadOutcome::Reload(build) => {
                println!("ready {} ({} bytes)", build.hash, build.bundle.len());
                Ok(())
            }
            ReloadOutcome::Rejected(rej) => Err(format!(
                "rejected [{}]: {}",
                rej.phase.as_str(),
                rej.message
            )),
        };
    }

    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let server = DevServer::bind(DevSession::new(path), addr)?;
    println!("perigee dev listening on ws://{}", server.local_addr());
    // Scan before building, so an edit saved during the build still triggers a reload.
    let mut last_snapshot = tree_fingerprint(path)?;
    print_outcome(&server.reload());

    let (_stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
    while matches!(
        stop_rx.recv_timeout(Duration::from_millis(250)),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout)
    ) {
        // Editors replace files while saving. A failed scan is retried on the next tick.
        let Ok(current) = tree_fingerprint(path) else {
            continue;
        };
        if current != last_snapshot {
            last_snapshot = current;
            print_outcome(&server.reload());
        }
    }
    Ok(())
}

fn print_outcome(outcome: &ReloadOutcome) {
    match outcome {
        ReloadOutcome::Reload(build) => {
            println!(
                "reload #{} {} ({} bytes)",
                build.revision,
                build.hash,
                build.bundle.len()
            );
        }
        ReloadOutcome::Rejected(rej) => {
            eprintln!("rejected [{}] (stale): {}", rej.phase.as_str(), rej.message);
        }
    }
}

fn tree_fingerprint(root: &Path) -> Result<BTreeMap<PathBuf, (u64, Option<SystemTime>)>> {
    fn visit(path: &Path, out: &mut BTreeMap<PathBuf, (u64, Option<SystemTime>)>) -> Result<()> {
        let describe = |e: io::Error| format!("{}: {e}", path.display());
        if path.is_dir() {
            for entry in fs::read_dir(path).map_err(describe)? {
                let entry = entry.map_err(describe)?;
                let child = entry.path();
                if child
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with('.'))
                {
                    continue;
                }
                visit(&child, out)?;
            }
        } else if let Ok(meta) = fs::metadata(path) {
            out.insert(path.to_owned(), (meta.len(), meta.modified().ok()));
        }
        Ok(())
    }
    let mut found = BTreeMap::new();
    visit(root, &mut found)?;
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha1_matches_rfc3174_and_rfc6455_vectors() {
        let digest = sha1(b"abc");
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, "a9993e364706816aba3e25717850c26c9cd0d89d");

        // RFC 6455 Section 1.3 handshake vector.
        assert_eq!(
            websocket_accept("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }

    #[test]
    fn base64_round_trips_all_lengths() {
        for len in 0..=64 {
            let input: Vec<u8> = (0..len).map(|i| (i * 37) as u8).collect();
            let encoded = base64_encode(&input);
            let decoded = base64_decode(&encoded).expect("valid base64");
            assert_eq!(decoded, input);
        }
    }
}
