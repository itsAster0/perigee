//! What waits for one mount. Ordered messages queue up to a limit. Everything else keeps only its
//! newest value, so it always has room and overtakes the queue.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use perigee_layout::MAX_ISLAND_PX;
use perigee_sdk::limits::{Pool, Reservation};
use perigee_sdk::{DesignSelection, GrantSet};
use perigee_types::env::{ControlMetrics, Metrics};
use perigee_types::schema::PropSet;
use perigee_types::value::{Color, ColorRole, Scope, Span};
use perigee_types::wire::{
    Ack, Control, ControlKind, EnvUpdate, Event, IslandReport, Target, ToEngine,
};
use perigee_types::{AttachmentId, NodeId, PropId, PropValue, Rev, Value, ValueError, ValueLimits};

use crate::engine::Refused;
use crate::lifecycle::MountId;

#[derive(Debug)]
pub(crate) enum QueuedInput {
    Owned(Value),
    Wire(perigee_types::wire::WireInput),
}

pub(crate) struct Mailbox {
    pub id: MountId,
    /// `None` when there is nothing to render.
    renders: bool,
    messages: usize,
    bytes: Pool,
    engine_bytes: Pool,
    inbox: Mutex<Inbox>,
}

/// One or more reservations that together cover a queued input without ever releasing it early.
pub(crate) struct Held {
    parts: Vec<Reservation>,
    bytes: usize,
}

impl Held {
    fn new(room: Reservation) -> Self {
        let bytes = room.amount();
        Self {
            parts: vec![room],
            bytes,
        }
    }

    fn push(&mut self, room: Reservation) {
        self.bytes = self.bytes.saturating_add(room.amount());
        self.parts.push(room);
    }
}

#[derive(Default)]
struct Inbox {
    closed: bool,
    dispose: bool,
    /// Whose messages count. It changes at once, not when the engine gets to it.
    attachment: Option<AttachmentId>,
    newest: Option<AttachmentId>,
    events: VecDeque<(Event, Reservation)>,
    island_reports: BTreeMap<NodeId, (IslandReport, Reservation)>,
    input: Option<(QueuedInput, Held)>,
    /// Preserved across attachment replacement (`unlink`) so a design switch isn't lost on attach.
    staged_design: Option<Arc<DesignSelection>>,
    // Only this FIFO prefix survives unlink. Its reservations remain charged until dispatch.
    protected_events: usize,
    next_design: Option<Arc<DesignSelection>>,
    awaiting_design_env: bool,
    user_grants: GrantSet,
    grants_dirty: bool,
    control: Pending,
}

/// The newest of each kind since the last turn.
#[derive(Default)]
pub(crate) struct Pending {
    /// The link to the previous renderer is gone.
    pub unlinked: bool,
    pub attach: Option<AttachmentId>,
    pub design: Option<Arc<DesignSelection>>,
    pub env: Option<EnvUpdate>,
    /// Keeps `env` charged until the turn that takes it is done.
    _env_room: Option<Reservation>,
    pub ack: Option<Rev>,
    /// With the newest revision the renderer had when it asked.
    pub resync: Option<Rev>,
    pub healthy: bool,
}

impl Mailbox {
    #[cfg(test)]
    pub fn new(
        id: MountId,
        renders: bool,
        messages: usize,
        bytes: Pool,
        engine_bytes: Pool,
    ) -> Self {
        Self::with_grants(id, renders, messages, bytes, engine_bytes, GrantSet::new())
    }

    pub fn with_grants(
        id: MountId,
        renders: bool,
        messages: usize,
        bytes: Pool,
        engine_bytes: Pool,
        user_grants: GrantSet,
    ) -> Self {
        Self {
            id,
            renders,
            messages,
            bytes,
            engine_bytes,
            inbox: Mutex::new(Inbox {
                user_grants,
                ..Inbox::default()
            }),
        }
    }

    pub fn set_grants(&self, grants: GrantSet) -> Result<(), Refused> {
        let mut inbox = self.open()?;
        inbox.user_grants = grants;
        inbox.grants_dirty = true;
        Ok(())
    }

    pub fn grant(&self, grant: &str) -> Result<(), Refused> {
        let mut inbox = self.open()?;
        inbox
            .user_grants
            .try_insert(grant)
            .map_err(|err| Refused::Invalid(err.why))?;
        inbox.grants_dirty = true;
        Ok(())
    }

    pub fn revoke_grant(&self, grant: &str) -> Result<bool, Refused> {
        let mut inbox = self.open()?;
        let removed = inbox.user_grants.remove(grant);
        if removed {
            inbox.grants_dirty = true;
        }
        Ok(removed)
    }

    /// Reads the current user grants and clears the dirty flag (used at context start / reload).
    pub fn current_grants(&self) -> GrantSet {
        let mut inbox = self.lock();
        inbox.grants_dirty = false;
        inbox.user_grants.clone()
    }

    /// Returns updated user grants if modified since last check.
    pub fn take_grants_if_dirty(&self) -> Option<GrantSet> {
        let mut inbox = self.lock();
        if inbox.grants_dirty {
            inbox.grants_dirty = false;
            Some(inbox.user_grants.clone())
        } else {
            None
        }
    }

    pub fn has_pending_grants(&self) -> bool {
        self.lock().grants_dirty
    }

    fn open(&self) -> Result<MutexGuard<'_, Inbox>, Refused> {
        let inbox = self.lock();
        if inbox.closed || inbox.dispose {
            Err(Refused::NoMount)
        } else {
            Ok(inbox)
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inbox> {
        // Every change below leaves it whole.
        self.inbox.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn is_ui(&self) -> bool {
        self.renders
    }

    pub fn dispose(&self) {
        self.lock().dispose = true;
    }

    pub fn is_disposed(&self) -> bool {
        self.lock().dispose
    }

    /// Nothing gets in any more, and what waited is dropped.
    pub fn close(&self) {
        let attachment = None;
        *self.lock() = Inbox {
            closed: true,
            attachment,
            ..Inbox::default()
        };
    }

    pub fn post(&self, message: ToEngine) -> Result<(), Refused> {
        let mut inbox = self.open()?;
        match message {
            ToEngine::Control(Control {
                target,
                kind: ControlKind::Attach,
                ..
            }) => {
                if !self.renders {
                    return Err(Refused::Invalid("a headless mount has no renderer"));
                }
                // An attachment never comes back.
                if inbox
                    .newest
                    .is_some_and(|newest| target.attachment <= newest)
                {
                    return Err(Refused::Retired);
                }
                inbox.unlink();
                inbox.newest = Some(target.attachment);
                inbox.attachment = Some(target.attachment);
                inbox.control.attach = Some(target.attachment);
                inbox.awaiting_design_env = inbox.next_design.is_some();
            }
            ToEngine::Control(Control { target, kind, seen }) => {
                inbox.current(&target)?;
                let control = &mut inbox.control;
                match kind {
                    ControlKind::Attach => unreachable!("handled above"),
                    ControlKind::Detach => {
                        // Finish what an installed link accepted. One that never published has nothing.
                        if !control.unlinked {
                            inbox.protected_events = inbox.events.len();
                        }
                        inbox.unlink();
                    }
                    ControlKind::Resync => control.resync = control.resync.max(Some(seen)),
                    ControlKind::ConfirmHealthy => control.healthy = true,
                }
            }
            ToEngine::Ack(Ack { target, rev }) => {
                inbox.current(&target)?;
                inbox.control.ack = inbox.control.ack.max(Some(rev));
            }
            ToEngine::Env(update) => {
                inbox.current(&update.target)?;
                let waiting = inbox.control.env.as_ref().map(|env| env.env_rev);
                if waiting.is_none_or(|waiting| update.env_rev > waiting) {
                    // The newest environment always gets in, so this can pass the ceiling. Data
                    // then waits for room. Release the old charge first, as the value goes too.
                    inbox.control._env_room = None;
                    inbox.control._env_room = Some(self.bytes.charge(env_weight(&update)));
                    inbox.control.env = Some(update);
                }
            }
            ToEngine::Event(event) => {
                inbox.current(&event.target)?;
                if event
                    .payload
                    .values()
                    .any(|value| matches!(value, PropValue::Handle(_)))
                {
                    return Err(Refused::Invalid("handles are not allowed in events"));
                }
                if inbox.waiting() >= self.messages {
                    return Err(Refused::Full);
                }
                let size = size_of::<Event>() + props_weight(&event.payload);
                let room = self.bytes.reserve(size).map_err(|_| Refused::Full)?;
                inbox.events.push_back((event, room));
            }
            ToEngine::IslandReport(report) => {
                inbox.current(&report.target)?;
                if !(0..=MAX_ISLAND_PX).contains(&report.width_px)
                    || !(0..=MAX_ISLAND_PX).contains(&report.height_px)
                {
                    return Err(Refused::Invalid("island dimensions out of range"));
                }
                if let Some((existing, _room)) = inbox.island_reports.get_mut(&report.node) {
                    let incoming_order = (report.env_rev, report.measure_rev, report.seq);
                    let existing_order = (existing.env_rev, existing.measure_rev, existing.seq);
                    if incoming_order <= existing_order {
                        return Ok(());
                    }
                    *existing = report;
                    return Ok(());
                }
                if inbox.waiting() >= self.messages {
                    return Err(Refused::Full);
                }
                let room = self
                    .bytes
                    .reserve(size_of::<IslandReport>())
                    .map_err(|_| Refused::Full)?;
                inbox.island_reports.insert(report.node, (report, room));
            }
        }
        Ok(())
    }

    /// Replaces what the scripts haven't seen yet.
    pub fn update_input(&self, value: Value) -> Result<(), Refused> {
        check_plain_input(&value)?;
        let size = weight(&value);
        self.replace_input(QueuedInput::Owned(value), size)
    }
    pub fn update_wire(&self, value: perigee_types::wire::WireInput) -> Result<(), Refused> {
        let size = size_of::<QueuedInput>().saturating_add(value.capacity());
        self.replace_input(QueuedInput::Wire(value), size)
    }
    fn replace_input(&self, value: QueuedInput, size: usize) -> Result<(), Refused> {
        let mut inbox = self.open()?;
        if let Some((slot, held)) = &mut inbox.input {
            if size > held.bytes {
                // Keep the old reservation intact while reserving only the additional bytes, so
                // contention on the shared pool can never drop the previously accepted input.
                let delta = size - held.bytes;
                let extra = self.bytes.reserve(delta).map_err(|_| Refused::Full)?;
                held.push(extra);
                *slot = value;
                if held.parts.len() > 16
                    && has_spare(&self.bytes, held.bytes)
                    && has_spare(&self.engine_bytes, held.bytes)
                    && let Ok(compact) = self.bytes.reserve(held.bytes)
                {
                    *held = Held::new(compact);
                }
            } else {
                *slot = value;
                while held.parts.len() > 1
                    && held.bytes - held.parts.last().expect("non-empty").amount() >= size
                {
                    let extra = held.parts.pop().expect("non-empty");
                    held.bytes -= extra.amount();
                }
                if held.bytes > size
                    && has_spare(&self.bytes, size)
                    && has_spare(&self.engine_bytes, size)
                    && let Ok(compact) = self.bytes.reserve(size)
                {
                    *held = Held::new(compact);
                }
            }
            return Ok(());
        }
        if inbox.waiting() >= self.messages {
            return Err(Refused::Full);
        }
        let room = self.bytes.reserve(size).map_err(|_| Refused::Full)?;
        inbox.input = Some((value, Held::new(room)));
        Ok(())
    }

    /// The renderer failed, so the engine hangs up.
    pub fn retire(&self, attachment: AttachmentId) {
        let mut inbox = self.lock();
        if inbox.attachment == Some(attachment) {
            inbox.protected_events = 0;
            inbox.unlink();
        }
    }

    pub fn take_control(&self) -> Pending {
        let mut inbox = self.lock();
        if inbox.control.unlinked && inbox.protected_events > 0 {
            return Pending::default();
        }
        let mut control = std::mem::take(&mut inbox.control);
        if control.env.is_some() && inbox.awaiting_design_env {
            inbox.awaiting_design_env = false;
            control.design = inbox.next_design.take();
        }
        control
    }

    pub fn take_input(&self) -> Option<(QueuedInput, Held)> {
        self.lock().input.take()
    }

    pub fn next_event(&self) -> Option<(Event, Reservation)> {
        let mut inbox = self.lock();
        if inbox.protected_events > 0 {
            inbox.protected_events -= 1;
        } else if inbox.control.unlinked {
            // New callbacks belong to the link that the next turn will install.
            return None;
        }
        inbox.events.pop_front()
    }

    pub fn take_island_reports(&self) -> Vec<(IslandReport, Reservation)> {
        std::mem::take(&mut self.lock().island_reports)
            .into_values()
            .collect()
    }

    pub fn prune_island_reports(&self, keep: impl Fn(NodeId) -> bool) {
        self.lock().island_reports.retain(|node, _| keep(*node));
    }

    pub fn stage_design(
        &self,
        selection: Arc<DesignSelection>,
        on_attach: bool,
    ) -> Result<(), Refused> {
        let mut inbox = self.open()?;
        if !self.renders {
            return Err(Refused::Invalid("a headless mount has no renderer"));
        }
        // An attachment still awaiting installation has no published frame to edit.
        if !inbox.control.unlinked {
            inbox.protected_events = inbox.events.len();
        }
        inbox.awaiting_design_env = false;
        if on_attach {
            inbox.next_design = Some(selection);
            inbox.staged_design = None;
        } else {
            inbox.staged_design = Some(selection);
            inbox.next_design = None;
        }
        Ok(())
    }

    pub fn take_staged_design(&self) -> Option<Arc<DesignSelection>> {
        let mut inbox = self.lock();
        if inbox.protected_events > 0 || inbox.control.unlinked {
            return None;
        }
        inbox.staged_design.take()
    }

    pub fn replacing_link(&self) -> bool {
        self.lock().control.unlinked
    }

    pub fn has_data(&self) -> bool {
        let inbox = self.lock();
        inbox.dispose || inbox.waiting() > 0 || inbox.staged_design.is_some() || inbox.grants_dirty
    }
}

impl Inbox {
    fn current(&self, target: &Target) -> Result<(), Refused> {
        if self.attachment == Some(target.attachment) {
            Ok(())
        } else {
            Err(Refused::Retired)
        }
    }

    fn waiting(&self) -> usize {
        self.events.len() + usize::from(self.input.is_some()) + self.island_reports.len()
    }

    fn unlink(&mut self) {
        self.attachment = None;
        self.events.truncate(self.protected_events);
        self.island_reports.clear();
        self.control = Pending {
            unlinked: true,
            ..Pending::default()
        };
    }
}

fn has_spare(pool: &Pool, needs: usize) -> bool {
    pool.limit().saturating_sub(pool.used()) >= needs
}

pub(crate) fn check_plain_input(value: &Value) -> Result<(), Refused> {
    match ValueLimits::WIRE.check_plain(value) {
        Ok(()) => Ok(()),
        Err(ValueError::HandleNotAllowed) => {
            Err(Refused::Invalid("handles are not allowed in plain data"))
        }
        Err(ValueError::NotFinite) => Err(Refused::Invalid("value contains non-finite number")),
        Err(ValueError::TooDeep | ValueError::TooManyEntries) => {
            Err(Refused::Invalid("value exceeds nesting or entry limits"))
        }
        Err(ValueError::TooLarge) => Err(Refused::Full),
    }
}

/// Bytes that a value retains in memory, including allocated string and list capacities.
pub(crate) fn weight(value: &Value) -> usize {
    size_of::<Value>().saturating_add(inner_weight(value))
}

fn inner_weight(value: &Value) -> usize {
    match value {
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::Handle(_) => 0,
        Value::Str(text) => text.capacity(),
        Value::Bytes(bytes) => bytes.capacity(),
        Value::List(items) => {
            let slots = items.capacity().saturating_mul(size_of::<Value>());
            items
                .iter()
                .fold(slots, |sum, item| sum.saturating_add(inner_weight(item)))
        }
        Value::Record(fields) => fields.iter().fold(0_usize, |sum, (name, value)| {
            sum.saturating_add(size_of::<String>())
                .saturating_add(name.capacity())
                .saturating_add(weight(value))
        }),
    }
}

fn env_weight(update: &EnvUpdate) -> usize {
    let controls = &update.env.metrics.controls;
    let fixed = size_of::<EnvUpdate>() + size_of::<Metrics>() + update.env.locale.capacity();
    controls.keys().fold(fixed, |sum, name| {
        sum.saturating_add(size_of::<(String, ControlMetrics)>())
            .saturating_add(name.capacity())
    })
}

fn props_weight(props: &PropSet) -> usize {
    let inner = |value: &PropValue| match value {
        PropValue::Str(text) => text.capacity(),
        PropValue::Spans(spans) => {
            let slots = spans.capacity().saturating_mul(size_of::<Span>());
            spans
                .iter()
                .fold(slots, |sum, span| sum.saturating_add(span.text.capacity()))
        }
        PropValue::Scopes(scopes) => {
            let slots = scopes.capacity().saturating_mul(size_of::<Scope>());
            scopes.iter().fold(slots, |sum, scope| {
                let pairs = scope.len();
                sum.saturating_add(pairs.saturating_mul(size_of::<(ColorRole, (Color, Color))>()))
            })
        }
        PropValue::Bool(_)
        | PropValue::Int(_)
        | PropValue::Number(_)
        | PropValue::Choice(_)
        | PropValue::Color(_)
        | PropValue::Length(_)
        | PropValue::Handle(_) => 0,
    };
    props.values().fold(0_usize, |sum, value| {
        sum.saturating_add(size_of::<(PropId, PropValue)>())
            .saturating_add(inner(value))
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;

    use perigee_types::{MountGen, SurfaceId};

    use super::*;

    fn mount_id(surface: u32) -> MountId {
        MountId {
            surface: SurfaceId(surface),
            mount_gen: MountGen(1),
        }
    }

    #[test]
    fn failed_update_under_contention_keeps_previous_input_intact() {
        let first = Value::Str("a".repeat(80));
        let first_bytes = weight(&first);
        let engine_pool = Pool::new(first_bytes + 40);
        let mail_a = Arc::new(Mailbox::new(
            mount_id(1),
            true,
            8,
            engine_pool.split(first_bytes + 40),
            engine_pool.clone(),
        ));
        let mail_b = Arc::new(Mailbox::new(
            mount_id(2),
            true,
            8,
            engine_pool.split(first_bytes + 40),
            engine_pool.clone(),
        ));

        mail_a.update_input(first.clone()).expect("initial input");
        assert_eq!(engine_pool.used(), first_bytes);

        let done = Arc::new(AtomicBool::new(false));
        let contender = {
            let done = done.clone();
            let mail_b = mail_b.clone();
            thread::spawn(move || {
                let small = Value::Str("b".repeat(8));
                while !done.load(Ordering::Relaxed) {
                    let _ = mail_b.update_input(small.clone());
                    let _ = mail_b.take_input();
                }
            })
        };

        // Repeatedly attempt oversized replacements that fail while another surface contends for
        // the shared engine pool. The old input must never be lost.
        let too_big = Value::Str("x".repeat(200));
        for _ in 0..2000 {
            assert_eq!(mail_a.update_input(too_big.clone()), Err(Refused::Full));
        }
        done.store(true, Ordering::Relaxed);
        contender.join().expect("contender finishes");

        let (kept, room) = mail_a.take_input().expect("previous input stayed intact");
        assert!(matches!(kept, QueuedInput::Owned(v) if v==first));
        drop(room);
        assert_eq!(engine_pool.used(), 0);
    }

    #[test]
    fn wire_updates_share_the_owned_slot_and_charge_capacity() {
        let pool = Pool::new(512);
        let mail = Mailbox::new(mount_id(1), true, 1, pool.split(512), pool.clone());
        mail.update_input(Value::Null).unwrap();
        let mut bytes = Vec::with_capacity(128);
        bytes.extend(Value::Bool(true).encode());
        let charge = bytes.capacity() + size_of::<QueuedInput>();
        mail.update_wire(perigee_types::wire::WireInput::new(bytes).unwrap())
            .unwrap();
        assert_eq!(pool.used(), charge);
        let mut huge = Vec::with_capacity(1024);
        huge.extend(Value::Null.encode());
        assert_eq!(
            mail.update_wire(perigee_types::wire::WireInput::new(huge).unwrap()),
            Err(Refused::Full)
        );
        let (QueuedInput::Wire(w), held) = mail.take_input().unwrap() else {
            panic!("lost accepted update")
        };
        assert_eq!(w.decode().unwrap(), Value::Bool(true));
        drop(held);
        assert_eq!(pool.used(), 0);
    }
    #[test]
    fn growing_and_shrinking_input_tracks_pool_usage() {
        let base = Value::Str("a".repeat(20));
        let grown = Value::Str("b".repeat(60));
        let shrunk = Value::Str("c".repeat(10));
        let limit = weight(&grown) + 100;
        let engine_pool = Pool::new(limit);
        let mail = Mailbox::new(
            mount_id(1),
            true,
            8,
            engine_pool.split(limit),
            engine_pool.clone(),
        );

        mail.update_input(base).expect("base");
        mail.update_input(grown.clone()).expect("grown");
        assert_eq!(engine_pool.used(), weight(&grown));
        mail.update_input(shrunk.clone()).expect("shrunk");
        assert_eq!(engine_pool.used(), weight(&shrunk));
        let (value, room) = mail.take_input().expect("present");
        assert!(matches!(value, QueuedInput::Owned(v) if v==shrunk));
        drop(room);
        assert_eq!(engine_pool.used(), 0);
    }

    #[test]
    fn retire_clears_protected_events_and_unlinks_immediately() {
        use perigee_types::{BindingGen, EventId};

        let engine_pool = Pool::new(4096);
        let mail = Mailbox::new(
            mount_id(1),
            true,
            8,
            engine_pool.split(4096),
            engine_pool.clone(),
        );
        let target = Target {
            surface: SurfaceId(1),
            mount_gen: MountGen(1),
            attachment: AttachmentId(1),
        };
        mail.post(ToEngine::Control(Control {
            target,
            kind: ControlKind::Attach,
            seen: Rev(0),
        }))
        .expect("attach");
        let _ = mail.take_control();

        for seq in 1..=2 {
            mail.post(ToEngine::Event(Event {
                target,
                seq,
                observed_rev: Rev(1),
                node: NodeId(1),
                binding_gen: BindingGen(1),
                name: EventId(1),
                payload: PropSet::default(),
            }))
            .expect("event");
        }
        assert!(engine_pool.used() > 0);

        let selection = {
            use perigee_sdk::{
                BundleProvider, BundleRequest, Plugin, PluginError, ProviderError, Registrar,
                RegistryBuilder, Renderer, SDK_VERSION,
            };
            use perigee_types::VersionRange;
            use perigee_types::pack::Candidate;
            use perigee_types::schema::Platform;

            struct DummyProvider;
            impl BundleProvider for DummyProvider {
                fn id(&self) -> &str {
                    "@test/dummy"
                }
                fn resolve(&self, _: &BundleRequest<'_>) -> Result<Candidate, ProviderError> {
                    Err(ProviderError::Unavailable("dummy".into()))
                }
            }
            struct DummyPlugin;
            impl Plugin for DummyPlugin {
                fn id(&self) -> &str {
                    "@test/dummy-plugin"
                }
                fn api(&self) -> VersionRange {
                    VersionRange::compatible(SDK_VERSION)
                }
                fn register(&self, r: &mut Registrar<'_>) -> Result<(), PluginError> {
                    r.bundle_provider(Arc::new(DummyProvider));
                    Ok(())
                }
            }

            RegistryBuilder::new(Platform::Android)
                .renderer(Renderer {
                    controls: vec![],
                    design: None,
                    overrides: BTreeMap::new(),
                })
                .plugin(Arc::new(DummyPlugin))
                .bundles_from("@test/dummy")
                .build()
                .expect("registry")
                .select_design(None, &BTreeMap::new())
                .expect("selection")
        };
        mail.stage_design(Arc::new(selection), false)
            .expect("stage design sets protected_events");
        mail.retire(AttachmentId(1));

        assert!(mail.next_event().is_none());
        assert!(mail.take_control().unlinked);
        assert_eq!(engine_pool.used(), 0);
    }

    #[test]
    fn a_waiting_environment_is_charged_and_never_refused() {
        use perigee_types::env::{ControlMetrics, Metrics};
        use perigee_types::{Env, EnvRev};

        let pool = Pool::new(4096);
        let mail = Mailbox::new(mount_id(1), true, 8, pool.split(4096), pool.clone());
        let target = Target {
            surface: SurfaceId(1),
            mount_gen: MountGen(1),
            attachment: AttachmentId(1),
        };
        let attach = |attachment| {
            ToEngine::Control(Control {
                target: Target {
                    attachment: AttachmentId(attachment),
                    ..target
                },
                kind: ControlKind::Attach,
                seen: Rev(0),
            })
        };
        let update = |env_rev, locale: usize, controls: usize| {
            let controls = (0..controls)
                .map(|index| {
                    let mut name = String::with_capacity(100);
                    name.push_str(&format!("control.{index}"));
                    (name, ControlMetrics::default())
                })
                .collect();
            let env = Env {
                locale: String::with_capacity(locale),
                metrics: Arc::new(Metrics {
                    generation: 1,
                    controls,
                }),
                ..Env::default()
            };
            ToEngine::Env(EnvUpdate {
                target,
                env_rev: EnvRev(env_rev),
                env,
            })
        };
        mail.post(attach(1)).expect("attach");

        mail.post(update(1, 300, 4)).expect("small");
        let floor = size_of::<EnvUpdate>() + 300 + 4 * (100 + size_of::<ControlMetrics>());
        assert!(pool.used() >= floor, "{} < {floor}", pool.used());

        // The newest one replaces the charge, even past the ceiling. Data then waits for room.
        mail.post(update(2, 8192, 0)).expect("large");
        let large = pool.used();
        assert!((8192..8192 + 1024).contains(&large), "{large}");
        mail.post(update(1, 10, 0)).expect("stale");
        assert_eq!(pool.used(), large, "a stale update changes nothing");
        assert_eq!(mail.update_input(Value::Null), Err(Refused::Full));
        mail.post(update(3, 9000, 0)).expect("still accepted");

        let control = mail.take_control();
        assert!(control.env.is_some());
        assert!(
            pool.used() >= 9000,
            "charged until the turn is done with it"
        );
        drop(control);
        assert_eq!(pool.used(), 0);

        mail.post(update(4, 300, 0)).expect("next");
        mail.post(attach(2)).expect("replace");
        assert_eq!(pool.used(), 0, "unlinking drops the environment");
    }

    #[test]
    fn event_weight_covers_nested_scopes_and_spare_capacity() {
        use perigee_types::PropId;
        use perigee_types::value::{Color, ColorPart, ColorRole, Scope, Span};

        let weigh = |value| props_weight(&PropSet::from([(PropId(1), value)]));
        let empty = weigh(PropValue::Bool(true));
        assert!(empty >= size_of::<PropId>() + size_of::<PropValue>());
        // A clone would lose the spare capacity.
        let text = || {
            let mut text = String::with_capacity(500);
            text.push('a');
            text
        };
        assert_eq!(weigh(PropValue::Str(text())), empty + 500);

        let mut spans = Vec::with_capacity(10);
        spans.push(Span {
            text: text(),
            ..Span::default()
        });
        assert_eq!(
            weigh(PropValue::Spans(spans)),
            empty + 10 * size_of::<Span>() + 500
        );

        let ink = Color::Role(ColorRole::Surface, ColorPart::Ink);
        let mut scopes = Vec::with_capacity(8);
        scopes.push(Scope::from([
            (ColorRole::Surface, (ink, ink)),
            (ColorRole::Accent, (ink, ink)),
        ]));
        assert!(
            weigh(PropValue::Scopes(scopes))
                >= empty + 8 * size_of::<Scope>() + 2 * size_of::<(ColorRole, (Color, Color))>()
        );
    }
}
