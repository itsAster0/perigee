#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use perigee_sdk::{
    Call, ContextScope, Module, ModuleFactory, Plugin, PluginError, Registrar, Reply, SDK_VERSION,
    StreamControl,
};
use perigee_types::{
    AttachmentId, ContextGen, GrantEpoch, HandleRef, LeaseId, ModuleFault, ModuleSpec, NodeId,
    OpId, SessionGen, Value, VersionRange,
};

use crate::components;
use crate::modules::{PlayerAdapter, PlayerModule, Sender, Stream, Update, player};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Read-only snapshot of one player controller's observable state for tests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlayerHandleSnapshot {
    pub context: ContextGen,
    pub handle: HandleRef,
    pub playing: bool,
    pub position_ms: i64,
    pub command_count: i64,
    pub active_leases: BTreeSet<(AttachmentId, LeaseId)>,
    pub released: bool,
    pub released_count: usize,
    pub lease_authorizations: usize,
    pub lease_revocations: usize,
    pub live_streams: usize,
    pub stream_cancels: usize,
}

struct ControllerEntry {
    playing: bool,
    position_ms: i64,
    command_count: i64,
    active_leases: BTreeSet<(AttachmentId, LeaseId)>,
    released: bool,
    released_count: usize,
    lease_authorizations: usize,
    lease_revocations: usize,
    status_version: u64,
    streams: Vec<Sender<player::StatusResult>>,
    stream_cancels: Arc<AtomicUsize>,
}

impl ControllerEntry {
    fn new() -> Self {
        Self {
            playing: false,
            position_ms: 0,
            command_count: 0,
            active_leases: BTreeSet::new(),
            released: false,
            released_count: 0,
            lease_authorizations: 0,
            lease_revocations: 0,
            status_version: 1,
            streams: Vec::new(),
            stream_cancels: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn status(&self) -> player::StatusResult {
        player::StatusResult {
            playing: self.playing,
            position_ms: self.position_ms,
            attached: !self.active_leases.is_empty(),
        }
    }

    fn broadcast_status(&mut self) {
        self.status_version = self.status_version.saturating_add(1);
        let version = self.status_version;
        let status = self.status();
        self.streams.retain(|sender| {
            if sender.is_closed() {
                return false;
            }
            sender
                .try_send(Update::Snapshot {
                    version,
                    value: status.clone(),
                })
                .is_ok()
        });
    }

    fn snapshot(&self, context: ContextGen, handle: HandleRef) -> PlayerHandleSnapshot {
        PlayerHandleSnapshot {
            context,
            handle,
            playing: self.playing,
            position_ms: self.position_ms,
            command_count: self.command_count,
            active_leases: self.active_leases.clone(),
            released: self.released,
            released_count: self.released_count,
            lease_authorizations: self.lease_authorizations,
            lease_revocations: self.lease_revocations,
            live_streams: self.streams.iter().filter(|s| !s.is_closed()).count(),
            stream_cancels: self.stream_cancels.load(Ordering::Acquire),
        }
    }
}

struct TrackingStreamControl {
    cancels: Arc<AtomicUsize>,
}

impl StreamControl for TrackingStreamControl {
    fn cancel(&mut self) {
        self.cancels.fetch_add(1, Ordering::AcqRel);
    }
}

#[derive(Default)]
struct InnerState {
    handles: BTreeMap<(ContextGen, HandleRef), ControllerEntry>,
    order: Vec<(ContextGen, HandleRef)>,
    grant_changes: Vec<(ContextGen, GrantEpoch, BTreeSet<String>)>,
    session_changes: Vec<(ContextGen, SessionGen)>,
}

/// Shared observable controller store injected into [`PlayerPlugin`].
#[derive(Clone, Default)]
pub struct PlayerControllerState {
    inner: Arc<Mutex<InnerState>>,
}

impl PlayerControllerState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn snapshots(&self) -> Vec<PlayerHandleSnapshot> {
        let state = lock(&self.inner);
        state
            .order
            .iter()
            .filter_map(|&(ctx, handle)| {
                state
                    .handles
                    .get(&(ctx, handle))
                    .map(|entry| entry.snapshot(ctx, handle))
            })
            .collect()
    }

    pub fn snapshot(&self, context: ContextGen, handle: HandleRef) -> Option<PlayerHandleSnapshot> {
        let state = lock(&self.inner);
        state
            .handles
            .get(&(context, handle))
            .map(|entry| entry.snapshot(context, handle))
    }

    pub fn latest(&self) -> Option<PlayerHandleSnapshot> {
        let state = lock(&self.inner);
        let &(ctx, handle) = state.order.last()?;
        state
            .handles
            .get(&(ctx, handle))
            .map(|entry| entry.snapshot(ctx, handle))
    }

    pub fn for_context(&self, context: ContextGen) -> Vec<PlayerHandleSnapshot> {
        let state = lock(&self.inner);
        state
            .order
            .iter()
            .filter(|&&(ctx, _)| ctx == context)
            .filter_map(|&(ctx, handle)| {
                state
                    .handles
                    .get(&(ctx, handle))
                    .map(|entry| entry.snapshot(ctx, handle))
            })
            .collect()
    }

    pub fn total_handles(&self) -> usize {
        lock(&self.inner).handles.len()
    }

    pub fn grant_changes(&self) -> Vec<(ContextGen, GrantEpoch, BTreeSet<String>)> {
        lock(&self.inner).grant_changes.clone()
    }

    pub fn session_changes(&self) -> Vec<(ContextGen, SessionGen)> {
        lock(&self.inner).session_changes.clone()
    }
}

/// External plugin registering `@example/player` module and `@example/player-view` component.
pub struct PlayerPlugin {
    state: PlayerControllerState,
    spec: ModuleSpec,
}

impl Default for PlayerPlugin {
    fn default() -> Self {
        Self::new(PlayerControllerState::new())
    }
}

impl PlayerPlugin {
    pub fn new(state: PlayerControllerState) -> Self {
        Self {
            state,
            spec: player::spec(),
        }
    }

    pub fn state(&self) -> &PlayerControllerState {
        &self.state
    }
}

impl Plugin for PlayerPlugin {
    fn id(&self) -> &str {
        player::NAME
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar<'_>) -> Result<(), PluginError> {
        registrar.component(components::player_view::spec());
        registrar.module(Arc::new(PlayerFactory {
            state: self.state.clone(),
            spec: self.spec.clone(),
        }));
        registrar.script(player::SCRIPT);
        Ok(())
    }
}

struct PlayerFactory {
    state: PlayerControllerState,
    spec: ModuleSpec,
}

impl ModuleFactory for PlayerFactory {
    fn spec(&self) -> &ModuleSpec {
        &self.spec
    }

    fn open(&self, scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(PlayerModuleInstance(PlayerAdapter(
            PlayerInstance {
                state: self.state.clone(),
                context: scope.context,
            },
        ))))
    }
}

struct PlayerInstance {
    state: PlayerControllerState,
    context: ContextGen,
}

impl PlayerModule for PlayerInstance {
    fn open(
        &mut self,
        cx: &mut Call<'_>,
        _args: player::OpenArgs,
    ) -> Result<player::OpenResult, ModuleFault> {
        let handle = cx.register_handle("session", &["player.control"])?;
        let mut state = lock(&self.state.inner);
        state
            .handles
            .insert((self.context, handle), ControllerEntry::new());
        state.order.push((self.context, handle));
        Ok(handle)
    }

    fn play(
        &mut self,
        cx: &mut Call<'_>,
        args: player::PlayArgs,
    ) -> Result<player::PlayResult, ModuleFault> {
        cx.verify_handle(args.session, "session")?;
        let mut state = lock(&self.state.inner);
        let entry = state
            .handles
            .get_mut(&(self.context, args.session))
            .ok_or_else(|| ModuleFault::stale_handle("player session not found"))?;
        if entry.released {
            return Err(ModuleFault::stale_handle("player session already closed"));
        }
        if entry.active_leases.is_empty() {
            return Err(ModuleFault::unavailable("player view is detached"));
        }
        entry.playing = true;
        entry.command_count += 1;
        entry.broadcast_status();
        Ok(player::PlayResult {
            playing: entry.playing,
            position_ms: entry.position_ms,
            command_count: entry.command_count,
        })
    }

    fn seek(
        &mut self,
        cx: &mut Call<'_>,
        args: player::SeekArgs,
    ) -> Result<player::SeekResult, ModuleFault> {
        cx.verify_handle(args.session, "session")?;
        if args.position_ms < 0 {
            return Err(ModuleFault::invalid_argument(
                "position_ms must be non-negative",
            ));
        }
        let mut state = lock(&self.state.inner);
        let entry = state
            .handles
            .get_mut(&(self.context, args.session))
            .ok_or_else(|| ModuleFault::stale_handle("player session not found"))?;
        if entry.released {
            return Err(ModuleFault::stale_handle("player session already closed"));
        }
        if entry.active_leases.is_empty() {
            return Err(ModuleFault::unavailable("player view is detached"));
        }
        entry.position_ms = args.position_ms;
        entry.command_count += 1;
        entry.broadcast_status();
        Ok(player::SeekResult {
            playing: entry.playing,
            position_ms: entry.position_ms,
            command_count: entry.command_count,
        })
    }

    fn status(
        &mut self,
        cx: &mut Call<'_>,
        args: player::StatusArgs,
    ) -> Result<Stream<player::StatusResult>, ModuleFault> {
        cx.verify_handle(args.session, "session")?;
        let (initial, cancels) = {
            let state = lock(&self.state.inner);
            let entry = state
                .handles
                .get(&(self.context, args.session))
                .ok_or_else(|| ModuleFault::stale_handle("player session not found"))?;
            if entry.released {
                return Err(ModuleFault::stale_handle("player session already closed"));
            }
            (
                (entry.status_version, entry.status()),
                entry.stream_cancels.clone(),
            )
        };
        let shared = self.state.clone();
        let context = self.context;
        let handle = args.session;
        Stream::state(Some(initial), move |sender, _cancel| {
            let mut state = lock(&shared.inner);
            if let Some(entry) = state.handles.get_mut(&(context, handle)) {
                if entry.released {
                    let _ = sender.try_send(Update::Closed(None));
                } else {
                    entry.streams.push(sender);
                }
            } else {
                let _ = sender.try_send(Update::Closed(None));
            }
            Box::new(TrackingStreamControl { cancels })
        })
    }

    fn close(
        &mut self,
        cx: &mut Call<'_>,
        args: player::CloseArgs,
    ) -> Result<player::CloseResult, ModuleFault> {
        cx.close_handle(args.session)?;
        Ok(true)
    }

    fn on_session_change(&mut self, session: SessionGen) {
        lock(&self.state.inner)
            .session_changes
            .push((self.context, session));
    }
}

struct PlayerModuleInstance(PlayerAdapter<PlayerInstance>);

impl Module for PlayerModuleInstance {
    fn call(&mut self, cx: &mut Call<'_>, op: OpId, args: Value) -> Result<Reply, ModuleFault> {
        self.0.call(cx, op, args)
    }

    fn on_session_change(&mut self, session: SessionGen) {
        self.0.on_session_change(session);
    }

    fn authorize_lease(
        &mut self,
        handle: HandleRef,
        attachment: AttachmentId,
        _node: NodeId,
        lease: LeaseId,
    ) -> Result<(), ModuleFault> {
        let context = self.0.0.context;
        let mut state = lock(&self.0.0.state.inner);
        let entry = state
            .handles
            .get_mut(&(context, handle))
            .ok_or_else(|| ModuleFault::stale_handle("player handle not found"))?;
        if entry.released {
            return Err(ModuleFault::stale_handle("player handle is released"));
        }
        entry.active_leases.insert((attachment, lease));
        entry.lease_authorizations += 1;
        entry.broadcast_status();
        Ok(())
    }

    fn revoke_lease(&mut self, handle: HandleRef, lease: LeaseId) {
        let context = self.0.0.context;
        let mut state = lock(&self.0.0.state.inner);
        if let Some(entry) = state.handles.get_mut(&(context, handle)) {
            entry.active_leases.retain(|&(_, active)| active != lease);
            entry.lease_revocations += 1;
            if !entry.released {
                entry.broadcast_status();
            }
        }
    }

    fn release_handle(&mut self, handle: HandleRef) {
        let context = self.0.0.context;
        let mut state = lock(&self.0.0.state.inner);
        if let Some(entry) = state.handles.get_mut(&(context, handle)) {
            entry.released = true;
            entry.released_count += 1;
            entry.active_leases.clear();
            let streams = std::mem::take(&mut entry.streams);
            for sender in streams {
                let _ = sender.try_send(Update::Closed(None));
            }
        }
    }

    fn on_grants_changed(&mut self, epoch: GrantEpoch, grants: &BTreeSet<String>) {
        let context = self.0.0.context;
        lock(&self.0.0.state.inner)
            .grant_changes
            .push((context, epoch, grants.clone()));
    }
}
