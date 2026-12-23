//! Content hashes, bounded reads and verified bundle snapshots.
//!
//! A [`BundleSnapshot`] can only come from [`verify`]. Holding one means that every byte matched
//! its manifest and that this app can run it.

#![forbid(unsafe_code)]

mod build;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use perigee_types::pack::{
    BundleManifest, Candidate, CandidatePack, Hash, Installed, MAX_BUNDLE_BYTES, MAX_FILES,
    MAX_GRANT_NAME_BYTES, MAX_GRANTS, MAX_MODULE_BYTES, MAX_PACK_BYTES, MAX_PACKS, PackKind,
    PackManifest, PackPolicy, Program, is_valid_grant_name,
};
use perigee_types::wire::WireError;
use perigee_types::{Version, VersionRange};

pub use build::{PackSource, bundle};

const MODULE: &str = ".luau";

/// What the engine mounts. Immutable, complete and on the device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BundleSnapshot {
    hash: Hash,
    entry: String,
    packs: BTreeMap<String, Pack>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Pack {
    manifest: PackManifest,
    files: BTreeMap<String, Arc<[u8]>>,
}

/// Each names the pack and what was wrong in it, never file contents.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PackError {
    Malformed {
        what: String,
        error: WireError,
    },
    TooLarge {
        what: String,
    },
    DuplicatePack(String),
    MissingPack(String),
    UnlistedPack(Hash),
    DuplicatePath {
        pack: String,
        path: String,
    },
    BadPath {
        pack: String,
        path: String,
    },
    MissingFile {
        pack: String,
        path: String,
    },
    UnlistedFile {
        pack: String,
        path: String,
    },
    /// The bytes aren't the ones the manifest describes.
    Corrupt {
        pack: String,
        path: String,
    },
    /// Compiled code, or something else that isn't text.
    NotSource {
        pack: String,
        path: String,
    },
    BadEntry {
        pack: String,
        why: &'static str,
    },
    DuplicateGrant {
        pack: String,
        grant: String,
    },
    BadGrant {
        pack: String,
        why: &'static str,
    },
    Incompatible {
        pack: String,
        /// `engine API`, `SDK`, `standard library`, or a component or module name.
        needs: String,
        range: VersionRange,
        found: Option<Version>,
    },
    /// The same bytes failed before. Nothing has changed, so nothing was tried.
    AlreadyRejected,
}

impl fmt::Display for PackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed { what, error } => write!(f, "{what}: {error}"),
            Self::TooLarge { what } => write!(f, "{what} is over its limit"),
            Self::DuplicatePack(id) => write!(f, "pack {id} is listed twice"),
            Self::MissingPack(id) => write!(f, "pack {id} is missing"),
            Self::UnlistedPack(hash) => write!(f, "pack {hash} isn't in the bundle's manifest"),
            Self::DuplicatePath { pack, path } => write!(f, "{pack}: {path} is listed twice"),
            Self::BadPath { pack, path } => write!(f, "{pack}: {path:?} isn't a plain path"),
            Self::MissingFile { pack, path } => write!(f, "{pack}: {path} is missing"),
            Self::UnlistedFile { pack, path } => {
                write!(f, "{pack}: {path} isn't in the manifest")
            }
            Self::Corrupt { pack, path } => {
                write!(f, "{pack}: {path} doesn't match the manifest")
            }
            Self::NotSource { pack, path } => write!(f, "{pack}: {path} isn't Luau source"),
            Self::BadEntry { pack, why } => write!(f, "{pack}: {why}"),
            Self::DuplicateGrant { pack, grant } => {
                write!(f, "{pack}: grant {grant} is listed twice")
            }
            Self::BadGrant { pack, why } => write!(f, "{pack}: {why}"),
            Self::Incompatible {
                pack,
                needs,
                range,
                found: Some(found),
            } => write!(f, "{pack} needs {needs} {range}, but this app has {found}"),
            Self::Incompatible {
                pack, needs, range, ..
            } => write!(
                f,
                "{pack} needs {needs} {range}, which this app doesn't have"
            ),
            Self::AlreadyRejected => f.write_str("this exact bundle was rejected before"),
        }
    }
}

impl std::error::Error for PackError {}

pub fn hash(bytes: &[u8]) -> Hash {
    Hash(*blake3::hash(bytes).as_bytes())
}

/// Checks everything, and only then builds the snapshot.
pub fn verify(candidate: Candidate, installed: &Installed) -> Result<BundleSnapshot, PackError> {
    limits(&candidate)?;
    let hash = hash(&candidate.manifest);
    let manifest =
        BundleManifest::decode(&candidate.manifest).map_err(|error| PackError::Malformed {
            what: "bundle manifest".to_owned(),
            error,
        })?;
    let mut offered: BTreeMap<Hash, CandidatePack> = BTreeMap::new();
    for pack in candidate.packs {
        let hash = self::hash(&pack.manifest);
        if offered.insert(hash, pack).is_some() {
            return Err(PackError::DuplicatePack(hash.to_string()));
        }
    }
    let mut packs = BTreeMap::new();
    for member in manifest.packs {
        if packs.contains_key(&member.id) {
            return Err(PackError::DuplicatePack(member.id));
        }
        let Some(pack) = offered.remove(&member.hash) else {
            return Err(PackError::MissingPack(member.id));
        };
        packs.insert(member.id.clone(), Pack::verify(member.id, pack)?);
    }
    if let Some(hash) = offered.into_keys().next() {
        return Err(PackError::UnlistedPack(hash));
    }
    let mut aliases = BTreeSet::new();
    for (id, pack) in &packs {
        if pack.manifest.kind == PackKind::Code {
            let alias = id.strip_prefix('@').unwrap_or(id);
            if !is_plain(alias) || alias.starts_with('@') {
                return Err(PackError::BadEntry {
                    pack: id.clone(),
                    why: "invalid code pack ID",
                });
            }
            if !aliases.insert(alias) {
                return Err(PackError::DuplicatePack(id.clone()));
            }
        }
    }
    match packs.get(&manifest.entry) {
        None => return Err(PackError::MissingPack(manifest.entry)),
        Some(pack) if pack.manifest.kind == PackKind::Data => {
            return Err(PackError::BadEntry {
                pack: manifest.entry,
                why: "a data pack can't be the entry",
            });
        }
        Some(_) => {}
    }
    let snapshot = BundleSnapshot {
        hash,
        entry: manifest.entry,
        packs,
    };
    snapshot.check(installed)?;
    Ok(snapshot)
}

/// Sizes come before hashing, so an oversized candidate costs nothing.
fn limits(candidate: &Candidate) -> Result<(), PackError> {
    let too_large = |what: &str| PackError::TooLarge {
        what: what.to_owned(),
    };
    if candidate.packs.len() > MAX_PACKS {
        return Err(too_large("the number of packs"));
    }
    let mut total = candidate.manifest.len();
    if total > MAX_BUNDLE_BYTES {
        return Err(too_large("the bundle"));
    }
    for pack in &candidate.packs {
        if pack.files.len() > MAX_FILES {
            return Err(too_large("the number of files in a pack"));
        }
        let mut size = 0_usize;
        for (_, bytes) in &pack.files {
            size = size.saturating_add(bytes.len());
            if size > MAX_PACK_BYTES {
                return Err(too_large("a pack"));
            }
        }
        total = total
            .saturating_add(size)
            .saturating_add(pack.manifest.len());
        if total > MAX_BUNDLE_BYTES {
            return Err(too_large("the bundle"));
        }
    }
    Ok(())
}

/// Relative, with nothing that a file system might read in its own way.
fn is_plain(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 256
        && !path.contains(['\\', '\0', ':'])
        && (path.split('/')).all(|part| !part.is_empty() && part != "." && part != "..")
}

/// Luau bytecode starts with a small version number. Source never starts with a control
/// character.
fn is_source(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes).is_ok_and(|text| {
        !(text.chars()).any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    })
}

impl Pack {
    fn verify(id: String, pack: CandidatePack) -> Result<Self, PackError> {
        let manifest =
            PackManifest::decode(&pack.manifest).map_err(|error| PackError::Malformed {
                what: format!("manifest of {id}"),
                error,
            })?;
        if manifest.id != id {
            return Err(PackError::MissingPack(id));
        }
        if manifest.grants.len() > MAX_GRANTS {
            return Err(PackError::TooLarge {
                what: format!("{id}: grants"),
            });
        }
        let mut seen_grants = BTreeSet::new();
        for grant in &manifest.grants {
            if grant.is_empty() {
                return Err(PackError::BadGrant {
                    pack: id,
                    why: "grant name is empty",
                });
            }
            if grant.len() > MAX_GRANT_NAME_BYTES {
                return Err(PackError::BadGrant {
                    pack: id,
                    why: "grant name is too long",
                });
            }
            if !is_valid_grant_name(grant) {
                return Err(PackError::BadGrant {
                    pack: id,
                    why: "grant name must be printable ASCII without whitespace",
                });
            }
            if !seen_grants.insert(grant.as_str()) {
                return Err(PackError::DuplicateGrant {
                    pack: id,
                    grant: grant.clone(),
                });
            }
        }
        let mut given = BTreeMap::new();
        for (path, bytes) in pack.files {
            if let Some(path) = given.insert(path.clone(), bytes).map(|_| path) {
                return Err(PackError::DuplicatePath { pack: id, path });
            }
        }
        let mut files = BTreeMap::new();
        for entry in &manifest.files {
            let (pack, path) = (id.clone(), entry.path.clone());
            if !is_plain(&path) {
                return Err(PackError::BadPath { pack, path });
            }
            if files.contains_key(&path) {
                return Err(PackError::DuplicatePath { pack, path });
            }
            let Some(bytes) = given.remove(&path) else {
                return Err(PackError::MissingFile { pack, path });
            };
            if bytes.len() != entry.size as usize || hash(&bytes) != entry.hash {
                return Err(PackError::Corrupt { pack, path });
            }
            if path.ends_with(MODULE) {
                if bytes.len() > MAX_MODULE_BYTES {
                    return Err(PackError::TooLarge {
                        what: format!("{pack}: {path}"),
                    });
                }
                if manifest.kind == PackKind::Data || !is_source(&bytes) {
                    return Err(PackError::NotSource { pack, path });
                }
            }
            files.insert(path, bytes.into());
        }
        if let Some((path, _)) = given.pop_first() {
            return Err(PackError::UnlistedFile { pack: id, path });
        }
        let why = match (&manifest.entry, manifest.kind) {
            (None, PackKind::Data) => None,
            (Some(_), PackKind::Data) => Some("a data pack can't have an entry"),
            (None, PackKind::Code) => Some("a code pack needs an entry"),
            (Some(entry), PackKind::Code) if !entry.ends_with(MODULE) => {
                Some("the entry isn't a Luau file")
            }
            (Some(entry), PackKind::Code) if !files.contains_key(entry) => {
                Some("the entry isn't in the pack")
            }
            _ => None,
        };
        match why {
            Some(why) => Err(PackError::BadEntry { pack: id, why }),
            None => Ok(Self { manifest, files }),
        }
    }

    fn check(&self, installed: &Installed) -> Result<(), PackError> {
        let manifest = &self.manifest;
        let engine = [
            ("engine API", manifest.api, installed.api),
            ("SDK", manifest.sdk, installed.sdk),
            ("standard library", manifest.std, installed.std),
        ];
        let engine = engine.map(|(name, range, version)| (name, range, Some(version)));
        // One by one, so that new components elsewhere in the app never matter.
        let components = (manifest.components.iter()).map(|(name, range)| {
            (
                name.as_str(),
                *range,
                installed.components.get(name).copied(),
            )
        });
        let platform_components = manifest
            .platform_components
            .get(&installed.platform)
            .into_iter()
            .flat_map(|map| map.iter())
            .map(|(name, range)| {
                (
                    name.as_str(),
                    *range,
                    installed.components.get(name).copied(),
                )
            });
        let modules = (manifest.modules.iter())
            .map(|(name, range)| (name.as_str(), *range, installed.modules.get(name).copied()));
        for (needs, range, found) in engine
            .into_iter()
            .chain(components)
            .chain(platform_components)
            .chain(modules)
        {
            if !found.is_some_and(|version| range.contains(version)) {
                return Err(PackError::Incompatible {
                    pack: manifest.id.clone(),
                    needs: needs.to_owned(),
                    range,
                    found,
                });
            }
        }
        Ok(())
    }
}

impl BundleSnapshot {
    /// Identifies the exact content of every pack in it.
    pub fn hash(&self) -> Hash {
        self.hash
    }

    /// Run this again before activating, because the app may have changed since `verify`.
    pub fn check(&self, installed: &Installed) -> Result<(), PackError> {
        self.packs
            .values()
            .try_for_each(|pack| pack.check(installed))
    }

    pub fn file(&self, pack: &str, path: &str) -> Option<&Arc<[u8]>> {
        self.packs.get(pack)?.files.get(path)
    }

    /// Named grants declared by the entry pack.
    pub fn grants(&self) -> &[String] {
        &self.packs[&self.entry].manifest.grants
    }

    /// The entry pack's sources, secondary code packs in the same verified bundle, and the
    /// modules it may import.
    pub fn program(&self, installed: &Installed) -> Program {
        let pack = &self.packs[&self.entry];
        let source = |(path, bytes): (&String, &Arc<[u8]>)| {
            let text = std::str::from_utf8(bytes).ok()?;
            Some((path.clone(), Arc::from(text)))
        };
        let mut modules = BTreeSet::new();
        let mut pack_policies = BTreeMap::new();
        let mut pack_entries = BTreeMap::new();
        let mut extra_packs = BTreeMap::new();
        for (id, other) in &self.packs {
            if other.manifest.kind != PackKind::Code {
                continue;
            }
            let manifest = &other.manifest;
            let mut available: BTreeSet<_> = manifest.modules.keys().cloned().collect();
            for (name, range) in &manifest.optional {
                if installed
                    .modules
                    .get(name)
                    .is_some_and(|version| range.contains(*version))
                {
                    available.insert(name.clone());
                }
            }
            modules.extend(available.iter().cloned());
            pack_policies.insert(
                id.clone(),
                PackPolicy {
                    modules: available.into_iter().collect(),
                    codegen: manifest.codegen,
                },
            );
            if id == &self.entry {
                continue;
            }
            if let Some(entry) = &other.manifest.entry {
                pack_entries.insert(id.clone(), entry.clone());
            }
            let files: BTreeMap<String, Arc<str>> = other
                .files
                .iter()
                .filter(|(path, _)| path.ends_with(MODULE))
                .filter_map(source)
                .collect();
            extra_packs.insert(id.clone(), files);
        }
        Program {
            bundle: Some(self.hash),
            pack: self.entry.clone(),
            entry: pack.manifest.entry.clone().unwrap_or_default(),
            sources: (pack.files.iter())
                .filter(|(path, _)| path.ends_with(MODULE))
                .filter_map(source)
                .collect(),
            pack_entries,
            extra_packs,
            pack_policies,
            modules: modules.into_iter().collect(),
            grants: pack.manifest.grants.clone(),
            codegen: pack.manifest.codegen,
            compiled_bytecode: BTreeMap::new(),
        }
    }
}

/// The bundle in use. It only changes when a new one has passed every check.
#[derive(Debug, Default)]
pub struct Active {
    current: Option<Arc<BundleSnapshot>>,
    rejected: BTreeSet<Hash>,
}

impl Active {
    /// Enough to stop a loop. An app that offers more broken bundles than this has other trouble.
    const REMEMBERED: usize = 16;

    pub fn current(&self) -> Option<&Arc<BundleSnapshot>> {
        self.current.as_ref()
    }

    pub fn activate(
        &mut self,
        candidate: Candidate,
        installed: &Installed,
    ) -> Result<Arc<BundleSnapshot>, PackError> {
        limits(&candidate)?;
        // All of the bytes, since a damaged file leaves the manifest's hash as it was.
        let offer = hash(&candidate.encode());
        if self.rejected.contains(&offer) {
            return Err(PackError::AlreadyRejected);
        }
        match verify(candidate, installed) {
            Ok(snapshot) => {
                let snapshot = Arc::new(snapshot);
                self.current = Some(snapshot.clone());
                Ok(snapshot)
            }
            Err(error) => {
                if self.rejected.len() == Self::REMEMBERED {
                    self.rejected.pop_first();
                }
                self.rejected.insert(offer);
                Err(error)
            }
        }
    }
}
