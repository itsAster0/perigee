#![forbid(unsafe_code)]

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use perigee_sdk::{
    Call, CancelFlag, ContextScope, DeliveryClosed, ExitGuard, Module, ModuleFactory, PendingWork,
    Plugin, PluginError, Registrar, Responder, SDK_VERSION, StreamControl, StreamSender,
    StreamUpdate, Subscription,
};
use perigee_types::{
    ModuleFault, ModuleLimits, ModuleSpec, SessionGen, StreamMode, Value, VersionRange,
};

use crate::modules::{WorkAdapter, WorkModule, work};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Deterministic latch for synchronizing worker tests without sleeps.
#[derive(Clone, Default)]
pub struct WorkLatch {
    state: Arc<(Mutex<bool>, Condvar)>,
}

impl WorkLatch {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn release(&self) {
        let (mutex, cv) = &*self.state;
        *lock(mutex) = true;
        cv.notify_all();
    }

    pub fn wait(&self) {
        let (mutex, cv) = &*self.state;
        let mut released = lock(mutex);
        while !*released {
            released = cv.wait(released).unwrap_or_else(PoisonError::into_inner);
        }
    }

    pub fn is_released(&self) -> bool {
        *lock(&self.state.0)
    }
}

/// Deterministic event counter with blocking wait for worker start/exit milestones.
#[derive(Clone, Default)]
pub struct CounterGate {
    state: Arc<(Mutex<usize>, Condvar)>,
}

impl CounterGate {
    pub fn inc(&self) -> usize {
        let (mutex, cv) = &*self.state;
        let mut count = lock(mutex);
        *count += 1;
        let value = *count;
        cv.notify_all();
        value
    }

    pub fn get(&self) -> usize {
        *lock(&self.state.0)
    }

    pub fn wait_at_least(&self, target: usize) {
        let (mutex, cv) = &*self.state;
        let mut count = lock(mutex);
        while *count < target {
            count = cv.wait(count).unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// Scripted behavior for the next `submit` call on [`FakeService`].
#[derive(Clone, Debug)]
pub enum SubmitBehavior {
    /// Accepts and delivers `{ status = "confirmed", op_id }` inline.
    InlineAccept,
    /// Refuses submission immediately before taking ownership of responder or exit guard.
    Refuse(ModuleFault),
    /// Accepts and holds the responder & exit guard in [`FakeService::take_deferred`].
    Defer,
    /// Accepts and commits the op in service state, then holds the responder so the caller times
    /// out unless reconciled.
    AcceptAndLoseResponse,
}

/// A live deferred submission held by [`FakeService`] for deterministic completion or drop tests.
pub struct DeferredCall {
    pub op_id: String,
    pub payload: String,
    pub session: SessionGen,
    pub cancel: CancelFlag,
    responder: Option<Responder>,
    exit_guard: Option<ExitGuard>,
}

impl DeferredCall {
    pub fn deliver_confirmed(&mut self) -> Result<(), DeliveryClosed> {
        let Some(responder) = self.responder.take() else {
            return Err(DeliveryClosed);
        };
        let value = Value::record([
            ("status", Value::Str("confirmed".to_owned())),
            ("op_id", Value::Str(self.op_id.clone())),
        ]);
        responder.deliver_ok(value)
    }

    pub fn deliver_err(&mut self, fault: ModuleFault) -> Result<(), DeliveryClosed> {
        let Some(responder) = self.responder.take() else {
            return Err(DeliveryClosed);
        };
        responder.deliver_err(fault)
    }

    /// Drops the responder without delivering a reply, keeping the exit guard if still held.
    pub fn drop_responder(&mut self) {
        self.responder = None;
    }

    /// Releases the running job's capacity guard.
    pub fn finish_exit(&mut self) {
        self.exit_guard = None;
    }

    pub fn has_exit_guard(&self) -> bool {
        self.exit_guard.is_some()
    }
}

/// Control handle for one active stream opened against [`FakeService`].
#[derive(Clone)]
pub struct StreamHandle {
    pub topic: String,
    pub mode: StreamMode,
    pub session: SessionGen,
    pub sender: StreamSender,
    pub cancel: CancelFlag,
    cancels: Arc<AtomicUsize>,
    snapshot_requests: Arc<AtomicUsize>,
}

impl StreamHandle {
    pub fn cancel_count(&self) -> usize {
        self.cancels.load(Ordering::Acquire)
    }

    pub fn snapshot_request_count(&self) -> usize {
        self.snapshot_requests.load(Ordering::Acquire)
    }
}

struct TrackingControl {
    cancels: Arc<AtomicUsize>,
    snapshot_requests: Arc<AtomicUsize>,
}

impl StreamControl for TrackingControl {
    fn cancel(&mut self) {
        self.cancels.fetch_add(1, Ordering::AcqRel);
    }

    fn request_snapshot(&mut self) {
        self.snapshot_requests.fetch_add(1, Ordering::AcqRel);
    }
}

/// Synthetic external service injected into [`WorkPlugin`] via factory injection.
///
/// Tracks committed operations independently of Luau commands and supports latch-held workers,
/// deferred completion, refusal, service stop and owner-bound state/ordered streams.
pub struct FakeService {
    opened: Mutex<Vec<ContextScope>>,
    sessions: Mutex<Vec<SessionGen>>,
    worker_latch: Mutex<Option<WorkLatch>>,
    worker_started: CounterGate,
    worker_exited: CounterGate,
    submit_behaviors: Mutex<VecDeque<SubmitBehavior>>,
    deferred: Mutex<VecDeque<DeferredCall>>,
    actual_sends: AtomicUsize,
    committed: Mutex<BTreeMap<String, String>>,
    stopped: AtomicBool,
    initial_state: Mutex<BTreeMap<String, (u64, String)>>,
    race_on_connect: Mutex<BTreeMap<String, (u64, String)>>,
    streams: Mutex<Vec<StreamHandle>>,
}

impl Default for FakeService {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeService {
    pub fn new() -> Self {
        Self {
            opened: Mutex::default(),
            sessions: Mutex::default(),
            worker_latch: Mutex::default(),
            worker_started: CounterGate::default(),
            worker_exited: CounterGate::default(),
            submit_behaviors: Mutex::default(),
            deferred: Mutex::default(),
            actual_sends: AtomicUsize::new(0),
            committed: Mutex::default(),
            stopped: AtomicBool::new(false),
            initial_state: Mutex::default(),
            race_on_connect: Mutex::default(),
            streams: Mutex::default(),
        }
    }

    pub fn opened_count(&self) -> usize {
        lock(&self.opened).len()
    }

    pub fn session_changes(&self) -> Vec<SessionGen> {
        lock(&self.sessions).clone()
    }

    /// Sets or clears a latch that pauses `compute` jobs whose input starts with `"hold:"`.
    pub fn set_worker_latch(&self, latch: Option<WorkLatch>) {
        *lock(&self.worker_latch) = latch;
    }

    pub fn worker_started(&self) -> &CounterGate {
        &self.worker_started
    }

    pub fn worker_exited(&self) -> &CounterGate {
        &self.worker_exited
    }

    /// Queues the behavior for the next `submit` invocation.
    pub fn push_submit_behavior(&self, behavior: SubmitBehavior) {
        lock(&self.submit_behaviors).push_back(behavior);
    }

    pub fn take_deferred(&self) -> Option<DeferredCall> {
        lock(&self.deferred).pop_front()
    }

    pub fn deferred_len(&self) -> usize {
        lock(&self.deferred).len()
    }

    /// Stops the service mid-call: rejects future submits and terminates all held deferred calls.
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        let held: Vec<DeferredCall> = lock(&self.deferred).drain(..).collect();
        for mut call in held {
            let _ = call.deliver_err(ModuleFault::unavailable("external service stopped"));
            call.finish_exit();
        }
    }

    /// Independent count of actual submissions accepted by the external service.
    pub fn actual_sends(&self) -> usize {
        self.actual_sends.load(Ordering::Acquire)
    }

    pub fn is_committed(&self, op_id: &str) -> bool {
        lock(&self.committed).contains_key(op_id)
    }

    pub fn set_initial_state(
        &self,
        topic: impl Into<String>,
        version: u64,
        value: impl Into<String>,
    ) {
        lock(&self.initial_state).insert(topic.into(), (version, value.into()));
    }

    /// Schedules an immediate racing snapshot pushed inside `connect` for `topic`.
    pub fn set_race_on_connect(
        &self,
        topic: impl Into<String>,
        version: u64,
        value: impl Into<String>,
    ) {
        lock(&self.race_on_connect).insert(topic.into(), (version, value.into()));
    }

    pub fn streams(&self) -> Vec<StreamHandle> {
        lock(&self.streams).clone()
    }

    pub fn streams_for(&self, topic: &str) -> Vec<StreamHandle> {
        lock(&self.streams)
            .iter()
            .filter(|handle| handle.topic == topic)
            .cloned()
            .collect()
    }
}

/// Plugin registering `@example/work` backed by an injected [`FakeService`].
pub struct WorkPlugin {
    service: Arc<FakeService>,
    spec: ModuleSpec,
}

impl Default for WorkPlugin {
    fn default() -> Self {
        Self::new(Arc::new(FakeService::new()))
    }
}

impl WorkPlugin {
    pub fn new(service: Arc<FakeService>) -> Self {
        Self {
            service,
            spec: work::spec(),
        }
    }

    pub fn with_limits(mut self, limits: ModuleLimits) -> Self {
        self.spec.limits = limits;
        self
    }

    pub fn service(&self) -> &Arc<FakeService> {
        &self.service
    }
}

impl Plugin for WorkPlugin {
    fn id(&self) -> &str {
        work::NAME
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar<'_>) -> Result<(), PluginError> {
        registrar.module(Arc::new(WorkFactory {
            service: self.service.clone(),
            spec: self.spec.clone(),
        }));
        registrar.script(work::SCRIPT);
        Ok(())
    }
}

struct WorkFactory {
    service: Arc<FakeService>,
    spec: ModuleSpec,
}

impl ModuleFactory for WorkFactory {
    fn spec(&self) -> &ModuleSpec {
        &self.spec
    }

    fn open(&self, scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        let context_id = scope.context.0;
        let session = scope.session;
        lock(&self.service.opened).push(scope);
        Ok(Box::new(WorkAdapter(WorkInstance {
            service: self.service.clone(),
            context_id,
            session,
            echo_calls: 0,
        })))
    }
}

struct WorkInstance {
    service: Arc<FakeService>,
    context_id: u64,
    session: SessionGen,
    echo_calls: u64,
}

fn require_string(args: &Value, field: &str) -> Result<String, ModuleFault> {
    let Value::Record(map) = args else {
        return Err(ModuleFault::invalid_argument("args must be a record"));
    };
    match map.get(field) {
        Some(Value::Str(text)) => Ok(text.clone()),
        _ => Err(ModuleFault::invalid_argument("missing string field")),
    }
}

impl WorkModule for WorkInstance {
    fn echo(&mut self, _cx: &mut Call<'_>, args: Value) -> Result<Value, ModuleFault> {
        let text = require_string(&args, "text")?;
        self.echo_calls += 1;
        if text == "__instance__" {
            return Ok(Value::Str(format!(
                "ctx:{}#{}",
                self.context_id, self.echo_calls
            )));
        }
        if text == "__huge__" {
            return Ok(Value::Str("x".repeat(512 * 1024)));
        }
        Ok(Value::Str(text))
    }

    fn compute(&mut self, _cx: &mut Call<'_>, args: Value) -> Result<PendingWork, ModuleFault> {
        let input = require_string(&args, "input")?;
        let service = self.service.clone();
        Ok(PendingWork::worker(move |cancel| {
            service.worker_started.inc();
            struct ExitCounter(CounterGate);
            impl Drop for ExitCounter {
                fn drop(&mut self) {
                    self.0.inc();
                }
            }
            let _on_exit = ExitCounter(service.worker_exited.clone());

            if input == "panic" {
                panic!("synthetic worker panic");
            }
            if let Some(op_id) = input.strip_prefix("check:") {
                let status = if service.is_committed(op_id) {
                    "confirmed"
                } else {
                    "not_found"
                };
                return Ok(Value::Str(status.to_owned()));
            }
            if input.starts_with("hold:")
                && let Some(latch) = lock(&service.worker_latch).clone()
            {
                latch.wait();
            }
            if cancel.is_cancelled() {
                return Err(ModuleFault::cancelled("compute cancelled"));
            }
            if input == "huge" {
                return Ok(Value::Str("z".repeat(512 * 1024)));
            }
            Ok(Value::Str(format!("computed:{input}")))
        }))
    }

    fn submit(&mut self, cx: &mut Call<'_>, args: Value) -> Result<PendingWork, ModuleFault> {
        let op_id = require_string(&args, "op_id")?;
        let payload = require_string(&args, "payload")?;
        let service = self.service.clone();
        let session = cx.scope.session;

        Ok(PendingWork::deferred(
            move |responder, exit_guard, cancel| {
                if service.stopped.load(Ordering::Acquire) {
                    return Err(ModuleFault::unavailable("external service stopped"));
                }
                let behavior = lock(&service.submit_behaviors)
                    .pop_front()
                    .unwrap_or(SubmitBehavior::InlineAccept);
                match behavior {
                    SubmitBehavior::Refuse(fault) => Err(fault),
                    SubmitBehavior::InlineAccept => {
                        service.actual_sends.fetch_add(1, Ordering::AcqRel);
                        lock(&service.committed).insert(op_id.clone(), payload);
                        let result = Value::record([
                            ("status", Value::Str("confirmed".to_owned())),
                            ("op_id", Value::Str(op_id)),
                        ]);
                        let _ = responder.deliver_ok(result);
                        drop(exit_guard);
                        Ok(())
                    }
                    SubmitBehavior::Defer => {
                        service.actual_sends.fetch_add(1, Ordering::AcqRel);
                        lock(&service.committed).insert(op_id.clone(), payload.clone());
                        lock(&service.deferred).push_back(DeferredCall {
                            op_id,
                            payload,
                            session,
                            cancel,
                            responder: Some(responder),
                            exit_guard: Some(exit_guard),
                        });
                        Ok(())
                    }
                    SubmitBehavior::AcceptAndLoseResponse => {
                        service.actual_sends.fetch_add(1, Ordering::AcqRel);
                        lock(&service.committed).insert(op_id.clone(), payload.clone());
                        lock(&service.deferred).push_back(DeferredCall {
                            op_id,
                            payload,
                            session,
                            cancel,
                            responder: Some(responder),
                            exit_guard: Some(exit_guard),
                        });
                        Ok(())
                    }
                }
            },
        ))
    }

    fn status(&mut self, cx: &mut Call<'_>, args: Value) -> Result<Subscription, ModuleFault> {
        let topic = require_string(&args, "topic")?;
        let initial = lock(&self.service.initial_state)
            .get(&topic)
            .map(|(ver, val)| (*ver, Value::Str(val.clone())));
        let service = self.service.clone();
        let session = cx.scope.session;
        Ok(Subscription::state(initial, move |sender, cancel| {
            let cancels = Arc::new(AtomicUsize::new(0));
            let snapshot_requests = Arc::new(AtomicUsize::new(0));
            let race = lock(&service.race_on_connect).remove(&topic);
            if let Some((ver, val)) = race {
                let _ = sender.try_send(StreamUpdate::Snapshot {
                    version: ver,
                    value: Value::Str(val),
                });
            }
            lock(&service.streams).push(StreamHandle {
                topic,
                mode: StreamMode::State,
                session,
                sender,
                cancel,
                cancels: cancels.clone(),
                snapshot_requests: snapshot_requests.clone(),
            });
            Box::new(TrackingControl {
                cancels,
                snapshot_requests,
            })
        }))
    }

    fn events(&mut self, cx: &mut Call<'_>, args: Value) -> Result<Subscription, ModuleFault> {
        let topic = require_string(&args, "topic")?;
        let service = self.service.clone();
        let session = cx.scope.session;
        Ok(Subscription::ordered(move |sender, cancel| {
            let cancels = Arc::new(AtomicUsize::new(0));
            let snapshot_requests = Arc::new(AtomicUsize::new(0));
            lock(&service.streams).push(StreamHandle {
                topic,
                mode: StreamMode::Ordered,
                session,
                sender,
                cancel,
                cancels: cancels.clone(),
                snapshot_requests: snapshot_requests.clone(),
            });
            Box::new(TrackingControl {
                cancels,
                snapshot_requests,
            })
        }))
    }

    fn on_session_change(&mut self, session: SessionGen) {
        self.session = session;
        lock(&self.service.sessions).push(session);
    }
}
