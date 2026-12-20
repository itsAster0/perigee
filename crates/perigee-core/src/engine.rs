//! Puts an engine together, and lets other threads talk to it.

use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use perigee_pack::{Active, BundleSnapshot, PackError};
use perigee_sdk::limits::{InvalidLimit, Limits, Pool, Reservation};
use perigee_sdk::{
    BundleRequest, Plugin, ProviderError, Registry, RegistryBuilder, RegistryError, Renderer,
};
use perigee_types::error::{FaultCode, Phase};
use perigee_types::pack::Installed;
use perigee_types::schema::Platform;
use perigee_types::text::TextPort;
use perigee_types::wire::{MAX_MESSAGE, ToEngine, WireError};
use perigee_types::{Clock, Env, MountGen, SurfaceId, Value};
use perigee_vm::{VmFactory, VmFault};

use crate::lifecycle::{MountEvent, MountId, Observer, notify};
use crate::queue::Mailbox;
use crate::surface::{Arrival, BatchSink, End, Surface};
use crate::tick::{Engine, Next, Wakeup};

/// What all engines of one app share. More engines never mean more memory.
#[derive(Clone, Debug)]
pub struct Admission {
    limits: Arc<Limits>,
    heap: Pool,
    ui: Pool,
    headless: Pool,
}

impl Admission {
    pub fn new(limits: Limits) -> Result<Self, InvalidLimit> {
        limits.validate()?;
        Ok(Self {
            heap: Pool::new(limits.host_heap_bytes),
            ui: Pool::new(limits.ui_contexts),
            headless: Pool::new(limits.headless_contexts),
            limits: Arc::new(limits),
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
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Registry(error) => error.fmt(f),
            Self::Missing(what) => write!(f, "the engine needs a {what}"),
        }
    }
}

impl std::error::Error for BuildError {}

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
            factory: None,
            text: None,
            sink: None,
            observer: None,
            clock: None,
        }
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
        let limits = self.config.admission.limits.clone();
        let installed = Arc::new(registry.installed(factory.std_version()));
        let shared = Arc::new(Shared {
            admission: self.config.admission,
            renders: self.renders,
            registry: registry.clone(),
            installed: installed.clone(),
            queued: Pool::new(limits.engine_bytes),
            wire: Pool::new(limits.wire_bytes),
            mail: Mutex::default(),
            arrivals: Mutex::default(),
            bundles: Mutex::default(),
            generation: AtomicU32::new(0),
            stop: AtomicBool::new(false),
            stopped: AtomicBool::new(false),
            wakeup: Wakeup::default(),
        });
        let ports = Ports {
            factory,
            registry,
            installed,
            text: self.text.ok_or(BuildError::Missing("text port"))?,
            sink: self.sink.ok_or(BuildError::Missing("batch sink"))?,
            observer: self.observer.ok_or(BuildError::Missing("observer"))?,
            clock: self.clock.ok_or(BuildError::Missing("clock"))?,
            wire: shared.wire.clone(),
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
    pub text: Arc<dyn TextPort>,
    pub sink: Arc<dyn BatchSink>,
    pub observer: Arc<dyn Observer>,
    pub clock: Arc<dyn Clock>,
    /// Batches that renderers haven't acknowledged.
    pub wire: Pool,
    pub limits: Arc<Limits>,
    pub debug: bool,
}

/// What both sides see.
pub(crate) struct Shared {
    admission: Admission,
    renders: bool,
    registry: Arc<Registry>,
    installed: Arc<Installed>,
    /// Messages that wait for the engine.
    queued: Pool,
    wire: Pool,
    mail: Mutex<BTreeMap<MountId, Arc<Mailbox>>>,
    /// Bounded by admission, which each of them has passed.
    arrivals: Mutex<VecDeque<Arrival>>,
    bundles: Mutex<Active>,
    generation: AtomicU32,
    stop: AtomicBool,
    stopped: AtomicBool,
    pub wakeup: Wakeup,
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
        lock(&self.shared.bundles).current().cloned()
    }

    /// Asks the chosen provider and checks what it offers. It may read files, so call it on a
    /// worker thread. After a failure the bundle in use stays.
    pub fn load_bundle(
        &self,
        targeting: &BTreeMap<String, String>,
    ) -> Result<Arc<BundleSnapshot>, LoadError> {
        let current = lock(&self.shared.bundles).current().map(|it| it.hash());
        let request = BundleRequest {
            installed: &self.shared.installed,
            targeting,
            current,
        };
        let candidate = self.shared.registry.bundles().resolve(&request);
        let candidate = candidate.map_err(LoadError::Provider)?;
        (lock(&self.shared.bundles).activate(candidate, &self.shared.installed))
            .map_err(LoadError::Pack)
    }

    /// Starts a mount. If the surface has one, that one stays until the new one has built its
    /// screen, so a broken bundle doesn't take a working screen away.
    pub fn mount(&self, request: MountRequest) -> Result<MountId, Refused> {
        let shared = &*self.shared;
        if request.kind == MountKind::Ui && !shared.renders {
            return Err(Refused::Invalid("this engine has no renderer"));
        }
        check_env(&request.env)?;
        (request.bundle.check(&shared.installed)).map_err(Refused::Incompatible)?;
        let (context, heap) = shared.admission.admit(request.kind)?;
        let limits = &shared.admission.limits;
        let id = MountId {
            surface: request.surface,
            mount_gen: next_mount_gen(&shared.generation)?,
        };
        let mail = Arc::new(Mailbox::new(
            id,
            request.kind == MountKind::Ui,
            limits.surface_messages,
            shared.queued.split(limits.surface_bytes),
            shared.queued.clone(),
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
            lock(&shared.mail).insert(id, mail.clone());
            arrivals.push_back(Arrival {
                mail,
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
        };
        self.mailbox(MountId::of(target))?.post(message)?;
        self.shared.wakeup.notify();
        Ok(())
    }

    /// Replaces the host's data for a mount. Only the newest value is kept.
    pub fn update_input(&self, mount: MountId, value: Value) -> Result<(), Refused> {
        self.mailbox(mount)?.update_input(value)?;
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
        }
    }
}

/// Decoding has made sure that the numbers are finite.
fn check_env(env: &Env) -> Result<(), Refused> {
    const MAX_CONTROL_METRICS: usize = 1024;
    const MAX_CONTROL_NAME: usize = 128;
    const MAX_CONTROL_SIZE: f32 = 100_000.0;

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
}

impl Core {
    pub fn new(ports: Ports, shared: Arc<Shared>) -> Self {
        Self {
            ports,
            shared,
            surfaces: VecDeque::new(),
        }
    }

    /// Gives every mount one bounded part, starting with another one each time.
    pub fn turn(&mut self) -> Next {
        if self.shared.stop.load(Ordering::Acquire) {
            self.stop(None);
            return Next::Stopped;
        }
        let mut more = self.arrive();
        let mut deadline: Option<u64> = None;
        for _ in 0..self.surfaces.len() {
            let Some(mut surface) = self.surfaces.pop_front() else {
                break;
            };
            match surface.turn(&self.ports) {
                Ok(wants) => {
                    more |= wants.more;
                    deadline = [deadline, wants.deadline].into_iter().flatten().min();
                    self.surfaces.push_back(surface);
                }
                Err(end) => self.retire(surface, end),
            }
        }
        more |= (self.surfaces.iter()).any(|surface| surface.can_continue(&self.ports));
        if self.surfaces.len() > 1 {
            self.surfaces.rotate_left(1);
        }
        match deadline {
            _ if more => Next::Ready,
            Some(deadline) => Next::Until(deadline),
            None => Next::Idle,
        }
    }

    /// Returns whether more mounts are waiting.
    fn arrive(&mut self) -> bool {
        let Some(arrival) = lock(&self.shared.arrivals).pop_front() else {
            return false;
        };
        let mail = arrival.mail.clone();
        if mail.is_disposed() {
            drop(arrival);
            self.finish(&mail, MountEvent::Disposed);
        } else {
            match Surface::start(arrival, &self.ports) {
                Ok(surface) => {
                    let same = |old: &Surface| old.mail.id.surface == mail.id.surface;
                    if let Some(at) = self.surfaces.iter().position(same)
                        && let Some(old) = self.surfaces.remove(at)
                    {
                        self.retire(old, End::Disposed);
                    }
                    self.surfaces.push_back(surface);
                }
                Err(fault) => self.finish(&mail, failed(fault)),
            }
        }
        !lock(&self.shared.arrivals).is_empty()
    }

    fn retire(&self, surface: Surface, end: End) {
        let mail = surface.mail.clone();
        // Nothing may arrive while the cleanups run.
        self.close(&mail);
        let event = match end {
            End::Disposed => {
                surface.dispose();
                MountEvent::Disposed
            }
            End::Failed(fault) => {
                drop(surface);
                failed(fault)
            }
        };
        notify(&*self.ports.observer, mail.id, event);
    }

    fn close(&self, mail: &Mailbox) {
        mail.close();
        lock(&self.shared.mail).remove(&mail.id);
    }

    fn finish(&self, mail: &Mailbox, event: MountEvent) {
        self.close(mail);
        notify(&*self.ports.observer, mail.id, event);
    }

    /// After a panic no state here can be trusted, so nothing more runs on it.
    pub fn stop(&mut self, panicked: Option<&str>) {
        let left: Vec<_> = {
            let mut arrivals = lock(&self.shared.arrivals);
            self.shared.stopped.store(true, Ordering::Release);
            arrivals.drain(..).collect()
        };
        let fault = |why| VmFault::new(FaultCode::Internal, Phase::Task, why);
        for surface in std::mem::take(&mut self.surfaces) {
            let end = panicked.map_or(End::Disposed, |why| End::Failed(fault(why)));
            self.retire(surface, end);
        }
        for arrival in left {
            let mail = arrival.mail.clone();
            drop(arrival);
            self.finish(&mail, MountEvent::Disposed);
        }
        // Whoever was running when it panicked isn't in the list any more.
        let lost: Vec<_> = lock(&self.shared.mail).values().cloned().collect();
        for mail in lost {
            self.finish(&mail, failed(fault(panicked.unwrap_or("lost"))));
        }
    }
}

fn next_mount_gen(counter: &AtomicU32) -> Result<MountGen, Refused> {
    let previous = counter
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
            current.checked_add(1)
        })
        .map_err(|_| Refused::Full)?;
    Ok(MountGen(previous + 1))
}

fn failed(VmFault { fault, diagnostic }: VmFault) -> MountEvent {
    MountEvent::Failed { fault, diagnostic }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mount_gen_refuses_overflow() {
        let counter = AtomicU32::new(u32::MAX - 1);
        assert_eq!(next_mount_gen(&counter), Ok(MountGen(u32::MAX)));
        assert_eq!(next_mount_gen(&counter), Err(Refused::Full));
        assert_eq!(counter.load(Ordering::Relaxed), u32::MAX);
    }
}
