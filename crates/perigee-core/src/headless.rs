//! Headless execution contexts (no renderer, no UI tree) and bounded host-event routing.

use std::collections::{BTreeSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use perigee_pack::BundleSnapshot;
use perigee_sdk::limits::{Limits, Pool, Reservation};
use perigee_sdk::{
    CancelFlag, ContextKind, ContextScope, GrantSet, LifecycleEvent, Reply, enter_call,
};
use perigee_types::error::{Diagnostic, FaultCode, Phase};
use perigee_types::{
    Clock, ComponentId, ContextGen, Env, EventSet, Fault, GrantEpoch, HostEvent, MountGen, NodeId,
    OpId, OwnerId, PropId, SessionGen, StreamId, SurfaceId, TaskId, Value, ValueLimits,
};
use perigee_vm::{
    Host, HostError, ModuleCallOutcome, ScriptInput, ScriptSpan, ScriptVm, VmConfig, VmFault,
};

use crate::engine::{Account, Ports, Refused};
use crate::handles::{ClosedHandle, HandleTable};
use crate::measure::{CallSpan, Settings, script_span};
use crate::modules::{ModuleHost, OwnerTree};
use crate::observer::Observers;
use crate::queue::weight;
use crate::streams::{ReadyStreamEvent, StreamHub, StreamTable};
use crate::tick::Wakeup;
use crate::trace::Stage;
use crate::workers::{SubmitRequest, TaskCompletion, TaskKey, TaskTable, WorkerPool, next_call};

/// Unique identifier for a headless execution context.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HeadlessId {
    pub context: ContextGen,
}

/// Request to start a headless execution context without a renderer.
pub struct HeadlessRequest {
    pub bundle: Arc<BundleSnapshot>,
    pub env: Env,
    pub input: Option<Value>,
    pub deadline_ms: Option<u64>,
    pub channels: Vec<String>,
    pub grants: GrantSet,
    pub session: Option<SessionGen>,
}

impl HeadlessRequest {
    pub fn new(bundle: Arc<BundleSnapshot>, env: Env) -> Self {
        Self {
            bundle,
            env,
            input: None,
            deadline_ms: None,
            channels: Vec::new(),
            grants: GrantSet::new(),
            session: None,
        }
    }

    pub fn input(mut self, value: Value) -> Self {
        self.input = Some(value);
        self
    }

    pub fn deadline_ms(mut self, deadline_ms: u64) -> Self {
        self.deadline_ms = Some(deadline_ms);
        self
    }

    pub fn channel(mut self, channel: impl Into<String>) -> Self {
        self.channels.push(channel.into());
        self
    }

    pub fn channels(mut self, channels: impl IntoIterator<Item = String>) -> Self {
        self.channels.extend(channels);
        self
    }

    pub fn grant(mut self, grant: impl Into<String>) -> Self {
        self.grants.insert(grant);
        self
    }

    pub fn grants(mut self, grants: GrantSet) -> Self {
        self.grants = grants;
        self
    }

    pub fn session(mut self, session: SessionGen) -> Self {
        self.session = Some(session);
        self
    }
}

/// Accounting snapshot for host-event routing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HostEventStats {
    pub queued_events: usize,
    pub queued_bytes: Account,
    pub delivered: usize,
    pub dropped_expired: usize,
    pub dropped_no_consumer: usize,
    pub dropped_stale: usize,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) struct QueuedHostEvent {
    pub seq: u64,
    pub event: HostEvent,
    pub _room: Reservation,
}

/// Bounded FIFO queue for native host events with expiry and restart-staleness checks.
pub(crate) struct HostEventQueue {
    max_items: usize,
    bytes: Pool,
    seq: AtomicU64,
    items: Mutex<VecDeque<QueuedHostEvent>>,
    delivered: AtomicUsize,
    dropped_expired: AtomicUsize,
    dropped_no_consumer: AtomicUsize,
    dropped_stale: AtomicUsize,
    wakeup: Arc<Wakeup>,
}

impl HostEventQueue {
    pub fn new(limits: &Limits, queued_pool: &Pool, wakeup: Arc<Wakeup>) -> Self {
        Self {
            max_items: limits.surface_messages,
            bytes: queued_pool.split(limits.surface_bytes),
            seq: AtomicU64::new(0),
            items: Mutex::default(),
            delivered: AtomicUsize::new(0),
            dropped_expired: AtomicUsize::new(0),
            dropped_no_consumer: AtomicUsize::new(0),
            dropped_stale: AtomicUsize::new(0),
            wakeup,
        }
    }

    /// Allocates a monotonic causal sequence number shared between context starts and host events.
    pub fn next_seq(&self) -> u64 {
        self.seq.fetch_add(1, Ordering::AcqRel) + 1
    }

    pub fn enqueue(&self, event: HostEvent, now_ms: u64) -> Result<(), Refused> {
        if event.channel.is_empty() {
            return Err(Refused::Invalid("host event channel must not be empty"));
        }
        if ValueLimits::WIRE.check_plain(&event.payload).is_err() {
            return Err(Refused::Invalid("invalid host event payload"));
        }
        if event.is_expired(now_ms) {
            self.dropped_expired.fetch_add(1, Ordering::Relaxed);
            return Ok(());
        }
        let size = event.channel.len().saturating_add(weight(&event.payload));
        let mut items = lock(&self.items);
        if items.len() >= self.max_items {
            return Err(Refused::Full);
        }
        let room = self.bytes.reserve(size).map_err(|_| Refused::Full)?;
        let seq = self.next_seq();
        items.push_back(QueuedHostEvent {
            seq,
            event,
            _room: room,
        });
        drop(items);
        self.wakeup.notify();
        Ok(())
    }

    pub fn drain(&self) -> Vec<QueuedHostEvent> {
        lock(&self.items).drain(..).collect()
    }

    pub fn clear(&self) {
        lock(&self.items).clear();
    }

    pub fn has_pending(&self) -> bool {
        !lock(&self.items).is_empty()
    }

    pub fn record_delivered(&self) {
        self.delivered.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_expired(&self) {
        self.dropped_expired.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_no_consumer(&self) {
        self.dropped_no_consumer.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_stale(&self) {
        self.dropped_stale.fetch_add(1, Ordering::Relaxed);
    }

    pub fn stats(&self) -> HostEventStats {
        HostEventStats {
            queued_events: lock(&self.items).len(),
            queued_bytes: (&self.bytes).into(),
            delivered: self.delivered.load(Ordering::Relaxed),
            dropped_expired: self.dropped_expired.load(Ordering::Relaxed),
            dropped_no_consumer: self.dropped_no_consumer.load(Ordering::Relaxed),
            dropped_stale: self.dropped_stale.load(Ordering::Relaxed),
        }
    }
}

/// Control mailbox shared between `EngineHandle` and a headless context.
pub(crate) struct HeadlessMailbox {
    pub id: HeadlessId,
    closed: AtomicBool,
    cancelled: AtomicBool,
    disposed: AtomicBool,
    channels: Mutex<BTreeSet<String>>,
    grants: Mutex<(GrantSet, bool)>,
}

impl HeadlessMailbox {
    pub fn new(id: HeadlessId, initial_channels: Vec<String>, initial_grants: GrantSet) -> Self {
        Self {
            id,
            closed: AtomicBool::new(false),
            cancelled: AtomicBool::new(false),
            disposed: AtomicBool::new(false),
            channels: Mutex::new(initial_channels.into_iter().collect()),
            grants: Mutex::new((initial_grants, false)),
        }
    }

    pub fn set_grants(&self, grants: GrantSet) -> Result<(), Refused> {
        if self.closed.load(Ordering::Acquire) {
            return Err(Refused::NoMount);
        }
        let mut guard = lock(&self.grants);
        guard.0 = grants;
        guard.1 = true;
        Ok(())
    }

    pub fn grant(&self, grant: &str) -> Result<(), Refused> {
        if self.closed.load(Ordering::Acquire) {
            return Err(Refused::NoMount);
        }
        let mut guard = lock(&self.grants);
        guard
            .0
            .try_insert(grant)
            .map_err(|err| Refused::Invalid(err.why))?;
        guard.1 = true;
        Ok(())
    }

    pub fn revoke_grant(&self, grant: &str) -> Result<bool, Refused> {
        if self.closed.load(Ordering::Acquire) {
            return Err(Refused::NoMount);
        }
        let mut guard = lock(&self.grants);
        let removed = guard.0.remove(grant);
        if removed {
            guard.1 = true;
        }
        Ok(removed)
    }

    pub fn current_grants(&self) -> GrantSet {
        let mut guard = lock(&self.grants);
        guard.1 = false;
        guard.0.clone()
    }

    pub fn take_grants_if_dirty(&self) -> Option<GrantSet> {
        let mut guard = lock(&self.grants);
        if guard.1 {
            guard.1 = false;
            Some(guard.0.clone())
        } else {
            None
        }
    }

    pub fn has_pending_grants(&self) -> bool {
        lock(&self.grants).1
    }

    pub fn cancel(&self) -> Result<(), Refused> {
        if self.closed.load(Ordering::Acquire) {
            return Err(Refused::NoMount);
        }
        self.cancelled.store(true, Ordering::Release);
        Ok(())
    }

    pub fn dispose(&self) -> Result<(), Refused> {
        if self.closed.load(Ordering::Acquire) {
            return Err(Refused::NoMount);
        }
        self.disposed.store(true, Ordering::Release);
        Ok(())
    }

    pub fn subscribe(&self, channel: String) -> Result<(), Refused> {
        if self.closed.load(Ordering::Acquire)
            || self.disposed.load(Ordering::Acquire)
            || self.cancelled.load(Ordering::Acquire)
        {
            return Err(Refused::NoMount);
        }
        lock(&self.channels).insert(channel);
        Ok(())
    }

    pub fn unsubscribe(&self, channel: &str) -> Result<(), Refused> {
        if self.closed.load(Ordering::Acquire) {
            return Err(Refused::NoMount);
        }
        lock(&self.channels).remove(channel);
        Ok(())
    }

    pub fn is_subscribed(&self, channel: &str) -> bool {
        lock(&self.channels).contains(channel)
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    pub fn is_disposed(&self) -> bool {
        self.disposed.load(Ordering::Acquire)
    }

    pub fn close(&self) {
        self.closed.store(true, Ordering::Release);
        lock(&self.channels).clear();
    }
}

/// Admitted headless context waiting for its first turn on the engine thread.
pub(crate) struct HeadlessArrival {
    pub mail: Arc<HeadlessMailbox>,
    pub session: SessionGen,
    pub start_seq: u64,
    pub bundle: Arc<BundleSnapshot>,
    pub env: Env,
    pub input: Option<(Value, Reservation)>,
    pub deadline_ms: Option<u64>,
    pub heap: Reservation,
    pub context: Reservation,
}

/// How a headless context terminates.
pub(crate) enum HeadlessEnd {
    Completed,
    Cancelled,
    Failed(VmFault),
}

const DEADLINE_MESSAGE: &str = "headless context deadline exceeded";

fn expired(deadline_ms: Option<u64>, clock: &dyn Clock) -> bool {
    deadline_ms.is_some_and(|deadline| clock.monotonic_ms() >= deadline)
}

/// One live headless execution context on the engine thread.
pub(crate) struct HeadlessContext {
    vm: Box<dyn ScriptVm>,
    settings: Settings,
    pub mail: Arc<HeadlessMailbox>,
    pub start_seq: u64,
    pack_id: String,
    manifest_grants: Vec<String>,
    session: SessionGen,
    owners: OwnerTree,
    modules: ModuleHost,
    handles: HandleTable,
    tasks: TaskTable,
    streams: StreamTable,
    pending_stream_events: VecDeque<ReadyStreamEvent>,
    deadline_ms: Option<u64>,
    again: bool,
    _context: Reservation,
}

impl HeadlessContext {
    pub fn start(arrival: HeadlessArrival, ports: &Ports) -> Result<Self, VmFault> {
        let limits = &ports.limits;
        let components = ports.registry.components();
        let turns = limits.live_turns.revision();
        let times = limits.turn_times();
        let mut vm = ports.factory.create(VmConfig {
            heap: arrival.heap,
            turn_ms: times.turn_ms,
            turn_elapsed_ms: times.turn_elapsed_ms,
            first_turn_ms: Some(times.first_turn_ms),
            first_turn_elapsed_ms: Some(times.first_turn_elapsed_ms),
            clock: ports.clock.clone(),
            components: components.clone(),
            scripts: ports.registry.scripts().clone(),
            methods: ports.registry.handle_methods().clone(),
            debug: ports.debug,
        })?;
        let settings = Settings::first(turns, &ports.observers, &mut *vm);
        let program = arrival.bundle.program(&ports.installed);
        let context_gen = arrival.mail.id.context;
        let user_grants = arrival.mail.current_grants();
        let effective = ports
            .grant_policy
            .effective(&program.pack, &program.grants, &user_grants);
        let session = arrival.session;
        let scope = ContextScope {
            kind: ContextKind::Headless,
            pack: program.pack.clone(),
            surface: SurfaceId(0),
            mount: MountGen(0),
            context: context_gen,
            session,
            grant_epoch: GrantEpoch(0),
            grants: effective.into_set(),
            clock: ports.clock.clone(),
            limits: Default::default(),
        };
        let modules = ModuleHost::new(
            scope,
            program.modules.clone(),
            ports.registry.clone(),
            ports.workers.budgets().clone(),
        );
        let handles = HandleTable::new(limits.handles_per_context, ports.handles.clone());
        let deadline_ms = arrival
            .deadline_ms
            .map(|ms| ports.clock.monotonic_ms().saturating_add(ms));

        let mut ctx = Self {
            vm,
            settings,
            mail: arrival.mail,
            start_seq: arrival.start_seq,
            pack_id: program.pack.clone(),
            manifest_grants: program.grants.clone(),
            session,
            owners: OwnerTree::default(),
            modules,
            handles,
            tasks: TaskTable::default(),
            streams: StreamTable::new(context_gen),
            pending_stream_events: VecDeque::new(),
            deadline_ms,
            again: false,
            _context: arrival.context,
        };

        let env = ScriptInput::Env(Arc::new(arrival.env));
        ctx.enter(ports, |vm, host| vm.dispatch(&env, host))?;
        if let Some((value, _room)) = arrival.input {
            ctx.enter(ports, |vm, host| {
                vm.dispatch(&ScriptInput::Data(value), host)
            })?;
        }
        ctx.enter(ports, |vm, host| vm.mount(&program, host))?;
        ports
            .observers
            .emit_lifecycle(LifecycleEvent::HeadlessStarted {
                context: context_gen,
            });
        Ok(ctx)
    }

    pub fn context_gen(&self) -> ContextGen {
        self.mail.id.context
    }

    pub fn session(&self) -> SessionGen {
        self.session
    }

    pub fn is_subscribed(&self, channel: &str) -> bool {
        self.mail.is_subscribed(channel)
    }

    pub fn can_dispatch(&self, ports: &Ports) -> bool {
        !self.mail.is_cancelled()
            && !self.mail.is_disposed()
            && !expired(self.deadline_ms, &*ports.clock)
    }

    fn check_deadline(&self, ports: &Ports) -> Result<(), VmFault> {
        if expired(self.deadline_ms, &*ports.clock) {
            return Err(VmFault::new(
                FaultCode::Deadline,
                Phase::Task,
                DEADLINE_MESSAGE,
            ));
        }
        Ok(())
    }

    pub fn next_deadline(&self) -> Option<u64> {
        [self.deadline_ms, self.tasks.next_deadline()]
            .into_iter()
            .flatten()
            .min()
    }

    pub fn has_pending_work(&self) -> bool {
        self.again
            || !self.pending_stream_events.is_empty()
            || self.streams.has_pending()
            || self.mail.has_pending_grants()
    }

    pub fn apply_grants(&mut self, ports: &Ports) {
        let Some(user_grants) = self.mail.take_grants_if_dirty() else {
            return;
        };
        let new_effective =
            ports
                .grant_policy
                .effective(&self.pack_id, &self.manifest_grants, &user_grants);
        if new_effective.as_set() == self.modules.active_grants() {
            return;
        }
        let revoked = !self
            .modules
            .active_grants()
            .is_subset(new_effective.as_set());
        let epoch = GrantEpoch(self.modules.scope().grant_epoch.0.saturating_add(1));
        self.modules
            .on_grants_changed(epoch, new_effective.as_set().clone());
        if revoked {
            self.tasks.on_grants_changed(new_effective.as_set());
            let removed_streams = self.streams.on_grants_changed(new_effective.as_set());
            self.pending_stream_events
                .retain(|ev| !removed_streams.contains(&ev.stream));
            let closed = self.handles.retire_missing_grants(new_effective.as_set());
            release_closed_handles(&mut self.modules, closed);
            ports
                .observers
                .emit_lifecycle(LifecycleEvent::GrantRevoked {
                    context: self.context_gen(),
                    epoch,
                });
        }
    }

    pub fn on_session_change(&mut self, new_session: SessionGen, ports: &Ports) {
        let now = ports.clock.monotonic_ms();
        self.session = new_session;
        self.modules.on_session_change(new_session);
        self.tasks.on_session_change(new_session, &ports.workers);
        let owners = &self.owners;
        let closed = self.streams.on_session_change(
            new_session,
            |owner| owners.is_alive(owner),
            &ports.observers,
            now,
        );
        self.pending_stream_events.extend(closed);
        // Nothing that the old session opened stays usable.
        self.retire_all_handles();
    }

    pub fn deliver_completion(
        &mut self,
        completion: TaskCompletion,
        ports: &Ports,
    ) -> Result<(), VmFault> {
        let owner_alive = self.owners.is_alive(completion.key.owner);
        if !self.tasks.accept_completion(
            &completion,
            owner_alive,
            self.session,
            self.modules.active_grants(),
        ) {
            return Ok(());
        }
        let now = ports.clock.monotonic_ms();
        let result = match completion.result {
            Ok(value) => Ok(value),
            Err(mf) => {
                let (fault, _) = Fault::from_module(mf, Phase::Task);
                ports.observers.emit_fault(fault, now);
                Err(fault)
            }
        };
        let input = ScriptInput::TaskResolved {
            task: completion.key.task,
            owner: completion.key.owner,
            result,
        };
        let outcome = self.enter(ports, |vm, host| vm.dispatch(&input, host));
        drop(completion._result_room);
        outcome
    }

    pub fn deliver_host_event(
        &mut self,
        channel: &str,
        payload: Value,
        ports: &Ports,
    ) -> Result<(), VmFault> {
        let data = Value::record([
            ("channel", Value::Str(channel.to_owned())),
            ("payload", payload),
        ]);
        let input = ScriptInput::Data(data);
        self.enter(ports, |vm, host| vm.dispatch(&input, host))
    }

    pub fn turn(&mut self, ports: &Ports) -> Result<bool, HeadlessEnd> {
        if self.mail.is_cancelled() {
            return Err(HeadlessEnd::Cancelled);
        }
        if self.mail.is_disposed() {
            return Err(HeadlessEnd::Completed);
        }
        self.check_deadline(ports).map_err(HeadlessEnd::Failed)?;
        let now = ports.clock.monotonic_ms();

        // Fire due engine-side timers (`ui.sleep` / `ui.clock`).
        for key in self.tasks.fire_due_timers(now, true) {
            if !self.owners.is_alive(key.owner) {
                continue;
            }
            let input = ScriptInput::TaskResolved {
                task: key.task,
                owner: key.owner,
                result: Ok(Value::Number(ports.clock.wall_ms() as f64)),
            };
            self.enter(ports, |vm, host| vm.dispatch(&input, host))
                .map_err(HeadlessEnd::Failed)?;
        }

        // Expire any tasks whose deadlines have passed.
        for (key, mf) in self.tasks.expire_due(now) {
            let (fault, _) = Fault::from_module(mf, Phase::Task);
            ports.observers.emit_fault(fault, now);
            let input = ScriptInput::TaskResolved {
                task: key.task,
                owner: key.owner,
                result: Err(fault),
            };
            self.enter(ports, |vm, host| vm.dispatch(&input, host))
                .map_err(HeadlessEnd::Failed)?;
        }

        // Drain owner-bound streams.
        let owners = &self.owners;
        let drained = self.streams.drain(
            self.session,
            self.modules.active_grants(),
            |owner| owners.is_alive(owner),
            &ports.streams,
            &ports.observers,
            now,
        );
        self.pending_stream_events.extend(drained);
        while let Some(ready) = self.pending_stream_events.pop_front() {
            if self.mail.is_cancelled() {
                return Err(HeadlessEnd::Cancelled);
            }
            if self.mail.is_disposed() {
                return Err(HeadlessEnd::Completed);
            }
            if !self.owners.is_alive(ready.owner) {
                continue;
            }
            let input = ScriptInput::StreamUpdate {
                stream: ready.stream,
                owner: ready.owner,
                event: ready.event,
            };
            self.enter(ports, |vm, host| vm.dispatch(&input, host))
                .map_err(HeadlessEnd::Failed)?;
        }

        if std::mem::take(&mut self.again) {
            self.enter(ports, |vm, host| vm.dispatch(&ScriptInput::Again, host))
                .map_err(HeadlessEnd::Failed)?;
        }

        Ok(self.has_pending_work())
    }

    fn enter(
        &mut self,
        ports: &Ports,
        run: impl FnOnce(&mut dyn ScriptVm, &mut dyn Host) -> Result<(), VmFault>,
    ) -> Result<(), VmFault> {
        self.check_deadline(ports)?;
        (self.settings).follow(&ports.limits, &ports.observers, &mut *self.vm);
        let mut again = false;
        let mut host = HeadlessHost {
            platform: ports.registry.platform(),
            owners: &mut self.owners,
            modules: &mut self.modules,
            handles: &mut self.handles,
            tasks: &mut self.tasks,
            streams: &mut self.streams,
            workers: &ports.workers,
            stream_hub: &ports.streams,
            observers: &ports.observers,
            clock: &*ports.clock,
            deadline_ms: self.deadline_ms,
            again: &mut again,
        };
        let timer = ports.observers.time(Stage::Vm);
        let result = run(&mut *self.vm, &mut host);
        drop(timer);
        if let Some(samples) = self.vm.take_samples() {
            ports.observers.emit_samples(self.modules.origin(), samples);
        }
        ports.observers.wake();
        result?;
        self.check_deadline(ports)?;
        self.again |= again;
        Ok(())
    }

    fn retire_all_handles(&mut self) {
        let closed = self.handles.retire_all();
        release_closed_handles(&mut self.modules, closed);
    }

    pub fn dispose(mut self, ports: &Ports) {
        self.tasks.clear();
        self.streams.clear();
        let mut again = false;
        let mut host = HeadlessHost {
            platform: ports.registry.platform(),
            owners: &mut self.owners,
            modules: &mut self.modules,
            handles: &mut self.handles,
            tasks: &mut self.tasks,
            streams: &mut self.streams,
            workers: &ports.workers,
            stream_hub: &ports.streams,
            observers: &ports.observers,
            clock: &*ports.clock,
            deadline_ms: self.deadline_ms,
            again: &mut again,
        };
        self.vm.dispose(&mut host);
        self.tasks.clear();
        self.streams.clear();
        self.retire_all_handles();
    }
}

impl Drop for HeadlessContext {
    fn drop(&mut self) {
        self.tasks.clear();
        self.streams.clear();
        self.retire_all_handles();
    }
}

fn release_closed_handles(modules: &mut ModuleHost, closed: Vec<ClosedHandle>) {
    for item in closed {
        for (lease_id, _) in item.leases {
            modules.revoke_lease(&item.provider, item.handle, lease_id);
        }
        modules.release_handle(&item.provider, item.handle);
    }
}

struct HeadlessHost<'a> {
    platform: perigee_types::schema::Platform,
    owners: &'a mut OwnerTree,
    modules: &'a mut ModuleHost,
    handles: &'a mut HandleTable,
    tasks: &'a mut TaskTable,
    streams: &'a mut StreamTable,
    workers: &'a WorkerPool,
    stream_hub: &'a StreamHub,
    observers: &'a Arc<Observers>,
    clock: &'a dyn Clock,
    deadline_ms: Option<u64>,
    again: &'a mut bool,
}

fn ui_unavailable() -> HostError {
    HostError::new(
        FaultCode::Unavailable,
        "UI tree operations are unavailable in headless contexts",
    )
}

impl HeadlessHost<'_> {
    fn run_module(
        &mut self,
        owner: OwnerId,
        module: &str,
        op: OpId,
        args: Value,
        timeout_ms: Option<u64>,
        span: &mut Option<CallSpan>,
    ) -> Result<ModuleCallOutcome, HostError> {
        if expired(self.deadline_ms, self.clock) {
            return Err(HostError::new(FaultCode::Deadline, DEADLINE_MESSAGE));
        }
        if !self.owners.is_alive(owner) {
            return Err(HostError::new(
                FaultCode::StaleHandle,
                "its scope was released",
            ));
        }
        let call = next_call();
        let _scope = enter_call(Some(call));
        let cancel = CancelFlag::new();
        let call_result = self.modules.call(
            owner,
            module,
            op,
            args,
            timeout_ms,
            cancel.clone(),
            self.handles,
        );
        let closed = self.handles.take_pending_closed();
        release_closed_handles(self.modules, closed);
        let prepared = call_result?;
        let scope = self.modules.scope();
        match prepared.reply {
            Reply::Ready(value) => Ok(ModuleCallOutcome::Ready(value)),
            Reply::Pending(work) => {
                let task_id = TaskId(call.0);
                let key = TaskKey {
                    surface: scope.surface,
                    mount: scope.mount,
                    context: scope.context,
                    owner,
                    task: task_id,
                    session: scope.session,
                };
                let slot = self.workers.submit(SubmitRequest {
                    key,
                    plugin: prepared.plugin,
                    arg_bytes: prepared.arg_bytes,
                    limits: prepared.limits,
                    session_scoped: prepared.session_scoped,
                    cancel: cancel.clone(),
                    timing: span.as_ref().map(CallSpan::job),
                    work,
                })?;
                let deadline_ms = self
                    .clock
                    .monotonic_ms()
                    .saturating_add(prepared.timeout_ms);
                self.tasks.insert(
                    key,
                    deadline_ms,
                    prepared.session_scoped,
                    prepared.grant_epoch,
                    prepared.required_grants,
                    cancel,
                    slot,
                    span.take().map(CallSpan::pending),
                );
                Ok(ModuleCallOutcome::Pending(task_id))
            }
            Reply::Stream(subscription) => {
                let opened = self.streams.open(
                    &prepared.plugin,
                    owner,
                    scope.session,
                    prepared.session_scoped,
                    prepared.grant_epoch,
                    prepared.required_grants,
                    prepared.limits,
                    cancel,
                    subscription,
                    self.stream_hub,
                )?;
                Ok(ModuleCallOutcome::Stream {
                    id: opened.id,
                    mode: opened.mode,
                    initial: opened.initial,
                })
            }
        }
    }
}

impl Host for HeadlessHost<'_> {
    fn open_owner(&mut self, parent: OwnerId) -> Result<OwnerId, HostError> {
        self.owners.open(parent)
    }

    fn release_owner(&mut self, owner: OwnerId) -> Result<(), HostError> {
        let released = self.owners.release(owner)?;
        self.tasks.release_owners(&released);
        self.streams.release_owners(&released);
        let closed = self.handles.retire_owners(&released);
        release_closed_handles(self.modules, closed);
        Ok(())
    }

    fn create(&mut self, _owner: OwnerId, _kind: ComponentId) -> Result<NodeId, HostError> {
        Err(ui_unavailable())
    }

    fn set(&mut self, _id: NodeId, _prop: PropId, _value: &Value) -> Result<(), HostError> {
        Err(ui_unavailable())
    }

    fn reset(&mut self, _id: NodeId, _prop: PropId) -> Result<(), HostError> {
        Err(ui_unavailable())
    }

    fn bind(&mut self, _id: NodeId, _events: EventSet) -> Result<(), HostError> {
        Err(ui_unavailable())
    }

    fn place(
        &mut self,
        _parent: NodeId,
        _id: NodeId,
        _before: Option<NodeId>,
    ) -> Result<(), HostError> {
        Err(ui_unavailable())
    }

    fn remove(&mut self, _id: NodeId) -> Result<(), HostError> {
        Err(ui_unavailable())
    }

    fn report(&mut self, fault: Fault, _diagnostic: Diagnostic) {
        self.observers.emit_fault(fault, self.clock.monotonic_ms());
    }

    fn warn(&mut self, _message: &str) {
        // Headless warnings never enter a UI boundary.
    }

    fn request_turn(&mut self) {
        *self.again = true;
    }

    fn has_module(&self, module: &str) -> bool {
        self.modules.has_module(module)
    }

    fn check_module_access(&self, module: &str) -> Result<(), HostError> {
        self.modules.check_module_access(module)
    }

    fn has_grant(&self, grant: &str) -> bool {
        self.modules.has_grant(grant)
    }

    fn module_arg_limits(&self, module: &str) -> perigee_types::ValueLimits {
        self.modules.module_arg_limits(module)
    }

    fn call_module(
        &mut self,
        owner: OwnerId,
        module: &str,
        op: OpId,
        args: Value,
        timeout_ms: Option<u64>,
    ) -> Result<ModuleCallOutcome, HostError> {
        let mut span = CallSpan::start(self.observers, self.modules, module, op);
        let result = self.run_module(owner, module, op, args, timeout_ms, &mut span);
        // A pending call takes it along.
        if let Some(span) = span {
            span.finish(result.as_ref().err().map(|error| error.code));
        }
        result
    }

    fn cancel_task(&mut self, task: TaskId) {
        self.tasks.cancel_task(task, self.workers);
    }

    fn close_stream(&mut self, stream: StreamId) {
        self.streams.close_stream(stream);
    }

    fn request_stream_snapshot(&mut self, stream: StreamId) {
        self.streams.request_snapshot(stream);
    }

    fn schedule_timer(
        &mut self,
        owner: OwnerId,
        delay_ms: u64,
        pause_when_detached: bool,
    ) -> Result<TaskId, HostError> {
        if !self.owners.is_alive(owner) {
            return Err(HostError::new(
                FaultCode::StaleHandle,
                "its scope was released",
            ));
        }
        let task_id = TaskId(next_call().0);
        let scope = self.modules.scope();
        let key = TaskKey {
            surface: scope.surface,
            mount: scope.mount,
            context: scope.context,
            owner,
            task: task_id,
            session: scope.session,
        };
        let now_ms = self.clock.monotonic_ms();
        self.tasks
            .schedule_timer(key, now_ms, delay_ms, pause_when_detached)?;
        Ok(task_id)
    }

    fn wall_ms(&self) -> i64 {
        self.clock.wall_ms()
    }

    fn clock_us(&self) -> u64 {
        self.observers.now_us()
    }

    fn cpu_us(&self) -> Option<u64> {
        self.observers.cpu_us()
    }

    fn span(&mut self, span: ScriptSpan) {
        script_span(self.observers, self.modules.origin(), span);
    }

    fn platform(&self) -> perigee_types::schema::Platform {
        self.platform
    }
}
