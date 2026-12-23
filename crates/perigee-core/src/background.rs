//! Threads for work that a script VM does ahead of time.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};

use perigee_vm::Background;

use crate::tick::Engine;

/// One short-lived thread for each job. Only an engine with a thread of its own has any, so that
/// tests which step an engine see the same every time.
#[derive(Default)]
pub(crate) struct Jobs {
    stop: Arc<AtomicBool>,
    /// `None` before the engine runs and after it ended.
    running: Mutex<Option<Vec<JoinHandle<()>>>>,
}

impl Jobs {
    fn running(&self) -> MutexGuard<'_, Option<Vec<JoinHandle<()>>>> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn open(&self) {
        *self.running() = Some(Vec::new());
    }

    /// Without a thread the work isn't done, and nobody misses it.
    pub fn start(&self, work: Background) {
        let mut running = self.running();
        let Some(running) = &mut *running else {
            return;
        };
        running.retain(|job| !job.is_finished());
        let stop = self.stop.clone();
        let builder = thread::Builder::new().name("perigee-prepare".to_owned());
        // Compilers recurse as deep here as on the engine thread.
        running.extend(builder.stack_size(Engine::STACK).spawn(move || work(&stop)));
    }

    /// The engine thread waits here before it ends, so that no job outlives it.
    pub fn close(&self) {
        self.stop.store(true, Ordering::Relaxed);
        let running = self.running().take();
        for job in running.into_iter().flatten() {
            let _ = job.join();
        }
    }
}
