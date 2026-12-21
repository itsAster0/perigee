//! Atomic on-disk OTA state and content-addressed bundle storage.
//!
//! All state transitions write to a sibling `.tmp` file, `sync_all()` it, rename atomically into
//! place, and sync the containing directory where supported by the OS.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::verify::is_valid_hex64;

pub const STATE_SCHEMA_VERSION: u32 = 1;
pub const MAX_STATE_FILE_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleSlot {
    pub hash: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive_blake3: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive_sha256: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrialSlot {
    pub hash: String,
    pub version: String,
    pub attempts: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive_blake3: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive_sha256: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackSlotState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<BundleSlot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trial: Option<TrialSlot>,
    #[serde(default)]
    pub trial_generation: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OtaDiskState {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<BundleSlot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trial: Option<TrialSlot>,
    #[serde(default)]
    pub boot_generation: u64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub packs: BTreeMap<String, PackSlotState>,
    #[serde(default)]
    pub quarantined: Vec<String>,
}

fn default_schema_version() -> u32 {
    STATE_SCHEMA_VERSION
}

impl Default for OtaDiskState {
    fn default() -> Self {
        Self {
            schema_version: STATE_SCHEMA_VERSION,
            manifest_url: None,
            active: None,
            trial: None,
            boot_generation: 0,
            packs: BTreeMap::new(),
            quarantined: Vec::new(),
        }
    }
}

impl OtaDiskState {
    pub fn is_quarantined(&self, hash: &str) -> bool {
        self.quarantined.iter().any(|h| h == hash)
    }

    pub fn quarantine(&mut self, hash: String, max_quarantine: usize) {
        if !is_valid_hex64(&hash) || max_quarantine == 0 {
            return;
        }
        self.quarantined.retain(|h| h != &hash);
        self.quarantined.push(hash);
        while self.quarantined.len() > max_quarantine {
            self.quarantined.remove(0);
        }
    }
}

#[derive(Clone, Debug)]
pub struct OtaStorage {
    root: PathBuf,
}

impl OtaStorage {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn state_path(&self) -> PathBuf {
        self.root.join("state.json")
    }

    fn bundles_dir(&self) -> PathBuf {
        self.root.join("bundles")
    }

    pub fn bundle_path(&self, hash: &str) -> io::Result<PathBuf> {
        if !is_valid_hex64(hash) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid bundle hash",
            ));
        }
        Ok(self.bundles_dir().join(format!("{hash}.bundle")))
    }

    pub fn load_state(&self) -> OtaDiskState {
        let path = self.state_path();
        let Ok(bytes) = read_bounded(&path, MAX_STATE_FILE_BYTES) else {
            return OtaDiskState::default();
        };
        serde_json::from_slice(&bytes).unwrap_or_default()
    }

    pub fn save_state(&self, state: &OtaDiskState) -> io::Result<()> {
        fs::create_dir_all(&self.root)?;
        let encoded = serde_json::to_vec_pretty(state)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
        write_atomic(&self.state_path(), &encoded)
    }

    pub fn write_bundle(&self, hash: &str, bytes: &[u8]) -> io::Result<()> {
        let bundles = self.bundles_dir();
        fs::create_dir_all(&bundles)?;
        let target = self.bundle_path(hash)?;
        write_atomic(&target, bytes)
    }

    pub fn read_bundle(&self, hash: &str, max_bytes: usize) -> io::Result<Vec<u8>> {
        let path = self.bundle_path(hash)?;
        read_bounded(&path, max_bytes)
    }

    pub fn remove_bundle(&self, hash: &str) {
        if let Ok(path) = self.bundle_path(hash) {
            let _ = fs::remove_file(path);
        }
    }

    /// Removes unreferenced `.bundle` and stale `.tmp` files under `bundles/`.
    pub fn prune_unreferenced(&self, state: &OtaDiskState) {
        let mut keep = BTreeSet::new();
        if let Some(active) = &state.active {
            keep.insert(format!("{}.bundle", active.hash));
        }
        if let Some(trial) = &state.trial {
            keep.insert(format!("{}.bundle", trial.hash));
        }
        for slot in state.packs.values() {
            if let Some(active) = &slot.active {
                keep.insert(format!("{}.bundle", active.hash));
            }
            if let Some(trial) = &slot.trial {
                keep.insert(format!("{}.bundle", trial.hash));
            }
        }
        let Ok(entries) = fs::read_dir(self.bundles_dir()) else {
            return;
        };
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if !keep.contains(&name) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

fn read_bounded(path: &Path, max_bytes: usize) -> io::Result<Vec<u8>> {
    let file = File::open(path)?;
    let mut limited = file.take(max_bytes.saturating_add(1) as u64);
    let mut buf = Vec::new();
    limited.read_to_end(&mut buf)?;
    if buf.len() > max_bytes {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "file exceeds byte limit",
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

    // Best-effort directory fsync (succeeds on POSIX; ignored if unsupported on a filesystem).
    if let Ok(dir) = File::open(parent) {
        let _ = dir.sync_all();
    }
    Ok(())
}
