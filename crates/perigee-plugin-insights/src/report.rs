use crate::Histogram;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// What one run of the app took. It holds names from the code, numbers and the labels that the
/// host chose, and never what a user entered or saw.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Report {
    /// The format, now 1.
    pub version: u32,
    pub id: String,
    /// The device's clock when the run or this part of it began.
    pub started_ms: i64,
    pub labels: BTreeMap<String, String>,
    /// How many reports were merged into this one, and how many of them have details.
    pub reports: u64,
    pub detailed: u64,
    /// `perigee.vm`, `perigee.layout`, `perigee.encode` and `perigee.deliver`, by name.
    pub stages: BTreeMap<String, Timing>,
    pub spans: Vec<SpanReport>,
    pub frames: FrameReport,
    /// How often scripts failed, by code and phase, such as `limit/event`.
    pub faults: BTreeMap<String, u64>,
    /// Only with details.
    pub functions: Vec<FunctionReport>,
    /// Only with details: `pack;outermost;...;innermost` and how often it was found. This is the
    /// folded format that flame graph tools read.
    pub stacks: BTreeMap<String, u64>,
    /// How many looks at running Lua are behind `functions`, by pack.
    pub samples: BTreeMap<String, u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Timing {
    pub time: Histogram,
    /// The CPU time in it, which is what the limits of a turn count. The rest of `time` went to a
    /// disk, a network, a lock or other threads. Spans have it only in runs with details, so there
    /// may be fewer entries than in `time`.
    #[serde(default)]
    pub cpu: Histogram,
    /// That rest, summed over the entries that have a CPU time.
    #[serde(default)]
    pub blocked_us: u64,
    pub slow: u64,
}

impl Timing {
    pub(crate) fn add(&mut self, us: u64, cpu_us: Option<u64>, slow_us: u64) {
        self.time.add(us);
        if let Some(cpu_us) = cpu_us {
            self.cpu.add(cpu_us);
            self.blocked_us = (self.blocked_us).saturating_add(us.saturating_sub(cpu_us));
        }
        self.slow += u64::from(us > slow_us);
    }

    pub(crate) fn merge(&mut self, other: &Self) {
        self.time.merge(&other.time);
        self.cpu.merge(&other.cpu);
        self.blocked_us = self.blocked_us.saturating_add(other.blocked_us);
        self.slow = self.slow.saturating_add(other.slow);
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpanReport {
    pub pack: String,
    /// The name of a [`SpanKind`](perigee_sdk::SpanKind).
    pub kind: String,
    pub name: String,
    pub run: Timing,
    pub wait: Histogram,
    pub failed: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FunctionReport {
    pub pack: String,
    pub name: String,
    /// Samples in the function itself or in engine and plugin code that it called, and those in it
    /// or in anything that it called.
    pub own: u64,
    pub total: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameReport {
    pub time: Histogram,
    pub missed: u64,
    /// Frames of 700 ms or more.
    pub frozen: u64,
}

impl FrameReport {
    fn merge(&mut self, other: &Self) {
        self.time.merge(&other.time);
        self.missed = self.missed.saturating_add(other.missed);
        self.frozen = self.frozen.saturating_add(other.frozen);
    }
}

impl Report {
    pub fn from_json(text: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(text)
    }

    /// Adds another device or run. Keeps only labels that both have. The most expensive spans and
    /// functions come first afterwards.
    pub fn merge(&mut self, other: &Self) {
        if self.reports == 0 {
            *self = other.clone();
            return;
        }
        self.started_ms = self.started_ms.min(other.started_ms);
        self.labels
            .retain(|name, value| other.labels.get(name) == Some(value));
        self.reports = self.reports.saturating_add(other.reports);
        self.detailed = self.detailed.saturating_add(other.detailed);
        for (name, timing) in &other.stages {
            self.stages.entry(name.clone()).or_default().merge(timing);
        }
        self.frames.merge(&other.frames);
        merge_counts(&mut self.faults, &other.faults);
        merge_counts(&mut self.stacks, &other.stacks);
        merge_counts(&mut self.samples, &other.samples);

        let mut spans = BTreeMap::new();
        for span in self.spans.drain(..).chain(other.spans.iter().cloned()) {
            let key = (span.pack.clone(), span.kind.clone(), span.name.clone());
            let sum: &mut SpanReport = spans.entry(key).or_insert_with(|| SpanReport {
                pack: span.pack,
                kind: span.kind,
                name: span.name,
                ..Default::default()
            });
            sum.run.merge(&span.run);
            sum.wait.merge(&span.wait);
            sum.failed = sum.failed.saturating_add(span.failed);
        }
        self.spans = spans.into_values().collect();

        let mut functions = BTreeMap::new();
        for found in (self.functions.drain(..)).chain(other.functions.iter().cloned()) {
            let key = (found.pack.clone(), found.name.clone());
            let sum: &mut FunctionReport = functions.entry(key).or_insert_with(|| FunctionReport {
                pack: found.pack,
                name: found.name,
                ..Default::default()
            });
            sum.own = sum.own.saturating_add(found.own);
            sum.total = sum.total.saturating_add(found.total);
        }
        self.functions = functions.into_values().collect();
        self.sort();
    }

    pub(crate) fn sort(&mut self) {
        self.spans
            .sort_by_key(|span| std::cmp::Reverse(span.run.time.total_us));
        self.functions
            .sort_by_key(|found| std::cmp::Reverse((found.own, found.total)));
    }
}

fn merge_counts(into: &mut BTreeMap<String, u64>, from: &BTreeMap<String, u64>) {
    for (name, count) in from {
        let sum = into.entry(name.clone()).or_default();
        *sum = sum.saturating_add(*count);
    }
}
