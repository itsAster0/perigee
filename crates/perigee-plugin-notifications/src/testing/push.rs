//! A push service in memory. It outlives an engine, as the native store does.
use crate::modules::notifications::*;
use crate::{MAX_MESSAGES, Push, PushSignals, PushToken};
use perigee_types::ModuleFault;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// What becomes of a message that arrives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrival {
    /// The visible app has an open `watch_messages`.
    App,
    /// The host starts its push job.
    Job,
}

#[derive(Default)]
struct State {
    token: Option<PushToken>,
    offline: bool,
    hidden: bool,
    messages: VecDeque<DrainMessagesResultItem>,
}

/// Starts without a token, like a host without Firebase or the push entitlement.
#[derive(Default)]
pub struct FakePush {
    state: Mutex<State>,
    signals: Arc<PushSignals>,
}

impl FakePush {
    pub fn new() -> Self {
        Self::default()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Registers the app, or gives it a new token.
    pub fn set_token(&self, token: PushToken) {
        self.state().token = Some(token.clone());
        self.signals.token(token);
    }

    /// While offline, a registration fails.
    pub fn set_offline(&self, offline: bool) {
        self.state().offline = offline;
    }

    /// Whether the app is on screen. It is at first.
    pub fn set_visible(&self, visible: bool) {
        self.state().hidden = !visible;
    }

    /// Stores a message and says who hears of it.
    pub fn receive(&self, message: DrainMessagesResultItem) -> Arrival {
        let (pending, hidden) = {
            let mut state = self.state();
            if state.messages.len() == MAX_MESSAGES {
                state.messages.pop_front();
            }
            state.messages.push_back(message);
            (state.messages.len() as u32, state.hidden)
        };
        if !hidden && self.signals.messages(pending) {
            Arrival::App
        } else {
            Arrival::Job
        }
    }

    pub fn pending_messages(&self) -> usize {
        self.state().messages.len()
    }
}

impl Push for FakePush {
    fn token(&self) -> Result<Option<PushToken>, ModuleFault> {
        let state = self.state();
        if state.offline {
            return Err(ModuleFault::unavailable("push registration failed"));
        }
        Ok(state.token.clone())
    }
    fn watch_token(&self) -> Result<(), ModuleFault> {
        let token = self.state().token.clone();
        if let Some(token) = token {
            self.signals.token(token);
        }
        Ok(())
    }
    fn drain_messages(&self) -> Result<DrainMessagesResult, ModuleFault> {
        Ok(self.state().messages.drain(..).collect())
    }
    fn watch_messages(&self) -> Result<(), ModuleFault> {
        let pending = self.pending_messages() as u32;
        if pending > 0 {
            self.signals.messages(pending);
        }
        Ok(())
    }
    fn signals(&self) -> Arc<PushSignals> {
        self.signals.clone()
    }
}
