//! Secrets of other plugins, encrypted in a file of their own.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use perigee_sdk::{SecretError, SecretStore};

use crate::{AtomicFileBackend, KvBackend, StorageCipher, StorageError};

/// Serves plugins that need a [`SecretStore`]. It is no store of [`crate::StoragePlugin`], so no
/// pack can read it. Don't open the same path there.
pub struct SecretFile {
    path: PathBuf,
    cipher: Arc<dyn StorageCipher>,
}

const MAX_SECRETS: usize = 256;

/// A background job and the app may each have a `SecretFile` for one path. Both read the file for
/// every call, and only one at a time changes it.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

impl SecretFile {
    /// `cipher` protects the secrets, as [`crate::DeviceKeyCipher`] does with a key of the device.
    pub fn new(path: impl Into<PathBuf>, cipher: Arc<dyn StorageCipher>) -> Self {
        Self {
            path: path.into(),
            cipher,
        }
    }

    fn with<T>(
        &self,
        run: impl FnOnce(&AtomicFileBackend) -> Result<T, StorageError>,
    ) -> Result<T, SecretError> {
        let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        (AtomicFileBackend::open(&self.path).and_then(|file| run(&file))).map_err(|error| {
            match error {
                StorageError::LimitExceeded(_) => SecretError::Full,
                _ => SecretError::Unavailable,
            }
        })
    }
}

impl SecretStore for SecretFile {
    fn load(&self, name: &str) -> Result<Option<Vec<u8>>, SecretError> {
        self.with(|file| {
            let stored = file.get(name)?;
            stored
                .map(|stored| self.cipher.decrypt(name, &stored))
                .transpose()
        })
    }

    fn add(&self, name: &str, secret: &[u8]) -> Result<bool, SecretError> {
        self.with(|file| {
            if file.get(name)?.is_some() {
                return Ok(false);
            }
            if file.len()? >= MAX_SECRETS {
                return Err(StorageError::LimitExceeded("too many secrets".into()));
            }
            file.set(name, &self.cipher.encrypt(name, secret)?)?;
            Ok(true)
        })
    }

    fn delete(&self, name: &str) -> Result<bool, SecretError> {
        self.with(|file| file.delete(name))
    }
}
