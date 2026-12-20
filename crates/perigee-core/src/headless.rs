//! Headless execution contexts (no renderer, no UI tree) and bounded host-event routing.

use std::collections::{BTreeSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use perigee_pack::BundleSnapshot;
use perigee_sdk::limits::{Limits, Pool, Reservation};
use perigee_sdk::{CancelFlag, ContextKind, ContextScope, LifecycleEvent, Reply};
use perigee_types::error::{Diagnostic, FaultCode, Phase};
use perigee_types::{
    Clock, ComponentId, ContextGen, Env, EventSet, Fault, HostEvent, MountGen, NodeId, OpId,
    OwnerId, PropId, SessionGen, StreamId, SurfaceId, TaskId, Value, ValueLimits,
};
use perigee_vm::{Host, HostError, ModuleCallOutcome, ScriptInput, ScriptVm, VmConfig, VmFault};

use crate::engine::{Account, Ports, Refused};
use crate::modules::{ModuleHost, OwnerTree};
use crate::observer::Observers;
use crate::queue::weight;
use crate::streams::{ReadyStreamEvent, StreamHub, StreamTable};
use crate::tick::Wakeup;
use crate::workers::{SubmitRequest, TaskCompletion, TaskKey, TaskTable, WorkerPool};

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
}

impl HeadlessRequest {
    pub fn new(bundle: Arc<BundleSnapshot>, env: Env) -> Self {
        Self {
            bundle,
            env,
            input: None,
            deadline_ms: None,
            channels: Vec::new(),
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
        if ValueLimits::WIRE.check(&event.payload).is_err() {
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
}

impl HeadlessMailbox {
    pub fn new(id: HeadlessId, initial_channels: Vec<String>) -> Self {
        Self {
            id,
            closed: AtomicBool::new(false),
            cancelled: AtomicBool::new(false),
            disposed: AtomicBool::new(false),
            channels: Mutex::new(initial_channels.into_iter().collect()),
        }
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
    pub mail: Arc<HeadlessMailbox>,
    pub start_seq: u64,
    owners: OwnerTree,
    modules: ModuleHost,
    tasks: TaskTable,
    streams: StreamTable,
    pending_stream_events: VecDeque<ReadyStreamEvent>,
    deadline_ms: Option<u64>,
    again: bool,
    _context: Reservation,
}

impl HeadlessContext {
    pub fn start(
        arrival: HeadlessArrival,
        session: SessionGen,
        ports: &Ports,
    ) -> Result<Self, VmFault> {
        let limits = &ports.limits;
        let components = ports.registry.components();
        let vm = ports.factory.create(VmConfig {
            heap: arrival.heap,
            turn_ms: limits.turn_ms,
            turn_elapsed_ms: limits.turn_elapsed_ms,
            clock: ports.clock.clone(),
            components: components.clone(),
            scripts: ports.registry.scripts().clone(),
            debug: ports.debug,
        })?;
        let program = arrival.bundle.program(&ports.installed);
        let context_gen = arrival.mail.id.context;
        let scope = ContextScope {
            kind: ContextKind::Headless,
            pack: program.pack.clone(),
            surface: SurfaceId(0),
            mount: MountGen(0),
            context: context_gen,
            session,
            clock: ports.clock.clone(),
            limits: Default::default(),
        };
        let modules = ModuleHost::new(scope, program.modules.clone(), ports.registry.clone());
        let deadline_ms = arrival
            .deadline_ms
            .map(|ms| ports.clock.monotonic_ms().saturating_add(ms));

        let mut ctx = Self {
            vm,
            mail: arrival.mail,
            start_seq: arrival.start_seq,
            owners: OwnerTree::default(),
            modules,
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
        self.again || !self.pending_stream_events.is_empty() || self.streams.has_pending()
    }

    pub fn on_session_change(&mut self, new_session: SessionGen, ports: &Ports) {
        let now = ports.clock.monotonic_ms();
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
    }

    pub fn deliver_completion(
        &mut self,
        completion: TaskCompletion,
        current_session: SessionGen,
        ports: &Ports,
    ) -> Result<(), VmFault> {
        let owner_alive = self.owners.is_alive(completion.key.owner);
        if !self
            .tasks
            .accept_completion(&completion, owner_alive, current_session)
        {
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

    pub fn turn(
        &mut self,
        current_session: SessionGen,
        ports: &Ports,
    ) -> Result<bool, HeadlessEnd> {
        if self.mail.is_cancelled() {
            return Err(HeadlessEnd::Cancelled);
        }
        if self.mail.is_disposed() {
            return Err(HeadlessEnd::Completed);
        }
        self.check_deadline(ports).map_err(HeadlessEnd::Failed)?;
        let now = ports.clock.monotonic_ms();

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
            current_session,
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
        let mut again = false;
        let mut host = HeadlessHost {
            owners: &mut self.owners,
            modules: &mut self.modules,
            tasks: &mut self.tasks,
            streams: &mut self.streams,
            workers: &ports.workers,
            stream_hub: &ports.streams,
            observers: &ports.observers,
            clock: &*ports.clock,
            deadline_ms: self.deadline_ms,
            again: &mut again,
        };
        let result = run(&mut *self.vm, &mut host);
        self.check_deadline(ports)?;
        if result.is_ok() {
            self.again |= again;
        }
        result
    }

    pub fn dispose(mut self, ports: &Ports) {
        self.tasks.clear();
        self.streams.clear();
        let mut again = false;
        let mut host = HeadlessHost {
            owners: &mut self.owners,
            modules: &mut self.modules,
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
    }
}

struct HeadlessHost<'a> {
    owners: &'a mut OwnerTree,
    modules: &'a mut ModuleHost,
    tasks: &'a mut TaskTable,
    streams: &'a mut StreamTable,
    workers: &'a WorkerPool,
    stream_hub: &'a StreamHub,
    observers: &'a Observers,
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

impl Host for HeadlessHost<'_> {
    fn open_owner(&mut self, parent: OwnerId) -> Result<OwnerId, HostError> {
        self.owners.open(parent)
    }

    fn release_owner(&mut self, owner: OwnerId) -> Result<(), HostError> {
        let released = self.owners.release(owner)?;
        self.tasks.release_owners(&released);
        self.streams.release_owners(&released);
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

    fn call_module(
        &mut self,
        owner: OwnerId,
        module: &str,
        op: OpId,
        args: Value,
        timeout_ms: Option<u64>,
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
        let cancel = CancelFlag::new();
        let prepared = self
            .modules
            .call(owner, module, op, args, timeout_ms, cancel.clone())?;
        let scope = self.modules.scope();
        match prepared.reply {
            Reply::Ready(value) => Ok(ModuleCallOutcome::Ready(value)),
            Reply::Pending(work) => {
                let task_id = self.tasks.allocate_id()?;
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
                    work,
                })?;
                let deadline_ms = self
                    .clock
                    .monotonic_ms()
                    .saturating_add(prepared.timeout_ms);
                self.tasks
                    .insert(key, deadline_ms, prepared.session_scoped, cancel, slot);
                Ok(ModuleCallOutcome::Pending(task_id))
            }
            Reply::Stream(subscription) => {
                let opened = self.streams.open(
                    &prepared.plugin,
                    owner,
                    scope.session,
                    prepared.session_scoped,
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

    fn cancel_task(&mut self, task: TaskId) {
        self.tasks.cancel_task(task, self.workers);
    }

    fn close_stream(&mut self, stream: StreamId) {
        self.streams.close_stream(stream);
    }

    fn request_stream_snapshot(&mut self, stream: StreamId) {
        self.streams.request_snapshot(stream);
    }
}
