//! Extensible first-party key-value storage plugin (`@perigee/storage`).
//!
//! Supports any number of named stores (e.g. `"default"` plain prefs, `"cache"`, `"secure"`
//! encrypted credentials) with independent file locations, pluggable [`KvBackend`]s, pluggable
//! per-store [`StorageCipher`]s, strict size/entry bounds, and separate plain vs. secure
//! capability grants.

#![forbid(unsafe_code)]

#[rustfmt::skip]
#[path = "../generated/rust/modules.rs"]
pub mod modules;

mod backend;
mod cipher;
mod device_cipher;
mod secrets;
pub use device_cipher::{DeviceKeyCipher, DeviceKeyProvider};

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use perigee_sdk::{
    Call, ContextScope, Module, ModuleFactory, Plugin, PluginError, Registrar, SDK_VERSION,
};
use perigee_types::{ModuleFault, ModuleSpec, VersionRange};

use crate::modules::{StorageAdapter, StorageModule, storage};

pub use crate::backend::{AtomicFileBackend, KvBackend, MemoryBackend};
pub use crate::cipher::{NoopCipher, StorageCipher};
pub use crate::secrets::SecretFile;

/// Default store name used by plain `@perigee/storage` operations when `store` is omitted.
pub const DEFAULT_PLAIN_STORE: &str = "default";
/// Default store name used by secure `@perigee/storage` operations when `store` is omitted.
pub const DEFAULT_SECURE_STORE: &str = "secure";

/// Errors returned by storage backends, ciphers, or limit checks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StorageError {
    UnknownStore(String),
    StoreClassMismatch(String),
    InvalidKey(String),
    LimitExceeded(String),
    Cipher(String),
    Corrupt(String),
    Io(String),
}

impl fmt::Display for StorageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownStore(name) => write!(f, "unknown storage store `{name}`"),
            Self::StoreClassMismatch(msg) => f.write_str(msg),
            Self::InvalidKey(msg) => write!(f, "invalid storage key: {msg}"),
            Self::LimitExceeded(msg) => write!(f, "storage limit exceeded: {msg}"),
            Self::Cipher(msg) => write!(f, "storage cipher error: {msg}"),
            Self::Corrupt(msg) => write!(f, "corrupt storage data: {msg}"),
            Self::Io(msg) => write!(f, "storage I/O error: {msg}"),
        }
    }
}

impl std::error::Error for StorageError {}

impl StorageError {
    fn into_fault(self) -> ModuleFault {
        match self {
            Self::UnknownStore(_) => ModuleFault::invalid_argument("unknown storage store"),
            Self::StoreClassMismatch(_) => {
                ModuleFault::denied("store class does not match operation")
            }
            Self::InvalidKey(_) => ModuleFault::invalid_argument("invalid storage key"),
            Self::LimitExceeded(_) => ModuleFault::limit("storage limit exceeded"),
            Self::Cipher(_) => ModuleFault::unavailable("storage cipher error"),
            Self::Corrupt(_) => ModuleFault::unavailable("corrupt storage data"),
            Self::Io(_) => ModuleFault::unavailable("storage I/O error"),
        }
    }
}

/// Separation boundary between plain and secure stores.
///
/// Plain ops (`get`/`set`/`delete`/`keys`/`clear`) can only access [`StoreClass::Plain`] stores.
/// Secure ops (`secure_get`/`secure_set`/`secure_delete`/`secure_keys`) can only access
/// [`StoreClass::Secure`] stores and are gated by `storage.secure_read` / `storage.secure_write`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreClass {
    Plain,
    Secure,
}

/// Per-store resource bounds enforced before every write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StoreLimits {
    pub max_key_bytes: usize,
    pub max_value_bytes: usize,
    pub max_entries: usize,
}

impl Default for StoreLimits {
    fn default() -> Self {
        Self {
            max_key_bytes: 256,
            max_value_bytes: 256 * 1024,
            max_entries: 2048,
        }
    }
}

/// Complete definition of one named store registered with [`StoragePlugin`].
#[derive(Clone)]
pub struct StoreDefinition {
    pub class: StoreClass,
    pub backend: Arc<dyn KvBackend>,
    pub cipher: Arc<dyn StorageCipher>,
    pub limits: StoreLimits,
    /// Optional extra grant required on top of the base plain/secure read grant.
    pub extra_read_grant: Option<String>,
    /// Optional extra grant required on top of the base plain/secure write grant.
    pub extra_write_grant: Option<String>,
}

impl StoreDefinition {
    /// Creates a plain store using `backend` and [`NoopCipher`].
    pub fn plain(backend: Arc<dyn KvBackend>) -> Self {
        Self {
            class: StoreClass::Plain,
            backend,
            cipher: Arc::new(NoopCipher),
            limits: StoreLimits::default(),
            extra_read_grant: None,
            extra_write_grant: None,
        }
    }

    /// Creates a secure store using `backend` and `cipher`.
    pub fn secure(backend: Arc<dyn KvBackend>, cipher: Arc<dyn StorageCipher>) -> Self {
        Self {
            class: StoreClass::Secure,
            backend,
            cipher,
            limits: StoreLimits::default(),
            extra_read_grant: None,
            extra_write_grant: None,
        }
    }

    /// Overrides the per-store size and entry limits.
    pub fn with_limits(mut self, limits: StoreLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Requires additional fine-grained read/write grants for this named store.
    pub fn with_extra_grants(
        mut self,
        read_grant: Option<impl Into<String>>,
        write_grant: Option<impl Into<String>>,
    ) -> Self {
        self.extra_read_grant = read_grant.map(Into::into);
        self.extra_write_grant = write_grant.map(Into::into);
        self
    }

    fn validate_key(&self, key: &str) -> Result<(), StorageError> {
        if key.is_empty() {
            return Err(StorageError::InvalidKey("key must not be empty".into()));
        }
        if key.len() > self.limits.max_key_bytes {
            return Err(StorageError::LimitExceeded(format!(
                "key exceeds {} bytes",
                self.limits.max_key_bytes
            )));
        }
        Ok(())
    }

    /// Reads and decrypts a UTF-8 value directly from Rust.
    pub fn get_string(&self, key: &str) -> Result<Option<String>, StorageError> {
        self.validate_key(key)?;
        let Some(raw) = self.backend.get(key)? else {
            return Ok(None);
        };
        let plain = self.cipher.decrypt(key, &raw)?;
        String::from_utf8(plain)
            .map(Some)
            .map_err(|e| StorageError::Corrupt(format!("stored value is not UTF-8: {e}")))
    }

    /// Encrypts and writes a UTF-8 value directly from Rust, enforcing store limits.
    pub fn set_string(&self, key: &str, value: &str) -> Result<(), StorageError> {
        self.validate_key(key)?;
        if value.len() > self.limits.max_value_bytes {
            return Err(StorageError::LimitExceeded(format!(
                "value exceeds {} bytes",
                self.limits.max_value_bytes
            )));
        }
        let exists = self.backend.get(key)?.is_some();
        if !exists && self.backend.len()? >= self.limits.max_entries {
            return Err(StorageError::LimitExceeded(format!(
                "store reached maximum of {} entries",
                self.limits.max_entries
            )));
        }
        let encoded = self.cipher.encrypt(key, value.as_bytes())?;
        self.backend.set(key, &encoded)
    }

    pub fn delete_key(&self, key: &str) -> Result<bool, StorageError> {
        self.validate_key(key)?;
        self.backend.delete(key)
    }

    pub fn list_keys(&self, prefix: Option<&str>) -> Result<Vec<String>, StorageError> {
        self.backend.keys(prefix)
    }

    pub fn clear_all(&self) -> Result<(), StorageError> {
        self.backend.clear()
    }
}

/// Builder for [`StoragePlugin`] supporting any combination of plain, encrypted, file-backed,
/// in-memory, or platform-native stores.
#[derive(Default)]
pub struct StoragePluginBuilder {
    stores: BTreeMap<String, StoreDefinition>,
}

impl StoragePluginBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a fully custom named store definition.
    pub fn with_store(mut self, name: impl Into<String>, store: StoreDefinition) -> Self {
        self.stores.insert(name.into(), store);
        self
    }

    /// Convenience helper registering a plain in-memory store.
    pub fn plain_memory_store(self, name: impl Into<String>) -> Self {
        self.with_store(name, StoreDefinition::plain(Arc::new(MemoryBackend::new())))
    }

    /// Convenience helper registering a secure in-memory store with `cipher`.
    pub fn secure_memory_store(
        self,
        name: impl Into<String>,
        cipher: Arc<dyn StorageCipher>,
    ) -> Self {
        self.with_store(
            name,
            StoreDefinition::secure(Arc::new(MemoryBackend::new()), cipher),
        )
    }

    /// Convenience helper opening a plain atomic file store at `path`.
    pub fn plain_file_store(
        self,
        name: impl Into<String>,
        path: impl Into<PathBuf>,
    ) -> Result<Self, StorageError> {
        let backend = Arc::new(AtomicFileBackend::open(path)?);
        Ok(self.with_store(name, StoreDefinition::plain(backend)))
    }

    /// Convenience helper opening an encrypted atomic file store at `path`.
    pub fn secure_file_store(
        self,
        name: impl Into<String>,
        path: impl Into<PathBuf>,
        cipher: Arc<dyn StorageCipher>,
    ) -> Result<Self, StorageError> {
        let backend = Arc::new(AtomicFileBackend::open(path)?);
        Ok(self.with_store(name, StoreDefinition::secure(backend, cipher)))
    }

    /// Builds the [`StoragePlugin`]. If no stores were registered, registers a default plain
    /// in-memory store under `"default"`.
    pub fn build(mut self) -> StoragePlugin {
        if self.stores.is_empty() {
            self.stores.insert(
                DEFAULT_PLAIN_STORE.to_owned(),
                StoreDefinition::plain(Arc::new(MemoryBackend::new())),
            );
        }
        StoragePlugin {
            stores: Arc::new(self.stores),
        }
    }
}

/// First-party pluggable storage plugin registering the `@perigee/storage` Luau module.
#[derive(Clone)]
pub struct StoragePlugin {
    stores: Arc<BTreeMap<String, StoreDefinition>>,
}

impl StoragePlugin {
    pub fn builder() -> StoragePluginBuilder {
        StoragePluginBuilder::new()
    }

    /// Returns a named store for direct host-side Rust access.
    pub fn store(&self, name: &str) -> Option<&StoreDefinition> {
        self.stores.get(name)
    }

    /// Returns all configured store names in sorted order.
    pub fn store_names(&self) -> Vec<String> {
        self.stores.keys().cloned().collect()
    }
}

impl Default for StoragePlugin {
    fn default() -> Self {
        Self::builder().build()
    }
}

impl Plugin for StoragePlugin {
    fn id(&self) -> &'static str {
        "@perigee/storage"
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar) -> Result<(), PluginError> {
        registrar.module(Arc::new(StorageFactory {
            spec: storage::spec(),
            stores: Arc::clone(&self.stores),
        }));
        registrar.script(storage::SCRIPT);
        Ok(())
    }
}

struct StorageFactory {
    spec: ModuleSpec,
    stores: Arc<BTreeMap<String, StoreDefinition>>,
}

impl ModuleFactory for StorageFactory {
    fn spec(&self) -> &ModuleSpec {
        &self.spec
    }

    fn open(&self, _scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(StorageAdapter(StorageInstance {
            stores: Arc::clone(&self.stores),
        })))
    }
}

struct StorageInstance {
    stores: Arc<BTreeMap<String, StoreDefinition>>,
}

impl StorageInstance {
    fn resolve(
        &self,
        cx: &Call<'_>,
        name: Option<&str>,
        expected: StoreClass,
        is_write: bool,
    ) -> Result<&StoreDefinition, ModuleFault> {
        let store_name = name.unwrap_or(match expected {
            StoreClass::Plain => DEFAULT_PLAIN_STORE,
            StoreClass::Secure => DEFAULT_SECURE_STORE,
        });
        let store = self
            .stores
            .get(store_name)
            .ok_or_else(|| StorageError::UnknownStore(store_name.to_owned()).into_fault())?;
        if store.class != expected {
            return Err(StorageError::StoreClassMismatch(format!(
                "store `{store_name}` cannot be accessed via {} operations",
                match expected {
                    StoreClass::Plain => "plain",
                    StoreClass::Secure => "secure",
                }
            ))
            .into_fault());
        }
        let extra = if is_write {
            store.extra_write_grant.as_deref()
        } else {
            store.extra_read_grant.as_deref()
        };
        if let Some(grant) = extra
            && !cx.scope.has_grant(grant)
        {
            return Err(ModuleFault::denied("missing grant for named store"));
        }
        Ok(store)
    }
}

impl StorageModule for StorageInstance {
    fn get(
        &mut self,
        cx: &mut Call<'_>,
        args: storage::GetArgs,
    ) -> Result<storage::GetResult, ModuleFault> {
        let store = self.resolve(cx, args.store.as_deref(), StoreClass::Plain, false)?;
        store
            .get_string(&args.key)
            .map_err(StorageError::into_fault)
    }

    fn set(
        &mut self,
        cx: &mut Call<'_>,
        args: storage::SetArgs,
    ) -> Result<storage::SetResult, ModuleFault> {
        let store = self.resolve(cx, args.store.as_deref(), StoreClass::Plain, true)?;
        store
            .set_string(&args.key, &args.value)
            .map_err(StorageError::into_fault)?;
        Ok(true)
    }

    fn delete(
        &mut self,
        cx: &mut Call<'_>,
        args: storage::DeleteArgs,
    ) -> Result<storage::DeleteResult, ModuleFault> {
        let store = self.resolve(cx, args.store.as_deref(), StoreClass::Plain, true)?;
        store
            .delete_key(&args.key)
            .map_err(StorageError::into_fault)
    }

    fn keys(
        &mut self,
        cx: &mut Call<'_>,
        args: storage::KeysArgs,
    ) -> Result<storage::KeysResult, ModuleFault> {
        let store = self.resolve(cx, args.store.as_deref(), StoreClass::Plain, false)?;
        store
            .list_keys(args.prefix.as_deref())
            .map_err(StorageError::into_fault)
    }

    fn clear(
        &mut self,
        cx: &mut Call<'_>,
        args: storage::ClearArgs,
    ) -> Result<storage::ClearResult, ModuleFault> {
        let store = self.resolve(cx, args.store.as_deref(), StoreClass::Plain, true)?;
        store.clear_all().map_err(StorageError::into_fault)?;
        Ok(true)
    }

    fn stores(
        &mut self,
        _cx: &mut Call<'_>,
        _args: storage::StoresArgs,
    ) -> Result<storage::StoresResult, ModuleFault> {
        Ok(self.stores.keys().cloned().collect())
    }

    fn secure_get(
        &mut self,
        cx: &mut Call<'_>,
        args: storage::SecureGetArgs,
    ) -> Result<storage::SecureGetResult, ModuleFault> {
        let store = self.resolve(cx, args.store.as_deref(), StoreClass::Secure, false)?;
        store
            .get_string(&args.key)
            .map_err(StorageError::into_fault)
    }

    fn secure_set(
        &mut self,
        cx: &mut Call<'_>,
        args: storage::SecureSetArgs,
    ) -> Result<storage::SecureSetResult, ModuleFault> {
        let store = self.resolve(cx, args.store.as_deref(), StoreClass::Secure, true)?;
        store
            .set_string(&args.key, &args.value)
            .map_err(StorageError::into_fault)?;
        Ok(true)
    }

    fn secure_delete(
        &mut self,
        cx: &mut Call<'_>,
        args: storage::SecureDeleteArgs,
    ) -> Result<storage::SecureDeleteResult, ModuleFault> {
        let store = self.resolve(cx, args.store.as_deref(), StoreClass::Secure, true)?;
        store
            .delete_key(&args.key)
            .map_err(StorageError::into_fault)
    }

    fn secure_keys(
        &mut self,
        cx: &mut Call<'_>,
        args: storage::SecureKeysArgs,
    ) -> Result<storage::SecureKeysResult, ModuleFault> {
        let store = self.resolve(cx, args.store.as_deref(), StoreClass::Secure, false)?;
        store
            .list_keys(args.prefix.as_deref())
            .map_err(StorageError::into_fault)
    }
}
