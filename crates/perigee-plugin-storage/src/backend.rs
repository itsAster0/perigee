//! Pluggable key-value backends (`KvBackend`), including in-memory and atomic file-backed stores.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use crate::StorageError;

/// Pluggable storage backend for one named store.
///
/// Built-in implementations:
/// - [`MemoryBackend`]: ephemeral in-memory map for headless tests or transient caches.
/// - [`AtomicFileBackend`]: crash-safe single-file store (`write .tmp -> sync_all -> rename`)
///   at any caller-chosen filesystem path.
///
/// Host apps can also implement this trait to wrap platform-native backends such as Android
/// `SharedPreferences` / EncryptedSharedPreferences or iOS `UserDefaults` / Keychain.
pub trait KvBackend: Send + Sync {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, StorageError>;
    fn set(&self, key: &str, value: &[u8]) -> Result<(), StorageError>;
    fn delete(&self, key: &str) -> Result<bool, StorageError>;
    fn keys(&self, prefix: Option<&str>) -> Result<Vec<String>, StorageError>;
    fn clear(&self) -> Result<(), StorageError>;
    fn len(&self) -> Result<usize, StorageError>;

    fn is_empty(&self) -> Result<bool, StorageError> {
        Ok(self.len()? == 0)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// In-memory [`KvBackend`] backed by a sorted `BTreeMap`.
#[derive(Debug, Default)]
pub struct MemoryBackend {
    entries: Mutex<BTreeMap<String, Vec<u8>>>,
}

impl MemoryBackend {
    pub fn new() -> Self {
        Self::default()
    }
}

impl KvBackend for MemoryBackend {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        Ok(lock(&self.entries).get(key).cloned())
    }

    fn set(&self, key: &str, value: &[u8]) -> Result<(), StorageError> {
        lock(&self.entries).insert(key.to_owned(), value.to_vec());
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<bool, StorageError> {
        Ok(lock(&self.entries).remove(key).is_some())
    }

    fn keys(&self, prefix: Option<&str>) -> Result<Vec<String>, StorageError> {
        let map = lock(&self.entries);
        Ok(map
            .keys()
            .filter(|k| prefix.is_none_or(|p| k.starts_with(p)))
            .cloned()
            .collect())
    }

    fn clear(&self) -> Result<(), StorageError> {
        lock(&self.entries).clear();
        Ok(())
    }

    fn len(&self) -> Result<usize, StorageError> {
        Ok(lock(&self.entries).len())
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct FileEnvelope {
    version: u32,
    entries: BTreeMap<String, String>,
}

/// Crash-safe file-backed [`KvBackend`] storing base64-encoded values in a single JSON file
/// updated atomically via `write .tmp -> sync_all -> rename`.
#[derive(Debug)]
pub struct AtomicFileBackend {
    path: PathBuf,
    max_file_bytes: usize,
    entries: Mutex<BTreeMap<String, Vec<u8>>>,
}

impl AtomicFileBackend {
    /// Opens or initializes an atomic file store at `path` with a default 8 MiB file ceiling.
    pub fn open(path: impl Into<PathBuf>) -> Result<Self, StorageError> {
        Self::open_with_max_bytes(path, 8 * 1024 * 1024)
    }

    /// Opens or initializes an atomic file store at `path` with an explicit file size limit.
    pub fn open_with_max_bytes(
        path: impl Into<PathBuf>,
        max_file_bytes: usize,
    ) -> Result<Self, StorageError> {
        let path = path.into();
        let loaded = if path.exists() {
            let meta = fs::metadata(&path).map_err(|e| StorageError::Io(e.to_string()))?;
            if meta.len() as usize > max_file_bytes {
                return Err(StorageError::LimitExceeded(format!(
                    "storage file exceeds {max_file_bytes} bytes"
                )));
            }
            let bytes = fs::read(&path).map_err(|e| StorageError::Io(e.to_string()))?;
            let env: FileEnvelope =
                serde_json::from_slice(&bytes).map_err(|e| StorageError::Corrupt(e.to_string()))?;
            let mut map = BTreeMap::new();
            for (k, v) in env.entries {
                let decoded = decode_base64(&v)
                    .map_err(|msg| StorageError::Corrupt(format!("invalid entry `{k}`: {msg}")))?;
                map.insert(k, decoded);
            }
            map
        } else {
            BTreeMap::new()
        };
        Ok(Self {
            path,
            max_file_bytes,
            entries: Mutex::new(loaded),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn flush_locked(&self, map: &BTreeMap<String, Vec<u8>>) -> Result<(), StorageError> {
        let mut encoded = BTreeMap::new();
        for (k, v) in map {
            encoded.insert(k.clone(), encode_base64(v));
        }
        let env = FileEnvelope {
            version: 1,
            entries: encoded,
        };
        let payload = serde_json::to_vec(&env).map_err(|e| StorageError::Io(e.to_string()))?;
        if payload.len() > self.max_file_bytes {
            return Err(StorageError::LimitExceeded(format!(
                "serialized store exceeds {} bytes",
                self.max_file_bytes
            )));
        }
        if let Some(parent) = self.path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|e| StorageError::Io(e.to_string()))?;
        }
        let tmp_name = format!(
            "{}.tmp",
            self.path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("store")
        );
        let tmp_path = self.path.with_file_name(tmp_name);
        {
            let mut file = File::create(&tmp_path).map_err(|e| StorageError::Io(e.to_string()))?;
            file.write_all(&payload)
                .map_err(|e| StorageError::Io(e.to_string()))?;
            file.sync_all()
                .map_err(|e| StorageError::Io(e.to_string()))?;
        }
        fs::rename(&tmp_path, &self.path).map_err(|e| StorageError::Io(e.to_string()))?;
        Ok(())
    }
}

impl KvBackend for AtomicFileBackend {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        Ok(lock(&self.entries).get(key).cloned())
    }

    fn set(&self, key: &str, value: &[u8]) -> Result<(), StorageError> {
        let mut map = lock(&self.entries);
        let prev = map.insert(key.to_owned(), value.to_vec());
        if let Err(err) = self.flush_locked(&map) {
            match prev {
                Some(old) => {
                    map.insert(key.to_owned(), old);
                }
                None => {
                    map.remove(key);
                }
            }
            return Err(err);
        }
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<bool, StorageError> {
        let mut map = lock(&self.entries);
        let Some(prev) = map.remove(key) else {
            return Ok(false);
        };
        if let Err(err) = self.flush_locked(&map) {
            map.insert(key.to_owned(), prev);
            return Err(err);
        }
        Ok(true)
    }

    fn keys(&self, prefix: Option<&str>) -> Result<Vec<String>, StorageError> {
        let map = lock(&self.entries);
        Ok(map
            .keys()
            .filter(|k| prefix.is_none_or(|p| k.starts_with(p)))
            .cloned()
            .collect())
    }

    fn clear(&self) -> Result<(), StorageError> {
        let mut map = lock(&self.entries);
        if map.is_empty() {
            return Ok(());
        }
        let prev = std::mem::take(&mut *map);
        if let Err(err) = self.flush_locked(&map) {
            *map = prev;
            return Err(err);
        }
        Ok(())
    }

    fn len(&self) -> Result<usize, StorageError> {
        Ok(lock(&self.entries).len())
    }
}

const B64_ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub(crate) fn encode_base64(input: &[u8]) -> String {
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

pub(crate) fn decode_base64(input: &str) -> Result<Vec<u8>, &'static str> {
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
