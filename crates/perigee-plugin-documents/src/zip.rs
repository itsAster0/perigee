//! Bounded `#![forbid(unsafe_code)]` ZIP reader supporting stored (0) and deflated (8) entries
//! with strict entry-count, per-entry byte, total-uncompressed byte, and compression-ratio limits.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::inflate::{InflateError, inflate_raw};

const EOCD_SIG: u32 = 0x0605_4b50;
const CD_SIG: u32 = 0x0201_4b50;
const LFH_SIG: u32 = 0x0403_4b50;

#[derive(Debug, Clone, Copy)]
pub(crate) struct ZipLimits {
    pub max_entries: usize,
    pub max_entry_bytes: usize,
    pub max_total_uncompressed_bytes: usize,
    pub max_compression_ratio: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ZipError {
    Cancelled,
    LimitExceeded(&'static str),
    InvalidArchive(&'static str),
}

#[derive(Debug, Clone)]
struct EntryMeta {
    method: u16,
    compressed_size: usize,
    uncompressed_size: usize,
    local_header_offset: usize,
}

pub(crate) struct ZipArchive<'a> {
    data: &'a [u8],
    entries: BTreeMap<String, EntryMeta>,
    limits: ZipLimits,
    total_read: usize,
}

fn read_u16(data: &[u8], offset: usize) -> Result<u16, ZipError> {
    let slice = data
        .get(offset..offset + 2)
        .ok_or(ZipError::InvalidArchive("truncated u16"))?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32(data: &[u8], offset: usize) -> Result<u32, ZipError> {
    let slice = data
        .get(offset..offset + 4)
        .ok_or(ZipError::InvalidArchive("truncated u32"))?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn normalize_zip_path(raw: &str) -> Result<String, ZipError> {
    if raw.contains('\0') {
        return Err(ZipError::InvalidArchive("null byte in zip path"));
    }
    let normalized = raw.replace('\\', "/");
    let mut parts = Vec::new();
    for seg in normalized.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(ZipError::InvalidArchive("parent traversal in zip path"));
        }
        parts.push(seg);
    }
    Ok(parts.join("/"))
}

impl<'a> ZipArchive<'a> {
    pub(crate) fn open(data: &'a [u8], limits: ZipLimits) -> Result<Self, ZipError> {
        if data.len() < 22 {
            return Err(ZipError::InvalidArchive(
                "file too small to be a ZIP archive",
            ));
        }
        // Locate End of Central Directory (last 64 KiB + 22 bytes).
        let search_start = data.len().saturating_sub(65_557);
        let mut eocd_pos = None;
        let mut pos = data.len() - 22;
        loop {
            if read_u32(data, pos)? == EOCD_SIG {
                let comment_len = usize::from(read_u16(data, pos + 20)?);
                if pos + 22 + comment_len == data.len() {
                    eocd_pos = Some(pos);
                    break;
                }
            }
            if pos == search_start {
                break;
            }
            pos -= 1;
        }
        let eocd = eocd_pos.ok_or(ZipError::InvalidArchive(
            "missing ZIP end of central directory",
        ))?;
        let entry_count = usize::from(read_u16(data, eocd + 10)?);
        if entry_count > limits.max_entries {
            return Err(ZipError::LimitExceeded("ZIP entry count exceeds limit"));
        }
        let cd_size = read_u32(data, eocd + 12)? as usize;
        let cd_offset = read_u32(data, eocd + 16)? as usize;
        let cd_end = cd_offset
            .checked_add(cd_size)
            .ok_or(ZipError::InvalidArchive("central directory overflow"))?;
        if cd_end > eocd {
            return Err(ZipError::InvalidArchive("central directory out of bounds"));
        }

        let mut entries = BTreeMap::new();
        let mut cursor = cd_offset;
        for _ in 0..entry_count {
            if cursor + 46 > cd_end || read_u32(data, cursor)? != CD_SIG {
                return Err(ZipError::InvalidArchive("invalid central directory header"));
            }
            let method = read_u16(data, cursor + 10)?;
            let compressed_size = read_u32(data, cursor + 20)? as usize;
            let uncompressed_size = read_u32(data, cursor + 24)? as usize;
            let name_len = usize::from(read_u16(data, cursor + 28)?);
            let extra_len = usize::from(read_u16(data, cursor + 30)?);
            let comment_len = usize::from(read_u16(data, cursor + 32)?);
            let local_header_offset = read_u32(data, cursor + 42)? as usize;
            let name_start = cursor + 46;
            let name_end = name_start
                .checked_add(name_len)
                .ok_or(ZipError::InvalidArchive("entry name overflow"))?;
            if name_end > cd_end {
                return Err(ZipError::InvalidArchive("truncated entry name"));
            }
            let raw_name = std::str::from_utf8(&data[name_start..name_end])
                .map_err(|_| ZipError::InvalidArchive("non-UTF-8 zip entry name"))?;
            let path = normalize_zip_path(raw_name)?;
            cursor = name_end
                .checked_add(extra_len)
                .and_then(|v| v.checked_add(comment_len))
                .ok_or(ZipError::InvalidArchive(
                    "central directory cursor overflow",
                ))?;
            if cursor > cd_end {
                return Err(ZipError::InvalidArchive(
                    "central directory entry truncated",
                ));
            }
            if !path.is_empty() && !raw_name.ends_with('/') {
                entries.insert(
                    path,
                    EntryMeta {
                        method,
                        compressed_size,
                        uncompressed_size,
                        local_header_offset,
                    },
                );
            }
        }
        Ok(Self {
            data,
            entries,
            limits,
            total_read: 0,
        })
    }

    pub(crate) fn read_entry(
        &mut self,
        path: &str,
        cancel: &AtomicBool,
    ) -> Result<Option<Vec<u8>>, ZipError> {
        if cancel.load(Ordering::Relaxed) {
            return Err(ZipError::Cancelled);
        }
        let normalized = normalize_zip_path(path)?;
        let Some(meta) = self.entries.get(&normalized).cloned() else {
            return Ok(None);
        };
        let remaining_budget = self
            .limits
            .max_total_uncompressed_bytes
            .saturating_sub(self.total_read);
        let ratio_cap = meta
            .compressed_size
            .saturating_mul(self.limits.max_compression_ratio)
            .max(64 * 1024);
        let allowed_entry_bytes = self
            .limits
            .max_entry_bytes
            .min(remaining_budget)
            .min(ratio_cap);
        if meta.uncompressed_size > allowed_entry_bytes {
            return Err(ZipError::LimitExceeded(
                "ZIP entry expansion exceeds safety limit",
            ));
        }

        let lh = meta.local_header_offset;
        if lh + 30 > self.data.len() || read_u32(self.data, lh)? != LFH_SIG {
            return Err(ZipError::InvalidArchive("invalid ZIP local file header"));
        }
        let name_len = usize::from(read_u16(self.data, lh + 26)?);
        let extra_len = usize::from(read_u16(self.data, lh + 28)?);
        let data_start = lh
            .checked_add(30)
            .and_then(|v| v.checked_add(name_len))
            .and_then(|v| v.checked_add(extra_len))
            .ok_or(ZipError::InvalidArchive("local header offset overflow"))?;
        let data_end = data_start
            .checked_add(meta.compressed_size)
            .ok_or(ZipError::InvalidArchive("entry data length overflow"))?;
        if data_end > self.data.len() {
            return Err(ZipError::InvalidArchive("ZIP entry data truncated"));
        }
        let compressed = &self.data[data_start..data_end];
        let bytes = match meta.method {
            0 => {
                if compressed.len() > allowed_entry_bytes {
                    return Err(ZipError::LimitExceeded(
                        "ZIP stored entry exceeds safety limit",
                    ));
                }
                compressed.to_vec()
            }
            8 => inflate_raw(compressed, allowed_entry_bytes, cancel).map_err(|err| match err {
                InflateError::Cancelled => ZipError::Cancelled,
                InflateError::OutputLimitExceeded => {
                    ZipError::LimitExceeded("ZIP decompressed output exceeds safety limit")
                }
                InflateError::InvalidStream(msg) => ZipError::InvalidArchive(msg),
            })?,
            _ => {
                return Err(ZipError::InvalidArchive(
                    "unsupported ZIP compression method (only stored/deflate supported)",
                ));
            }
        };
        self.total_read = self.total_read.saturating_add(bytes.len());
        Ok(Some(bytes))
    }

    pub(crate) fn entry_names(&self) -> Vec<String> {
        self.entries.keys().cloned().collect()
    }
}
