//! Isolated dispatch to plugin-registered [`perigee_sdk::Observer`]s with bounded duplicate fault
//! reporting.
//!
//! Each observer has its own bounded queue and thread. One that panics, blocks or falls behind
//! loses its own notices, and never holds up the engine or another observer.
//!
//! Observers receive only safe IDs, fault codes, phases and span durations — never dynamic user
//! values or panic payloads.

use std::collections::{HashMap, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use perigee_sdk::{LifecycleEvent, Observer as SdkObserver};
use perigee_types::error::{FaultCode, Phase};
use perigee_types::{Clock, Fault};

use crate::trace::Stage;

const FAULT_WINDOW_MS: u64 = 1_000;
const MAX_DUPLICATE_FAULTS_PER_WINDOW: usize = 8;
/// Notices that may wait for one observer. One turn that retires every queued session must fit.
const MAX_WAITING: usize = 1024;

/// Accounting counters for diagnostic observers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ObserverStats {
    pub fault_reports: usize,
    pub suppressed_faults: usize,
    pub observer_panics: usize,
    /// Notices that never reached an observer because its queue was full.
    pub dropped: usize,
}

#[derive(Default)]
struct FaultLimiter {
    windows: HashMap<(FaultCode, Phase), (u64, usize)>,
}

impl FaultLimiter {
    fn allow(&mut self, fault: Fault, now_ms: u64) -> bool {
        let key = (fault.code, fault.phase);
        let entry = self.windows.entry(key).or_insert((now_ms, 0));
        if now_ms.saturating_sub(entry.0) >= FAULT_WINDOW_MS {
            *entry = (now_ms, 0);
        }
        if entry.1 < MAX_DUPLICATE_FAULTS_PER_WINDOW {
            entry.1 += 1;
            true
        } else {
            false
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Holds no borrowed or growing data, so a count bounds the memory of a queue.
#[derive(Clone, Copy)]
enum Notice {
    Fault(Fault),
    Lifecycle(LifecycleEvent),
    Trace {
        span: &'static str,
        duration_us: u64,
    },
}

#[derive(Default)]
struct Waiting {
    notices: VecDeque<Notice>,
    started: bool,
    /// The observer is handling a notice right now.
    busy: bool,
    closed: bool,
}

#[derive(Default)]
struct Channel {
    waiting: Mutex<Waiting>,
    /// There is work, or there will never be any again.
    ready: Condvar,
    /// Everything has been handled.
    idle: Condvar,
}

impl Channel {
    /// Returns whether a notice was lost.
    fn push(&self, notice: Notice) -> bool {
        let mut waiting = lock(&self.waiting);
        let full = waiting.notices.len() >= MAX_WAITING;
        if full {
            // Faults and lifecycle events matter more than timings.
            let trace =
                (waiting.notices.iter()).position(|old| matches!(old, Notice::Trace { .. }));
            match trace {
                Some(at) if !matches!(notice, Notice::Trace { .. }) => {
                    waiting.notices.remove(at);
                }
                _ => return true,
            }
        }
        waiting.notices.push_back(notice);
        self.ready.notify_one();
        full
    }

    fn run(&self, observer: &dyn SdkObserver, panics: &AtomicUsize) {
        let mut waiting = lock(&self.waiting);
        loop {
            let Some(notice) = waiting.notices.pop_front() else {
                waiting.busy = false;
                self.idle.notify_all();
                if waiting.closed {
                    return;
                }
                waiting = (self.ready.wait(waiting)).unwrap_or_else(PoisonError::into_inner);
                continue;
            };
            waiting.busy = true;
            drop(waiting);
            let call = AssertUnwindSafe(|| match notice {
                Notice::Fault(fault) => observer.on_fault(fault),
                Notice::Lifecycle(event) => observer.on_lifecycle(event),
                Notice::Trace { span, duration_us } => observer.on_trace(span, duration_us),
            });
            if catch_unwind(call).is_err() {
                panics.fetch_add(1, Ordering::Relaxed);
                tracing::error!("an sdk observer panicked");
            }
            waiting = lock(&self.waiting);
        }
    }
}

struct Lane {
    observer: Arc<dyn SdkObserver>,
    channel: Arc<Channel>,
}

/// Fan-out hub for all [`perigee_sdk::Observer`]s registered on an engine.
pub(crate) struct Observers {
    lanes: Vec<Lane>,
    limiter: Mutex<FaultLimiter>,
    fault_reports: AtomicUsize,
    suppressed_faults: AtomicUsize,
    observer_panics: Arc<AtomicUsize>,
    dropped: AtomicUsize,
}

impl Observers {
    pub fn new(list: Vec<Arc<dyn SdkObserver>>) -> Self {
        let lane = |observer| Lane {
            observer,
            channel: Arc::default(),
        };
        Self {
            lanes: list.into_iter().map(lane).collect(),
            limiter: Mutex::default(),
            fault_reports: AtomicUsize::new(0),
            suppressed_faults: AtomicUsize::new(0),
            observer_panics: Arc::default(),
            dropped: AtomicUsize::new(0),
        }
    }

    pub fn emit_fault(&self, fault: Fault, now_ms: u64) {
        if !lock(&self.limiter).allow(fault, now_ms) {
            self.suppressed_faults.fetch_add(1, Ordering::Relaxed);
            return;
        }
        self.fault_reports.fetch_add(1, Ordering::Relaxed);
        self.post(Notice::Fault(fault));
    }

    pub fn emit_lifecycle(&self, event: LifecycleEvent) {
        self.post(Notice::Lifecycle(event));
    }

    /// Times a stage until the result drops. Without observers it doesn't even read the clock.
    pub fn time<'a>(&'a self, stage: Stage, clock: &'a dyn Clock) -> Option<StageTimer<'a>> {
        (!self.lanes.is_empty()).then(|| StageTimer {
            observers: self,
            clock,
            span: match stage {
                Stage::Vm => "perigee.vm",
                Stage::Layout => "perigee.layout",
                Stage::Encode => "perigee.encode",
                Stage::Deliver => "perigee.deliver",
            },
            began: clock.monotonic_ms(),
        })
    }

    fn post(&self, notice: Notice) {
        for lane in &self.lanes {
            if lane.channel.push(notice) {
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
            self.start(lane);
        }
    }

    /// Starts the observer's thread with its first notice. A failed start is tried again with the
    /// next one.
    fn start(&self, lane: &Lane) {
        let mut waiting = lock(&lane.channel.waiting);
        if waiting.started {
            return;
        }
        let (observer, channel) = (lane.observer.clone(), lane.channel.clone());
        let panics = self.observer_panics.clone();
        let builder = thread::Builder::new().name("perigee-observer".to_owned());
        match builder.spawn(move || channel.run(&*observer, &panics)) {
            Ok(_) => waiting.started = true,
            Err(_) => tracing::error!("an sdk observer thread didn't start"),
        }
    }

    /// Waits until every observer has caught up, or until `limit` is over, which they share
    /// evenly. Only for callers that drive the engine themselves. The engine thread never waits
    /// for an observer.
    pub fn flush(&self, limit: Duration) {
        let lanes = u32::try_from(self.lanes.len()).unwrap_or(u32::MAX);
        let share = limit / lanes.max(1);
        for lane in &self.lanes {
            let waiting = lock(&lane.channel.waiting);
            let behind = |waiting: &mut Waiting| {
                waiting.started && (waiting.busy || !waiting.notices.is_empty())
            };
            drop(lane.channel.idle.wait_timeout_while(waiting, share, behind));
        }
    }

    pub fn stats(&self) -> ObserverStats {
        ObserverStats {
            fault_reports: self.fault_reports.load(Ordering::Relaxed),
            suppressed_faults: self.suppressed_faults.load(Ordering::Relaxed),
            observer_panics: self.observer_panics.load(Ordering::Relaxed),
            dropped: self.dropped.load(Ordering::Relaxed),
        }
    }
}

/// Reports how long a stage took. The clock counts whole milliseconds, so shorter ones report 0.
pub(crate) struct StageTimer<'a> {
    observers: &'a Observers,
    clock: &'a dyn Clock,
    span: &'static str,
    began: u64,
}

impl Drop for StageTimer<'_> {
    fn drop(&mut self) {
        let took = self.clock.monotonic_ms().saturating_sub(self.began);
        self.observers.post(Notice::Trace {
            span: self.span,
            duration_us: took.saturating_mul(1_000),
        });
    }
}

impl Drop for Observers {
    /// Each thread handles what still waits and ends by itself. Joining could wait forever.
    fn drop(&mut self) {
        for lane in &self.lanes {
            lock(&lane.channel.waiting).closed = true;
            lane.channel.ready.notify_one();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use perigee_types::SessionGen;

    #[test]
    fn a_full_queue_gives_up_timings_before_lifecycle_events() {
        let channel = Channel::default();
        let trace = Notice::Trace {
            span: "turn",
            duration_us: 1,
        };
        let event = Notice::Lifecycle(LifecycleEvent::SessionRetired {
            session: SessionGen(1),
        });
        assert!(!channel.push(trace));
        for _ in 1..MAX_WAITING {
            assert!(!channel.push(event));
        }
        assert!(channel.push(trace), "a timing finds no room");
        assert!(channel.push(event), "an event replaces the timing");
        assert!(channel.push(event), "nothing is left to replace");
        let waiting = lock(&channel.waiting);
        assert_eq!(waiting.notices.len(), MAX_WAITING);
        assert!((waiting.notices.iter()).all(|notice| matches!(notice, Notice::Lifecycle(_))));
    }
}
