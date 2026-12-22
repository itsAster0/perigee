#![forbid(unsafe_code)]
//! Real packs on a real engine. Time passes only inside module calls, so the numbers are exact.

#[path = "../../../tests/native-host/headless.rs"]
#[allow(dead_code)]
mod host;

use perigee_core::{Limits, Manual};
use perigee_plugin_insights::{Insights, InsightsBuilder, InsightsPlugin, Report, SpanReport};
use perigee_sdk::{
    Call, ContextScope, Module, ModuleFactory, Observer, PendingWork, Plugin, PluginError,
    Registrar, Reply,
};
use perigee_test::ManualClock;
use perigee_types::error::{FaultCode, Phase};
use perigee_types::{
    Clock, Fault, ModuleFault, ModuleOpSpec, ModuleSpec, OpId, OpMode, Value, Version, VersionRange,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

type Reports = Arc<Mutex<Vec<String>>>;

/// A folder that goes away with the test.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("perigee-insights-{}-{number}", std::process::id());
        Self(std::env::temp_dir().join(name))
    }
    fn names(&self) -> Vec<String> {
        let entries = std::fs::read_dir(&self.0).unwrap();
        let mut names: Vec<_> = entries
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

impl Folder {
    /// As the next start finds it if the process ends now.
    fn current(&self) -> Report {
        let mut names = self.names().into_iter();
        let name = names.find(|name| name.ends_with(".current")).unwrap();
        let text = std::fs::read_to_string(self.0.join(name)).unwrap();
        Report::from_json(&text).unwrap()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The plugin and a module that takes a known time.
struct Both(Insights, Work);

impl Plugin for Both {
    fn id(&self) -> &'static str {
        "@perigee/insights"
    }
    fn api(&self) -> VersionRange {
        InsightsPlugin::new(self.0.clone()).api()
    }
    fn register(&self, r: &mut Registrar) -> Result<(), PluginError> {
        InsightsPlugin::new(self.0.clone()).register(r)?;
        r.module(Arc::new(self.1.clone()));
        Ok(())
    }
}

#[derive(Clone)]
struct Work {
    spec: ModuleSpec,
    clock: Arc<ManualClock>,
    reports: Reports,
    insights: Option<Insights>,
}

impl ModuleFactory for Work {
    fn spec(&self) -> &ModuleSpec {
        &self.spec
    }
    fn open(&self, _: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(self.clone()))
    }
}

impl Module for Work {
    fn call(&mut self, _: &mut Call<'_>, op: OpId, args: Value) -> Result<Reply, ModuleFault> {
        let clock = self.clock.clone();
        match (op.0, args) {
            (1, Value::Number(ms)) => {
                clock.advance(ms as u64);
                Ok(Reply::Ready(Value::Null))
            }
            (7, Value::Number(ms)) => {
                clock.work(ms as u64);
                Ok(Reply::Ready(Value::Null))
            }
            (2, Value::Number(ms)) => Ok(Reply::Pending(PendingWork::worker(move |_| {
                clock.advance(ms as u64);
                Ok(Value::Null)
            }))),
            (3, Value::Number(ms)) => {
                Ok(Reply::Pending(PendingWork::deferred(move |reply, _, _| {
                    clock.advance(ms as u64);
                    let _ = reply.deliver_ok(Value::Null);
                    Ok(())
                })))
            }
            // As a host that changes a setting while a pack runs.
            (5, Value::Str(text)) => {
                let (name, value) = text.split_once('=').unwrap();
                let insights = self.insights.as_ref().unwrap();
                assert!(insights.tune(name, value.parse().ok()), "{text}");
                Ok(Reply::Ready(Value::Null))
            }
            // Nobody ever answers.
            (6, _) => Ok(Reply::Pending(PendingWork::deferred(move |reply, _, _| {
                std::mem::forget(reply);
                Ok(())
            }))),
            (4, Value::Str(text)) => {
                self.reports.lock().unwrap().push(text);
                Ok(Reply::Ready(Value::Null))
            }
            _ => Err(ModuleFault::invalid_argument("private words")),
        }
    }
}

const GRANTS: [&str; 2] = ["insights.read", "insights.manage"];

/// Runs the pack until it reports `done`. The clock is the one that the engine uses.
fn run(
    make: impl FnOnce(Arc<ManualClock>) -> Insights,
    body: &str,
    grants: &[&str],
) -> Result<(Insights, Vec<String>), String> {
    let source = format!(
        r#"--!nocheck
local ui = require("@perigee/std")
local insights = require("@perigee/insights")
local function busy(ms) ui.call_sync("@test/work", 1, ms) end
local function compute(ms) ui.call_sync("@test/work", 7, ms) end
local function start(op, ms) return ui.call_async("@test/work", op, ms) end
local function tune(text) ui.call_sync("@test/work", 5, text) ui.await(start(2, 0)) end
local function report(text) ui.call_sync("@test/work", 4, tostring(text)) end
return function()
    ui.spawn(function()
        {body}
        report("done")
    end)
    return ui.Show({{ when = function() return false end, render = function() error("unreachable") end }})
end"#
    );
    let op = |id, name, mode| ModuleOpSpec::new(id, name, mode);
    let reports = Reports::default();
    let clock = Arc::new(ManualClock::new());
    let insights = make(clock.clone());
    let work = Work {
        spec: ModuleSpec {
            name: "@test/work".into(),
            version: Version::new(1, 0),
            doc: String::new(),
            platforms: vec![],
            grants: vec![],
            limits: Default::default(),
            ops: vec![
                op(1, "busy", OpMode::Sync),
                op(2, "worker", OpMode::Async),
                op(3, "deferred", OpMode::Async),
                op(4, "report", OpMode::Sync),
                op(5, "tune", OpMode::Sync),
                op(6, "never", OpMode::Async),
                op(7, "compute", OpMode::Sync),
            ],
        },
        clock: clock.clone(),
        reports: reports.clone(),
        insights: Some(insights.clone()),
    };
    let modules = ["@perigee/insights", "@test/work"];
    let mut engine: Manual = host::start_at(
        clock,
        Limits::default(),
        Both(insights.clone(), work),
        &modules,
        &source,
        grants,
        true,
    )
    .0;
    for _ in 0..200_000 {
        engine.settle();
        let now = reports.lock().unwrap().clone();
        if now.last().is_some_and(|last| last == "done") {
            return Ok((insights, now));
        }
        if engine.handle.usage().headless_contexts.used == 0 {
            break;
        }
        std::thread::yield_now();
    }
    Err(host::FAILURE.take())
}

fn builder(folder: &Folder, clock: Arc<ManualClock>) -> InsightsBuilder {
    Insights::builder(clock, &folder.0, true)
}

fn span<'a>(report: &'a Report, kind: &str, name: &str) -> &'a SpanReport {
    let mut spans = report.spans.iter();
    spans
        .find(|span| span.kind == kind && span.name == name)
        .unwrap_or_else(|| panic!("no {kind} {name} in {:#?}", report.spans))
}

#[test]
fn calls_and_tasks_show_what_ran_and_what_waited() {
    let folder = Folder::new();
    let (insights, _) = run(
        |clock| builder(&folder, clock).label("app", "1.2").open(),
        r#"
        ui.span("sum", function()
            busy(7)
            ui.await(start(2, 40))
            ui.await(start(3, 25))
        end)
        pcall(ui.call_sync, "@test/work", 1, "private words")
        "#,
        &GRANTS,
    )
    .unwrap();
    let report = insights.report();
    let ms = |us: u64| us / 1_000;
    let busy = span(&report, "module", "@test/work.busy");
    assert_eq!((busy.run.time.count, busy.failed), (2, 1));
    assert_eq!(ms(busy.run.time.max_us), 7);
    let worker = span(&report, "module", "@test/work.worker");
    assert_eq!(ms(worker.run.time.total_us), 40);
    let deferred = span(&report, "module", "@test/work.deferred");
    // It is submitted on the engine thread.
    assert_eq!(ms(deferred.run.time.total_us), 25);
    let sum = span(&report, "custom", "sum");
    // The worker may start before the script waits, so only the sum is certain.
    assert_eq!(ms(sum.run.time.total_us + sum.wait.total_us), 72);
    assert_eq!(worker.run.slow, 1);
    assert_eq!(report.labels["app"], "1.2");

    let json = serde_json::to_string(&report).unwrap();
    assert!(!json.contains("private"), "{json}");
    assert_eq!(Report::from_json(&json).unwrap(), report);
}

#[test]
fn calls_without_an_answer_are_failures() {
    let folder = Folder::new();
    let (insights, _) = run(
        |clock| builder(&folder, clock).open(),
        r#"
        start(6, 0).cancel()
        local late = ui.call_async("@test/work", 6, 0, 50)
        busy(80)
        local ok, failure = pcall(ui.await, late)
        assert(not ok and failure.code == "deadline")
        ui.await(start(2, 0))
        "#,
        &GRANTS,
    )
    .unwrap();
    let report = insights.report();
    let never = span(&report, "module", "@test/work.never");
    assert_eq!((never.run.time.count, never.failed), (2, 2));
    // One was given up at once, and the other waited all the time.
    assert_eq!((never.run.time.total_us, never.wait.max_us), (0, 80_000));
}

#[test]
fn details_name_the_functions_that_ran() {
    let folder = Folder::new();
    let body = r#"
        local function inner() busy(30) local x = 0 for i = 1, 10 do x += i end return x end
        local function outer() return inner() + 1 end
        outer()
        local spans = insights.timeline()
        report(#spans)
    "#;
    let (insights, _) = run(|clock| builder(&folder, clock).open(), body, &GRANTS).unwrap();
    assert!(insights.is_detailed(), "every debug run has details");
    let report = insights.report();
    let function = |name: &str| {
        let mut all = report.functions.iter();
        all.find(|it| it.name.ends_with(name))
            .unwrap_or_else(|| panic!("no {name} in {:?}", report.functions))
    };
    // 30 ms at one look each 5 ms. The time belongs to the function of the pack that
    // called the module.
    assert_eq!((function(" busy").own, function(" busy").total), (6, 6));
    assert_eq!(
        (function(" call_sync").own, function(" call_sync").total),
        (0, 6)
    );
    assert_eq!((function(" inner").own, function(" inner").total), (0, 6));
    assert_eq!((function(" outer").own, function(" outer").total), (0, 6));
    assert!(
        report
            .stacks
            .iter()
            .any(|(stack, count)| *count == 6 && stack.contains("outer;main.luau:")),
        "{:?}",
        report.stacks
    );

    let plain = Folder::new();
    let release = |clock: Arc<ManualClock>| {
        Insights::builder(clock, &plain.0, false)
            .detailed(false)
            .open()
    };
    let (insights, reports) = run(release, body, &GRANTS).unwrap();
    assert!(insights.report().functions.is_empty() && !insights.report().spans.is_empty());
    assert_eq!(reports[0], "0");
}

#[test]
fn settings_count_from_the_next_turn_on() {
    let folder = Folder::new();
    let (insights, _) = run(
        |clock| {
            Insights::builder(clock, &folder.0, false)
                .detailed(false)
                .open()
        },
        r#"
        local function during() busy(20) return 1 end
        tune("spans=0")
        ui.span("hidden", during)
        tune("spans=")
        ui.span("shown", during)
        "#,
        &GRANTS,
    )
    .unwrap();
    let report = insights.report();
    assert!(report.functions.is_empty());
    span(&report, "custom", "shown");
    assert!(!report.spans.iter().any(|span| span.name == "hidden"));

    // Chance said no, but at a rate of 1 every run has details.
    let folder = Folder::new();
    let (insights, _) = run(
        |clock| {
            let never = [("detail_rate".to_owned(), 0.0)];
            Insights::builder(clock, &folder.0, false)
                .tuned(&never.into())
                .open()
        },
        r#"
        local function before() busy(20) return 1 end
        local function during() busy(20) return 1 end
        local function after() busy(20) return 1 end
        before()
        tune("detail_rate=1")
        during()
        tune("detail_rate=0")
        after()
        "#,
        &GRANTS,
    )
    .unwrap();
    let names: Vec<_> = (insights.report().functions.iter())
        .filter_map(|it| it.name.split(' ').nth(1).map(str::to_owned))
        .collect();
    assert!(names.contains(&"during".to_owned()), "{names:?}");
    assert!(!names.contains(&"before".to_owned()) && !names.contains(&"after".to_owned()));
    assert!(!insights.tune("detail_rate", Some(2.0)) && !insights.tune("other", None));
    // The host's own word is stronger than any rate.
    insights.set_detailed(true);
    assert!(insights.tune("detail_rate", Some(0.0)) && insights.is_detailed());
}

#[test]
fn a_pack_reads_the_summary_and_sends_reports() {
    let folder = Folder::new();
    let (insights, reports) = run(
        |clock| builder(&folder, clock).open(),
        r#"
        ui.span("twice", function() busy(20) end)
        ui.span("twice", function() busy(20) end)
        local found
        while true do
            for _, span in insights.summary().spans do
                if span.name == "twice" and span.count == 2 then found = span end
            end
            if found then break end
            ui.await(start(2, 0))
        end
        assert(found.kind == "custom" and found.slow == 2 and found.max_ms == 20)
        assert(#insights.summary({ limit = 1 }).spans == 1)
        assert(not pcall(insights.summary, { limit = 0 }))
        local ids = ui.await(insights.collect())
        report(#ids)
        local text = ui.await(insights.report({ id = ids[1] }))
        report(text)
        ui.await(insights.discard({ id = ids[1] }))
        assert(ui.await(insights.report({ id = ids[1] })) == nil)
        assert(ui.await(insights.report({ id = "../secret" })) == nil)
        "#,
        &GRANTS,
    )
    .unwrap();
    assert_eq!(reports[0], "1");
    let report = Report::from_json(&reports[1]).unwrap();
    assert_eq!(span(&report, "custom", "twice").run.time.count, 2);
    let after = insights.report();
    assert_ne!(after.id, report.id);
    assert!(!after.spans.iter().any(|span| span.name == "twice"));
}

#[test]
fn the_user_can_say_no_for_good() {
    let folder = Folder::new();
    run(
        |clock| {
            let insights = builder(&folder, clock).open();
            insights.record_frames(&[8_000], 0);
            insights.save().unwrap();
            insights
        },
        r#"
        assert(insights.status().enabled)
        ui.await(insights.set_enabled({ enabled = false }))
        assert(not insights.status().enabled)
        assert(#insights.summary().spans == 0)
        "#,
        &GRANTS,
    )
    .unwrap();
    assert_eq!(folder.names(), ["off"]);

    let insights = builder(&folder, Arc::new(ManualClock::new())).open();
    assert!(!insights.is_enabled());
    assert_eq!(insights.interests(), perigee_sdk::Interests::NONE);
    insights.record_frames(&[8_000], 0);
    assert_eq!(insights.report().frames.time.count, 0);
    assert!(insights.collect().unwrap().is_empty());
    insights.set_enabled(true).unwrap();
    assert!(
        builder(&folder, Arc::new(ManualClock::new()))
            .open()
            .is_enabled()
    );
}

#[test]
fn only_the_manage_grant_changes_anything() {
    for call in [
        "insights.set_enabled({ enabled = false })",
        "insights.collect()",
        "insights.report({ id = 'a' })",
        "insights.discard({ id = 'a' })",
    ] {
        let folder = Folder::new();
        let body = format!(
            "local ok, failure = pcall(function() return {call} end)
            assert(not ok and failure.code == 'denied')"
        );
        let open = |clock| builder(&folder, clock).open();
        let (insights, _) = run(open, &body, &GRANTS[..1]).unwrap();
        assert!(insights.is_enabled());
    }
    let folder = Folder::new();
    let refused = run(|clock| builder(&folder, clock).open(), "", &[]).err();
    assert!(refused.unwrap().contains("missing grant `insights.read`"));
}

#[test]
fn reports_outlive_the_process_and_stay_few() {
    let folder = Folder::new();
    let clock = Arc::new(ManualClock::new());
    let open = || {
        clock.advance(10);
        let few = [
            ("max_reports".to_owned(), 2.0),
            ("nonsense".to_owned(), 1.0),
        ];
        builder(&folder, clock.clone()).tuned(&few.into()).open()
    };
    for run in 1..=4 {
        let insights = open();
        assert_eq!(insights.report().frames.time.count, 0);
        insights.record_frames(&vec![16_000; run], 1);
        insights.record_frames(&[900_000], 0);
        insights.save().unwrap();
        // The process ends here without another word.
    }
    let insights = open();
    let ids = insights.collect().unwrap();
    assert_eq!(ids.len(), 2);
    let mut sum = Report::default();
    for id in &ids {
        sum.merge(&Report::from_json(&insights.read(id).unwrap().unwrap()).unwrap());
    }
    assert_eq!((sum.reports, sum.frames.time.count), (2, 3 + 4 + 2));
    assert_eq!((sum.frames.frozen, sum.frames.missed), (2, 2));
}

#[test]
fn release_builds_pick_few_runs() {
    let folder = Folder::new();
    let clock = Arc::new(ManualClock::new());
    let picked = |rate: Option<f64>| {
        let rate = rate.map(|rate| ("detail_rate".to_owned(), rate));
        let runs = 0..400;
        runs.filter(|_| {
            Insights::builder(clock.clone(), &folder.0, false)
                .tuned(&rate.clone().into_iter().collect())
                .open()
                .is_detailed()
        })
        .count()
    };
    assert!(picked(None) < 40);
    assert_eq!(picked(Some(0.0)), 0);
    assert_eq!(picked(Some(1.0)), 400);
    assert!((100..300).contains(&picked(Some(0.5))));
}

#[test]
fn a_long_run_saves_itself() {
    let folder = Folder::new();
    let clock = Arc::new(ManualClock::new());
    let insights = builder(&folder, clock.clone()).open();
    insights.on_trace("perigee.vm", 5, 4);
    assert!(folder.names().is_empty());
    clock.advance(30_000);
    insights.on_trace("perigee.vm", 5, 4);
    assert_eq!(folder.names().len(), 1);
    assert!(clock.monotonic_ms() >= 30_000);
}

#[test]
fn a_new_kind_of_fault_is_saved_at_once() {
    let folder = Folder::new();
    let clock = Arc::new(ManualClock::new());
    let insights = builder(&folder, clock.clone()).open();
    let fault = |code| Fault::new(code, Phase::Effect, "private words").0;
    let saved = || folder.current();
    insights.on_trace("perigee.vm", 5, 4);
    insights.on_fault(fault(FaultCode::Deadline));
    let report = saved();
    assert_eq!(report.faults["deadline/effect"], 1);
    assert_eq!(report.stages["perigee.vm"].time.count, 1);

    // A screen that fails over and over must not write each time.
    for _ in 0..100 {
        insights.on_fault(fault(FaultCode::Deadline));
    }
    assert_eq!(saved().faults["deadline/effect"], 1);
    insights.on_fault(fault(FaultCode::Limit));
    assert_eq!(saved().faults["deadline/effect"], 101);
    clock.advance(30_000);
    insights.on_fault(fault(FaultCode::Deadline));
    assert_eq!(saved().faults["deadline/effect"], 102);

    // The next report starts over.
    insights.collect().unwrap();
    insights.on_fault(fault(FaultCode::Deadline));
    assert_eq!(saved().faults["deadline/effect"], 1);

    // After a no, nothing is written.
    insights.set_enabled(false).unwrap();
    insights.on_fault(fault(FaultCode::Deadline));
    assert_eq!(folder.names(), ["off"]);
}

#[test]
fn a_stopped_script_leaves_a_report_that_names_it() {
    let folder = Folder::new();
    let stopped = run(
        |clock| builder(&folder, clock).open(),
        r#"
        local function parse()
            busy(600000)
            while true do end
        end
        ui.span("parse", parse)
        "#,
        &GRANTS,
    );
    assert!(stopped.is_err());
    let report = folder.current();
    let faults: Vec<_> = report.faults.keys().collect();
    assert!(faults[0].starts_with("deadline/"), "{faults:?}");
    assert_eq!(span(&report, "custom", "parse").failed, 1);
    let task = report.spans.iter().find(|span| span.kind == "task");
    assert_eq!(task.unwrap().failed, 1);
    // The last look came just before the end, so the time is known to the function.
    let function = |name: &str| {
        let mut functions = report.functions.iter();
        functions.find(|it| it.name.ends_with(name)).unwrap()
    };
    let (busy, parse) = (function(" busy"), function(" parse"));
    assert_eq!((busy.own, parse.own), (120_000, 0));
    assert_eq!(parse.total, 120_000);
}

#[test]
fn cpu_time_is_told_apart_from_blocking_and_waiting() {
    let folder = Folder::new();
    let (insights, reports) = run(
        |clock| builder(&folder, clock).open(),
        r#"
        ui.span("alone", function()
            compute(5)
            busy(7)
        end)
        ui.spawn(function()
            ui.await(start(2, 1))
            compute(100)
        end)
        ui.span("mixed", function()
            compute(5)
            busy(7)
            ui.await(start(2, 40))
            ui.await(start(2, 40))
            compute(3)
        end)
        local cpu_ms
        while not cpu_ms do
            for _, found in insights.summary().spans do
                if found.name == "mixed" then cpu_ms = found.cpu_ms end
            end
            ui.await(start(2, 0))
        end
        report(cpu_ms)
        "#,
        &GRANTS,
    )
    .unwrap();
    let report = insights.report();
    let alone = span(&report, "custom", "alone");
    assert_eq!(
        (alone.run.cpu.total_us, alone.run.blocked_us),
        (5_000, 7_000)
    );
    // The other task ran while this one waited.
    let mixed = span(&report, "custom", "mixed");
    assert_eq!(mixed.run.cpu.total_us, 8_000);
    // Workers move the same clock at any moment, so their time can count as blocked too.
    assert!(mixed.run.blocked_us >= 7_000);
    assert_eq!(reports[0], "8");
    let compute = span(&report, "module", "@test/work.compute");
    assert_eq!(compute.run.cpu.max_us, 100_000);
    assert!(report.stages["perigee.vm"].cpu.total_us >= 108_000);

    // Reports of older versions have no CPU time, and still add up.
    let mut old = serde_json::to_value(&report).unwrap();
    for span in old["spans"].as_array_mut().unwrap() {
        let run = span["run"].as_object_mut().unwrap();
        run.remove("cpu").and(run.remove("blocked_us")).unwrap();
    }
    let mut sum = Report::from_json(&old.to_string()).unwrap();
    sum.merge(&report);
    let alone = span(&sum, "custom", "alone");
    assert_eq!((alone.run.time.count, alone.run.cpu.count), (2, 1));
    assert_eq!(alone.run.blocked_us, 7_000);
}

#[test]
fn without_details_only_whole_turns_have_cpu_time() {
    let folder = Folder::new();
    let body = "compute(5)";
    let (insights, _) = run(
        |clock| builder(&folder, clock).detailed(false).open(),
        body,
        &GRANTS,
    )
    .unwrap();
    let report = insights.report();
    let compute = span(&report, "module", "@test/work.compute");
    assert_eq!((compute.run.time.count, compute.run.cpu.count), (1, 0));
    assert_eq!(report.stages["perigee.vm"].cpu.max_us, 5_000);
}
