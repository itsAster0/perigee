//! How much an app lets its scripts use, and the accounts that enforce it.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

const KIB: usize = 1024;
const MIB: usize = 1024 * KIB;

/// Per-plugin ceilings inside the host's shared plugin budgets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PluginLimits {
    pub slots: usize,
    /// Maximum number of extra `PendingWork::Worker` calls that may wait in a bounded FIFO queue
    /// for this plugin when execution slots are busy (`0` = fail fast with `FaultCode::Limit`).
    pub queued_workers: usize,
    pub pending_bytes: usize,
    pub subscriptions: usize,
}

impl Default for PluginLimits {
    fn default() -> Self {
        Self {
            slots: 2,
            queued_workers: 0,
            pending_bytes: 12 * MIB,
            subscriptions: 16,
        }
    }
}

/// The host sets these once, when it starts. Every value is a maximum.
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
    /// Default bounded per-plugin FIFO wait queue depth for `PendingWork::Worker` calls when
    /// slots are saturated (`0` = fail fast with `FaultCode::Limit`). Overridable per plugin via
    /// [`PluginLimits::queued_workers`].
    pub worker_queue_per_plugin: usize,
    /// Shared payload byte budget across all plugin tasks and stream buffers. A running call holds
    /// room for its largest result, including the storage of lists and records.
    pub pending_bytes: usize,
    /// Shared active subscription ceiling across all plugins.
    pub subscriptions: usize,
    /// Live opaque controller handles per execution context.
    pub handles_per_context: usize,
    /// Per-plugin overrides keyed by qualified plugin ID.
    pub plugins: BTreeMap<String, PluginLimits>,
    /// One tree. Checked before a node is made.
    pub nodes: usize,
    pub depth: usize,
    /// CPU time that a script may use in one turn. Waiting for the CPU doesn't count.
    pub turn_ms: u64,
    /// How long one turn may last in all, for a script that is blocked or gets no CPU time. At
    /// least `turn_ms`.
    pub turn_elapsed_ms: u64,
    /// CPU time allowed for the initial mount turn (a shell mounting multiple screens/pages on a
    /// slow device needs more headroom than steady-state event turns).
    pub first_turn_ms: u64,
    /// Wall-clock ceiling for the initial mount turn. At least `first_turn_ms`.
    pub first_turn_elapsed_ms: u64,
    /// Changes the four limits of a turn while engines run.
    pub live_turns: LiveTurns,
}

/// How long scripts may run, as [`Limits`] describes each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TurnTimes {
    pub turn_ms: u64,
    pub turn_elapsed_ms: u64,
    pub first_turn_ms: u64,
    pub first_turn_elapsed_ms: u64,
}

/// Lets a host change [`TurnTimes`] while engines run. Clones share it, also those within cloned
/// [`Limits`]. Contexts look at it between turns, so a turn never sees half a change.
#[derive(Clone, Debug, Default)]
pub struct LiveTurns(Arc<LiveTimes>);

#[derive(Debug, Default)]
struct LiveTimes {
    revision: AtomicU64,
    times: Mutex<Option<TurnTimes>>,
}

impl LiveTurns {
    /// Counts from the next turn of every context on.
    pub fn set(&self, times: TurnTimes) -> Result<(), InvalidLimit> {
        times.validate()?;
        *self.0.times.lock().unwrap_or_else(PoisonError::into_inner) = Some(times);
        self.0.revision.fetch_add(1, Ordering::Release);
        Ok(())
    }

    /// Grows with each change. Cheap enough to read before every turn.
    pub fn revision(&self) -> u64 {
        self.0.revision.load(Ordering::Acquire)
    }
}

/// It is a way to change limits and not one of them.
impl PartialEq for LiveTurns {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for LiveTurns {}

impl TurnTimes {
    fn validate(self) -> Result<(), InvalidLimit> {
        let turns = [
            ("turn_ms", self.turn_ms, Limits::MAX_TURN_MS),
            (
                "turn_elapsed_ms",
                self.turn_elapsed_ms,
                Limits::MAX_TURN_ELAPSED_MS,
            ),
            ("first_turn_ms", self.first_turn_ms, Limits::MAX_TURN_MS),
            (
                "first_turn_elapsed_ms",
                self.first_turn_elapsed_ms,
                Limits::MAX_TURN_ELAPSED_MS,
            ),
        ];
        for (name, value, most) in turns {
            let why = match value {
                0 => "is zero",
                _ if value > most => "is too large",
                _ => continue,
            };
            return Err(InvalidLimit { name, why });
        }
        if self.turn_elapsed_ms < self.turn_ms {
            return Err(InvalidLimit {
                name: "turn_elapsed_ms",
                why: "is shorter than turn_ms",
            });
        }
        if self.first_turn_elapsed_ms < self.first_turn_ms {
            return Err(InvalidLimit {
                name: "first_turn_elapsed_ms",
                why: "is shorter than first_turn_ms",
            });
        }
        Ok(())
    }
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            host_heap_bytes: 64 * MIB,
            ui_contexts: 2,
            headless_contexts: 1,
            ui_heap_bytes: 24 * MIB,
            headless_heap_bytes: 16 * MIB,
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
            worker_queue_per_plugin: 0,
            pending_bytes: 16 * MIB,
            subscriptions: 64,
            handles_per_context: 64,
            plugins: BTreeMap::new(),
            nodes: 20_000,
            depth: 100,
            turn_ms: 250,
            turn_elapsed_ms: 2_000,
            first_turn_ms: 1_000,
            first_turn_elapsed_ms: 5_000,
            live_turns: LiveTurns::default(),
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

/// Lists the limits of `Limits` that are one number, so that each has its name in one place.
macro_rules! named {
    ($($name:ident)*) => {
        /// Every limit that is one number. [`Limits::set`] also takes those of a plugin, such as
        /// `plugins.@perigee/http.slots`.
        pub const NAMES: &'static [&'static str] = &[$(stringify!($name)),*];

        /// Changes one limit by its name, as a settings file has it. Returns whether there is
        /// such a limit. Call [`validate`](Self::validate) once all are set.
        #[must_use]
        pub fn set(&mut self, name: &str, value: u64) -> bool {
            if let Some(path) = name.strip_prefix("plugins.") {
                return self.set_plugin(path, value);
            }
            match name {
                $(stringify!($name) => set_number(&mut self.$name, value),)*
                _ => return false,
            }
            true
        }
    };
}

/// Too large a number becomes the largest, which `validate` refuses.
fn set_number<T: TryFrom<u64> + TryFrom<usize>>(into: &mut T, value: u64) {
    if let Some(value) = T::try_from(value)
        .ok()
        .or_else(|| T::try_from(usize::MAX).ok())
    {
        *into = value;
    }
}

impl Limits {
    named! {
        host_heap_bytes ui_contexts headless_contexts ui_heap_bytes headless_heap_bytes
        surface_messages surface_bytes engine_bytes wire_bytes batches_in_flight repair_ms
        repairs_per_minute text_cache_entries text_cache_bytes workers workers_per_plugin
        worker_queue_per_plugin pending_bytes subscriptions handles_per_context nodes depth
        turn_ms turn_elapsed_ms first_turn_ms first_turn_elapsed_ms
    }

    fn set_plugin(&mut self, path: &str, value: u64) -> bool {
        let Some((plugin, name)) = path
            .rsplit_once('.')
            .filter(|(plugin, _)| !plugin.is_empty())
        else {
            return false;
        };
        let mut limits = self.plugin_limits(plugin);
        match name {
            "slots" => set_number(&mut limits.slots, value),
            "queued_workers" => set_number(&mut limits.queued_workers, value),
            "pending_bytes" => set_number(&mut limits.pending_bytes, value),
            "subscriptions" => set_number(&mut limits.subscriptions, value),
            _ => return false,
        }
        self.plugins.insert(plugin.to_owned(), limits);
        true
    }

    /// A stuck script holds up every screen of its engine, so no host can wait longer than this.
    pub const MAX_TURN_MS: u64 = 5_000;
    pub const MAX_TURN_ELAPSED_MS: u64 = 30_000;

    /// The limits of a turn that count now.
    pub fn turn_times(&self) -> TurnTimes {
        let live = self.live_turns.0.times.lock();
        live.unwrap_or_else(PoisonError::into_inner)
            .unwrap_or_else(|| self.own_turn_times())
    }

    /// Those in the fields, whatever was set since.
    pub fn own_turn_times(&self) -> TurnTimes {
        TurnTimes {
            turn_ms: self.turn_ms,
            turn_elapsed_ms: self.turn_elapsed_ms,
            first_turn_ms: self.first_turn_ms,
            first_turn_elapsed_ms: self.first_turn_elapsed_ms,
        }
    }

    /// Returns the configured limits for `plugin`, or the host-clamped defaults.
    pub fn plugin_limits(&self, plugin: &str) -> PluginLimits {
        if let Some(&configured) = self.plugins.get(plugin) {
            return configured;
        }
        let defaults = PluginLimits::default();
        PluginLimits {
            slots: self.workers_per_plugin,
            queued_workers: self.worker_queue_per_plugin,
            pending_bytes: defaults.pending_bytes.min(self.pending_bytes),
            subscriptions: defaults.subscriptions.min(self.subscriptions),
        }
    }

    pub fn validate(&self) -> Result<(), InvalidLimit> {
        let check_bound = |name: &'static str, value: usize| -> Result<(), InvalidLimit> {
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
            Ok(())
        };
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
            ("pending_bytes", self.pending_bytes),
            ("subscriptions", self.subscriptions),
            ("handles_per_context", self.handles_per_context),
            ("nodes", self.nodes),
            ("depth", self.depth),
        ];
        for (name, value) in sizes {
            check_bound(name, value)?;
        }
        self.own_turn_times().validate()?;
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
        if let Some((name, ..)) = inside.iter().find(|(_, part, whole)| part > whole) {
            return Err(InvalidLimit {
                name,
                why: "is larger than what contains it",
            });
        }
        if self.worker_queue_per_plugin > isize::MAX as usize / KIB {
            return Err(InvalidLimit {
                name: "worker_queue_per_plugin",
                why: "is too large",
            });
        }
        for (plugin, limits) in &self.plugins {
            if plugin.is_empty() {
                return Err(InvalidLimit {
                    name: "plugins",
                    why: "has an empty plugin ID",
                });
            }
            check_bound("plugins.slots", limits.slots)?;
            if limits.queued_workers > isize::MAX as usize / KIB {
                return Err(InvalidLimit {
                    name: "plugins.queued_workers",
                    why: "is too large",
                });
            }
            check_bound("plugins.pending_bytes", limits.pending_bytes)?;
            check_bound("plugins.subscriptions", limits.subscriptions)?;
            let plugin_inside = [
                ("plugins.slots", limits.slots, self.workers),
                (
                    "plugins.pending_bytes",
                    limits.pending_bytes,
                    self.pending_bytes,
                ),
                (
                    "plugins.subscriptions",
                    limits.subscriptions,
                    self.subscriptions,
                ),
            ];
            if let Some((name, ..)) = plugin_inside.iter().find(|(_, part, whole)| part > whole) {
                return Err(InvalidLimit {
                    name,
                    why: "is larger than what contains it",
                });
            }
        }
        Ok(())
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

    /// Accounts for memory that already exists, even past the ceiling. New reservations then fail
    /// until enough is released. Use `reserve` when refusing is still possible.
    pub fn charge(&self, amount: usize) -> Reservation {
        self.add(amount);
        Reservation {
            pool: self.clone(),
            amount,
        }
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

    fn add(&self, amount: usize) {
        let before = self.0.used.fetch_add(amount, Ordering::AcqRel);
        self.0
            .peak
            .fetch_max(before.saturating_add(amount), Ordering::Relaxed);
        if let Some(parent) = &self.0.parent {
            parent.add(amount);
        }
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

    /// Resizes this reservation in place. If growing fails, the previous reservation stays intact.
    pub fn resize(&mut self, amount: usize) -> Result<(), Full> {
        if amount > self.amount {
            self.pool.take(amount - self.amount)?;
        } else if amount < self.amount {
            self.pool.give_back(self.amount - amount);
        }
        self.amount = amount;
        Ok(())
    }

    /// Charges memory that already exists, even past the ceiling. New reservations then fail until
    /// enough is released. Use `resize` when refusing is still possible.
    pub fn charge(&mut self, amount: usize) {
        if amount > self.amount {
            self.pool.add(amount - self.amount);
        } else {
            self.pool.give_back(self.amount - amount);
        }
        self.amount = amount;
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        self.pool.give_back(self.amount);
    }
}
