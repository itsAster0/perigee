//! Extensible update source, transport, manifest, and verification policy traits.
//!
//! Apps plug in their own transport (HTTP, P2P, delta transfer) and verification policy
//! (host allowlists, Ed25519 signatures, channel rules) while `perigee-plugin-ota` owns
//! integrity verification, compatibility checks, atomic staging, trial boots, and rollback.

use std::collections::BTreeMap;
use std::fmt;

use perigee_types::Version;
use perigee_types::pack::Hash;
use serde::{Deserialize, Serialize};

/// Engine- and platform-targeted bundle candidate inside an [`OtaManifest`].
///
/// Older and newer apps can share one manifest URL: each device filters `candidates` against its
/// [`OtaContext::targeting`] (`engine_api`, `sdk`, `std`, `platform`) and picks the highest
/// compatible track.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OtaManifestCandidate {
    #[serde(default)]
    pub version: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blake3: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    /// Optional target pack ID when updating one pack slot independently.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pack_id: Option<String>,
    /// Inclusive minimum engine API version (e.g. `"0.1"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_engine_api: Option<String>,
    /// Exclusive maximum engine API version (e.g. `"1.0"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_engine_api: Option<String>,
    /// Inclusive minimum SDK version (e.g. `"0.1"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_sdk: Option<String>,
    /// Exclusive maximum SDK version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_sdk: Option<String>,
    /// Inclusive minimum stdlib version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_std: Option<String>,
    /// Exclusive maximum stdlib version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_std: Option<String>,
    /// Optional platform filter (`"android"` or `"ios"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub metadata: serde_json::Value,
}

/// Generic JSON update manifest supported out of the box by [`ManifestSource`].
///
/// Supports both flat single-bundle manifests and engine-tiered multi-track manifests via
/// `candidates`. `blake3` and `sha256` are lowercase 64-character hex digests of the raw `.bundle`
/// archive bytes (matching `b3sum` / `sha256sum`). At least one digest is required unless
/// overridden by a custom [`OtaSource`]. Extra app-specific fields are preserved in `metadata` for
/// [`OtaPolicy`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OtaManifest {
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blake3: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default)]
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pack_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<OtaManifestCandidate>,
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub metadata: serde_json::Value,
}

impl OtaManifest {
    /// Selects the highest compatible candidate for `context` when `candidates` is non-empty, or
    /// returns `Some(self.clone())` for flat single-bundle manifests. Returns `Ok(None)` when a
    /// tiered manifest has no candidate compatible with this device's targeting.
    pub fn select_for_context(
        &self,
        context: &OtaContext,
    ) -> Result<Option<OtaManifest>, TransportError> {
        if self.candidates.is_empty() {
            return Ok(Some(self.clone()));
        }

        let device_api = context
            .targeting
            .get("engine_api")
            .and_then(|v| parse_version(v));
        let device_sdk = context.targeting.get("sdk").and_then(|v| parse_version(v));
        let device_std = context.targeting.get("std").and_then(|v| parse_version(v));
        let device_platform = context.targeting.get("platform").map(String::as_str);

        type CandidateRank = (Version, Version, Version, bool, usize);
        let mut best: Option<(CandidateRank, &OtaManifestCandidate)> = None;

        for (index, candidate) in self.candidates.iter().enumerate() {
            if let Some(required_platform) = candidate.platform.as_deref() {
                let Some(actual_platform) = device_platform else {
                    continue;
                };
                if !actual_platform.eq_ignore_ascii_case(required_platform) {
                    continue;
                }
            }
            if !version_in_bounds(
                device_api,
                candidate.min_engine_api.as_deref(),
                candidate.max_engine_api.as_deref(),
            )? {
                continue;
            }
            if !version_in_bounds(
                device_sdk,
                candidate.min_sdk.as_deref(),
                candidate.max_sdk.as_deref(),
            )? {
                continue;
            }
            if !version_in_bounds(
                device_std,
                candidate.min_std.as_deref(),
                candidate.max_std.as_deref(),
            )? {
                continue;
            }

            let rank = (
                candidate
                    .min_engine_api
                    .as_deref()
                    .and_then(parse_version)
                    .unwrap_or(Version::new(0, 0)),
                candidate
                    .min_sdk
                    .as_deref()
                    .and_then(parse_version)
                    .unwrap_or(Version::new(0, 0)),
                candidate
                    .min_std
                    .as_deref()
                    .and_then(parse_version)
                    .unwrap_or(Version::new(0, 0)),
                candidate.platform.is_some(),
                index,
            );
            if best.is_none_or(|(best_rank, _)| rank > best_rank) {
                best = Some((rank, candidate));
            }
        }

        let Some((_, chosen)) = best else {
            return Ok(None);
        };

        let version = if chosen.version.trim().is_empty() {
            self.version.clone()
        } else {
            chosen.version.clone()
        };
        let metadata = if chosen.metadata.is_null() {
            self.metadata.clone()
        } else {
            chosen.metadata.clone()
        };

        Ok(Some(OtaManifest {
            version,
            url: chosen.url.clone(),
            blake3: chosen.blake3.clone(),
            sha256: chosen.sha256.clone(),
            size: chosen.size,
            signature: chosen.signature.clone().or_else(|| self.signature.clone()),
            pack_id: chosen.pack_id.clone().or_else(|| self.pack_id.clone()),
            candidates: Vec::new(),
            metadata,
        }))
    }
}

fn parse_version(raw: &str) -> Option<Version> {
    let trimmed = raw.trim();
    let (major, minor) = trimmed.split_once('.')?;
    Some(Version::new(major.parse().ok()?, minor.parse().ok()?))
}

fn version_in_bounds(
    actual: Option<Version>,
    min: Option<&str>,
    max: Option<&str>,
) -> Result<bool, TransportError> {
    if let Some(min_raw) = min {
        let min_ver = parse_version(min_raw).ok_or_else(|| {
            TransportError::Rejected(format!("invalid min version `{min_raw}` in manifest"))
        })?;
        let Some(actual) = actual else {
            return Ok(false);
        };
        if actual < min_ver {
            return Ok(false);
        }
    }
    if let Some(max_raw) = max {
        let max_ver = parse_version(max_raw).ok_or_else(|| {
            TransportError::Rejected(format!("invalid max version `{max_raw}` in manifest"))
        })?;
        let Some(actual) = actual else {
            return Ok(false);
        };
        if actual >= max_ver {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Snapshot of current OTA state passed to [`OtaSource`], [`OtaTransport`], and [`OtaPolicy`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OtaContext {
    pub manifest_url: String,
    pub current_hash: Option<Hash>,
    pub current_version: Option<String>,
    pub active_archive_blake3: Option<String>,
    pub active_archive_sha256: Option<String>,
    pub staged_archive_blake3: Option<String>,
    pub staged_archive_sha256: Option<String>,
    pub targeting: BTreeMap<String, String>,
}

/// Error returned by an app-supplied [`OtaTransport`] or [`OtaSource`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransportError {
    /// Offline, timed out, or upstream temporarily unreachable.
    Unavailable(String),
    /// Remote payload exceeded the requested byte cap.
    TooLarge,
    /// Invalid URL, non-success status, malformed manifest, or policy refusal.
    Rejected(String),
}

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(why) => write!(f, "update source unavailable: {why}"),
            Self::TooLarge => f.write_str("remote payload exceeds byte limit"),
            Self::Rejected(why) => write!(f, "update source rejected request: {why}"),
        }
    }
}

impl std::error::Error for TransportError {}

/// A fetched bundle payload ready for Perigee's integrity, compatibility, policy, and atomic
/// staging pipeline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FetchedUpdate {
    pub version: String,
    pub bytes: Vec<u8>,
    pub blake3: Option<String>,
    pub sha256: Option<String>,
    pub signature: Option<String>,
    pub metadata: serde_json::Value,
}

/// Result of querying an [`OtaSource`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateCheck {
    UpToDate,
    Available(FetchedUpdate),
}

/// Low-level transport for apps using the standard JSON [`OtaManifest`] format.
///
/// Implementations own networking (HTTP client, TLS roots, timeouts, auth headers, host allowlist).
pub trait OtaTransport: Send + Sync {
    /// Fetch raw JSON manifest bytes, strictly capped at `max_bytes`.
    fn fetch_manifest(
        &self,
        context: &OtaContext,
        max_bytes: usize,
    ) -> Result<Vec<u8>, TransportError>;

    /// Fetch raw `.bundle` archive bytes for `manifest`, strictly capped at `max_bytes`.
    fn fetch_bundle(
        &self,
        manifest: &OtaManifest,
        context: &OtaContext,
        max_bytes: usize,
    ) -> Result<Vec<u8>, TransportError>;
}

/// Extensible update source for apps that want full control over manifest schemas, delta transfer,
/// mirrors, or peer-to-peer delivery.
///
/// Use [`ManifestSource`] to adapt an [`OtaTransport`] to this trait.
pub trait OtaSource: Send + Sync {
    fn check_and_fetch(
        &self,
        context: &OtaContext,
        policy: &dyn OtaPolicy,
        max_manifest_bytes: usize,
        max_bundle_bytes: usize,
    ) -> Result<UpdateCheck, TransportError>;
}

/// App-supplied policy and cryptographic verification hook.
///
/// Every hook runs BEFORE any bundle is written to disk or activated.
pub trait OtaPolicy: Send + Sync {
    /// Validate a manifest URL before storing or fetching from it.
    fn validate_manifest_url(&self, url: &str) -> Result<(), String> {
        default_validate_https_url(url)
    }

    /// Validate a parsed [`OtaManifest`] before downloading the bundle bytes.
    fn accept_manifest(&self, manifest: &OtaManifest, _context: &OtaContext) -> Result<(), String> {
        default_validate_https_url(&manifest.url)
    }

    /// Verify authenticity and app policy (for example Ed25519 signature over `bundle_hash` or
    /// `update.bytes`, version monotonicity, or key pinning) after Perigee verifies size, digests,
    /// and pack compatibility.
    fn verify_bundle(
        &self,
        _update: &FetchedUpdate,
        _bundle_hash: Hash,
        _context: &OtaContext,
    ) -> Result<(), String> {
        Ok(())
    }
}

/// Default policy requiring HTTPS URLs without control characters and accepting verified packs.
#[derive(Clone, Copy, Debug, Default)]
pub struct DefaultOtaPolicy;

impl OtaPolicy for DefaultOtaPolicy {}

pub fn default_validate_https_url(url: &str) -> Result<(), String> {
    if url.is_empty() || url.len() > 2048 || url.chars().any(char::is_control) {
        return Err("invalid URL".to_owned());
    }
    if !url.starts_with("https://") {
        return Err("URL must use https://".to_owned());
    }
    Ok(())
}

/// Standard [`OtaSource`] backed by an [`OtaTransport`] and the JSON [`OtaManifest`] schema.
pub struct ManifestSource<T> {
    transport: T,
}

impl<T: OtaTransport> ManifestSource<T> {
    pub fn new(transport: T) -> Self {
        Self { transport }
    }
}

impl<T: OtaTransport> OtaSource for ManifestSource<T> {
    fn check_and_fetch(
        &self,
        context: &OtaContext,
        policy: &dyn OtaPolicy,
        max_manifest_bytes: usize,
        max_bundle_bytes: usize,
    ) -> Result<UpdateCheck, TransportError> {
        let raw_manifest = self.transport.fetch_manifest(context, max_manifest_bytes)?;
        if raw_manifest.len() > max_manifest_bytes {
            return Err(TransportError::TooLarge);
        }
        let raw_manifest: OtaManifest = serde_json::from_slice(&raw_manifest)
            .map_err(|err| TransportError::Rejected(format!("invalid manifest JSON: {err}")))?;
        let Some(manifest) = raw_manifest.select_for_context(context)? else {
            return Ok(UpdateCheck::UpToDate);
        };

        if manifest.version.trim().is_empty() || manifest.version.len() > 128 {
            return Err(TransportError::Rejected(
                "manifest version must be a nonempty string <= 128 bytes".to_owned(),
            ));
        }
        if manifest.blake3.is_none() && manifest.sha256.is_none() {
            return Err(TransportError::Rejected(
                "manifest must specify at least one of blake3 or sha256".to_owned(),
            ));
        }
        if manifest.size == 0 || manifest.size > max_bundle_bytes as u64 {
            return Err(TransportError::TooLarge);
        }

        policy
            .accept_manifest(&manifest, context)
            .map_err(TransportError::Rejected)?;

        // Skip downloading when the manifest archive digest already matches our active or staged bundle.
        if matches_existing_archive(&manifest, context) {
            return Ok(UpdateCheck::UpToDate);
        }

        let limit = (manifest.size as usize).min(max_bundle_bytes);
        let bytes = self.transport.fetch_bundle(&manifest, context, limit)?;
        if bytes.len() as u64 != manifest.size {
            return Err(TransportError::Rejected(format!(
                "downloaded bundle size {} does not match manifest size {}",
                bytes.len(),
                manifest.size
            )));
        }

        Ok(UpdateCheck::Available(FetchedUpdate {
            version: manifest.version,
            bytes,
            blake3: manifest.blake3,
            sha256: manifest.sha256,
            signature: manifest.signature,
            metadata: manifest.metadata,
        }))
    }
}

fn matches_existing_archive(manifest: &OtaManifest, context: &OtaContext) -> bool {
    if let Some(expected) = manifest.blake3.as_deref() {
        let lower = expected.to_ascii_lowercase();
        if context.active_archive_blake3.as_deref() == Some(lower.as_str())
            || context.staged_archive_blake3.as_deref() == Some(lower.as_str())
        {
            return true;
        }
    }
    if let Some(expected) = manifest.sha256.as_deref() {
        let lower = expected.to_ascii_lowercase();
        if context.active_archive_sha256.as_deref() == Some(lower.as_str())
            || context.staged_archive_sha256.as_deref() == Some(lower.as_str())
        {
            return true;
        }
    }
    false
}
