//! RFC 6455 frames, without any I/O.

use perigee_sdk::SocketMessage;

pub const TEXT: u8 = 0x1;
pub const BINARY: u8 = 0x2;
pub const CLOSE: u8 = 0x8;
pub const PING: u8 = 0x9;
pub const PONG: u8 = 0xA;

/// What a control frame may carry.
pub const MAX_CONTROL: usize = 125;
/// What the reason of a close frame may take, next to its code.
pub const MAX_REASON: usize = MAX_CONTROL - 2;

/// Appends one unfragmented frame. A client masks its frames, a server doesn't.
pub fn encode(out: &mut Vec<u8>, opcode: u8, payload: &[u8], mask: Option<[u8; 4]>) {
    out.reserve(payload.len() + 14);
    out.push(0x80 | opcode);
    let masked = if mask.is_some() { 0x80 } else { 0 };
    match payload.len() {
        short @ 0..=125 => out.push(masked | short as u8),
        medium @ 126..=0xFFFF => {
            out.push(masked | 126);
            out.extend_from_slice(&(medium as u16).to_be_bytes());
        }
        long => {
            out.push(masked | 127);
            out.extend_from_slice(&(long as u64).to_be_bytes());
        }
    }
    let Some(mask) = mask else {
        return out.extend_from_slice(payload);
    };
    out.extend_from_slice(&mask);
    let masked = payload.iter().zip(mask.iter().cycle());
    out.extend(masked.map(|(byte, mask)| byte ^ mask));
}

pub fn close_payload(code: u16, reason: &str) -> Vec<u8> {
    let mut payload = code.to_be_bytes().to_vec();
    payload.extend_from_slice(reason.as_bytes());
    payload
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Incoming {
    Message(SocketMessage),
    Ping(Vec<u8>),
    Pong(Vec<u8>),
    /// `None` if the peer gave no code.
    Close(Option<(u16, String)>),
}

/// Why the connection can't go on. Each has its close code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Violation {
    Protocol(&'static str),
    NotText,
    TooLarge,
}

impl Violation {
    pub const fn code(self) -> u16 {
        match self {
            Self::Protocol(_) => 1002,
            Self::NotText => 1007,
            Self::TooLarge => 1009,
        }
    }
}

struct Frame {
    fin: bool,
    opcode: u8,
    left: usize,
    mask: Option<[u8; 4]>,
    /// Payload bytes so far, for the mask.
    at: usize,
}

/// Puts messages together from bytes in pieces of any size. A length counts against the limit
/// before anything is stored for it.
pub struct Decoder {
    /// Servers must not mask, clients must.
    masked: bool,
    max_message: usize,
    head: Vec<u8>,
    frame: Option<Frame>,
    control: Vec<u8>,
    message: Option<(u8, Vec<u8>)>,
}

impl Decoder {
    pub fn new(masked: bool, max_message: usize) -> Self {
        Self {
            masked,
            max_message,
            head: Vec::with_capacity(14),
            frame: None,
            control: Vec::new(),
            message: None,
        }
    }

    /// Appends what is complete to `found`, also when it then fails.
    pub fn push(&mut self, mut bytes: &[u8], found: &mut Vec<Incoming>) -> Result<(), Violation> {
        loop {
            if self.frame.is_none() {
                let Some((byte, rest)) = bytes.split_first() else {
                    return Ok(());
                };
                self.head.push(*byte);
                bytes = rest;
                self.frame = self.parse_head()?;
                if self.frame.is_none() {
                    continue;
                }
                self.head.clear();
            }
            let Some(frame) = &mut self.frame else {
                continue;
            };
            let (now, rest) = bytes.split_at(frame.left.min(bytes.len()));
            bytes = rest;
            let store = match &mut self.message {
                _ if frame.opcode >= CLOSE => &mut self.control,
                Some((_, message)) => message,
                None => return Err(Violation::Protocol("no message to continue")),
            };
            match frame.mask {
                None => store.extend_from_slice(now),
                Some(mask) => {
                    let mask = mask.iter().cycle().skip(frame.at % 4);
                    store.extend(now.iter().zip(mask).map(|(byte, mask)| byte ^ mask));
                }
            }
            frame.at += now.len();
            frame.left -= now.len();
            if frame.left > 0 {
                return Ok(());
            }
            let (fin, opcode) = (frame.fin, frame.opcode);
            self.frame = None;
            if let Some(incoming) = self.finish(fin, opcode)? {
                found.push(incoming);
            }
        }
    }

    /// `None` until the head is complete.
    fn parse_head(&mut self) -> Result<Option<Frame>, Violation> {
        let [first, second, rest @ ..] = &self.head[..] else {
            return Ok(None);
        };
        let (fin, opcode) = (first & 0x80 != 0, first & 0x0F);
        let control = opcode >= CLOSE;
        if rest.is_empty() {
            if first & 0x70 != 0 {
                return Err(Violation::Protocol("an extension that nobody asked for"));
            }
            if !matches!(opcode, 0 | TEXT | BINARY | CLOSE | PING | PONG) {
                return Err(Violation::Protocol("unknown frame type"));
            }
            if (second & 0x80 != 0) != self.masked {
                return Err(Violation::Protocol("wrong masking"));
            }
            if control && (!fin || usize::from(second & 0x7F) > MAX_CONTROL) {
                return Err(Violation::Protocol("oversized or split control frame"));
            }
            if !control && (opcode == 0) != self.message.is_some() {
                return Err(Violation::Protocol("message parts out of order"));
            }
        }
        let extended = match second & 0x7F {
            126 => 2,
            127 => 8,
            _ => 0,
        };
        let mask_bytes = if self.masked { 4 } else { 0 };
        if rest.len() < extended + mask_bytes {
            return Ok(None);
        }
        let (length, mask) = rest.split_at(extended);
        let length = match length {
            [] => u64::from(second & 0x7F),
            bytes => (bytes.iter()).fold(0, |sum, byte| sum << 8 | u64::from(*byte)),
        };
        let shortest = match extended {
            2 => 126,
            8 => 0x1_0000,
            _ => 0,
        };
        if length < shortest || length >> 63 != 0 {
            return Err(Violation::Protocol("invalid frame length"));
        }
        let left = usize::try_from(length).map_err(|_| Violation::TooLarge)?;
        if !control {
            let before = self
                .message
                .as_ref()
                .map_or(0, |(_, message)| message.len());
            if left > self.max_message.saturating_sub(before) {
                return Err(Violation::TooLarge);
            }
            if opcode != 0 {
                self.message = Some((opcode, Vec::new()));
            }
        }
        Ok(Some(Frame {
            fin,
            opcode,
            left,
            mask: mask.try_into().ok(),
            at: 0,
        }))
    }

    fn finish(&mut self, fin: bool, opcode: u8) -> Result<Option<Incoming>, Violation> {
        if opcode >= CLOSE {
            let payload = std::mem::take(&mut self.control);
            return Ok(Some(match opcode {
                PING => Incoming::Ping(payload),
                PONG => Incoming::Pong(payload),
                _ => Incoming::Close(parse_close(&payload)?),
            }));
        }
        if !fin {
            return Ok(None);
        }
        let Some((kind, bytes)) = self.message.take() else {
            return Ok(None);
        };
        Ok(Some(Incoming::Message(if kind == TEXT {
            SocketMessage::Text(String::from_utf8(bytes).map_err(|_| Violation::NotText)?)
        } else {
            SocketMessage::Binary(bytes)
        })))
    }
}

fn parse_close(payload: &[u8]) -> Result<Option<(u16, String)>, Violation> {
    let (code, reason) = match payload {
        [] => return Ok(None),
        [high, low, reason @ ..] => (u16::from_be_bytes([*high, *low]), reason),
        _ => return Err(Violation::Protocol("invalid close frame")),
    };
    if !matches!(code, 1000..=1003 | 1007..=1014 | 3000..=4999) {
        return Err(Violation::Protocol("invalid close code"));
    }
    let reason = str::from_utf8(reason).map_err(|_| Violation::NotText)?;
    Ok(Some((code, reason.to_owned())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn decode(masked: bool, max: usize, bytes: &[u8]) -> (Vec<Incoming>, Result<(), Violation>) {
        let mut found = Vec::new();
        let result = Decoder::new(masked, max).push(bytes, &mut found);
        (found, result)
    }

    fn text(text: &str) -> Incoming {
        Incoming::Message(SocketMessage::Text(text.into()))
    }

    /// Section 5.7 of RFC 6455.
    #[test]
    fn examples_of_the_rfc() {
        let hello = [0x81, 0x05, 0x48, 0x65, 0x6c, 0x6c, 0x6f];
        assert_eq!(decode(false, 99, &hello), (vec![text("Hello")], Ok(())));

        let masked = [
            0x81, 0x85, 0x37, 0xfa, 0x21, 0x3d, 0x7f, 0x9f, 0x4d, 0x51, 0x58,
        ];
        assert_eq!(decode(true, 99, &masked), (vec![text("Hello")], Ok(())));
        let mut encoded = Vec::new();
        encode(&mut encoded, TEXT, b"Hello", Some([0x37, 0xfa, 0x21, 0x3d]));
        assert_eq!(encoded, masked);

        let parts = [0x01, 0x03, 0x48, 0x65, 0x6c, 0x80, 0x02, 0x6c, 0x6f];
        assert_eq!(decode(false, 99, &parts), (vec![text("Hello")], Ok(())));

        let ping = [0x89, 0x05, 0x48, 0x65, 0x6c, 0x6c, 0x6f];
        let expected = vec![Incoming::Ping(b"Hello".to_vec())];
        assert_eq!(decode(false, 99, &ping), (expected, Ok(())));
    }

    #[test]
    fn a_ping_may_come_between_the_parts_of_a_message() {
        let bytes = [0x01, 1, b'a', 0x89, 1, b'p', 0x80, 1, b'b'];
        let expected = vec![Incoming::Ping(b"p".to_vec()), text("ab")];
        assert_eq!(decode(false, 2, &bytes), (expected, Ok(())));
    }

    #[test]
    fn refuses_what_the_protocol_forbids() {
        for (what, bytes) in [
            ("reserved bit", &[0xC1, 0][..]),
            ("unknown type", &[0x83, 0]),
            ("masked by a server", &[0x81, 0x80, 0, 0, 0, 0]),
            ("split ping", &[0x09, 0]),
            ("long ping", &[0x89, 126, 0, 126]),
            ("nothing to continue", &[0x80, 0]),
            ("two messages at once", &[0x01, 0, 0x81, 0]),
            ("wasteful length", &[0x82, 126, 0, 125]),
            ("negative length", &[0x82, 127, 0x80, 0, 0, 0, 0, 0, 0, 0]),
            ("close code cut short", &[0x88, 1, 3]),
            ("reserved close code", &[0x88, 2, 0x03, 0xEE]),
        ] {
            let (found, result) = decode(false, usize::MAX, bytes);
            assert!(
                matches!(result, Err(Violation::Protocol(_))),
                "{what}: {result:?}"
            );
            assert!(found.is_empty(), "{what}");
        }
        let invalid = [0x81, 1, 0xFF];
        assert_eq!(decode(false, 9, &invalid).1, Err(Violation::NotText));
    }

    #[test]
    fn the_limit_counts_all_parts_and_applies_before_the_bytes_arrive() {
        assert_eq!(decode(false, 3, &[0x82, 3, 1, 2, 3]).0.len(), 1);
        assert_eq!(decode(false, 3, &[0x82, 4]).1, Err(Violation::TooLarge));
        let parts = [0x02, 2, 1, 2, 0x80, 2];
        assert_eq!(decode(false, 3, &parts).1, Err(Violation::TooLarge));
        let huge = [0x82, 127, 0x7F, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(decode(false, 3, &huge).1, Err(Violation::TooLarge));
        // What came before stays valid.
        let (found, result) = decode(false, 3, &[0x81, 1, b'a', 0x82, 9]);
        assert_eq!((found, result), (vec![text("a")], Err(Violation::TooLarge)));
    }

    proptest! {
        #[test]
        fn round_trips_in_pieces_of_any_size(
            sizes in prop::collection::vec(prop_oneof![0usize..300, 65_530usize..65_545], 1..4),
            mask in prop::option::of(any::<[u8; 4]>()),
            piece in 1usize..5_000,
        ) {
            let sent: Vec<Vec<u8>> = (sizes.iter())
                .map(|size| (0..*size).map(|n| (n % 251) as u8).collect())
                .collect();
            let mut bytes = Vec::new();
            for payload in &sent {
                encode(&mut bytes, BINARY, payload, mask);
            }
            let mut decoder = Decoder::new(mask.is_some(), 70_000);
            let mut found = Vec::new();
            for chunk in bytes.chunks(piece) {
                decoder.push(chunk, &mut found).unwrap();
            }
            let expected: Vec<_> = (sent.into_iter())
                .map(|payload| Incoming::Message(SocketMessage::Binary(payload)))
                .collect();
            prop_assert_eq!(found, expected);
        }

        #[test]
        fn no_input_panics_or_exceeds_the_limit(
            bytes in prop::collection::vec(any::<u8>(), 0..200),
            masked: bool,
        ) {
            let (found, _) = decode(masked, 16, &bytes);
            for incoming in found {
                if let Incoming::Message(message) = incoming {
                    prop_assert!(message.bytes() <= 16);
                }
            }
        }
    }
}
