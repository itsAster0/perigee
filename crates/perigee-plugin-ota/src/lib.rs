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

mod sha256;
mod source;
mod storage;
mod verify;

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use perigee_sdk::{
    BundleProvider, BundleRequest, Call, CancelFlag, ContextScope, LifecycleEvent, Module,
    ModuleFactory, Observer, Plugin, PluginError, ProviderError, Registrar, SDK_VERSION,
};
use perigee_types::pack::{Candidate, Hash, Installed, MAX_BUNDLE_BYTES};
use perigee_types::{ModuleFault, ModuleSpec, VersionRange};

use crate::modules::{OtaAdapter, OtaModule, Pending, ota};
use crate::storage::{BundleSlot, OtaDiskState, OtaStorage, TrialSlot};

pub use crate::source::{
    DefaultOtaPolicy, FetchedUpdate, ManifestSource, OtaContext, OtaManifest, OtaPolicy, OtaSource,
    OtaTransport, TransportError, UpdateCheck, default_validate_https_url,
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
    healthy: bool,
    installed: Option<Installed>,
    targeting: BTreeMap<String, String>,
}

struct OtaShared {
    storage: Option<OtaStorage>,
    fallback: Arc<dyn BundleProvider>,
    source: Option<Arc<dyn OtaSource>>,
    policy: Arc<dyn OtaPolicy>,
    config: OtaConfig,
    /// Serializes staging writes so concurrent checks cannot race on `state.json`.
    stage_gate: Mutex<()>,
    inner: Mutex<OtaInner>,
}

impl OtaShared {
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
        }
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
        let had_ota = inner.disk.active.is_some() || inner.disk.trial.is_some();
        if !had_ota {
            return Ok(false);
        }
        let mut next = inner.disk.clone();
        next.active = None;
        next.trial = None;
        storage
            .save_state(&next)
            .map_err(|err| OtaError::Io(err.to_string()))?;
        storage.prune_unreferenced(&next);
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
            targeting: inner.targeting.clone(),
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

        let (_, bundle_hash) = verify::decode_and_verify_bundle(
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
        storage.prune_unreferenced(&next);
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
            inner.healthy = false;
            return Ok(candidate);
        };

        let _gate = lock(&self.stage_gate);
        let mut inner = lock(&self.inner);
        inner.installed = Some(request.installed.clone());
        inner.targeting = request.targeting.clone();
        inner.healthy = false;

        // Reload disk state in case another instance or background job updated it before mount.
        let mut disk = storage.load_state();
        let mut disk_dirty = false;

        // 1. Check staged trial bundle first.
        if let Some(mut trial) = disk.trial.clone() {
            if disk.is_quarantined(&trial.hash) {
                disk.trial = None;
                storage.remove_bundle(&trial.hash);
                disk_dirty = true;
            } else if trial.attempts >= self.config.max_trial_attempts {
                // Previous boot tried this bundle and crashed/exited before MountHealthy:
                // automatically quarantine and roll back to last-known-good or fallback.
                disk.quarantine(trial.hash.clone(), self.config.max_quarantine);
                disk.trial = None;
                storage.remove_bundle(&trial.hash);
                disk_dirty = true;
            } else {
                match self.load_verified_slot(storage, &trial.hash, request.installed) {
                    Ok(candidate) => {
                        // Persist incremented attempt counter BEFORE returning the candidate so a
                        // crash during startup is detected on the next boot.
                        trial.attempts = trial.attempts.saturating_add(1);
                        disk.trial = Some(trial.clone());
                        if storage.save_state(&disk).is_ok() {
                            inner.disk = disk;
                            inner.boot = BootState::Trial {
                                hash: trial.hash,
                                version: trial.version,
                                archive_blake3: trial.archive_blake3,
                                archive_sha256: trial.archive_sha256,
                            };
                            return Ok(candidate);
                        }
                        // If state persistence failed, refuse to boot an untracked trial and fall back.
                    }
                    Err(SlotFailure::Corrupt) => {
                        disk.quarantine(trial.hash.clone(), self.config.max_quarantine);
                        disk.trial = None;
                        storage.remove_bundle(&trial.hash);
                        disk_dirty = true;
                    }
                    Err(SlotFailure::Incompatible) => {
                        // Do not quarantine on binary upgrade incompatibility; clear and fall back.
                        disk.trial = None;
                        storage.remove_bundle(&trial.hash);
                        disk_dirty = true;
                    }
                }
            }
        }

        // 2. Try promoted last-known-good active OTA bundle.
        if let Some(active) = disk.active.clone() {
            if disk.is_quarantined(&active.hash) {
                disk.active = None;
                storage.remove_bundle(&active.hash);
                disk_dirty = true;
            } else {
                match self.load_verified_slot(storage, &active.hash, request.installed) {
                    Ok(candidate) => {
                        if disk_dirty {
                            let _ = storage.save_state(&disk);
                            storage.prune_unreferenced(&disk);
                        }
                        inner.disk = disk;
                        inner.boot = BootState::Active {
                            hash: active.hash,
                            version: active.version,
                        };
                        return Ok(candidate);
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

        if disk_dirty {
            let _ = storage.save_state(&disk);
            storage.prune_unreferenced(&disk);
        }
        inner.disk = disk;
        drop(inner);

        // 3. Fall back to the wrapped BundleProvider (e.g. BundledAssets).
        let candidate = self.fallback.resolve(request)?;
        let fallback_hash = verify::content_hash(&candidate.manifest).to_string();
        let mut inner = lock(&self.inner);
        inner.boot = BootState::Bundled {
            hash: Some(fallback_hash),
        };
        Ok(candidate)
    }

    fn load_verified_slot(
        &self,
        storage: &OtaStorage,
        expected_hash: &str,
        installed: &Installed,
    ) -> Result<Candidate, SlotFailure> {
        let bytes = storage
            .read_bundle(expected_hash, self.config.max_bundle_bytes)
            .map_err(|_| SlotFailure::Corrupt)?;
        let (candidate, actual_hash) =
            verify::decode_and_verify_bundle(&bytes, self.config.max_bundle_bytes, Some(installed))
                .map_err(|err| match err {
                    VerifyError::Incompatible(_) => SlotFailure::Incompatible,
                    _ => SlotFailure::Corrupt,
                })?;
        if actual_hash.to_string() != expected_hash {
            return Err(SlotFailure::Corrupt);
        }
        Ok(candidate)
    }

    fn on_lifecycle(&self, event: LifecycleEvent) {
        match event {
            LifecycleEvent::MountHealthy { .. } => {
                let mut inner = lock(&self.inner);
                inner.healthy = true;
                if let BootState::Trial {
                    hash,
                    version,
                    archive_blake3,
                    archive_sha256,
                } = inner.boot.clone()
                    && let Some(storage) = self.storage.as_ref()
                {
                    let mut next = inner.disk.clone();
                    next.active = Some(BundleSlot {
                        hash: hash.clone(),
                        version: version.clone(),
                        archive_blake3,
                        archive_sha256,
                    });
                    if next.trial.as_ref().is_some_and(|t| t.hash == hash) {
                        next.trial = None;
                    }
                    if storage.save_state(&next).is_ok() {
                        storage.prune_unreferenced(&next);
                        inner.disk = next;
                        inner.boot = BootState::Active { hash, version };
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
                match inner.boot.clone() {
                    BootState::Trial { hash, .. } => {
                        let mut next = inner.disk.clone();
                        next.quarantine(hash.clone(), self.config.max_quarantine);
                        if next.trial.as_ref().is_some_and(|t| t.hash == hash) {
                            next.trial = None;
                        }
                        if storage.save_state(&next).is_ok() {
                            storage.remove_bundle(&hash);
                            storage.prune_unreferenced(&next);
                            inner.disk = next;
                        }
                    }
                    BootState::Active { hash, .. } => {
                        let mut next = inner.disk.clone();
                        next.quarantine(hash.clone(), self.config.max_quarantine);
                        if next.active.as_ref().is_some_and(|a| a.hash == hash) {
                            next.active = None;
                        }
                        if storage.save_state(&next).is_ok() {
                            storage.remove_bundle(&hash);
                            storage.prune_unreferenced(&next);
                            inner.disk = next;
                        }
                    }
                    BootState::Bundled { .. } => {}
                }
            }
            _ => {}
        }
    }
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

    /// Returns true if `hash` is currently quarantined.
    pub fn is_quarantined(&self, hash: &str) -> bool {
        self.shared.is_quarantined(hash)
    }

    /// Clears the quarantine list on disk.
    pub fn clear_quarantine(&self) -> Result<(), OtaError> {
        self.shared.clear_quarantine()
    }
}

/// Builder for [`OtaPlugin`].
pub struct OtaPluginBuilder {
    ota_dir: Option<PathBuf>,
    fallback: Arc<dyn BundleProvider>,
    source: Option<Arc<dyn OtaSource>>,
    policy: Arc<dyn OtaPolicy>,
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

        let storage = self.ota_dir.map(OtaStorage::new);
        let disk = storage
            .as_ref()
            .map(OtaStorage::load_state)
            .unwrap_or_default();

        let shared = Arc::new(OtaShared {
            storage,
            fallback: self.fallback,
            source: self.source,
            policy: self.policy,
            config: self.config,
            stage_gate: Mutex::new(()),
            inner: Mutex::new(OtaInner {
                disk,
                boot: BootState::Bundled { hash: None },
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
