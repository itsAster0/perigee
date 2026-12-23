//! Packs and bundles as data. `perigee-pack` decides whether to trust them.
//!
//! Manifests use the same byte format as the wire, where every value has one encoding. The hash
//! of a manifest therefore identifies its content.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use crate::schema::Platform;
use crate::version::{Version, VersionRange};
use crate::wire::{
    Listed, Reader, Result, Wire, WireError, Writer, decode, encode, wire_enums, wire_structs,
};

/// What scripts can rely on from the engine itself.
pub const ENGINE_API: Version = Version::new(0, 1);

/// Leads every manifest and bundle.
pub const FORMAT_VERSION: u16 = 3;

pub const MAX_FILES: usize = 256;
pub const MAX_PACKS: usize = 16;
pub const MAX_GRANTS: usize = 64;
pub const MAX_GRANT_NAME_BYTES: usize = 128;
pub const MAX_PACK_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_MODULE_BYTES: usize = 256 * 1024;
pub const MAX_BUNDLE_BYTES: usize = 16 * 1024 * 1024;
const MAX_MANIFEST_BYTES: usize = 256 * 1024;

/// A grant name is non-empty, at most [`MAX_GRANT_NAME_BYTES`] bytes, and printable ASCII without
/// whitespace.
pub fn is_valid_grant_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_GRANT_NAME_BYTES
        && name.bytes().all(|byte| byte.is_ascii_graphic())
}

/// BLAKE3.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Hash(pub [u8; 32]);

impl fmt::Display for Hash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

impl fmt::Debug for Hash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackKind {
    Code,
    /// Never runs. It has no entry and no modules.
    Data,
}

/// Per-pack Luau native codegen preference (honored on hosts built with `feature = "codegen"`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CodegenPreference {
    /// Always run on the bytecode interpreter (even if `--!native` is present).
    Never,
    /// Default: interpreter for general UI code, selective JIT for `--!native` / `@native` chunks.
    #[default]
    Auto,
    /// Pre-warm native code for the pack on a background VM before activation.
    Eager,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEntry {
    /// Relative, with `/` between its parts.
    pub path: String,
    pub hash: Hash,
    pub size: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackManifest {
    pub id: String,
    pub version: Version,
    pub kind: PackKind,
    pub entry: Option<String>,
    pub api: VersionRange,
    pub sdk: VersionRange,
    pub std: VersionRange,
    /// Required components and modules, by qualified name.
    pub components: BTreeMap<String, VersionRange>,
    /// Required components scoped to one target platform (checked only when running on that platform).
    pub platform_components: BTreeMap<Platform, BTreeMap<String, VersionRange>>,
    /// Components the pack can branch around via `ui.has_component(name)`.
    pub optional_components: BTreeMap<String, VersionRange>,
    pub modules: BTreeMap<String, VersionRange>,
    /// Modules the pack can do without.
    pub optional: BTreeMap<String, VersionRange>,
    /// Named grants requested by this pack.
    pub grants: Vec<String>,
    /// Per-pack Luau codegen preference.
    pub codegen: CodegenPreference,
    /// A list, so that a path that appears twice can be seen and refused.
    pub files: Vec<FileEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BundleMember {
    pub id: String,
    /// Of the encoded pack manifest.
    pub hash: Hash,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BundleManifest {
    pub entry: String,
    pub packs: Vec<BundleMember>,
}

/// What a provider found. Nothing in it has been checked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Candidate {
    pub manifest: Vec<u8>,
    pub packs: Vec<CandidatePack>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CandidatePack {
    pub manifest: Vec<u8>,
    pub files: Vec<(String, Vec<u8>)>,
}

/// What the installed app offers to packs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub api: Version,
    pub sdk: Version,
    pub std: Version,
    pub platform: Platform,
    pub components: BTreeMap<String, Version>,
    pub modules: BTreeMap<String, Version>,
}

/// Per-code-pack import and compilation policy inside a shared execution context.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PackPolicy {
    pub modules: Vec<String>,
    pub codegen: CodegenPreference,
}

/// Entry paths cannot contain a colon. Length-prefix the ID so nested IDs stay distinct.
pub fn dependency_bytecode_key(pack: &str, path: &str) -> String {
    format!(":{}:{pack}/{path}", pack.len())
}

/// The sources of one verified bundle, ready to run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Program {
    /// Identifies the verified bundle, and so every source in it. `None` for loose sources.
    pub bundle: Option<Hash>,
    /// The pack that mounts.
    pub pack: String,
    pub entry: String,
    /// By path, as it appears in messages.
    pub sources: BTreeMap<String, Arc<str>>,
    /// Entry module paths of secondary code packs in the same verified bundle, keyed by pack ID.
    pub pack_entries: BTreeMap<String, String>,
    /// Verified Luau sources of secondary code packs in the same bundle (`pack_id -> (path -> source)`).
    pub extra_packs: BTreeMap<String, BTreeMap<String, Arc<str>>>,
    /// Every code pack, including the entry. Grants still belong to the entry context.
    pub pack_policies: BTreeMap<String, PackPolicy>,
    /// Union of available declarations for the context's module host.
    pub modules: Vec<String>,
    /// Named grants declared by the entry pack's manifest.
    pub grants: Vec<String>,
    /// Entry pack's declared native codegen preference.
    pub codegen: CodegenPreference,
    /// Optional locally-compiled trusted Luau bytecode keyed by module key (never accepted from
    /// untrusted network/bundle inputs; populated only by local verified device caches).
    pub compiled_bytecode: BTreeMap<String, Arc<[u8]>>,
}

impl PackManifest {
    pub fn encode(&self) -> Vec<u8> {
        encode(FORMAT_VERSION, self)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        decode(FORMAT_VERSION, MAX_MANIFEST_BYTES, bytes)
    }
}

impl BundleManifest {
    pub fn encode(&self) -> Vec<u8> {
        encode(FORMAT_VERSION, self)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        decode(FORMAT_VERSION, MAX_MANIFEST_BYTES, bytes)
    }
}

impl Candidate {
    /// One file that an app can ship.
    pub fn encode(&self) -> Vec<u8> {
        encode(FORMAT_VERSION, self)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        decode(FORMAT_VERSION, MAX_BUNDLE_BYTES, bytes)
    }
}

wire_structs! {
    Version { major, minor }
    FileEntry { path, hash, size }
    PackManifest {
        id, version, kind, entry, api, sdk, std, components, platform_components, optional_components, modules, optional, grants, codegen, files
    }
    BundleMember { id, hash }
    BundleManifest { entry, packs }
    Candidate { manifest, packs }
    CandidatePack { manifest, files }
}

wire_enums! {
    PackKind, "pack kind" { 1 => Code, 2 => Data, }
    Platform, "platform" { 1 => Android, 2 => Ios, }
    CodegenPreference, "codegen preference" { 0 => Never, 1 => Auto, 2 => Eager, }
}

impl Wire for Hash {
    fn write(&self, out: &mut Writer) {
        for byte in self.0 {
            byte.write(out);
        }
    }
    fn read(input: &mut Reader<'_>) -> Result<Self> {
        let bytes = input.take(32)?.try_into();
        bytes.map(Self).map_err(|_| WireError::Truncated)
    }
}

impl Wire for VersionRange {
    fn write(&self, out: &mut Writer) {
        let (min, below) = self.bounds();
        min.write(out);
        below.write(out);
    }
    fn read(input: &mut Reader<'_>) -> Result<Self> {
        Self::new(Version::read(input)?, Version::read(input)?).ok_or(WireError::EmptyRange)
    }
}

/// Raw bytes, which may be as long as a whole pack.
impl Wire for Vec<u8> {
    fn write(&self, out: &mut Writer) {
        out.bytes(self);
    }
    fn read(input: &mut Reader<'_>) -> Result<Self> {
        let length = input.count(1, MAX_PACK_BYTES)?;
        input.take(length).map(<[u8]>::to_vec)
    }
}

impl Listed for FileEntry {
    const LIMIT: usize = MAX_FILES;
    const SMALLEST: usize = 40;
}

impl Listed for BundleMember {
    const LIMIT: usize = MAX_PACKS;
    const SMALLEST: usize = 36;
}

impl Listed for CandidatePack {
    const LIMIT: usize = MAX_PACKS;
    const SMALLEST: usize = 8;
}

impl Listed for (String, Vec<u8>) {
    const LIMIT: usize = MAX_FILES;
    const SMALLEST: usize = 8;
}

impl Listed for String {
    const LIMIT: usize = MAX_GRANTS;
    const SMALLEST: usize = 4;
}
