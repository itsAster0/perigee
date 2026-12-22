//! Extensible first-party OTA delivery plugin (`@perigee/ota`).
//!
//! Combines a [`BundleProvider`], a lifecycle [`Observer`], and the grant-gated `@perigee/ota`
//! Luau module behind the public `perigee-sdk` plugin API (no private engine hooks).
//!
//! Apps plug in their own distribution transport ([`OtaTransport`] or [`OtaSource`]) and
//! authenticity/rollout rules ([`OtaPolicy`]), while Perigee owns digest + pack verification,
//! atomic disk staging, trial boot accounting, `MountHealthy` promotion, and automatic rollback +
//! quarantine on `MountFailed` or crash-before-healthy.

#![forbid(unsafe_code)]

#[rustfmt::skip]
#[path = "../generated/rust/modules.rs"]
pub mod modules;

mod cache;
mod read_only;
mod sha256;
mod source;
mod storage;
mod verify;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use perigee_sdk::{
    BundleProvider, BundleRequest, Call, CancelFlag, ContextScope, LifecycleEvent, Module,
    ModuleFactory, Observer, Plugin, PluginError, ProviderError, Registrar, SDK_VERSION,
};
use perigee_types::pack::{
    BundleManifest, BundleMember, Candidate, ENGINE_API, Hash, Installed, MAX_BUNDLE_BYTES,
    PackManifest, Program,
};
use perigee_types::schema::Platform;
use perigee_types::{ModuleFault, ModuleSpec, VersionRange};

use crate::cache::BytecodeCache;
use crate::modules::{OtaAdapter, OtaModule, Pending, ota};
use crate::storage::{BundleSlot, OtaDiskState, OtaStorage, TrialSlot};

pub use crate::cache::{BytecodeCacheStats, BytecodeCompiler};
pub use crate::read_only::{ReadOnlyBundleSource, ReadOnlyOtaProvider, ReadOnlyResolution};
pub use crate::source::{
    DefaultOtaPolicy, FetchedUpdate, ManifestSource, OtaContext, OtaManifest, OtaManifestCandidate,
    OtaPolicy, OtaSource, OtaTransport, TransportError, UpdateCheck, default_validate_https_url,
};
pub use crate::verify::{VerifyError, blake3_hex, content_hash, sha256_hex};

/// Configuration limits and defaults for [`OtaPlugin`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OtaConfig {
    /// Maximum accepted `.bundle` size in bytes (clamped to `MAX_BUNDLE_BYTES`).
    pub max_bundle_bytes: usize,
    /// Maximum accepted manifest payload size in bytes.
    pub max_manifest_bytes: usize,
    /// Trial boots allowed before a crash-before-healthy triggers automatic rollback + quarantine.
    pub max_trial_attempts: u32,
    /// Maximum quarantined bundle hashes retained on disk.
    pub max_quarantine: usize,
    /// Maximum total bytes retained by the local `.luauc` bytecode cache on disk.
    pub max_bytecode_cache_bytes: usize,
    /// Optional initial manifest URL used when none has been persisted yet.
    pub default_manifest_url: Option<String>,
}

impl Default for OtaConfig {
    fn default() -> Self {
        Self {
            max_bundle_bytes: MAX_BUNDLE_BYTES,
            max_manifest_bytes: 64 * 1024,
            max_trial_attempts: 1,
            max_quarantine: 32,
            max_bytecode_cache_bytes: 8 * 1024 * 1024,
            default_manifest_url: None,
        }
    }
}

/// Which bundle source the current boot resolved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BootSource {
    Bundled,
    Active,
    Trial,
}

/// Snapshot of one per-pack OTA slot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackSlotStatus {
    pub active_hash: Option<String>,
    pub active_version: Option<String>,
    pub staged_hash: Option<String>,
    pub staged_version: Option<String>,
    pub staged_attempts: u32,
    pub trial_generation: u64,
}

/// Snapshot of current OTA status exposed to both Rust callers and `@perigee/ota.status()`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OtaStatus {
    pub source: BootSource,
    pub healthy: bool,
    pub running_hash: Option<String>,
    pub active_hash: Option<String>,
    pub active_version: Option<String>,
    pub staged_hash: Option<String>,
    pub staged_version: Option<String>,
    pub staged_attempts: u32,
    pub manifest_url: Option<String>,
    pub quarantined_count: usize,
    pub boot_generation: u64,
}

/// Result of checking or staging an update.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StageOutcome {
    UpToDate,
    Staged { hash: String, version: String },
}

/// Errors produced by OTA configuration, transport, verification, policy, or storage.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OtaError {
    StorageUnavailable,
    NoSource,
    NoManifestUrl,
    InvalidArgument(String),
    Transport(TransportError),
    Verify(VerifyError),
    PolicyRejected(String),
    Quarantined(String),
    Cancelled,
    Io(String),
}

impl fmt::Display for OtaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::StorageUnavailable => f.write_str("OTA storage directory is not configured"),
            Self::NoSource => f.write_str("no OTA update source is configured"),
            Self::NoManifestUrl => f.write_str("no OTA manifest URL is configured"),
            Self::InvalidArgument(why) => write!(f, "invalid argument: {why}"),
            Self::Transport(err) => write!(f, "{err}"),
            Self::Verify(err) => write!(f, "{err}"),
            Self::PolicyRejected(why) => write!(f, "update rejected by policy: {why}"),
            Self::Quarantined(hash) => write!(f, "bundle {hash} is quarantined"),
            Self::Cancelled => f.write_str("update cancelled"),
            Self::Io(why) => write!(f, "OTA storage error: {why}"),
        }
    }
}

impl std::error::Error for OtaError {}

impl From<OtaError> for ModuleFault {
    fn from(error: OtaError) -> Self {
        match error {
            OtaError::StorageUnavailable
            | OtaError::NoSource
            | OtaError::Transport(TransportError::Unavailable(_)) => {
                ModuleFault::unavailable("OTA update source or storage is unavailable")
            }
            OtaError::NoManifestUrl | OtaError::InvalidArgument(_) => {
                ModuleFault::invalid_argument("invalid OTA argument or manifest URL")
            }
            OtaError::Transport(TransportError::TooLarge)
            | OtaError::Verify(VerifyError::TooLarge(_)) => {
                ModuleFault::limit("OTA payload exceeds size limit")
            }
            OtaError::Cancelled => ModuleFault::cancelled("OTA update cancelled"),
            OtaError::Quarantined(_) => ModuleFault::internal("candidate bundle is quarantined"),
            OtaError::PolicyRejected(_) => {
                ModuleFault::internal("candidate bundle rejected by policy")
            }
            OtaError::Verify(_) => ModuleFault::internal("candidate bundle failed verification"),
            OtaError::Transport(TransportError::Rejected(_)) => {
                ModuleFault::internal("update source rejected request")
            }
            OtaError::Io(_) => ModuleFault::internal("OTA storage operation failed"),
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

struct BundledFallback(Vec<u8>);

impl BundleProvider for BundledFallback {
    fn id(&self) -> &str {
        "@perigee/bundled"
    }

    fn resolve(&self, _request: &BundleRequest<'_>) -> Result<Candidate, ProviderError> {
        Candidate::decode(&self.0).map_err(|error| ProviderError::Failed(error.to_string()))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum BootState {
    Bundled {
        hash: Option<String>,
    },
    Active {
        hash: String,
        version: String,
    },
    Trial {
        hash: String,
        version: String,
        archive_blake3: Option<String>,
        archive_sha256: Option<String>,
    },
}

impl BootState {
    fn source(&self) -> BootSource {
        match self {
            Self::Bundled { .. } => BootSource::Bundled,
            Self::Active { .. } => BootSource::Active,
            Self::Trial { .. } => BootSource::Trial,
        }
    }

    fn running_hash(&self) -> Option<&str> {
        match self {
            Self::Bundled { hash } => hash.as_deref(),
            Self::Active { hash, .. } | Self::Trial { hash, .. } => Some(hash.as_str()),
        }
    }

    fn running_version(&self) -> Option<&str> {
        match self {
            Self::Bundled { .. } => None,
            Self::Active { version, .. } | Self::Trial { version, .. } => Some(version.as_str()),
        }
    }
}

struct OtaInner {
    disk: OtaDiskState,
    boot: BootState,
    boot_pack_trials: Vec<(String, TrialSlot)>,
    healthy: bool,
    installed: Option<Installed>,
    targeting: BTreeMap<String, String>,
}

struct OtaShared {
    storage: Option<OtaStorage>,
    bytecode_cache: Option<BytecodeCache>,
    bytecode_compiler: Option<Arc<dyn BytecodeCompiler>>,
    fallback: Arc<dyn BundleProvider>,
    source: Option<Arc<dyn OtaSource>>,
    policy: Arc<dyn OtaPolicy>,
    config: OtaConfig,
    /// Serializes staging writes so concurrent checks cannot race on `state.json`.
    stage_gate: Mutex<()>,
    inner: Mutex<OtaInner>,
}

impl OtaShared {
    fn prune_all(&self, storage: &OtaStorage, state: &OtaDiskState) {
        storage.prune_unreferenced(state);
        if let Some(cache) = &self.bytecode_cache {
            let mut keep = BTreeSet::new();
            if let Some(active) = &state.active {
                keep.insert(active.hash.clone());
            }
            if let Some(trial) = &state.trial {
                keep.insert(trial.hash.clone());
            }
            for slot in state.packs.values() {
                if let Some(active) = &slot.active {
                    keep.insert(active.hash.clone());
                }
                if let Some(trial) = &slot.trial {
                    keep.insert(trial.hash.clone());
                }
            }
            cache.prune_except(&keep);
        }
    }

    fn load_cached_bytecode(
        &self,
        bundle_hash: &str,
        program: &Program,
    ) -> BTreeMap<String, Arc<[u8]>> {
        let (Some(cache), Some(compiler)) = (&self.bytecode_cache, &self.bytecode_compiler) else {
            return BTreeMap::new();
        };
        cache.load_for_program(bundle_hash, program, compiler.fingerprint())
    }

    fn bytecode_cache_stats(&self) -> BytecodeCacheStats {
        self.bytecode_cache
            .as_ref()
            .map(BytecodeCache::stats)
            .unwrap_or_default()
    }
    fn effective_manifest_url<'a>(&'a self, disk: &'a OtaDiskState) -> Option<&'a str> {
        disk.manifest_url
            .as_deref()
            .or(self.config.default_manifest_url.as_deref())
    }

    fn status(&self) -> OtaStatus {
        let inner = lock(&self.inner);
        OtaStatus {
            source: inner.boot.source(),
            healthy: inner.healthy,
            running_hash: inner.boot.running_hash().map(str::to_owned),
            active_hash: inner.disk.active.as_ref().map(|s| s.hash.clone()),
            active_version: inner.disk.active.as_ref().map(|s| s.version.clone()),
            staged_hash: inner.disk.trial.as_ref().map(|s| s.hash.clone()),
            staged_version: inner.disk.trial.as_ref().map(|s| s.version.clone()),
            staged_attempts: inner.disk.trial.as_ref().map_or(0, |s| s.attempts),
            manifest_url: self.effective_manifest_url(&inner.disk).map(str::to_owned),
            quarantined_count: inner.disk.quarantined.len(),
            boot_generation: inner.disk.boot_generation,
        }
    }

    fn pack_slots(&self) -> BTreeMap<String, PackSlotStatus> {
        let inner = lock(&self.inner);
        inner
            .disk
            .packs
            .iter()
            .map(|(pack_id, slot)| {
                (
                    pack_id.clone(),
                    PackSlotStatus {
                        active_hash: slot.active.as_ref().map(|s| s.hash.clone()),
                        active_version: slot.active.as_ref().map(|s| s.version.clone()),
                        staged_hash: slot.trial.as_ref().map(|s| s.hash.clone()),
                        staged_version: slot.trial.as_ref().map(|s| s.version.clone()),
                        staged_attempts: slot.trial.as_ref().map_or(0, |s| s.attempts),
                        trial_generation: slot.trial_generation,
                    },
                )
            })
            .collect()
    }

    fn set_manifest_url(&self, url: String) -> Result<bool, OtaError> {
        let storage = self.storage.as_ref().ok_or(OtaError::StorageUnavailable)?;
        self.policy
            .validate_manifest_url(&url)
            .map_err(OtaError::InvalidArgument)?;
        let mut inner = lock(&self.inner);
        if inner.disk.manifest_url.as_deref() == Some(url.as_str()) {
            return Ok(false);
        }
        let mut next = inner.disk.clone();
        next.manifest_url = Some(url);
        storage
            .save_state(&next)
            .map_err(|err| OtaError::Io(err.to_string()))?;
        inner.disk = next;
        Ok(true)
    }

    fn rollback(&self) -> Result<bool, OtaError> {
        let storage = self.storage.as_ref().ok_or(OtaError::StorageUnavailable)?;
        let _gate = lock(&self.stage_gate);
        let mut inner = lock(&self.inner);
        let had_ota = inner.disk.active.is_some()
            || inner.disk.trial.is_some()
            || !inner.disk.packs.is_empty();
        if !had_ota {
            return Ok(false);
        }
        let mut next = inner.disk.clone();
        next.active = None;
        next.trial = None;
        next.packs.clear();
        storage
            .save_state(&next)
            .map_err(|err| OtaError::Io(err.to_string()))?;
        self.prune_all(storage, &next);
        inner.disk = next;
        Ok(true)
    }

    fn rollback_pack(&self, pack_id: &str) -> Result<bool, OtaError> {
        let storage = self.storage.as_ref().ok_or(OtaError::StorageUnavailable)?;
        let _gate = lock(&self.stage_gate);
        let mut inner = lock(&self.inner);
        if !inner.disk.packs.contains_key(pack_id) {
            return Ok(false);
        }
        let mut next = inner.disk.clone();
        next.packs.remove(pack_id);
        storage
            .save_state(&next)
            .map_err(|err| OtaError::Io(err.to_string()))?;
        self.prune_all(storage, &next);
        inner.disk = next;
        Ok(true)
    }

    fn clear_quarantine(&self) -> Result<(), OtaError> {
        let storage = self.storage.as_ref().ok_or(OtaError::StorageUnavailable)?;
        let _gate = lock(&self.stage_gate);
        let mut inner = lock(&self.inner);
        if inner.disk.quarantined.is_empty() {
            return Ok(());
        }
        let mut next = inner.disk.clone();
        next.quarantined.clear();
        storage
            .save_state(&next)
            .map_err(|err| OtaError::Io(err.to_string()))?;
        inner.disk = next;
        Ok(())
    }

    fn is_quarantined(&self, hash: &str) -> bool {
        lock(&self.inner).disk.is_quarantined(hash)
    }

    fn build_context(&self, manifest_url: String) -> (OtaContext, Option<Installed>) {
        let inner = lock(&self.inner);
        let current_hash = inner
            .boot
            .running_hash()
            .and_then(|hex| blake3::Hash::from_hex(hex).ok())
            .map(|h| Hash(*h.as_bytes()));
        let mut targeting = inner.targeting.clone();
        if let Some(installed) = &inner.installed {
            targeting
                .entry("engine_api".to_owned())
                .or_insert_with(|| installed.api.to_string());
            targeting
                .entry("sdk".to_owned())
                .or_insert_with(|| installed.sdk.to_string());
            targeting
                .entry("std".to_owned())
                .or_insert_with(|| installed.std.to_string());
            targeting
                .entry("platform".to_owned())
                .or_insert_with(|| platform_name(installed.platform).to_owned());
        } else {
            targeting
                .entry("engine_api".to_owned())
                .or_insert_with(|| ENGINE_API.to_string());
            targeting
                .entry("sdk".to_owned())
                .or_insert_with(|| SDK_VERSION.to_string());
        }
        let ctx = OtaContext {
            manifest_url,
            current_hash,
            current_version: inner.boot.running_version().map(str::to_owned),
            active_archive_blake3: inner
                .disk
                .active
                .as_ref()
                .and_then(|s| s.archive_blake3.clone()),
            active_archive_sha256: inner
                .disk
                .active
                .as_ref()
                .and_then(|s| s.archive_sha256.clone()),
            staged_archive_blake3: inner
                .disk
                .trial
                .as_ref()
                .and_then(|s| s.archive_blake3.clone()),
            staged_archive_sha256: inner
                .disk
                .trial
                .as_ref()
                .and_then(|s| s.archive_sha256.clone()),
            targeting,
        };
        (ctx, inner.installed.clone())
    }

    fn check_and_stage(
        &self,
        manifest_url_override: Option<&str>,
        cancel: Option<&CancelFlag>,
    ) -> Result<StageOutcome, OtaError> {
        if cancel.is_some_and(CancelFlag::is_cancelled) {
            return Err(OtaError::Cancelled);
        }
        if self.storage.is_none() {
            return Err(OtaError::StorageUnavailable);
        }
        let source = self.source.as_ref().ok_or(OtaError::NoSource)?;

        let manifest_url = match manifest_url_override {
            Some(url) => {
                self.policy
                    .validate_manifest_url(url)
                    .map_err(OtaError::InvalidArgument)?;
                url.to_owned()
            }
            None => {
                let inner = lock(&self.inner);
                self.effective_manifest_url(&inner.disk)
                    .map(str::to_owned)
                    .ok_or(OtaError::NoManifestUrl)?
            }
        };

        let (context, installed) = self.build_context(manifest_url);
        let fetched = source
            .check_and_fetch(
                &context,
                self.policy.as_ref(),
                self.config.max_manifest_bytes,
                self.config.max_bundle_bytes,
            )
            .map_err(OtaError::Transport)?;

        if cancel.is_some_and(CancelFlag::is_cancelled) {
            return Err(OtaError::Cancelled);
        }

        match fetched {
            UpdateCheck::UpToDate => Ok(StageOutcome::UpToDate),
            UpdateCheck::Available(update) => {
                self.stage_update_with_context(update, installed.as_ref(), &context, cancel)
            }
        }
    }

    fn stage_update_with_context(
        &self,
        update: FetchedUpdate,
        installed_override: Option<&Installed>,
        context: &OtaContext,
        cancel: Option<&CancelFlag>,
    ) -> Result<StageOutcome, OtaError> {
        let storage = self.storage.as_ref().ok_or(OtaError::StorageUnavailable)?;
        if update.version.trim().is_empty() || update.version.len() > 128 {
            return Err(OtaError::InvalidArgument(
                "version must be a nonempty string <= 128 bytes".to_owned(),
            ));
        }

        let (archive_blake3, archive_sha256) = verify::verify_archive_digests(
            &update.bytes,
            update.blake3.as_deref(),
            update.sha256.as_deref(),
        )
        .map_err(OtaError::Verify)?;

        let cached_installed = if installed_override.is_none() {
            lock(&self.inner).installed.clone()
        } else {
            None
        };
        let installed = installed_override.or(cached_installed.as_ref());

        let (candidate, bundle_hash) = verify::decode_and_verify_bundle(
            &update.bytes,
            self.config.max_bundle_bytes,
            installed,
        )
        .map_err(OtaError::Verify)?;
        let hash_hex = bundle_hash.to_string();

        self.policy
            .verify_bundle(&update, bundle_hash, context)
            .map_err(OtaError::PolicyRejected)?;

        if cancel.is_some_and(CancelFlag::is_cancelled) {
            return Err(OtaError::Cancelled);
        }

        let _gate = lock(&self.stage_gate);
        {
            let inner = lock(&self.inner);
            if inner.disk.is_quarantined(&hash_hex) {
                return Err(OtaError::Quarantined(hash_hex));
            }
            let already_active = inner
                .disk
                .active
                .as_ref()
                .is_some_and(|s| s.hash == hash_hex);
            let already_trial = inner
                .disk
                .trial
                .as_ref()
                .is_some_and(|s| s.hash == hash_hex);
            let already_running = inner.boot.running_hash() == Some(hash_hex.as_str());
            if already_active || already_trial || already_running {
                return Ok(StageOutcome::UpToDate);
            }
        }

        // Write verified bundle bytes atomically before updating state.json.
        storage
            .write_bundle(&hash_hex, &update.bytes)
            .map_err(|err| OtaError::Io(err.to_string()))?;

        // Background-precompile verified source modules into the local `.luauc` cache when a
        // `BytecodeCompiler` is configured. Failures never block staging (source fallback stays intact).
        if let (Some(cache), Some(compiler)) = (&self.bytecode_cache, &self.bytecode_compiler) {
            cache.precompile_candidate(&hash_hex, &candidate, compiler.as_ref(), cancel);
        }

        let mut inner = lock(&self.inner);
        let mut next = inner.disk.clone();
        next.trial = Some(TrialSlot {
            hash: hash_hex.clone(),
            version: update.version.clone(),
            attempts: 0,
            archive_blake3: Some(archive_blake3),
            archive_sha256,
        });
        storage
            .save_state(&next)
            .map_err(|err| OtaError::Io(err.to_string()))?;
        self.prune_all(storage, &next);
        inner.disk = next;

        Ok(StageOutcome::Staged {
            hash: hash_hex,
            version: update.version,
        })
    }

    fn stage_pack_with_context(
        &self,
        pack_id: &str,
        update: FetchedUpdate,
        installed_override: Option<&Installed>,
        context: &OtaContext,
        cancel: Option<&CancelFlag>,
    ) -> Result<StageOutcome, OtaError> {
        let storage = self.storage.as_ref().ok_or(OtaError::StorageUnavailable)?;
        let pack_id = pack_id.trim();
        if pack_id.is_empty() || pack_id.len() > 128 {
            return Err(OtaError::InvalidArgument(
                "pack_id must be a nonempty string <= 128 bytes".to_owned(),
            ));
        }
        if update.version.trim().is_empty() || update.version.len() > 128 {
            return Err(OtaError::InvalidArgument(
                "version must be a nonempty string <= 128 bytes".to_owned(),
            ));
        }

        let (archive_blake3, archive_sha256) = verify::verify_archive_digests(
            &update.bytes,
            update.blake3.as_deref(),
            update.sha256.as_deref(),
        )
        .map_err(OtaError::Verify)?;

        let cached_installed = if installed_override.is_none() {
            lock(&self.inner).installed.clone()
        } else {
            None
        };
        let installed = installed_override.or(cached_installed.as_ref());

        let (candidate, bundle_hash) = verify::decode_and_verify_bundle(
            &update.bytes,
            self.config.max_bundle_bytes,
            installed,
        )
        .map_err(OtaError::Verify)?;
        if extract_pack_from_candidate(&candidate, pack_id).is_none() {
            return Err(OtaError::InvalidArgument(format!(
                "bundle does not contain pack `{pack_id}`"
            )));
        }
        let hash_hex = bundle_hash.to_string();

        self.policy
            .verify_bundle(&update, bundle_hash, context)
            .map_err(OtaError::PolicyRejected)?;

        if cancel.is_some_and(CancelFlag::is_cancelled) {
            return Err(OtaError::Cancelled);
        }

        let _gate = lock(&self.stage_gate);
        {
            let inner = lock(&self.inner);
            if inner.disk.is_quarantined(&hash_hex) {
                return Err(OtaError::Quarantined(hash_hex));
            }
            if let Some(slot) = inner.disk.packs.get(pack_id) {
                let already_active = slot.active.as_ref().is_some_and(|s| s.hash == hash_hex);
                let already_trial = slot.trial.as_ref().is_some_and(|s| s.hash == hash_hex);
                if already_active || already_trial {
                    return Ok(StageOutcome::UpToDate);
                }
            }
        }

        storage
            .write_bundle(&hash_hex, &update.bytes)
            .map_err(|err| OtaError::Io(err.to_string()))?;

        if let (Some(cache), Some(compiler)) = (&self.bytecode_cache, &self.bytecode_compiler) {
            cache.precompile_candidate(&hash_hex, &candidate, compiler.as_ref(), cancel);
        }

        let mut inner = lock(&self.inner);
        let mut next = inner.disk.clone();
        let entry = next.packs.entry(pack_id.to_owned()).or_default();
        entry.trial = Some(TrialSlot {
            hash: hash_hex.clone(),
            version: update.version.clone(),
            attempts: 0,
            archive_blake3: Some(archive_blake3),
            archive_sha256,
        });
        entry.trial_generation = 0;
        storage
            .save_state(&next)
            .map_err(|err| OtaError::Io(err.to_string()))?;
        self.prune_all(storage, &next);
        inner.disk = next;

        Ok(StageOutcome::Staged {
            hash: hash_hex,
            version: update.version,
        })
    }

    fn resolve_bundle(&self, request: &BundleRequest<'_>) -> Result<Candidate, ProviderError> {
        let Some(storage) = self.storage.as_ref() else {
            let candidate = self.fallback.resolve(request)?;
            let fallback_hash = verify::content_hash(&candidate.manifest).to_string();
            let mut inner = lock(&self.inner);
            inner.installed = Some(request.installed.clone());
            inner.targeting = request.targeting.clone();
            inner.boot = BootState::Bundled {
                hash: Some(fallback_hash),
            };
            inner.boot_pack_trials.clear();
            inner.healthy = false;
            return Ok(candidate);
        };

        let _gate = lock(&self.stage_gate);
        let mut inner = lock(&self.inner);
        inner.installed = Some(request.installed.clone());
        inner.targeting = request.targeting.clone();
        inner.boot_pack_trials.clear();
        inner.healthy = false;

        // Reload disk state in case another instance or background job updated it before mount.
        let mut disk = storage.load_state();
        let mut disk_dirty = false;

        // 0. Check composite boot-generation crash rollback across per-pack trial slots.
        let mut failed_generations = Vec::new();
        let mut failed_pack_ids = Vec::new();
        for (pack_id, slot) in &disk.packs {
            if let Some(trial) = &slot.trial {
                if disk.is_quarantined(&trial.hash) {
                    failed_pack_ids.push(pack_id.clone());
                } else if trial.attempts >= self.config.max_trial_attempts {
                    if slot.trial_generation > 0 {
                        failed_generations.push(slot.trial_generation);
                    }
                    failed_pack_ids.push(pack_id.clone());
                }
            }
        }
        if !failed_generations.is_empty() || !failed_pack_ids.is_empty() {
            let mut to_rollback = Vec::new();
            for (pack_id, slot) in &disk.packs {
                if let Some(trial) = &slot.trial
                    && (failed_pack_ids.contains(pack_id)
                        || (slot.trial_generation > 0
                            && failed_generations.contains(&slot.trial_generation)))
                {
                    to_rollback.push((pack_id.clone(), trial.hash.clone()));
                }
            }
            for (pack_id, hash) in to_rollback {
                disk.quarantine(hash.clone(), self.config.max_quarantine);
                if let Some(slot) = disk.packs.get_mut(&pack_id) {
                    slot.trial = None;
                    slot.trial_generation = 0;
                }
                storage.remove_bundle(&hash);
                disk_dirty = true;
            }
            disk.packs
                .retain(|_, slot| slot.active.is_some() || slot.trial.is_some());
        }

        // 1. Resolve base candidate (staged full trial -> promoted active -> bundled fallback).
        let mut resolved_base: Option<(Candidate, BootState)> = None;

        if let Some(mut trial) = disk.trial.clone() {
            if disk.is_quarantined(&trial.hash) {
                disk.trial = None;
                storage.remove_bundle(&trial.hash);
                disk_dirty = true;
            } else if trial.attempts >= self.config.max_trial_attempts {
                disk.quarantine(trial.hash.clone(), self.config.max_quarantine);
                disk.trial = None;
                storage.remove_bundle(&trial.hash);
                disk_dirty = true;
            } else {
                match self.load_verified_slot(storage, &trial.hash, request.installed) {
                    Ok(candidate) => {
                        trial.attempts = trial.attempts.saturating_add(1);
                        disk.trial = Some(trial.clone());
                        disk_dirty = true;
                        resolved_base = Some((
                            candidate,
                            BootState::Trial {
                                hash: trial.hash,
                                version: trial.version,
                                archive_blake3: trial.archive_blake3,
                                archive_sha256: trial.archive_sha256,
                            },
                        ));
                    }
                    Err(SlotFailure::Corrupt) => {
                        disk.quarantine(trial.hash.clone(), self.config.max_quarantine);
                        disk.trial = None;
                        storage.remove_bundle(&trial.hash);
                        disk_dirty = true;
                    }
                    Err(SlotFailure::Incompatible) => {
                        disk.trial = None;
                        storage.remove_bundle(&trial.hash);
                        disk_dirty = true;
                    }
                }
            }
        }

        if resolved_base.is_none()
            && let Some(active) = disk.active.clone()
        {
            if disk.is_quarantined(&active.hash) {
                disk.active = None;
                storage.remove_bundle(&active.hash);
                disk_dirty = true;
            } else {
                match self.load_verified_slot(storage, &active.hash, request.installed) {
                    Ok(candidate) => {
                        resolved_base = Some((
                            candidate,
                            BootState::Active {
                                hash: active.hash,
                                version: active.version,
                            },
                        ));
                    }
                    Err(SlotFailure::Corrupt) => {
                        disk.quarantine(active.hash.clone(), self.config.max_quarantine);
                        disk.active = None;
                        storage.remove_bundle(&active.hash);
                        disk_dirty = true;
                    }
                    Err(SlotFailure::Incompatible) => {
                        disk.active = None;
                        storage.remove_bundle(&active.hash);
                        disk_dirty = true;
                    }
                }
            }
        }

        let (base_candidate, mut boot_state) = match resolved_base {
            Some(pair) => pair,
            None => {
                if disk_dirty {
                    let _ = storage.save_state(&disk);
                    storage.prune_unreferenced(&disk);
                    disk_dirty = false;
                }
                inner.disk = disk.clone();
                drop(inner);
                let fallback_candidate = self.fallback.resolve(request)?;
                let fallback_hash = verify::content_hash(&fallback_candidate.manifest).to_string();
                inner = lock(&self.inner);
                (
                    fallback_candidate,
                    BootState::Bundled {
                        hash: Some(fallback_hash),
                    },
                )
            }
        };

        // 2. Apply per-pack slot overlays (if any) with composite boot-generation accounting.
        let mut final_candidate = base_candidate;
        let mut boot_pack_trials: Vec<(String, TrialSlot)> = Vec::new();

        if !disk.packs.is_empty() {
            let has_pack_trials = disk.packs.values().any(|s| s.trial.is_some());
            let mut composed = final_candidate.clone();
            let mut overlay_failed_corrupt = false;
            let mut overlay_failed_incompat = false;
            let mut staged_trials: Vec<(String, TrialSlot)> = Vec::new();
            let mut used_active_pack = false;

            for (pack_id, slot) in &disk.packs {
                let target_hash = if let Some(trial) = &slot.trial {
                    staged_trials.push((pack_id.clone(), trial.clone()));
                    trial.hash.as_str()
                } else if let Some(active) = &slot.active {
                    used_active_pack = true;
                    active.hash.as_str()
                } else {
                    continue;
                };
                match self.load_verified_slot(storage, target_hash, request.installed) {
                    Ok(overlay_bundle) => {
                        match splice_pack_into_bundle(&composed, pack_id, &overlay_bundle) {
                            Some(next_candidate) => composed = next_candidate,
                            None => {
                                overlay_failed_corrupt = true;
                                break;
                            }
                        }
                    }
                    Err(SlotFailure::Corrupt) => {
                        overlay_failed_corrupt = true;
                        break;
                    }
                    Err(SlotFailure::Incompatible) => {
                        overlay_failed_incompat = true;
                        break;
                    }
                }
            }

            if !overlay_failed_corrupt && !overlay_failed_incompat {
                match verify::verify_candidate(
                    &composed,
                    self.config.max_bundle_bytes,
                    Some(request.installed),
                ) {
                    Ok(_) => {
                        if has_pack_trials {
                            let next_gen = disk.boot_generation.saturating_add(1);
                            disk.boot_generation = next_gen;
                            for (pack_id, trial) in &mut staged_trials {
                                trial.attempts = trial.attempts.saturating_add(1);
                                if let Some(slot) = disk.packs.get_mut(pack_id) {
                                    slot.trial = Some(trial.clone());
                                    slot.trial_generation = next_gen;
                                }
                            }
                            disk_dirty = true;
                            boot_pack_trials = std::mem::take(&mut staged_trials);
                            if matches!(boot_state, BootState::Bundled { .. })
                                && let Some((_, first)) = boot_pack_trials.first()
                            {
                                boot_state = BootState::Trial {
                                    hash: first.hash.clone(),
                                    version: first.version.clone(),
                                    archive_blake3: first.archive_blake3.clone(),
                                    archive_sha256: first.archive_sha256.clone(),
                                };
                            }
                        } else if used_active_pack
                            && matches!(boot_state, BootState::Bundled { .. })
                        {
                            let composed_hash =
                                verify::content_hash(&composed.manifest).to_string();
                            boot_state = BootState::Active {
                                hash: composed_hash,
                                version: "packs".to_owned(),
                            };
                        }
                        final_candidate = composed;
                    }
                    Err(VerifyError::Incompatible(_)) => {
                        overlay_failed_incompat = true;
                    }
                    Err(_) => {
                        overlay_failed_corrupt = true;
                    }
                }
            }

            if overlay_failed_corrupt || overlay_failed_incompat {
                // Roll back trialed pack set atomically; keep known-good base/active slots.
                for (pack_id, trial) in staged_trials {
                    if overlay_failed_corrupt {
                        disk.quarantine(trial.hash.clone(), self.config.max_quarantine);
                    }
                    if let Some(slot) = disk.packs.get_mut(&pack_id) {
                        slot.trial = None;
                        slot.trial_generation = 0;
                    }
                    storage.remove_bundle(&trial.hash);
                    disk_dirty = true;
                }
                disk.packs
                    .retain(|_, slot| slot.active.is_some() || slot.trial.is_some());
            }
        }

        if disk_dirty {
            if storage.save_state(&disk).is_err() && matches!(boot_state, BootState::Trial { .. }) {
                // Refuse to boot an untracked trial if state persistence failed; fall back cleanly.
                drop(inner);
                let fallback_candidate = self.fallback.resolve(request)?;
                let fallback_hash = verify::content_hash(&fallback_candidate.manifest).to_string();
                let mut inner = lock(&self.inner);
                inner.boot = BootState::Bundled {
                    hash: Some(fallback_hash),
                };
                inner.boot_pack_trials.clear();
                return Ok(fallback_candidate);
            }
            storage.prune_unreferenced(&disk);
        }

        inner.disk = disk;
        inner.boot = boot_state;
        inner.boot_pack_trials = boot_pack_trials;
        Ok(final_candidate)
    }

    fn load_verified_slot(
        &self,
        storage: &OtaStorage,
        expected_hash: &str,
        installed: &Installed,
    ) -> Result<Candidate, SlotFailure> {
        match read_verified_bundle(
            storage,
            expected_hash,
            self.config.max_bundle_bytes,
            installed,
        ) {
            Ok(Some(candidate)) => Ok(candidate),
            Err(VerifyError::Incompatible(_)) => Err(SlotFailure::Incompatible),
            Ok(None) | Err(_) => Err(SlotFailure::Corrupt),
        }
    }

    fn on_lifecycle(&self, event: LifecycleEvent) {
        match event {
            LifecycleEvent::MountHealthy { .. } => {
                let mut inner = lock(&self.inner);
                inner.healthy = true;
                let Some(storage) = self.storage.as_ref() else {
                    return;
                };
                let mut next = inner.disk.clone();
                let mut changed = false;
                let mut promoted_boot = None;

                if !inner.boot_pack_trials.is_empty() {
                    for (pack_id, trial) in inner.boot_pack_trials.clone() {
                        let slot = next.packs.entry(pack_id).or_default();
                        slot.active = Some(BundleSlot {
                            hash: trial.hash.clone(),
                            version: trial.version.clone(),
                            archive_blake3: trial.archive_blake3,
                            archive_sha256: trial.archive_sha256,
                        });
                        if slot.trial.as_ref().is_some_and(|t| t.hash == trial.hash) {
                            slot.trial = None;
                            slot.trial_generation = 0;
                        }
                        changed = true;
                    }
                }

                if let BootState::Trial {
                    hash,
                    version,
                    archive_blake3,
                    archive_sha256,
                } = inner.boot.clone()
                {
                    if next.trial.as_ref().is_some_and(|t| t.hash == hash) {
                        next.active = Some(BundleSlot {
                            hash: hash.clone(),
                            version: version.clone(),
                            archive_blake3,
                            archive_sha256,
                        });
                        next.trial = None;
                        changed = true;
                    }
                    promoted_boot = Some(BootState::Active { hash, version });
                }

                if changed && storage.save_state(&next).is_ok() {
                    self.prune_all(storage, &next);
                    inner.disk = next;
                    inner.boot_pack_trials.clear();
                    if let Some(boot) = promoted_boot {
                        inner.boot = boot;
                    }
                }
            }
            LifecycleEvent::MountFailed { .. } => {
                let mut inner = lock(&self.inner);
                if inner.healthy {
                    // Already reached MountHealthy on this boot; do not quarantine a known-good bundle.
                    return;
                }
                let Some(storage) = self.storage.as_ref() else {
                    return;
                };
                let mut next = inner.disk.clone();
                let mut changed = false;
                let mut to_remove = Vec::new();

                if !inner.boot_pack_trials.is_empty() {
                    for (pack_id, trial) in inner.boot_pack_trials.clone() {
                        next.quarantine(trial.hash.clone(), self.config.max_quarantine);
                        if let Some(slot) = next.packs.get_mut(&pack_id)
                            && slot.trial.as_ref().is_some_and(|t| t.hash == trial.hash)
                        {
                            slot.trial = None;
                            slot.trial_generation = 0;
                        }
                        to_remove.push(trial.hash);
                        changed = true;
                    }
                    next.packs
                        .retain(|_, slot| slot.active.is_some() || slot.trial.is_some());
                }

                match inner.boot.clone() {
                    BootState::Trial { hash, .. } => {
                        if next.trial.as_ref().is_some_and(|t| t.hash == hash) {
                            next.quarantine(hash.clone(), self.config.max_quarantine);
                            next.trial = None;
                            to_remove.push(hash);
                            changed = true;
                        }
                    }
                    BootState::Active { hash, .. } => {
                        if next.active.as_ref().is_some_and(|a| a.hash == hash) {
                            next.quarantine(hash.clone(), self.config.max_quarantine);
                            next.active = None;
                            to_remove.push(hash);
                            changed = true;
                        }
                    }
                    BootState::Bundled { .. } => {}
                }

                if changed && storage.save_state(&next).is_ok() {
                    for hash in to_remove {
                        storage.remove_bundle(&hash);
                        if let Some(cache) = &self.bytecode_cache {
                            cache.remove_pack(&hash);
                        }
                    }
                    self.prune_all(storage, &next);
                    inner.disk = next;
                    inner.boot_pack_trials.clear();
                }
            }
            _ => {}
        }
    }
}

fn platform_name(platform: Platform) -> &'static str {
    match platform {
        Platform::Android => "android",
        Platform::Ios => "ios",
    }
}

fn extract_pack_from_candidate(
    candidate: &Candidate,
    pack_id: &str,
) -> Option<perigee_types::pack::CandidatePack> {
    if let Ok(bundle_manifest) = BundleManifest::decode(&candidate.manifest)
        && let Some(member) = bundle_manifest.packs.iter().find(|m| m.id == pack_id)
        && let Some(pack) = candidate
            .packs
            .iter()
            .find(|p| verify::content_hash(&p.manifest) == member.hash)
    {
        return Some(pack.clone());
    }
    candidate
        .packs
        .iter()
        .find(|p| PackManifest::decode(&p.manifest).is_ok_and(|m| m.id == pack_id))
        .cloned()
}

fn splice_pack_into_bundle(
    base: &Candidate,
    pack_id: &str,
    overlay_bundle: &Candidate,
) -> Option<Candidate> {
    let overlay_pack = extract_pack_from_candidate(overlay_bundle, pack_id)?;
    let overlay_hash = verify::content_hash(&overlay_pack.manifest);
    let mut base_manifest = BundleManifest::decode(&base.manifest).ok()?;
    let mut next_packs = base.packs.clone();

    if let Some(member) = base_manifest.packs.iter_mut().find(|m| m.id == pack_id) {
        let old_hash = member.hash;
        member.hash = overlay_hash;
        next_packs.retain(|p| verify::content_hash(&p.manifest) != old_hash);
    } else {
        base_manifest.packs.push(BundleMember {
            id: pack_id.to_owned(),
            hash: overlay_hash,
        });
    }
    next_packs.retain(|p| verify::content_hash(&p.manifest) != overlay_hash);
    next_packs.push(overlay_pack);

    Some(Candidate {
        manifest: base_manifest.encode(),
        packs: next_packs,
    })
}

/// Reads the bundle stored under `hash` and checks it. `None` means there is no such file.
fn read_verified_bundle(
    storage: &OtaStorage,
    hash: &str,
    max_bytes: usize,
    installed: &Installed,
) -> Result<Option<Candidate>, VerifyError> {
    let bytes = match storage.read_bundle(hash, max_bytes) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(VerifyError::Corrupt(err.to_string())),
    };
    let (candidate, actual) = verify::decode_and_verify_bundle(&bytes, max_bytes, Some(installed))?;
    if actual.to_string() != hash {
        return Err(VerifyError::Corrupt("hash mismatch".to_owned()));
    }
    Ok(Some(candidate))
}

enum SlotFailure {
    Corrupt,
    Incompatible,
}

/// Cloneable Rust handle for inspecting, staging, and rolling back OTA bundles from native host
/// code or background jobs alongside Luau `@perigee/ota`.
#[derive(Clone)]
pub struct OtaController {
    shared: Arc<OtaShared>,
}

impl OtaController {
    /// Returns the current OTA status snapshot.
    pub fn status(&self) -> OtaStatus {
        self.shared.status()
    }

    /// Validates and persists the manifest URL used by `check_and_stage`.
    pub fn set_manifest_url(&self, url: impl Into<String>) -> Result<bool, OtaError> {
        self.shared.set_manifest_url(url.into())
    }

    /// Queries the configured [`OtaSource`], verifies integrity/compatibility/policy, and stages
    /// any new bundle atomically for trial on next launch.
    pub fn check_and_stage(
        &self,
        manifest_url_override: Option<&str>,
    ) -> Result<StageOutcome, OtaError> {
        self.shared.check_and_stage(manifest_url_override, None)
    }

    /// Verifies and stages a pre-fetched [`FetchedUpdate`] (useful when an app downloads bundles
    /// via its own background service or delta pipeline).
    pub fn stage_update(
        &self,
        update: FetchedUpdate,
        installed: Option<&Installed>,
    ) -> Result<StageOutcome, OtaError> {
        let manifest_url = self.shared.status().manifest_url.unwrap_or_default();
        let (context, _) = self.shared.build_context(manifest_url);
        self.shared
            .stage_update_with_context(update, installed, &context, None)
    }

    /// Verifies and stages raw `.bundle` bytes directly.
    pub fn stage_bytes(
        &self,
        version: impl Into<String>,
        bytes: Vec<u8>,
        installed: Option<&Installed>,
    ) -> Result<StageOutcome, OtaError> {
        self.stage_update(
            FetchedUpdate {
                version: version.into(),
                bytes,
                blake3: None,
                sha256: None,
                signature: None,
                metadata: serde_json::Value::Null,
            },
            installed,
        )
    }

    /// Clears active and staged OTA bundles so the next launch falls back to the bundled pack.
    pub fn rollback(&self) -> Result<bool, OtaError> {
        self.shared.rollback()
    }

    /// Returns the status of all per-pack OTA slots.
    pub fn pack_slots(&self) -> BTreeMap<String, PackSlotStatus> {
        self.shared.pack_slots()
    }

    /// Verifies and stages a pre-fetched [`FetchedUpdate`] into a per-pack slot (`pack_id`) for
    /// atomic composite trial on next launch.
    pub fn stage_pack(
        &self,
        pack_id: impl Into<String>,
        update: FetchedUpdate,
        installed: Option<&Installed>,
    ) -> Result<StageOutcome, OtaError> {
        let manifest_url = self.shared.status().manifest_url.unwrap_or_default();
        let (context, _) = self.shared.build_context(manifest_url);
        self.shared
            .stage_pack_with_context(&pack_id.into(), update, installed, &context, None)
    }

    /// Verifies and stages raw `.bundle` bytes containing `pack_id` into that per-pack slot.
    pub fn stage_pack_bytes(
        &self,
        pack_id: impl Into<String>,
        version: impl Into<String>,
        bytes: Vec<u8>,
        installed: Option<&Installed>,
    ) -> Result<StageOutcome, OtaError> {
        self.stage_pack(
            pack_id,
            FetchedUpdate {
                version: version.into(),
                bytes,
                blake3: None,
                sha256: None,
                signature: None,
                metadata: serde_json::Value::Null,
            },
            installed,
        )
    }

    /// Clears the active and staged OTA slots for one pack ID.
    pub fn rollback_pack(&self, pack_id: &str) -> Result<bool, OtaError> {
        self.shared.rollback_pack(pack_id)
    }

    /// Returns true if `hash` is currently quarantined.
    pub fn is_quarantined(&self, hash: &str) -> bool {
        self.shared.is_quarantined(hash)
    }

    /// Clears the quarantine list on disk.
    pub fn clear_quarantine(&self) -> Result<(), OtaError> {
        self.shared.clear_quarantine()
    }

    /// Loads integrity-verified local `.luauc` bytecode entries for `bundle_hash` matching
    /// `program`'s sources. Never returns unverified or stale entries.
    pub fn load_cached_bytecode(
        &self,
        bundle_hash: &str,
        program: &Program,
    ) -> BTreeMap<String, Arc<[u8]>> {
        self.shared.load_cached_bytecode(bundle_hash, program)
    }

    /// Attaches any verified local `.luauc` bytecode entries for `bundle_hash` to
    /// `program.compiled_bytecode` and returns the number of cache hits.
    pub fn hydrate_program_bytecode(&self, bundle_hash: &str, program: &mut Program) -> usize {
        let cached = self.shared.load_cached_bytecode(bundle_hash, program);
        let hits = cached.len();
        program.compiled_bytecode.extend(cached);
        hits
    }

    /// Returns disk usage statistics for the local `.luauc` bytecode cache.
    pub fn bytecode_cache_stats(&self) -> BytecodeCacheStats {
        self.shared.bytecode_cache_stats()
    }
}

/// Builder for [`OtaPlugin`].
pub struct OtaPluginBuilder {
    ota_dir: Option<PathBuf>,
    fallback: Arc<dyn BundleProvider>,
    source: Option<Arc<dyn OtaSource>>,
    policy: Arc<dyn OtaPolicy>,
    bytecode_compiler: Option<Arc<dyn BytecodeCompiler>>,
    config: OtaConfig,
}

impl OtaPluginBuilder {
    /// Replaces the full [`OtaConfig`].
    pub fn config(mut self, config: OtaConfig) -> Self {
        self.config = config;
        self
    }

    /// Sets the default manifest URL used before any runtime override is saved.
    pub fn default_manifest_url(mut self, url: impl Into<String>) -> Self {
        self.config.default_manifest_url = Some(url.into());
        self
    }

    /// Sets how many trial boots are allowed before automatic crash-before-healthy rollback.
    pub fn max_trial_attempts(mut self, attempts: u32) -> Self {
        self.config.max_trial_attempts = attempts.max(1);
        self
    }

    /// Plugs in a low-level [`OtaTransport`] using the standard JSON [`OtaManifest`] schema.
    pub fn transport(mut self, transport: impl OtaTransport + 'static) -> Self {
        self.source = Some(Arc::new(ManifestSource::new(transport)));
        self
    }

    /// Plugs in a custom [`OtaSource`] (custom manifest format, delta transfer, P2P, etc.).
    pub fn source(mut self, source: impl OtaSource + 'static) -> Self {
        self.source = Some(Arc::new(source));
        self
    }

    /// Plugs in a custom [`OtaPolicy`] for URL validation, manifest checks, and signature checks.
    pub fn policy(mut self, policy: impl OtaPolicy + 'static) -> Self {
        self.policy = Arc::new(policy);
        self
    }

    /// Opt-in local `.luauc` bytecode compiler used during background staging to precompile
    /// verified source packs into `<ota_dir>/bytecode_cache/`.
    pub fn bytecode_compiler(mut self, compiler: impl BytecodeCompiler + 'static) -> Self {
        self.bytecode_compiler = Some(Arc::new(compiler));
        self
    }

    /// Validates configuration and constructs the [`OtaPlugin`].
    pub fn build(mut self) -> Result<OtaPlugin, OtaError> {
        self.config.max_bundle_bytes = self.config.max_bundle_bytes.clamp(1, MAX_BUNDLE_BYTES);
        self.config.max_manifest_bytes = self.config.max_manifest_bytes.max(1);
        self.config.max_trial_attempts = self.config.max_trial_attempts.max(1);

        if let Some(url) = self.config.default_manifest_url.as_deref() {
            self.policy
                .validate_manifest_url(url)
                .map_err(OtaError::InvalidArgument)?;
        }

        let bytecode_cache = self
            .ota_dir
            .as_deref()
            .map(|dir| BytecodeCache::new(dir, self.config.max_bytecode_cache_bytes));
        let storage = self.ota_dir.map(OtaStorage::new);
        let disk = storage
            .as_ref()
            .map(OtaStorage::load_state)
            .unwrap_or_default();

        let shared = Arc::new(OtaShared {
            storage,
            bytecode_cache,
            bytecode_compiler: self.bytecode_compiler,
            fallback: self.fallback,
            source: self.source,
            policy: self.policy,
            config: self.config,
            stage_gate: Mutex::new(()),
            inner: Mutex::new(OtaInner {
                disk,
                boot: BootState::Bundled { hash: None },
                boot_pack_trials: Vec::new(),
                healthy: false,
                installed: None,
                targeting: BTreeMap::new(),
            }),
        });

        Ok(OtaPlugin { shared })
    }
}

/// First-party OTA plugin registering:
/// - `BundleProvider` (`@perigee/ota`)
/// - `Observer` (`@perigee/ota-observer`)
/// - `ModuleFactory` + strict Luau binding (`@perigee/ota`)
#[derive(Clone)]
pub struct OtaPlugin {
    shared: Arc<OtaShared>,
}

impl OtaPlugin {
    pub const PLUGIN_ID: &str = "@perigee/ota";
    pub const PROVIDER: &str = "@perigee/ota";
    pub const OBSERVER: &str = "@perigee/ota-observer";

    /// Starts building an [`OtaPlugin`] wrapping any fallback [`BundleProvider`] (such as
    /// `perigee_builtins::BundledAssets`).
    ///
    /// Pass `None` for `ota_dir` on ephemeral hosts without persistent storage; the plugin will
    /// safely fall back to `fallback`.
    pub fn builder(
        ota_dir: impl Into<Option<PathBuf>>,
        fallback: impl BundleProvider + 'static,
    ) -> OtaPluginBuilder {
        OtaPluginBuilder {
            ota_dir: ota_dir.into(),
            fallback: Arc::new(fallback),
            source: None,
            policy: Arc::new(DefaultOtaPolicy),
            bytecode_compiler: None,
            config: OtaConfig::default(),
        }
    }

    /// Convenience builder wrapping raw bundled bytes as the fallback provider.
    pub fn from_bundled(
        ota_dir: impl Into<Option<PathBuf>>,
        bundle: impl Into<Vec<u8>>,
    ) -> OtaPluginBuilder {
        Self::builder(ota_dir, BundledFallback(bundle.into()))
    }

    /// Returns a cloneable Rust controller sharing the plugin's state.
    pub fn controller(&self) -> OtaController {
        OtaController {
            shared: self.shared.clone(),
        }
    }

    /// Returns a provider over the same storage and fallback for engines without a UI, such as
    /// background jobs. It never changes OTA state. See [`ReadOnlyOtaProvider::new`].
    pub fn read_only_provider(&self, pinned_hash: Option<String>) -> ReadOnlyOtaProvider {
        ReadOnlyOtaProvider::from_parts(
            self.shared.storage.clone(),
            self.shared.fallback.clone(),
            pinned_hash,
            self.shared.config.max_bundle_bytes,
        )
    }
}

impl Plugin for OtaPlugin {
    fn id(&self) -> &str {
        Self::PLUGIN_ID
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar<'_>) -> Result<(), PluginError> {
        registrar.bundle_provider(Arc::new(OtaBundleProvider(self.shared.clone())));
        registrar.observer(Arc::new(OtaObserver(self.shared.clone())));
        registrar.module(Arc::new(OtaModuleFactory {
            spec: ota::spec(),
            shared: self.shared.clone(),
        }));
        registrar.script(ota::SCRIPT);
        Ok(())
    }
}

struct OtaBundleProvider(Arc<OtaShared>);

impl BundleProvider for OtaBundleProvider {
    fn id(&self) -> &str {
        OtaPlugin::PROVIDER
    }

    fn resolve(&self, request: &BundleRequest<'_>) -> Result<Candidate, ProviderError> {
        self.0.resolve_bundle(request)
    }
}

struct OtaObserver(Arc<OtaShared>);

impl Observer for OtaObserver {
    fn id(&self) -> &str {
        OtaPlugin::OBSERVER
    }

    fn on_lifecycle(&self, event: LifecycleEvent) {
        self.0.on_lifecycle(event);
    }
}

struct OtaModuleFactory {
    spec: ModuleSpec,
    shared: Arc<OtaShared>,
}

impl ModuleFactory for OtaModuleFactory {
    fn spec(&self) -> &ModuleSpec {
        &self.spec
    }

    fn open(&self, _scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(OtaAdapter(OtaModuleImpl {
            shared: self.shared.clone(),
        })))
    }
}

struct OtaModuleImpl {
    shared: Arc<OtaShared>,
}

impl OtaModule for OtaModuleImpl {
    fn status(
        &mut self,
        _cx: &mut Call<'_>,
        _args: ota::StatusArgs,
    ) -> Result<ota::StatusResult, ModuleFault> {
        let s = self.shared.status();
        Ok(ota::StatusResult {
            active_hash: s.active_hash,
            active_version: s.active_version,
            healthy: s.healthy,
            manifest_url: s.manifest_url,
            quarantined_count: s.quarantined_count as i64,
            running_hash: s.running_hash,
            source: match s.source {
                BootSource::Bundled => ota::StatusResultSource::Bundled,
                BootSource::Active => ota::StatusResultSource::Active,
                BootSource::Trial => ota::StatusResultSource::Trial,
            },
            staged_attempts: i64::from(s.staged_attempts),
            staged_hash: s.staged_hash,
            staged_version: s.staged_version,
        })
    }

    fn set_manifest_url(
        &mut self,
        _cx: &mut Call<'_>,
        args: ota::SetManifestUrlArgs,
    ) -> Result<ota::SetManifestUrlResult, ModuleFault> {
        self.shared
            .set_manifest_url(args.url)
            .map_err(ModuleFault::from)
    }

    fn check_and_stage(
        &mut self,
        _cx: &mut Call<'_>,
        args: ota::CheckAndStageArgs,
    ) -> Result<Pending<ota::CheckAndStageResult>, ModuleFault> {
        let shared = self.shared.clone();
        Ok(Pending::worker(move |cancel| {
            let outcome = shared
                .check_and_stage(args.manifest_url.as_deref(), Some(&cancel))
                .map_err(ModuleFault::from)?;
            Ok(match outcome {
                StageOutcome::UpToDate => ota::CheckAndStageResult {
                    outcome: ota::CheckAndStageResultOutcome::UpToDate,
                    hash: None,
                    version: None,
                },
                StageOutcome::Staged { hash, version } => ota::CheckAndStageResult {
                    outcome: ota::CheckAndStageResultOutcome::Staged,
                    hash: Some(hash),
                    version: Some(version),
                },
            })
        }))
    }

    fn rollback(
        &mut self,
        _cx: &mut Call<'_>,
        _args: ota::RollbackArgs,
    ) -> Result<ota::RollbackResult, ModuleFault> {
        self.shared.rollback().map_err(ModuleFault::from)
    }
}
