//! Public contracts for modules: per-context instances, worker/deferred async work and
//! owner-bound subscriptions.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use perigee_types::env::AppState;
use perigee_types::{
    AttachmentId, Clock, ContextGen, GrantEpoch, HandleRef, LeaseId, ModuleFault, ModuleLimits,
    ModuleSpec, MountGen, NodeId, OpId, OpMode, OwnerId, SessionGen, StreamMode, SurfaceId, Value,
};

/// Whether an execution context drives a UI surface or runs headless without a renderer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ContextKind {
    Ui,
    Headless,
}

/// Immutable identity and bounds of the execution context that opened a [`Module`].
#[derive(Clone)]
pub struct ContextScope {
    pub kind: ContextKind,
    pub pack: String,
    pub surface: SurfaceId,
    pub mount: MountGen,
    pub context: ContextGen,
    pub session: SessionGen,
    pub grant_epoch: GrantEpoch,
    pub grants: BTreeSet<String>,
    pub clock: Arc<dyn Clock>,
    pub limits: ModuleLimits,
}

impl ContextScope {
    pub const fn is_headless(&self) -> bool {
        matches!(self.kind, ContextKind::Headless)
    }

    pub fn has_grant(&self, grant: &str) -> bool {
        self.grants.contains(grant)
    }

    pub fn has_all_grants(&self, required: &[String]) -> bool {
        required.iter().all(|grant| self.grants.contains(grant))
    }
}

impl fmt::Debug for ContextScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ContextScope")
            .field("kind", &self.kind)
            .field("pack", &self.pack)
            .field("surface", &self.surface)
            .field("mount", &self.mount)
            .field("context", &self.context)
            .field("session", &self.session)
            .field("grant_epoch", &self.grant_epoch)
            .field("grants", &self.grants)
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

type CancelCallback = Box<dyn FnOnce() + Send>;

struct CancelState {
    cancelled: AtomicBool,
    callbacks: Mutex<Option<Vec<CancelCallback>>>,
}

/// Lock-free cancellation flag with optional one-shot callback registration.
///
/// Checking [`CancelFlag::is_cancelled`] performs only an atomic load with no locks or sleeps.
/// Cancelling notifies every registered callback at most once, outside any lock.
#[derive(Clone)]
pub struct CancelFlag {
    state: Arc<CancelState>,
}

impl CancelFlag {
    pub fn new() -> Self {
        Self {
            state: Arc::new(CancelState {
                cancelled: AtomicBool::new(false),
                callbacks: Mutex::new(Some(Vec::new())),
            }),
        }
    }

    /// Lock-free check for whether cancellation has been requested.
    pub fn is_cancelled(&self) -> bool {
        self.state.cancelled.load(Ordering::Acquire)
    }

    /// Marks this flag cancelled and invokes all registered callbacks once. Idempotent.
    pub fn cancel(&self) {
        if self.state.cancelled.swap(true, Ordering::AcqRel) {
            return;
        }
        let callbacks = {
            let mut guard = self
                .state
                .callbacks
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.take()
        };
        if let Some(callbacks) = callbacks {
            for callback in callbacks {
                callback();
            }
        }
    }

    /// Registers a callback to run once when cancelled. Runs immediately if already cancelled.
    pub fn on_cancel(&self, callback: impl FnOnce() + Send + 'static) {
        if self.is_cancelled() {
            callback();
            return;
        }
        let run_now = {
            let mut guard = self
                .state
                .callbacks
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            match guard.as_mut() {
                Some(list) => {
                    list.push(Box::new(callback));
                    None
                }
                None => Some(callback),
            }
        };
        if let Some(callback) = run_now {
            callback();
        }
    }

    /// Creates a child flag that is automatically cancelled when this flag cancels.
    pub fn child(&self) -> Self {
        let child = Self::new();
        let child_ref = child.clone();
        self.on_cancel(move || child_ref.cancel());
        child
    }
}

impl Default for CancelFlag {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for CancelFlag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CancelFlag")
            .field("cancelled", &self.is_cancelled())
            .finish()
    }
}

/// Engine-provided handle registry exposed to a module during [`Module::call`].
pub trait HandleRegistrar {
    /// Registers a new opaque handle owned by the current call's owner, bound to the calling
    /// module's qualified provider name, `resource` kind, and `required_grants`.
    fn register(
        &mut self,
        resource: &str,
        required_grants: &[&str],
    ) -> Result<HandleRef, ModuleFault>;

    /// Verifies that `handle` is live, belongs to this context and provider, matches
    /// `expected_resource`, and its required grants are still active.
    fn verify(&self, handle: HandleRef, expected_resource: &str) -> Result<OwnerId, ModuleFault>;

    /// Verifies that `handle` is live, belongs to `expected_provider` and `expected_resource`,
    /// and its required grants are still active. Enables cross-module read-only handle consumption
    /// without granting close or mutation rights on another provider's handle.
    fn verify_foreign(
        &self,
        handle: HandleRef,
        expected_provider: &str,
        expected_resource: &str,
    ) -> Result<OwnerId, ModuleFault> {
        let _ = (handle, expected_provider, expected_resource);
        Err(ModuleFault::unavailable(
            "foreign handle verification unavailable",
        ))
    }

    /// Closes `handle` (owned by this provider), retiring its leases and scheduling
    /// node prop invalidation. Returns `Err(StaleHandle)` if already closed or wrong provider.
    fn close(&mut self, handle: HandleRef) -> Result<(), ModuleFault>;
}

/// Fallback [`HandleRegistrar`] for unit tests that invoke [`Module::call`] without an engine.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoopHandleRegistrar;

impl HandleRegistrar for NoopHandleRegistrar {
    fn register(
        &mut self,
        _resource: &str,
        _required_grants: &[&str],
    ) -> Result<HandleRef, ModuleFault> {
        Err(ModuleFault::unavailable("handles unavailable"))
    }

    fn verify(&self, _handle: HandleRef, _expected_resource: &str) -> Result<OwnerId, ModuleFault> {
        Err(ModuleFault::unavailable("handles unavailable"))
    }

    fn close(&mut self, _handle: HandleRef) -> Result<(), ModuleFault> {
        Err(ModuleFault::unavailable("handles unavailable"))
    }
}

/// Per-invocation context passed into [`Module::call`].
pub struct Call<'a> {
    pub owner: OwnerId,
    pub scope: &'a ContextScope,
    pub op: OpId,
    pub timeout_ms: u64,
    pub cancel: CancelFlag,
    pub handles: &'a mut dyn HandleRegistrar,
}

impl Call<'_> {
    pub const fn is_headless(&self) -> bool {
        self.scope.is_headless()
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    pub fn now_ms(&self) -> u64 {
        self.scope.clock.monotonic_ms()
    }

    pub fn wall_ms(&self) -> i64 {
        self.scope.clock.wall_ms()
    }

    pub const fn limits(&self) -> ModuleLimits {
        self.scope.limits
    }

    pub fn register_handle(
        &mut self,
        resource: &str,
        required_grants: &[&str],
    ) -> Result<HandleRef, ModuleFault> {
        self.handles.register(resource, required_grants)
    }

    pub fn verify_handle(
        &self,
        handle: HandleRef,
        expected_resource: &str,
    ) -> Result<OwnerId, ModuleFault> {
        self.handles.verify(handle, expected_resource)
    }

    /// Verifies a handle issued by another provider (e.g. `@perigee/documents` passed into
    /// `@perigee/spreadsheets`), checking liveness, generation, provider, resource, and grants.
    pub fn verify_foreign_handle(
        &self,
        handle: HandleRef,
        expected_provider: &str,
        expected_resource: &str,
    ) -> Result<OwnerId, ModuleFault> {
        self.handles
            .verify_foreign(handle, expected_provider, expected_resource)
    }

    pub fn close_handle(&mut self, handle: HandleRef) -> Result<(), ModuleFault> {
        self.handles.close(handle)
    }
}

impl fmt::Debug for Call<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Call")
            .field("owner", &self.owner)
            .field("scope", &self.scope)
            .field("op", &self.op)
            .field("timeout_ms", &self.timeout_ms)
            .field("cancel", &self.cancel)
            .finish_non_exhaustive()
    }
}

/// RAII token whose drop releases plugin or pool execution capacity exactly once.
///
/// Separate from [`Responder`]: even if the caller times out and retires delivery rights, the
/// running external job remains charged until it actually exits and drops this guard.
pub struct ExitGuard {
    on_exit: Option<Box<dyn FnOnce() + Send>>,
}

impl ExitGuard {
    pub fn new(on_exit: impl FnOnce() + Send + 'static) -> Self {
        Self {
            on_exit: Some(Box::new(on_exit)),
        }
    }

    /// An exit guard with no accounting callback, useful in unit tests.
    pub fn noop() -> Self {
        Self { on_exit: None }
    }

    /// Explicitly releases the guard now. Equivalent to dropping it.
    pub fn finish(self) {
        drop(self);
    }
}

impl Drop for ExitGuard {
    fn drop(&mut self) {
        if let Some(release) = self.on_exit.take() {
            release();
        }
    }
}

impl fmt::Debug for ExitGuard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExitGuard")
            .field("armed", &self.on_exit.is_some())
            .finish()
    }
}

/// Returned by [`Responder::deliver`] when the caller already resolved, timed out or disposed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeliveryClosed;

impl fmt::Display for DeliveryClosed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("delivery closed")
    }
}

impl std::error::Error for DeliveryClosed {}

type DeliverFn = Box<dyn FnOnce(Result<Value, ModuleFault>) -> Result<(), DeliveryClosed> + Send>;

/// One-use delivery token for a deferred async operation.
///
/// Consuming ownership on [`Responder::deliver`] guarantees a caller receives at most one reply.
/// Dropping a `Responder` without delivering invokes the optional abandonment hook so the engine
/// can reclaim reserved result capacity and resolve a waiting caller cleanly.
pub struct Responder {
    deliver: Option<DeliverFn>,
    on_drop: Option<Box<dyn FnOnce() + Send>>,
}

impl Responder {
    pub fn new(
        deliver: impl FnOnce(Result<Value, ModuleFault>) -> Result<(), DeliveryClosed> + Send + 'static,
    ) -> Self {
        Self {
            deliver: Some(Box::new(deliver)),
            on_drop: None,
        }
    }

    pub fn with_drop_hook(
        deliver: impl FnOnce(Result<Value, ModuleFault>) -> Result<(), DeliveryClosed> + Send + 'static,
        on_drop: impl FnOnce() + Send + 'static,
    ) -> Self {
        Self {
            deliver: Some(Box::new(deliver)),
            on_drop: Some(Box::new(on_drop)),
        }
    }

    /// Delivers the operation's single outcome to the engine for next-turn resume.
    pub fn deliver(mut self, result: Result<Value, ModuleFault>) -> Result<(), DeliveryClosed> {
        self.on_drop = None;
        match self.deliver.take() {
            Some(deliver) => deliver(result),
            None => Err(DeliveryClosed),
        }
    }

    pub fn deliver_ok(self, value: Value) -> Result<(), DeliveryClosed> {
        self.deliver(Ok(value))
    }

    pub fn deliver_err(self, fault: ModuleFault) -> Result<(), DeliveryClosed> {
        self.deliver(Err(fault))
    }
}

impl Drop for Responder {
    fn drop(&mut self) {
        self.deliver = None;
        if let Some(on_drop) = self.on_drop.take() {
            on_drop();
        }
    }
}

impl fmt::Debug for Responder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Responder")
            .field("pending", &self.deliver.is_some())
            .finish()
    }
}

/// Short, bounded CPU/sync work run on the engine's shared worker pool.
pub type WorkerJob = Box<dyn FnOnce(CancelFlag) -> Result<Value, ModuleFault> + Send + 'static>;

/// Externally executed work (e.g. plugin runtime or platform callback).
///
/// Returning `Err` refuses submission: the engine returns all reservations and guarantees no reply
/// is delivered. Returning `Ok(())` accepts ownership of the [`Responder`] and [`ExitGuard`].
pub type DeferredSubmit =
    Box<dyn FnOnce(Responder, ExitGuard, CancelFlag) -> Result<(), ModuleFault> + Send + 'static>;

/// Work returned by an `OpMode::Async` module operation.
pub enum PendingWork {
    Worker(WorkerJob),
    Deferred(DeferredSubmit),
}

impl PendingWork {
    pub fn worker(
        job: impl FnOnce(CancelFlag) -> Result<Value, ModuleFault> + Send + 'static,
    ) -> Self {
        Self::Worker(Box::new(job))
    }

    pub fn deferred(
        submit: impl FnOnce(Responder, ExitGuard, CancelFlag) -> Result<(), ModuleFault>
        + Send
        + 'static,
    ) -> Self {
        Self::Deferred(Box::new(submit))
    }
}

impl fmt::Debug for PendingWork {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Worker(_) => f.write_str("PendingWork::Worker(..)"),
            Self::Deferred(_) => f.write_str("PendingWork::Deferred(..)"),
        }
    }
}

/// Updates pushed from a stream producer to the engine via [`StreamSender`].
#[derive(Clone, Debug, PartialEq)]
pub enum StreamUpdate {
    /// Complete state snapshot at `version`. Replaces older state snapshots.
    Snapshot { version: u64, value: Value },
    /// Incremental state update applied only if the engine is currently at `base`.
    Patch {
        base: u64,
        version: u64,
        value: Value,
    },
    /// Single ordered item.
    Item(Value),
    /// Explicit ordered batch of items delivered in order.
    Items(Vec<Value>),
    /// Recoverable error surfaced on a live state stream without closing it.
    RefreshError(ModuleFault),
    /// Clean completion (`None`) or terminal stream error (`Some`).
    Closed(Option<ModuleFault>),
}

/// Why [`StreamSender::try_send`] refused an update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamSendError {
    /// Bounded queue reached its item or byte ceiling.
    Full,
    /// Subscription was cancelled, disposed, or already closed.
    Closed,
    /// Single update exceeded the configured byte ceiling.
    TooLarge,
}

impl fmt::Display for StreamSendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Full => f.write_str("stream queue is full"),
            Self::Closed => f.write_str("stream is closed"),
            Self::TooLarge => f.write_str("stream update exceeds byte limit"),
        }
    }
}

impl std::error::Error for StreamSendError {}

/// Engine-side sink backing a [`StreamSender`].
pub trait StreamSink: Send + Sync {
    fn try_send(&self, update: StreamUpdate) -> Result<(), StreamSendError>;
    /// See [`StreamSender::send_blocking`]. A sink that never fills up need not wait.
    fn send_blocking(&self, update: StreamUpdate) -> Result<(), StreamSendError> {
        self.try_send(update)
    }
    fn is_closed(&self) -> bool;
    fn snapshot_requested(&self) -> bool;
    fn take_snapshot_request(&self) -> bool;
}

/// Cloneable, thread-safe handle handed to stream producers to push bounded updates.
#[derive(Clone)]
pub struct StreamSender {
    sink: Arc<dyn StreamSink>,
}

impl StreamSender {
    pub fn new(sink: Arc<dyn StreamSink>) -> Self {
        Self { sink }
    }

    pub fn try_send(&self, update: StreamUpdate) -> Result<(), StreamSendError> {
        self.sink.try_send(update)
    }

    /// Sends an ordered [`StreamUpdate::Item`] and waits while the queue is full, so that a
    /// producer with a thread of its own can slow its source down instead of losing the stream.
    /// Returns `Closed` once nobody listens, also while it waits. Other updates go out as with
    /// [`Self::try_send`].
    ///
    /// Never call it on the engine thread or in a [`WorkerJob`]: only a turn of the engine makes
    /// room.
    pub fn send_blocking(&self, update: StreamUpdate) -> Result<(), StreamSendError> {
        self.sink.send_blocking(update)
    }

    pub fn is_closed(&self) -> bool {
        self.sink.is_closed()
    }

    /// Returns `true` if the engine has requested a full snapshot resync.
    pub fn snapshot_requested(&self) -> bool {
        self.sink.snapshot_requested()
    }

    /// Atomically checks and clears a pending snapshot resync request from the engine.
    pub fn take_snapshot_request(&self) -> bool {
        self.sink.take_snapshot_request()
    }
}

impl fmt::Debug for StreamSender {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StreamSender")
            .field("closed", &self.is_closed())
            .field("snapshot_requested", &self.snapshot_requested())
            .finish()
    }
}

/// Control handle returned by a producer when a [`Subscription`] connects.
///
/// The engine invokes [`StreamControl::cancel`] at most once on owner disposal, cancellation or
/// teardown.
pub trait StreamControl: Send {
    fn cancel(&mut self);

    /// Invoked when a state stream hits a patch base-version gap and requires a fresh snapshot.
    fn request_snapshot(&mut self) {}
}

/// Convenience control handle for producers that rely solely on [`CancelFlag`].
#[derive(Clone, Copy, Debug, Default)]
pub struct NoopStreamControl;

impl StreamControl for NoopStreamControl {
    fn cancel(&mut self) {}
}

pub type StreamConnect =
    Box<dyn FnOnce(StreamSender, CancelFlag) -> Box<dyn StreamControl> + Send + 'static>;

/// Subscription returned inside [`Reply::Stream`].
pub struct Subscription {
    pub mode: StreamMode,
    /// Optional atomic initial snapshot `(version, value)` captured on subscribe.
    pub initial: Option<(u64, Value)>,
    pub connect: StreamConnect,
}

impl Subscription {
    pub fn state(
        initial: Option<(u64, Value)>,
        connect: impl FnOnce(StreamSender, CancelFlag) -> Box<dyn StreamControl> + Send + 'static,
    ) -> Self {
        Self {
            mode: StreamMode::State,
            initial,
            connect: Box::new(connect),
        }
    }

    pub fn ordered(
        connect: impl FnOnce(StreamSender, CancelFlag) -> Box<dyn StreamControl> + Send + 'static,
    ) -> Self {
        Self {
            mode: StreamMode::Ordered,
            initial: None,
            connect: Box::new(connect),
        }
    }
}

impl fmt::Debug for Subscription {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Subscription")
            .field("mode", &self.mode)
            .field("has_initial", &self.initial.is_some())
            .finish_non_exhaustive()
    }
}

/// Outcome returned by [`Module::call`]. Must match the operation's declared [`OpMode`].
#[derive(Debug)]
pub enum Reply {
    Ready(Value),
    Pending(PendingWork),
    Stream(Subscription),
}

impl Reply {
    /// Returns `true` when this reply matches the operation's declared [`OpMode`].
    pub const fn matches_mode(&self, mode: OpMode) -> bool {
        match (self, mode) {
            (Self::Ready(_), OpMode::Sync) => true,
            (Self::Pending(_), OpMode::Async) => true,
            (Self::Stream(sub), OpMode::Stream(expected)) => matches!(
                (sub.mode, expected),
                (StreamMode::State, StreamMode::State) | (StreamMode::Ordered, StreamMode::Ordered)
            ),
            _ => false,
        }
    }
}

/// One module instance bound to a single pack and execution context.
pub trait Module {
    fn call(&mut self, cx: &mut Call<'_>, op: OpId, args: Value) -> Result<Reply, ModuleFault>;

    /// Notified when the host rotates or replaces the active session.
    fn on_session_change(&mut self, _session: SessionGen) {}

    /// Authorizes binding a live controller handle to `(attachment, node)`.
    /// Modules must explicitly opt in; default denies so matching a component fingerprint
    /// confers no resource access.
    fn authorize_lease(
        &mut self,
        _handle: HandleRef,
        _attachment: AttachmentId,
        _node: NodeId,
        _lease: LeaseId,
    ) -> Result<(), ModuleFault> {
        Err(ModuleFault::denied(
            "module does not authorize controller leases",
        ))
    }

    /// Notifies the module that a previously authorized attachment lease was revoked
    /// (on detach, rotation, prop reset, handle close, owner disposal, or grant revocation).
    fn revoke_lease(&mut self, _handle: HandleRef, _lease: LeaseId) {}

    /// Releases the underlying controller/resource for `handle` exactly once when closed,
    /// owner-disposed, mount-torn-down, or revoked.
    fn release_handle(&mut self, _handle: HandleRef) {}

    /// Called when the context's active effective grants change (e.g. grant revocation).
    fn on_grants_changed(&mut self, _epoch: GrantEpoch, _grants: &BTreeSet<String>) {}

    /// Called when the app that shows this context comes to the front or leaves it. A new
    /// instance counts as active until told otherwise. Headless contexts are never told.
    fn on_app_state_change(&mut self, _state: AppState) {}
}

/// Plugin-registered factory creating one [`Module`] instance per pack and execution context.
pub trait ModuleFactory: Send + Sync {
    fn spec(&self) -> &ModuleSpec;
    fn open(&self, scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault>;
}
