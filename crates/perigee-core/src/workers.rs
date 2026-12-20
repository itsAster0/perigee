//! Bounded worker thread pool, deferred external work, resource accounting and per-context task
//! lifecycle management.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;

use perigee_sdk::limits::{Pool, Reservation};
use perigee_sdk::{CancelFlag, DeliveryClosed, ExitGuard, PendingWork, Responder, WorkerJob};
use perigee_types::error::{FaultCode, Phase, safe_panic_message};
use perigee_types::{
    Clock, ContextGen, Fault, GrantEpoch, ModuleFault, ModuleLimits, MountGen, OwnerId, SessionGen,
    SurfaceId, TaskId, Value, ValueError,
};
use perigee_vm::HostError;

use crate::engine::{Account, PluginBudgets};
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

/// A finished task outcome queued for next-turn delivery on the engine thread.
pub(crate) struct TaskCompletion {
    pub key: TaskKey,
    pub session_scoped: bool,
    pub result: Result<Value, ModuleFault>,
    /// Reserved result memory kept charged until the engine delivers or discards this completion.
    pub _result_room: Option<Reservation>,
}

/// Parameters for submitting `PendingWork` to the [`WorkerPool`].
pub(crate) struct SubmitRequest {
    pub key: TaskKey,
    pub plugin: String,
    pub arg_bytes: usize,
    pub limits: ModuleLimits,
    pub session_scoped: bool,
    pub cancel: CancelFlag,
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
        result_room: Reservation,
        completions: Arc<Mutex<VecDeque<TaskCompletion>>>,
        wakeup: Arc<Wakeup>,
    ) -> Arc<Self> {
        Arc::new(Self {
            key,
            session_scoped,
            limits,
            completions,
            wakeup,
            state: Mutex::new(SlotState::Armed {
                result_room: Some(result_room),
            }),
        })
    }

    fn new_staging(
        key: TaskKey,
        session_scoped: bool,
        limits: ModuleLimits,
        result_room: Reservation,
        completions: Arc<Mutex<VecDeque<TaskCompletion>>>,
        wakeup: Arc<Wakeup>,
    ) -> Arc<Self> {
        Arc::new(Self {
            key,
            session_scoped,
            limits,
            completions,
            wakeup,
            state: Mutex::new(SlotState::Staging {
                inline: None,
                abandoned: false,
                result_room: Some(result_room),
            }),
        })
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
                // The work is done and may have had effects, so it can't be refused any more.
                if let Some(reservation) = room.as_mut() {
                    reservation.charge(weight(&value));
                }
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
                let validated = self.prepare_delivery(result, result_room);
                *inline = Some(validated);
                Ok(())
            }
            SlotState::Armed { result_room } => {
                let mut room = result_room.take();
                *state = SlotState::Closed;

                // Publish before retirement can finish and shutdown clears the queue.
                let validated = self.prepare_delivery(result, &mut room);
                lock(&self.completions).push_back(TaskCompletion {
                    key: self.key,
                    session_scoped: self.session_scoped,
                    result: validated,
                    _result_room: room,
                });
                drop(state);
                self.wakeup.notify();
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
                if inline.is_none() {
                    *abandoned = true;
                    result_room.take();
                }
            }
            SlotState::Armed { result_room } => {
                result_room.take();
                *state = SlotState::Closed;

                lock(&self.completions).push_back(TaskCompletion {
                    key: self.key,
                    session_scoped: self.session_scoped,
                    result: Err(ModuleFault::unavailable("deferred operation abandoned")),
                    _result_room: None,
                });
                drop(state);
                self.wakeup.notify();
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
                    _result_room: result_room,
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
        *lock(&self.state) = SlotState::Closed;
    }

    /// Retires delivery rights atomically. Returns `true` if caller won the race before a job
    /// delivered, or `false` if a job delivery already happened or the slot was already retired.
    pub fn retire(&self) -> bool {
        let mut state = lock(&self.state);
        match *state {
            SlotState::Armed { .. } | SlotState::Staging { .. } => {
                *state = SlotState::Closed;
                true
            }
            SlotState::Closed => false,
        }
    }
}

struct QueuedJob {
    plugin: String,
    job: WorkerJob,
    cancel: CancelFlag,
    slot: Arc<DeliverySlot>,
    exit_guard: ExitGuard,
}

#[derive(Default)]
struct WorkerQueue {
    jobs: VecDeque<QueuedJob>,
    idle_threads: usize,
    live_threads: usize,
    next_thread_id: usize,
    shutdown: bool,
}

/// Shared bounded worker pool and deferred execution coordinator for one engine.
pub(crate) struct WorkerPool {
    worker_slots: Pool,
    budgets: Arc<PluginBudgets>,
    active_jobs: Arc<AtomicUsize>,
    active_deferred: Arc<AtomicUsize>,
    active_threads: Arc<AtomicUsize>,
    panicked_workers: Arc<AtomicUsize>,
    completions: Arc<Mutex<VecDeque<TaskCompletion>>>,
    wakeup: Arc<Wakeup>,
    observers: Arc<Observers>,
    clock: Arc<dyn Clock>,
    queue: Arc<(Mutex<WorkerQueue>, Condvar)>,
}

impl WorkerPool {
    pub fn new(
        budgets: Arc<PluginBudgets>,
        wakeup: Arc<Wakeup>,
        observers: Arc<Observers>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        let worker_slots = budgets.worker_slots().clone();
        Self {
            worker_slots,
            budgets,
            active_jobs: Arc::new(AtomicUsize::new(0)),
            active_deferred: Arc::new(AtomicUsize::new(0)),
            active_threads: Arc::new(AtomicUsize::new(0)),
            panicked_workers: Arc::new(AtomicUsize::new(0)),
            completions: Arc::default(),
            wakeup,
            observers,
            clock,
            queue: Arc::new((Mutex::default(), Condvar::new())),
        }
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
        let plugin_slot = accounts
            .slots
            .reserve(1)
            .map_err(|_| HostError::new(FaultCode::Limit, "plugin worker capacity exhausted"))?;
        let worker_slot = if is_worker {
            Some(
                self.worker_slots
                    .reserve(1)
                    .map_err(|_| HostError::new(FaultCode::Limit, "worker pool exhausted"))?,
            )
        } else {
            None
        };
        let arg_room = accounts
            .pending_bytes
            .reserve(request.arg_bytes)
            .map_err(|_| HostError::new(FaultCode::Limit, "worker pending byte budget full"))?;
        let result_room = accounts
            .pending_bytes
            .reserve(request.limits.max_result_bytes)
            .map_err(|_| HostError::new(FaultCode::Limit, "worker result byte budget full"))?;

        match request.work {
            PendingWork::Worker(job) => {
                self.active_jobs.fetch_add(1, Ordering::AcqRel);
                let exit_resources = ExitResources {
                    _plugin_slot: plugin_slot,
                    _worker_slot: worker_slot,
                    _arg_room: arg_room,
                    counter: self.active_jobs.clone(),
                };
                let exit_guard = ExitGuard::new(move || drop(exit_resources));
                let slot = DeliverySlot::new_armed(
                    request.key,
                    request.session_scoped,
                    request.limits,
                    result_room,
                    self.completions.clone(),
                    self.wakeup.clone(),
                );
                let queued = QueuedJob {
                    plugin: request.plugin,
                    job,
                    cancel: request.cancel,
                    slot: slot.clone(),
                    exit_guard,
                };
                self.enqueue_worker(queued)?;
                Ok(slot)
            }
            PendingWork::Deferred(submit) => {
                self.active_deferred.fetch_add(1, Ordering::AcqRel);
                let exit_holder = Arc::new(Mutex::new(Some(ExitResources {
                    _plugin_slot: plugin_slot,
                    _worker_slot: None,
                    _arg_room: arg_room,
                    counter: self.active_deferred.clone(),
                })));
                let exit_for_guard = exit_holder.clone();
                let exit_guard = ExitGuard::new(move || {
                    drop(lock(&exit_for_guard).take());
                });

                let slot = DeliverySlot::new_staging(
                    request.key,
                    request.session_scoped,
                    request.limits,
                    result_room,
                    self.completions.clone(),
                    self.wakeup.clone(),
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
                        self.panicked_workers.fetch_add(1, Ordering::AcqRel);
                        self.budgets.retire(request.plugin);
                        let fault_msg = safe_panic_message(Phase::Task);
                        let (fault, _) =
                            Fault::new_redacted(FaultCode::Internal, Phase::Task, fault_msg);
                        self.observers.emit_fault(fault, self.clock.monotonic_ms());
                        Err(HostError::new(FaultCode::Internal, fault_msg))
                    }
                }
            }
        }
    }

    fn enqueue_worker(&self, queued: QueuedJob) -> Result<(), HostError> {
        let mut q = lock(&self.queue.0);
        if q.shutdown {
            return Err(HostError::new(
                FaultCode::Unavailable,
                "worker pool has shut down",
            ));
        }
        q.jobs.push_back(queued);
        if q.idle_threads == 0 && q.live_threads < self.worker_slots.limit() {
            q.next_thread_id = q.next_thread_id.saturating_add(1);
            let thread_num = q.next_thread_id;
            let queue = self.queue.clone();
            let active_threads = self.active_threads.clone();
            let panicked_workers = self.panicked_workers.clone();
            let budgets = self.budgets.clone();
            let observers = self.observers.clone();
            let clock = self.clock.clone();

            let spawn = thread::Builder::new()
                .name(format!("perigee-worker-{thread_num}"))
                .spawn(move || {
                    worker_thread_loop(
                        queue,
                        active_threads,
                        panicked_workers,
                        budgets,
                        observers,
                        clock,
                    );
                });
            match spawn {
                Ok(_) => {
                    q.live_threads += 1;
                    self.active_threads.fetch_add(1, Ordering::AcqRel);
                }
                Err(_) if q.live_threads == 0 => {
                    // Roll back the queued job (drops ExitGuard & reservations).
                    let _ = q.jobs.pop_back();
                    return Err(HostError::new(
                        FaultCode::Unavailable,
                        "failed to spawn worker thread",
                    ));
                }
                Err(_) => {
                    // Existing live workers will pick up the queued job.
                }
            }
        }
        self.queue.1.notify_one();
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
            active_threads: self.active_threads.load(Ordering::Acquire),
            panicked_workers: self.panicked_workers.load(Ordering::Acquire),
            retired_plugins: self.budgets.retired_count(),
        }
    }

    /// Wake idle threads and discard queued work. Running jobs own their exit guards and
    /// may outlive the engine if they ignore cancellation. Never join them on the engine.
    pub fn shutdown(&self) {
        let jobs = {
            let mut q = lock(&self.queue.0);
            q.shutdown = true;
            self.queue.1.notify_all();
            std::mem::take(&mut q.jobs)
        };
        for pending in jobs {
            pending.slot.retire();
            pending.cancel.cancel();
        }
        lock(&self.completions).clear();
    }
}

impl Drop for WorkerPool {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn worker_thread_loop(
    queue: Arc<(Mutex<WorkerQueue>, Condvar)>,
    active_threads: Arc<AtomicUsize>,
    panicked_workers: Arc<AtomicUsize>,
    budgets: Arc<PluginBudgets>,
    observers: Arc<Observers>,
    clock: Arc<dyn Clock>,
) {
    loop {
        let item = {
            let mut q = lock(&queue.0);
            q.idle_threads += 1;
            while q.jobs.is_empty() && !q.shutdown {
                q = queue.1.wait(q).unwrap_or_else(PoisonError::into_inner);
            }
            q.idle_threads -= 1;
            if let Some(item) = q.jobs.pop_front() {
                item
            } else {
                q.live_threads = q.live_threads.saturating_sub(1);
                active_threads.fetch_sub(1, Ordering::AcqRel);
                return;
            }
        };

        let QueuedJob {
            plugin,
            job,
            cancel,
            slot,
            exit_guard,
        } = item;

        let outcome = catch_unwind(AssertUnwindSafe(|| job(cancel)));
        match outcome {
            Ok(result) => {
                let _ = slot.deliver(result);
                drop(exit_guard);
            }
            Err(_) => {
                // Never inspect or forward panic payload strings (may hold private data).
                panicked_workers.fetch_add(1, Ordering::AcqRel);
                budgets.retire(plugin);
                let fault_msg = safe_panic_message(Phase::Task);
                let (fault, _) = Fault::new_redacted(FaultCode::Internal, Phase::Task, fault_msg);
                observers.emit_fault(fault, clock.monotonic_ms());
                let _ = slot.deliver(Err(ModuleFault::internal(fault_msg)));
                drop(exit_guard);
                // Retire this OS thread so potentially corrupted thread-local state is never reused.
                let mut q = lock(&queue.0);
                q.live_threads = q.live_threads.saturating_sub(1);
                active_threads.fetch_sub(1, Ordering::AcqRel);
                return;
            }
        }
    }
}

struct PendingTask {
    key: TaskKey,
    deadline_ms: u64,
    session_scoped: bool,
    grant_epoch: GrantEpoch,
    required_grants: Vec<String>,
    cancel: CancelFlag,
    slot: Arc<DeliverySlot>,
}

/// Per-context table of in-flight async tasks with deterministic deadline and cancellation tracking.
#[derive(Default)]
pub(crate) struct TaskTable {
    next_id: u64,
    tasks: BTreeMap<TaskId, PendingTask>,
}

impl TaskTable {
    pub fn allocate_id(&mut self) -> Result<TaskId, HostError> {
        let next = self
            .next_id
            .checked_add(1)
            .ok_or_else(|| HostError::new(FaultCode::Limit, "too many tasks"))?;
        self.next_id = next;
        Ok(TaskId(next))
    }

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
            },
        );
    }

    /// Earliest pending task deadline for `Next::Until`.
    pub fn next_deadline(&self) -> Option<u64> {
        self.tasks.values().map(|task| task.deadline_ms).min()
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
                expired.push((task.key, ModuleFault::deadline("task deadline exceeded")));
            }
        }
        expired
    }

    /// Cancels one task on explicit script request. Retires delivery rights first, cancels the
    /// worker flag, and enqueues a single next-turn `Cancelled` outcome if the caller won the race.
    pub fn cancel_task(&mut self, id: TaskId, pool: &WorkerPool) {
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

    /// Cancels and removes every task belonging to any of `owners` (e.g. on `release_owner`).
    /// Never delivers a reply to released owners.
    pub fn release_owners(&mut self, owners: &[OwnerId]) {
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
            self.tasks.remove(&completion.key.task);
        } else if !grants_ok && let Some(task) = self.tasks.remove(&completion.key.task) {
            task.slot.retire();
            task.cancel.cancel();
        }
        valid
    }

    pub fn len(&self) -> usize {
        self.tasks.len()
    }

    /// Retires and cancels every task in this context without delivering replies.
    pub fn clear(&mut self) {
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
