//! Pluggable CSPRNG [`EntropySource`] with OS `/dev/urandom` default and deterministic test stub.

use std::sync::{Mutex, MutexGuard, PoisonError};

/// Pluggable cryptographically secure random byte provider.
pub trait EntropySource: Send + Sync {
    fn fill_bytes(&self, dest: &mut [u8]) -> Result<(), String>;
}

/// Default OS entropy source using `/dev/urandom` on Unix (zero `unsafe`, zero extra deps)
/// with a `RandomState` + BLAKE3 fallback on non-Unix platforms.
#[derive(Clone, Copy, Debug, Default)]
pub struct OsEntropySource;

impl EntropySource for OsEntropySource {
    #[cfg(unix)]
    fn fill_bytes(&self, dest: &mut [u8]) -> Result<(), String> {
        use std::fs::File;
        use std::io::Read;

        if dest.is_empty() {
            return Ok(());
        }
        let mut file =
            File::open("/dev/urandom").map_err(|e| format!("failed to open /dev/urandom: {e}"))?;
        file.read_exact(dest)
            .map_err(|e| format!("failed to read OS entropy: {e}"))
    }

    #[cfg(not(unix))]
    fn fill_bytes(&self, dest: &mut [u8]) -> Result<(), String> {
        use std::collections::hash_map::RandomState;
        use std::hash::{BuildHasher, Hasher};

        if dest.is_empty() {
            return Ok(());
        }
        let mut hasher = blake3::Hasher::new();
        for i in 0u64..8 {
            let state = RandomState::new();
            let mut h = state.build_hasher();
            h.write_u64(i);
            hasher.update(&h.finish().to_le_bytes());
        }
        let mut reader = hasher.finalize_xof();
        reader.fill(dest);
        Ok(())
    }
}

/// Deterministic [`EntropySource`] driven by a keyed BLAKE3 counter stream for reproducible tests.
#[derive(Debug)]
pub struct DeterministicEntropySource {
    key: [u8; 32],
    counter: Mutex<u64>,
}

impl DeterministicEntropySource {
    pub fn from_seed(seed: &[u8]) -> Self {
        let key = *blake3::hash(seed).as_bytes();
        Self {
            key,
            counter: Mutex::new(0),
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl EntropySource for DeterministicEntropySource {
    fn fill_bytes(&self, dest: &mut [u8]) -> Result<(), String> {
        if dest.is_empty() {
            return Ok(());
        }
        let seq = {
            let mut counter = lock(&self.counter);
            let current = *counter;
            *counter = counter.wrapping_add(1);
            current
        };
        let mut hasher = blake3::Hasher::new_keyed(&self.key);
        hasher.update(&seq.to_le_bytes());
        hasher.finalize_xof().fill(dest);
        Ok(())
    }
}

/// Formats 16 random bytes into an RFC 4122 version-4 UUID (`xxxxxxxx-xxxx-4xxx-yxxx-xxxxxxxxxxxx`).
pub fn format_uuid_v4(mut bytes: [u8; 16]) -> String {
    bytes[6] = (bytes[6] & 0x0F) | 0x40;
    bytes[8] = (bytes[8] & 0x3F) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3],
        bytes[4],
        bytes[5],
        bytes[6],
        bytes[7],
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15],
    )
}
