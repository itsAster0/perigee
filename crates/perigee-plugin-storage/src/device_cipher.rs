//! Versioned encrypt-then-MAC envelope for device-bound stores.
use crate::{StorageCipher, StorageError};
use std::io::Read;

/// Supply a distinct random key per store. A locked or damaged store must fail closed.
pub trait DeviceKeyProvider: Send + Sync {
    fn load_or_create(&self) -> Result<[u8; 32], StorageError>;
}

/// Snapshot of one key generation. To rotate, re-encrypt under a new provider
/// and atomically publish the migrated store before retiring the old key.
pub struct DeviceKeyCipher {
    stream: [u8; 32],
    mac: [u8; 32],
}

const VERSION: &[u8; 4] = b"PGD1";
const NONCE: usize = 24;
const HEADER: usize = VERSION.len() + NONCE;
const TAG: usize = 32;

impl DeviceKeyCipher {
    pub fn new(provider: &dyn DeviceKeyProvider) -> Result<Self, StorageError> {
        let master = provider.load_or_create()?;
        Ok(Self {
            stream: blake3::derive_key("perigee.storage.device.v1.stream", &master),
            mac: blake3::derive_key("perigee.storage.device.v1.mac", &master),
        })
    }

    fn transform(&self, nonce: &[u8], bytes: &mut [u8]) {
        let mut reader = blake3::Hasher::new_keyed(&self.stream)
            .update(nonce)
            .finalize_xof();
        let mut mask = [0; 1024];
        for chunk in bytes.chunks_mut(mask.len()) {
            reader.fill(&mut mask[..chunk.len()]);
            for (byte, m) in chunk.iter_mut().zip(&mask) {
                *byte ^= m;
            }
        }
    }

    fn tag(&self, key: &str, envelope: &[u8]) -> blake3::Hash {
        blake3::Hasher::new_keyed(&self.mac)
            .update(&(key.len() as u64).to_le_bytes())
            .update(key.as_bytes())
            .update(envelope)
            .finalize()
    }
}

impl StorageCipher for DeviceKeyCipher {
    fn encrypt(&self, key: &str, plaintext: &[u8]) -> Result<Vec<u8>, StorageError> {
        let mut nonce = [0; NONCE];
        std::fs::File::open("/dev/urandom")
            .and_then(|mut f| f.read_exact(&mut nonce))
            .map_err(|_| StorageError::Cipher("device entropy unavailable".into()))?;
        let mut blob = Vec::with_capacity(HEADER + plaintext.len() + TAG);
        blob.extend_from_slice(VERSION);
        blob.extend_from_slice(&nonce);
        blob.extend_from_slice(plaintext);
        self.transform(&nonce, &mut blob[HEADER..]);
        let tag = self.tag(key, &blob);
        blob.extend_from_slice(tag.as_bytes());
        Ok(blob)
    }

    fn decrypt(&self, key: &str, blob: &[u8]) -> Result<Vec<u8>, StorageError> {
        if blob.len() < HEADER + TAG || !blob.starts_with(VERSION) {
            return Err(StorageError::Corrupt("invalid device envelope".into()));
        }
        let (envelope, tag) = blob.split_at(blob.len() - TAG);
        // Hash equality is constant-time. Authenticate the whole envelope before decryption.
        if self.tag(key, envelope) != *tag {
            return Err(StorageError::Cipher(
                "device envelope authentication failed".into(),
            ));
        }
        let mut plain = envelope[HEADER..].to_vec();
        self.transform(&envelope[VERSION.len()..HEADER], &mut plain);
        Ok(plain)
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    struct Provider(u8);
    impl DeviceKeyProvider for Provider {
        fn load_or_create(&self) -> Result<[u8; 32], StorageError> {
            Ok([self.0; 32])
        }
    }

    #[test]
    fn binds_name_and_key_and_uses_fresh_nonces() {
        let first = DeviceKeyCipher::new(&Provider(1)).unwrap();
        let reopened = DeviceKeyCipher::new(&Provider(1)).unwrap();
        let rotated = DeviceKeyCipher::new(&Provider(2)).unwrap();
        for plain in [&[][..], &[0xff; 257][..]] {
            let blob = first.encrypt("a", plain).unwrap();
            assert_eq!(reopened.decrypt("a", &blob).unwrap(), plain);
            assert_ne!(blob, reopened.encrypt("a", plain).unwrap());
            assert!(first.decrypt("b", &blob).is_err());
            assert!(rotated.decrypt("a", &blob).is_err());
            let migrated = rotated.encrypt("a", plain).unwrap();
            assert_eq!(rotated.decrypt("a", &migrated).unwrap(), plain);
            for i in 0..blob.len() {
                let mut corrupt = blob.clone();
                corrupt[i] ^= 1;
                assert!(first.decrypt("a", &corrupt).is_err());
                assert!(first.decrypt("a", &blob[..i]).is_err());
            }
        }
    }
}
