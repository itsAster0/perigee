//! Finds out what an app spends its time on, also on the devices of its users.
//!
//! The engine measures and hands the numbers to its observer thread. Everything else happens
//! there: this plugin adds them up, keeps them on the device and gives packs a summary. Nothing
//! leaves the device unless a pack with the `insights.manage` grant sends it.
#![forbid(unsafe_code)]

mod histogram;
mod live;
#[rustfmt::skip]
#[path = "../generated/rust/modules.rs"]
pub mod modules;
mod report;
mod settings;
mod store;

pub use histogram::Histogram;
pub use report::{FrameReport, FunctionReport, Report, SpanReport, Timing};
pub use settings::{InvalidSetting, SETTINGS, Settings};

use live::Live;
use modules::{InsightsAdapter, InsightsModule, Pending, insights::*};
use perigee_sdk::{
    Call, ContextScope, Interests, Module, ModuleFactory, Observer, Origin, Plugin, PluginError,
    Registrar, SDK_VERSION, Samples, Span, SpanKind,
};
use perigee_types::{Clock, Fault, ModuleFault, ModuleSpec, VersionRange};
use std::collections::BTreeMap;
use std::hash::{BuildHasher, RandomState};
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use store::{MAX_REPORT_BYTES, Store};

/// Entries in each list of a summary.
const DEFAULT_LIMIT: usize = 50;
const MAX_LIMIT: usize = 200;

/// The measurements of this process. Clones share them.
#[derive(Clone)]
pub struct Insights(Arc<Shared>);

struct Shared {
    clock: Arc<dyn Clock>,
    /// The host's own, for a setting that is taken back.
    base: Settings,
    settings: Mutex<Settings>,
    labels: BTreeMap<String, String>,
    store: Store,
    /// Held while files change, never by the engine thread.
    files: Mutex<()>,
    /// Held for moments only. Whoever needs more takes `files`, `settings` and `live` in this order.
    live: Mutex<Live>,
    /// What the user said.
    allowed: AtomicBool,
    /// What chance or the host said about details: this run has them if it is below the rate.
    luck: Mutex<f64>,
    /// The engine asks before every turn, so the answers are ready. `enabled` changes while `live`
    /// is held.
    enabled: AtomicBool,
    detailed: AtomicBool,
    spans: AtomicBool,
    interval_us: AtomicU64,
    save_every_ms: AtomicU64,
    saved_at_ms: AtomicU64,
}

pub struct InsightsBuilder {
    clock: Arc<dyn Clock>,
    dir: PathBuf,
    base: Settings,
    settings: Settings,
    labels: BTreeMap<String, String>,
    detailed: Option<bool>,
}

impl InsightsBuilder {
    /// Replaces the defaults. Call it before [`tuned`](Self::tuned).
    pub fn settings(mut self, settings: Settings) -> Self {
        self.base = settings.clone();
        self.settings = settings;
        self
    }

    /// Applies settings by name, as a tuning store or a build has them. One that doesn't fit is
    /// logged and left out, so an old value can't stop the app.
    pub fn tuned(mut self, values: &BTreeMap<String, f64>) -> Self {
        for (name, value) in values {
            if let Err(error) = self.settings.set(name, *value) {
                tracing::warn!(target: "perigee.insights", "{error}");
            }
        }
        self
    }

    /// Goes into each report, such as the app's version or the device's model. Don't name the
    /// user or the device itself.
    pub fn label(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.labels.insert(name.into(), value.into());
        self
    }

    /// Decides instead of chance whether this run gets details.
    pub fn detailed(mut self, detailed: bool) -> Self {
        self.detailed = Some(detailed);
        self
    }

    /// Reads the user's choice and closes the report of the last run. If the folder can't be read
    /// it measures nothing, since the user may have said no.
    pub fn open(self) -> Insights {
        let store = Store::new(self.dir, self.settings.max_reports);
        let allowed = store.open().unwrap_or_else(|error| {
            tracing::warn!(target: "perigee.insights", "can't open the folder: {}", error.kind());
            false
        });
        let live = new_live(&*self.clock, &self.settings);
        let insights = Insights(Arc::new(Shared {
            saved_at_ms: AtomicU64::new(self.clock.monotonic_ms()),
            clock: self.clock,
            labels: self.labels,
            store,
            files: Mutex::default(),
            live: Mutex::new(live),
            allowed: AtomicBool::new(allowed),
            luck: Mutex::new(self.detailed.map_or_else(chance, luck)),
            enabled: AtomicBool::default(),
            detailed: AtomicBool::default(),
            spans: AtomicBool::default(),
            interval_us: AtomicU64::default(),
            save_every_ms: AtomicU64::default(),
            base: self.base,
            settings: Mutex::new(self.settings.clone()),
        }));
        insights.apply(&self.settings);
        insights
    }
}

impl Insights {
    /// `dir` is a folder of the app that nothing else uses. `debug` is what the engine's
    /// configuration has: a debug build gets details in every run.
    pub fn builder(clock: Arc<dyn Clock>, dir: impl Into<PathBuf>, debug: bool) -> InsightsBuilder {
        InsightsBuilder {
            clock,
            dir: dir.into(),
            base: Settings::new(debug),
            settings: Settings::new(debug),
            labels: BTreeMap::new(),
            detailed: None,
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.0.enabled.load(Ordering::Relaxed)
    }

    pub fn is_detailed(&self) -> bool {
        self.0.detailed.load(Ordering::Relaxed)
    }

    /// Decides for this run, whatever the rate is. For a developer screen of the host.
    pub fn set_detailed(&self, detailed: bool) {
        *lock(&self.0.luck) = luck(detailed);
        self.0.detailed.store(detailed, Ordering::Relaxed);
    }

    /// Changes one setting at once, or goes back to the host's own with `None`. A higher
    /// `detail_rate` can add details to a run that had none. Returns whether it counts already:
    /// not if there is no such setting or its range doesn't allow the number.
    pub fn tune(&self, name: &str, value: Option<f64>) -> bool {
        let mut settings = lock(&self.0.settings);
        let changed = match value {
            Some(value) => settings.set(name, value).is_ok(),
            None => settings.copy(name, &self.0.base),
        };
        if changed {
            self.apply(&settings);
        }
        changed
    }

    fn apply(&self, settings: &Settings) {
        let shared = &*self.0;
        let detailed = *lock(&shared.luck) < settings.detail_rate;
        let mut live = lock(&shared.live);
        live.slow_us = micros(settings.slow);
        let allowed = shared.allowed.load(Ordering::Relaxed);
        (shared.enabled).store(allowed && settings.enabled, Ordering::Relaxed);
        shared.detailed.store(detailed, Ordering::Relaxed);
        shared.spans.store(settings.spans, Ordering::Relaxed);
        (shared.interval_us).store(micros(settings.sample_interval), Ordering::Relaxed);
        (shared.save_every_ms).store(micros(settings.save_every) / 1_000, Ordering::Relaxed);
        (shared.store.max_reports).store(settings.max_reports, Ordering::Relaxed);
    }

    /// The user's choice, kept across starts. `false` also deletes everything collected. Writes
    /// files, so don't call it on the main thread.
    pub fn set_enabled(&self, enabled: bool) -> io::Result<()> {
        let shared = &*self.0;
        let _files = lock(&shared.files);
        {
            let settings = lock(&shared.settings);
            shared.allowed.store(enabled, Ordering::Relaxed);
            self.apply(&settings);
            if !enabled {
                *lock(&shared.live) = new_live(&*shared.clock, &settings);
            }
        }
        shared.store.allow(enabled)
    }

    /// How long frames took, as the platform measured them, and how many it left out.
    pub fn record_frames(&self, durations_us: &[u64], missed: u64) {
        self.with_live(|live| live.frames(durations_us, missed));
    }

    /// What this run took so far.
    pub fn report(&self) -> Report {
        lock(&self.0.live).report(&self.0.labels, self.is_detailed())
    }

    /// Writes the current report. The host calls it when the app goes to the background, since
    /// the system may end the process there. Not for the main thread.
    pub fn save(&self) -> io::Result<()> {
        let shared = &*self.0;
        let _files = lock(&shared.files);
        (shared.saved_at_ms).store(shared.clock.monotonic_ms(), Ordering::Relaxed);
        match self.current() {
            Some((id, bytes)) => shared.store.save(&id, &bytes),
            None => Ok(()),
        }
    }

    /// Closes the current report and lists all that wait, oldest first. Not for the main thread.
    pub fn collect(&self) -> io::Result<Vec<String>> {
        let shared = &*self.0;
        let _files = lock(&shared.files);
        if let Some((id, bytes)) = self.current() {
            shared.store.finish(&id, &bytes)?;
            let settings = lock(&shared.settings);
            // Whatever came since is lost with it, which is a moment's worth.
            *lock(&shared.live) = new_live(&*shared.clock, &settings);
        }
        shared.store.list()
    }

    /// The JSON text of a report that `collect` listed. [`Report::from_json`] reads it.
    pub fn read(&self, id: &str) -> io::Result<Option<String>> {
        let _files = lock(&self.0.files);
        self.0.store.read(id)
    }

    pub fn discard(&self, id: &str) -> io::Result<()> {
        let _files = lock(&self.0.files);
        self.0.store.discard(id)
    }

    /// The current report as JSON, unless there is nothing in it. `files` is held.
    fn current(&self) -> Option<(String, Vec<u8>)> {
        if !self.is_enabled() || lock(&self.0.live).is_empty() {
            return None;
        }
        let mut report = self.report();
        loop {
            let bytes = serde_json::to_vec(&report).ok()?;
            if bytes.len() <= MAX_REPORT_BYTES {
                return Some((report.id, bytes));
            }
            // The cheapest go first.
            if report.stacks.is_empty() && report.spans.len() < 2 && report.functions.len() < 2 {
                return None;
            }
            report.stacks.clear();
            report.spans.truncate(report.spans.len().div_ceil(2));
            report
                .functions
                .truncate(report.functions.len().div_ceil(2));
        }
    }

    fn with_live(&self, change: impl FnOnce(&mut Live)) {
        let mut live = lock(&self.0.live);
        if self.is_enabled() {
            change(&mut live);
        }
    }

    /// On the observer thread, so a slow disk holds up nobody.
    fn observe(&self, change: impl FnOnce(&mut Live)) {
        self.with_live(change);
        let every = self.0.save_every_ms.load(Ordering::Relaxed);
        let now = self.0.clock.monotonic_ms();
        if self.is_enabled()
            && now.saturating_sub(self.0.saved_at_ms.load(Ordering::Relaxed)) >= every
        {
            self.save_or_warn();
        }
    }

    fn save_or_warn(&self) {
        if let Err(error) = self.save() {
            tracing::warn!(target: "perigee.insights", "can't save: {}", error.kind());
        }
    }
}

impl Observer for Insights {
    fn id(&self) -> &str {
        "@perigee/insights"
    }
    fn interests(&self) -> Interests {
        if !self.is_enabled() {
            return Interests::NONE;
        }
        Interests {
            spans: self.0.spans.load(Ordering::Relaxed),
            cpu: self.is_detailed(),
            samples: (self.is_detailed())
                .then(|| Duration::from_micros(self.0.interval_us.load(Ordering::Relaxed))),
        }
    }
    fn on_fault(&self, fault: Fault) {
        let mut is_new = false;
        self.observe(|live| is_new = live.fault(fault));
        // The app may not live until the next save. There are few kinds, so an app that fails over
        // and over doesn't write each time.
        if is_new {
            self.save_or_warn();
        }
    }
    fn on_trace(&self, stage: &str, duration_us: u64, cpu_us: u64) {
        self.observe(|live| live.stage(stage, duration_us, cpu_us));
    }
    fn on_span(&self, span: &Span) {
        let detailed = self.is_detailed();
        self.observe(|live| live.span(span, detailed));
    }
    fn on_samples(&self, origin: &Origin, samples: &Samples) {
        self.observe(|live| live.samples(origin, samples));
    }
}

fn new_live(clock: &dyn Clock, settings: &Settings) -> Live {
    let started_ms = clock.wall_ms();
    let random = RandomState::new().hash_one(0u8) as u32;
    // Sorts by time, and says nothing about the device.
    let id = format!("{:012x}-{random:08x}", started_ms.max(0));
    Live::new(id, started_ms, micros(settings.slow))
}

fn micros(time: Duration) -> u64 {
    u64::try_from(time.as_micros()).unwrap_or(u64::MAX)
}

/// Luck that decides for every rate.
fn luck(detailed: bool) -> f64 {
    if detailed { -1.0 } else { 2.0 }
}

/// From 0 up to 1. `RandomState` starts from the system's randomness.
fn chance() -> f64 {
    (RandomState::new().hash_one(1u8) >> 11) as f64 / (1u64 << 53) as f64
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone)]
pub struct InsightsPlugin(Insights);

impl InsightsPlugin {
    pub fn new(insights: Insights) -> Self {
        Self(insights)
    }
}

impl Plugin for InsightsPlugin {
    fn id(&self) -> &'static str {
        "@perigee/insights"
    }
    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }
    fn register(&self, r: &mut Registrar) -> Result<(), PluginError> {
        r.module(Arc::new(Factory(spec(), self.0.clone())));
        r.observer(Arc::new(self.0.clone()));
        r.script(SCRIPT);
        Ok(())
    }
}

struct Factory(ModuleSpec, Insights);

impl ModuleFactory for Factory {
    fn spec(&self) -> &ModuleSpec {
        &self.0
    }
    fn open(&self, _: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(InsightsAdapter(Instance(self.1.clone()))))
    }
}

struct Instance(Insights);

impl Instance {
    /// File work runs on a worker.
    fn files<T: modules::ModuleValue + 'static>(
        &self,
        work: impl FnOnce(&Insights) -> io::Result<T> + Send + 'static,
    ) -> Result<Pending<T>, ModuleFault> {
        let insights = self.0.clone();
        Ok(Pending::worker(move |_| {
            work(&insights).map_err(|error| {
                tracing::warn!(target: "perigee.insights", "storage failed: {}", error.kind());
                ModuleFault::internal("insights: storage failed")
            })
        }))
    }
}

impl InsightsModule for Instance {
    fn status(&mut self, _: &mut Call<'_>, _: ()) -> Result<StatusResult, ModuleFault> {
        Ok(StatusResult {
            enabled: self.0.is_enabled(),
            detailed: self.0.is_detailed(),
        })
    }

    fn summary(
        &mut self,
        _: &mut Call<'_>,
        args: SummaryArgs,
    ) -> Result<SummaryResult, ModuleFault> {
        let limit = match args.limit {
            None => DEFAULT_LIMIT,
            Some(limit @ 1..) => usize::try_from(limit).unwrap_or(MAX_LIMIT).min(MAX_LIMIT),
            Some(_) => {
                return Err(ModuleFault::invalid_argument(
                    "insights.summary: limit must be at least 1",
                ));
            }
        };
        let report = self.0.report();
        let percent = |pack: &String, count: u64| {
            let all = report.samples.get(pack).copied().unwrap_or(0).max(1);
            (count as f64 * 1000.0 / all as f64).round() / 10.0
        };
        let mut stages: Vec<_> = report.stages.iter().collect();
        stages.sort_by_key(|(_, timing)| std::cmp::Reverse(timing.time.total_us));
        Ok(SummaryResult {
            stages: (stages.into_iter().take(limit))
                .map(|(name, timing)| SummaryResultStages {
                    name: name.clone(),
                    count: int(timing.time.count),
                    slow: int(timing.slow),
                    total_ms: ms(timing.time.total_us),
                    p50_ms: ms(timing.time.percentile_us(0.5)),
                    p95_ms: ms(timing.time.percentile_us(0.95)),
                    max_ms: ms(timing.time.max_us),
                    cpu_ms: ms(timing.cpu.total_us),
                    cpu_p95_ms: ms(timing.cpu.percentile_us(0.95)),
                    cpu_max_ms: ms(timing.cpu.max_us),
                    blocked_ms: ms(timing.blocked_us),
                })
                .collect(),
            spans: (report.spans.iter().take(limit))
                .map(|span| SummaryResultSpans {
                    pack: span.pack.clone(),
                    kind: match SpanKind::named(&span.kind) {
                        Some(SpanKind::Build) => SummaryResultSpansKind::Build,
                        Some(SpanKind::Event) => SummaryResultSpansKind::Event,
                        Some(SpanKind::Effect) => SummaryResultSpansKind::Effect,
                        Some(SpanKind::Task) => SummaryResultSpansKind::Task,
                        Some(SpanKind::Subscription) => SummaryResultSpansKind::Subscription,
                        Some(SpanKind::Turn) => SummaryResultSpansKind::Turn,
                        Some(SpanKind::Module) => SummaryResultSpansKind::Module,
                        Some(SpanKind::Custom) | None => SummaryResultSpansKind::Custom,
                    },
                    name: span.name.clone(),
                    count: int(span.run.time.count),
                    failed: int(span.failed),
                    slow: int(span.run.slow),
                    total_ms: ms(span.run.time.total_us),
                    p50_ms: ms(span.run.time.percentile_us(0.5)),
                    p95_ms: ms(span.run.time.percentile_us(0.95)),
                    max_ms: ms(span.run.time.max_us),
                    cpu_ms: ms(span.run.cpu.total_us),
                    cpu_p95_ms: ms(span.run.cpu.percentile_us(0.95)),
                    cpu_max_ms: ms(span.run.cpu.max_us),
                    blocked_ms: ms(span.run.blocked_us),
                    wait_ms: ms(span.wait.total_us),
                    wait_p95_ms: ms(span.wait.percentile_us(0.95)),
                })
                .collect(),
            functions: (report.functions.iter().take(limit))
                .map(|found| SummaryResultFunctions {
                    pack: found.pack.clone(),
                    name: found.name.clone(),
                    self_percent: percent(&found.pack, found.own),
                    total_percent: percent(&found.pack, found.total),
                })
                .collect(),
            frames: SummaryResultFrames {
                count: int(report.frames.time.count),
                missed: int(report.frames.missed),
                frozen: int(report.frames.frozen),
                p95_ms: ms(report.frames.time.percentile_us(0.95)),
                max_ms: ms(report.frames.time.max_us),
            },
            faults: (report.faults.iter())
                .map(|(name, count)| (name.clone(), int(*count)))
                .collect(),
        })
    }

    fn timeline(
        &mut self,
        _: &mut Call<'_>,
        _: (),
    ) -> Result<Vec<TimelineResultItem>, ModuleFault> {
        let live = lock(&self.0.0.live);
        let spans = live.timeline.iter().map(|span| TimelineResultItem {
            pack: span.origin.pack.to_string(),
            kind: match span.kind {
                SpanKind::Build => TimelineResultItemKind::Build,
                SpanKind::Event => TimelineResultItemKind::Event,
                SpanKind::Effect => TimelineResultItemKind::Effect,
                SpanKind::Task => TimelineResultItemKind::Task,
                SpanKind::Subscription => TimelineResultItemKind::Subscription,
                SpanKind::Turn => TimelineResultItemKind::Turn,
                SpanKind::Module => TimelineResultItemKind::Module,
                SpanKind::Custom => TimelineResultItemKind::Custom,
            },
            name: span.name.to_string(),
            at_ms: ms(span.started_us),
            run_ms: ms(span.run_us),
            cpu_ms: span.cpu_us.map(ms),
            wait_ms: ms(span.wait_us),
            fault: span.fault.map(|code| code.name().to_owned()),
        });
        Ok(spans.collect())
    }

    fn set_enabled(
        &mut self,
        _: &mut Call<'_>,
        args: SetEnabledArgs,
    ) -> Result<Pending<()>, ModuleFault> {
        self.files(move |insights| insights.set_enabled(args.enabled))
    }

    fn collect(&mut self, _: &mut Call<'_>, _: ()) -> Result<Pending<Vec<String>>, ModuleFault> {
        self.files(Insights::collect)
    }

    fn report(
        &mut self,
        _: &mut Call<'_>,
        args: ReportArgs,
    ) -> Result<Pending<Option<String>>, ModuleFault> {
        self.files(move |insights| insights.read(&args.id))
    }

    fn discard(&mut self, _: &mut Call<'_>, args: DiscardArgs) -> Result<Pending<()>, ModuleFault> {
        self.files(move |insights| insights.discard(&args.id))
    }
}

fn ms(us: u64) -> f64 {
    us as f64 / 1000.0
}

/// The largest that Luau can count to.
fn int(count: u64) -> i64 {
    count.min((1 << 53) - 1) as i64
}
