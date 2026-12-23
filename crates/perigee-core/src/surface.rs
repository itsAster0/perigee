//! One mount: its scripts, its tree, its layout and what its renderer has.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fmt;
use std::sync::Arc;

use perigee_layout::{
    CacheLimits, IslandOutcome, IslandReport as LayoutIslandReport, Layout, LayoutFault, Recovery,
};
use perigee_pack::BundleSnapshot;
use perigee_sdk::limits::{Pool, Reservation};
use perigee_sdk::{
    CancelFlag, ContextKind, ContextScope, DesignSelection, GrantSet, LifecycleEvent, Reply,
    enter_call,
};
use perigee_types::error::{Diagnostic, FaultCode, Phase};
use perigee_types::schema::{ComponentSpec, ComponentTable, EventSpec, Kind, Platform};
use perigee_types::shared;
use perigee_types::text::MetricsKey;
use perigee_types::wire::{
    Batch, Changes, EnvUpdate, Event, Op, Snapshot, SnapshotEncoder, Target, ToRenderer,
};
use perigee_types::{
    AttachmentId, BindingGen, Clock, ComponentId, ContextGen, Env, EnvRev, EventId, EventSet,
    Fault, GrantEpoch, HandleLease, HandleRef, LeaseId, MemoryPressure, NodeId, OpId, OwnerId,
    PropId, PropValue, PxRect, Rev, SessionGen, StreamId, TaskId, Value,
};
use perigee_ui::{Tree, Txn, UiFault, UiLimits};
use perigee_vm::{
    Host, HostError, ModuleCallOutcome, ScriptInput, ScriptSpan, ScriptVm, VmConfig, VmFault,
};

use crate::engine::{InspectedNode, InspectedProp, Inspection, MountKind, Ports, ReloadState};
use crate::handles::{ClosedHandle, HandleTable};
use crate::lifecycle::{Exhausted, MountEvent, Repairs, notify};
use crate::measure::{CallSpan, Settings, script_span};
use crate::modules::{ModuleHost, OwnerTree};
use crate::observer::Observers;
use crate::queue::{Mailbox, Pending, QueuedInput};
use crate::streams::{ReadyStreamEvent, StreamHub, StreamTable};
use crate::trace::{self, Stage};
use crate::workers::{SubmitRequest, TaskCompletion, TaskKey, TaskTable, WorkerPool, next_call};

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
    pub session: SessionGen,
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

/// Each kind of work (completions, streams, events) has its own slice, so none starves another.
pub(crate) const EVENTS_PER_TURN: usize = 8;
/// After this long the other mounts get their part.
pub(crate) const YIELD_MS: u64 = 8;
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
    fn record_queued(&mut self, debug: bool, input: &QueuedInput) {
        match input {
            QueuedInput::Owned(v) => self.record(debug, v),
            #[cfg(feature = "dev-tools")]
            QueuedInput::Wire(w) if debug => {
                self.value = Some(w.decode().expect("validated input"))
            }
            _ => {}
        }
    }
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
    settings: Settings,
    tree: Tree,
    /// `None` without a renderer.
    layout: Option<Layout>,
    pub mail: Arc<Mailbox>,
    pub context: ContextGen,
    pack_id: String,
    manifest_grants: Vec<String>,
    /// What `modules` works with. The mailbox may already have newer ones.
    user_grants: GrantSet,
    session: SessionGen,
    owners: OwnerTree,
    modules: ModuleHost,
    handles: HandleTable,
    /// Nodes whose component needs a grant. It may list some that are gone.
    gated: BTreeSet<NodeId>,
    tasks: TaskTable,
    streams: StreamTable,
    pending_stream_events: VecDeque<ReadyStreamEvent>,
    /// Unmodified host environment (original system density).
    host_env: Arc<Env>,
    /// Reactive surface-root display density multiplier (clamped to `0.5..=3.0`, default `1.0`).
    display_scale: f32,
    /// Effective environment (`host_env` with `density = host_env.density * display_scale`).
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
    pub fn start(arrival: Arrival, ports: &Ports) -> Result<Self, VmFault> {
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
        let user_grants = arrival.mail.current_grants();
        let effective = ports
            .grant_policy
            .effective(&program.pack, &program.grants, &user_grants);
        let session = arrival.session;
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
            grant_epoch: GrantEpoch(0),
            grants: effective.into_set(),
            clock: ports.clock.clone(),
            limits: Default::default(),
        };
        let mut modules = ModuleHost::new(
            scope,
            program.modules.clone(),
            ports.registry.clone(),
            ports.workers.budgets().clone(),
        );
        if arrival.kind == MountKind::Ui {
            modules.on_app_state_change(arrival.env.app_state);
        }
        let handles = HandleTable::new(limits.handles_per_context, ports.handles.clone());
        let host_env = Arc::new(arrival.env);
        let mut surface = Self {
            vm,
            settings,
            tree: Tree::new(components.clone(), ui),
            layout,
            mail: arrival.mail,
            context: arrival.context_gen,
            pack_id: program.pack.clone(),
            manifest_grants: program.grants.clone(),
            user_grants,
            session,
            owners: OwnerTree::default(),
            modules,
            handles,
            gated: BTreeSet::new(),
            tasks: TaskTable::default(),
            streams: StreamTable::new(arrival.context_gen),
            pending_stream_events: VecDeque::new(),
            host_env: host_env.clone(),
            display_scale: 1.0,
            env: host_env,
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
            surface.last_input.record_queued(ports.debug, value);
        }
        surface.enter(ports, |vm, host| {
            vm.dispatch(&env, host)?;
            if let Some((value, _room)) = input {
                match value {
                    QueuedInput::Owned(v) => vm.dispatch(&ScriptInput::Data(v), host)?,
                    QueuedInput::Wire(w) => vm.dispatch_wire(&w, host)?,
                }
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

    /// Exports a bounded state snapshot from the outgoing live VM without committing any tree
    /// mutations or risking the live mount.
    fn export_state(&mut self, ports: &Ports) -> Option<Value> {
        let mut notes = Notes::default();
        let mut next_display_scale: Option<f32> = None;
        let components = ports.registry.components();
        let platform = ports.registry.platform();
        let system_density = self.host_env.density;
        let display_scale = self.display_scale;
        let attachment = self.link.as_ref().map(|link| link.attachment);
        let mut txn = self.tree.begin();
        let mut turn = Turn {
            txn: &mut txn,
            components,
            platform,
            system_density,
            display_scale,
            next_display_scale: &mut next_display_scale,
            attachment,
            notes: &mut notes,
            owners: &mut self.owners,
            modules: &mut self.modules,
            handles: &mut self.handles,
            gated: &mut self.gated,
            tasks: &mut self.tasks,
            streams: &mut self.streams,
            workers: &ports.workers,
            stream_hub: &ports.streams,
            observers: &ports.observers,
            clock: &*ports.clock,
        };
        let exported = self.vm.export_state(&mut turn);
        // State export is strictly read-only; discard any accidental tree edits.
        txn.abort();
        exported
    }

    /// Builds a fresh shadow surface for hot reload without disturbing `self`. If mounting fails,
    /// `self` remains untouched and active.
    pub fn reload_shadow(
        &mut self,
        bundle: Arc<BundleSnapshot>,
        context_gen: ContextGen,
        heap: Reservation,
        context: Reservation,
        ports: &Ports,
    ) -> Result<Self, VmFault> {
        let handed_off = self.export_state(ports);
        let limits = &ports.limits;
        let components = ports.registry.components();
        let turns = limits.live_turns.revision();
        let times = limits.turn_times();
        let mut vm = ports.factory.create(VmConfig {
            heap,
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
        // Reading the mailbox would hide a newer change from `self`, which stays if this fails.
        let user_grants = self.user_grants.clone();
        let effective = ports
            .grant_policy
            .effective(&program.pack, &program.grants, &user_grants);
        let session = self.session;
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
            grant_epoch: GrantEpoch(0),
            grants: effective.into_set(),
            clock: ports.clock.clone(),
            limits: Default::default(),
        };
        let mut modules = ModuleHost::new(
            scope,
            program.modules.clone(),
            ports.registry.clone(),
            ports.workers.budgets().clone(),
        );
        if self.layout.is_some() {
            modules.on_app_state_change(self.host_env.app_state);
        }
        let handles = HandleTable::new(limits.handles_per_context, ports.handles.clone());
        let mut replacement = Self {
            vm,
            settings,
            tree: Tree::new(components.clone(), ui),
            layout,
            mail: self.mail.clone(),
            context: context_gen,
            pack_id: program.pack.clone(),
            manifest_grants: program.grants.clone(),
            user_grants,
            session,
            owners: OwnerTree::default(),
            modules,
            handles,
            gated: BTreeSet::new(),
            tasks: TaskTable::default(),
            streams: StreamTable::new(context_gen),
            pending_stream_events: VecDeque::new(),
            host_env: self.host_env.clone(),
            display_scale: 1.0,
            env: self.host_env.clone(),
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
            if let Some(state) = handed_off.as_ref() {
                vm.restore(state, host)?;
            }
            vm.mount(&program, host)
        })?;
        Ok(replacement)
    }

    pub fn session(&self) -> SessionGen {
        self.session
    }

    /// Trims reconstructible layout caches under host memory pressure while preserving the
    /// retained tree, active inputs, drafts and handles.
    pub fn trim_memory(&mut self, level: MemoryPressure) {
        if let Some(layout) = &mut self.layout {
            layout.trim_memory(level);
        }
    }

    /// Applies any updated user grants for this surface, retiring revoked tasks, streams,
    /// controller handles and controls immediately before any completions or turns run.
    pub fn apply_grants(&mut self, ports: &Ports) {
        let Some(user_grants) = self.mail.take_grants_if_dirty() else {
            return;
        };
        let new_effective =
            ports
                .grant_policy
                .effective(&self.pack_id, &self.manifest_grants, &user_grants);
        self.user_grants = user_grants;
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
            self.retire_resources(closed, true);
            ports
                .observers
                .emit_lifecycle(LifecycleEvent::GrantRevoked {
                    context: self.context,
                    epoch,
                });
        }
    }

    /// Releases `closed` outside of a script turn, with every node that can't be without it.
    /// With `ungranted`, controls whose component lost a grant go too.
    fn retire_resources(&mut self, closed: Vec<ClosedHandle>, ungranted: bool) {
        let components = self.tree.components().clone();
        let mut txn = self.tree.begin();
        release_closed_handles(&mut self.modules, &mut self.handles, &mut txn, closed);
        if ungranted {
            for node in std::mem::take(&mut self.gated) {
                let Some(kind) = txn.component_of(node) else {
                    continue;
                };
                let spec = components.get(kind);
                if spec.is_some_and(|spec| has_grants(&self.modules, spec)) {
                    self.gated.insert(node);
                } else {
                    // It exists, and that is all this needs.
                    let _ = txn.remove(node);
                }
            }
            revoke_missing_nodes(&mut self.modules, &mut self.handles, &txn);
        }
        let changes = txn.commit();
        self.committed(changes);
    }

    /// Passes on what a transaction changed.
    fn committed(&mut self, changes: Changes) {
        if changes.ops.iter().any(|op| matches!(op, Op::Remove { .. })) {
            let tree = &self.tree;
            self.mail
                .prune_island_reports(|id| tree.binding(id).is_some());
        }
        if !changes.ops.is_empty() || !changes.dirty.geometry.is_empty() {
            self.island_relayouts = 0;
            self.island_oscillating = false;
        }
        if self.layout.is_some() {
            if self.changes.ops.is_empty() {
                self.changes.ops = changes.ops;
            } else {
                self.changes.ops.extend(changes.ops);
            }
            (self.changes.dirty.geometry).extend(changes.dirty.geometry);
        }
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
            handles: self.handles.stats(),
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

    /// Nothing that the old session opened stays usable, and the scripts go on.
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
        let closed = self.handles.retire_all();
        self.retire_resources(closed, false);
    }

    pub fn deliver_completion(
        &mut self,
        completion: TaskCompletion,
        ports: &Ports,
    ) -> Result<(), End> {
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
        outcome?;
        Ok(())
    }

    /// Order: control, async deadlines & streams, inputs, staged design, layout & islands, delivery.
    pub fn turn(&mut self, ports: &Ports) -> Result<Wants, End> {
        let began = ports.clock.monotonic_ms();
        let control = self.mail.take_control();
        self.control(control, began, ports)?;
        self.async_work(began, ports)?;
        let more = self.inputs(ports.clock.monotonic_ms(), ports)?;
        if let Some(selection) = self.mail.take_staged_design() {
            self.apply_design_selection(selection);
        }
        let replacing = self.mail.replacing_link();
        if !replacing {
            self.arrange(ports);
            self.apply_island_reports(ports);
            self.deliver(ports)?;
        }
        let deadline = [
            self.repairs.deadline(),
            self.tasks.next_deadline_for(self.link.is_some()),
        ]
        .into_iter()
        .flatten()
        .min();
        Ok(Wants {
            more: replacing
                || more
                || self.again
                || !self.pending_stream_events.is_empty()
                || self.streams.has_pending()
                || self.mail.has_pending_grants(),
            deadline,
        })
    }

    fn async_work(&mut self, now: u64, ports: &Ports) -> Result<(), End> {
        let attached = self.link.is_some();
        for key in self.tasks.fire_due_timers(now, attached) {
            if !self.owners.is_alive(key.owner) {
                continue;
            }
            let input = ScriptInput::TaskResolved {
                task: key.task,
                owner: key.owner,
                result: Ok(Value::Number(ports.clock.wall_ms() as f64)),
            };
            self.enter(ports, |vm, host| vm.dispatch(&input, host))?;
        }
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
        let began = ports.clock.monotonic_ms();
        for _ in 0..EVENTS_PER_TURN {
            if self.mail.is_disposed() {
                return Err(End::Disposed);
            }
            let now = ports.clock.monotonic_ms();
            if now.saturating_sub(began) >= YIELD_MS {
                break;
            }
            let owners = &self.owners;
            let next = self.pending_stream_events.pop_front().or_else(|| {
                self.streams.next_ready(
                    self.session,
                    self.modules.active_grants(),
                    |owner| owners.is_alive(owner),
                    &ports.streams,
                    &ports.observers,
                    now,
                )
            });
            let Some(ready) = next else {
                break;
            };
            if !self.owners.is_alive(ready.owner) {
                continue;
            }
            // The rest of `ready` keeps its bytes charged until the script is done.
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
        if let Some(link) = self.link.take() {
            // Detach revokes attachment leases without releasing underlying controllers.
            let revoked = self.handles.revoke_attachment_leases(link.attachment);
            for (provider, href, lease_id) in revoked {
                self.modules.revoke_lease(&provider, href, lease_id);
            }
        }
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
        let next_host_env = Arc::new(update.env);
        let next_effective = effective_env(&next_host_env, self.display_scale);
        let key = metrics_key_for(&next_effective, selection_id);
        link.env_keys.insert(update.env_rev, key);
        while link.env_keys.len() > MAX_ENV_KEYS {
            link.env_keys.pop_first();
        }
        let host_changed = *self.host_env != *next_host_env;
        if host_changed || *self.env != *next_effective {
            let layout_env_changed = self.env.viewport_px != next_effective.viewport_px
                || self.env.insets_px != next_effective.insets_px
                || self.env.density != next_effective.density
                || self.env.font_scale != next_effective.font_scale
                || self.env.locale != next_effective.locale
                || self.env.rtl != next_effective.rtl
                || self.env.font_rev != next_effective.font_rev
                || self.env.metrics != next_effective.metrics;
            if layout_env_changed {
                self.island_relayouts = 0;
                self.island_oscillating = false;
            }
            // Deliver the new environment revision even for a paint-only change.
            // Script-driven tree changes independently trigger arrange().
            self.layout_due |= layout_env_changed;
            self.host_env = next_host_env;
            self.env = next_effective;
            self.modules.on_app_state_change(self.env.app_state);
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
            self.last_input.record_queued(ports.debug, &value);
            self.enter(ports, |vm, host| match value {
                QueuedInput::Owned(v) => vm.dispatch(&ScriptInput::Data(v), host),
                QueuedInput::Wire(w) => vm.dispatch_wire(&w, host),
            })?;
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
        if spec.name.as_ref() == "@perigee/web"
            && matches!(event.name.0, 4 | 5)
            && !self.modules.has_grant("web.script")
        {
            return Err("grant denied");
        }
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
        let mut next_scale = self.enter_once(ports, run)?;
        // Propagate reactive display_scale changes into `ui.env` immediately (bounded to prevent
        // feedback loops if a script computes scale from scaled `width` instead of `smallest_width`).
        for _ in 0..2 {
            let Some(requested) = next_scale.take() else {
                break;
            };
            if (requested - self.display_scale).abs() <= 1e-5 {
                break;
            }
            self.display_scale = requested;
            self.env = effective_env(&self.host_env, self.display_scale);
            let selection_id = self.selection_id();
            if let Some(link) = &mut self.link
                && link.ready
            {
                link.env_keys
                    .insert(self.env_rev, metrics_key_for(&self.env, selection_id));
            }
            self.island_relayouts = 0;
            self.island_oscillating = false;
            self.layout_due = true;
            self.snapshot_due = true;
            let input = ScriptInput::Env(self.env.clone());
            next_scale = self.enter_once(ports, |vm, host| vm.dispatch(&input, host))?;
        }
        Ok(())
    }

    fn enter_once(
        &mut self,
        ports: &Ports,
        run: impl FnOnce(&mut dyn ScriptVm, &mut dyn Host) -> Result<(), VmFault>,
    ) -> Result<Option<f32>, VmFault> {
        let span = (
            trace::enter(Stage::Vm, self.mail.id, self.sent.0),
            ports.observers.time(Stage::Vm),
        );
        (self.settings).follow(&ports.limits, &ports.observers, &mut *self.vm);
        let mut notes = Notes::default();
        let mut next_display_scale: Option<f32> = None;
        let components = ports.registry.components();
        let platform = ports.registry.platform();
        let system_density = self.host_env.density;
        let display_scale = self.display_scale;
        let attachment = self.link.as_ref().map(|link| link.attachment);
        let mut txn = self.tree.begin();
        let mut turn = Turn {
            txn: &mut txn,
            components,
            platform,
            system_density,
            display_scale,
            next_display_scale: &mut next_display_scale,
            attachment,
            notes: &mut notes,
            owners: &mut self.owners,
            modules: &mut self.modules,
            handles: &mut self.handles,
            gated: &mut self.gated,
            tasks: &mut self.tasks,
            streams: &mut self.streams,
            workers: &ports.workers,
            stream_hub: &ports.streams,
            observers: &ports.observers,
            clock: &*ports.clock,
        };
        let result = run(&mut *self.vm, &mut turn);
        if let Some(samples) = self.vm.take_samples() {
            ports.observers.emit_samples(self.modules.origin(), samples);
        }
        ports.observers.wake();
        if result.is_ok() {
            let changes = txn.commit();
            self.committed(changes);
            self.again |= notes.again;
        } else {
            txn.abort();
        }
        if self.gated.len() > self.tree.len() {
            let tree = &self.tree;
            self.gated.retain(|node| tree.component_of(*node).is_some());
        }
        drop(span);
        for event in notes.events {
            self.tell(ports, event);
        }
        if notes.dropped > 0 {
            self.tell(ports, MountEvent::ReportsDropped(notes.dropped));
        }
        result.map(|()| next_display_scale)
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
        let span = (
            trace::enter(Stage::Layout, self.mail.id, self.sent.0),
            ports.observers.time(Stage::Layout),
        );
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
                    if self.pending.is_empty() {
                        self.pending = changes.ops;
                    } else {
                        self.pending.extend(changes.ops);
                    }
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
        let span = (
            trace::enter(Stage::Encode, self.mail.id, rev.0),
            ports.observers.time(Stage::Encode),
        );
        let mut issued_for_snapshot: Vec<(String, HandleRef, LeaseId)> = Vec::new();
        let mut incomplete: Vec<NodeId> = Vec::new();
        let mut pending_backup: Option<Vec<Op>> = None;
        let bytes = if self.snapshot_due {
            let attachment = link.attachment;
            let is_repair = link.snapshot.is_some();
            if is_repair {
                let stale = self.handles.revoke_attachment_leases(attachment);
                for (provider, href, lease_id) in stale {
                    self.modules.revoke_lease(&provider, href, lease_id);
                }
            }
            if !self.handles.has_any() && (self.display_scale - 1.0).abs() <= 1e-5 {
                let mut encoder =
                    SnapshotEncoder::begin(target, rev, self.env_rev, self.tree.len());
                let layout = self.layout.as_ref();
                self.tree
                    .visit_stored_snapshot(|id, kind, parent, props, binding_gen, events| {
                        let (rect, content, measure_rev) = layout
                            .map(|l| l.placed(id))
                            .unwrap_or((PxRect::default(), None, None));
                        encoder.push_node(
                            id,
                            kind,
                            parent,
                            props,
                            binding_gen,
                            events,
                            rect,
                            content,
                            measure_rev,
                        );
                    });
                encoder.finish()
            } else {
                let now = ports.clock.monotonic_ms();
                let handles = &mut self.handles;
                let modules = &mut self.modules;
                let observers = &ports.observers;
                let mut lease_for = |node, prop| {
                    let href = handles.bound_handle(node, prop)?;
                    let (provider, live_handle) =
                        handles.live_handle_for_lease(href, modules.active_grants())?;
                    if let Some(existing_lease) =
                        handles.active_lease_for(node, prop, attachment, live_handle)
                    {
                        return Some(HandleLease {
                            lease_id: existing_lease,
                            attachment,
                            kind_hash: live_handle.kind_hash,
                            generation: live_handle.generation,
                        });
                    }
                    let lease_id = handles.next_lease_id().ok()?;
                    match modules.authorize_lease(
                        &provider,
                        live_handle,
                        attachment,
                        node,
                        lease_id,
                    ) {
                        Ok(()) => {
                            handles.record_lease(live_handle, lease_id, attachment, node, prop);
                            issued_for_snapshot.push((provider, live_handle, lease_id));
                            Some(HandleLease {
                                lease_id,
                                attachment,
                                kind_hash: live_handle.kind_hash,
                                generation: live_handle.generation,
                            })
                        }
                        Err(host_err) => {
                            let (fault, _) =
                                Fault::new(host_err.code, Phase::Renderer, &host_err.message);
                            observers.emit_fault(fault, now);
                            None
                        }
                    }
                };
                let tree = &self.tree;
                let mut nodes = tree.snapshot_with_leases(|node, prop, _old| {
                    let lease = lease_for(node, prop);
                    if lease.is_none() && is_required(tree, node, prop) {
                        incomplete.push(node);
                    }
                    lease
                });
                if !incomplete.is_empty() {
                    // A renderer can't draw these, so the next snapshot is one without them. The
                    // leases that were issued here are still good for it.
                    drop(span);
                    let mut txn = self.tree.begin();
                    for node in incomplete {
                        // An earlier one may have taken it along.
                        let _ = txn.remove(node);
                    }
                    revoke_missing_nodes(&mut self.modules, &mut self.handles, &txn);
                    let changes = txn.commit();
                    self.committed(changes);
                    self.arrange(ports);
                    return self.deliver(ports);
                }
                if let Some(layout) = &self.layout {
                    layout.fill(&mut nodes);
                }
                if (self.display_scale - 1.0).abs() > 1e-5 {
                    let scale_val = PropValue::Number(f64::from(self.display_scale));
                    for node in &mut nodes {
                        if node.parent.is_none() {
                            node.props
                                .insert(shared::id::DISPLAY_SCALE, scale_val.clone());
                        }
                    }
                }
                ToRenderer::Snapshot(Snapshot {
                    target,
                    rev,
                    env_rev: self.env_rev,
                    nodes,
                })
                .encode()
            }
        } else {
            let mut ops = std::mem::take(&mut self.pending);
            if (self.display_scale - 1.0).abs() > 1e-5 {
                let scale_val = PropValue::Number(f64::from(self.display_scale));
                let mut root_inserts = Vec::new();
                for op in &ops {
                    if let Op::Insert {
                        parent: NodeId(0),
                        id,
                        ..
                    } = op
                    {
                        root_inserts.push(*id);
                    }
                }
                for id in root_inserts {
                    ops.push(Op::Set {
                        id,
                        props: BTreeMap::from([(shared::id::DISPLAY_SCALE, scale_val.clone())]),
                    });
                }
            }
            let message = ToRenderer::Batch(Batch {
                target,
                base_rev: self.sent,
                rev,
                env_rev: self.env_rev,
                ops,
            });
            let bytes = message.encode();
            if let ToRenderer::Batch(batch) = message {
                pending_backup = Some(batch.ops);
            }
            bytes
        };
        drop(span);
        let Ok(room) = ports.wire.reserve(bytes.len()) else {
            for (provider, href, lease_id) in issued_for_snapshot {
                self.handles.remove_specific_lease(href, lease_id);
                self.modules.revoke_lease(&provider, href, lease_id);
            }
            if bytes.len() > ports.wire.limit() && self.snapshot_due {
                let why = "the whole screen is larger than the renderer's buffers";
                return Err(VmFault::new(FaultCode::Limit, Phase::Renderer, why).into());
            }
            if let Some(ops) = pending_backup {
                if bytes.len() > ports.wire.limit() {
                    // Too large on its own. A snapshot may still fit.
                    self.snapshot_due = true;
                    return self.deliver(ports);
                }
                self.pending = ops;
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
        let _span = (
            trace::enter(Stage::Deliver, self.mail.id, rev.0),
            ports.observers.time(Stage::Deliver),
        );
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
            || self.mail.has_pending_grants()
    }

    fn retire_all_handles(&mut self) {
        for item in self.handles.retire_all() {
            release_handle(&mut self.modules, &item);
        }
    }

    /// Runs the scripts' cleanups. Dropping the rest releases it.
    pub fn dispose(mut self, ports: &Ports) {
        self.tasks.clear();
        self.streams.clear();
        let mut notes = Notes::default();
        let components = ports.registry.components();
        let attachment = self.link.as_ref().map(|link| link.attachment);
        let mut next_display_scale: Option<f32> = None;
        let platform = ports.registry.platform();
        let system_density = self.host_env.density;
        let display_scale = self.display_scale;
        let mut txn = self.tree.begin();
        {
            let mut turn = Turn {
                txn: &mut txn,
                components,
                platform,
                system_density,
                display_scale,
                next_display_scale: &mut next_display_scale,
                attachment,
                notes: &mut notes,
                owners: &mut self.owners,
                modules: &mut self.modules,
                handles: &mut self.handles,
                gated: &mut self.gated,
                tasks: &mut self.tasks,
                streams: &mut self.streams,
                workers: &ports.workers,
                stream_hub: &ports.streams,
                observers: &ports.observers,
                clock: &*ports.clock,
            };
            self.vm.dispose(&mut turn);
        }
        drop(txn);
        self.tasks.clear();
        self.streams.clear();
        self.retire_all_handles();
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        self.tasks.clear();
        self.streams.clear();
        self.retire_all_handles();
    }
}

fn release_handle(modules: &mut ModuleHost, closed: &ClosedHandle) {
    for (lease_id, _) in &closed.leases {
        modules.revoke_lease(&closed.provider, closed.handle, *lease_id);
    }
    modules.release_handle(&closed.provider, closed.handle);
}

/// Also takes the handles away from the nodes that use them. A node that needs its handle goes,
/// since a renderer can't show it without one.
fn release_closed_handles(
    modules: &mut ModuleHost,
    handles: &mut HandleTable,
    txn: &mut Txn<'_>,
    closed: Vec<ClosedHandle>,
) {
    let mut removed = false;
    for item in closed {
        for &(node, prop) in &item.bound_nodes {
            if txn.reset(node, prop).is_err() {
                // Either it is gone already, or the prop is required.
                removed |= txn.remove(node).is_ok();
            }
        }
        release_handle(modules, &item);
    }
    if removed {
        revoke_missing_nodes(modules, handles, txn);
    }
}

/// Ends the leases of every node that is gone.
fn revoke_missing_nodes(modules: &mut ModuleHost, handles: &mut HandleTable, txn: &Txn<'_>) {
    let revoked = handles.remove_missing_nodes(|node| txn.owner_of(node).is_some());
    for (provider, href, lease_id) in revoked {
        modules.revoke_lease(&provider, href, lease_id);
    }
}

fn has_grants(modules: &ModuleHost, spec: &ComponentSpec) -> bool {
    spec.grants.iter().all(|grant| modules.has_grant(grant))
}

fn check_web_script_prop(
    components: &ComponentTable,
    modules: &ModuleHost,
    kind: ComponentId,
    prop: PropId,
    active: bool,
) -> Result<(), HostError> {
    if !active {
        return Ok(());
    }
    if let Some(spec) = components.get(kind)
        && spec.name.as_ref() == "@perigee/web"
        && matches!(prop.0, 8..=11)
        && !modules.has_grant("web.script")
    {
        return Err(HostError::new(
            FaultCode::Denied,
            "web scripting requires the web.script grant",
        ));
    }
    Ok(())
}

fn is_required(tree: &Tree, node: NodeId, prop: PropId) -> bool {
    tree.component_of(node)
        .and_then(|kind| tree.components().get(kind)?.prop(prop))
        .is_some_and(|prop| prop.required)
}

fn has_room(pool: &Pool, needs: usize) -> bool {
    pool.limit() - pool.used().min(pool.limit()) >= needs
}

fn effective_env(host_env: &Arc<Env>, display_scale: f32) -> Arc<Env> {
    if (display_scale - 1.0).abs() <= 1e-5 {
        return host_env.clone();
    }
    let mut scaled = (**host_env).clone();
    scaled.density = (host_env.density * display_scale).max(0.1);
    Arc::new(scaled)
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
    components: &'a ComponentTable,
    platform: Platform,
    system_density: f32,
    display_scale: f32,
    next_display_scale: &'a mut Option<f32>,
    attachment: Option<AttachmentId>,
    notes: &'a mut Notes,
    owners: &'a mut OwnerTree,
    modules: &'a mut ModuleHost,
    handles: &'a mut HandleTable,
    gated: &'a mut BTreeSet<NodeId>,
    tasks: &'a mut TaskTable,
    streams: &'a mut StreamTable,
    workers: &'a WorkerPool,
    stream_hub: &'a StreamHub,
    observers: &'a Arc<Observers>,
    clock: &'a dyn Clock,
}

fn refused<T>(result: Result<T, UiFault>) -> Result<T, HostError> {
    result.map_err(|fault| HostError::new(fault.code, fault.message))
}

impl Turn<'_, '_> {
    fn run_module(
        &mut self,
        owner: OwnerId,
        module: &str,
        op: OpId,
        args: Value,
        timeout_ms: Option<u64>,
        span: &mut Option<CallSpan>,
    ) -> Result<ModuleCallOutcome, HostError> {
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
        release_closed_handles(self.modules, self.handles, self.txn, closed);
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
        revoke_missing_nodes(self.modules, self.handles, self.txn);
        let closed = self.handles.retire_owners(&released);
        release_closed_handles(self.modules, self.handles, self.txn, closed);
        Ok(())
    }

    fn create(&mut self, owner: OwnerId, kind: ComponentId) -> Result<NodeId, HostError> {
        let spec = self.components.get(kind);
        if spec.is_some_and(|spec| !has_grants(self.modules, spec)) {
            return Err(HostError::new(FaultCode::Denied, "component grant denied"));
        }
        let id = refused(self.txn.create(owner, kind))?;
        if spec.is_some_and(|spec| !spec.grants.is_empty()) {
            self.gated.insert(id);
        }
        Ok(id)
    }

    fn set(&mut self, id: NodeId, prop: PropId, value: &Value) -> Result<(), HostError> {
        let Some(kind) = self.txn.component_of(id) else {
            return refused(self.txn.set(id, prop, value));
        };
        let active = match value {
            Value::Str(s) => !s.is_empty(),
            Value::Number(n) => *n > 0.0,
            _ => false,
        };
        check_web_script_prop(self.components, self.modules, kind, prop, active)?;
        let prop_kind = self
            .components
            .get(kind)
            .and_then(|spec| spec.prop(prop))
            .map(|spec| &spec.kind);
        match prop_kind {
            Some(Kind::Handle { provider, resource }) => {
                let Value::Handle(href) = value else {
                    return Err(HostError::new(
                        FaultCode::InvalidProp,
                        "expected a controller handle for handle prop",
                    ));
                };
                let handle_owner = self.handles.lookup_for_binding(
                    *href,
                    provider,
                    resource,
                    self.modules.active_grants(),
                )?;
                let node_owner = self
                    .txn
                    .owner_of(id)
                    .ok_or_else(|| HostError::new(FaultCode::StaleHandle, "the node is gone"))?;
                if !self.txn.is_owner_ancestor(handle_owner, node_owner) {
                    return Err(HostError::new(
                        FaultCode::InvalidArgument,
                        "handle owner does not outlive target node",
                    ));
                }
                if let Some(attachment) = self.attachment {
                    if let Some(existing_lease) =
                        self.handles.active_lease_for(id, prop, attachment, *href)
                    {
                        let lease = HandleLease {
                            lease_id: existing_lease,
                            attachment,
                            kind_hash: href.kind_hash,
                            generation: href.generation,
                        };
                        return refused(self.txn.set_validated(id, prop, PropValue::Handle(lease)));
                    }
                    let lease_id = self.handles.next_lease_id()?;
                    self.modules
                        .authorize_lease(provider, *href, attachment, id, lease_id)?;
                    let old_leases = self.handles.remove_node_prop_leases(id, prop);
                    for (old_provider, old_href, old_lease) in old_leases {
                        self.modules
                            .revoke_lease(&old_provider, old_href, old_lease);
                    }
                    self.handles.bind_node(*href, id, prop);
                    self.handles
                        .record_lease(*href, lease_id, attachment, id, prop);
                    let lease = HandleLease {
                        lease_id,
                        attachment,
                        kind_hash: href.kind_hash,
                        generation: href.generation,
                    };
                    if let Err(err) = self.txn.set_validated(id, prop, PropValue::Handle(lease)) {
                        let undone = self.handles.remove_node_prop_leases(id, prop);
                        for (p, h, l) in undone {
                            self.modules.revoke_lease(&p, h, l);
                        }
                        return refused(Err(err));
                    }
                    Ok(())
                } else {
                    let old_leases = self.handles.remove_node_prop_leases(id, prop);
                    for (old_provider, old_href, old_lease) in old_leases {
                        self.modules
                            .revoke_lease(&old_provider, old_href, old_lease);
                    }
                    self.handles.bind_node(*href, id, prop);
                    let placeholder = HandleLease {
                        lease_id: LeaseId(0),
                        attachment: AttachmentId(0),
                        kind_hash: href.kind_hash,
                        generation: href.generation,
                    };
                    if let Err(err) =
                        self.txn
                            .set_validated(id, prop, PropValue::Handle(placeholder))
                    {
                        let _ = self.handles.remove_node_prop_leases(id, prop);
                        return refused(Err(err));
                    }
                    Ok(())
                }
            }
            _ => {
                if value.contains_handle() {
                    return Err(HostError::new(
                        FaultCode::InvalidProp,
                        "handles cannot be assigned to non-handle props",
                    ));
                }
                refused(self.txn.set(id, prop, value))
            }
        }
    }

    fn component_of(&self, id: NodeId) -> Option<ComponentId> {
        self.txn.component_of(id)
    }

    fn set_prop(&mut self, id: NodeId, prop: PropId, value: PropValue) -> Result<(), HostError> {
        debug_assert!(!matches!(value, PropValue::Handle(_)));
        if let Some(kind) = self.txn.component_of(id) {
            let active = match &value {
                PropValue::Str(s) => !s.is_empty(),
                PropValue::Int(n) => *n > 0,
                PropValue::Number(n) => *n > 0.0,
                _ => false,
            };
            check_web_script_prop(self.components, self.modules, kind, prop, active)?;
        }
        refused(self.txn.set_validated(id, prop, value))
    }

    fn reset(&mut self, id: NodeId, prop: PropId) -> Result<(), HostError> {
        refused(self.txn.reset(id, prop))?;
        let revoked = self.handles.remove_node_prop_leases(id, prop);
        for (provider, href, lease_id) in revoked {
            self.modules.revoke_lease(&provider, href, lease_id);
        }
        Ok(())
    }

    fn bind(&mut self, id: NodeId, events: EventSet) -> Result<(), HostError> {
        if let Some(kind) = self.txn.component_of(id)
            && let Some(spec) = self.components.get(kind)
            && spec.name.as_ref() == "@perigee/web"
            && (events.contains(EventId(4)) || events.contains(EventId(5)))
            && !self.modules.has_grant("web.script")
        {
            return Err(HostError::new(
                FaultCode::Denied,
                "web scripting requires the web.script grant",
            ));
        }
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
        refused(self.txn.remove(id))?;
        revoke_missing_nodes(self.modules, self.handles, self.txn);
        Ok(())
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

    fn platform(&self) -> Platform {
        self.platform
    }

    fn system_density(&self) -> Option<f32> {
        Some(self.system_density)
    }

    fn display_scale(&self) -> f32 {
        self.next_display_scale.unwrap_or(self.display_scale)
    }

    fn set_display_scale(&mut self, scale: f32) -> Result<(), HostError> {
        if !scale.is_finite() || scale <= 0.0 {
            return Err(HostError::new(
                FaultCode::InvalidArgument,
                "display_scale must be a positive finite number",
            ));
        }
        *self.next_display_scale = Some(scale.clamp(0.5, 3.0));
        Ok(())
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
