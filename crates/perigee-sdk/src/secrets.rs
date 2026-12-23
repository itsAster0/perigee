//! Small secrets that Rust plugins keep on the device, such as private keys. Packs can't reach
//! them: a plugin that has a [`SecretStore`] only offers what can be done with a secret.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Mutex, PoisonError};

/// `@perigee/storage` has an encrypted one, `SecretFile`. Every call may wait for the disk.
pub trait SecretStore: Send + Sync {
    /// `None` if there is none. A secret that can't be decrypted is an error, never `None`.
    fn load(&self, name: &str) -> Result<Option<Vec<u8>>, SecretError>;

    /// Stores a secret under a free name. Returns false and changes nothing if the name is taken,
    /// also by a secret that can't be read, so that no key is ever lost to another one.
    fn add(&self, name: &str, secret: &[u8]) -> Result<bool, SecretError>;

    /// Returns whether there was one. Works for a secret that can't be read, too.
    fn delete(&self, name: &str) -> Result<bool, SecretError>;
}

/// Safe to log. It holds neither a name nor a secret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecretError {
    /// No more secrets fit.
    Full,
    /// The device's key, the disk or the stored secret is unusable.
    Unavailable,
}

impl fmt::Display for SecretError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Full => "too many secrets",
            Self::Unavailable => "secure storage is unavailable",
        })
    }
}

impl std::error::Error for SecretError {}

/// Forgets everything with the process. For tests.
#[derive(Default)]
pub struct MemorySecrets(Mutex<BTreeMap<String, Vec<u8>>>);

impl MemorySecrets {
    pub fn new() -> Self {
        Self::default()
    }

    fn with<T>(&self, run: impl FnOnce(&mut BTreeMap<String, Vec<u8>>) -> T) -> T {
        run(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl SecretStore for MemorySecrets {
    fn load(&self, name: &str) -> Result<Option<Vec<u8>>, SecretError> {
        Ok(self.with(|secrets| secrets.get(name).cloned()))
    }

    fn add(&self, name: &str, secret: &[u8]) -> Result<bool, SecretError> {
        Ok(self.with(|secrets| {
            let free = !secrets.contains_key(name);
            if free {
                secrets.insert(name.to_owned(), secret.to_vec());
            }
            free
        }))
    }

    fn delete(&self, name: &str) -> Result<bool, SecretError> {
        Ok(self.with(|secrets| secrets.remove(name).is_some()))
    }
}
