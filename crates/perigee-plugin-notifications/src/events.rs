//! Wakes the module's streams. Hosts store what they report themselves.
use crate::modules::{ModuleValue, Sender, Stream, Update, notifications::WatchEventsResult};
use perigee_sdk::StreamControl;
use perigee_types::ModuleFault;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

struct State<T> {
    next_id: u64,
    watchers: Vec<(u64, Sender<T>)>,
}

/// Fans items out to every open stream of one kind. It only queues, so any thread may use it.
pub struct Signal<T>(Mutex<State<T>>);

/// Reports the pending count to every open `watch_events` stream.
pub type EventSignal = Signal<WatchEventsResult>;

impl<T> Default for Signal<T> {
    fn default() -> Self {
        Self(Mutex::new(State {
            next_id: 0,
            watchers: Vec::new(),
        }))
    }
}

impl<T> Signal<T> {
    fn state(&self) -> MutexGuard<'_, State<T>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl<T: ModuleValue + Clone> Signal<T> {
    /// Returns whether any stream took the item.
    pub fn send(&self, item: &T) -> bool {
        let mut state = self.state();
        (state.watchers).retain(|(_, sender)| sender.try_send(Update::Item(item.clone())).is_ok());
        !state.watchers.is_empty()
    }
}

impl EventSignal {
    /// Tells every stream how many presses are stored.
    pub fn notify(&self, pending: u32) {
        if pending > 0 {
            self.send(&WatchEventsResult {
                pending: f64::from(pending),
            });
        }
    }
}

struct Watch<T>(Arc<Signal<T>>, u64);

impl<T: Send + 'static> StreamControl for Watch<T> {
    fn cancel(&mut self) {
        self.0.state().watchers.retain(|(id, _)| *id != self.1);
    }
}

impl<T> Drop for Watch<T> {
    fn drop(&mut self) {
        self.0.state().watchers.retain(|(id, _)| *id != self.1);
    }
}

/// `start` asks the host to report what waits already.
pub(crate) fn watch<T: ModuleValue + Clone + Send + 'static>(
    signal: Arc<Signal<T>>,
    start: impl FnOnce() -> Result<(), ModuleFault> + Send + 'static,
) -> Stream<T> {
    Stream::ordered(move |sender, _| {
        // Listen first, so that an item during the call below isn't missed.
        let id = {
            let mut state = signal.state();
            state.next_id += 1;
            let id = state.next_id;
            state.watchers.push((id, sender.clone()));
            id
        };
        if let Err(fault) = start() {
            let _ = sender.try_send(Update::Closed(Some(fault)));
        }
        Box::new(Watch(signal, id))
    })
}
