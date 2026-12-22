//! Isolated dispatch to plugin-registered [`perigee_sdk::Observer`]s with bounded duplicate fault
//! reporting.
//!
//! Each observer has its own bounded queue and thread. One that panics, blocks or falls behind
//! loses its own notices, and never holds up the engine or another observer.
//!
//! Observers receive only safe IDs, fault codes, phases, names from the code and durations — never
//! dynamic user values or panic payloads.

use std::collections::{HashMap, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use perigee_sdk::{Interests, LifecycleEvent, Observer as SdkObserver, Origin, Samples, Span};
use perigee_types::error::{FaultCode, Phase};
use perigee_types::{Clock, Fault};

use crate::trace::Stage;

const FAULT_WINDOW_MS: u64 = 1_000;
const MAX_DUPLICATE_FAULTS_PER_WINDOW: usize = 8;
/// Notices that may wait for one observer. One turn that retires every queued session must fit.
const MAX_WAITING: usize = 1024;
/// Samples that may wait for one observer. Each can hold many stacks.
const MAX_WAITING_SAMPLES: usize = 32;
/// Spans that wake an observer before the turn ends, so that one long turn loses none.
const WAKE_AT: usize = 256;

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

/// Everything in it has a limit of its own, so counts bound the memory of a queue.
#[derive(Clone)]
enum Notice {
    Fault(Fault),
    Lifecycle(LifecycleEvent),
    Trace {
        span: &'static str,
        duration_us: u64,
        cpu_us: u64,
    },
    Span(Arc<Span>),
    Samples(Arc<(Origin, Samples)>),
}

impl Notice {
    /// Faults and lifecycle events matter more.
    fn is_measurement(&self) -> bool {
        !matches!(self, Self::Fault(_) | Self::Lifecycle(_))
    }
}

#[derive(Default)]
struct Waiting {
    notices: VecDeque<Notice>,
    samples: usize,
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
        let is_samples = matches!(notice, Notice::Samples(_));
        if is_samples && waiting.samples >= MAX_WAITING_SAMPLES {
            return true;
        }
        let full = waiting.notices.len() >= MAX_WAITING;
        if full {
            if notice.is_measurement() {
                return true;
            }
            let Some(at) = waiting.notices.iter().position(Notice::is_measurement) else {
                return true;
            };
            if let Some(Notice::Samples(_)) = waiting.notices.remove(at) {
                waiting.samples -= 1;
            }
        }
        waiting.samples += usize::from(is_samples);
        // Waking a thread costs far more than a span. The end of the turn does it for all.
        let can_wait = matches!(notice, Notice::Span(_)) && waiting.notices.len() < WAKE_AT;
        waiting.notices.push_back(notice);
        if !can_wait {
            self.ready.notify_one();
        }
        full
    }

    fn wake(&self) {
        if !lock(&self.waiting).notices.is_empty() {
            self.ready.notify_one();
        }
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
            if matches!(notice, Notice::Samples(_)) {
                waiting.samples -= 1;
            }
            drop(waiting);
            let call = AssertUnwindSafe(|| match notice {
                Notice::Fault(fault) => observer.on_fault(fault),
                Notice::Lifecycle(event) => observer.on_lifecycle(event),
                Notice::Span(span) => observer.on_span(&span),
                Notice::Samples(found) => observer.on_samples(&found.0, &found.1),
                Notice::Trace {
                    span,
                    duration_us,
                    cpu_us,
                } => observer.on_trace(span, duration_us, cpu_us),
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
    /// What it wanted when it was last asked.
    spans: AtomicBool,
    cpu: AtomicBool,
    samples: AtomicBool,
}

/// Fan-out hub for all [`perigee_sdk::Observer`]s registered on an engine.
pub(crate) struct Observers {
    lanes: Vec<Lane>,
    limiter: Mutex<FaultLimiter>,
    fault_reports: AtomicUsize,
    suppressed_faults: AtomicUsize,
    observer_panics: Arc<AtomicUsize>,
    dropped: AtomicUsize,
    clock: Arc<dyn Clock>,
}

impl Observers {
    pub fn new(list: Vec<Arc<dyn SdkObserver>>, clock: Arc<dyn Clock>) -> Self {
        let lane = |observer| Lane {
            observer,
            channel: Arc::default(),
            spans: AtomicBool::new(false),
            cpu: AtomicBool::new(false),
            samples: AtomicBool::new(false),
        };
        Self {
            clock,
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

    /// Asks every observer what it wants measured from now on.
    pub fn interests(&self) -> Interests {
        self.lanes.iter().fold(Interests::NONE, |all, lane| {
            let asked = catch_unwind(AssertUnwindSafe(|| lane.observer.interests()));
            let wants = asked.unwrap_or_else(|_| {
                self.observer_panics.fetch_add(1, Ordering::Relaxed);
                tracing::error!("an sdk observer panicked");
                Interests::NONE
            });
            lane.spans.store(wants.spans, Ordering::Relaxed);
            lane.cpu.store(wants.cpu, Ordering::Relaxed);
            (lane.samples).store(wants.samples.is_some(), Ordering::Relaxed);
            all.or(wants)
        })
    }

    pub fn wants_spans(&self) -> bool {
        (self.lanes.iter()).any(|lane| lane.spans.load(Ordering::Relaxed))
    }

    pub fn now_us(&self) -> u64 {
        self.clock.monotonic_us()
    }

    /// CPU time of the calling thread, if somebody wants it for spans.
    pub fn cpu_us(&self) -> Option<u64> {
        let wanted = (self.lanes.iter()).any(|lane| lane.cpu.load(Ordering::Relaxed));
        wanted.then(|| self.clock.thread_cpu_us())
    }

    pub fn emit_span(&self, span: Span) {
        let notice = Notice::Span(Arc::new(span));
        self.post_to(&notice, |lane| lane.spans.load(Ordering::Relaxed));
    }

    /// Hands over the spans of a turn.
    pub fn wake(&self) {
        for lane in &self.lanes {
            lane.channel.wake();
        }
    }

    pub fn emit_samples(&self, origin: &Origin, samples: Samples) {
        let notice = Notice::Samples(Arc::new((origin.clone(), samples)));
        self.post_to(&notice, |lane| lane.samples.load(Ordering::Relaxed));
    }

    /// Times a stage until the result drops. Without observers it doesn't even read the clock.
    pub fn time(&self, stage: Stage) -> Option<StageTimer<'_>> {
        (!self.lanes.is_empty()).then(|| StageTimer {
            observers: self,
            span: match stage {
                Stage::Vm => "perigee.vm",
                Stage::Layout => "perigee.layout",
                Stage::Encode => "perigee.encode",
                Stage::Deliver => "perigee.deliver",
            },
            began: self.now_us(),
            began_cpu: self.clock.thread_cpu_us(),
        })
    }

    fn post(&self, notice: Notice) {
        self.post_to(&notice, |_| true);
    }

    fn post_to(&self, notice: &Notice, wanted: impl Fn(&Lane) -> bool) {
        for lane in self.lanes.iter().filter(|lane| wanted(lane)) {
            if lane.channel.push(notice.clone()) {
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
            lane.channel.wake();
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

/// Reports how long a stage took.
pub(crate) struct StageTimer<'a> {
    observers: &'a Observers,
    span: &'static str,
    began: u64,
    began_cpu: u64,
}

impl Drop for StageTimer<'_> {
    fn drop(&mut self) {
        let cpu_us = (self.observers.clock.thread_cpu_us()).saturating_sub(self.began_cpu);
        let duration_us = self.observers.now_us().saturating_sub(self.began);
        self.observers.post(Notice::Trace {
            span: self.span,
            duration_us,
            cpu_us: cpu_us.min(duration_us),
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
            cpu_us: 1,
        };
        let event = Notice::Lifecycle(LifecycleEvent::SessionRetired {
            session: SessionGen(1),
        });
        assert!(!channel.push(trace.clone()));
        for _ in 1..MAX_WAITING {
            assert!(!channel.push(event.clone()));
        }
        assert!(channel.push(trace), "a timing finds no room");
        assert!(channel.push(event.clone()), "an event replaces the timing");
        assert!(channel.push(event), "nothing is left to replace");
        let waiting = lock(&channel.waiting);
        assert_eq!(waiting.notices.len(), MAX_WAITING);
        assert!((waiting.notices.iter()).all(|notice| matches!(notice, Notice::Lifecycle(_))));
    }

    #[test]
    fn few_samples_wait_and_events_replace_them_too() {
        let channel = Channel::default();
        let origin = Origin {
            pack: "@test/app".into(),
            context: perigee_types::ContextGen(1),
        };
        let samples = Notice::Samples(Arc::new((origin, Samples::default())));
        let event = Notice::Lifecycle(LifecycleEvent::SessionRetired {
            session: SessionGen(1),
        });
        for _ in 0..MAX_WAITING_SAMPLES {
            assert!(!channel.push(samples.clone()));
        }
        assert!(channel.push(samples.clone()));
        for _ in MAX_WAITING_SAMPLES..MAX_WAITING {
            assert!(!channel.push(event.clone()));
        }
        assert!(channel.push(event));
        assert_eq!(lock(&channel.waiting).samples, MAX_WAITING_SAMPLES - 1);
    }

    #[test]
    fn spans_arrive_with_the_end_of_the_turn_and_a_panic_wants_nothing() {
        struct Eager(std::sync::mpsc::Sender<u64>);
        impl SdkObserver for Eager {
            fn id(&self) -> &str {
                "@test/eager"
            }
            fn interests(&self) -> Interests {
                Interests {
                    spans: true,
                    cpu: false,
                    samples: None,
                }
            }
            fn on_span(&self, span: &Span) {
                self.0.send(span.run_us).unwrap();
            }
        }
        struct Broken;
        impl SdkObserver for Broken {
            fn id(&self) -> &str {
                "@test/broken"
            }
            fn interests(&self) -> Interests {
                panic!("on purpose")
            }
            fn on_span(&self, _: &Span) {
                unreachable!("it never asked")
            }
        }
        let (send, seen) = std::sync::mpsc::channel();
        let clock = Arc::new(crate::SystemClock::new());
        let observers = Observers::new(vec![Arc::new(Broken), Arc::new(Eager(send))], clock);
        assert!(observers.interests().spans);
        assert_eq!(observers.stats().observer_panics, 1);
        for run_us in 0..3 {
            observers.emit_span(Span {
                origin: Origin {
                    pack: "app".into(),
                    context: perigee_types::ContextGen(1),
                },
                kind: perigee_sdk::SpanKind::Event,
                name: "press".into(),
                started_us: 0,
                run_us,
                cpu_us: None,
                wait_us: 0,
                fault: None,
            });
        }
        observers.wake();
        let limit = Duration::from_secs(20);
        let all: Vec<_> = (0..3).map(|_| seen.recv_timeout(limit).unwrap()).collect();
        assert_eq!(all, [0, 1, 2]);
        assert_eq!(observers.stats().observer_panics, 1);
    }
}
