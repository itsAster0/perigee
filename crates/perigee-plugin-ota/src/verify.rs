//! Pre-staging integrity and compatibility verification for OTA bundle candidates.
//!
//! Uses only `perigee-types` and `blake3` (never private engine hooks). When the engine later
//! mounts the staged candidate, `perigee-pack::verify` independently re-verifies every invariant.

use std::collections::{BTreeMap, BTreeSet};

use perigee_types::pack::{
    BundleManifest, Candidate, CandidatePack, Hash, Installed, MAX_BUNDLE_BYTES, MAX_FILES,
    MAX_GRANT_NAME_BYTES, MAX_GRANTS, MAX_MODULE_BYTES, MAX_PACK_BYTES, MAX_PACKS, PackKind,
    PackManifest, is_valid_grant_name,
};

use crate::sha256;

const MODULE_EXT: &str = ".luau";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VerifyError {
    TooLarge(String),
    DigestMismatch { algorithm: &'static str },
    Malformed(String),
    Corrupt(String),
    Incompatible(String),
}

impl std::fmt::Display for VerifyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLarge(what) => write!(f, "{what} exceeds size limit"),
            Self::DigestMismatch { algorithm } => write!(f, "{algorithm} digest mismatch"),
            Self::Malformed(why) => write!(f, "malformed bundle: {why}"),
            Self::Corrupt(why) => write!(f, "corrupt bundle: {why}"),
            Self::Incompatible(why) => write!(f, "incompatible bundle: {why}"),
        }
    }
}

impl std::error::Error for VerifyError {}

pub fn content_hash(bytes: &[u8]) -> Hash {
    Hash(*blake3::hash(bytes).as_bytes())
}

pub fn blake3_hex(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    sha256::hex_digest(bytes)
}

pub fn is_valid_hex64(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Constant-time comparison of two ASCII hex digests (case-insensitive).
fn eq_hex_ct(actual_lower: &str, expected: &str) -> bool {
    let a = actual_lower.as_bytes();
    let b = expected.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0_u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y.to_ascii_lowercase();
    }
    diff == 0
}

pub fn verify_archive_digests(
    bytes: &[u8],
    expected_blake3: Option<&str>,
    expected_sha256: Option<&str>,
) -> Result<(String, Option<String>), VerifyError> {
    let actual_blake3 = blake3_hex(bytes);
    if let Some(expected) = expected_blake3
        && (!is_valid_hex64(expected) || !eq_hex_ct(&actual_blake3, expected))
    {
        return Err(VerifyError::DigestMismatch {
            algorithm: "blake3",
        });
    }
    let actual_sha256 = if let Some(expected) = expected_sha256 {
        let computed = sha256_hex(bytes);
        if !is_valid_hex64(expected) || !eq_hex_ct(&computed, expected) {
            return Err(VerifyError::DigestMismatch {
                algorithm: "sha256",
            });
        }
        Some(computed)
    } else {
        None
    };
    Ok((actual_blake3, actual_sha256))
}

/// Decodes and verifies a raw `.bundle` payload, returning its canonical `Hash` (the BLAKE3 hash
/// of its canonical `BundleManifest`, matching `perigee_pack::BundleSnapshot::hash()`).
pub fn decode_and_verify_bundle(
    bytes: &[u8],
    max_bundle_bytes: usize,
    installed: Option<&Installed>,
) -> Result<(Candidate, Hash), VerifyError> {
    let cap = max_bundle_bytes.min(MAX_BUNDLE_BYTES);
    if bytes.is_empty() {
        return Err(VerifyError::Malformed("bundle is empty".to_owned()));
    }
    if bytes.len() > cap {
        return Err(VerifyError::TooLarge("bundle archive".to_owned()));
    }
    let candidate = Candidate::decode(bytes)
        .map_err(|err| VerifyError::Malformed(format!("candidate decode: {err}")))?;
    let hash = verify_candidate(&candidate, cap, installed)?;
    Ok((candidate, hash))
}

/// Verifies every pack limit, hash, path, source-only rule, grant syntax, and (when provided)
/// compatibility against `installed`.
pub fn verify_candidate(
    candidate: &Candidate,
    max_bundle_bytes: usize,
    installed: Option<&Installed>,
) -> Result<Hash, VerifyError> {
    let cap = max_bundle_bytes.min(MAX_BUNDLE_BYTES);
    check_limits(candidate, cap)?;

    let bundle_hash = content_hash(&candidate.manifest);
    let manifest = BundleManifest::decode(&candidate.manifest)
        .map_err(|err| VerifyError::Malformed(format!("bundle manifest: {err}")))?;

    let mut offered: BTreeMap<Hash, &CandidatePack> = BTreeMap::new();
    for pack in &candidate.packs {
        let h = content_hash(&pack.manifest);
        if offered.insert(h, pack).is_some() {
            return Err(VerifyError::Malformed(format!("duplicate pack {h}")));
        }
    }

    let mut verified_packs = BTreeMap::new();
    for member in &manifest.packs {
        if verified_packs.contains_key(&member.id) {
            return Err(VerifyError::Malformed(format!(
                "duplicate pack id {}",
                member.id
            )));
        }
        let Some(pack) = offered.remove(&member.hash) else {
            return Err(VerifyError::Corrupt(format!("missing pack {}", member.id)));
        };
        let pack_manifest = verify_pack(&member.id, pack)?;
        verified_packs.insert(member.id.clone(), pack_manifest);
    }
    if let Some(unlisted) = offered.into_keys().next() {
        return Err(VerifyError::Corrupt(format!("unlisted pack {unlisted}")));
    }

    match verified_packs.get(&manifest.entry) {
        None => {
            return Err(VerifyError::Corrupt(format!(
                "missing entry pack {}",
                manifest.entry
            )));
        }
        Some(pack) if pack.kind == PackKind::Data => {
            return Err(VerifyError::Malformed(format!(
                "entry pack {} cannot be a data pack",
                manifest.entry
            )));
        }
        Some(_) => {}
    }

    if let Some(installed) = installed {
        for pack_manifest in verified_packs.values() {
            check_installed(pack_manifest, installed)?;
        }
    }

    Ok(bundle_hash)
}

fn check_limits(candidate: &Candidate, cap: usize) -> Result<(), VerifyError> {
    if candidate.packs.len() > MAX_PACKS {
        return Err(VerifyError::TooLarge("pack count".to_owned()));
    }
    let mut total = candidate.manifest.len();
    if total > cap {
        return Err(VerifyError::TooLarge("bundle".to_owned()));
    }
    for pack in &candidate.packs {
        if pack.files.len() > MAX_FILES {
            return Err(VerifyError::TooLarge("pack file count".to_owned()));
        }
        let mut pack_bytes = 0_usize;
        for (_, bytes) in &pack.files {
            pack_bytes = pack_bytes.saturating_add(bytes.len());
            if pack_bytes > MAX_PACK_BYTES {
                return Err(VerifyError::TooLarge("pack".to_owned()));
            }
        }
        total = total
            .saturating_add(pack_bytes)
            .saturating_add(pack.manifest.len());
        if total > cap {
            return Err(VerifyError::TooLarge("bundle".to_owned()));
        }
    }
    Ok(())
}

fn is_plain_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 256
        && !path.contains(['\\', '\0', ':'])
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

fn is_source(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes).is_ok_and(|text| {
        !text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    })
}

fn verify_pack(id: &str, pack: &CandidatePack) -> Result<PackManifest, VerifyError> {
    let manifest = PackManifest::decode(&pack.manifest)
        .map_err(|err| VerifyError::Malformed(format!("pack {id} manifest: {err}")))?;
    if manifest.id != id {
        return Err(VerifyError::Corrupt(format!("pack id mismatch for {id}")));
    }
    if manifest.grants.len() > MAX_GRANTS {
        return Err(VerifyError::TooLarge(format!("{id}: grants")));
    }
    let mut seen_grants = BTreeSet::new();
    for grant in &manifest.grants {
        if grant.is_empty() || grant.len() > MAX_GRANT_NAME_BYTES || !is_valid_grant_name(grant) {
            return Err(VerifyError::Malformed(format!(
                "{id}: invalid grant {grant}"
            )));
        }
        if !seen_grants.insert(grant.as_str()) {
            return Err(VerifyError::Malformed(format!(
                "{id}: duplicate grant {grant}"
            )));
        }
    }

    let mut given: BTreeMap<&str, &[u8]> = BTreeMap::new();
    for (path, bytes) in &pack.files {
        if given.insert(path.as_str(), bytes.as_slice()).is_some() {
            return Err(VerifyError::Malformed(format!(
                "{id}: duplicate path {path}"
            )));
        }
    }

    let mut verified_paths = BTreeSet::new();
    for entry in &manifest.files {
        if !is_plain_path(&entry.path) {
            return Err(VerifyError::Malformed(format!(
                "{id}: invalid path {}",
                entry.path
            )));
        }
        if !verified_paths.insert(entry.path.as_str()) {
            return Err(VerifyError::Malformed(format!(
                "{id}: duplicate manifest path {}",
                entry.path
            )));
        }
        let Some(bytes) = given.remove(entry.path.as_str()) else {
            return Err(VerifyError::Corrupt(format!(
                "{id}: missing file {}",
                entry.path
            )));
        };
        if bytes.len() != entry.size as usize || content_hash(bytes) != entry.hash {
            return Err(VerifyError::Corrupt(format!(
                "{id}: hash mismatch for {}",
                entry.path
            )));
        }
        if entry.path.ends_with(MODULE_EXT) {
            if bytes.len() > MAX_MODULE_BYTES {
                return Err(VerifyError::TooLarge(format!("{id}: {}", entry.path)));
            }
            if manifest.kind == PackKind::Data || !is_source(bytes) {
                return Err(VerifyError::Malformed(format!(
                    "{id}: {} is not Luau source",
                    entry.path
                )));
            }
        }
    }
    if let Some((extra, _)) = given.pop_first() {
        return Err(VerifyError::Corrupt(format!("{id}: unlisted file {extra}")));
    }

    match (&manifest.entry, manifest.kind) {
        (None, PackKind::Data) => {}
        (Some(_), PackKind::Data) => {
            return Err(VerifyError::Malformed(format!(
                "{id}: data pack cannot declare entry"
            )));
        }
        (None, PackKind::Code) => {
            return Err(VerifyError::Malformed(format!(
                "{id}: code pack requires entry"
            )));
        }
        (Some(entry), PackKind::Code)
            if !entry.ends_with(MODULE_EXT) || !verified_paths.contains(entry.as_str()) =>
        {
            return Err(VerifyError::Malformed(format!(
                "{id}: entry {entry} is missing or not a .luau file"
            )));
        }
        (Some(_), PackKind::Code) => {}
    }

    Ok(manifest)
}

fn check_installed(manifest: &PackManifest, installed: &Installed) -> Result<(), VerifyError> {
    let base = [
        ("engine API", manifest.api, Some(installed.api)),
        ("SDK", manifest.sdk, Some(installed.sdk)),
        ("standard library", manifest.std, Some(installed.std)),
    ];
    let components = manifest.components.iter().map(|(name, range)| {
        (
            name.as_str(),
            *range,
            installed.components.get(name).copied(),
        )
    });
    let modules = manifest
        .modules
        .iter()
        .map(|(name, range)| (name.as_str(), *range, installed.modules.get(name).copied()));

    for (needs, range, found) in base.into_iter().chain(components).chain(modules) {
        if !found.is_some_and(|version| range.contains(version)) {
            return Err(VerifyError::Incompatible(format!(
                "{} needs {needs} {range} (installed: {:?})",
                manifest.id, found
            )));
        }
    }
    Ok(())
}
