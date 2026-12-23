//! Owner-bound subscriptions (`State` and `Ordered`) with bounded buffering, snapshot coalescing,
//! patch base-version verification, ordered overflow handling and exactly-once cancellation.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ops::Bound;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use perigee_sdk::limits::{Full, Pool, Reservation};
use perigee_sdk::{
    CancelFlag, StreamControl, StreamSendError, StreamSender, StreamSink, StreamUpdate,
    Subscription,
};
use perigee_types::error::{FaultCode, Phase, safe_panic_message};
use perigee_types::{
    ContextGen, Fault, GrantEpoch, ModuleFault, ModuleLimits, OwnerId, SessionGen, StreamId,
    StreamMode, Value,
};
use perigee_vm::{HostError, StreamEvent};

use crate::engine::{Account, PluginBudgets};
use crate::observer::Observers;
use crate::queue::weight;
use crate::tick::Wakeup;

/// Snapshot of stream accounting for one engine.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StreamStats {
    pub active_streams: usize,
    pub buffered_bytes: Account,
    pub cancelled_streams: usize,
    pub overflowed_streams: usize,
}

/// Engine-wide shared stream accounting and wakeup handle.
pub(crate) struct StreamHub {
    budgets: Arc<PluginBudgets>,
    buffered_bytes: Pool,
    active_streams: Arc<AtomicUsize>,
    cancelled_streams: Arc<AtomicUsize>,
    overflowed_streams: Arc<AtomicUsize>,
    freed: Arc<Freed>,
    wakeup: Arc<Wakeup>,
}

impl StreamHub {
    pub fn new(budgets: Arc<PluginBudgets>, wakeup: Arc<Wakeup>) -> Self {
        let buffered_bytes = Pool::new(budgets.pending_bytes().limit());
        Self {
            budgets,
            buffered_bytes,
            active_streams: Arc::new(AtomicUsize::new(0)),
            cancelled_streams: Arc::new(AtomicUsize::new(0)),
            overflowed_streams: Arc::new(AtomicUsize::new(0)),
            freed: Arc::default(),
            wakeup,
        }
    }

    pub fn stats(&self) -> StreamStats {
        StreamStats {
            active_streams: self.active_streams.load(Ordering::Acquire),
            buffered_bytes: (&self.buffered_bytes).into(),
            cancelled_streams: self.cancelled_streams.load(Ordering::Relaxed),
            overflowed_streams: self.overflowed_streams.load(Ordering::Relaxed),
        }
    }
}

/// Wakes producers that wait for room. All streams of an engine share it, because they share the
/// budgets of their plugins too.
#[derive(Default)]
struct Freed {
    times: Mutex<u64>,
    changed: Condvar,
}

impl Freed {
    /// Other work of the plugin or the host may give back bytes without a call to `notify`.
    const RECHECK: Duration = Duration::from_millis(250);

    fn notify(&self) {
        let mut times = lock(&self.times);
        *times = times.wrapping_add(1);
        drop(times);
        self.changed.notify_all();
    }

    /// Look at this before trying, so that room which comes back in between ends the wait.
    fn times(&self) -> u64 {
        *lock(&self.times)
    }

    fn wait(&self, seen: u64) {
        let wait =
            (self.changed).wait_timeout_while(lock(&self.times), Self::RECHECK, |now| *now == seen);
        drop(wait);
    }
}

/// Goes last in a [`StreamRoom`], so that the bytes are back before anybody looks.
struct NotifyFreed(Arc<Freed>);

impl Drop for NotifyFreed {
    fn drop(&mut self) {
        self.0.notify();
    }
}

/// Reserves bytes against the stream/plugin/host `pending_bytes` hierarchy and mirrors the
/// stream-only charge into [`StreamHub::buffered_bytes`].
///
/// `hub` drops before `plugin` so `hub.used() <= host.pending_bytes.used()` holds at every instant.
struct StreamRoom {
    hub: Reservation,
    plugin: Reservation,
    _freed: NotifyFreed,
}

impl StreamRoom {
    fn reserve(channel: &StreamChannel, size: usize) -> Result<Self, Full> {
        let plugin = channel.bytes.reserve(size)?;
        let hub = channel.hub_bytes.reserve(size)?;
        let _freed = NotifyFreed(channel.freed.clone());
        Ok(Self {
            hub,
            plugin,
            _freed,
        })
    }

    fn resize(&mut self, size: usize) -> Result<(), Full> {
        if size > self.plugin.amount() {
            self.plugin.resize(size)?;
            if self.hub.resize(size).is_err() {
                let _ = self.plugin.resize(self.hub.amount());
                return Err(Full);
            }
        } else if size < self.plugin.amount() {
            self.hub.resize(size)?;
            self.plugin.resize(size)?;
        }
        Ok(())
    }
}

/// Updates that one [`StreamTable::drain`] hands out. The rest stay in their own bounded buffers.
const EVENTS_PER_DRAIN: usize = 8;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

struct StateBuffer {
    known_version: Option<u64>,
    pending_snapshot: Option<(u64, Value)>,
    snapshot_room: Option<StreamRoom>,
    pending_patches: VecDeque<(u64, u64, Value, StreamRoom)>,
    pending_refresh_error: Option<ModuleFault>,
    producer_closed: Option<Option<ModuleFault>>,
    needs_snapshot_resync: bool,
}

impl StateBuffer {
    fn new(initial_version: Option<u64>) -> Self {
        Self {
            known_version: initial_version,
            pending_snapshot: None,
            snapshot_room: None,
            pending_patches: VecDeque::new(),
            pending_refresh_error: None,
            producer_closed: None,
            needs_snapshot_resync: false,
        }
    }

    fn tail_version(&self) -> Option<u64> {
        self.pending_patches
            .back()
            .map(|(_, version, _, _)| *version)
            .or_else(|| self.pending_snapshot.as_ref().map(|(version, _)| *version))
            .or(self.known_version)
    }

    fn clear(&mut self) {
        self.pending_snapshot = None;
        self.snapshot_room = None;
        self.pending_patches.clear();
        self.pending_refresh_error = None;
        self.producer_closed = None;
        self.needs_snapshot_resync = false;
    }

    fn has_pending(&self) -> bool {
        self.needs_snapshot_resync
            || self.pending_snapshot.is_some()
            || !self.pending_patches.is_empty()
            || self.pending_refresh_error.is_some()
            || self.producer_closed.is_some()
    }
}

struct OrderedBuffer {
    items: VecDeque<(Value, StreamRoom)>,
    producer_closed: Option<Option<ModuleFault>>,
    overflowed: bool,
}

impl OrderedBuffer {
    fn new() -> Self {
        Self {
            items: VecDeque::new(),
            producer_closed: None,
            overflowed: false,
        }
    }

    fn clear(&mut self) {
        self.items.clear();
        self.producer_closed = None;
        self.overflowed = false;
    }

    fn has_pending(&self) -> bool {
        !self.items.is_empty() || self.overflowed || self.producer_closed.is_some()
    }
}

enum StreamBuffer {
    State(StateBuffer),
    Ordered(OrderedBuffer),
}

/// Engine-side [`StreamSink`] backing one [`StreamSender`].
pub(crate) struct StreamChannel {
    limits: ModuleLimits,
    bytes: Pool,
    hub_bytes: Pool,
    /// More than this never fits, however long a producer waits.
    largest: usize,
    freed: Arc<Freed>,
    closed: AtomicBool,
    snapshot_requested: AtomicBool,
    wakeup: Arc<Wakeup>,
    buffer: Mutex<StreamBuffer>,
}

impl StreamChannel {
    fn new(
        mode: StreamMode,
        initial_version: Option<u64>,
        limits: ModuleLimits,
        pending_bytes: &Pool,
        hub: &StreamHub,
    ) -> Arc<Self> {
        let buffer = match mode {
            StreamMode::State => StreamBuffer::State(StateBuffer::new(initial_version)),
            StreamMode::Ordered => StreamBuffer::Ordered(OrderedBuffer::new()),
        };
        Arc::new(Self {
            limits,
            bytes: pending_bytes.split(limits.max_queue_bytes),
            hub_bytes: hub.buffered_bytes.clone(),
            largest: limits.max_queue_bytes.min(pending_bytes.limit()),
            freed: hub.freed.clone(),
            closed: AtomicBool::new(false),
            snapshot_requested: AtomicBool::new(false),
            wakeup: hub.wakeup.clone(),
            buffer: Mutex::new(buffer),
        })
    }

    /// Retires delivery rights immediately and releases every buffered byte reservation.
    fn close(&self) {
        self.closed.store(true, Ordering::Release);
        let mut buffer = lock(&self.buffer);
        match &mut *buffer {
            StreamBuffer::State(state) => state.clear(),
            StreamBuffer::Ordered(ordered) => ordered.clear(),
        }
        drop(buffer);
        self.freed.notify();
    }

    fn mark_snapshot_requested(&self) {
        self.snapshot_requested.store(true, Ordering::Release);
    }

    fn has_pending(&self) -> bool {
        let buffer = lock(&self.buffer);
        match &*buffer {
            StreamBuffer::State(state) => state.has_pending(),
            StreamBuffer::Ordered(ordered) => ordered.has_pending(),
        }
    }

    fn validate_value(&self, value: &Value) -> Result<usize, StreamSendError> {
        self.limits
            .result_value_limits()
            .check(value)
            .map_err(|_| StreamSendError::TooLarge)?;
        let size = weight(value);
        if size > self.limits.max_queue_bytes {
            return Err(StreamSendError::TooLarge);
        }
        Ok(size)
    }

    /// Takes the next update. Its bytes stay charged until the returned rooms drop.
    fn pop(&self) -> Popped {
        let mut buffer = lock(&self.buffer);
        let mut popped = Popped::default();
        match &mut *buffer {
            StreamBuffer::State(state) => {
                popped.request_snapshot = std::mem::take(&mut state.needs_snapshot_resync);
                if let Some((version, value)) = state.pending_snapshot.take() {
                    popped.rooms.extend(state.snapshot_room.take());
                    state.known_version = Some(version);
                    popped.event =
                        Some(PoppedEvent::State(StreamEvent::Snapshot { version, value }));
                    return popped;
                }
                if let Some((base, version, value, room)) = state.pending_patches.pop_front() {
                    if state.known_version == Some(base) {
                        state.known_version = Some(version);
                        popped.rooms.push(room);
                        popped.event = Some(PoppedEvent::State(StreamEvent::Patch {
                            base,
                            version,
                            value,
                        }));
                        return popped;
                    }
                    state.pending_patches.clear();
                    self.snapshot_requested.store(true, Ordering::Release);
                    popped.request_snapshot = true;
                }
                if let Some(fault) = state.pending_refresh_error.take() {
                    popped.event = Some(PoppedEvent::RefreshError(fault));
                } else if let Some(closed) = state.producer_closed.take() {
                    popped.event = Some(PoppedEvent::ProducerClosed(closed));
                }
            }
            StreamBuffer::Ordered(ordered) => {
                if !ordered.items.is_empty() {
                    let (values, rooms) = ordered.items.drain(..).unzip();
                    popped.rooms = rooms;
                    popped.event = Some(PoppedEvent::State(StreamEvent::Items(values)));
                } else if std::mem::take(&mut ordered.overflowed) {
                    popped.event = Some(PoppedEvent::Overflow);
                } else if let Some(closed) = ordered.producer_closed.take() {
                    popped.event = Some(PoppedEvent::ProducerClosed(closed));
                }
            }
        }
        popped
    }
}

impl StreamSink for StreamChannel {
    fn try_send(&self, update: StreamUpdate) -> Result<(), StreamSendError> {
        if self.closed.load(Ordering::Acquire) {
            return Err(StreamSendError::Closed);
        }
        let mut buffer = lock(&self.buffer);
        if self.closed.load(Ordering::Acquire) {
            return Err(StreamSendError::Closed);
        }
        match (&mut *buffer, update) {
            (StreamBuffer::State(state), StreamUpdate::Snapshot { version, value }) => {
                let size = self.validate_value(&value)?;
                // Discard obsolete patches first so their reservations free space in this stream's
                // bounded slot before replacing the snapshot reservation.
                let had_patches = !state.pending_patches.is_empty();
                state.pending_patches.clear();
                let waiting = (state.snapshot_room.as_ref()).map_or(0, |room| room.plugin.amount());
                // The script is still reading an earlier update of this stream.
                let delivering = self.bytes.used() > waiting;
                let reserved = match state.snapshot_room.as_mut() {
                    Some(room) => room.resize(size),
                    None => StreamRoom::reserve(self, size).map(|room| {
                        state.snapshot_room = Some(room);
                    }),
                };
                if reserved.is_err() {
                    // Room comes back by itself after that delivery, so ask for the state again.
                    if had_patches || delivering {
                        state.needs_snapshot_resync = true;
                        self.snapshot_requested.store(true, Ordering::Release);
                        drop(buffer);
                        self.wakeup.notify();
                    }
                    return Err(StreamSendError::Full);
                }
                state.pending_snapshot = Some((version, value));
                state.pending_refresh_error = None;
                state.needs_snapshot_resync = false;
                self.snapshot_requested.store(false, Ordering::Release);
                drop(buffer);
                self.wakeup.notify();
                Ok(())
            }
            (
                StreamBuffer::State(state),
                StreamUpdate::Patch {
                    base,
                    version,
                    value,
                },
            ) => {
                let size = self.validate_value(&value)?;
                if !state.needs_snapshot_resync
                    && state.tail_version() == Some(base)
                    && state.pending_patches.len() < self.limits.max_queue_items
                    && let Ok(room) = StreamRoom::reserve(self, size)
                {
                    state
                        .pending_patches
                        .push_back((base, version, value, room));
                    drop(buffer);
                    self.wakeup.notify();
                    return Ok(());
                }
                // Base mismatch or patch buffer full: discard stale patch chain and ask producer
                // for a fresh full snapshot instead of delivering a broken incremental patch.
                state.pending_patches.clear();
                state.needs_snapshot_resync = true;
                self.snapshot_requested.store(true, Ordering::Release);
                drop(buffer);
                self.wakeup.notify();
                Ok(())
            }
            (StreamBuffer::State(state), StreamUpdate::RefreshError(fault)) => {
                state.pending_refresh_error = Some(fault);
                drop(buffer);
                self.wakeup.notify();
                Ok(())
            }
            (StreamBuffer::State(state), StreamUpdate::Closed(fault)) => {
                state.producer_closed = Some(fault);
                self.closed.store(true, Ordering::Release);
                drop(buffer);
                self.wakeup.notify();
                Ok(())
            }
            (StreamBuffer::State(_), StreamUpdate::Item(_) | StreamUpdate::Items(_)) => {
                Err(StreamSendError::TooLarge)
            }
            (StreamBuffer::Ordered(ordered), StreamUpdate::Item(value)) => {
                let size = self.validate_value(&value)?;
                if ordered.items.len() >= self.limits.max_queue_items {
                    ordered.overflowed = true;
                    self.closed.store(true, Ordering::Release);
                    drop(buffer);
                    self.wakeup.notify();
                    return Err(StreamSendError::Full);
                }
                let Ok(room) = StreamRoom::reserve(self, size) else {
                    ordered.overflowed = true;
                    self.closed.store(true, Ordering::Release);
                    drop(buffer);
                    self.wakeup.notify();
                    return Err(StreamSendError::Full);
                };
                ordered.items.push_back((value, room));
                drop(buffer);
                self.wakeup.notify();
                Ok(())
            }
            (StreamBuffer::Ordered(ordered), StreamUpdate::Items(values)) => {
                if values.is_empty() {
                    return Ok(());
                }
                let mut sizes = Vec::with_capacity(values.len());
                for value in &values {
                    sizes.push(self.validate_value(value)?);
                }
                if ordered.items.len().saturating_add(values.len()) > self.limits.max_queue_items {
                    ordered.overflowed = true;
                    self.closed.store(true, Ordering::Release);
                    drop(buffer);
                    self.wakeup.notify();
                    return Err(StreamSendError::Full);
                }
                let mut rooms = Vec::with_capacity(values.len());
                for size in sizes {
                    match StreamRoom::reserve(self, size) {
                        Ok(room) => rooms.push(room),
                        Err(_) => {
                            drop(rooms);
                            ordered.overflowed = true;
                            self.closed.store(true, Ordering::Release);
                            drop(buffer);
                            self.wakeup.notify();
                            return Err(StreamSendError::Full);
                        }
                    }
                }
                for (value, room) in values.into_iter().zip(rooms) {
                    ordered.items.push_back((value, room));
                }
                drop(buffer);
                self.wakeup.notify();
                Ok(())
            }
            (StreamBuffer::Ordered(ordered), StreamUpdate::Closed(fault)) => {
                ordered.producer_closed = Some(fault);
                self.closed.store(true, Ordering::Release);
                drop(buffer);
                self.wakeup.notify();
                Ok(())
            }
            (
                StreamBuffer::Ordered(_),
                StreamUpdate::Snapshot { .. }
                | StreamUpdate::Patch { .. }
                | StreamUpdate::RefreshError(_),
            ) => Err(StreamSendError::TooLarge),
        }
    }

    fn send_blocking(&self, update: StreamUpdate) -> Result<(), StreamSendError> {
        let StreamUpdate::Item(value) = update else {
            return self.try_send(update);
        };
        let size = self.validate_value(&value)?;
        if size > self.largest {
            return Err(StreamSendError::TooLarge);
        }
        loop {
            let seen = self.freed.times();
            {
                let mut buffer = lock(&self.buffer);
                if self.closed.load(Ordering::Acquire) {
                    return Err(StreamSendError::Closed);
                }
                let StreamBuffer::Ordered(ordered) = &mut *buffer else {
                    return Err(StreamSendError::TooLarge);
                };
                if ordered.items.len() < self.limits.max_queue_items
                    && let Ok(room) = StreamRoom::reserve(self, size)
                {
                    ordered.items.push_back((value, room));
                    drop(buffer);
                    self.wakeup.notify();
                    return Ok(());
                }
            }
            self.freed.wait(seen);
        }
    }

    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    fn snapshot_requested(&self) -> bool {
        self.snapshot_requested.load(Ordering::Acquire)
    }

    fn take_snapshot_request(&self) -> bool {
        self.snapshot_requested.swap(false, Ordering::AcqRel)
    }
}

enum PoppedEvent {
    State(StreamEvent),
    RefreshError(ModuleFault),
    ProducerClosed(Option<ModuleFault>),
    Overflow,
}

#[derive(Default)]
struct Popped {
    event: Option<PoppedEvent>,
    rooms: Vec<StreamRoom>,
    request_snapshot: bool,
}

/// Metadata returned when a subscription opens cleanly.
pub(crate) struct OpenedStream {
    pub id: StreamId,
    pub mode: StreamMode,
    pub initial: Option<(u64, Value)>,
}

/// Ready-to-dispatch stream event validated for one live context, owner and session.
pub(crate) struct ReadyStreamEvent {
    pub stream: StreamId,
    pub owner: OwnerId,
    pub event: StreamEvent,
    /// Keeps the update charged until the script has consumed it.
    _rooms: Vec<StreamRoom>,
}

struct ActiveGuard {
    counter: Arc<AtomicUsize>,
}

impl ActiveGuard {
    fn new(counter: Arc<AtomicUsize>) -> Self {
        counter.fetch_add(1, Ordering::AcqRel);
        Self { counter }
    }
}

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::AcqRel);
    }
}

struct StreamEntry {
    owner: OwnerId,
    context: ContextGen,
    session: SessionGen,
    session_scoped: bool,
    grant_epoch: GrantEpoch,
    required_grants: Vec<String>,
    channel: Arc<StreamChannel>,
    cancel: CancelFlag,
    control: Option<Box<dyn StreamControl>>,
    cancelled_counter: Arc<AtomicUsize>,
    producer_ended: bool,
    _subscription: Reservation,
    _active: ActiveGuard,
}

impl StreamEntry {
    fn cancel_once(&mut self) {
        // Retire delivery rights BEFORE requesting producer cancellation.
        self.channel.close();
        self.cancel.cancel();
        if let Some(mut control) = self.control.take() {
            self.cancelled_counter.fetch_add(1, Ordering::Relaxed);
            if catch_unwind(AssertUnwindSafe(|| control.cancel())).is_err() {
                tracing::error!("a stream control panicked in cancel");
            }
        }
    }

    fn request_snapshot(&mut self) {
        self.channel.mark_snapshot_requested();
        if let Some(control) = self.control.as_mut()
            && catch_unwind(AssertUnwindSafe(|| control.request_snapshot())).is_err()
        {
            tracing::error!("a stream control panicked in request_snapshot");
        }
    }
}

impl Drop for StreamEntry {
    fn drop(&mut self) {
        if !self.producer_ended {
            self.cancel_once();
        } else {
            self.channel.close();
            self.control = None;
        }
    }
}

/// Per-context table of active owner-bound subscriptions.
pub(crate) struct StreamTable {
    context: ContextGen,
    next_id: u64,
    streams: BTreeMap<StreamId, StreamEntry>,
    /// The stream that was served last. The one after it is next.
    served: StreamId,
}

impl StreamTable {
    pub fn new(context: ContextGen) -> Self {
        Self {
            context,
            next_id: 0,
            streams: BTreeMap::new(),
            served: StreamId(0),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn open(
        &mut self,
        plugin: &str,
        owner: OwnerId,
        session: SessionGen,
        session_scoped: bool,
        grant_epoch: GrantEpoch,
        required_grants: Vec<String>,
        limits: ModuleLimits,
        cancel: CancelFlag,
        subscription: Subscription,
        hub: &StreamHub,
    ) -> Result<OpenedStream, HostError> {
        if hub.budgets.is_retired(plugin) {
            return Err(HostError::new(
                FaultCode::Unavailable,
                "plugin retired after panic",
            ));
        }
        let accounts = hub
            .budgets
            .plugin(plugin)
            .ok_or_else(|| HostError::new(FaultCode::Internal, "unknown plugin budget"))?;
        let subscription_room = accounts
            .subscriptions
            .reserve(1)
            .map_err(|_| HostError::new(FaultCode::Limit, "plugin subscription limit exhausted"))?;
        let next = self
            .next_id
            .checked_add(1)
            .ok_or_else(|| HostError::new(FaultCode::Limit, "too many streams"))?;
        self.next_id = next;
        let id = StreamId(next);

        let mode = subscription.mode;
        let initial = subscription.initial;
        let initial_version = initial.as_ref().map(|(version, _)| *version);
        let channel =
            StreamChannel::new(mode, initial_version, limits, &accounts.pending_bytes, hub);
        let sender = StreamSender::new(channel.clone());

        let connect = subscription.connect;
        let cancel_for_connect = cancel.clone();
        let control = match catch_unwind(AssertUnwindSafe(move || {
            connect(sender, cancel_for_connect)
        })) {
            Ok(control) => control,
            Err(_) => {
                channel.close();
                cancel.cancel();
                return Err(HostError::new(
                    FaultCode::Internal,
                    safe_panic_message(Phase::Subscription),
                ));
            }
        };

        let entry = StreamEntry {
            owner,
            context: self.context,
            session,
            session_scoped,
            grant_epoch,
            required_grants,
            channel,
            cancel,
            control: Some(control),
            cancelled_counter: hub.cancelled_streams.clone(),
            producer_ended: false,
            _subscription: subscription_room,
            _active: ActiveGuard::new(hub.active_streams.clone()),
        };
        self.streams.insert(id, entry);
        Ok(OpenedStream { id, mode, initial })
    }

    pub fn close_stream(&mut self, id: StreamId) {
        if let Some(mut entry) = self.streams.remove(&id) {
            entry.cancel_once();
        }
    }

    pub fn request_snapshot(&mut self, id: StreamId) {
        if let Some(entry) = self.streams.get_mut(&id) {
            entry.request_snapshot();
        }
    }

    /// Cancels and removes all subscriptions belonging to any of `owners`.
    pub fn release_owners(&mut self, owners: &[OwnerId]) {
        let doomed: Vec<StreamId> = self
            .streams
            .iter()
            .filter(|(_, entry)| owners.contains(&entry.owner))
            .map(|(id, _)| *id)
            .collect();
        for id in doomed {
            if let Some(mut entry) = self.streams.remove(&id) {
                entry.cancel_once();
            }
        }
    }

    /// Retires and cancels all session-scoped subscriptions bound to an old session while
    /// preserving independent non-session subscriptions.
    ///
    /// Returns visible `Closed(Some(Cancelled))` events for live owners so they observe the
    /// retirement cleanly.
    pub fn on_session_change(
        &mut self,
        new_session: SessionGen,
        owner_alive: impl Fn(OwnerId) -> bool,
        observers: &Observers,
        now_ms: u64,
    ) -> Vec<ReadyStreamEvent> {
        let doomed: Vec<StreamId> = self
            .streams
            .iter()
            .filter(|(_, entry)| entry.session_scoped && entry.session != new_session)
            .map(|(id, _)| *id)
            .collect();
        let mut closed_events = Vec::new();
        for id in doomed {
            if let Some(mut entry) = self.streams.remove(&id) {
                entry.cancel_once();
                if owner_alive(entry.owner) {
                    let (fault, _) = Fault::from_module(
                        ModuleFault::cancelled("session changed"),
                        Phase::Subscription,
                    );
                    observers.emit_fault(fault, now_ms);
                    closed_events.push(ReadyStreamEvent {
                        stream: id,
                        owner: entry.owner,
                        event: StreamEvent::Closed(Some(fault)),
                        _rooms: Vec::new(),
                    });
                }
            }
        }
        closed_events
    }

    /// Immediately retires delivery rights and cancels all streams whose required grants are no
    /// longer active. Returns the removed stream IDs so callers can drop any already-drained
    /// events without entering the VM.
    pub fn on_grants_changed(&mut self, active_grants: &BTreeSet<String>) -> BTreeSet<StreamId> {
        let doomed: Vec<StreamId> = self
            .streams
            .iter()
            .filter(|(_, entry)| {
                !entry
                    .required_grants
                    .iter()
                    .all(|grant| active_grants.contains(grant))
            })
            .map(|(id, _)| *id)
            .collect();
        let mut removed = BTreeSet::new();
        for id in doomed {
            if let Some(mut entry) = self.streams.remove(&id) {
                entry.cancel_once();
                removed.insert(id);
            }
        }
        removed
    }

    pub fn has_pending(&self) -> bool {
        self.streams
            .values()
            .any(|entry| entry.channel.has_pending())
    }

    /// Takes up to [`EVENTS_PER_DRAIN`] updates. See [`Self::next_ready`].
    pub fn drain(
        &mut self,
        current_session: SessionGen,
        active_grants: &BTreeSet<String>,
        owner_alive: impl Fn(OwnerId) -> bool,
        hub: &StreamHub,
        observers: &Observers,
        now_ms: u64,
    ) -> Vec<ReadyStreamEvent> {
        std::iter::from_fn(|| {
            self.next_ready(
                current_session,
                active_grants,
                &owner_alive,
                hub,
                observers,
                now_ms,
            )
        })
        .take(EVENTS_PER_DRAIN)
        .collect()
    }

    /// Takes the next update, one stream after the other. Validates `(ContextGen, OwnerId,
    /// StreamId, SessionGen)` and active grants before exposing it to the VM.
    ///
    /// A closed stream stays in the table until its last update is taken, so that a revocation
    /// still finds it. Visits each stream at most once.
    pub fn next_ready(
        &mut self,
        current_session: SessionGen,
        active_grants: &BTreeSet<String>,
        owner_alive: impl Fn(OwnerId) -> bool,
        hub: &StreamHub,
        observers: &Observers,
        now_ms: u64,
    ) -> Option<ReadyStreamEvent> {
        let after = (Bound::Excluded(self.served), Bound::Unbounded);
        let ids: Vec<StreamId> = (self.streams.range(after))
            .chain(self.streams.range(..=self.served))
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            let Some(entry) = self.streams.get_mut(&id) else {
                continue;
            };
            let _ = entry.grant_epoch;
            let grants_ok = entry
                .required_grants
                .iter()
                .all(|grant| active_grants.contains(grant));
            let valid = entry.context == self.context
                && grants_ok
                && owner_alive(entry.owner)
                && (!entry.session_scoped || entry.session == current_session);
            if !valid {
                self.close_stream(id);
                continue;
            }
            let popped = entry.channel.pop();
            let ended = matches!(
                popped.event,
                Some(PoppedEvent::ProducerClosed(_) | PoppedEvent::Overflow)
            );
            if popped.request_snapshot && !ended {
                entry.request_snapshot();
            }
            let Some(event) = popped.event else {
                continue;
            };
            let report = |mf: ModuleFault| {
                let (fault, _) = Fault::from_module(mf, Phase::Subscription);
                observers.emit_fault(fault, now_ms);
                fault
            };
            let event = match event {
                PoppedEvent::State(event) => event,
                PoppedEvent::RefreshError(mf) => StreamEvent::RefreshError(report(mf)),
                PoppedEvent::ProducerClosed(mf) => {
                    entry.producer_ended = true;
                    StreamEvent::Closed(mf.map(report))
                }
                PoppedEvent::Overflow => {
                    hub.overflowed_streams.fetch_add(1, Ordering::Relaxed);
                    entry.cancel_once();
                    let mf = ModuleFault::limit("ordered stream queue overflowed");
                    StreamEvent::Closed(Some(report(mf)))
                }
            };
            let ready = ReadyStreamEvent {
                stream: id,
                owner: entry.owner,
                event,
                _rooms: popped.rooms,
            };
            self.served = id;
            if ended {
                self.streams.remove(&id);
            }
            return Some(ready);
        }
        None
    }

    pub fn len(&self) -> usize {
        self.streams.len()
    }

    pub fn clear(&mut self) {
        for (_, mut entry) in std::mem::take(&mut self.streams) {
            if !entry.producer_ended {
                entry.cancel_once();
            }
        }
    }
}

impl Drop for StreamTable {
    fn drop(&mut self) {
        self.clear();
    }
}
