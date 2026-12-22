//! Persistent local `.luauc` bytecode cache for verified OTA bundles.
//!
//! Security boundary:
//! - Bytecode is **never** accepted from network payloads or `.bundle` archives.
//! - Cache entries are compiled locally on device from already-verified Luau source text via a
//!   caller-supplied [`BytecodeCompiler`] (e.g. bridging `perigee_luau::compile_source`).
//! - Every `.luauc` file carries a magic header and a BLAKE3 integrity envelope bound to
//!   `(pack_hash, module_key, source_blake3, compiler_fingerprint, engine_api, bytecode_blake3)`.
//! - Any corrupt, truncated, or mismatched cache entry is deleted and ignored so execution falls
//!   back transparently to compiling from verified source text.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use perigee_sdk::CancelFlag;
use perigee_types::pack::{BundleManifest, Candidate, ENGINE_API, PackKind, PackManifest, Program};
use serde::{Deserialize, Serialize};

use crate::verify::{blake3_hex, is_valid_hex64};

const CACHE_MAGIC: &[u8; 8] = b"PGBC\x01\x00\x00\x00";
const MAX_HEADER_BYTES: usize = 4 * 1024;
const MAX_BYTECODE_ENTRY_BYTES: usize = 512 * 1024;
const MODULE_EXT: &str = ".luau";

/// Pluggable local source-to-bytecode compiler used by [`crate::OtaPlugin`] to precompile
/// verified source packs on device during background staging.
pub trait BytecodeCompiler: Send + Sync {
    /// Stable fingerprint identifying compiler flags and Luau bytecode format version.
    /// Changing this value invalidates stale cached entries automatically.
    fn fingerprint(&self) -> &str;

    /// Compiles verified Luau source text into local `.luauc` bytecode.
    fn compile(&self, source: &str) -> Result<Vec<u8>, String>;
}

/// Summary statistics for the local OTA `.luauc` bytecode cache on disk.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BytecodeCacheStats {
    pub packs: usize,
    pub entries: usize,
    pub total_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct CacheEntryHeader {
    pack_hash: String,
    module_key: String,
    source_blake3: String,
    compiler_fingerprint: String,
    engine_api: String,
    bytecode_blake3: String,
    bytecode_len: usize,
}

#[derive(Clone, Debug)]
pub struct BytecodeCache {
    root: PathBuf,
    max_total_bytes: usize,
}

impl BytecodeCache {
    pub fn new(ota_root: &Path, max_total_bytes: usize) -> Self {
        Self {
            root: ota_root.join("bytecode_cache"),
            max_total_bytes: max_total_bytes.max(MAX_BYTECODE_ENTRY_BYTES),
        }
    }

    fn pack_dir(&self, pack_hash: &str) -> io::Result<PathBuf> {
        if !is_valid_hex64(pack_hash) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid pack hash",
            ));
        }
        Ok(self.root.join(pack_hash))
    }

    fn entry_path(&self, pack_hash: &str, module_key: &str) -> io::Result<PathBuf> {
        let key_hash = blake3_hex(module_key.as_bytes());
        Ok(self.pack_dir(pack_hash)?.join(format!("{key_hash}.luauc")))
    }

    /// Precompiles every `.luau` source file in a verified `Candidate` into `<root>/<pack_hash>/`.
    /// Returns the number of modules compiled and cached. Stops early if `cancel` is triggered or
    /// the cache byte ceiling is reached.
    pub fn precompile_candidate(
        &self,
        pack_hash: &str,
        candidate: &Candidate,
        compiler: &dyn BytecodeCompiler,
        cancel: Option<&CancelFlag>,
    ) -> usize {
        let Ok(bundle_manifest) = BundleManifest::decode(&candidate.manifest) else {
            return 0;
        };
        let Ok(pack_dir) = self.pack_dir(pack_hash) else {
            return 0;
        };
        if fs::create_dir_all(&pack_dir).is_err() {
            return 0;
        }

        let engine_api = ENGINE_API.to_string();
        let fingerprint = compiler.fingerprint().to_owned();
        let mut remaining = self.max_total_bytes;
        let mut compiled_count = 0_usize;

        for pack in &candidate.packs {
            if cancel.is_some_and(CancelFlag::is_cancelled) {
                break;
            }
            let Ok(manifest) = PackManifest::decode(&pack.manifest) else {
                continue;
            };
            if manifest.kind != PackKind::Code {
                continue;
            }
            let is_entry = manifest.id == bundle_manifest.entry;
            for (path, raw) in &pack.files {
                if cancel.is_some_and(CancelFlag::is_cancelled) {
                    break;
                }
                if !path.ends_with(MODULE_EXT) {
                    continue;
                }
                let Ok(source) = std::str::from_utf8(raw) else {
                    continue;
                };
                let module_key = if is_entry {
                    path.clone()
                } else {
                    perigee_types::pack::dependency_bytecode_key(&manifest.id, path)
                };
                let Ok(bytecode) = compiler.compile(source) else {
                    continue;
                };
                if bytecode.is_empty() || bytecode.len() > MAX_BYTECODE_ENTRY_BYTES {
                    continue;
                }
                let header = CacheEntryHeader {
                    pack_hash: pack_hash.to_owned(),
                    module_key: module_key.clone(),
                    source_blake3: blake3_hex(source.as_bytes()),
                    compiler_fingerprint: fingerprint.clone(),
                    engine_api: engine_api.clone(),
                    bytecode_blake3: blake3_hex(&bytecode),
                    bytecode_len: bytecode.len(),
                };
                let Ok(encoded) = encode_entry(&header, &bytecode) else {
                    continue;
                };
                if encoded.len() > remaining {
                    break;
                }
                if let Ok(target) = self.entry_path(pack_hash, &module_key)
                    && write_atomic(&target, &encoded).is_ok()
                {
                    remaining -= encoded.len();
                    compiled_count += 1;
                }
            }
        }
        compiled_count
    }

    /// Loads and integrity-checks all cached `.luauc` modules matching `program` for `pack_hash`.
    /// Corrupt or mismatched files are deleted and skipped cleanly.
    pub fn load_for_program(
        &self,
        pack_hash: &str,
        program: &Program,
        compiler_fingerprint: &str,
    ) -> BTreeMap<String, Arc<[u8]>> {
        let mut out = BTreeMap::new();
        if !is_valid_hex64(pack_hash) {
            return out;
        }
        let engine_api = ENGINE_API.to_string();

        for (path, source) in &program.sources {
            if let Some(bytecode) =
                self.load_verified_entry(pack_hash, path, source, compiler_fingerprint, &engine_api)
            {
                out.insert(path.clone(), bytecode);
            }
        }
        for (pack_id, files) in &program.extra_packs {
            for (path, source) in files {
                let key = perigee_types::pack::dependency_bytecode_key(pack_id, path);
                if let Some(bytecode) = self.load_verified_entry(
                    pack_hash,
                    &key,
                    source,
                    compiler_fingerprint,
                    &engine_api,
                ) {
                    out.insert(key, bytecode);
                }
            }
        }
        out
    }

    fn load_verified_entry(
        &self,
        pack_hash: &str,
        module_key: &str,
        source: &str,
        compiler_fingerprint: &str,
        engine_api: &str,
    ) -> Option<Arc<[u8]>> {
        let path = self.entry_path(pack_hash, module_key).ok()?;
        if !path.exists() {
            return None;
        }
        let max_file = CACHE_MAGIC.len() + 4 + MAX_HEADER_BYTES + MAX_BYTECODE_ENTRY_BYTES;
        let Ok(bytes) = read_bounded(&path, max_file) else {
            let _ = fs::remove_file(&path);
            return None;
        };
        let Some((header, bytecode)) = decode_entry(&bytes) else {
            let _ = fs::remove_file(&path);
            return None;
        };
        let expected_source = blake3_hex(source.as_bytes());
        let valid = header.pack_hash == pack_hash
            && header.module_key == module_key
            && header.source_blake3 == expected_source
            && header.compiler_fingerprint == compiler_fingerprint
            && header.engine_api == engine_api
            && header.bytecode_len == bytecode.len()
            && !bytecode.is_empty()
            && blake3_hex(bytecode) == header.bytecode_blake3;
        if !valid {
            let _ = fs::remove_file(&path);
            return None;
        }
        Some(Arc::from(bytecode))
    }

    /// Deletes cached pack directories not present in `keep_hashes`.
    pub fn prune_except(&self, keep_hashes: &BTreeSet<String>) {
        let Ok(entries) = fs::read_dir(&self.root) else {
            return;
        };
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if !keep_hashes.contains(&name) {
                let path = entry.path();
                if path.is_dir() {
                    let _ = fs::remove_dir_all(path);
                } else {
                    let _ = fs::remove_file(path);
                }
            }
        }
    }

    /// Removes cached bytecode for a single pack hash.
    pub fn remove_pack(&self, pack_hash: &str) {
        if let Ok(dir) = self.pack_dir(pack_hash) {
            let _ = fs::remove_dir_all(dir);
        }
    }

    /// Computes live disk usage statistics for the bytecode cache.
    pub fn stats(&self) -> BytecodeCacheStats {
        let mut stats = BytecodeCacheStats::default();
        let Ok(pack_dirs) = fs::read_dir(&self.root) else {
            return stats;
        };
        for dir in pack_dirs.flatten() {
            let path = dir.path();
            if !path.is_dir() {
                continue;
            }
            let Ok(files) = fs::read_dir(&path) else {
                continue;
            };
            let mut pack_entries = 0_usize;
            for file in files.flatten() {
                if let Ok(meta) = file.metadata()
                    && meta.is_file()
                {
                    pack_entries += 1;
                    stats.entries += 1;
                    stats.total_bytes = stats.total_bytes.saturating_add(meta.len());
                }
            }
            if pack_entries > 0 {
                stats.packs += 1;
            }
        }
        stats
    }
}

fn encode_entry(header: &CacheEntryHeader, bytecode: &[u8]) -> io::Result<Vec<u8>> {
    let header_json = serde_json::to_vec(header)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    if header_json.len() > MAX_HEADER_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "cache header too large",
        ));
    }
    let mut out = Vec::with_capacity(CACHE_MAGIC.len() + 4 + header_json.len() + bytecode.len());
    out.extend_from_slice(CACHE_MAGIC);
    out.extend_from_slice(&(header_json.len() as u32).to_le_bytes());
    out.extend_from_slice(&header_json);
    out.extend_from_slice(bytecode);
    Ok(out)
}

fn decode_entry(bytes: &[u8]) -> Option<(CacheEntryHeader, &[u8])> {
    if bytes.len() < CACHE_MAGIC.len() + 4 || &bytes[..CACHE_MAGIC.len()] != CACHE_MAGIC {
        return None;
    }
    let len_offset = CACHE_MAGIC.len();
    let header_len =
        u32::from_le_bytes(bytes[len_offset..len_offset + 4].try_into().ok()?) as usize;
    if header_len == 0 || header_len > MAX_HEADER_BYTES {
        return None;
    }
    let header_start = len_offset + 4;
    let body_start = header_start.checked_add(header_len)?;
    if body_start > bytes.len() {
        return None;
    }
    let header: CacheEntryHeader = serde_json::from_slice(&bytes[header_start..body_start]).ok()?;
    let bytecode = &bytes[body_start..];
    Some((header, bytecode))
}

fn read_bounded(path: &Path, max_bytes: usize) -> io::Result<Vec<u8>> {
    let file = File::open(path)?;
    let mut limited = file.take(max_bytes.saturating_add(1) as u64);
    let mut buf = Vec::new();
    limited.read_to_end(&mut buf)?;
    if buf.len() > max_bytes {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "cache entry exceeds byte limit",
        ));
    }
    Ok(buf)
}

fn write_atomic(target: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = target.parent().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "target has no parent directory",
        )
    })?;
    fs::create_dir_all(parent)?;
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid file name"))?;
    let tmp = parent.join(format!(".{file_name}.tmp"));
    let write_res = (|| -> io::Result<()> {
        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp, target) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    if let Ok(dir) = File::open(parent) {
        let _ = dir.sync_all();
    }
    Ok(())
}
