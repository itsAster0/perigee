//! What waits for one mount. Ordered messages queue up to a limit. Everything else keeps only its
//! newest value, so it always has room and overtakes the queue.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};

use perigee_sdk::limits::{Pool, Reservation};
use perigee_types::schema::PropSet;
use perigee_types::wire::{Ack, Control, ControlKind, EnvUpdate, Event, Target, ToEngine};
use perigee_types::{AttachmentId, PropValue, Rev, Value};

use crate::engine::Refused;
use crate::lifecycle::MountId;

pub(crate) struct Mailbox {
    pub id: MountId,
    /// `None` when there is nothing to render.
    renders: bool,
    messages: usize,
    bytes: Pool,
    inbox: Mutex<Inbox>,
}

#[derive(Default)]
struct Inbox {
    closed: bool,
    dispose: bool,
    /// Whose messages count. It changes at once, not when the engine gets to it.
    attachment: Option<AttachmentId>,
    newest: Option<AttachmentId>,
    events: VecDeque<(Event, Reservation)>,
    input: Option<(Value, Reservation)>,
    control: Pending,
}

/// The newest of each kind since the last turn.
#[derive(Default)]
pub(crate) struct Pending {
    /// The link to the previous renderer is gone.
    pub unlinked: bool,
    pub attach: Option<AttachmentId>,
    pub env: Option<EnvUpdate>,
    pub ack: Option<Rev>,
    /// With the newest revision the renderer had when it asked.
    pub resync: Option<Rev>,
    pub healthy: bool,
}

impl Mailbox {
    pub fn new(id: MountId, renders: bool, messages: usize, bytes: Pool) -> Self {
        Self {
            id,
            renders,
            messages,
            bytes,
            inbox: Mutex::default(),
        }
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
            }
            ToEngine::Control(Control { target, kind, seen }) => {
                inbox.current(&target)?;
                let control = &mut inbox.control;
                match kind {
                    ControlKind::Attach => unreachable!("handled above"),
                    ControlKind::Detach => inbox.unlink(),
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
                    inbox.control.env = Some(update);
                }
            }
            ToEngine::Event(event) => {
                inbox.current(&event.target)?;
                if inbox.waiting() >= self.messages {
                    return Err(Refused::Full);
                }
                let size = size_of::<Event>() + props_weight(&event.payload);
                let room = self.bytes.reserve(size).map_err(|_| Refused::Full)?;
                inbox.events.push_back((event, room));
            }
        }
        Ok(())
    }

    /// Replaces what the scripts haven't seen yet.
    pub fn update_input(&self, value: Value) -> Result<(), Refused> {
        let mut inbox = self.open()?;
        let before = inbox.input.take();
        if before.is_none() && inbox.waiting() >= self.messages {
            return Err(Refused::Full);
        }
        // The old value goes first, so that replacing one never needs room for two.
        let size = weight(&value);
        let (old, freed) = before.unzip();
        let freed = freed.map(|room| room.amount());
        match self.bytes.reserve(size) {
            Ok(room) => {
                inbox.input = Some((value, room));
                Ok(())
            }
            Err(_) => {
                if let (Some(old), Some(size)) = (old, freed)
                    && let Ok(room) = self.bytes.reserve(size)
                {
                    inbox.input = Some((old, room));
                }
                Err(Refused::Full)
            }
        }
    }

    /// The renderer failed, so the engine hangs up.
    pub fn retire(&self, attachment: AttachmentId) {
        let mut inbox = self.lock();
        if inbox.attachment == Some(attachment) {
            inbox.unlink();
        }
    }

    pub fn take_control(&self) -> Pending {
        std::mem::take(&mut self.lock().control)
    }

    pub fn take_input(&self) -> Option<(Value, Reservation)> {
        self.lock().input.take()
    }

    pub fn next_event(&self) -> Option<(Event, Reservation)> {
        self.lock().events.pop_front()
    }

    pub fn has_data(&self) -> bool {
        let inbox = self.lock();
        inbox.dispose || inbox.waiting() > 0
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
        self.events.len() + usize::from(self.input.is_some())
    }

    fn unlink(&mut self) {
        self.attachment = None;
        self.events.clear();
        self.control = Pending {
            unlinked: true,
            ..Pending::default()
        };
    }
}

/// Bytes that a value keeps alive, roughly.
pub(crate) fn weight(value: &Value) -> usize {
    size_of::<Value>()
        + match value {
            Value::Null | Value::Bool(_) | Value::Number(_) => 0,
            Value::Str(text) => text.len(),
            Value::List(items) => items.iter().map(weight).sum(),
            Value::Record(fields) => (fields.iter())
                .map(|(name, value)| size_of::<String>() + name.len() + weight(value))
                .sum(),
        }
}

fn props_weight(props: &PropSet) -> usize {
    let inner = |value: &PropValue| match value {
        PropValue::Str(text) => text.len(),
        PropValue::Spans(spans) => spans
            .iter()
            .map(|span| size_of_val(span) + span.text.len())
            .sum(),
        _ => 0,
    };
    (props.values())
        .map(|value| size_of::<PropValue>() + inner(value))
        .sum()
}
