//! Bounded worker thread pool, deferred external work, resource accounting and per-context task
//! lifecycle management.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;

use perigee_sdk::limits::{Pool, Reservation};
use perigee_sdk::{
    CancelFlag, DeliveryClosed, ExitGuard, PendingWork, Responder, WorkerJob, current_call,
    enter_call,
};
use perigee_types::error::{FaultCode, Phase, safe_panic_message};
use perigee_types::{
    CallId, Clock, ContextGen, Fault, GrantEpoch, ModuleFault, ModuleLimits, MountGen, OwnerId,
    SessionGen, SurfaceId, TaskId, Value, ValueError,
};
use perigee_vm::HostError;

use crate::engine::{Account, PluginAccounts, PluginBudgets};
use crate::measure::{CallSpan, JobTiming};
use crate::observer::Observers;
use crate::queue::weight;
use crate::tick::Wakeup;

/// Snapshot of worker pool and deferred execution accounting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorkerStats {
    pub worker_slots: Account,
    pub pending_bytes: Account,
    pub active_jobs: usize,
    pub active_deferred: usize,
    pub active_threads: usize,
    pub panicked_workers: usize,
    pub retired_plugins: usize,
}

/// Full identity carried by every pending async task and validated on completion delivery.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct TaskKey {
    pub surface: SurfaceId,
    pub mount: MountGen,
    pub context: ContextGen,
    pub owner: OwnerId,
    pub task: TaskId,
    pub session: SessionGen,
}

/// Numbers a module call. Every engine of the process shares the count, because they also share
/// the log that names it. Timers take from it too, so no two pending tasks look alike.
pub(crate) fn next_call() -> CallId {
    static LAST: AtomicU64 = AtomicU64::new(0);
    CallId(LAST.fetch_add(1, Ordering::Relaxed) + 1)
}

/// Holds a result byte reservation and wakes waiting workers when released.
pub(crate) struct ResultRoomGuard {
    reservation: Option<Reservation>,
    threads: Arc<Threads>,
}

impl Drop for ResultRoomGuard {
    fn drop(&mut self) {
        if self.reservation.take().is_some() {
            self.threads.try_promote();
        }
    }
}

/// A finished task outcome queued for next-turn delivery on the engine thread.
pub(crate) struct TaskCompletion {
    pub key: TaskKey,
    pub session_scoped: bool,
    pub result: Result<Value, ModuleFault>,
    /// Reserved result memory kept charged until the engine delivers or discards this completion.
    pub _result_room: Option<ResultRoomGuard>,
}

/// Parameters for submitting `PendingWork` to the [`WorkerPool`].
pub(crate) struct SubmitRequest {
    pub key: TaskKey,
    pub plugin: String,
    pub arg_bytes: usize,
    pub limits: ModuleLimits,
    pub session_scoped: bool,
    pub cancel: CancelFlag,
    /// Set while somebody measures.
    pub timing: Option<Arc<JobTiming>>,
    pub work: PendingWork,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Resources held until a running job actually exits (independent of delivery rights).
struct ExitResources {
    _plugin_slot: Reservation,
    _worker_slot: Option<Reservation>,
    _arg_room: Reservation,
    counter: Arc<AtomicUsize>,
}

impl Drop for ExitResources {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Shared one-shot delivery state synchronizing job completion against timeout, cancel and dispose.
pub(crate) struct DeliverySlot {
    key: TaskKey,
    session_scoped: bool,
    limits: ModuleLimits,
    completions: Arc<Mutex<VecDeque<TaskCompletion>>>,
    wakeup: Arc<Wakeup>,
    threads: Arc<Threads>,
    state: Mutex<SlotState>,
}

enum SlotState {
    /// `DeferredSubmit` is currently running synchronously on the engine thread.
    Staging {
        inline: Option<Result<Value, ModuleFault>>,
        abandoned: bool,
        result_room: Option<Reservation>,
    },
    /// Armed and waiting for either one delivery or caller retirement.
    Armed { result_room: Option<Reservation> },
    /// Terminal: one outcome was accepted or delivery rights were retired.
    Closed,
}

impl DeliverySlot {
    fn new_armed(
        key: TaskKey,
        session_scoped: bool,
        limits: ModuleLimits,
        result_room: Option<Reservation>,
        completions: Arc<Mutex<VecDeque<TaskCompletion>>>,
        wakeup: Arc<Wakeup>,
        threads: Arc<Threads>,
    ) -> Arc<Self> {
        Arc::new(Self {
            key,
            session_scoped,
            limits,
            completions,
            wakeup,
            threads,
            state: Mutex::new(SlotState::Armed { result_room }),
        })
    }

    fn new_staging(
        key: TaskKey,
        session_scoped: bool,
        limits: ModuleLimits,
        result_room: Reservation,
        completions: Arc<Mutex<VecDeque<TaskCompletion>>>,
        wakeup: Arc<Wakeup>,
        threads: Arc<Threads>,
    ) -> Arc<Self> {
        Arc::new(Self {
            key,
            session_scoped,
            limits,
            completions,
            wakeup,
            threads,
            state: Mutex::new(SlotState::Staging {
                inline: None,
                abandoned: false,
                result_room: Some(result_room),
            }),
        })
    }

    /// Attaches a result byte reservation when a waiting worker is promoted to active execution.
    /// Returns `false` if the slot was already retired/closed (dropping `room` immediately).
    fn arm_result_room(&self, room: Reservation) -> bool {
        let mut state = lock(&self.state);
        if let SlotState::Armed { result_room } = &mut *state {
            *result_room = Some(room);
            true
        } else {
            drop(state);
            drop(room);
            false
        }
    }

    fn validate_result(&self, result: Result<Value, ModuleFault>) -> Result<Value, ModuleFault> {
        match result {
            Ok(value) => match self.limits.result_value_limits().check(&value) {
                Ok(()) => Ok(value),
                Err(ValueError::NotFinite | ValueError::HandleNotAllowed) => {
                    Err(ModuleFault::invalid_argument("module result is invalid"))
                }
                Err(ValueError::TooDeep | ValueError::TooManyEntries | ValueError::TooLarge) => {
                    Err(ModuleFault::limit("module result exceeds limit"))
                }
            },
            Err(fault) => Err(fault),
        }
    }

    fn prepare_delivery(
        &self,
        result: Result<Value, ModuleFault>,
        room: &mut Option<Reservation>,
    ) -> Result<Value, ModuleFault> {
        match self.validate_result(result) {
            Ok(value) => {
                let Some(reservation) = room.as_mut() else {
                    return Ok(value);
                };
                let size = weight(&value);
                if size <= reservation.amount() {
                    reservation.charge(size);
                    return Ok(value);
                }
                // The work is done and may have had effects, so it can't be refused any more.
                let value = without_spare(value);
                reservation.charge(weight(&value));
                Ok(value)
            }
            Err(fault) => {
                *room = None;
                Err(fault)
            }
        }
    }

    fn deliver(&self, result: Result<Value, ModuleFault>) -> Result<(), DeliveryClosed> {
        let mut state = lock(&self.state);
        match &mut *state {
            SlotState::Staging {
                inline,
                result_room,
                ..
            } => {
                if inline.is_some() {
                    return Err(DeliveryClosed);
                }
                let before = result_room.as_ref().map_or(0, Reservation::amount);
                let validated = self.prepare_delivery(result, result_room);
                let after = result_room.as_ref().map_or(0, Reservation::amount);
                *inline = Some(validated);
                drop(state);
                if after < before {
                    self.threads.try_promote();
                }
                Ok(())
            }
            SlotState::Armed { result_room } => {
                let mut room = result_room.take();
                *state = SlotState::Closed;

                // Publish before retirement can finish and shutdown clears the queue.
                let before = room.as_ref().map_or(0, Reservation::amount);
                let validated = self.prepare_delivery(result, &mut room);
                let after = room.as_ref().map_or(0, Reservation::amount);
                lock(&self.completions).push_back(TaskCompletion {
                    key: self.key,
                    session_scoped: self.session_scoped,
                    result: validated,
                    _result_room: room.map(|reservation| ResultRoomGuard {
                        reservation: Some(reservation),
                        threads: self.threads.clone(),
                    }),
                });
                drop(state);
                self.wakeup.notify();
                if after < before {
                    self.threads.try_promote();
                }
                Ok(())
            }
            SlotState::Closed => Err(DeliveryClosed),
        }
    }

    fn abandon(&self) {
        let mut state = lock(&self.state);
        match &mut *state {
            SlotState::Staging {
                inline,
                abandoned,
                result_room,
            } => {
                let released = if inline.is_none() {
                    *abandoned = true;
                    result_room.take()
                } else {
                    None
                };
                drop(state);
                if released.is_some() {
                    drop(released);
                    self.threads.try_promote();
                }
            }
            SlotState::Armed { result_room } => {
                let released = result_room.take();
                *state = SlotState::Closed;

                lock(&self.completions).push_back(TaskCompletion {
                    key: self.key,
                    session_scoped: self.session_scoped,
                    result: Err(ModuleFault::unavailable("deferred operation abandoned")),
                    _result_room: None,
                });
                drop(state);
                self.wakeup.notify();
                if released.is_some() {
                    drop(released);
                    self.threads.try_promote();
                }
            }
            SlotState::Closed => {}
        }
    }

    /// Commits a deferred submission after `submit` returned `Ok(())`.
    /// Any inline delivery is enqueued now so it executes on the next engine turn.
    fn commit_staging(&self) {
        let mut state = lock(&self.state);
        let prev = std::mem::replace(&mut *state, SlotState::Closed);
        match prev {
            SlotState::Staging {
                inline: Some(result),
                result_room,
                ..
            } => {
                drop(state);
                lock(&self.completions).push_back(TaskCompletion {
                    key: self.key,
                    session_scoped: self.session_scoped,
                    result,
                    _result_room: result_room.map(|reservation| ResultRoomGuard {
                        reservation: Some(reservation),
                        threads: self.threads.clone(),
                    }),
                });
                self.wakeup.notify();
            }
            SlotState::Staging {
                abandoned: true, ..
            } => {
                drop(state);
                lock(&self.completions).push_back(TaskCompletion {
                    key: self.key,
                    session_scoped: self.session_scoped,
                    result: Err(ModuleFault::unavailable("deferred operation abandoned")),
                    _result_room: None,
                });
                self.wakeup.notify();
            }
            SlotState::Staging { result_room, .. } => {
                *state = SlotState::Armed { result_room };
            }
            other => {
                *state = other;
            }
        }
    }

    /// Refuses a deferred submission after `submit` returned `Err` or panicked.
    fn refuse_staging(&self) {
        let prev = std::mem::replace(&mut *lock(&self.state), SlotState::Closed);
        let had_room = matches!(
            prev,
            SlotState::Staging {
                result_room: Some(_),
                ..
            } | SlotState::Armed {
                result_room: Some(_),
            }
        );
        drop(prev);
        if had_room {
            self.threads.try_promote();
        }
    }

    /// Retires delivery rights atomically. Returns `true` if caller won the race before a job
    /// delivered, or `false` if a job delivery already happened or the slot was already retired.
    pub fn retire(&self) -> bool {
        let mut state = lock(&self.state);
        match &mut *state {
            SlotState::Armed { result_room } | SlotState::Staging { result_room, .. } => {
                let released = result_room.take();
                *state = SlotState::Closed;
                drop(state);
                if released.is_some() {
                    drop(released);
                    self.threads.try_promote();
                }
                true
            }
            SlotState::Closed => false,
        }
    }
}

/// Most that a result within `limits` can retain, apart from spare capacity.
const fn most_retained(limits: ModuleLimits) -> usize {
    let limits = limits.result_value_limits();
    let entry = size_of::<Value>() + size_of::<String>();
    limits
        .max_entries
        .saturating_mul(entry)
        .saturating_add(limits.max_bytes)
}

/// What one call reserves for its result before it starts.
///
/// `max_result_bytes` counts text only, and a list of numbers has none. So this asks for the
/// largest result there can be, but for no more than a fair share of a small budget: one per slot
/// of the plugin, and two per worker of the host, since deferred calls hold no worker.
fn result_room(
    limits: ModuleLimits,
    arg_bytes: usize,
    plugin: &PluginAccounts,
    host_bytes: &Pool,
    workers: &Pool,
) -> usize {
    let own = plugin.pending_bytes.limit() / plugin.slots.limit().max(1);
    let shared = host_bytes.limit() / workers.limit().saturating_mul(2).max(1);
    most_retained(limits)
        .min(own.min(shared).saturating_sub(arg_bytes))
        .max(limits.max_result_bytes)
}

fn without_spare(value: Value) -> Value {
    match value {
        Value::Str(mut text) => {
            text.shrink_to_fit();
            Value::Str(text)
        }
        Value::Bytes(mut bytes) => {
            bytes.shrink_to_fit();
            Value::Bytes(bytes)
        }
        Value::List(items) => {
            let mut items: Vec<Value> = items.into_iter().map(without_spare).collect();
            items.shrink_to_fit();
            Value::List(items)
        }
        Value::Record(fields) => {
            let fields = fields.into_iter().map(|(mut name, value)| {
                name.shrink_to_fit();
                (name, without_spare(value))
            });
            Value::Record(fields.collect())
        }
        plain @ (Value::Null | Value::Bool(_) | Value::Number(_) | Value::Handle(_)) => plain,
    }
}

struct QueuedJob {
    plugin: String,
    job: WorkerJob,
    cancel: CancelFlag,
    slot: Arc<DeliverySlot>,
    exit_guard: ExitGuard,
}

struct WaitingJob {
    plugin: String,
    job: WorkerJob,
    cancel: CancelFlag,
    slot: Arc<DeliverySlot>,
    arg_room: Reservation,
    result_bytes: usize,
    _queue_slot: Reservation,
    accounts: PluginAccounts,
}

#[derive(Default)]
struct WorkerQueue {
    jobs: VecDeque<QueuedJob>,
    /// Bounded per-plugin FIFO wait queue for `PendingWork::Worker` calls when execution slots
    /// are busy and `PluginLimits::queued_workers > 0`.
    waiting: VecDeque<WaitingJob>,
    /// Threads that will look for a job, including those still starting. Each takes just one.
    idle_threads: usize,
    live_threads: usize,
    next_thread_id: usize,
    shutdown: bool,
}

/// What the pool shares with its threads.
struct Threads {
    queue: Mutex<WorkerQueue>,
    ready: Condvar,
    most: usize,
    worker_slots: Pool,
    active_jobs: Arc<AtomicUsize>,
    active: AtomicUsize,
    panicked: AtomicUsize,
    budgets: Arc<PluginBudgets>,
    observers: Arc<Observers>,
    clock: Arc<dyn Clock>,
}

impl Threads {
    /// Starts threads until each waiting job has one or the pool is full. Fails only if no thread
    /// is left to run the jobs.
    fn cover(self: &Arc<Self>, queue: &mut WorkerQueue) -> Result<(), ()> {
        while queue.jobs.len() > queue.idle_threads && queue.live_threads < self.most {
            queue.next_thread_id = queue.next_thread_id.saturating_add(1);
            let threads = self.clone();
            let spawned = thread::Builder::new()
                .name(format!("perigee-worker-{}", queue.next_thread_id))
                .spawn(move || threads.run());
            if spawned.is_err() {
                // Threads that are still alive get to the jobs later.
                return if queue.live_threads == 0 {
                    Err(())
                } else {
                    Ok(())
                };
            }
            queue.idle_threads += 1;
            queue.live_threads += 1;
            self.active.fetch_add(1, Ordering::AcqRel);
        }
        Ok(())
    }

    /// Takes a thread that panicked out of the count and replaces it if jobs are waiting. This
    /// comes before its slot is released, so that a new job never counts on it.
    fn replace_panicked(self: &Arc<Self>) {
        let stranded = {
            let mut queue = lock(&self.queue);
            queue.live_threads = queue.live_threads.saturating_sub(1);
            match self.cover(&mut queue) {
                Ok(()) => VecDeque::new(),
                Err(()) => std::mem::take(&mut queue.jobs),
            }
        };
        for job in stranded {
            job.cancel.cancel();
            let fault = ModuleFault::unavailable("failed to spawn worker thread");
            let _ = job.slot.deliver(Err(fault));
        }
    }

    /// Evicts cancelled/retired waiting jobs and promotes as many FIFO waiters into active worker
    /// slots as capacity (slots and result byte budgets) allows. Returns retired waiters whose
    /// slots need an `Unavailable` reply outside the queue lock.
    fn promote_waiting(self: &Arc<Self>, queue: &mut WorkerQueue) -> Vec<Arc<DeliverySlot>> {
        let mut retired_slots = Vec::new();
        let mut kept = VecDeque::with_capacity(queue.waiting.len());
        let mut blocked_plugins: Vec<String> = Vec::new();
        let mut promoted = false;
        while let Some(waiter) = queue.waiting.pop_front() {
            if waiter.cancel.is_cancelled() {
                drop(waiter);
                continue;
            }
            if self.budgets.is_retired(&waiter.plugin) {
                retired_slots.push(waiter.slot.clone());
                drop(waiter);
                continue;
            }
            if blocked_plugins.iter().any(|p| p == &waiter.plugin) {
                kept.push_back(waiter);
                continue;
            }
            let Ok(plugin_slot) = waiter.accounts.slots.reserve(1) else {
                blocked_plugins.push(waiter.plugin.clone());
                kept.push_back(waiter);
                continue;
            };
            let Ok(worker_slot) = self.worker_slots.reserve(1) else {
                drop(plugin_slot);
                blocked_plugins.push(waiter.plugin.clone());
                kept.push_back(waiter);
                continue;
            };
            let Ok(result_room) = waiter.accounts.pending_bytes.reserve(waiter.result_bytes) else {
                drop(worker_slot);
                drop(plugin_slot);
                blocked_plugins.push(waiter.plugin.clone());
                kept.push_back(waiter);
                continue;
            };
            if !waiter.slot.arm_result_room(result_room) {
                drop(worker_slot);
                drop(plugin_slot);
                drop(waiter);
                continue;
            }
            let WaitingJob {
                plugin,
                job,
                cancel,
                slot,
                arg_room,
                result_bytes: _,
                _queue_slot,
                accounts: _,
            } = waiter;
            drop(_queue_slot);
            self.active_jobs.fetch_add(1, Ordering::AcqRel);
            let exit_resources = ExitResources {
                _plugin_slot: plugin_slot,
                _worker_slot: Some(worker_slot),
                _arg_room: arg_room,
                counter: self.active_jobs.clone(),
            };
            let exit_guard = ExitGuard::new(move || drop(exit_resources));
            queue.jobs.push_back(QueuedJob {
                plugin,
                job,
                cancel,
                slot,
                exit_guard,
            });
            promoted = true;
        }
        queue.waiting = kept;
        if promoted {
            if self.cover(queue).is_err() {
                // Keep jobs queued if at least one live thread exists; otherwise fail them.
                let stranded = std::mem::take(&mut queue.jobs);
                for job in stranded {
                    retired_slots.push(job.slot.clone());
                    drop(job);
                }
            } else {
                self.ready.notify_all();
            }
        }
        retired_slots
    }

    /// Attempts to promote waiting jobs after any slot or pending-byte reservation is released.
    /// Must only be called when neither `self.queue`, `DeliverySlot::state`, nor `completions` is locked.
    fn try_promote(self: &Arc<Self>) {
        let retired = {
            let mut queue = lock(&self.queue);
            if queue.shutdown || queue.waiting.is_empty() {
                return;
            }
            self.promote_waiting(&mut queue)
        };
        for retired_slot in retired {
            let _ = retired_slot.deliver(Err(ModuleFault::unavailable(
                "module worker retired after panic",
            )));
        }
    }

    /// Removes cancelled waiting jobs immediately so their queue and byte reservations return to
    /// the plugin budget without waiting for an active worker to finish.
    fn evict_cancelled_waiters(self: &Arc<Self>) {
        let mut dropped = Vec::new();
        {
            let mut queue = lock(&self.queue);
            let mut kept = VecDeque::with_capacity(queue.waiting.len());
            while let Some(waiter) = queue.waiting.pop_front() {
                if waiter.cancel.is_cancelled() {
                    dropped.push(waiter);
                } else {
                    kept.push_back(waiter);
                }
            }
            queue.waiting = kept;
        }
        let released = !dropped.is_empty();
        drop(dropped);
        if released {
            self.try_promote();
        }
    }
}

/// Shared bounded worker pool and deferred execution coordinator for one engine.
pub(crate) struct WorkerPool {
    worker_slots: Pool,
    budgets: Arc<PluginBudgets>,
    active_jobs: Arc<AtomicUsize>,
    active_deferred: Arc<AtomicUsize>,
    completions: Arc<Mutex<VecDeque<TaskCompletion>>>,
    wakeup: Arc<Wakeup>,
    threads: Arc<Threads>,
}

impl WorkerPool {
    pub fn new(
        budgets: Arc<PluginBudgets>,
        wakeup: Arc<Wakeup>,
        observers: Arc<Observers>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        let worker_slots = budgets.worker_slots().clone();
        let active_jobs = Arc::new(AtomicUsize::new(0));
        let threads = Arc::new(Threads {
            queue: Mutex::default(),
            ready: Condvar::new(),
            most: worker_slots.limit(),
            worker_slots: worker_slots.clone(),
            active_jobs: active_jobs.clone(),
            active: AtomicUsize::new(0),
            panicked: AtomicUsize::new(0),
            budgets: budgets.clone(),
            observers,
            clock,
        });
        Self {
            worker_slots,
            budgets,
            active_jobs,
            active_deferred: Arc::new(AtomicUsize::new(0)),
            completions: Arc::default(),
            wakeup,
            threads,
        }
    }

    pub fn budgets(&self) -> &Arc<PluginBudgets> {
        &self.budgets
    }

    pub fn submit(&self, request: SubmitRequest) -> Result<Arc<DeliverySlot>, HostError> {
        if self.budgets.is_retired(&request.plugin) {
            return Err(HostError::new(
                FaultCode::Unavailable,
                "module worker retired after panic",
            ));
        }
        let accounts = self
            .budgets
            .plugin(&request.plugin)
            .ok_or_else(|| HostError::new(FaultCode::Internal, "unknown plugin budget"))?;

        let is_worker = matches!(request.work, PendingWork::Worker(_));

        // Reserve all capacity atomically before launching any work. On any failure, drop all
        // previously acquired reservations immediately.
        if is_worker {
            let arg_room = accounts
                .pending_bytes
                .reserve(request.arg_bytes)
                .map_err(|_| HostError::new(FaultCode::Limit, "worker pending byte budget full"))?;
            let result_bytes = result_room(
                request.limits,
                request.arg_bytes,
                accounts,
                self.budgets.pending_bytes(),
                &self.worker_slots,
            );
            let total_needed = request.arg_bytes.saturating_add(result_bytes);
            if total_needed > accounts.pending_bytes.limit()
                || total_needed > self.budgets.pending_bytes().limit()
            {
                return Err(HostError::new(
                    FaultCode::Limit,
                    "worker result byte budget full",
                ));
            }

            let PendingWork::Worker(job) = request.work else {
                unreachable!()
            };
            let call = current_call();
            let timing = request.timing.map(|it| (it, self.threads.clock.clone()));
            let job: WorkerJob = Box::new(move |cancel| {
                let _scope = enter_call(call);
                match timing {
                    None => job(cancel),
                    Some((timing, clock)) => timing.run(&*clock, || job(cancel)),
                }
            });

            let immediate = match accounts.slots.reserve(1) {
                Ok(plugin_slot) => match self.worker_slots.reserve(1) {
                    Ok(worker_slot) => match accounts.pending_bytes.reserve(result_bytes) {
                        Ok(result_room) => Ok((plugin_slot, worker_slot, result_room)),
                        Err(_) => {
                            drop(worker_slot);
                            drop(plugin_slot);
                            Err("worker result byte budget full")
                        }
                    },
                    Err(_) => {
                        drop(plugin_slot);
                        Err("worker pool exhausted")
                    }
                },
                Err(_) => Err("plugin worker capacity exhausted"),
            };

            match immediate {
                Ok((plugin_slot, worker_slot, result_room)) => {
                    self.active_jobs.fetch_add(1, Ordering::AcqRel);
                    let exit_resources = ExitResources {
                        _plugin_slot: plugin_slot,
                        _worker_slot: Some(worker_slot),
                        _arg_room: arg_room,
                        counter: self.active_jobs.clone(),
                    };
                    let exit_guard = ExitGuard::new(move || drop(exit_resources));
                    let slot = DeliverySlot::new_armed(
                        request.key,
                        request.session_scoped,
                        request.limits,
                        Some(result_room),
                        self.completions.clone(),
                        self.wakeup.clone(),
                        self.threads.clone(),
                    );
                    let queued = QueuedJob {
                        plugin: request.plugin,
                        job,
                        cancel: request.cancel,
                        slot: slot.clone(),
                        exit_guard,
                    };
                    self.enqueue_worker(queued)?;
                    return Ok(slot);
                }
                Err(reason) => {
                    if accounts.queued_workers.limit() == 0 {
                        return Err(HostError::new(FaultCode::Limit, reason));
                    }
                    let queue_slot = accounts
                        .queued_workers
                        .reserve(1)
                        .map_err(|_| HostError::new(FaultCode::Limit, reason))?;
                    let slot = DeliverySlot::new_armed(
                        request.key,
                        request.session_scoped,
                        request.limits,
                        None,
                        self.completions.clone(),
                        self.wakeup.clone(),
                        self.threads.clone(),
                    );
                    let cancel_for_hook = request.cancel.clone();
                    let waiter = WaitingJob {
                        plugin: request.plugin,
                        job,
                        cancel: request.cancel,
                        slot: slot.clone(),
                        arg_room,
                        result_bytes,
                        _queue_slot: queue_slot,
                        accounts: accounts.clone(),
                    };
                    let retired = {
                        let mut queue = lock(&self.threads.queue);
                        if queue.shutdown {
                            drop(queue);
                            drop(waiter);
                            return Err(HostError::new(
                                FaultCode::Unavailable,
                                "worker pool has shut down",
                            ));
                        }
                        queue.waiting.push_back(waiter);
                        // Re-check immediately in case capacity freed up between reserve and lock.
                        self.threads.promote_waiting(&mut queue)
                    };
                    for retired_slot in retired {
                        let _ = retired_slot.deliver(Err(ModuleFault::unavailable(
                            "module worker retired after panic",
                        )));
                    }
                    let threads = self.threads.clone();
                    cancel_for_hook.on_cancel(move || threads.evict_cancelled_waiters());
                    return Ok(slot);
                }
            }
        }

        let plugin_slot = accounts
            .slots
            .reserve(1)
            .map_err(|_| HostError::new(FaultCode::Limit, "plugin worker capacity exhausted"))?;
        let arg_room = accounts
            .pending_bytes
            .reserve(request.arg_bytes)
            .map_err(|_| HostError::new(FaultCode::Limit, "worker pending byte budget full"))?;
        let result_bytes = result_room(
            request.limits,
            request.arg_bytes,
            accounts,
            self.budgets.pending_bytes(),
            &self.worker_slots,
        );
        let result_room = accounts
            .pending_bytes
            .reserve(result_bytes)
            .map_err(|_| HostError::new(FaultCode::Limit, "worker result byte budget full"))?;

        match request.work {
            PendingWork::Worker(_) => unreachable!(),
            PendingWork::Deferred(submit) => {
                self.active_deferred.fetch_add(1, Ordering::AcqRel);
                let exit_holder = Arc::new(Mutex::new(Some(ExitResources {
                    _plugin_slot: plugin_slot,
                    _worker_slot: None,
                    _arg_room: arg_room,
                    counter: self.active_deferred.clone(),
                })));
                let exit_for_guard = exit_holder.clone();
                let threads_for_guard = self.threads.clone();
                let exit_guard = ExitGuard::new(move || {
                    if lock(&exit_for_guard).take().is_some() {
                        threads_for_guard.try_promote();
                    }
                });

                let slot = DeliverySlot::new_staging(
                    request.key,
                    request.session_scoped,
                    request.limits,
                    result_room,
                    self.completions.clone(),
                    self.wakeup.clone(),
                    self.threads.clone(),
                );
                let deliver_slot = slot.clone();
                let drop_slot = slot.clone();
                let responder = Responder::with_drop_hook(
                    move |result| deliver_slot.deliver(result),
                    move || drop_slot.abandon(),
                );

                let outcome = catch_unwind(AssertUnwindSafe(|| {
                    submit(responder, exit_guard, request.cancel)
                }));
                match outcome {
                    Ok(Ok(())) => {
                        slot.commit_staging();
                        Ok(slot)
                    }
                    Ok(Err(fault)) => {
                        slot.refuse_staging();
                        drop(lock(&exit_holder).take());
                        Err(HostError::new(fault.code, fault.detail))
                    }
                    Err(_) => {
                        slot.refuse_staging();
                        drop(lock(&exit_holder).take());
                        self.threads.panicked.fetch_add(1, Ordering::AcqRel);
                        self.budgets.retire(request.plugin);
                        let fault_msg = safe_panic_message(Phase::Task);
                        let (fault, _) =
                            Fault::new_redacted(FaultCode::Internal, Phase::Task, fault_msg);
                        let now = self.threads.clock.monotonic_ms();
                        self.threads.observers.emit_fault(fault, now);
                        Err(HostError::new(FaultCode::Internal, fault_msg))
                    }
                }
            }
        }
    }

    fn enqueue_worker(&self, queued: QueuedJob) -> Result<(), HostError> {
        let mut queue = lock(&self.threads.queue);
        if queue.shutdown {
            return Err(HostError::new(
                FaultCode::Unavailable,
                "worker pool has shut down",
            ));
        }
        queue.jobs.push_back(queued);
        if self.threads.cover(&mut queue).is_err() {
            // Take the job back. Dropping it returns its reservations.
            let refused = queue.jobs.pop_back();
            drop(queue);
            drop(refused);
            return Err(HostError::new(
                FaultCode::Unavailable,
                "failed to spawn worker thread",
            ));
        }
        drop(queue);
        self.threads.ready.notify_one();
        Ok(())
    }

    /// Enqueues a synthetic engine-side completion (e.g. explicit `cancel_task` or session
    /// cancellation) so it is delivered on the next engine turn without re-entering the VM.
    pub fn enqueue_synthetic(&self, key: TaskKey, session_scoped: bool, fault: ModuleFault) {
        lock(&self.completions).push_back(TaskCompletion {
            key,
            session_scoped,
            result: Err(fault),
            _result_room: None,
        });
        self.wakeup.notify();
    }

    /// Drains all completions ready for delivery on the engine thread.
    pub fn drain_completions(&self) -> Vec<TaskCompletion> {
        lock(&self.completions).drain(..).collect()
    }

    pub fn has_completions(&self) -> bool {
        !lock(&self.completions).is_empty()
    }

    pub fn stats(&self) -> WorkerStats {
        WorkerStats {
            worker_slots: (&self.worker_slots).into(),
            pending_bytes: self.budgets.pending_bytes().into(),
            active_jobs: self.active_jobs.load(Ordering::Acquire),
            active_deferred: self.active_deferred.load(Ordering::Acquire),
            active_threads: self.threads.active.load(Ordering::Acquire),
            panicked_workers: self.threads.panicked.load(Ordering::Acquire),
            retired_plugins: self.budgets.retired_count(),
        }
    }

    /// Wake idle threads and discard queued work. Running jobs own their exit guards and
    /// may outlive the engine if they ignore cancellation. Never join them on the engine.
    pub fn shutdown(&self) {
        let (jobs, waiting) = {
            let mut queue = lock(&self.threads.queue);
            queue.shutdown = true;
            self.threads.ready.notify_all();
            (
                std::mem::take(&mut queue.jobs),
                std::mem::take(&mut queue.waiting),
            )
        };
        for pending in jobs {
            pending.slot.retire();
            pending.cancel.cancel();
        }
        for waiter in waiting {
            waiter.slot.retire();
            waiter.cancel.cancel();
        }
        let drained: Vec<_> = lock(&self.completions).drain(..).collect();
        drop(drained);
    }
}

impl Drop for WorkerPool {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl Threads {
    fn run(self: Arc<Self>) {
        while let Some(job) = self.next_job() {
            let QueuedJob {
                plugin,
                job,
                cancel,
                slot,
                exit_guard,
            } = job;
            match catch_unwind(AssertUnwindSafe(|| job(cancel))) {
                Ok(result) => {
                    // Release execution slots, promote any bounded waiter, and mark this thread
                    // idle BEFORE delivering the result so an immediately resumed `ui.await`
                    // never sees the finished job's slot still occupied.
                    drop(exit_guard);
                    let retired = {
                        let mut queue = lock(&self.queue);
                        queue.idle_threads += 1;
                        self.promote_waiting(&mut queue)
                    };
                    for retired_slot in retired {
                        let _ = retired_slot.deliver(Err(ModuleFault::unavailable(
                            "module worker retired after panic",
                        )));
                    }
                    let _ = slot.deliver(result);
                }
                Err(_) => {
                    // Never inspect or forward panic payload strings (may hold private data).
                    self.panicked.fetch_add(1, Ordering::AcqRel);
                    self.budgets.retire(plugin);
                    self.replace_panicked();
                    let message = safe_panic_message(Phase::Task);
                    let (fault, _) = Fault::new_redacted(FaultCode::Internal, Phase::Task, message);
                    self.observers.emit_fault(fault, self.clock.monotonic_ms());
                    drop(exit_guard);
                    let retired = {
                        let mut queue = lock(&self.queue);
                        self.promote_waiting(&mut queue)
                    };
                    for retired_slot in retired {
                        let _ = retired_slot.deliver(Err(ModuleFault::unavailable(
                            "module worker retired after panic",
                        )));
                    }
                    let _ = slot.deliver(Err(ModuleFault::internal(message)));
                    // Never reuse this thread, since its thread-local state may be corrupted.
                    break;
                }
            }
        }
        self.active.fetch_sub(1, Ordering::AcqRel);
    }

    /// Waits for a job. Returns `None` once the pool has shut down. The thread counts as idle when
    /// it calls this, and no longer when it returns.
    fn next_job(&self) -> Option<QueuedJob> {
        let mut queue = lock(&self.queue);
        while queue.jobs.is_empty() && !queue.shutdown {
            queue = self
                .ready
                .wait(queue)
                .unwrap_or_else(PoisonError::into_inner);
        }
        queue.idle_threads -= 1;
        let job = queue.jobs.pop_front();
        if job.is_none() {
            queue.live_threads -= 1;
        }
        job
    }
}

const MAX_TIMERS_PER_CONTEXT: usize = 64;
const MIN_TIMER_DELAY_MS: u64 = 16;
const MAX_TIMER_DELAY_MS: u64 = 86_400_000;

struct PendingTask {
    key: TaskKey,
    deadline_ms: u64,
    session_scoped: bool,
    grant_epoch: GrantEpoch,
    required_grants: Vec<String>,
    cancel: CancelFlag,
    slot: Arc<DeliverySlot>,
    span: Option<CallSpan>,
}

struct PendingTimer {
    key: TaskKey,
    fire_at_ms: u64,
    pause_when_detached: bool,
}

/// Per-context table of in-flight async tasks and timers with deterministic deadline and cancellation tracking.
#[derive(Default)]
pub(crate) struct TaskTable {
    tasks: BTreeMap<TaskId, PendingTask>,
    timers: BTreeMap<TaskId, PendingTimer>,
}

impl TaskTable {
    #[allow(clippy::too_many_arguments)]
    pub fn insert(
        &mut self,
        key: TaskKey,
        deadline_ms: u64,
        session_scoped: bool,
        grant_epoch: GrantEpoch,
        required_grants: Vec<String>,
        cancel: CancelFlag,
        slot: Arc<DeliverySlot>,
        span: Option<CallSpan>,
    ) {
        self.tasks.insert(
            key.task,
            PendingTask {
                key,
                deadline_ms,
                session_scoped,
                grant_epoch,
                required_grants,
                cancel,
                slot,
                span,
            },
        );
    }

    /// Schedules a bounded engine-side timer without occupying a worker thread.
    pub fn schedule_timer(
        &mut self,
        key: TaskKey,
        now_ms: u64,
        delay_ms: u64,
        pause_when_detached: bool,
    ) -> Result<(), HostError> {
        if self.timers.len() >= MAX_TIMERS_PER_CONTEXT {
            return Err(HostError::new(
                FaultCode::Limit,
                "too many active timers in this context",
            ));
        }
        let clamped = delay_ms.clamp(MIN_TIMER_DELAY_MS, MAX_TIMER_DELAY_MS);
        let fire_at_ms = now_ms.saturating_add(clamped);
        self.timers.insert(
            key.task,
            PendingTimer {
                key,
                fire_at_ms,
                pause_when_detached,
            },
        );
        Ok(())
    }

    /// Earliest pending task or active timer deadline for `Next::Until`.
    pub fn next_deadline(&self) -> Option<u64> {
        self.next_deadline_for(true)
    }

    /// Earliest pending task or timer deadline, skipping `pause_when_detached` timers when `!attached`.
    pub fn next_deadline_for(&self, attached: bool) -> Option<u64> {
        let task_deadline = self.tasks.values().map(|task| task.deadline_ms).min();
        let timer_deadline = self
            .timers
            .values()
            .filter(|timer| attached || !timer.pause_when_detached)
            .map(|timer| timer.fire_at_ms)
            .min();
        [task_deadline, timer_deadline].into_iter().flatten().min()
    }

    /// Fires all timers whose monotonic deadline has been reached (respecting `attached` for
    /// background-paused timers).
    pub fn fire_due_timers(&mut self, now_ms: u64, attached: bool) -> Vec<TaskKey> {
        let due: Vec<TaskId> = self
            .timers
            .iter()
            .filter(|(_, timer)| {
                now_ms >= timer.fire_at_ms && (attached || !timer.pause_when_detached)
            })
            .map(|(id, _)| *id)
            .collect();
        let mut fired = Vec::with_capacity(due.len());
        for id in due {
            if let Some(timer) = self.timers.remove(&id) {
                fired.push(timer.key);
            }
        }
        fired
    }

    /// Expires all tasks whose monotonic deadline has been reached.
    ///
    /// Retires the delivery slot BEFORE requesting cancellation, guaranteeing a single outcome.
    pub fn expire_due(&mut self, now_ms: u64) -> Vec<(TaskKey, ModuleFault)> {
        let due: Vec<TaskId> = self
            .tasks
            .iter()
            .filter(|(_, task)| now_ms >= task.deadline_ms)
            .map(|(id, _)| *id)
            .collect();
        let mut expired = Vec::new();
        for id in due {
            if let Some(task) = self.tasks.get(&id)
                && task.slot.retire()
            {
                let task = self.tasks.remove(&id).expect("present");
                task.cancel.cancel();
                if let Some(span) = task.span {
                    span.finish(Some(FaultCode::Deadline));
                }
                expired.push((task.key, ModuleFault::deadline("task deadline exceeded")));
            }
        }
        expired
    }

    /// Cancels one task on explicit script request. Retires delivery rights first, cancels the
    /// worker flag, and enqueues a single next-turn `Cancelled` outcome if the caller won the race.
    pub fn cancel_task(&mut self, id: TaskId, pool: &WorkerPool) {
        if self.timers.remove(&id).is_some() {
            return;
        }
        if let Some(task) = self.tasks.get(&id)
            && task.slot.retire()
        {
            let key = task.key;
            let session_scoped = task.session_scoped;
            task.cancel.cancel();
            pool.enqueue_synthetic(
                key,
                session_scoped,
                ModuleFault::cancelled("task cancelled"),
            );
        }
    }

    /// Cancels and removes every task and timer belonging to any of `owners` (e.g. on `release_owner`).
    /// Never delivers a reply to released owners.
    pub fn release_owners(&mut self, owners: &[OwnerId]) {
        self.timers
            .retain(|_, timer| !owners.contains(&timer.key.owner));
        let doomed: Vec<TaskId> = self
            .tasks
            .iter()
            .filter(|(_, task)| owners.contains(&task.key.owner))
            .map(|(id, _)| *id)
            .collect();
        for id in doomed {
            if let Some(task) = self.tasks.remove(&id) {
                task.slot.retire();
                task.cancel.cancel();
            }
        }
    }

    /// Retires and cancels all session-scoped tasks for an old session, preserving independent
    /// non-session tasks.
    ///
    /// Enqueues a single next-turn `Cancelled` outcome stamped with `new_session` for still-live
    /// callers so they observe session cancellation while late replies from the old session are
    /// rejected.
    pub fn on_session_change(&mut self, new_session: SessionGen, pool: &WorkerPool) {
        for task in self.tasks.values_mut() {
            if !task.session_scoped || task.key.session == new_session {
                continue;
            }
            // Even a queued result has not reached the caller yet. Re-key the live entry
            // so only this cancellation can match when the old reply is drained.
            task.key.session = new_session;
            task.slot.retire();
            task.cancel.cancel();
            pool.enqueue_synthetic(task.key, true, ModuleFault::cancelled("session changed"));
        }
    }

    /// Immediately retires delivery rights and cancels all tasks whose required grants are no
    /// longer active. Late completions are dropped silently without entering the VM.
    pub fn on_grants_changed(&mut self, active_grants: &BTreeSet<String>) {
        let doomed: Vec<TaskId> = self
            .tasks
            .iter()
            .filter(|(_, task)| {
                !task
                    .required_grants
                    .iter()
                    .all(|grant| active_grants.contains(grant))
            })
            .map(|(id, _)| *id)
            .collect();
        for id in doomed {
            if let Some(task) = self.tasks.remove(&id) {
                task.slot.retire();
                task.cancel.cancel();
            }
        }
    }

    /// Validates a queued completion against the live table, owner liveness, active grants and
    /// current session. Removes the entry on match and returns `true` if it should be delivered.
    pub fn accept_completion(
        &mut self,
        completion: &TaskCompletion,
        owner_alive: bool,
        current_session: SessionGen,
        active_grants: &BTreeSet<String>,
    ) -> bool {
        let Some(entry) = self.tasks.get(&completion.key.task) else {
            return false;
        };
        let _ = entry.grant_epoch;
        let grants_ok = entry
            .required_grants
            .iter()
            .all(|grant| active_grants.contains(grant));
        let valid = owner_alive
            && grants_ok
            && entry.key == completion.key
            && entry.session_scoped == completion.session_scoped
            && (!entry.session_scoped || completion.key.session == current_session);
        if valid {
            let done = self.tasks.remove(&completion.key.task);
            if let Some(span) = done.and_then(|task| task.span) {
                span.finish(completion.result.as_ref().err().map(|fault| fault.code));
            }
        } else if !grants_ok && let Some(task) = self.tasks.remove(&completion.key.task) {
            task.slot.retire();
            task.cancel.cancel();
        }
        valid
    }

    pub fn len(&self) -> usize {
        self.tasks.len() + self.timers.len()
    }

    /// Retires and cancels every task and timer in this context without delivering replies.
    pub fn clear(&mut self) {
        self.timers.clear();
        for (_, task) in std::mem::take(&mut self.tasks) {
            task.slot.retire();
            task.cancel.cancel();
        }
    }
}

impl Drop for TaskTable {
    fn drop(&mut self) {
        self.clear();
    }
}
