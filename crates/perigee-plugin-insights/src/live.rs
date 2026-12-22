//! What the current run took so far. Everything here has a fixed limit.

use crate::Histogram;
use crate::report::{FrameReport, FunctionReport, Report, SpanReport, Timing};
use perigee_sdk::{Frame, Origin, Samples, Span, SpanKind};
use perigee_types::Fault;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

const MAX_SPANS: usize = 256;
const MAX_FUNCTIONS: usize = 512;
/// The text of all stacks together.
const MAX_STACK_BYTES: usize = 64 * 1024;
const MAX_TIMELINE: usize = 512;
/// Frames as slow as this count as frozen.
const FROZEN_US: u64 = 700_000;
/// Takes whatever comes after a list is full.
const OTHER: &str = "(other)";
/// Downloaded code picks its own names.
const MAX_NAME_BYTES: usize = 120;

type SpanKey = (Arc<str>, SpanKind, Arc<str>);

#[derive(Default)]
struct SpanStats {
    run: Timing,
    wait: Histogram,
    failed: u64,
}

#[derive(Default)]
pub(crate) struct Live {
    pub id: String,
    pub started_ms: i64,
    pub slow_us: u64,
    stages: BTreeMap<String, Timing>,
    spans: BTreeMap<SpanKey, SpanStats>,
    functions: BTreeMap<(Arc<str>, Frame), (u64, u64)>,
    stacks: BTreeMap<String, u64>,
    stack_bytes: usize,
    samples: BTreeMap<Arc<str>, u64>,
    frames: FrameReport,
    faults: BTreeMap<String, u64>,
    pub timeline: VecDeque<Span>,
}

impl Live {
    pub fn new(id: String, started_ms: i64, slow_us: u64) -> Self {
        Self {
            id,
            started_ms,
            slow_us,
            ..Default::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.stages.is_empty()
            && self.spans.is_empty()
            && self.samples.is_empty()
            && self.faults.is_empty()
            && self.frames == FrameReport::default()
    }

    /// The engine has a handful of stages with fixed names.
    pub fn stage(&mut self, name: &str, us: u64, cpu_us: u64) {
        if let Some(timing) = self.stages.get_mut(name) {
            timing.add(us, Some(cpu_us), self.slow_us);
        } else {
            let mut timing = Timing::default();
            timing.add(us, Some(cpu_us), self.slow_us);
            self.stages.insert(name.to_owned(), timing);
        }
    }

    pub fn span(&mut self, span: &Span, detailed: bool) {
        let mut key = (
            span.origin.pack.clone(),
            span.kind,
            Arc::from(clip(&span.name)),
        );
        if self.spans.len() >= MAX_SPANS && !self.spans.contains_key(&key) {
            key.2 = OTHER.into();
        }
        let stats = self.spans.entry(key).or_default();
        stats.run.add(span.run_us, span.cpu_us, self.slow_us);
        stats.wait.add(span.wait_us);
        stats.failed += u64::from(span.fault.is_some());
        if detailed {
            if self.timeline.len() == MAX_TIMELINE {
                self.timeline.pop_front();
            }
            self.timeline.push_back(span.clone());
        }
    }

    pub fn samples(&mut self, origin: &Origin, samples: &Samples) {
        let mut all = u64::from(samples.unknown);
        for stack in &samples.stacks {
            let count = u64::from(stack.count);
            all += count;
            let frames = stack.frames.iter();
            let frames: Vec<&Frame> = frames
                .filter_map(|&(at, _)| samples.frames.get(at as usize))
                .collect();
            // A call into the engine counts for the function of the pack that made it. Scripts of
            // the engine and of plugins start with `@`.
            let own = (frames.iter())
                .position(|frame| !frame.source.starts_with('@'))
                .unwrap_or(0);
            let mut seen = BTreeSet::new();
            for (depth, frame) in frames.iter().enumerate() {
                // A recursive function counts once.
                if !seen.insert(*frame) {
                    continue;
                }
                let mut key = (origin.pack.clone(), (*frame).clone());
                if self.functions.len() >= MAX_FUNCTIONS && !self.functions.contains_key(&key) {
                    key.1 = Frame {
                        source: OTHER.into(),
                        function: None,
                        line: 0,
                    };
                }
                let (in_itself, total) = self.functions.entry(key).or_default();
                *in_itself += if depth == own { count } else { 0 };
                *total += count;
            }
            self.stack(&origin.pack, &frames, count);
        }
        *self.samples.entry(origin.pack.clone()).or_default() += all;
    }

    fn stack(&mut self, pack: &str, frames: &[&Frame], count: u64) {
        let mut folded = clip(pack).to_owned();
        for frame in frames.iter().rev() {
            folded.push(';');
            // The format separates functions with this.
            folded.push_str(&name_of(frame).replace(';', ","));
        }
        if !self.stacks.contains_key(&folded) {
            if self.stack_bytes + folded.len() > MAX_STACK_BYTES {
                folded = OTHER.to_owned();
            } else {
                self.stack_bytes += folded.len();
            }
        }
        *self.stacks.entry(folded).or_default() += count;
    }

    pub fn frames(&mut self, durations_us: &[u64], missed: u64) {
        for &us in durations_us {
            self.frames.time.add(us);
            self.frames.frozen += u64::from(us >= FROZEN_US);
        }
        self.frames.missed = self.frames.missed.saturating_add(missed);
    }

    /// Returns whether it is the first of its kind.
    pub fn fault(&mut self, fault: Fault) -> bool {
        let name = format!("{}/{}", fault.code.name(), fault.phase.name());
        let count = self.faults.entry(name).or_default();
        *count += 1;
        *count == 1
    }

    pub fn report(&self, labels: &BTreeMap<String, String>, detailed: bool) -> Report {
        let mut report = Report {
            version: 1,
            id: self.id.clone(),
            started_ms: self.started_ms,
            labels: labels.clone(),
            reports: 1,
            detailed: u64::from(detailed),
            stages: self.stages.clone(),
            spans: (self.spans.iter())
                .map(|((pack, kind, name), stats)| SpanReport {
                    pack: pack.to_string(),
                    kind: kind.name().to_owned(),
                    name: name.to_string(),
                    run: stats.run.clone(),
                    wait: stats.wait.clone(),
                    failed: stats.failed,
                })
                .collect(),
            frames: self.frames.clone(),
            faults: self.faults.clone(),
            functions: (self.functions.iter())
                .map(|((pack, frame), &(own, total))| FunctionReport {
                    pack: pack.to_string(),
                    name: name_of(frame),
                    own,
                    total,
                })
                .collect(),
            stacks: self.stacks.clone(),
            samples: (self.samples.iter())
                .map(|(pack, count)| (pack.to_string(), *count))
                .collect(),
        };
        report.sort();
        report
    }
}

/// `main.luau:12 load`
fn name_of(frame: &Frame) -> String {
    let source = clip(&frame.source);
    match (&frame.function, frame.line) {
        (Some(function), line) => format!("{source}:{line} {}", clip(function)),
        (None, 0) => source.to_owned(),
        (None, line) => format!("{source}:{line}"),
    }
}

fn clip(name: &str) -> &str {
    let mut end = name.len().min(MAX_NAME_BYTES);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    &name[..end]
}
