//! Push messages. The host registers with the platform's service and stores what arrives.
use crate::Signal;
use crate::modules::notifications::*;
use perigee_types::ModuleFault;
use std::sync::Arc;

/// Messages that a host stores. When full, the oldest one makes room.
pub const MAX_MESSAGES: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PushService {
    /// Firebase Cloud Messaging.
    Fcm,
    /// Apple Push Notification service.
    Apns,
}

/// Where a server sends messages for this app on this device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PushToken {
    pub token: String,
    pub service: PushService,
}

impl From<PushToken> for TokenResultItem {
    fn from(token: PushToken) -> Self {
        Self {
            token: token.token,
            service: match token.service {
                PushService::Fcm => TokenResultItemService::Fcm,
                PushService::Apns => TokenResultItemService::Apns,
            },
        }
    }
}

impl From<PushToken> for WatchTokenResult {
    fn from(token: PushToken) -> Self {
        Self {
            token: token.token,
            service: match token.service {
                PushService::Fcm => WatchTokenResultService::Fcm,
                PushService::Apns => WatchTokenResultService::Apns,
            },
        }
    }
}

/// The open `watch_token` and `watch_messages` streams of a process.
#[derive(Default)]
pub struct PushSignals {
    token: Arc<Signal<WatchTokenResult>>,
    messages: Arc<Signal<WatchMessagesResult>>,
}

impl PushSignals {
    pub fn token(&self, token: PushToken) {
        self.token.send(&token.into());
    }

    /// Tells every stream how many messages are stored. Returns whether there was any, so that the
    /// host can start a job otherwise.
    pub fn messages(&self, pending: u32) -> bool {
        self.messages.send(&WatchMessagesResult {
            pending: f64::from(pending),
        })
    }
}

/// Without one, `NotificationsPlugin` acts as if push is off.
pub trait Push: Send + Sync {
    /// `None` if push isn't set up. Waits for the registration, so it runs on a worker.
    fn token(&self) -> Result<Option<PushToken>, ModuleFault>;
    /// Asks the host to call [`PushSignals::token`] with the current token once it has one, and
    /// with each new one. It runs on the engine thread, so it returns at once.
    fn watch_token(&self) -> Result<(), ModuleFault>;
    /// Clears the stored messages before returning them, so none is returned twice.
    fn drain_messages(&self) -> Result<DrainMessagesResult, ModuleFault>;
    /// Asks the host to call [`PushSignals::messages`] if some wait, and after each new one while
    /// the app is visible. It runs on the engine thread, so it returns at once.
    fn watch_messages(&self) -> Result<(), ModuleFault>;
    fn signals(&self) -> Arc<PushSignals>;
}

/// Push for a host that has none.
pub(crate) struct Off;

impl Push for Off {
    fn token(&self) -> Result<Option<PushToken>, ModuleFault> {
        Ok(None)
    }
    fn watch_token(&self) -> Result<(), ModuleFault> {
        Ok(())
    }
    fn drain_messages(&self) -> Result<DrainMessagesResult, ModuleFault> {
        Ok(Vec::new())
    }
    fn watch_messages(&self) -> Result<(), ModuleFault> {
        Ok(())
    }
    fn signals(&self) -> Arc<PushSignals> {
        Arc::default()
    }
}

impl PushSignals {
    pub(crate) fn token_signal(&self) -> Arc<Signal<WatchTokenResult>> {
        self.token.clone()
    }
    pub(crate) fn message_signal(&self) -> Arc<Signal<WatchMessagesResult>> {
        self.messages.clone()
    }
}
