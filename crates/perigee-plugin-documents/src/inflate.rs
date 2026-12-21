//! Bounded, `#![forbid(unsafe_code)]` RFC 1951 raw DEFLATE decompressor with cooperative
//! cancellation and strict output-size capping (zip-bomb defense).

use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum InflateError {
    Cancelled,
    OutputLimitExceeded,
    InvalidStream(&'static str),
}

struct BitReader<'a> {
    data: &'a [u8],
    byte_pos: usize,
    bit_buf: u64,
    bit_count: u32,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            byte_pos: 0,
            bit_buf: 0,
            bit_count: 0,
        }
    }

    #[inline]
    fn fill(&mut self, needed: u32) -> Result<(), InflateError> {
        while self.bit_count < needed {
            if self.byte_pos >= self.data.len() {
                return Err(InflateError::InvalidStream(
                    "unexpected end of deflate stream",
                ));
            }
            self.bit_buf |= u64::from(self.data[self.byte_pos]) << self.bit_count;
            self.byte_pos += 1;
            self.bit_count += 8;
        }
        Ok(())
    }

    #[inline]
    fn read_bits(&mut self, n: u32) -> Result<u32, InflateError> {
        if n == 0 {
            return Ok(0);
        }
        self.fill(n)?;
        let mask = (1u64 << n) - 1;
        let val = (self.bit_buf & mask) as u32;
        self.bit_buf >>= n;
        self.bit_count -= n;
        Ok(val)
    }

    fn align_to_byte(&mut self) {
        let discard = self.bit_count % 8;
        self.bit_buf >>= discard;
        self.bit_count -= discard;
    }

    fn read_u16_aligned(&mut self) -> Result<u16, InflateError> {
        self.align_to_byte();
        let lo = self.read_bits(8)? as u16;
        let hi = self.read_bits(8)? as u16;
        Ok(lo | (hi << 8))
    }

    fn read_bytes_aligned(&mut self, len: usize, out: &mut Vec<u8>) -> Result<(), InflateError> {
        self.align_to_byte();
        let mut remaining = len;
        while self.bit_count >= 8 && remaining > 0 {
            out.push((self.bit_buf & 0xff) as u8);
            self.bit_buf >>= 8;
            self.bit_count -= 8;
            remaining -= 1;
        }
        if remaining > 0 {
            let end = self
                .byte_pos
                .checked_add(remaining)
                .ok_or(InflateError::InvalidStream("stored block length overflow"))?;
            if end > self.data.len() {
                return Err(InflateError::InvalidStream("truncated stored block"));
            }
            out.extend_from_slice(&self.data[self.byte_pos..end]);
            self.byte_pos = end;
        }
        Ok(())
    }
}

const MAX_BITS: usize = 15;

struct HuffmanTable {
    counts: [u16; MAX_BITS + 1],
    symbols: Vec<u16>,
}

impl HuffmanTable {
    fn from_lengths(lengths: &[u8]) -> Result<Self, InflateError> {
        let mut counts = [0u16; MAX_BITS + 1];
        for &len in lengths {
            let l = usize::from(len);
            if l > MAX_BITS {
                return Err(InflateError::InvalidStream("huffman code length > 15"));
            }
            if l > 0 {
                counts[l] = counts[l]
                    .checked_add(1)
                    .ok_or(InflateError::InvalidStream("huffman count overflow"))?;
            }
        }
        // Check over-subscribed tree.
        let mut left: i32 = 1;
        for &count in counts.iter().skip(1) {
            left <<= 1;
            left -= i32::from(count);
            if left < 0 {
                return Err(InflateError::InvalidStream("oversubscribed huffman tree"));
            }
        }
        let mut offsets = [0usize; MAX_BITS + 1];
        let mut total = 0usize;
        for bits in 1..=MAX_BITS {
            offsets[bits] = total;
            total += usize::from(counts[bits]);
        }
        let mut symbols = vec![0u16; total];
        for (sym, &len) in lengths.iter().enumerate() {
            let l = usize::from(len);
            if l > 0 {
                let idx = offsets[l];
                symbols[idx] = sym as u16;
                offsets[l] += 1;
            }
        }
        Ok(Self { counts, symbols })
    }

    #[inline]
    fn decode(&self, reader: &mut BitReader<'_>) -> Result<u16, InflateError> {
        let mut code: i32 = 0;
        let mut first: i32 = 0;
        let mut index: usize = 0;
        for bits in 1..=MAX_BITS {
            code |= reader.read_bits(1)? as i32;
            let count = i32::from(self.counts[bits]);
            if code - count < first {
                return Ok(self.symbols[index + (code - first) as usize]);
            }
            index += count as usize;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(InflateError::InvalidStream("invalid huffman code"))
    }
}

fn fixed_tables() -> Result<(HuffmanTable, HuffmanTable), InflateError> {
    let mut lit_lengths = [0u8; 288];
    for len in &mut lit_lengths[0..144] {
        *len = 8;
    }
    for len in &mut lit_lengths[144..256] {
        *len = 9;
    }
    for len in &mut lit_lengths[256..280] {
        *len = 7;
    }
    for len in &mut lit_lengths[280..288] {
        *len = 8;
    }
    let dist_lengths = [5u8; 32];
    Ok((
        HuffmanTable::from_lengths(&lit_lengths)?,
        HuffmanTable::from_lengths(&dist_lengths)?,
    ))
}

const CODE_LENGTH_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LENGTH_EXTRA: [u32; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u32; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];

fn dynamic_tables(
    reader: &mut BitReader<'_>,
) -> Result<(HuffmanTable, HuffmanTable), InflateError> {
    let hlit = reader.read_bits(5)? as usize + 257;
    let hdist = reader.read_bits(5)? as usize + 1;
    let hclen = reader.read_bits(4)? as usize + 4;
    if hlit > 286 || hdist > 30 {
        return Err(InflateError::InvalidStream("invalid dynamic header counts"));
    }
    let mut cl_lengths = [0u8; 19];
    for &idx in &CODE_LENGTH_ORDER[..hclen] {
        cl_lengths[idx] = reader.read_bits(3)? as u8;
    }
    let cl_table = HuffmanTable::from_lengths(&cl_lengths)?;
    let total = hlit + hdist;
    let mut lengths = Vec::with_capacity(total);
    while lengths.len() < total {
        let sym = cl_table.decode(reader)?;
        match sym {
            0..=15 => lengths.push(sym as u8),
            16 => {
                let prev = *lengths.last().ok_or(InflateError::InvalidStream(
                    "repeat with no previous length",
                ))?;
                let repeat = reader.read_bits(2)? as usize + 3;
                if lengths.len() + repeat > total {
                    return Err(InflateError::InvalidStream("length repeat overflow"));
                }
                lengths.resize(lengths.len() + repeat, prev);
            }
            17 => {
                let repeat = reader.read_bits(3)? as usize + 3;
                if lengths.len() + repeat > total {
                    return Err(InflateError::InvalidStream("zero repeat overflow"));
                }
                lengths.resize(lengths.len() + repeat, 0);
            }
            18 => {
                let repeat = reader.read_bits(7)? as usize + 11;
                if lengths.len() + repeat > total {
                    return Err(InflateError::InvalidStream("long zero repeat overflow"));
                }
                lengths.resize(lengths.len() + repeat, 0);
            }
            _ => return Err(InflateError::InvalidStream("invalid code length symbol")),
        }
    }
    let lit_table = HuffmanTable::from_lengths(&lengths[..hlit])?;
    let dist_table = HuffmanTable::from_lengths(&lengths[hlit..])?;
    Ok((lit_table, dist_table))
}

/// Decompresses a raw RFC 1951 DEFLATE stream, aborting immediately if output would exceed
/// `max_output_bytes` or if `cancel` becomes `true`.
pub(crate) fn inflate_raw(
    input: &[u8],
    max_output_bytes: usize,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, InflateError> {
    let mut reader = BitReader::new(input);
    let mut out = Vec::with_capacity(input.len().min(max_output_bytes).min(64 * 1024));
    let mut ops_since_cancel = 0u32;

    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(InflateError::Cancelled);
        }
        let bfinal = reader.read_bits(1)?;
        let btype = reader.read_bits(2)?;
        match btype {
            0 => {
                let len = reader.read_u16_aligned()?;
                let nlen = reader.read_u16_aligned()?;
                if len != !nlen {
                    return Err(InflateError::InvalidStream("stored block length mismatch"));
                }
                let len = usize::from(len);
                if out.len().saturating_add(len) > max_output_bytes {
                    return Err(InflateError::OutputLimitExceeded);
                }
                reader.read_bytes_aligned(len, &mut out)?;
            }
            1 | 2 => {
                let (lit_table, dist_table) = if btype == 1 {
                    fixed_tables()?
                } else {
                    dynamic_tables(&mut reader)?
                };
                loop {
                    ops_since_cancel += 1;
                    if ops_since_cancel >= 4096 {
                        ops_since_cancel = 0;
                        if cancel.load(Ordering::Relaxed) {
                            return Err(InflateError::Cancelled);
                        }
                    }
                    let sym = lit_table.decode(&mut reader)?;
                    if sym < 256 {
                        if out.len() >= max_output_bytes {
                            return Err(InflateError::OutputLimitExceeded);
                        }
                        out.push(sym as u8);
                    } else if sym == 256 {
                        break;
                    } else {
                        let len_idx = usize::from(sym) - 257;
                        if len_idx >= LENGTH_BASE.len() {
                            return Err(InflateError::InvalidStream("invalid length symbol"));
                        }
                        let length = usize::from(LENGTH_BASE[len_idx])
                            + reader.read_bits(LENGTH_EXTRA[len_idx])? as usize;
                        let dist_sym = usize::from(dist_table.decode(&mut reader)?);
                        if dist_sym >= DIST_BASE.len() {
                            return Err(InflateError::InvalidStream("invalid distance symbol"));
                        }
                        let distance = usize::from(DIST_BASE[dist_sym])
                            + reader.read_bits(DIST_EXTRA[dist_sym])? as usize;
                        if distance == 0 || distance > out.len() {
                            return Err(InflateError::InvalidStream(
                                "distance before output start",
                            ));
                        }
                        if out.len().saturating_add(length) > max_output_bytes {
                            return Err(InflateError::OutputLimitExceeded);
                        }
                        for _ in 0..length {
                            let b = out[out.len() - distance];
                            out.push(b);
                        }
                    }
                }
            }
            _ => return Err(InflateError::InvalidStream("reserved deflate block type")),
        }
        if bfinal != 0 {
            break;
        }
    }
    Ok(out)
}
