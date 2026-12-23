//! Local notifications and push messages. The selected host owns authorization, delivery and what it
//! stores for the app: button presses, taps and messages.
#![forbid(unsafe_code)]
mod events;
mod frames;
#[rustfmt::skip]
#[path = "../generated/rust/modules.rs"]
pub mod modules;
mod push;
pub mod testing;
mod validate;

pub use events::{EventSignal, Signal};
pub use frames::{Frame, FrameSet, MAX_FRAMES};
use modules::{
    ModuleValue, NotificationsAdapter, NotificationsModule, Pending, Stream, notifications::*,
};
use perigee_sdk::{
    Call, ContextScope, Module, ModuleFactory, Plugin, PluginError, Registrar, SDK_VERSION,
};
use perigee_types::{ModuleFault, ModuleSpec, VersionRange};
pub use push::{MAX_MESSAGES, Push, PushService, PushSignals, PushToken};
use std::sync::Arc;
use validate::{check, valid_id};

/// Event button presses that a host stores. When full, the oldest one makes room.
pub const MAX_EVENTS: usize = 64;

pub trait Notifications: Send + Sync {
    fn permission(&self, prompt: bool) -> Result<String, ModuleFault>;
    fn channel(&self, args: ChannelArgs) -> Result<bool, ModuleFault>;
    fn post(&self, args: PostArgs) -> Result<bool, ModuleFault>;
    fn cancel(&self, id: String) -> Result<bool, ModuleFault>;
    /// Replaces a whole group and shows its frames at their times, even after the app has closed.
    /// Returns false when it can't show any now or later, for lack of permission or a channel.
    fn schedule_frames(&self, _: FrameSet) -> Result<bool, ModuleFault> {
        Err(ModuleFault::unsupported("no timed notifications here"))
    }
    /// Forgets a group and takes down what it shows. Posts and other groups stay.
    fn clear_frames(&self, _group: String) -> Result<bool, ModuleFault> {
        Err(ModuleFault::unsupported("no timed notifications here"))
    }
    /// Clears the stored presses before returning them, so none is returned twice.
    fn drain_events(&self) -> Result<DrainEventsResult, ModuleFault>;
    fn promoted_status(&self) -> Result<PromotedStatusResult, ModuleFault>;
    /// Wakes the open `watch_events` streams.
    fn signal(&self) -> Arc<EventSignal>;
    /// Asks the host to notify [`Self::signal`] with the pending count, now and after each press.
    /// It runs on the engine thread, so the host reads its storage elsewhere.
    fn watch_events(&self) -> Result<(), ModuleFault>;
    /// Wakes the open `watch_opened` streams.
    fn opened(&self) -> Arc<Signal<WatchOpenedResult>>;
    /// Asks the host to send [`Self::opened`] the latest tap that no stream has taken, and each
    /// later one. It runs on the engine thread, so it returns at once.
    fn watch_opened(&self) -> Result<(), ModuleFault>;
}

#[derive(Clone)]
pub struct NotificationsPlugin {
    host: Arc<dyn Notifications>,
    push: Arc<dyn Push>,
}
impl NotificationsPlugin {
    /// Push is off: there is no token and no message.
    pub fn new(host: Arc<dyn Notifications>) -> Self {
        Self {
            host,
            push: Arc::new(push::Off),
        }
    }
    pub fn with_push(self, push: Arc<dyn Push>) -> Self {
        Self { push, ..self }
    }
}
impl Plugin for NotificationsPlugin {
    fn id(&self) -> &'static str {
        "@perigee/notifications"
    }
    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }
    fn register(&self, r: &mut Registrar) -> Result<(), PluginError> {
        r.module(Arc::new(Factory(spec(), self.clone())));
        r.script(SCRIPT);
        Ok(())
    }
}
struct Factory(ModuleSpec, NotificationsPlugin);
impl ModuleFactory for Factory {
    fn spec(&self) -> &ModuleSpec {
        &self.0
    }
    fn open(&self, scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(NotificationsAdapter(Instance {
            host: self.1.host.clone(),
            push: self.1.push.clone(),
            headless: scope.is_headless(),
        })))
    }
}

struct Instance {
    host: Arc<dyn Notifications>,
    push: Arc<dyn Push>,
    headless: bool,
}
impl Instance {
    fn run<T: ModuleValue + 'static>(
        &self,
        f: impl FnOnce(&dyn Notifications) -> Result<T, ModuleFault> + Send + 'static,
    ) -> Pending<T> {
        let host = self.host.clone();
        Pending::worker(move |cancel| {
            if cancel.is_cancelled() {
                return Err(ModuleFault::cancelled("notification cancelled"));
            }
            f(&*host)
        })
    }
}
impl NotificationsModule for Instance {
    fn status(&mut self, _: &mut Call<'_>, _: ()) -> Result<Pending<String>, ModuleFault> {
        Ok(self.run(|h| h.permission(false)))
    }
    fn request(&mut self, _: &mut Call<'_>, _: ()) -> Result<Pending<String>, ModuleFault> {
        if self.headless {
            return Err(ModuleFault::unavailable("permission prompt requires UI"));
        }
        Ok(self.run(|h| h.permission(true)))
    }
    fn channel(
        &mut self,
        _: &mut Call<'_>,
        args: ChannelArgs,
    ) -> Result<Pending<bool>, ModuleFault> {
        validate::channel(&args)?;
        Ok(self.run(move |h| h.channel(args)))
    }
    fn post(&mut self, _: &mut Call<'_>, args: PostArgs) -> Result<Pending<bool>, ModuleFault> {
        validate::post(&args)?;
        Ok(self.run(move |h| h.post(args)))
    }
    fn cancel(&mut self, _: &mut Call<'_>, args: CancelArgs) -> Result<Pending<bool>, ModuleFault> {
        check(valid_id(&args.id), "invalid notification ID")?;
        Ok(self.run(move |h| h.cancel(args.id)))
    }
    fn schedule_frames(
        &mut self,
        _: &mut Call<'_>,
        args: ScheduleFramesArgs,
    ) -> Result<Pending<bool>, ModuleFault> {
        let set = FrameSet::try_from(args)?;
        Ok(self.run(move |h| h.schedule_frames(set)))
    }
    fn clear_frames(
        &mut self,
        _: &mut Call<'_>,
        args: ClearFramesArgs,
    ) -> Result<Pending<bool>, ModuleFault> {
        check(valid_id(&args.group), "invalid frame group")?;
        Ok(self.run(move |h| h.clear_frames(args.group)))
    }
    fn drain_events(
        &mut self,
        _: &mut Call<'_>,
        _: (),
    ) -> Result<Pending<DrainEventsResult>, ModuleFault> {
        Ok(self.run(|h| h.drain_events()))
    }
    fn watch_events(
        &mut self,
        _: &mut Call<'_>,
        _: (),
    ) -> Result<Stream<WatchEventsResult>, ModuleFault> {
        let host = self.host.clone();
        Ok(events::watch(host.signal(), move || host.watch_events()))
    }
    fn promoted_status(
        &mut self,
        _: &mut Call<'_>,
        _: (),
    ) -> Result<Pending<PromotedStatusResult>, ModuleFault> {
        Ok(self.run(|h| h.promoted_status()))
    }
    fn watch_opened(
        &mut self,
        _: &mut Call<'_>,
        _: (),
    ) -> Result<Stream<WatchOpenedResult>, ModuleFault> {
        if self.headless {
            // It would take the tap from the app.
            return Err(ModuleFault::unavailable("a job isn't opened by a tap"));
        }
        let host = self.host.clone();
        Ok(events::watch(host.opened(), move || host.watch_opened()))
    }
    fn token(&mut self, _: &mut Call<'_>, _: ()) -> Result<Pending<TokenResult>, ModuleFault> {
        let push = self.push.clone();
        Ok(Pending::worker(move |cancel| {
            if cancel.is_cancelled() {
                return Err(ModuleFault::cancelled("push registration cancelled"));
            }
            Ok(push.token()?.map(Into::into))
        }))
    }
    fn watch_token(
        &mut self,
        _: &mut Call<'_>,
        _: (),
    ) -> Result<Stream<WatchTokenResult>, ModuleFault> {
        let push = self.push.clone();
        let signal = push.signals().token_signal();
        Ok(events::watch(signal, move || push.watch_token()))
    }
    fn drain_messages(
        &mut self,
        _: &mut Call<'_>,
        _: (),
    ) -> Result<Pending<DrainMessagesResult>, ModuleFault> {
        let push = self.push.clone();
        Ok(Pending::worker(move |cancel| {
            if cancel.is_cancelled() {
                return Err(ModuleFault::cancelled("message drain cancelled"));
            }
            push.drain_messages()
        }))
    }
    fn watch_messages(
        &mut self,
        _: &mut Call<'_>,
        _: (),
    ) -> Result<Stream<WatchMessagesResult>, ModuleFault> {
        let push = self.push.clone();
        let signal = push.signals().message_signal();
        Ok(events::watch(signal, move || push.watch_messages()))
    }
}
