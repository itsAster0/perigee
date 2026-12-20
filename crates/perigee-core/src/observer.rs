//! Fault-isolated dispatch to plugin-registered [`perigee_sdk::Observer`]s with bounded
//! duplicate fault reporting.
//!
//! Observers receive only safe IDs, fault codes, phases and span durations — never dynamic user
//! values or panic payloads.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use perigee_sdk::{LifecycleEvent, Observer as SdkObserver};
use perigee_types::Fault;
use perigee_types::error::{FaultCode, Phase};

const FAULT_WINDOW_MS: u64 = 1_000;
const MAX_DUPLICATE_FAULTS_PER_WINDOW: usize = 8;

/// Accounting counters for diagnostic observers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ObserverStats {
    pub fault_reports: usize,
    pub suppressed_faults: usize,
    pub observer_panics: usize,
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

/// Fan-out hub for all [`perigee_sdk::Observer`]s registered on an engine.
pub(crate) struct Observers {
    list: Vec<Arc<dyn SdkObserver>>,
    limiter: Mutex<FaultLimiter>,
    fault_reports: AtomicUsize,
    suppressed_faults: AtomicUsize,
    observer_panics: AtomicUsize,
}

impl Observers {
    pub fn new(list: Vec<Arc<dyn SdkObserver>>) -> Self {
        Self {
            list,
            limiter: Mutex::default(),
            fault_reports: AtomicUsize::new(0),
            suppressed_faults: AtomicUsize::new(0),
            observer_panics: AtomicUsize::new(0),
        }
    }

    pub fn emit_fault(&self, fault: Fault, now_ms: u64) {
        let allowed = self
            .limiter
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .allow(fault, now_ms);
        if !allowed {
            self.suppressed_faults.fetch_add(1, Ordering::Relaxed);
            return;
        }
        self.fault_reports.fetch_add(1, Ordering::Relaxed);
        for observer in &self.list {
            let call = AssertUnwindSafe(|| observer.on_fault(fault));
            if catch_unwind(call).is_err() {
                self.observer_panics.fetch_add(1, Ordering::Relaxed);
                tracing::error!("an sdk observer panicked in on_fault");
            }
        }
    }

    pub fn emit_lifecycle(&self, event: LifecycleEvent) {
        for observer in &self.list {
            let call = AssertUnwindSafe(|| observer.on_lifecycle(event));
            if catch_unwind(call).is_err() {
                self.observer_panics.fetch_add(1, Ordering::Relaxed);
                tracing::error!("an sdk observer panicked in on_lifecycle");
            }
        }
    }

    #[allow(dead_code, reason = "used by instrumented trace spans")]
    pub fn emit_trace(&self, span: &str, duration_us: u64) {
        for observer in &self.list {
            let call = AssertUnwindSafe(|| observer.on_trace(span, duration_us));
            if catch_unwind(call).is_err() {
                self.observer_panics.fetch_add(1, Ordering::Relaxed);
                tracing::error!("an sdk observer panicked in on_trace");
            }
        }
    }

    pub fn stats(&self) -> ObserverStats {
        ObserverStats {
            fault_reports: self.fault_reports.load(Ordering::Relaxed),
            suppressed_faults: self.suppressed_faults.load(Ordering::Relaxed),
            observer_panics: self.observer_panics.load(Ordering::Relaxed),
        }
    }
}
