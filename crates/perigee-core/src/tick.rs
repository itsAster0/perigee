//! Two ways to run the same turns: a thread that sleeps in between, and a caller that steps.

use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use perigee_types::Clock;
use rustix::time::{ClockId, clock_gettime};

use crate::engine::{Core, EngineHandle, Ports, Shared};

/// What to do after a turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// Another turn at once.
    Ready,
    /// Nothing before this monotonic time, unless a message comes.
    Until(u64),
    Idle,
    Stopped,
}

/// A flag that stays set until it is cleared, so a message between the last look and the sleep
/// ends the sleep at once. `thread::park` can't replace it, since anything else that parks on
/// this thread could use up its token.
#[derive(Default)]
pub(crate) struct Wakeup {
    signaled: AtomicBool,
    set: Mutex<bool>,
    changed: Condvar,
}

impl Wakeup {
    pub fn notify(&self) {
        if self.signaled.swap(true, Ordering::AcqRel) {
            return;
        }
        *self.set.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.changed.notify_one();
    }

    fn clear(&self) {
        let mut guard = self.set.lock().unwrap_or_else(PoisonError::into_inner);
        *guard = false;
        self.signaled.store(false, Ordering::Release);
    }

    fn wait(&self, limit: Option<Duration>) {
        let set = self.set.lock().unwrap_or_else(PoisonError::into_inner);
        let asleep = |set: &mut bool| !*set;
        match limit {
            None => drop(self.changed.wait_while(set, asleep)),
            Some(limit) => drop(self.changed.wait_timeout_while(set, limit, asleep)),
        }
    }
}

/// Put together, and not running yet.
pub struct Engine {
    ports: Ports,
    handle: EngineHandle,
}

/// An engine on its own thread.
pub struct Running {
    pub handle: EngineHandle,
    /// Ends after `stop`, or after a panic that ended every mount. Never join it on a UI thread.
    pub thread: JoinHandle<()>,
}

impl Engine {
    /// A layout may recurse through the deepest tree, and scripts need their own room.
    pub(crate) const STACK: usize = 4 * 1024 * 1024;

    pub(crate) fn new(ports: Ports, shared: Arc<Shared>) -> Self {
        let handle = EngineHandle { shared };
        Self { ports, handle }
    }

    pub fn handle(&self) -> &EngineHandle {
        &self.handle
    }

    pub fn spawn(self) -> io::Result<Running> {
        let handle = self.handle.clone();
        handle.shared.background.open();
        let builder = thread::Builder::new().name("perigee-engine".to_owned());
        let thread = builder.stack_size(Self::STACK).spawn(move || {
            let clock = self.ports.clock.clone();
            let shared = self.handle.shared.clone();
            let mut engine = self.manual();
            loop {
                // Clear first, look second. The other order loses a message in between.
                shared.wakeup.clear();
                let limit = match engine.turn() {
                    Next::Stopped => return shared.background.close(),
                    Next::Ready => continue,
                    Next::Until(deadline) => {
                        let left = deadline.saturating_sub(clock.monotonic_ms());
                        Some(Duration::from_millis(left))
                    }
                    Next::Idle => None,
                };
                shared.wakeup.wait(limit);
            }
        })?;
        handle.prepare();
        Ok(Running { handle, thread })
    }

    /// Runs on the calling thread, one turn at a time. For tests and headless tools.
    pub fn manual(self) -> Manual {
        let core = Core::new(self.ports, self.handle.shared.clone());
        Manual {
            core,
            handle: self.handle,
            stopped: false,
        }
    }
}

pub struct Manual {
    core: Core,
    pub handle: EngineHandle,
    stopped: bool,
}

impl Manual {
    pub fn turn(&mut self) -> Next {
        if self.stopped {
            return Next::Stopped;
        }
        let turn = AssertUnwindSafe(|| self.core.turn());
        let next = catch_unwind(turn).unwrap_or_else(|_| {
            let stop = AssertUnwindSafe(|| self.core.stop(Some("the engine panicked")));
            if catch_unwind(stop).is_err() {
                tracing::error!("the engine panicked again while it stopped");
            }
            Next::Stopped
        });
        self.stopped = next == Next::Stopped;
        next
    }

    /// How long `settle` waits for slow observers.
    const OBSERVER_WAIT: Duration = Duration::from_secs(1);

    /// Turns until there is nothing left to do at the current time, then lets the observers catch
    /// up for a bounded time.
    pub fn settle(&mut self) -> Next {
        loop {
            match self.turn() {
                Next::Ready => {}
                next => {
                    self.core.flush_observers(Self::OBSERVER_WAIT);
                    return next;
                }
            }
        }
    }
}

/// The device's clocks.
#[derive(Debug)]
pub struct SystemClock(Instant);

#[expect(
    clippy::disallowed_methods,
    reason = "everything else takes its time from here"
)]
impl SystemClock {
    pub fn new() -> Self {
        Self(Instant::now())
    }

    fn since_start(&self) -> Duration {
        Instant::now().saturating_duration_since(self.0)
    }

    fn since_epoch() -> Duration {
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
        now.unwrap_or_default()
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for SystemClock {
    fn monotonic_ms(&self) -> u64 {
        self.since_start().as_millis() as u64
    }

    fn monotonic_us(&self) -> u64 {
        self.since_start().as_micros() as u64
    }

    fn thread_cpu_ms(&self) -> u64 {
        self.thread_cpu_us() / 1_000
    }

    fn thread_cpu_us(&self) -> u64 {
        let used = clock_gettime(ClockId::ThreadCPUTime);
        let secs = u64::try_from(used.tv_sec).unwrap_or(0);
        let nanos = u64::try_from(used.tv_nsec).unwrap_or(0);
        secs.saturating_mul(1_000_000).saturating_add(nanos / 1_000)
    }

    fn wall_ms(&self) -> i64 {
        Self::since_epoch().as_millis() as i64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_time_stands_still_while_the_thread_waits() {
        let clock = SystemClock::new();
        let (cpu, now) = (clock.thread_cpu_ms(), clock.monotonic_ms());
        while clock.monotonic_ms() - now < 60 {
            thread::park_timeout(Duration::from_millis(60));
        }
        assert!(clock.thread_cpu_ms() - cpu < 30, "sleeping isn't work");
        let cpu = clock.thread_cpu_ms();
        let mut turns = 0_u64;
        while clock.thread_cpu_ms() - cpu < 20 {
            turns = std::hint::black_box(turns + 1);
        }
        assert!(turns > 0);
    }

    #[test]
    fn a_message_between_the_look_and_the_sleep_wakes() {
        let wakeup = Wakeup::default();
        for _ in 0..1000 {
            wakeup.clear();
            // Here the engine looked and found nothing.
            thread::scope(|scope| {
                scope.spawn(|| wakeup.notify());
            });
            wakeup.wait(None);
        }
    }
}
