//! Times what a module call costs, from the call to its delivery.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use perigee_sdk::limits::Limits;
use perigee_sdk::{Interests, Origin, Span, SpanKind};
use perigee_types::error::FaultCode;
use perigee_types::{Clock, OpId};
use perigee_vm::{ScriptSpan, ScriptVm};

use crate::modules::ModuleHost;
use crate::observer::Observers;

/// When a worker ran the job of a call. 0 until then.
#[derive(Debug, Default)]
pub(crate) struct JobTiming {
    began_us: AtomicU64,
    ended_us: AtomicU64,
    cpu_us: AtomicU64,
}

impl JobTiming {
    pub fn run<T>(&self, clock: &dyn Clock, job: impl FnOnce() -> T) -> T {
        self.began_us
            .store(clock.monotonic_us().max(1), Ordering::Relaxed);
        let cpu = clock.thread_cpu_us();
        let result = job();
        let cpu = clock.thread_cpu_us().saturating_sub(cpu);
        self.cpu_us.store(cpu, Ordering::Relaxed);
        self.ended_us
            .store(clock.monotonic_us().max(1), Ordering::Relaxed);
        result
    }

    /// A job that still runs counts up to `now`.
    fn run_us(&self, now: u64) -> u64 {
        match self.began_us.load(Ordering::Relaxed) {
            0 => 0,
            began => match self.ended_us.load(Ordering::Relaxed) {
                0 => now.saturating_sub(began),
                ended => ended.saturating_sub(began),
            },
        }
    }
}

/// A module call that is being measured. Dropping it means that nobody waits for it any more.
pub(crate) struct CallSpan {
    observers: Arc<Observers>,
    origin: Origin,
    name: Arc<str>,
    started_us: u64,
    started_cpu: Option<u64>,
    /// How long the engine thread was in the call and how much CPU time it used, once it has
    /// returned with a pending result.
    engine: Option<(u64, Option<u64>)>,
    job: Arc<JobTiming>,
    reported: bool,
}

impl CallSpan {
    /// `None` if nobody asked, or if the script named something that isn't registered.
    pub fn start(
        observers: &Arc<Observers>,
        modules: &ModuleHost,
        module: &str,
        op: OpId,
    ) -> Option<Self> {
        if !observers.wants_spans() {
            return None;
        }
        let name = modules.op_name(module, op)?;
        Some(Self {
            observers: observers.clone(),
            origin: modules.origin().clone(),
            name: name.into(),
            started_us: observers.now_us(),
            started_cpu: observers.cpu_us(),
            engine: None,
            job: Arc::default(),
            reported: false,
        })
    }

    pub fn job(&self) -> Arc<JobTiming> {
        self.job.clone()
    }

    /// The engine thread goes on while the call is pending.
    pub fn pending(mut self) -> Self {
        self.engine = Some(self.passed());
        self
    }

    /// Since the start, on the engine thread.
    fn passed(&self) -> (u64, Option<u64>) {
        let cpu = (self.started_cpu.zip(self.observers.cpu_us())).map(|(a, b)| b.saturating_sub(a));
        let us = self.observers.now_us().saturating_sub(self.started_us);
        (us, cpu)
    }

    pub fn finish(mut self, fault: Option<FaultCode>) {
        self.report(fault);
    }

    fn report(&mut self, fault: Option<FaultCode>) {
        if std::mem::replace(&mut self.reported, true) {
            return;
        }
        let now = self.observers.now_us();
        let total = now.saturating_sub(self.started_us);
        let (run_us, cpu_us) = match self.engine {
            None => (total, self.passed().1),
            Some((us, cpu)) => (
                us.saturating_add(self.job.run_us(now)).min(total),
                cpu.map(|cpu| cpu.saturating_add(self.job.cpu_us.load(Ordering::Relaxed))),
            ),
        };
        self.observers.emit_span(Span {
            origin: self.origin.clone(),
            kind: SpanKind::Module,
            name: self.name.clone(),
            started_us: self.started_us,
            run_us,
            cpu_us: cpu_us.map(|cpu| cpu.min(run_us)),
            wait_us: total - run_us,
            fault,
        });
    }
}

impl Drop for CallSpan {
    fn drop(&mut self) {
        self.report(Some(FaultCode::Cancelled));
    }
}

/// What a context was told last. Before each turn it hears of changes, which costs one look at
/// the limits and one at each observer.
#[derive(Debug, Default)]
pub(crate) struct Settings {
    turns: u64,
    interests: Interests,
}

impl Settings {
    /// For a new context, which was created with the limits of `turns`.
    pub fn first(turns: u64, observers: &Observers, vm: &mut dyn ScriptVm) -> Self {
        let interests = observers.interests();
        if interests != Interests::NONE {
            vm.measure(interests);
        }
        Self { turns, interests }
    }

    pub fn follow(&mut self, limits: &Limits, observers: &Observers, vm: &mut dyn ScriptVm) {
        // Read first, so that a change in between is seen again next time.
        let turns = limits.live_turns.revision();
        if turns != self.turns {
            self.turns = turns;
            let times = limits.turn_times();
            vm.limit_turns(times.turn_ms, times.turn_elapsed_ms);
        }
        let interests = observers.interests();
        if interests != self.interests {
            self.interests = interests;
            vm.measure(interests);
        }
    }
}

/// Reports what the script runtime measured.
pub(crate) fn script_span(observers: &Observers, origin: &Origin, span: ScriptSpan) {
    let total = observers.now_us().saturating_sub(span.started_us);
    let wait_us = span.wait_us.min(total);
    let run_us = total - wait_us;
    observers.emit_span(Span {
        origin: origin.clone(),
        kind: span.kind,
        name: span.name.into(),
        started_us: span.started_us,
        run_us,
        cpu_us: span.cpu_us.map(|cpu| cpu.min(run_us)),
        wait_us,
        fault: span.fault,
    });
}
