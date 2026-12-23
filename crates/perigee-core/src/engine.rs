//! Puts an engine together, and lets other threads talk to it.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use perigee_pack::{Active, BundleSnapshot, PackError};
use perigee_sdk::limits::{InvalidLimit, Limits, Pool, Reservation};
use perigee_sdk::{
    BundleRequest, DesignSelection, GrantPolicy, GrantSet, LifecycleEvent, Plugin, ProviderError,
    Registry, RegistryBuilder, RegistryError, Renderer,
};
use perigee_types::error::{FaultCode, Phase};
use perigee_types::pack::{Candidate, Hash, Installed};
use perigee_types::schema::{Name, Platform};
use perigee_types::text::TextPort;
use perigee_types::wire::{MAX_MESSAGE, ToEngine, WireError};
use perigee_types::{
    BindingGen, Clock, ComponentId, ContextGen, Env, EnvRev, EventSet, HostEvent, MeasureRev,
    MemoryPressure, MountGen, NativeRequirement, NodeId, OpMode, PropId, PxRect, Rev, SessionGen,
    SurfaceId, Value,
};
use perigee_vm::{VmFactory, VmFault};

use crate::background::Jobs;
use crate::handles::{HandleHub, HandleStats};
use crate::headless::{
    HeadlessArrival, HeadlessContext, HeadlessEnd, HeadlessId, HeadlessMailbox, HeadlessRequest,
    HostEventQueue, HostEventStats,
};
use crate::lifecycle::{MountEvent, MountId, Observer, notify, notify_headless};
use crate::observer::{ObserverStats, Observers};
use crate::queue::{Mailbox, check_plain_input, weight};
use crate::sessions::{Sessions, Waiting};
use crate::streams::{StreamHub, StreamStats};
use crate::surface::{Arrival, BatchSink, EVENTS_PER_TURN, End, Surface, YIELD_MS};
use crate::tick::{Engine, Next, Wakeup};
use crate::workers::{TaskCompletion, WorkerPool, WorkerStats};

/// A constant, so that release builds drop the reload and inspection code itself.
const DEV_TOOLS: bool = cfg!(feature = "dev-tools");

/// Shared execution, payload byte and subscription accounts for one plugin or the host.
#[derive(Clone, Debug)]
pub(crate) struct PluginAccounts {
    pub slots: Pool,
    pub queued_workers: Pool,
    pub pending_bytes: Pool,
    pub subscriptions: Pool,
}

impl PluginAccounts {
    pub fn usage(&self) -> PluginUsage {
        PluginUsage {
            slots: (&self.slots).into(),
            pending_bytes: (&self.pending_bytes).into(),
            subscriptions: (&self.subscriptions).into(),
        }
    }
}

/// Engine view of host-wide and per-plugin budgets plus panic retirement state.
#[derive(Debug)]
pub(crate) struct PluginBudgets {
    host: PluginAccounts,
    plugins: BTreeMap<String, PluginAccounts>,
    retired: Mutex<BTreeSet<String>>,
}

impl PluginBudgets {
    pub fn host_usage(&self) -> PluginUsage {
        self.host.usage()
    }

    pub fn plugin_usage(&self, plugin: &str) -> Option<PluginUsage> {
        self.plugins.get(plugin).map(PluginAccounts::usage)
    }

    pub fn plugin(&self, plugin: &str) -> Option<&PluginAccounts> {
        self.plugins.get(plugin)
    }

    pub fn plugin_slots_used(&self, plugin: &str) -> usize {
        self.plugins
            .get(plugin)
            .map_or(0, |accounts| accounts.slots.used())
    }

    pub fn worker_slots(&self) -> &Pool {
        &self.host.slots
    }

    pub fn pending_bytes(&self) -> &Pool {
        &self.host.pending_bytes
    }

    pub fn retire(&self, plugin: String) {
        lock(&self.retired).insert(plugin);
    }

    pub fn is_retired(&self, plugin: &str) -> bool {
        lock(&self.retired).contains(plugin)
    }

    pub fn retired_count(&self) -> usize {
        lock(&self.retired).len()
    }
}

/// What all engines of one app share. More engines never mean more memory.
#[derive(Clone, Debug)]
pub struct Admission {
    limits: Arc<Limits>,
    heap: Pool,
    ui: Pool,
    headless: Pool,
    plugin_host: PluginAccounts,
    plugins: Arc<Mutex<BTreeMap<String, PluginAccounts>>>,
}

impl Admission {
    pub fn new(limits: Limits) -> Result<Self, InvalidLimit> {
        limits.validate()?;
        let plugin_host = PluginAccounts {
            slots: Pool::new(limits.workers),
            queued_workers: Pool::new(0),
            pending_bytes: Pool::new(limits.pending_bytes),
            subscriptions: Pool::new(limits.subscriptions),
        };
        Ok(Self {
            heap: Pool::new(limits.host_heap_bytes),
            ui: Pool::new(limits.ui_contexts),
            headless: Pool::new(limits.headless_contexts),
            plugin_host,
            plugins: Arc::default(),
            limits: Arc::new(limits),
        })
    }

    fn plugin_budgets(&self, registry: &Registry) -> Arc<PluginBudgets> {
        let mut shared = lock(&self.plugins);
        let mut plugins = BTreeMap::new();
        for plugin in registry.plugins() {
            let accounts = shared
                .entry(plugin.clone())
                .or_insert_with(|| {
                    let configured = self.limits.plugin_limits(plugin);
                    PluginAccounts {
                        // Independent of `plugin_host.slots` (the shared Perigee worker pool) so
                        // deferred external jobs consume plugin capacity without occupying a
                        // Perigee worker slot.
                        slots: Pool::new(configured.slots),
                        queued_workers: Pool::new(configured.queued_workers),
                        pending_bytes: self
                            .plugin_host
                            .pending_bytes
                            .split(configured.pending_bytes),
                        subscriptions: self
                            .plugin_host
                            .subscriptions
                            .split(configured.subscriptions),
                    }
                })
                .clone();
            plugins.insert(plugin.clone(), accounts);
        }
        Arc::new(PluginBudgets {
            host: self.plugin_host.clone(),
            plugins,
            retired: Mutex::default(),
        })
    }

    /// Both or nothing.
    fn admit(&self, kind: MountKind) -> Result<(Reservation, Reservation), Refused> {
        let (contexts, heap) = match kind {
            MountKind::Ui => (&self.ui, self.limits.ui_heap_bytes),
            MountKind::Headless => (&self.headless, self.limits.headless_heap_bytes),
        };
        let context = contexts.reserve(1).map_err(|_| Refused::Full)?;
        let heap = self.heap.reserve(heap).map_err(|_| Refused::Full)?;
        Ok((context, heap))
    }
}

pub struct EngineConfig {
    pub admission: Admission,
    pub platform: Platform,
    /// `None` for an engine that never shows anything.
    pub renderer: Option<Renderer>,
    pub debug: bool,
}

pub struct EngineBuilder {
    config: EngineConfig,
    renders: bool,
    registry: RegistryBuilder,
    grant_policy: GrantPolicy,
    factory: Option<Arc<dyn VmFactory>>,
    text: Option<Arc<dyn TextPort>>,
    sink: Option<Arc<dyn BatchSink>>,
    observer: Option<Arc<dyn Observer>>,
    clock: Option<Arc<dyn Clock>>,
}

#[derive(Debug, PartialEq)]
pub enum BuildError {
    Registry(RegistryError),
    /// Nobody said what to use for this.
    Missing(&'static str),
    /// The plugin's byte budget could never admit one call.
    ResultTooLarge {
        module: String,
        max_result_bytes: usize,
        pending_bytes: usize,
    },
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Registry(error) => error.fmt(f),
            Self::Missing(what) => write!(f, "the engine needs a {what}"),
            Self::ResultTooLarge {
                module,
                max_result_bytes,
                pending_bytes,
            } => write!(
                f,
                "module `{module}` allows results of {max_result_bytes} bytes, more than its \
                 plugin's pending_bytes ({pending_bytes})"
            ),
        }
    }
}

impl std::error::Error for BuildError {}

/// Every asynchronous call reserves its largest result before it starts.
fn check_result_room(registry: &Registry, limits: &Limits) -> Result<(), BuildError> {
    for (name, factory) in registry.modules() {
        let spec = factory.spec();
        if !spec.ops.iter().any(|op| op.mode == OpMode::Async) {
            continue;
        }
        let Some(plugin) = registry.module_owner(name) else {
            continue;
        };
        let pending_bytes = limits.plugin_limits(plugin).pending_bytes;
        let min_call_bytes = spec
            .limits
            .max_result_bytes
            .saturating_add(std::mem::size_of::<Value>());
        if min_call_bytes > pending_bytes {
            return Err(BuildError::ResultTooLarge {
                module: name.to_string(),
                max_result_bytes: spec.limits.max_result_bytes,
                pending_bytes,
            });
        }
    }
    Ok(())
}

impl EngineBuilder {
    pub fn new(mut config: EngineConfig) -> Self {
        let renders = config.renderer.is_some();
        let mut registry = RegistryBuilder::new(config.platform);
        if let Some(renderer) = config.renderer.take() {
            registry = registry.renderer(renderer);
        }
        Self {
            config,
            renders,
            registry,
            grant_policy: GrantPolicy::deny_all(),
            factory: None,
            text: None,
            sink: None,
            observer: None,
            clock: None,
        }
    }

    /// Sets the host-side grant policy controlling which named grants each pack may hold.
    pub fn grant_policy(mut self, policy: GrantPolicy) -> Self {
        self.grant_policy = policy;
        self
    }

    /// Allows `grants` for `pack_id` in the host-side grant policy.
    pub fn allow_grants<I, S>(mut self, pack_id: impl Into<String>, grants: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.grant_policy = self.grant_policy.allow(pack_id, grants);
        self
    }

    pub fn vm_factory(mut self, factory: impl VmFactory + 'static) -> Self {
        self.factory = Some(Arc::new(factory));
        self
    }

    pub fn plugin(mut self, plugin: impl Plugin + 'static) -> Self {
        self.registry = self.registry.plugin(Arc::new(plugin));
        self
    }

    /// Chooses the source of bundles among those that plugins offer.
    pub fn provider(mut self, id: &str) -> Self {
        self.registry = self.registry.bundles_from(id);
        self
    }

    /// Explicitly accepts a native host requirement declared by a plugin for this platform.
    pub fn accept_requirement(mut self, requirement: NativeRequirement) -> Self {
        self.registry = self.registry.accept_requirement(requirement);
        self
    }

    /// Explicitly accepts multiple native host requirements.
    pub fn accept_requirements(
        mut self,
        requirements: impl IntoIterator<Item = NativeRequirement>,
    ) -> Self {
        self.registry = self.registry.accept_requirements(requirements);
        self
    }

    pub fn text_port(mut self, text: Arc<dyn TextPort>) -> Self {
        self.text = Some(text);
        self
    }

    pub fn batch_sink(mut self, sink: Arc<dyn BatchSink>) -> Self {
        self.sink = Some(sink);
        self
    }

    pub fn observer(mut self, observer: Arc<dyn Observer>) -> Self {
        self.observer = Some(observer);
        self
    }

    pub fn clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = Some(clock);
        self
    }

    /// Finds everything that doesn't fit together, before anything runs.
    pub fn build(self) -> Result<Engine, BuildError> {
        let registry = Arc::new(self.registry.build().map_err(BuildError::Registry)?);
        let factory = self.factory.ok_or(BuildError::Missing("script VM"))?;
        let text = self.text.ok_or(BuildError::Missing("text port"))?;
        let sink = self.sink.ok_or(BuildError::Missing("batch sink"))?;
        let observer = self.observer.ok_or(BuildError::Missing("observer"))?;
        let clock = self.clock.ok_or(BuildError::Missing("clock"))?;
        let limits = self.config.admission.limits.clone();
        check_result_room(&registry, &limits)?;
        let installed = Arc::new(registry.installed(factory.std_version()));
        let wakeup = Arc::new(Wakeup::default());
        let queued = Pool::new(limits.engine_bytes);
        let wire = Pool::new(limits.wire_bytes);
        let observers = Arc::new(Observers::new(registry.observers().to_vec(), clock.clone()));
        let grant_policy = Arc::new(self.grant_policy);
        let handles = Arc::new(HandleHub::default());
        let plugin_budgets = self.config.admission.plugin_budgets(&registry);
        let workers = Arc::new(WorkerPool::new(
            plugin_budgets.clone(),
            wakeup.clone(),
            observers.clone(),
            clock.clone(),
        ));
        let streams = Arc::new(StreamHub::new(plugin_budgets.clone(), wakeup.clone()));
        let host_events = Arc::new(HostEventQueue::new(&limits, &queued, wakeup.clone()));

        let shared = Arc::new(Shared {
            admission: self.config.admission,
            renders: self.renders,
            debug: self.config.debug,
            registry: registry.clone(),
            installed: installed.clone(),
            clock: clock.clone(),
            queued,
            wire: wire.clone(),
            mail: Mutex::default(),
            arrivals: Mutex::default(),
            headless_mail: Mutex::default(),
            headless_arrivals: Mutex::default(),
            bundles: Bundles::default(),
            pending_reload: Mutex::default(),
            reload_state: AtomicU8::new(RELOAD_FRESH),
            inspections: Mutex::default(),
            generation: AtomicU32::new(0),
            context_gen: AtomicU64::new(0),
            sessions: Mutex::default(),
            memory_pressure: AtomicU8::new(0),
            plugin_budgets,
            workers: workers.clone(),
            streams: streams.clone(),
            handles: handles.clone(),
            host_events,
            observers: observers.clone(),
            factory: factory.clone(),
            background: Jobs::default(),
            stop: AtomicBool::new(false),
            stopped: AtomicBool::new(false),
            wakeup,
        });
        let ports = Ports {
            factory,
            registry,
            installed,
            grant_policy,
            text,
            sink,
            observer,
            observers,
            workers,
            streams,
            handles,
            clock,
            wire,
            limits,
            debug: self.config.debug,
        };
        Ok(Engine::new(ports, shared))
    }
}

/// What the engine thread works with.
pub(crate) struct Ports {
    pub factory: Arc<dyn VmFactory>,
    pub registry: Arc<Registry>,
    pub installed: Arc<Installed>,
    pub grant_policy: Arc<GrantPolicy>,
    pub text: Arc<dyn TextPort>,
    pub sink: Arc<dyn BatchSink>,
    pub observer: Arc<dyn Observer>,
    pub observers: Arc<Observers>,
    pub workers: Arc<WorkerPool>,
    pub streams: Arc<StreamHub>,
    pub handles: Arc<HandleHub>,
    pub clock: Arc<dyn Clock>,
    /// Batches that renderers haven't acknowledged.
    pub wire: Pool,
    pub limits: Arc<Limits>,
    pub debug: bool,
}

const RELOAD_FRESH: u8 = 0;
const RELOAD_STALE: u8 = 1;

/// Checking a bundle takes a while, so it has a lock of its own. Nothing that the engine thread
/// or a UI thread calls may take that one.
#[derive(Default)]
struct Bundles {
    checking: Mutex<Active>,
    current: Mutex<Option<Arc<BundleSnapshot>>>,
}

impl Bundles {
    fn current(&self) -> Option<Arc<BundleSnapshot>> {
        lock(&self.current).clone()
    }

    fn activate(
        &self,
        candidate: Candidate,
        installed: &Installed,
    ) -> Result<Arc<BundleSnapshot>, PackError> {
        let mut active = lock(&self.checking);
        let snapshot = active.activate(candidate, installed)?;
        // Still under the first lock, so that the last one accepted stays.
        self.set(snapshot.clone());
        Ok(snapshot)
    }

    fn set(&self, snapshot: Arc<BundleSnapshot>) {
        let old = lock(&self.current).replace(snapshot);
        // Freeing a whole bundle must not hold the lock either.
        drop(old);
    }
}

struct ReloadSlot {
    context_gen: ContextGen,
    context: Reservation,
    heap: Reservation,
}

struct PendingReload {
    bundle: Arc<BundleSnapshot>,
    slots: Vec<ReloadSlot>,
}

/// What both sides see.
pub(crate) struct Shared {
    admission: Admission,
    renders: bool,
    debug: bool,
    registry: Arc<Registry>,
    installed: Arc<Installed>,
    clock: Arc<dyn Clock>,
    /// Messages that wait for the engine.
    queued: Pool,
    wire: Pool,
    mail: Mutex<BTreeMap<MountId, Arc<Mailbox>>>,
    /// Bounded by admission, which each of them has passed.
    arrivals: Mutex<VecDeque<Arrival>>,
    headless_mail: Mutex<BTreeMap<HeadlessId, Arc<HeadlessMailbox>>>,
    headless_arrivals: Mutex<VecDeque<HeadlessArrival>>,
    bundles: Bundles,
    pending_reload: Mutex<Option<PendingReload>>,
    reload_state: AtomicU8,
    inspections: Mutex<BTreeMap<SurfaceId, Inspection>>,
    generation: AtomicU32,
    context_gen: AtomicU64,
    /// Locked after `arrivals` or `headless_arrivals`, never before them.
    sessions: Mutex<Sessions>,
    /// One bit for each level that waits, so repeats take no room.
    memory_pressure: AtomicU8,
    plugin_budgets: Arc<PluginBudgets>,
    workers: Arc<WorkerPool>,
    streams: Arc<StreamHub>,
    handles: Arc<HandleHub>,
    host_events: Arc<HostEventQueue>,
    observers: Arc<Observers>,
    factory: Arc<dyn VmFactory>,
    pub background: Jobs,
    stop: AtomicBool,
    stopped: AtomicBool,
    pub wakeup: Arc<Wakeup>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Nothing was accepted, so nothing will come of it later.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    Stopped,
    /// The mount is over, or another took its place.
    NoMount,
    /// Another renderer took over.
    Retired,
    Full,
    Invalid(&'static str),
    Wire(WireError),
    Incompatible(PackError),
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stopped => f.write_str("the engine has stopped"),
            Self::NoMount => f.write_str("the mount is over"),
            Self::Retired => f.write_str("another renderer took over"),
            Self::Full => f.write_str("over the limit"),
            Self::Invalid(why) => f.write_str(why),
            Self::Wire(error) => error.fmt(f),
            Self::Incompatible(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for Refused {}

#[derive(Clone, Debug, PartialEq)]
pub enum SelectDesignError {
    Registry(RegistryError),
    Refused(Refused),
}

impl fmt::Display for SelectDesignError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Registry(error) => error.fmt(f),
            Self::Refused(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for SelectDesignError {}

/// Whether the active mount reflects the latest hot-reload attempt or a stale prior build.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReloadState {
    #[default]
    Fresh,
    Stale,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReloadError {
    Unavailable(&'static str),
    Stopped,
    Pack(PackError),
    OverBudget,
}

impl fmt::Display for ReloadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(why) => f.write_str(why),
            Self::Stopped => f.write_str("the engine has stopped"),
            Self::Pack(error) => error.fmt(f),
            Self::OverBudget => {
                f.write_str("over memory budget for hot reload; active mount preserved")
            }
        }
    }
}

impl std::error::Error for ReloadError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InspectError {
    /// Inspector is only active in debug builds.
    Unavailable,
    Stopped,
    NoSurface,
}

impl fmt::Display for InspectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable => f.write_str("inspector is unavailable in release mode"),
            Self::Stopped => f.write_str("the engine has stopped"),
            Self::NoSurface => f.write_str("no active surface with this ID"),
        }
    }
}

impl std::error::Error for InspectError {}

/// Safe property summary for debug inspection. Never contains private prop values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InspectedProp {
    pub id: PropId,
    pub name: String,
    pub kind: &'static str,
}

/// Safe structural summary of one node in a live surface.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InspectedNode {
    pub id: NodeId,
    pub kind: ComponentId,
    pub component: String,
    pub parent: Option<NodeId>,
    pub props: Vec<InspectedProp>,
    pub rect: PxRect,
    pub content: Option<(i32, i32)>,
    pub measure_rev: Option<MeasureRev>,
    pub binding_gen: BindingGen,
    pub events: EventSet,
}

/// Safe debug-only snapshot of a live surface with zero private values or panic payloads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inspection {
    pub surface: SurfaceId,
    pub mount_gen: MountGen,
    pub rev: Rev,
    pub env_rev: EnvRev,
    pub reload_state: ReloadState,
    pub selection_id: u64,
    pub design: Option<String>,
    pub providers: BTreeMap<String, String>,
    pub nodes: Vec<InspectedNode>,
    pub active_tasks: usize,
    pub active_streams: usize,
    pub worker_stats: WorkerStats,
    pub stream_stats: StreamStats,
    pub handles: HandleStats,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadError {
    Provider(ProviderError),
    Pack(PackError),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Provider(error) => error.fmt(f),
            Self::Pack(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for LoadError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MountKind {
    Ui,
    /// Runs scripts without a screen.
    Headless,
}

pub struct MountRequest {
    pub surface: SurfaceId,
    pub kind: MountKind,
    pub bundle: Arc<BundleSnapshot>,
    /// What the scripts see first.
    pub env: Env,
    pub input: Option<Value>,
}

/// One account and how close it came to its limit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Account {
    pub limit: usize,
    pub used: usize,
    pub peak: usize,
    pub refused: usize,
}

impl From<&Pool> for Account {
    fn from(pool: &Pool) -> Self {
        Self {
            limit: pool.limit(),
            used: pool.used(),
            peak: pool.peak(),
            refused: pool.refused(),
        }
    }
}

/// Execution slots, pending payload bytes and active subscriptions for plugins.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PluginUsage {
    pub slots: Account,
    pub pending_bytes: Account,
    pub subscriptions: Account,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Usage {
    /// Heap ceilings, shared by all engines of the app.
    pub heap_bytes: Account,
    pub ui_contexts: Account,
    pub headless_contexts: Account,
    /// This engine's waiting messages.
    pub queued_bytes: Account,
    /// This engine's unacknowledged batches.
    pub wire_bytes: Account,
    /// Shared plugin execution, pending byte and subscription budgets.
    pub plugins: PluginUsage,
    /// Opaque controller handles and active native attachment leases.
    pub handles: HandleStats,
}

/// Talks to one engine from any thread. No call waits for the engine.
#[derive(Clone)]
pub struct EngineHandle {
    pub(crate) shared: Arc<Shared>,
}

impl EngineHandle {
    pub fn installed(&self) -> &Installed {
        &self.shared.installed
    }

    /// Every component in the order of its `ComponentId`, with the control that draws it.
    pub fn components(&self) -> impl Iterator<Item = (&str, Option<&str>)> {
        self.shared.registry.components().iter().map(|(_, spec)| {
            let control = self.shared.registry.control(&spec.name);
            (&*spec.name, control.map(|control| &*control.id))
        })
    }

    /// What `load_bundle` last accepted.
    pub fn bundle(&self) -> Option<Arc<BundleSnapshot>> {
        self.shared.bundles.current()
    }

    /// Asks the chosen provider and checks what it offers. It may read files, so call it on a
    /// worker thread. After a failure the bundle in use stays.
    pub fn load_bundle(
        &self,
        targeting: &BTreeMap<String, String>,
    ) -> Result<Arc<BundleSnapshot>, LoadError> {
        let current = self.shared.bundles.current().map(|it| it.hash());
        let request = BundleRequest {
            installed: &self.shared.installed,
            targeting,
            current,
        };
        let candidate = self.shared.registry.bundles().resolve(&request);
        let candidate = candidate.map_err(LoadError::Provider)?;
        let shared = &*self.shared;
        let bundle =
            (shared.bundles.activate(candidate, &shared.installed)).map_err(LoadError::Pack)?;
        let program = bundle.program(&shared.installed);
        if let Some(work) = shared.factory.prepare_program(&program) {
            shared.background.start(work);
        }
        Ok(bundle)
    }

    /// Before the first mount asks for it.
    pub(crate) fn prepare(&self) {
        let shared = &*self.shared;
        if let Some(work) = shared.factory.prepare(shared.registry.scripts()) {
            shared.background.start(work);
        }
    }

    /// Starts a mount with no user grants bound to the engine's current session. If the surface
    /// has one, that one stays until the new one has built its screen, so a broken bundle doesn't
    /// take a working screen away.
    pub fn mount(&self, request: MountRequest) -> Result<MountId, Refused> {
        self.mount_with_grants(request, GrantSet::new())
    }

    /// Starts a mount with explicit user grants bound to the engine's current session.
    pub fn mount_with_grants(
        &self,
        request: MountRequest,
        grants: GrantSet,
    ) -> Result<MountId, Refused> {
        self.mount_in_session(request, self.session(), grants)
    }

    /// Starts a mount bound to a specific `session` and `grants` (enforcing trust isolation).
    pub fn mount_in_session(
        &self,
        request: MountRequest,
        session: SessionGen,
        grants: GrantSet,
    ) -> Result<MountId, Refused> {
        let shared = &*self.shared;
        if request.kind == MountKind::Ui && !shared.renders {
            return Err(Refused::Invalid("this engine has no renderer"));
        }
        check_env(&request.env)?;
        if lock(&shared.sessions).is_retired(session) {
            return Err(Refused::Retired);
        }
        (request.bundle.check(&shared.installed)).map_err(Refused::Incompatible)?;
        let (context, heap) = shared.admission.admit(request.kind)?;
        let limits = &shared.admission.limits;
        let id = MountId {
            surface: request.surface,
            mount_gen: next_mount_gen(&shared.generation)?,
        };
        let context_gen = next_context_gen(&shared.context_gen)?;
        let mail = Arc::new(Mailbox::with_grants(
            id,
            request.kind == MountKind::Ui,
            limits.surface_messages,
            shared.queued.split(limits.surface_bytes),
            shared.queued.clone(),
            grants,
        ));
        if let Some(input) = request.input {
            mail.update_input(input)?;
        }
        {
            let mut arrivals = lock(&shared.arrivals);
            // Checked under the lock that the engine takes for its last look.
            if shared.stopped.load(Ordering::Acquire) {
                return Err(Refused::Stopped);
            }
            if lock(&shared.sessions).is_retired(session) {
                return Err(Refused::Retired);
            }
            lock(&shared.mail).insert(id, mail.clone());
            arrivals.push_back(Arrival {
                mail,
                context_gen,
                session,
                kind: request.kind,
                bundle: request.bundle,
                env: request.env,
                heap,
                context,
            });
        }
        shared.wakeup.notify();
        Ok(id)
    }

    /// Starts a headless execution context without a renderer or UI tree.
    pub fn start_headless(&self, request: HeadlessRequest) -> Result<HeadlessId, Refused> {
        let shared = &*self.shared;
        check_env(&request.env)?;
        let session = request.session.unwrap_or_else(|| self.session());
        if lock(&shared.sessions).is_retired(session) {
            return Err(Refused::Retired);
        }
        (request.bundle.check(&shared.installed)).map_err(Refused::Incompatible)?;
        let input = match request.input {
            Some(value) => {
                check_plain_input(&value)?;
                let size = weight(&value);
                if size > shared.admission.limits.surface_bytes {
                    return Err(Refused::Full);
                }
                let room = shared.queued.reserve(size).map_err(|_| Refused::Full)?;
                Some((value, room))
            }
            None => None,
        };
        let (context, heap) = shared.admission.admit(MountKind::Headless)?;
        let context_gen = next_context_gen(&shared.context_gen)?;
        let id = HeadlessId {
            context: context_gen,
        };
        let mail = Arc::new(HeadlessMailbox::new(id, request.channels, request.grants));
        let start_seq = shared.host_events.next_seq();
        {
            let mut arrivals = lock(&shared.headless_arrivals);
            if shared.stopped.load(Ordering::Acquire) {
                return Err(Refused::Stopped);
            }
            if lock(&shared.sessions).is_retired(session) {
                return Err(Refused::Retired);
            }
            lock(&shared.headless_mail).insert(id, mail.clone());
            arrivals.push_back(HeadlessArrival {
                mail,
                session,
                start_seq,
                bundle: request.bundle,
                env: request.env,
                input,
                deadline_ms: request.deadline_ms,
                heap,
                context,
            });
        }
        shared.wakeup.notify();
        Ok(id)
    }

    /// Replaces user grants for a specific mount. Revocations take effect immediately on the next
    /// engine turn before any pending completions or stream updates are delivered.
    pub fn set_mount_grants(&self, mount: MountId, grants: GrantSet) -> Result<(), Refused> {
        self.mailbox(mount)?.set_grants(grants)?;
        self.shared.wakeup.notify();
        Ok(())
    }

    /// Replaces user grants for every mount on `surface`: the one on screen and any that is to
    /// take its place. If the new one fails, the old one stays with these grants.
    pub fn set_surface_grants(&self, surface: SurfaceId, grants: GrantSet) -> Result<(), Refused> {
        if self.shared.stopped.load(Ordering::Acquire) {
            return Err(Refused::Stopped);
        }
        let mounts: Vec<_> = (lock(&self.shared.mail).iter())
            .filter(|(id, _)| id.surface == surface)
            .map(|(_, mailbox)| mailbox.clone())
            .collect();
        let mut known = false;
        for mail in mounts {
            // One that is over takes none.
            known |= mail.set_grants(grants.clone()).is_ok();
        }
        if !known {
            return Err(Refused::NoMount);
        }
        self.shared.wakeup.notify();
        Ok(())
    }

    /// Adds a single user grant to `mount`.
    pub fn grant_mount(&self, mount: MountId, grant: &str) -> Result<(), Refused> {
        self.mailbox(mount)?.grant(grant)?;
        self.shared.wakeup.notify();
        Ok(())
    }

    /// Revokes a single user grant from `mount`.
    pub fn revoke_mount_grant(&self, mount: MountId, grant: &str) -> Result<(), Refused> {
        self.mailbox(mount)?.revoke_grant(grant)?;
        self.shared.wakeup.notify();
        Ok(())
    }

    /// Replaces user grants for a specific headless context.
    pub fn set_headless_grants(&self, id: HeadlessId, grants: GrantSet) -> Result<(), Refused> {
        self.headless_mailbox(id)?.set_grants(grants)?;
        self.shared.wakeup.notify();
        Ok(())
    }

    /// Adds a single user grant to a headless context.
    pub fn grant_headless(&self, id: HeadlessId, grant: &str) -> Result<(), Refused> {
        self.headless_mailbox(id)?.grant(grant)?;
        self.shared.wakeup.notify();
        Ok(())
    }

    /// Revokes a single user grant from a headless context.
    pub fn revoke_headless_grant(&self, id: HeadlessId, grant: &str) -> Result<(), Refused> {
        self.headless_mailbox(id)?.revoke_grant(grant)?;
        self.shared.wakeup.notify();
        Ok(())
    }

    /// Replaces user grants across all active mounts and headless contexts on this engine.
    pub fn set_grants(&self, grants: GrantSet) -> Result<(), Refused> {
        if self.shared.stopped.load(Ordering::Acquire) {
            return Err(Refused::Stopped);
        }
        let mounts: Vec<_> = lock(&self.shared.mail).values().cloned().collect();
        for mail in mounts {
            let _ = mail.set_grants(grants.clone());
        }
        let headless: Vec<_> = lock(&self.shared.headless_mail).values().cloned().collect();
        for mail in headless {
            let _ = mail.set_grants(grants.clone());
        }
        self.shared.wakeup.notify();
        Ok(())
    }

    /// Revokes `grant` across all active and pending mounts and headless contexts on this engine.
    pub fn revoke_grant(&self, grant: &str) -> Result<(), Refused> {
        if self.shared.stopped.load(Ordering::Acquire) {
            return Err(Refused::Stopped);
        }
        if grant.is_empty() {
            return Err(Refused::Invalid("grant name must not be empty"));
        }
        let mounts: Vec<_> = lock(&self.shared.mail).values().cloned().collect();
        for mail in mounts {
            let _ = mail.revoke_grant(grant);
        }
        let headless: Vec<_> = lock(&self.shared.headless_mail).values().cloned().collect();
        for mail in headless {
            let _ = mail.revoke_grant(grant);
        }
        self.shared.wakeup.notify();
        Ok(())
    }

    /// Retires `session` completely: advances the active session generation BEFORE cancellation,
    /// cancels tasks/streams, retires handles/leases, disposes surfaces and cancels headless
    /// contexts bound to `session`, and emits [`LifecycleEvent::SessionRetired`]. Repeats before
    /// the next turn count once. `Full` changes nothing: too many sessions
    /// wait, or too many scattered IDs were retired. Consecutive IDs always have room.
    pub fn retire_session(&self, session: SessionGen) -> Result<(), Refused> {
        if self.shared.stopped.load(Ordering::Acquire) {
            return Err(Refused::Stopped);
        }
        lock(&self.shared.sessions).retire(session)?;
        self.shared.wakeup.notify();
        Ok(())
    }

    /// Notifies the engine of host memory pressure to trim reconstructible caches while preserving
    /// active trees, accepted inputs and drafts. Each level counts once until the next turn.
    pub fn memory_pressure(&self, level: MemoryPressure) -> Result<(), Refused> {
        if self.shared.stopped.load(Ordering::Acquire) {
            return Err(Refused::Stopped);
        }
        (self.shared.memory_pressure).fetch_or(pressure_bit(level), Ordering::AcqRel);
        self.shared.wakeup.notify();
        Ok(())
    }

    pub fn handle_stats(&self) -> HandleStats {
        self.shared.handles.stats()
    }

    fn headless_mailbox(&self, id: HeadlessId) -> Result<Arc<HeadlessMailbox>, Refused> {
        if self.shared.stopped.load(Ordering::Acquire) {
            return Err(Refused::Stopped);
        }
        lock(&self.shared.headless_mail)
            .get(&id)
            .cloned()
            .ok_or(Refused::NoMount)
    }

    /// Cancels a running headless context and its owned tasks/streams.
    pub fn cancel_headless(&self, id: HeadlessId) -> Result<(), Refused> {
        self.headless_mailbox(id)?.cancel()?;
        self.shared.wakeup.notify();
        Ok(())
    }

    /// Disposes a headless context cleanly once its work is finished.
    pub fn dispose_headless(&self, id: HeadlessId) -> Result<(), Refused> {
        self.headless_mailbox(id)?.dispose()?;
        self.shared.wakeup.notify();
        Ok(())
    }

    /// Subscribes a live headless context to typed host events on `channel`.
    pub fn subscribe_host_events(
        &self,
        id: HeadlessId,
        channel: impl Into<String>,
    ) -> Result<(), Refused> {
        let channel = channel.into();
        if channel.is_empty() {
            return Err(Refused::Invalid("host event channel must not be empty"));
        }
        self.headless_mailbox(id)?.subscribe(channel)?;
        Ok(())
    }

    /// Unsubscribes a live headless context from host events on `channel`.
    pub fn unsubscribe_host_events(&self, id: HeadlessId, channel: &str) -> Result<(), Refused> {
        self.headless_mailbox(id)?.unsubscribe(channel)
    }

    /// Routes a typed native host event to live subscribed contexts with bounded queue and expiry.
    pub fn send_host_event(&self, event: HostEvent) -> Result<(), Refused> {
        if self.shared.stopped.load(Ordering::Acquire) {
            return Err(Refused::Stopped);
        }
        let now = self.shared.clock.monotonic_ms();
        self.shared.host_events.enqueue(event, now)
    }

    /// Replaces the active session generation. Nothing new starts in the old one. Its mounts and
    /// headless contexts move to the new one, also those that wait to start: their handles and
    /// session-scoped tasks and streams are retired, while independent workers go on. Contexts in
    /// other sessions aren't affected. `Full` changes nothing: too many changes wait, or too
    /// many scattered IDs were replaced. Consecutive IDs always have room.
    pub fn replace_session(&self, new_session: SessionGen) -> Result<(), Refused> {
        if self.shared.stopped.load(Ordering::Acquire) {
            return Err(Refused::Stopped);
        }
        lock(&self.shared.sessions).replace(new_session)?;
        self.shared.wakeup.notify();
        Ok(())
    }

    /// Active session generation.
    pub fn session(&self) -> SessionGen {
        lock(&self.shared.sessions).active()
    }

    pub fn worker_stats(&self) -> WorkerStats {
        self.shared.workers.stats()
    }

    pub fn plugin_worker_used(&self, plugin: &str) -> usize {
        self.shared.plugin_budgets.plugin_slots_used(plugin)
    }

    pub fn plugin_usage(&self, plugin: &str) -> Option<PluginUsage> {
        self.shared.plugin_budgets.plugin_usage(plugin)
    }

    pub fn stream_stats(&self) -> StreamStats {
        self.shared.streams.stats()
    }

    pub fn host_event_stats(&self) -> HostEventStats {
        self.shared.host_events.stats()
    }

    pub fn observer_stats(&self) -> ObserverStats {
        self.shared.observers.stats()
    }

    fn mailbox(&self, id: MountId) -> Result<Arc<Mailbox>, Refused> {
        if self.shared.stopped.load(Ordering::Acquire) {
            return Err(Refused::Stopped);
        }
        let mail = lock(&self.shared.mail);
        mail.get(&id).cloned().ok_or(Refused::NoMount)
    }

    /// Configured maximum queued bytes for one surface.
    pub fn surface_bytes(&self) -> usize {
        self.shared.admission.limits.surface_bytes
    }

    /// Takes one encoded message from a renderer.
    pub fn receive(&self, message: &[u8]) -> Result<(), Refused> {
        if message.len() > self.shared.admission.limits.surface_bytes.min(MAX_MESSAGE) {
            return Err(Refused::Full);
        }
        self.send(ToEngine::decode(message).map_err(Refused::Wire)?)
    }

    pub fn send(&self, message: ToEngine) -> Result<(), Refused> {
        let target = match &message {
            ToEngine::Event(event) => &event.target,
            ToEngine::Ack(ack) => &ack.target,
            ToEngine::Control(control) => &control.target,
            ToEngine::Env(update) => {
                check_env(&update.env)?;
                &update.target
            }
            ToEngine::IslandReport(report) => &report.target,
        };
        self.mailbox(MountId::of(target))?.post(message)?;
        self.shared.wakeup.notify();
        Ok(())
    }

    /// Validates a live design/override switch against the retained provider catalog and stages it
    /// for `surface` without disturbing the active surface on error.
    pub fn select_design(
        &self,
        surface: SurfaceId,
        design: Option<&str>,
        overrides: &BTreeMap<Name, Name>,
    ) -> Result<DesignSelection, SelectDesignError> {
        if self.shared.stopped.load(Ordering::Acquire) {
            return Err(SelectDesignError::Refused(Refused::Stopped));
        }
        let selection = self
            .shared
            .registry
            .select_design(design, overrides)
            .map_err(SelectDesignError::Registry)?;
        let mail = {
            let mail = lock(&self.shared.mail);
            mail.iter()
                .rev()
                .find(|(id, mailbox)| id.surface == surface && !mailbox.is_disposed())
                .map(|(_, mailbox)| mailbox.clone())
        };
        let Some(mail) = mail else {
            return Err(SelectDesignError::Refused(Refused::NoMount));
        };
        mail.stage_design(Arc::new(selection.clone()), false)
            .map_err(SelectDesignError::Refused)?;
        self.shared.wakeup.notify();
        Ok(selection)
    }

    /// Seal the accepted event prefix and install the providers with the next attachment.
    pub fn prepare_design(
        &self,
        mount: MountId,
        design: Option<&str>,
        overrides: &BTreeMap<Name, Name>,
    ) -> Result<(), SelectDesignError> {
        let mail = self.mailbox(mount).map_err(SelectDesignError::Refused)?;
        let selection = self
            .shared
            .registry
            .select_design(design, overrides)
            .map_err(SelectDesignError::Registry)?;
        mail.stage_design(Arc::new(selection), true)
            .map_err(SelectDesignError::Refused)?;
        self.shared.wakeup.notify();
        Ok(())
    }

    /// Debug-only hot reload of a candidate bundle. Verifies the candidate pack and guards memory
    /// budget before touching any live mount. On rejection, keeps previous working mounts active
    /// and marks reload state stale.
    pub fn reload_candidate(&self, candidate: Candidate) -> Result<Hash, ReloadError> {
        let shared = &*self.shared;
        if shared.stopped.load(Ordering::Acquire) {
            return Err(ReloadError::Stopped);
        }
        if !DEV_TOOLS || !shared.debug {
            return Err(ReloadError::Unavailable(
                "hot reload is only available in debug mode",
            ));
        }
        let snapshot = match perigee_pack::verify(candidate, &shared.installed) {
            Ok(snapshot) => Arc::new(snapshot),
            Err(error) => {
                self.mark_reload_stale();
                return Err(ReloadError::Pack(error));
            }
        };
        let hash = snapshot.hash();
        let mut pending = lock(&shared.pending_reload);
        if shared.stopped.load(Ordering::Acquire) {
            return Err(ReloadError::Stopped);
        }
        // Release any superseded pending reload before reserving replacement UI capacity.
        drop(pending.take());

        let active_ui = {
            let mail = lock(&shared.mail);
            mail.values()
                .filter(|mailbox| mailbox.is_ui() && !mailbox.is_disposed())
                .count()
        };
        if active_ui == 0 {
            shared.bundles.set(snapshot);
            shared.reload_state.store(RELOAD_FRESH, Ordering::Release);
            return Ok(hash);
        }
        let mut slots = Vec::with_capacity(active_ui);
        for _ in 0..active_ui {
            let Ok((context, heap)) = shared.admission.admit(MountKind::Ui) else {
                drop(slots);
                drop(pending);
                self.mark_reload_stale();
                return Err(ReloadError::OverBudget);
            };
            let Ok(context_gen) = next_context_gen(&shared.context_gen) else {
                drop(slots);
                drop(pending);
                self.mark_reload_stale();
                return Err(ReloadError::OverBudget);
            };
            slots.push(ReloadSlot {
                context_gen,
                context,
                heap,
            });
        }
        *pending = Some(PendingReload {
            bundle: snapshot,
            slots,
        });
        drop(pending);
        shared.wakeup.notify();
        Ok(hash)
    }

    /// Current hot-reload freshness state.
    pub fn reload_state(&self) -> ReloadState {
        match self.shared.reload_state.load(Ordering::Acquire) {
            RELOAD_STALE => ReloadState::Stale,
            _ => ReloadState::Fresh,
        }
    }

    /// Debug-only structural inspection of a live surface. Returns `Unavailable` in release mode
    /// and never exposes private prop values or panic payloads.
    pub fn inspect(&self, surface: SurfaceId) -> Result<Inspection, InspectError> {
        if !DEV_TOOLS || !self.shared.debug {
            return Err(InspectError::Unavailable);
        }
        if self.shared.stopped.load(Ordering::Acquire) {
            return Err(InspectError::Stopped);
        }
        let mut inspection = lock(&self.shared.inspections)
            .get(&surface)
            .cloned()
            .ok_or(InspectError::NoSurface)?;
        inspection.reload_state = self.reload_state();
        inspection.worker_stats = self.shared.workers.stats();
        inspection.stream_stats = self.shared.streams.stats();
        Ok(inspection)
    }

    fn mark_reload_stale(&self) {
        self.shared
            .reload_state
            .store(RELOAD_STALE, Ordering::Release);
        for inspection in lock(&self.shared.inspections).values_mut() {
            inspection.reload_state = ReloadState::Stale;
        }
    }

    /// Replaces the host's data for a mount. Only the newest value is kept.
    pub fn update_input(&self, mount: MountId, value: Value) -> Result<(), Refused> {
        self.mailbox(mount)?.update_input(value)?;
        self.shared.wakeup.notify();
        Ok(())
    }

    /// Replaces pending data with a validated wire buffer.
    pub fn update_wire(
        &self,
        mount: MountId,
        value: perigee_types::wire::WireInput,
    ) -> Result<(), Refused> {
        self.mailbox(mount)?.update_wire(value)?;
        self.shared.wakeup.notify();
        Ok(())
    }
    /// Always gets through. `Disposed` follows once everything is released.
    pub fn dispose(&self, mount: MountId) -> Result<(), Refused> {
        self.mailbox(mount)?.dispose();
        self.shared.wakeup.notify();
        Ok(())
    }

    /// Disposes every mount and ends the engine's thread. It doesn't wait for it.
    pub fn stop(&self) {
        self.shared.stop.store(true, Ordering::Release);
        self.shared.wakeup.notify();
    }

    pub fn usage(&self) -> Usage {
        let shared = &*self.shared;
        Usage {
            heap_bytes: (&shared.admission.heap).into(),
            ui_contexts: (&shared.admission.ui).into(),
            headless_contexts: (&shared.admission.headless).into(),
            queued_bytes: (&shared.queued).into(),
            wire_bytes: (&shared.wire).into(),
            plugins: shared.plugin_budgets.host_usage(),
            handles: shared.handles.stats(),
        }
    }
}

/// Decoding has made sure that the numbers are finite.
fn check_env(env: &Env) -> Result<(), Refused> {
    const MAX_CONTROL_METRICS: usize = 1024;
    const MAX_CONTROL_NAME: usize = 128;
    const MAX_CONTROL_SIZE: f32 = 100_000.0;
    /// Real tags are far shorter, even with extensions.
    const MAX_LOCALE: usize = 256;
    const MAX_APP_VERSION: usize = 64;

    if env.locale.len() > MAX_LOCALE {
        return Err(Refused::Invalid("the locale is too long"));
    }
    if env.app_version_name.len() > MAX_APP_VERSION
        || env.app_version_build.len() > MAX_APP_VERSION
        || env.app_version_name.chars().any(char::is_control)
        || env.app_version_build.chars().any(char::is_control)
    {
        return Err(Refused::Invalid("invalid app version metadata"));
    }
    let scale = |number: f32| number.is_finite() && number > 0.0 && number <= 100.0;
    let control_size =
        |number: f32| number.is_finite() && (0.0..=MAX_CONTROL_SIZE).contains(&number);
    let (width, height) = env.viewport_px;
    let insets = &env.insets_px;
    let edges = [insets.start, insets.top, insets.end, insets.bottom];
    let controls_ok = env.metrics.controls.len() <= MAX_CONTROL_METRICS
        && env.metrics.controls.iter().all(|(name, control)| {
            !name.is_empty()
                && name.len() <= MAX_CONTROL_NAME
                && [
                    control.inset.start,
                    control.inset.top,
                    control.inset.end,
                    control.inset.bottom,
                    control.min_width,
                    control.min_height,
                ]
                .into_iter()
                .all(control_size)
        });
    if scale(env.density)
        && scale(env.font_scale)
        && (edges.iter().chain([&width, &height])).all(|edge| (0..=1 << 20).contains(edge))
        && controls_ok
    {
        Ok(())
    } else {
        Err(Refused::Invalid("an impossible environment"))
    }
}

/// Everything that stays on the engine thread.
pub(crate) struct Core {
    ports: Ports,
    shared: Arc<Shared>,
    /// Oldest turn first.
    surfaces: VecDeque<Surface>,
    headless: VecDeque<HeadlessContext>,
    /// Left over from earlier turns, oldest first. Each still holds its result bytes.
    completions: VecDeque<TaskCompletion>,
}

impl Core {
    pub fn new(ports: Ports, shared: Arc<Shared>) -> Self {
        Self {
            ports,
            shared,
            surfaces: VecDeque::new(),
            headless: VecDeque::new(),
            completions: VecDeque::new(),
        }
    }

    /// Gives every mount and headless context one bounded part, starting with another one each time.
    pub fn turn(&mut self) -> Next {
        if self.shared.stop.load(Ordering::Acquire) {
            self.stop(None);
            return Next::Stopped;
        }
        self.apply_sessions();
        self.apply_memory_pressure();
        let mut more = self.arrive();
        more |= self.arrive_headless();
        self.apply_grant_changes();
        self.apply_pending_reload();
        self.drain_completions();
        self.drain_host_events();

        let mut deadline: Option<u64> = None;
        for _ in 0..self.surfaces.len() {
            let Some(mut surface) = self.surfaces.pop_front() else {
                break;
            };
            match surface.turn(&self.ports) {
                Ok(wants) => {
                    more |= wants.more;
                    deadline = [deadline, wants.deadline].into_iter().flatten().min();
                    self.publish_inspection(&surface);
                    self.surfaces.push_back(surface);
                }
                Err(end) => self.retire(surface, end),
            }
        }
        for _ in 0..self.headless.len() {
            let Some(mut ctx) = self.headless.pop_front() else {
                break;
            };
            match ctx.turn(&self.ports) {
                Ok(wants_more) => {
                    more |= wants_more;
                    deadline = [deadline, ctx.next_deadline()].into_iter().flatten().min();
                    self.headless.push_back(ctx);
                }
                Err(end) => self.retire_headless(ctx, end),
            }
        }

        more |= (self.surfaces.iter()).any(|surface| surface.can_continue(&self.ports));
        more |= (self.headless.iter()).any(HeadlessContext::has_pending_work);
        more |= !self.completions.is_empty() || self.ports.workers.has_completions();
        more |= self.shared.host_events.has_pending();
        more |= lock(&self.shared.sessions).has_waiting();
        more |= self.shared.memory_pressure.load(Ordering::Acquire) != 0;
        if DEV_TOOLS {
            more |= lock(&self.shared.pending_reload).is_some();
        }

        if self.surfaces.len() > 1 {
            self.surfaces.rotate_left(1);
        }
        if self.headless.len() > 1 {
            self.headless.rotate_left(1);
        }
        match deadline {
            _ if more => Next::Ready,
            Some(deadline) => Next::Until(deadline),
            None => Next::Idle,
        }
    }

    fn publish_inspection(&self, surface: &Surface) {
        if !DEV_TOOLS || !self.ports.debug {
            return;
        }
        let inspection = surface.inspect(&self.ports);
        lock(&self.shared.inspections).insert(surface.mail.id.surface, inspection);
    }

    fn clear_inspection(&self, surface_id: SurfaceId) {
        if !DEV_TOOLS || !self.ports.debug {
            return;
        }
        if !self
            .surfaces
            .iter()
            .any(|surface| surface.mail.id.surface == surface_id)
        {
            lock(&self.shared.inspections).remove(&surface_id);
        }
    }

    fn apply_pending_reload(&mut self) {
        if !DEV_TOOLS {
            return;
        }
        let Some(pending) = lock(&self.shared.pending_reload).take() else {
            return;
        };
        let ui_indices: Vec<usize> = self
            .surfaces
            .iter()
            .enumerate()
            .filter(|(_, surface)| surface.is_ui() && !surface.mail.is_disposed())
            .map(|(index, _)| index)
            .collect();
        let mut slots = pending.slots.into_iter();
        let mut replacements: Vec<(usize, Surface)> = Vec::with_capacity(ui_indices.len());
        let mut failed = false;
        for &index in &ui_indices {
            let slot = match slots.next() {
                Some(slot) => slot,
                None => {
                    let Ok((context, heap)) = self.shared.admission.admit(MountKind::Ui) else {
                        failed = true;
                        break;
                    };
                    let Ok(context_gen) = next_context_gen(&self.shared.context_gen) else {
                        failed = true;
                        break;
                    };
                    ReloadSlot {
                        context_gen,
                        context,
                        heap,
                    }
                }
            };
            match self.surfaces[index].reload_shadow(
                pending.bundle.clone(),
                slot.context_gen,
                slot.heap,
                slot.context,
                &self.ports,
            ) {
                Ok(replacement) => replacements.push((index, replacement)),
                Err(_) => {
                    failed = true;
                    break;
                }
            }
        }
        if failed {
            drop(replacements);
            drop(slots);
            self.shared
                .reload_state
                .store(RELOAD_STALE, Ordering::Release);
            for &index in &ui_indices {
                self.surfaces[index].set_reload_state(ReloadState::Stale);
                self.publish_inspection(&self.surfaces[index]);
                notify(
                    &*self.ports.observer,
                    self.surfaces[index].mail.id,
                    MountEvent::Warning(
                        "hot reload rejected; keeping previous working mount".to_owned(),
                    ),
                );
            }
            return;
        }
        drop(slots);
        for (index, replacement) in replacements {
            let mut old = std::mem::replace(&mut self.surfaces[index], replacement);
            self.surfaces[index].take_link_from(&mut old);
            old.dispose(&self.ports);
            self.surfaces[index].set_reload_state(ReloadState::Fresh);
            self.publish_inspection(&self.surfaces[index]);
        }
        self.shared.bundles.set(pending.bundle);
        self.shared
            .reload_state
            .store(RELOAD_FRESH, Ordering::Release);
    }

    fn apply_sessions(&mut self) {
        let waiting = lock(&self.shared.sessions).take_waiting();
        if let Some(session) = waiting.newest() {
            self.ports
                .observers
                .emit_lifecycle(LifecycleEvent::SessionChanged { session });
            self.move_sessions(&waiting);
        }
        if !waiting.retired.is_empty() {
            self.retire_sessions(&waiting.retired);
        }
    }

    fn move_sessions(&mut self, waiting: &Waiting) {
        for arrival in &mut *lock(&self.shared.arrivals) {
            arrival.session = waiting.moved(arrival.session).unwrap_or(arrival.session);
        }
        for arrival in &mut *lock(&self.shared.headless_arrivals) {
            arrival.session = waiting.moved(arrival.session).unwrap_or(arrival.session);
        }
        for surface in &mut self.surfaces {
            if let Some(session) = waiting.moved(surface.session()) {
                surface.on_session_change(session, &self.ports);
            }
        }
        for ctx in &mut self.headless {
            if let Some(session) = waiting.moved(ctx.session()) {
                ctx.on_session_change(session, &self.ports);
            }
        }
    }

    fn retire_sessions(&mut self, retired: &BTreeSet<SessionGen>) {
        for session in retired {
            self.ports
                .observers
                .emit_lifecycle(LifecycleEvent::SessionRetired { session: *session });
        }
        let doomed = take_where(&mut lock(&self.shared.arrivals), |arrival| {
            retired.contains(&arrival.session)
        });
        for arrival in doomed {
            let mail = arrival.mail.clone();
            let context = arrival.context_gen;
            drop(arrival);
            self.finish(&mail, context, MountEvent::Disposed);
        }
        let doomed = take_where(&mut lock(&self.shared.headless_arrivals), |arrival| {
            retired.contains(&arrival.session)
        });
        for arrival in doomed {
            let mail = arrival.mail.clone();
            drop(arrival);
            self.cancel_before_start(&mail, "session retired before start");
        }
        let doomed = take_where(&mut self.surfaces, |surface| {
            retired.contains(&surface.session())
        });
        for surface in doomed {
            self.retire(surface, End::Disposed);
        }
        let doomed = take_where(&mut self.headless, |ctx| retired.contains(&ctx.session()));
        for ctx in doomed {
            self.retire_headless(ctx, HeadlessEnd::Cancelled);
        }
    }

    fn cancel_before_start(&self, mail: &HeadlessMailbox, why: &'static str) {
        self.close_headless(mail);
        self.fail_headless(
            mail.id,
            VmFault::new(FaultCode::Cancelled, Phase::Task, why),
        );
    }

    fn fail_headless(&self, id: HeadlessId, failure: VmFault) {
        let (context, fault) = (id.context, failure.fault);
        let ports = &self.ports;
        ports
            .observers
            .emit_fault(fault, ports.clock.monotonic_ms());
        // Before the plugins hear of it. One of them may end the run.
        notify_headless(&*ports.observer, id, failure);
        ports
            .observers
            .emit_lifecycle(LifecycleEvent::HeadlessFailed { context, fault });
    }

    fn apply_grant_changes(&mut self) {
        for surface in &mut self.surfaces {
            surface.apply_grants(&self.ports);
        }
        for ctx in &mut self.headless {
            ctx.apply_grants(&self.ports);
        }
    }

    fn apply_memory_pressure(&mut self) {
        let waiting = self.shared.memory_pressure.swap(0, Ordering::AcqRel);
        let levels = [MemoryPressure::Moderate, MemoryPressure::Critical];
        let levels = levels.map(|level| (waiting & pressure_bit(level) != 0).then_some(level));
        for level in levels.into_iter().flatten() {
            for surface in &mut self.surfaces {
                surface.trim_memory(level);
            }
            if level == MemoryPressure::Critical {
                self.ports.factory.trim();
            }
            self.ports
                .observers
                .emit_lifecycle(LifecycleEvent::MemoryPressure { level });
        }
    }

    /// Gives every context its own slice. What is left waits for the next turn in its old order.
    fn drain_completions(&mut self) {
        self.completions
            .extend(self.ports.workers.drain_completions());
        let mut spent: BTreeMap<ContextGen, (usize, u64)> = BTreeMap::new();
        for completion in std::mem::take(&mut self.completions) {
            let context = completion.key.context;
            let (count, ms) = spent.get(&context).copied().unwrap_or_default();
            if count >= EVENTS_PER_TURN || ms >= YIELD_MS {
                self.completions.push_back(completion);
                continue;
            }
            let began = self.ports.clock.monotonic_ms();
            self.deliver_completion(completion);
            let took = self.ports.clock.monotonic_ms().saturating_sub(began);
            spent.insert(context, (count + 1, ms.saturating_add(took)));
        }
    }

    fn deliver_completion(&mut self, completion: TaskCompletion) {
        let key = completion.key;
        if let Some(pos) = self.surfaces.iter().position(|surface| {
            surface.context == key.context
                && surface.mail.id.surface == key.surface
                && surface.mail.id.mount_gen == key.mount
                && !surface.mail.is_disposed()
        }) {
            let mut surface = self.surfaces.remove(pos).expect("present");
            match surface.deliver_completion(completion, &self.ports) {
                Ok(()) => self.surfaces.insert(pos, surface),
                Err(end) => self.retire(surface, end),
            }
        } else if let Some(pos) = self
            .headless
            .iter()
            .position(|ctx| ctx.context_gen() == key.context && ctx.can_dispatch(&self.ports))
        {
            let mut ctx = self.headless.remove(pos).expect("present");
            match ctx.deliver_completion(completion, &self.ports) {
                Ok(()) => self.headless.insert(pos, ctx),
                Err(fault) => self.retire_headless(ctx, HeadlessEnd::Failed(fault)),
            }
        } else {
            // Target context is gone; drop completion silently and release reserved bytes.
            drop(completion);
        }
    }

    /// Lets a driver that steps the engine itself see every notice. Must not run on an engine thread.
    pub fn flush_observers(&self, limit: Duration) {
        self.ports.observers.flush(limit);
    }

    fn drain_host_events(&mut self) {
        for queued in self.shared.host_events.drain() {
            if queued.event.is_expired(self.ports.clock.monotonic_ms()) {
                self.shared.host_events.record_expired();
                continue;
            }
            let channel = queued.event.channel;
            let payload = queued.event.payload;
            let mut delivered = false;
            let mut saw_stale = false;
            let mut idx = 0;
            while idx < self.headless.len() {
                if !self.headless[idx].can_dispatch(&self.ports)
                    || !self.headless[idx].is_subscribed(&channel)
                {
                    idx += 1;
                    continue;
                }
                if self.headless[idx].start_seq >= queued.seq {
                    saw_stale = true;
                    idx += 1;
                    continue;
                }
                let mut ctx = self.headless.remove(idx).expect("present");
                match ctx.deliver_host_event(&channel, payload.clone(), &self.ports) {
                    Ok(()) => {
                        delivered = true;
                        self.headless.insert(idx, ctx);
                        idx += 1;
                    }
                    Err(fault) => {
                        delivered = true;
                        self.retire_headless(ctx, HeadlessEnd::Failed(fault));
                    }
                }
            }
            if delivered {
                self.shared.host_events.record_delivered();
            } else if saw_stale {
                self.shared.host_events.record_stale();
            } else {
                self.shared.host_events.record_no_consumer();
            }
        }
    }

    /// Returns whether more mounts are waiting.
    fn arrive(&mut self) -> bool {
        let (arrival, session_retired) = {
            let mut arrivals = lock(&self.shared.arrivals);
            let sessions = lock(&self.shared.sessions);
            // The next turn moves whoever waits to the new session.
            if sessions.has_changes() {
                return true;
            }
            let Some(arrival) = arrivals.pop_front() else {
                return false;
            };
            let retired = sessions.is_retired(arrival.session);
            (arrival, retired)
        };
        let mail = arrival.mail.clone();
        let context_gen = arrival.context_gen;
        if mail.is_disposed() || session_retired {
            drop(arrival);
            self.finish(&mail, context_gen, MountEvent::Disposed);
        } else {
            match Surface::start(arrival, &self.ports) {
                Ok(surface) => {
                    let same = |old: &Surface| old.mail.id.surface == mail.id.surface;
                    if let Some(at) = self.surfaces.iter().position(same)
                        && let Some(old) = self.surfaces.remove(at)
                    {
                        self.retire(old, End::Disposed);
                    }
                    self.publish_inspection(&surface);
                    self.surfaces.push_back(surface);
                }
                Err(fault) => self.finish(&mail, context_gen, failed(fault)),
            }
        }
        !lock(&self.shared.arrivals).is_empty()
    }

    /// Returns whether more headless contexts are waiting.
    fn arrive_headless(&mut self) -> bool {
        let (arrival, session_retired) = {
            let mut arrivals = lock(&self.shared.headless_arrivals);
            let sessions = lock(&self.shared.sessions);
            if sessions.has_changes() {
                return true;
            }
            let Some(arrival) = arrivals.pop_front() else {
                return false;
            };
            let retired = sessions.is_retired(arrival.session);
            (arrival, retired)
        };
        let mail = arrival.mail.clone();
        let context = mail.id.context;
        if mail.is_cancelled() || session_retired {
            drop(arrival);
            self.cancel_before_start(&mail, "headless context cancelled before start");
        } else if mail.is_disposed() {
            drop(arrival);
            self.close_headless(&mail);
            self.ports
                .observers
                .emit_lifecycle(LifecycleEvent::HeadlessCompleted { context });
        } else {
            match HeadlessContext::start(arrival, &self.ports) {
                Ok(ctx) => self.headless.push_back(ctx),
                Err(vm_fault) => {
                    self.close_headless(&mail);
                    self.fail_headless(mail.id, vm_fault);
                }
            }
        }
        !lock(&self.shared.headless_arrivals).is_empty()
    }

    fn retire(&self, surface: Surface, end: End) {
        let mail = surface.mail.clone();
        let context = surface.context;
        let surface_id = mail.id.surface;
        // Nothing may arrive while the cleanups run.
        self.close(&mail);
        self.clear_inspection(surface_id);
        let now = self.ports.clock.monotonic_ms();
        let event = match end {
            End::Disposed => {
                surface.dispose(&self.ports);
                self.ports
                    .observers
                    .emit_lifecycle(LifecycleEvent::Disposed {
                        surface: mail.id.surface,
                        mount: mail.id.mount_gen,
                        context,
                    });
                MountEvent::Disposed
            }
            End::Failed(vm_fault) => {
                drop(surface);
                self.ports.observers.emit_fault(vm_fault.fault, now);
                self.ports
                    .observers
                    .emit_lifecycle(LifecycleEvent::MountFailed {
                        surface: mail.id.surface,
                        mount: mail.id.mount_gen,
                        fault: vm_fault.fault,
                    });
                failed(vm_fault)
            }
        };
        notify(&*self.ports.observer, mail.id, event);
    }

    fn retire_headless(&self, ctx: HeadlessContext, end: HeadlessEnd) {
        let mail = ctx.mail.clone();
        let context = mail.id.context;
        self.close_headless(&mail);
        match end {
            HeadlessEnd::Completed => {
                ctx.dispose(&self.ports);
                self.ports
                    .observers
                    .emit_lifecycle(LifecycleEvent::HeadlessCompleted { context });
                self.ports
                    .observers
                    .emit_lifecycle(LifecycleEvent::Disposed {
                        surface: SurfaceId(0),
                        mount: MountGen(0),
                        context,
                    });
            }
            HeadlessEnd::Cancelled => {
                ctx.dispose(&self.ports);
                self.fail_headless(
                    mail.id,
                    VmFault::new(
                        FaultCode::Cancelled,
                        Phase::Task,
                        "headless context cancelled",
                    ),
                );
            }
            HeadlessEnd::Failed(vm_fault) => {
                drop(ctx);
                self.fail_headless(mail.id, vm_fault);
            }
        }
    }

    fn close(&self, mail: &Mailbox) {
        mail.close();
        lock(&self.shared.mail).remove(&mail.id);
    }

    fn close_headless(&self, mail: &HeadlessMailbox) {
        mail.close();
        lock(&self.shared.headless_mail).remove(&mail.id);
    }

    fn finish(&self, mail: &Mailbox, context: ContextGen, event: MountEvent) {
        self.close(mail);
        let now = self.ports.clock.monotonic_ms();
        match &event {
            MountEvent::Disposed => {
                self.ports
                    .observers
                    .emit_lifecycle(LifecycleEvent::Disposed {
                        surface: mail.id.surface,
                        mount: mail.id.mount_gen,
                        context,
                    });
            }
            MountEvent::Failed { fault, .. } => {
                self.ports.observers.emit_fault(*fault, now);
                self.ports
                    .observers
                    .emit_lifecycle(LifecycleEvent::MountFailed {
                        surface: mail.id.surface,
                        mount: mail.id.mount_gen,
                        fault: *fault,
                    });
            }
            _ => {}
        }
        notify(&*self.ports.observer, mail.id, event);
    }

    /// After a panic no state here can be trusted, so nothing more runs on it.
    pub fn stop(&mut self, panicked: Option<&str>) {
        let (left, left_headless): (Vec<_>, Vec<_>) = {
            let mut arrivals = lock(&self.shared.arrivals);
            let mut headless_arrivals = lock(&self.shared.headless_arrivals);
            self.shared.stopped.store(true, Ordering::Release);
            (
                arrivals.drain(..).collect(),
                headless_arrivals.drain(..).collect(),
            )
        };
        let fault = |why| VmFault::new(FaultCode::Internal, Phase::Task, why);
        for surface in std::mem::take(&mut self.surfaces) {
            let end = panicked.map_or(End::Disposed, |why| End::Failed(fault(why)));
            self.retire(surface, end);
        }
        for ctx in std::mem::take(&mut self.headless) {
            let end = panicked.map_or(HeadlessEnd::Completed, |why| {
                HeadlessEnd::Failed(fault(why))
            });
            self.retire_headless(ctx, end);
        }
        for arrival in left {
            let mail = arrival.mail.clone();
            let context = arrival.context_gen;
            drop(arrival);
            self.finish(&mail, context, MountEvent::Disposed);
        }
        for arrival in left_headless {
            let mail = arrival.mail.clone();
            let context = mail.id.context;
            drop(arrival);
            self.close_headless(&mail);
            self.ports
                .observers
                .emit_lifecycle(LifecycleEvent::HeadlessCompleted { context });
        }
        // Whoever was running when it panicked isn't in the list any more.
        let lost: Vec<_> = lock(&self.shared.mail).values().cloned().collect();
        for mail in lost {
            self.finish(
                &mail,
                ContextGen(0),
                failed(fault(panicked.unwrap_or("lost"))),
            );
        }
        let lost_headless: Vec<_> = lock(&self.shared.headless_mail).values().cloned().collect();
        for mail in lost_headless {
            self.close_headless(&mail);
            self.fail_headless(mail.id, fault(panicked.unwrap_or("lost")));
        }
        self.shared.host_events.clear();
        lock(&self.shared.pending_reload).take();
        lock(&self.shared.sessions).take_waiting();
        self.shared.memory_pressure.store(0, Ordering::Release);
        lock(&self.shared.inspections).clear();
        self.completions.clear();
        self.ports.workers.shutdown();
    }
}

const fn pressure_bit(level: MemoryPressure) -> u8 {
    match level {
        MemoryPressure::Moderate => 1,
        MemoryPressure::Critical => 2,
    }
}

/// Takes out every item that matches. The others keep their order.
fn take_where<T>(items: &mut VecDeque<T>, doomed: impl Fn(&T) -> bool) -> Vec<T> {
    let (out, kept): (Vec<T>, Vec<T>) = items.drain(..).partition(doomed);
    items.extend(kept);
    out
}

fn next_mount_gen(counter: &AtomicU32) -> Result<MountGen, Refused> {
    let previous = counter
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
            current.checked_add(1)
        })
        .map_err(|_| Refused::Full)?;
    Ok(MountGen(previous + 1))
}

fn next_context_gen(counter: &AtomicU64) -> Result<ContextGen, Refused> {
    let previous = counter
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
            current.checked_add(1)
        })
        .map_err(|_| Refused::Full)?;
    Ok(ContextGen(previous + 1))
}

fn failed(VmFault { fault, diagnostic }: VmFault) -> MountEvent {
    MountEvent::Failed { fault, diagnostic }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bundle_check_blocks_nobody_else() {
        let bundles = Bundles::default();
        let _checking = lock(&bundles.checking);
        // With one lock for both, this would wait for itself.
        assert!(bundles.current().is_none());
    }

    #[test]
    fn mount_gen_refuses_overflow() {
        let counter = AtomicU32::new(u32::MAX - 1);
        assert_eq!(next_mount_gen(&counter), Ok(MountGen(u32::MAX)));
        assert_eq!(next_mount_gen(&counter), Err(Refused::Full));
        assert_eq!(counter.load(Ordering::Relaxed), u32::MAX);
    }
}
