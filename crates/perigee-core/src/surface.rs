//! One mount: its scripts, its tree, its layout and what its renderer has.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fmt;
use std::sync::Arc;

use perigee_layout::{
    CacheLimits, IslandOutcome, IslandReport as LayoutIslandReport, Layout, LayoutFault, Recovery,
};
use perigee_pack::BundleSnapshot;
use perigee_sdk::limits::{Pool, Reservation};
use perigee_sdk::{CancelFlag, ContextKind, ContextScope, DesignSelection, LifecycleEvent, Reply};
use perigee_types::error::{Diagnostic, FaultCode, Phase};
use perigee_types::schema::EventSpec;
use perigee_types::text::MetricsKey;
use perigee_types::wire::{Batch, Changes, EnvUpdate, Event, Op, Snapshot, Target, ToRenderer};
use perigee_types::{
    AttachmentId, BindingGen, Clock, ComponentId, ContextGen, Env, EnvRev, EventSet, Fault, NodeId,
    OpId, OwnerId, PropId, Rev, SessionGen, StreamId, TaskId, Value,
};
use perigee_ui::{Tree, Txn, UiFault, UiLimits};
use perigee_vm::{Host, HostError, ModuleCallOutcome, ScriptInput, ScriptVm, VmConfig, VmFault};

use crate::engine::{InspectedNode, InspectedProp, Inspection, MountKind, Ports, ReloadState};
use crate::lifecycle::{Exhausted, MountEvent, Repairs, notify};
use crate::modules::{ModuleHost, OwnerTree};
use crate::observer::Observers;
use crate::queue::{Mailbox, Pending};
use crate::streams::{ReadyStreamEvent, StreamHub, StreamTable};
use crate::trace::{self, Stage};
use crate::workers::{SubmitRequest, TaskCompletion, TaskKey, TaskTable, WorkerPool};

/// Takes finished messages to the renderer. Called on the engine thread, and it must not wait
/// for the renderer.
pub trait BatchSink: Send + Sync {
    fn deliver(&self, target: Target, message: Vec<u8>) -> Result<(), SinkError>;
}

/// The renderer is gone or broken. The engine stops using this attachment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SinkError;

impl fmt::Display for SinkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the renderer takes no more batches")
    }
}

impl std::error::Error for SinkError {}

/// Admitted, but not running yet.
pub(crate) struct Arrival {
    pub mail: Arc<Mailbox>,
    pub context_gen: ContextGen,
    pub kind: MountKind,
    pub bundle: Arc<BundleSnapshot>,
    pub env: Env,
    pub heap: Reservation,
    pub context: Reservation,
}

/// Why a mount is over.
pub(crate) enum End {
    Disposed,
    Failed(VmFault),
}

impl From<VmFault> for End {
    fn from(fault: VmFault) -> Self {
        Self::Failed(fault)
    }
}

impl From<Exhausted> for End {
    fn from(_: Exhausted) -> Self {
        let why = "the renderer lost its place again after a repair";
        Self::Failed(VmFault::new(FaultCode::Unavailable, Phase::Renderer, why))
    }
}

/// What a mount still wants after its part of a turn.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Wants {
    pub more: bool,
    pub deadline: Option<u64>,
}

const EVENTS_PER_TURN: usize = 8;
/// After this long the other mounts get their part.
const YIELD_MS: u64 = 8;
const REPORTS_PER_TURN: usize = 16;
/// Maximum consecutive island-driven relayouts per unchanged non-island input before oscillation recovery.
const MAX_ISLAND_RELAYOUTS: usize = 4;
const MAX_ENV_KEYS: usize = 64;

/// Retains the most recent host input only when `dev-tools` and debug mode are enabled so hot
/// reload can replay it without cloning or holding the `Value` tree in release builds.
#[derive(Clone, Default)]
struct RetainedInput {
    #[cfg(feature = "dev-tools")]
    value: Option<Value>,
}

#[cfg(not(feature = "dev-tools"))]
const _: () = assert!(std::mem::size_of::<RetainedInput>() == 0);

impl RetainedInput {
    fn record(&mut self, debug: bool, value: &Value) {
        #[cfg(feature = "dev-tools")]
        if debug {
            self.value = Some(value.clone());
        }
        #[cfg(not(feature = "dev-tools"))]
        let _ = (debug, value);
    }

    fn cloned(&self) -> Option<Value> {
        #[cfg(feature = "dev-tools")]
        {
            self.value.clone()
        }
        #[cfg(not(feature = "dev-tools"))]
        {
            None
        }
    }
}

pub(crate) struct Surface {
    // Drops first, on the thread that made it.
    vm: Box<dyn ScriptVm>,
    tree: Tree,
    /// `None` without a renderer.
    layout: Option<Layout>,
    pub mail: Arc<Mailbox>,
    pub context: ContextGen,
    owners: OwnerTree,
    modules: ModuleHost,
    tasks: TaskTable,
    streams: StreamTable,
    pending_stream_events: VecDeque<ReadyStreamEvent>,
    env: Arc<Env>,
    env_rev: EnvRev,
    last_input: RetainedInput,
    selection: Option<Arc<DesignSelection>>,
    reload_state: ReloadState,
    /// Committed, and not laid out yet.
    changes: Changes,
    layout_due: bool,
    again: bool,
    blocked: Option<Recovery>,
    island_relayouts: usize,
    island_oscillating: bool,
    /// Laid out, and not sent yet.
    pending: Vec<Op>,
    snapshot_due: bool,
    sent: Rev,
    sent_env: EnvRev,
    moved: bool,
    /// The last revision that moved anything.
    geometry_rev: Rev,
    link: Option<Link>,
    repairs: Repairs,
    first_frame: bool,
    healthy: bool,
    _context: Reservation,
}

/// The renderer that counts right now.
struct Link {
    attachment: AttachmentId,
    /// It has sent the environment that its first snapshot must match.
    ready: bool,
    first: Option<Rev>,
    /// The last snapshot it was sent.
    snapshot: Option<Rev>,
    /// Presses count from this frame on. `None` while there is no frame to trust.
    trusted: Option<Rev>,
    acked: Option<Rev>,
    in_flight: VecDeque<(Rev, Reservation)>,
    /// A batch of this size found no room.
    needs: usize,
    last_press: HashMap<NodeId, (BindingGen, u64)>,
    /// Maps delivered `EnvRev` to the exact `MetricsKey` active then, for `IslandReport` recovery.
    env_keys: BTreeMap<EnvRev, Arc<MetricsKey>>,
}

impl Surface {
    pub fn start(arrival: Arrival, session: SessionGen, ports: &Ports) -> Result<Self, VmFault> {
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
        let ui = UiLimits {
            nodes: limits.nodes,
            depth: limits.depth,
        };
        let cache = CacheLimits {
            entries: limits.text_cache_entries,
            bytes: limits.text_cache_bytes,
        };
        let selection = (arrival.kind == MountKind::Ui)
            .then(|| ports.registry.selection().cloned().map(Arc::new))
            .flatten();
        let layout = (arrival.kind == MountKind::Ui).then(|| {
            let mut layout = Layout::new(components.clone(), cache);
            if let Some(selection) = &selection {
                layout.set_selection(selection.id());
            }
            layout
        });
        let program = arrival.bundle.program(&ports.installed);
        let scope = ContextScope {
            kind: match arrival.kind {
                MountKind::Ui => ContextKind::Ui,
                MountKind::Headless => ContextKind::Headless,
            },
            pack: program.pack.clone(),
            surface: arrival.mail.id.surface,
            mount: arrival.mail.id.mount_gen,
            context: arrival.context_gen,
            session,
            clock: ports.clock.clone(),
            limits: Default::default(),
        };
        let modules = ModuleHost::new(scope, program.modules.clone(), ports.registry.clone());
        let mut surface = Self {
            vm,
            tree: Tree::new(components.clone(), ui),
            layout,
            mail: arrival.mail,
            context: arrival.context_gen,
            owners: OwnerTree::default(),
            modules,
            tasks: TaskTable::default(),
            streams: StreamTable::new(arrival.context_gen),
            pending_stream_events: VecDeque::new(),
            env: Arc::new(arrival.env),
            env_rev: EnvRev::default(),
            last_input: RetainedInput::default(),
            selection,
            reload_state: ReloadState::Fresh,
            changes: Changes::default(),
            layout_due: true,
            again: false,
            blocked: None,
            island_relayouts: 0,
            island_oscillating: false,
            pending: Vec::new(),
            snapshot_due: true,
            sent: Rev::default(),
            sent_env: EnvRev::default(),
            moved: false,
            geometry_rev: Rev::default(),
            link: None,
            repairs: Repairs::default(),
            first_frame: false,
            healthy: false,
            _context: arrival.context,
        };
        let env = ScriptInput::Env(surface.env.clone());
        // The first screen already has them.
        let input = surface.mail.take_input();
        if let Some((value, _)) = &input {
            surface.last_input.record(ports.debug, value);
        }
        surface.enter(ports, |vm, host| {
            vm.dispatch(&env, host)?;
            if let Some((value, _room)) = input {
                vm.dispatch(&ScriptInput::Data(value), host)?;
            }
            vm.mount(&program, host)
        })?;
        surface.tell(ports, MountEvent::Started);
        ports
            .observers
            .emit_lifecycle(LifecycleEvent::MountStarted {
                surface: surface.mail.id.surface,
                mount: surface.mail.id.mount_gen,
                context: surface.context,
            });
        Ok(surface)
    }

    /// Builds a fresh shadow surface for hot reload without disturbing `self`. If mounting fails,
    /// `self` remains untouched and active.
    pub fn reload_shadow(
        &self,
        bundle: Arc<BundleSnapshot>,
        context_gen: ContextGen,
        heap: Reservation,
        context: Reservation,
        session: SessionGen,
        ports: &Ports,
    ) -> Result<Self, VmFault> {
        let limits = &ports.limits;
        let components = ports.registry.components();
        let vm = ports.factory.create(VmConfig {
            heap,
            turn_ms: limits.turn_ms,
            turn_elapsed_ms: limits.turn_elapsed_ms,
            clock: ports.clock.clone(),
            components: components.clone(),
            scripts: ports.registry.scripts().clone(),
            debug: ports.debug,
        })?;
        let ui = UiLimits {
            nodes: limits.nodes,
            depth: limits.depth,
        };
        let cache = CacheLimits {
            entries: limits.text_cache_entries,
            bytes: limits.text_cache_bytes,
        };
        let layout = self.layout.as_ref().map(|_| {
            let mut layout = Layout::new(components.clone(), cache);
            if let Some(selection) = &self.selection {
                layout.set_selection(selection.id());
            }
            layout
        });
        let program = bundle.program(&ports.installed);
        let scope = ContextScope {
            kind: if self.layout.is_some() {
                ContextKind::Ui
            } else {
                ContextKind::Headless
            },
            pack: program.pack.clone(),
            surface: self.mail.id.surface,
            mount: self.mail.id.mount_gen,
            context: context_gen,
            session,
            clock: ports.clock.clone(),
            limits: Default::default(),
        };
        let modules = ModuleHost::new(scope, program.modules.clone(), ports.registry.clone());
        let mut replacement = Self {
            vm,
            tree: Tree::new(components.clone(), ui),
            layout,
            mail: self.mail.clone(),
            context: context_gen,
            owners: OwnerTree::default(),
            modules,
            tasks: TaskTable::default(),
            streams: StreamTable::new(context_gen),
            pending_stream_events: VecDeque::new(),
            env: self.env.clone(),
            env_rev: self.env_rev,
            last_input: self.last_input.clone(),
            selection: self.selection.clone(),
            reload_state: ReloadState::Fresh,
            changes: Changes::default(),
            layout_due: true,
            again: false,
            blocked: None,
            island_relayouts: 0,
            island_oscillating: false,
            pending: Vec::new(),
            snapshot_due: true,
            sent: self.sent,
            sent_env: self.sent_env,
            moved: false,
            geometry_rev: self.geometry_rev,
            link: None,
            repairs: Repairs::default(),
            first_frame: self.first_frame,
            healthy: self.healthy,
            _context: context,
        };
        let env = ScriptInput::Env(replacement.env.clone());
        let preserved = replacement.last_input.cloned();
        replacement.enter(ports, |vm, host| {
            vm.dispatch(&env, host)?;
            if let Some(value) = preserved {
                vm.dispatch(&ScriptInput::Data(value), host)?;
            }
            vm.mount(&program, host)
        })?;
        Ok(replacement)
    }

    /// Moves the active renderer link onto a freshly mounted reload replacement.
    pub fn take_link_from(&mut self, previous: &mut Self) {
        if let Some(mut link) = previous.link.take() {
            // Untrust pre-reload revisions until the replacement publishes its first snapshot,
            // so stale events targeting reused node IDs cannot trigger reloaded handlers.
            link.trusted = None;
            link.last_press.clear();
            self.mail.prune_island_reports(|_| false);
            self.link = Some(link);
            self.snapshot_due = true;
            self.pending.clear();
        }
    }

    pub fn set_reload_state(&mut self, state: ReloadState) {
        self.reload_state = state;
    }

    pub fn is_ui(&self) -> bool {
        self.layout.is_some()
    }

    /// Safe debug-only structural inspection of this surface with zero private values.
    pub fn inspect(&self, ports: &Ports) -> Inspection {
        let mut records = self.tree.snapshot();
        if let Some(layout) = &self.layout {
            layout.fill(&mut records);
        }
        let components = self.tree.components();
        let nodes = records
            .into_iter()
            .map(|record| {
                let spec = components.get(record.kind);
                let component = spec
                    .map(|spec| spec.name.to_string())
                    .unwrap_or_else(|| format!("#{}", record.kind.0));
                let props = record
                    .props
                    .iter()
                    .map(|(id, value)| {
                        let name = spec
                            .and_then(|spec| spec.prop(*id))
                            .map(|prop| prop.name.to_string())
                            .unwrap_or_else(|| format!("#{}", id.0));
                        InspectedProp {
                            id: *id,
                            name,
                            kind: value.type_name(),
                        }
                    })
                    .collect();
                InspectedNode {
                    id: record.id,
                    kind: record.kind,
                    component,
                    parent: record.parent,
                    props,
                    rect: record.rect,
                    content: record.content,
                    measure_rev: record.measure_rev,
                    binding_gen: record.binding_gen,
                    events: record.events,
                }
            })
            .collect();
        let (selection_id, design, providers) = match &self.selection {
            Some(selection) => (
                selection.id(),
                selection.design.as_ref().map(|name| name.to_string()),
                selection
                    .controls
                    .iter()
                    .map(|(component, provider)| (component.to_string(), provider.id.to_string()))
                    .collect(),
            ),
            None => (0, None, BTreeMap::new()),
        };
        Inspection {
            surface: self.mail.id.surface,
            mount_gen: self.mail.id.mount_gen,
            rev: self.sent,
            env_rev: self.env_rev,
            reload_state: self.reload_state,
            selection_id,
            design,
            providers,
            nodes,
            active_tasks: self.tasks.len(),
            active_streams: self.streams.len(),
            worker_stats: ports.workers.stats(),
            stream_stats: ports.streams.stats(),
        }
    }

    fn tell(&self, ports: &Ports, event: MountEvent) {
        let now = ports.clock.monotonic_ms();
        match &event {
            MountEvent::FirstFrameApplied => {
                ports
                    .observers
                    .emit_lifecycle(LifecycleEvent::FirstFrameApplied {
                        surface: self.mail.id.surface,
                        mount: self.mail.id.mount_gen,
                    });
            }
            MountEvent::Healthy => {
                ports
                    .observers
                    .emit_lifecycle(LifecycleEvent::MountHealthy {
                        surface: self.mail.id.surface,
                        mount: self.mail.id.mount_gen,
                    });
            }
            MountEvent::Contained { fault, .. } | MountEvent::Blocked { fault, .. } => {
                ports.observers.emit_fault(*fault, now);
            }
            _ => {}
        }
        notify(&*ports.observer, self.mail.id, event);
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
    ) -> Result<(), End> {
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
        outcome?;
        Ok(())
    }

    /// Order: control, async deadlines & streams, inputs, staged design, layout & islands, delivery.
    pub fn turn(&mut self, current_session: SessionGen, ports: &Ports) -> Result<Wants, End> {
        let began = ports.clock.monotonic_ms();
        let control = self.mail.take_control();
        self.control(control, began, ports)?;
        self.async_work(began, current_session, ports)?;
        let more = self.inputs(began, ports)?;
        if let Some(selection) = self.mail.take_staged_design() {
            self.apply_design_selection(selection);
        }
        let replacing = self.mail.replacing_link();
        if !replacing {
            self.arrange(ports);
            self.apply_island_reports(ports);
            self.deliver(ports)?;
        }
        let deadline = [self.repairs.deadline(), self.tasks.next_deadline()]
            .into_iter()
            .flatten()
            .min();
        Ok(Wants {
            more: replacing
                || more
                || self.again
                || !self.pending_stream_events.is_empty()
                || self.streams.has_pending(),
            deadline,
        })
    }

    fn async_work(
        &mut self,
        now: u64,
        current_session: SessionGen,
        ports: &Ports,
    ) -> Result<(), End> {
        for (key, mf) in self.tasks.expire_due(now) {
            let (fault, _) = Fault::from_module(mf, Phase::Task);
            ports.observers.emit_fault(fault, now);
            let input = ScriptInput::TaskResolved {
                task: key.task,
                owner: key.owner,
                result: Err(fault),
            };
            self.enter(ports, |vm, host| vm.dispatch(&input, host))?;
        }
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
            if self.mail.is_disposed() {
                return Err(End::Disposed);
            }
            if !self.owners.is_alive(ready.owner) {
                continue;
            }
            let input = ScriptInput::StreamUpdate {
                stream: ready.stream,
                owner: ready.owner,
                event: ready.event,
            };
            self.enter(ports, |vm, host| vm.dispatch(&input, host))?;
        }
        Ok(())
    }

    fn control(&mut self, control: Pending, now: u64, ports: &Ports) -> Result<(), End> {
        if self.mail.is_disposed() {
            return Err(End::Disposed);
        }
        if control.unlinked {
            self.unlink();
        }
        if let Some(attachment) = control.attach {
            self.link = Some(Link {
                attachment,
                ready: false,
                first: None,
                snapshot: None,
                trusted: None,
                acked: None,
                in_flight: VecDeque::new(),
                needs: 0,
                last_press: HashMap::new(),
                env_keys: BTreeMap::new(),
            });
            self.snapshot_due = true;
        }
        if let Some(selection) = control.design {
            self.apply_design_selection(selection);
        }
        if let Some(update) = control.env {
            self.change_env(update, ports)?;
        }
        if let Some(rev) = control.ack {
            self.acked(rev, ports);
        }
        if let Some(seen) = control.resync {
            self.repair(seen, now, ports)?;
        }
        if !self.mail.replacing_link()
            && self
                .repairs
                .deadline()
                .is_some_and(|deadline| now >= deadline)
        {
            let why = "the renderer didn't publish its repair in time";
            let fault = VmFault::new(FaultCode::Deadline, Phase::Renderer, why);
            return Err(End::Failed(fault));
        }
        let shown = self.link.as_ref().is_some_and(|link| link.acked.is_some());
        if control.healthy && shown && !self.healthy {
            self.healthy = true;
            self.tell(ports, MountEvent::Healthy);
        }
        Ok(())
    }

    fn repair(&mut self, seen: Rev, now: u64, ports: &Ports) -> Result<(), Exhausted> {
        let Some(link) = &mut self.link else {
            return Ok(());
        };
        // Without one, the first is still to come.
        let Some(snapshot) = link.snapshot else {
            return Ok(());
        };
        if seen >= snapshot {
            self.repairs.request(now, ports.limits.repairs_per_minute)?;
            self.snapshot_due = true;
            // It will never acknowledge these.
            link.in_flight.clear();
            link.needs = 0;
        } else if link.acked < Some(snapshot) {
            // The answer is already on its way. It still has to arrive.
            let deadline = now.saturating_add(ports.limits.repair_ms);
            self.repairs.expect(snapshot, deadline);
        }
        Ok(())
    }

    fn unlink(&mut self) {
        self.link = None;
        self.snapshot_due = true;
        self.pending.clear();
        self.repairs.detached();
    }

    fn change_env(&mut self, update: EnvUpdate, ports: &Ports) -> Result<(), VmFault> {
        let selection_id = self.selection_id();
        let Some(link) = &mut self.link else {
            return Ok(());
        };
        if link.ready && update.env_rev <= self.env_rev {
            return Ok(());
        }
        // Another renderer may be able to measure what the last one couldn't.
        self.layout_due |= !link.ready;
        link.ready = true;
        self.env_rev = update.env_rev;
        let key = metrics_key_for(&update.env, selection_id);
        link.env_keys.insert(update.env_rev, key);
        while link.env_keys.len() > MAX_ENV_KEYS {
            link.env_keys.pop_first();
        }
        if *self.env != update.env {
            let layout_env_changed = self.env.viewport_px != update.env.viewport_px
                || self.env.insets_px != update.env.insets_px
                || self.env.density != update.env.density
                || self.env.font_scale != update.env.font_scale
                || self.env.locale != update.env.locale
                || self.env.rtl != update.env.rtl
                || self.env.font_rev != update.env.font_rev
                || self.env.metrics != update.env.metrics;
            if layout_env_changed {
                self.island_relayouts = 0;
                self.island_oscillating = false;
            }
            self.layout_due = true;
            self.env = Arc::new(update.env);
            let input = ScriptInput::Env(self.env.clone());
            self.enter(ports, |vm, host| vm.dispatch(&input, host))?;
        }
        Ok(())
    }

    fn selection_id(&self) -> u64 {
        self.selection
            .as_ref()
            .map_or(0, |selection| selection.id())
    }

    fn apply_design_selection(&mut self, selection: Arc<DesignSelection>) {
        let id = selection.id();
        self.selection = Some(selection);
        if let Some(layout) = &mut self.layout {
            layout.set_selection(id);
        }
        if let Some(link) = &mut self.link
            && link.ready
        {
            link.env_keys
                .insert(self.env_rev, metrics_key_for(&self.env, id));
        }
        self.island_relayouts = 0;
        self.island_oscillating = false;
        self.layout_due = true;
        self.snapshot_due = true;
    }

    fn apply_island_reports(&mut self, ports: &Ports) {
        let reports = self.mail.take_island_reports();
        if reports.is_empty() {
            return;
        }
        let Some(link) = &self.link else {
            return;
        };
        let current_target = Target {
            surface: self.mail.id.surface,
            mount_gen: self.mail.id.mount_gen,
            attachment: link.attachment,
        };
        let mut any_changed = false;
        let mut oscillated = false;
        for (report, _room) in reports {
            if report.target != current_target {
                continue;
            }
            if self.tree.binding(report.node).is_none() {
                continue;
            }
            let Some(key) = self
                .link
                .as_ref()
                .and_then(|link| link.env_keys.get(&report.env_rev))
                .cloned()
            else {
                continue;
            };
            let layout_report = LayoutIslandReport {
                node: report.node,
                measure_rev: report.measure_rev,
                seq: report.seq,
                key,
                size_px: (report.width_px, report.height_px),
            };
            let Some(layout) = &mut self.layout else {
                continue;
            };
            if self.island_oscillating {
                continue;
            }
            match layout.check_island_report(&layout_report) {
                IslandOutcome::Rejected => {}
                IslandOutcome::Unchanged => {
                    layout.apply_island_report(&layout_report);
                }
                IslandOutcome::Changed => {
                    if self.island_relayouts >= MAX_ISLAND_RELAYOUTS {
                        oscillated = true;
                        break;
                    }
                    if layout.apply_island_report(&layout_report) == IslandOutcome::Changed {
                        any_changed = true;
                    }
                }
            }
        }
        if oscillated {
            self.island_oscillating = true;
            self.enter_layout_recovery(ports, "island measurement oscillated");
        } else if any_changed {
            self.island_relayouts += 1;
            self.layout_due = true;
            self.arrange(ports);
        }
    }

    fn enter_layout_recovery(&mut self, ports: &Ports, why: &str) {
        let Some(layout) = &self.layout else {
            return;
        };
        let recovery = layout.recovery(self.first_frame);
        self.pending.clear();
        self.snapshot_due = true;
        if let Some(link) = &mut self.link {
            link.trusted = None;
        }
        if self.blocked.replace(recovery) != Some(recovery) {
            let (fault, diagnostic) = Fault::new(FaultCode::Unavailable, Phase::Layout, why);
            let event = MountEvent::Blocked {
                fault,
                diagnostic,
                recovery,
            };
            self.tell(ports, event);
        }
    }

    /// Whatever the renderer has shown, it has published.
    fn acked(&mut self, rev: Rev, ports: &Ports) {
        let Some(link) = &mut self.link else {
            return;
        };
        let known = link.first.is_some_and(|first| rev >= first) && rev <= self.sent;
        if !known || link.acked >= Some(rev) {
            return;
        }
        link.acked = Some(rev);
        while link.in_flight.front().is_some_and(|(sent, _)| *sent <= rev) {
            link.in_flight.pop_front();
        }
        self.repairs.acked(rev);
        if !self.first_frame {
            self.first_frame = true;
            self.tell(ports, MountEvent::FirstFrameApplied);
        }
    }

    /// Each input settles in the scripts before the next. Returns whether some are left.
    fn inputs(&mut self, began: u64, ports: &Ports) -> Result<bool, End> {
        if std::mem::take(&mut self.again) {
            self.enter(ports, |vm, host| vm.dispatch(&ScriptInput::Again, host))?;
        }
        if let Some((value, _room)) = self.mail.take_input() {
            self.last_input.record(ports.debug, &value);
            let input = ScriptInput::Data(value);
            self.enter(ports, |vm, host| vm.dispatch(&input, host))?;
        }
        for _ in 0..EVENTS_PER_TURN {
            if self.mail.is_disposed() {
                return Err(End::Disposed);
            }
            if ports.clock.monotonic_ms().saturating_sub(began) >= YIELD_MS {
                break;
            }
            let Some((event, _room)) = self.mail.next_event() else {
                return Ok(false);
            };
            self.event(event, ports)?;
        }
        Ok(self.mail.has_data())
    }

    fn event(&mut self, event: Event, ports: &Ports) -> Result<(), VmFault> {
        self.acked(event.observed_rev, ports);
        match self.accept(&event) {
            Ok(payload) => {
                let input = ScriptInput::Event {
                    node: event.node,
                    event: event.name,
                    payload,
                };
                self.enter(ports, |vm, host| vm.dispatch(&input, host))
            }
            Err(why) => {
                tracing::debug!(node = event.node.0, why, "dropped an event");
                Ok(())
            }
        }
    }

    /// Returns the payload if the handler that the user saw is still there.
    fn accept(&mut self, event: &Event) -> Result<Value, &'static str> {
        let link = self.link.as_mut().ok_or("no renderer")?;
        if self.blocked.is_some() {
            return Err("no layout");
        }
        if link.trusted.is_none_or(|first| event.observed_rev < first)
            || event.observed_rev > self.sent
        {
            return Err("a frame it never had");
        }
        let binding = self.tree.binding(event.node).ok_or("no such node")?;
        if binding.generation != event.binding_gen || !binding.events.contains(event.name) {
            return Err("an old binding");
        }
        let last = link.last_press.get(&event.node);
        if last.is_some_and(|(binding, seq)| *binding == event.binding_gen && event.seq <= *seq) {
            return Err("a repeat");
        }
        let spec = (self.tree.components().get(binding.kind)).ok_or("no such component")?;
        let known = spec.event(event.name).ok_or("no such event")?;
        if known.positional && (self.moved || event.observed_rev < self.geometry_rev) {
            return Err("an old layout");
        }
        (known.check(spec, &event.payload)).map_err(|_| "a malformed payload")?;
        if link.last_press.len() > self.tree.len() {
            let tree = &self.tree;
            link.last_press
                .retain(|node, _| tree.binding(*node).is_some());
        }
        link.last_press
            .insert(event.node, (event.binding_gen, event.seq));
        Ok(payload(known, event))
    }

    /// Runs scripts. Their changes become visible together, or not at all.
    fn enter(
        &mut self,
        ports: &Ports,
        run: impl FnOnce(&mut dyn ScriptVm, &mut dyn Host) -> Result<(), VmFault>,
    ) -> Result<(), VmFault> {
        let span = trace::enter(Stage::Vm, self.mail.id, self.sent.0);
        let mut notes = Notes::default();
        let mut txn = self.tree.begin();
        let mut turn = Turn {
            txn: &mut txn,
            notes: &mut notes,
            owners: &mut self.owners,
            modules: &mut self.modules,
            tasks: &mut self.tasks,
            streams: &mut self.streams,
            workers: &ports.workers,
            stream_hub: &ports.streams,
            observers: &ports.observers,
            clock: &*ports.clock,
        };
        let result = run(&mut *self.vm, &mut turn);
        if result.is_ok() {
            let changes = txn.commit();
            let removed_any = changes.ops.iter().any(|op| matches!(op, Op::Remove { .. }));
            if removed_any {
                let tree = &self.tree;
                self.mail
                    .prune_island_reports(|id| tree.binding(id).is_some());
            }
            if !changes.ops.is_empty() || !changes.dirty.geometry.is_empty() {
                self.island_relayouts = 0;
                self.island_oscillating = false;
            }
            if self.layout.is_some() {
                self.changes.ops.extend(changes.ops);
                (self.changes.dirty.geometry).extend(changes.dirty.geometry);
            }
            self.again |= notes.again;
        } else {
            txn.abort();
        }
        drop(span);
        for event in notes.events {
            self.tell(ports, event);
        }
        if notes.dropped > 0 {
            self.tell(ports, MountEvent::ReportsDropped(notes.dropped));
        }
        result
    }

    fn arrange(&mut self, ports: &Ports) {
        let Some(layout) = &mut self.layout else {
            return;
        };
        // After a fault only a difference starts another attempt.
        if !self.layout_due && self.changes.ops.is_empty() {
            return;
        }
        self.layout_due = false;
        let changes = std::mem::take(&mut self.changes);
        let span = trace::enter(Stage::Layout, self.mail.id, self.sent.0);
        let result = layout.apply(&changes, &self.env, &*ports.text);
        drop(span);
        match result {
            Ok(places) => {
                self.moved |= !places.is_empty();
                if self.blocked.take().is_some() {
                    // What the renderer missed meanwhile is gone.
                    self.snapshot_due = true;
                    self.tell(ports, MountEvent::Resumed);
                }
                if self.snapshot_due {
                    self.pending.clear();
                } else {
                    self.pending.extend(changes.ops);
                    self.pending.extend(places);
                }
            }
            Err(fault) => {
                let recovery = layout.recovery(self.first_frame);
                self.pending.clear();
                self.snapshot_due = true;
                if let Some(link) = &mut self.link {
                    link.trusted = None;
                }
                if self.blocked.replace(recovery) != Some(recovery) {
                    let code = match fault {
                        LayoutFault::UnknownNode(_) => FaultCode::Internal,
                        LayoutFault::OutOfRange => FaultCode::Limit,
                        _ => FaultCode::Unavailable,
                    };
                    let (fault, diagnostic) = Fault::new(code, Phase::Layout, &fault.to_string());
                    let event = MountEvent::Blocked {
                        fault,
                        diagnostic,
                        recovery,
                    };
                    self.tell(ports, event);
                }
            }
        }
    }

    fn deliver(&mut self, ports: &Ports) -> Result<(), End> {
        // A snapshot costs less than a longer list of changes, and has a known size.
        if self.pending.len() > 2 * self.tree.len() + 64 {
            self.pending = Vec::new();
            self.snapshot_due = true;
        }
        let Some(link) = (self.link.as_mut()).filter(|link| link.ready) else {
            return Ok(());
        };
        let fresh = self.snapshot_due || !self.pending.is_empty() || self.env_rev != self.sent_env;
        if self.blocked.is_some()
            || !fresh
            || link.in_flight.len() >= ports.limits.batches_in_flight
            || !has_room(&ports.wire, link.needs)
        {
            return Ok(());
        }
        let Some(next) = self.sent.0.checked_add(1) else {
            let why = "too many revisions";
            return Err(VmFault::new(FaultCode::Limit, Phase::Renderer, why).into());
        };
        let rev = Rev(next);
        let target = Target {
            surface: self.mail.id.surface,
            mount_gen: self.mail.id.mount_gen,
            attachment: link.attachment,
        };
        let span = trace::enter(Stage::Encode, self.mail.id, rev.0);
        let message = if self.snapshot_due {
            let mut nodes = self.tree.snapshot();
            if let Some(layout) = &self.layout {
                layout.fill(&mut nodes);
            }
            ToRenderer::Snapshot(Snapshot {
                target,
                rev,
                env_rev: self.env_rev,
                nodes,
            })
        } else {
            ToRenderer::Batch(Batch {
                target,
                base_rev: self.sent,
                rev,
                env_rev: self.env_rev,
                ops: std::mem::take(&mut self.pending),
            })
        };
        let bytes = message.encode();
        drop(span);
        let Ok(room) = ports.wire.reserve(bytes.len()) else {
            if bytes.len() > ports.wire.limit() && self.snapshot_due {
                let why = "the whole screen is larger than the renderer's buffers";
                return Err(VmFault::new(FaultCode::Limit, Phase::Renderer, why).into());
            }
            match message {
                // Too large on its own. A snapshot may still fit.
                ToRenderer::Batch(_) if bytes.len() > ports.wire.limit() => {
                    self.snapshot_due = true;
                    return self.deliver(ports);
                }
                ToRenderer::Batch(batch) => self.pending = batch.ops,
                ToRenderer::Snapshot(_) => {}
            }
            link.needs = bytes.len();
            return Ok(());
        };
        link.needs = 0;
        link.in_flight.push_back((rev, room));
        if std::mem::take(&mut self.snapshot_due) {
            link.snapshot = Some(rev);
            link.first.get_or_insert(rev);
            link.trusted.get_or_insert(rev);
            let deadline = ports
                .clock
                .monotonic_ms()
                .saturating_add(ports.limits.repair_ms);
            self.repairs.sent(rev, deadline);
        }
        self.sent = rev;
        self.sent_env = self.env_rev;
        if std::mem::take(&mut self.moved) {
            self.geometry_rev = rev;
        }
        let _span = trace::enter(Stage::Deliver, self.mail.id, rev.0);
        if ports.sink.deliver(target, bytes).is_err() {
            self.mail.retire(target.attachment);
            self.unlink();
            self.tell(ports, MountEvent::RendererLost);
        }
        Ok(())
    }

    /// Whether another mount has made the room that this one waits for.
    pub fn can_continue(&self, ports: &Ports) -> bool {
        (self.link.as_ref()).is_some_and(|link| link.needs > 0 && has_room(&ports.wire, link.needs))
            || !self.pending_stream_events.is_empty()
            || self.streams.has_pending()
    }

    /// Runs the scripts' cleanups. Dropping the rest releases it.
    pub fn dispose(mut self, ports: &Ports) {
        self.tasks.clear();
        self.streams.clear();
        let mut notes = Notes::default();
        let mut txn = self.tree.begin();
        let mut turn = Turn {
            txn: &mut txn,
            notes: &mut notes,
            owners: &mut self.owners,
            modules: &mut self.modules,
            tasks: &mut self.tasks,
            streams: &mut self.streams,
            workers: &ports.workers,
            stream_hub: &ports.streams,
            observers: &ports.observers,
            clock: &*ports.clock,
        };
        self.vm.dispose(&mut turn);
        self.tasks.clear();
        self.streams.clear();
    }
}

fn has_room(pool: &Pool, needs: usize) -> bool {
    pool.limit() - pool.used().min(pool.limit()) >= needs
}

fn metrics_key_for(env: &Env, selection: u64) -> Arc<MetricsKey> {
    Arc::new(MetricsKey {
        density: env.density.into(),
        font_scale: env.font_scale.into(),
        font_rev: env.font_rev,
        generation: env.metrics.generation,
        locale: env.locale.clone(),
        rtl: env.rtl,
        selection,
    })
}

fn payload(spec: &EventSpec, event: &Event) -> Value {
    if spec.payload.is_empty() {
        return Value::Null;
    }
    let fields = spec.payload.iter().filter_map(|field| {
        let value = event.payload.get(&field.id)?;
        Some((field.name.to_string(), field.kind.write(value)))
    });
    Value::Record(fields.collect())
}

#[derive(Default)]
struct Notes {
    events: Vec<MountEvent>,
    dropped: usize,
    again: bool,
}

impl Notes {
    fn add(&mut self, event: MountEvent) {
        if self.events.len() < REPORTS_PER_TURN {
            self.events.push(event);
        } else {
            self.dropped = self.dropped.saturating_add(1);
        }
    }
}

/// The tree, as the scripts may change it in one turn.
struct Turn<'a, 'b> {
    txn: &'a mut Txn<'b>,
    notes: &'a mut Notes,
    owners: &'a mut OwnerTree,
    modules: &'a mut ModuleHost,
    tasks: &'a mut TaskTable,
    streams: &'a mut StreamTable,
    workers: &'a WorkerPool,
    stream_hub: &'a StreamHub,
    observers: &'a Observers,
    clock: &'a dyn Clock,
}

fn refused<T>(result: Result<T, UiFault>) -> Result<T, HostError> {
    result.map_err(|fault| HostError::new(fault.code, fault.message))
}

impl Host for Turn<'_, '_> {
    fn open_owner(&mut self, parent: OwnerId) -> Result<OwnerId, HostError> {
        let id = refused(self.txn.open_owner(parent))?;
        self.owners.record_open(parent, id);
        Ok(id)
    }

    fn release_owner(&mut self, owner: OwnerId) -> Result<(), HostError> {
        refused(self.txn.release_owner(owner))?;
        let released = self.owners.release(owner)?;
        self.tasks.release_owners(&released);
        self.streams.release_owners(&released);
        Ok(())
    }

    fn create(&mut self, owner: OwnerId, kind: ComponentId) -> Result<NodeId, HostError> {
        refused(self.txn.create(owner, kind))
    }

    fn set(&mut self, id: NodeId, prop: PropId, value: &Value) -> Result<(), HostError> {
        refused(self.txn.set(id, prop, value))
    }

    fn reset(&mut self, id: NodeId, prop: PropId) -> Result<(), HostError> {
        refused(self.txn.reset(id, prop))
    }

    fn bind(&mut self, id: NodeId, events: EventSet) -> Result<(), HostError> {
        refused(self.txn.bind(id, events))
    }

    fn place(
        &mut self,
        parent: NodeId,
        id: NodeId,
        before: Option<NodeId>,
    ) -> Result<(), HostError> {
        refused(self.txn.place(parent, id, before))
    }

    fn remove(&mut self, id: NodeId) -> Result<(), HostError> {
        refused(self.txn.remove(id))
    }

    fn report(&mut self, fault: Fault, diagnostic: Diagnostic) {
        self.observers.emit_fault(fault, self.clock.monotonic_ms());
        self.notes.add(MountEvent::Contained { fault, diagnostic });
    }

    fn warn(&mut self, message: &str) {
        let end = message.floor_char_boundary(Diagnostic::MAX_BYTES);
        self.notes
            .add(MountEvent::Warning(message[..end].to_owned()));
    }

    fn request_turn(&mut self) {
        self.notes.again = true;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "dev-tools")]
    #[test]
    fn last_input_is_retained_only_when_debug_is_enabled() {
        let mut retained = RetainedInput::default();
        assert_eq!(retained.cloned(), None);

        let initial = Value::record([("title", Value::from("release"))]);
        retained.record(false, &initial);
        assert_eq!(
            retained.cloned(),
            None,
            "release mode must not clone or retain input"
        );

        let first = Value::record([("title", Value::from("first"))]);
        retained.record(true, &first);
        assert_eq!(retained.cloned(), Some(first));

        let updated = Value::record([("title", Value::from("updated"))]);
        retained.record(true, &updated);
        assert_eq!(retained.cloned(), Some(updated.clone()));
        assert_eq!(retained.clone().cloned(), Some(updated));
    }

    #[cfg(not(feature = "dev-tools"))]
    #[test]
    fn last_input_is_omitted_without_dev_tools() {
        assert_eq!(std::mem::size_of::<RetainedInput>(), 0);
        let mut retained = RetainedInput::default();
        retained.record(true, &Value::record([("title", Value::from("never"))]));
        assert_eq!(retained.cloned(), None);
    }
}
