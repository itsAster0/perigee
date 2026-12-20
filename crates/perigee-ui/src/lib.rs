//! The retained tree. It knows which changes are valid, and nothing about scripts, layout or
//! native controls.
//!
//! All changes go through a [`Txn`]. Committing one yields the shortest list of operations that
//! brings a renderer from the last committed tree to this one.

#![forbid(unsafe_code)]

mod ops;
mod owner;
mod snapshot;
mod transaction;
mod tree;

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

/// Fast non-cryptographic hasher for internal integer-keyed maps (`NodeId`, `OwnerId`).
#[derive(Default)]
pub(crate) struct FastHasher(u64);

impl Hasher for FastHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0.rotate_left(5) ^ u64::from(b)).wrapping_mul(0x517cc1b727220a95);
        }
    }

    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.0 = (self.0.rotate_left(5) ^ i).wrapping_mul(0x517cc1b727220a95);
    }
}

pub(crate) type FastMap<K, V> = HashMap<K, V, BuildHasherDefault<FastHasher>>;
pub(crate) type FastSet<K> = HashSet<K, BuildHasherDefault<FastHasher>>;

pub use transaction::Txn;
pub use tree::{Binding, SURFACE, Tree, UiFault, UiLimits};
