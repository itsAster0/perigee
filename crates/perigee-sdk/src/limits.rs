//! How much an app lets its scripts use, and the accounts that enforce it.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const KIB: usize = 1024;
const MIB: usize = 1024 * KIB;

/// The host sets these once. Every value is a maximum.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Heap ceilings of all contexts together.
    pub host_heap_bytes: usize,
    pub ui_contexts: usize,
    pub headless_contexts: usize,
    pub ui_heap_bytes: usize,
    pub headless_heap_bytes: usize,
    /// Waiting messages of one surface.
    pub surface_messages: usize,
    pub surface_bytes: usize,
    /// Waiting messages of one engine.
    pub engine_bytes: usize,
    /// Encoded batches that the renderers haven't taken yet.
    pub wire_bytes: usize,
    /// Batches that one renderer may have waiting. Later changes are merged instead.
    pub batches_in_flight: usize,
    /// How long a renderer may take over a snapshot that repairs it.
    pub repair_ms: u64,
    /// Repairs of one mount within a minute, before the host takes over.
    pub repairs_per_minute: usize,
    pub text_cache_entries: usize,
    pub text_cache_bytes: usize,
    pub workers: usize,
    pub workers_per_plugin: usize,
    /// One tree. Checked before a node is made.
    pub nodes: usize,
    pub depth: usize,
    /// Script time in one turn.
    pub turn_ms: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            host_heap_bytes: 32 * MIB,
            ui_contexts: 2,
            headless_contexts: 1,
            ui_heap_bytes: 12 * MIB,
            headless_heap_bytes: 8 * MIB,
            surface_messages: 64,
            surface_bytes: 256 * KIB,
            engine_bytes: MIB,
            wire_bytes: 2 * MIB,
            batches_in_flight: 2,
            repair_ms: 5_000,
            repairs_per_minute: 3,
            text_cache_entries: 1024,
            text_cache_bytes: 2 * MIB,
            workers: 4,
            workers_per_plugin: 2,
            nodes: 20_000,
            depth: 100,
            turn_ms: 250,
        }
    }
}

/// A setting that could never work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidLimit {
    pub name: &'static str,
    pub why: &'static str,
}

impl fmt::Display for InvalidLimit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "limit `{}` {}", self.name, self.why)
    }
}

impl std::error::Error for InvalidLimit {}

impl Limits {
    pub fn validate(&self) -> Result<(), InvalidLimit> {
        let sizes = [
            ("host_heap_bytes", self.host_heap_bytes),
            ("ui_contexts", self.ui_contexts),
            ("ui_heap_bytes", self.ui_heap_bytes),
            ("headless_heap_bytes", self.headless_heap_bytes),
            ("surface_messages", self.surface_messages),
            ("surface_bytes", self.surface_bytes),
            ("engine_bytes", self.engine_bytes),
            ("wire_bytes", self.wire_bytes),
            ("batches_in_flight", self.batches_in_flight),
            (
                "repair_ms",
                usize::try_from(self.repair_ms).unwrap_or(usize::MAX),
            ),
            ("repairs_per_minute", self.repairs_per_minute),
            ("text_cache_entries", self.text_cache_entries),
            ("text_cache_bytes", self.text_cache_bytes),
            ("workers", self.workers),
            ("workers_per_plugin", self.workers_per_plugin),
            ("nodes", self.nodes),
            ("depth", self.depth),
            (
                "turn_ms",
                usize::try_from(self.turn_ms).unwrap_or(usize::MAX),
            ),
        ];
        for (name, value) in sizes {
            if value == 0 {
                return Err(InvalidLimit {
                    name,
                    why: "is zero",
                });
            }
            // Sums and products of limits below this can't overflow.
            if value > isize::MAX as usize / KIB {
                return Err(InvalidLimit {
                    name,
                    why: "is too large",
                });
            }
        }
        let inside = [
            ("ui_heap_bytes", self.ui_heap_bytes, self.host_heap_bytes),
            (
                "headless_heap_bytes",
                self.headless_heap_bytes,
                self.host_heap_bytes,
            ),
            ("surface_bytes", self.surface_bytes, self.engine_bytes),
            ("workers_per_plugin", self.workers_per_plugin, self.workers),
        ];
        match inside.iter().find(|(_, part, whole)| part > whole) {
            Some((name, ..)) => Err(InvalidLimit {
                name,
                why: "is larger than what contains it",
            }),
            None => Ok(()),
        }
    }
}

/// An account with a ceiling. Clones share it. Every reservation also counts against the
/// account it was split from.
#[derive(Clone, Debug)]
pub struct Pool(Arc<Account>);

#[derive(Debug)]
struct Account {
    limit: usize,
    used: AtomicUsize,
    peak: AtomicUsize,
    refused: AtomicUsize,
    parent: Option<Pool>,
}

/// Nothing was reserved anywhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Full;

impl fmt::Display for Full {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("over the limit")
    }
}

impl std::error::Error for Full {}

/// Returns its amount when dropped, exactly once.
#[derive(Debug)]
pub struct Reservation {
    pool: Pool,
    amount: usize,
}

impl Pool {
    pub fn new(limit: usize) -> Self {
        Self::with_parent(limit, None)
    }

    /// A smaller account inside this one.
    pub fn split(&self, limit: usize) -> Self {
        Self::with_parent(limit, Some(self.clone()))
    }

    fn with_parent(limit: usize, parent: Option<Self>) -> Self {
        Self(Arc::new(Account {
            limit,
            used: AtomicUsize::new(0),
            peak: AtomicUsize::new(0),
            refused: AtomicUsize::new(0),
            parent,
        }))
    }

    /// Ask before allocating, not after.
    pub fn reserve(&self, amount: usize) -> Result<Reservation, Full> {
        self.take(amount)?;
        Ok(Reservation {
            pool: self.clone(),
            amount,
        })
    }

    fn take(&self, amount: usize) -> Result<(), Full> {
        let account = &*self.0;
        let add = |used: usize| used.checked_add(amount).filter(|sum| *sum <= account.limit);
        let taken = account
            .used
            .try_update(Ordering::AcqRel, Ordering::Acquire, add);
        let Ok(before) = taken else {
            account.refused.fetch_add(1, Ordering::Relaxed);
            return Err(Full);
        };
        if let Some(parent) = &account.parent
            && parent.take(amount).is_err()
        {
            account.used.fetch_sub(amount, Ordering::AcqRel);
            account.refused.fetch_add(1, Ordering::Relaxed);
            return Err(Full);
        }
        account.peak.fetch_max(before + amount, Ordering::Relaxed);
        Ok(())
    }

    fn give_back(&self, amount: usize) {
        self.0.used.fetch_sub(amount, Ordering::AcqRel);
        if let Some(parent) = &self.0.parent {
            parent.give_back(amount);
        }
    }

    pub fn limit(&self) -> usize {
        self.0.limit
    }

    pub fn used(&self) -> usize {
        self.0.used.load(Ordering::Acquire)
    }

    pub fn peak(&self) -> usize {
        self.0.peak.load(Ordering::Relaxed)
    }

    pub fn refused(&self) -> usize {
        self.0.refused.load(Ordering::Relaxed)
    }
}

impl Reservation {
    pub fn amount(&self) -> usize {
        self.amount
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        self.pool.give_back(self.amount);
    }
}
