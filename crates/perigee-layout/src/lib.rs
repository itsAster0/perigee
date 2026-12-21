//! Layout over the retained tree. The only crate that uses Taffy.
//!
//! Everything is in physical pixels. `x` counts from the start edge in both layout directions, so
//! the renderer mirrors a finished layout and nothing is computed twice.

#![forbid(unsafe_code)]

mod cache;
mod measure;
mod snap;
mod style;
mod tree;

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::Arc;

/// Fast non-cryptographic hasher for internal integer-keyed layout maps.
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

use perigee_types::text::{MeasureError, MetricsKey};
use perigee_types::{MeasureRev, NodeId};

pub use cache::CacheLimits;
pub use tree::Layout;

/// Largest pixel dimension accepted in an island measurement report.
pub const MAX_ISLAND_PX: i32 = 1_000_000;

/// Nothing from the failed update may be shown. The tree stays usable, and the next `apply` goes
/// on from there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayoutFault {
    /// The second pass changed the width of some text again.
    NoConvergence,
    Measure {
        node: NodeId,
        error: MeasureError,
    },
    /// The host published no size under this name.
    MissingMetric {
        node: NodeId,
        metric: String,
    },
    /// This island has no estimate, and native hasn't reported its size yet.
    AwaitingIsland(NodeId),
    OutOfRange,
    /// The changes don't fit this tree.
    UnknownNode(NodeId),
}

impl fmt::Display for LayoutFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoConvergence => f.write_str("layout didn't settle in two passes"),
            Self::Measure { node, error } => write!(f, "node {}: {error}", node.0),
            Self::MissingMetric { node, metric } => {
                write!(f, "node {}: the host has no metric `{metric}`", node.0)
            }
            Self::AwaitingIsland(node) => write!(f, "node {} has no size yet", node.0),
            Self::OutOfRange => f.write_str("a position is out of range"),
            Self::UnknownNode(node) => write!(f, "node {} isn't in the layout", node.0),
        }
    }
}

impl std::error::Error for LayoutFault {}

/// What may be on screen while there is no new layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recovery {
    /// The frame from before the fault, with its actions disabled.
    KeepFrame,
    NativeFallback,
}

/// The size of an island, as native laid it out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IslandReport {
    pub node: NodeId,
    /// Must match the island's engine-issued measurement revision.
    pub measure_rev: MeasureRev,
    /// Counts up per island and measurement revision.
    pub seq: u64,
    /// What the island was laid out with. A report from before a font or provider change is stale.
    pub key: Arc<MetricsKey>,
    pub size_px: (i32, i32),
}

/// Result of offering an [`IslandReport`] to [`Layout`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IslandOutcome {
    /// Stale identity, reordered sequence, non-island node, or out-of-range dimensions.
    Rejected,
    /// Accepted, but the island's effective geometry did not change; no relayout is needed.
    Unchanged,
    /// Accepted and geometry changed; layout must run.
    Changed,
}

/// Counters since the start. They explain the cost of a turn and never change its result.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Layout passes over the tree.
    pub passes: u64,
    /// Sizes asked of texts and controls.
    pub leaves: u64,
    /// Texts that the cache didn't know.
    pub port_calls: u64,
}
