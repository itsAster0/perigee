//! A notification host in memory for tests. It outlives an engine, as the native stores do.
mod frames;
mod push;

use crate::modules::notifications::*;
use crate::{EventSignal, FrameSet, MAX_EVENTS, Notifications, Signal};
pub use frames::Draw;
use perigee_types::ModuleFault;
pub use push::{Arrival, FakePush};
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// What a tap on a body or a `route` button hands to the app's link handler.
#[derive(Clone, Debug, PartialEq)]
pub struct Tap {
    pub route: String,
    pub params: BTreeMap<String, String>,
}

struct State {
    permission: String,
    promoted: PromotedStatusResult,
    channels: BTreeMap<String, ChannelArgs>,
    posted: Vec<PostArgs>,
    shown: BTreeMap<String, PostArgs>,
    events: VecDeque<DrainEventsResultItem>,
    opened: Option<WatchOpenedResult>,
    clock_ms: f64,
    groups: BTreeMap<String, frames::Group>,
    draws: Vec<Draw>,
    wakeups: Vec<f64>,
}

/// Records channels and posts, and acts out button presses and timed frames. A frame on screen has
/// the key `group/id` where a post has its ID.
pub struct FakeNotifications {
    state: Mutex<State>,
    signal: Arc<EventSignal>,
    opened: Arc<Signal<WatchOpenedResult>>,
}

impl Default for FakeNotifications {
    fn default() -> Self {
        Self {
            state: Mutex::new(State {
                permission: "granted".into(),
                promoted: PromotedStatusResult {
                    supported: false,
                    allowed: false,
                },
                channels: BTreeMap::new(),
                posted: Vec::new(),
                shown: BTreeMap::new(),
                events: VecDeque::new(),
                opened: None,
                clock_ms: 0.0,
                groups: BTreeMap::new(),
                draws: Vec::new(),
                wakeups: Vec::new(),
            }),
            signal: Arc::default(),
            opened: Arc::default(),
        }
    }
}

impl FakeNotifications {
    pub fn new() -> Self {
        Self::default()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `granted`, `denied` or `undetermined`. Posting returns false unless it is granted.
    pub fn set_permission(&self, permission: &str) {
        self.state().permission = permission.into();
    }

    pub fn set_promoted_status(&self, supported: bool, allowed: bool) {
        self.state().promoted = PromotedStatusResult { supported, allowed };
    }

    /// The time that later presses and schedules see. It runs no alarm: see `advance_to_ms`.
    pub fn set_clock_ms(&self, now: f64) {
        self.state().clock_ms = now;
    }

    pub fn channel_named(&self, id: &str) -> Option<ChannelArgs> {
        self.state().channels.get(id).cloned()
    }

    /// Every successful post in order, replaced ones included.
    pub fn posted(&self) -> Vec<PostArgs> {
        self.state().posted.clone()
    }

    /// The notification that is on screen or scheduled under this ID.
    pub fn shown(&self, id: &str) -> Option<PostArgs> {
        self.state().shown.get(id).cloned()
    }

    pub fn pending_events(&self) -> usize {
        self.state().events.len()
    }

    /// Presses an `event` button: stores the press, takes the notification down if the button has
    /// `dismiss`, and wakes open streams. The app stays closed.
    pub fn press(&self, id: &str, action: &str) -> bool {
        let mut state = self.state();
        let Some((params, dismiss)) = state.shown.get(id).and_then(|notice| {
            let button = button(notice, action, PostArgsActionsKind::Event)?;
            let params = button.params.clone().unwrap_or_default();
            Some((params, button.dismiss == Some(true)))
        }) else {
            return false;
        };
        if state.events.len() == MAX_EVENTS {
            state.events.pop_front();
        }
        let at_ms = state.clock_ms;
        state.events.push_back(DrainEventsResultItem {
            id: id.rsplit('/').next().unwrap_or(id).into(),
            action: action.into(),
            params,
            at_ms,
        });
        if dismiss {
            state.shown.remove(id);
        }
        self.signal.notify(state.events.len() as u32);
        true
    }

    /// Swipes a notification away.
    pub fn dismiss(&self, id: &str) {
        self.state().shown.remove(id);
    }

    /// Taps the body.
    pub fn tap(&self, id: &str) -> Option<Tap> {
        self.open(id, None, |notice| {
            Some((notice.route.clone()?, notice.params.clone()))
        })
    }

    /// Taps a `route` button.
    pub fn tap_action(&self, id: &str, action: &str) -> Option<Tap> {
        self.open(id, Some(action), |notice| {
            let button = button(notice, action, PostArgsActionsKind::Route)?;
            Some((button.route.clone()?, button.params.clone()))
        })
    }

    fn open(
        &self,
        id: &str,
        action: Option<&str>,
        target: impl FnOnce(&PostArgs) -> Option<(String, Option<BTreeMap<String, String>>)>,
    ) -> Option<Tap> {
        let mut state = self.state();
        let notice = state.shown.get(id)?;
        let (route, params) = target(notice)?;
        if notice.auto_cancel.unwrap_or(true) {
            state.shown.remove(id);
        }
        let params = params.unwrap_or_default();
        let opened = WatchOpenedResult {
            id: id.rsplit('/').next().unwrap_or(id).into(),
            source: WatchOpenedResultSource::Local,
            action: action.map(Into::into),
            route: Some(route.clone()),
            params: params.clone(),
            at_ms: state.clock_ms,
        };
        drop(state);
        self.set_opened(opened);
        Some(Tap { route, params })
    }

    /// Opens the app with a notification, such as one of a push message. Without a stream it waits
    /// for one, and a later tap replaces it.
    pub fn set_opened(&self, opened: WatchOpenedResult) {
        let taken = self.opened.send(&opened);
        self.state().opened = (!taken).then_some(opened);
    }
}

fn button<'a>(
    notice: &'a PostArgs,
    action: &str,
    kind: PostArgsActionsKind,
) -> Option<&'a PostArgsActions> {
    (notice.actions.iter().flatten()).find(|button| button.id == action && button.kind == kind)
}

impl Notifications for FakeNotifications {
    fn permission(&self, _: bool) -> Result<String, ModuleFault> {
        Ok(self.state().permission.clone())
    }
    fn channel(&self, args: ChannelArgs) -> Result<bool, ModuleFault> {
        self.state().channels.insert(args.id.clone(), args);
        Ok(true)
    }
    fn post(&self, args: PostArgs) -> Result<bool, ModuleFault> {
        let mut state = self.state();
        if state.permission != "granted" || !state.channels.contains_key(&args.channel) {
            return Ok(false);
        }
        state.shown.insert(args.id.clone(), args.clone());
        state.posted.push(args);
        Ok(true)
    }
    fn cancel(&self, id: String) -> Result<bool, ModuleFault> {
        self.state().shown.remove(&id);
        Ok(true)
    }
    fn schedule_frames(&self, set: FrameSet) -> Result<bool, ModuleFault> {
        Ok(self.state().schedule(set))
    }
    fn clear_frames(&self, group: String) -> Result<bool, ModuleFault> {
        self.state().clear(&group);
        Ok(true)
    }
    fn drain_events(&self) -> Result<DrainEventsResult, ModuleFault> {
        Ok(self.state().events.drain(..).collect())
    }
    fn promoted_status(&self) -> Result<PromotedStatusResult, ModuleFault> {
        Ok(self.state().promoted.clone())
    }
    fn signal(&self) -> Arc<EventSignal> {
        self.signal.clone()
    }
    fn watch_events(&self) -> Result<(), ModuleFault> {
        self.signal.notify(self.pending_events() as u32);
        Ok(())
    }
    fn opened(&self) -> Arc<Signal<WatchOpenedResult>> {
        self.opened.clone()
    }
    fn watch_opened(&self) -> Result<(), ModuleFault> {
        let waiting = self.state().opened.take();
        if let Some(opened) = waiting {
            self.set_opened(opened);
        }
        Ok(())
    }
}
