//! Wakes `watch_events` streams. Hosts store the presses themselves.
use crate::Notifications;
use crate::modules::{Sender, Stream, Update, notifications::WatchEventsResult};
use perigee_sdk::StreamControl;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

#[derive(Default)]
struct State {
    next_id: u64,
    watchers: Vec<(u64, Sender<WatchEventsResult>)>,
}

/// Fans the pending count out to every open `watch_events` stream.
#[derive(Default)]
pub struct EventSignal(Mutex<State>);

impl EventSignal {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Tells every stream how many presses are stored. It only queues, so any thread may call it.
    pub fn notify(&self, pending: u32) {
        if pending == 0 {
            return;
        }
        let pending = f64::from(pending);
        (self.state().watchers).retain(|(_, sender)| {
            sender
                .try_send(Update::Item(WatchEventsResult { pending }))
                .is_ok()
        });
    }
}

struct Watch(Arc<EventSignal>, u64);

impl StreamControl for Watch {
    fn cancel(&mut self) {
        self.0.state().watchers.retain(|(id, _)| *id != self.1);
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.cancel();
    }
}

pub(crate) fn watch(host: Arc<dyn Notifications>) -> Stream<WatchEventsResult> {
    Stream::ordered(move |sender, _| {
        let signal = host.signal();
        // Listen first, so that a press during the call below isn't missed.
        let id = {
            let mut state = signal.state();
            state.next_id += 1;
            let id = state.next_id;
            state.watchers.push((id, sender.clone()));
            id
        };
        if let Err(fault) = host.watch_events() {
            let _ = sender.try_send(Update::Closed(Some(fault)));
        }
        Box::new(Watch(signal, id))
    })
}
