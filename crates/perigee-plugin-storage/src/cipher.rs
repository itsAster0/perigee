//! Pluggable value encryption layer for [`crate::StoragePlugin`] stores.

use crate::StorageError;

/// Optional per-store cipher applied before persistence and reversed on reads.
///
/// Plain stores use [`NoopCipher`]. Apps can supply an AEAD cipher, Android Keystore wrapper,
/// or iOS Keychain/CryptoKit bridge per named store.
pub trait StorageCipher: Send + Sync {
    /// Encrypts `plaintext` associated with `key` into raw bytes stored by the backend.
    fn encrypt(&self, key: &str, plaintext: &[u8]) -> Result<Vec<u8>, StorageError>;

    /// Decrypts `ciphertext` associated with `key` back into the original UTF-8 payload.
    fn decrypt(&self, key: &str, ciphertext: &[u8]) -> Result<Vec<u8>, StorageError>;
}

/// Pass-through cipher for unencrypted preference and cache stores.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoopCipher;

impl StorageCipher for NoopCipher {
    fn encrypt(&self, _key: &str, plaintext: &[u8]) -> Result<Vec<u8>, StorageError> {
        Ok(plaintext.to_vec())
    }

    fn decrypt(&self, _key: &str, ciphertext: &[u8]) -> Result<Vec<u8>, StorageError> {
        Ok(ciphertext.to_vec())
    }
}
