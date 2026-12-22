#![forbid(unsafe_code)]
#[path = "../../../tests/native-host/headless.rs"]
#[allow(dead_code)]
mod host;

use perigee_plugin_tuning::{Refused, Tuning, TuningBuilder, TuningPlugin, Values};
use perigee_sdk::limits::Limits;
use perigee_sdk::{
    Call, ContextScope, Module, ModuleFactory, Plugin, PluginError, Registrar, Reply,
};
use perigee_sdk::{LifecycleEvent, Observer};
use perigee_test::ManualClock;
use perigee_types::{ContextGen, MountGen, SurfaceId};
use perigee_types::{
    ModuleFault, ModuleOpSpec, ModuleSpec, OpId, OpMode, Value, Version, VersionRange,
};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("perigee-tuning-{}-{number}", std::process::id());
        Self(std::env::temp_dir().join(name))
    }
    fn builder(&self) -> TuningBuilder {
        Tuning::builder(self.0.join("tuning.json"))
            .allow("limits.nodes", 100.0..=30_000.0)
            .allow("limits.turn_ms", 100.0..=1_000.0)
            .allow("limits.turn_elapsed_ms", 100.0..=9_000.0)
            .allow("limits.plugins.@perigee/http.slots", 1.0..=4.0)
            .allow_all("insights", &[("detail_rate", 0.0..=1.0)])
    }
    fn open(&self) -> Tuning {
        self.builder().open()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn values(list: &[(&str, f64)]) -> Values {
    list.iter()
        .map(|&(name, value)| (name.to_owned(), value))
        .collect()
}

fn show(tuning: &Tuning, works: bool) {
    let (surface, mount) = (SurfaceId(1), MountGen(1));
    tuning.on_lifecycle(LifecycleEvent::MountStarted {
        surface,
        mount,
        context: ContextGen(1),
    });
    if works {
        tuning.on_lifecycle(LifecycleEvent::MountHealthy { surface, mount });
    }
}

#[test]
fn saved_numbers_count_from_the_next_start() {
    let folder = Folder::new();
    let first = folder.open();
    let changes = values(&[
        ("limits.nodes", 900.0),
        ("limits.plugins.@perigee/http.slots", 4.0),
        ("insights.detail_rate", 0.25),
    ]);
    let changed = first.save(&changes).unwrap();
    assert!(changed.applied.is_empty() && changed.next_start.len() == 3);
    assert_eq!(first.limits(), Limits::default());
    assert!(first.section("insights").is_empty());

    let second = folder.open();
    assert_eq!(second.limits().plugin_limits("@perigee/http").slots, 4);
    assert_eq!(second.limits().nodes, 900);
    assert_eq!(second.limits().turn_ms, Limits::default().turn_ms);
    assert_eq!(second.section("insights"), values(&[("detail_rate", 0.25)]));

    let changed = second.reset(Some(&["limits.nodes".to_owned()])).unwrap();
    assert_eq!(changed.next_start, ["limits.nodes"]);
    let third = folder.open();
    assert_eq!(third.limits().nodes, Limits::default().nodes);
    assert_eq!(third.section("insights").len(), 1);
    third.reset(None).unwrap();
    assert!(folder.open().section("insights").is_empty());
}

#[test]
fn numbers_that_make_no_sense_change_nothing() {
    let folder = Folder::new();
    let tuning = folder.open();
    let refused = |list: &[(&str, f64)]| tuning.save(&values(list)).unwrap_err();
    assert_eq!(
        refused(&[("insights.detail_rate", 0.5), ("limits.depth", 5.0)]),
        Refused::Name("limits.depth".into())
    );
    for value in [99.0, 1_001.0, f64::NAN] {
        assert!(matches!(
            refused(&[("limits.turn_ms", value)]),
            Refused::Range(..)
        ));
    }
    // Shorter than `turn_ms`, and half a millisecond.
    for value in [101.0, 2_000.5] {
        assert!(matches!(
            refused(&[("limits.turn_elapsed_ms", value)]),
            Refused::Limit(_)
        ));
    }
    assert!(folder.open().section("insights").is_empty());
}

#[test]
fn turns_and_followed_sections_change_at_once() {
    use std::sync::Mutex;
    let folder = Folder::new();
    let tuning = folder.open();
    let limits = tuning.limits();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    tuning.follow("insights", move |name, value| {
        log.lock().unwrap().push((name.to_owned(), value));
        value != Some(0.75)
    });

    let changed = tuning
        .save(&values(&[
            ("insights.detail_rate", 0.5),
            ("limits.nodes", 900.0),
            ("limits.turn_ms", 900.0),
        ]))
        .unwrap();
    assert_eq!(changed.applied, ["insights.detail_rate", "limits.turn_ms"]);
    assert_eq!(changed.next_start, ["limits.nodes"]);
    // An engine that got the limits before sees it too.
    assert_eq!(limits.turn_times().turn_ms, 900);
    assert_eq!(tuning.limits().nodes, Limits::default().nodes);
    assert_eq!(tuning.section("insights")["detail_rate"], 0.5);

    // The follower couldn't apply this one.
    let changed = tuning
        .save(&values(&[("insights.detail_rate", 0.75)]))
        .unwrap();
    assert_eq!(changed.next_start, ["insights.detail_rate", "limits.nodes"]);
    assert_eq!(tuning.section("insights")["detail_rate"], 0.5);

    let changed = tuning.reset(None).unwrap();
    assert_eq!(changed.applied, ["insights.detail_rate", "limits.turn_ms"]);
    assert_eq!(limits.turn_times(), Limits::default().own_turn_times());
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 3);
    assert_eq!(seen[2], ("detail_rate".to_owned(), None));
}

#[test]
fn a_number_that_breaks_the_running_app_is_dropped_later() {
    let folder = Folder::new();
    let running = folder.open();
    show(&running, true);
    running.save(&values(&[("limits.turn_ms", 100.0)])).unwrap();
    // Whatever this run shows afterwards proves nothing about the next start.
    show(&running, true);
    for _ in 0..3 {
        let run = folder.open();
        assert_eq!(run.limits().turn_ms, 100);
        show(&run, false);
    }
    assert_eq!(folder.open().limits(), Limits::default());
}

#[test]
fn a_build_sets_numbers_and_saved_ones_win() {
    let folder = Folder::new();
    let text = Some("limits.nodes=9000,insights.detail_rate=0.5,broken,limits.depth=x");
    let build = || folder.builder().built_in(text).open();
    let first = build();
    assert_eq!(first.limits().nodes, 9_000);
    assert_eq!(first.limits().depth, Limits::default().depth);
    first
        .save(&values(&[("insights.detail_rate", 0.1)]))
        .unwrap();
    let second = build();
    assert_eq!(second.limits().nodes, 9_000);
    assert_eq!(second.section("insights")["detail_rate"], 0.1);
    // One wrong limit in a build leaves all of the app's own.
    let wrong = folder
        .builder()
        .built_in(Some("limits.nods=1,limits.depth=9"))
        .open();
    assert_eq!(wrong.limits(), Limits::default());
}

#[test]
fn an_app_that_stops_starting_gets_its_own_numbers_back() {
    let folder = Folder::new();
    folder
        .open()
        .save(&values(&[("limits.turn_ms", 100.0)]))
        .unwrap();
    for _ in 0..3 {
        let run = folder.open();
        assert_eq!(run.limits().turn_ms, 100);
        show(&run, false);
    }
    assert_eq!(folder.open().limits(), Limits::default());
    assert_eq!(folder.open().limits(), Limits::default());
}

#[test]
fn a_screen_that_works_proves_the_numbers_and_background_work_does_not_count() {
    let folder = Folder::new();
    folder
        .open()
        .save(&values(&[("limits.turn_ms", 100.0)]))
        .unwrap();
    for run in 0..10 {
        let tuning = folder.open();
        assert_eq!(tuning.limits().turn_ms, 100, "run {run}");
        show(&tuning, run % 2 == 0);
    }
    show(&folder.open(), true);
    let context = ContextGen(1);
    for _ in 0..10 {
        let tuning = folder.open();
        assert_eq!(tuning.limits().turn_ms, 100);
        tuning.on_lifecycle(LifecycleEvent::HeadlessCompleted { context });
    }
    // A screen that fails still counts if background work succeeds later.
    for _ in 0..3 {
        let tuning = folder.open();
        show(&tuning, false);
        tuning.on_lifecycle(LifecycleEvent::HeadlessCompleted { context });
    }
    assert_eq!(folder.open().limits(), Limits::default());
}

#[test]
fn a_damaged_file_is_ignored() {
    let folder = Folder::new();
    std::fs::create_dir_all(&folder.0).unwrap();
    std::fs::write(folder.0.join("tuning.json"), "{ half").unwrap();
    let tuning = folder.open();
    assert_eq!(tuning.limits(), Limits::default());
    tuning.save(&values(&[("limits.turn_ms", 300.0)])).unwrap();
    assert_eq!(folder.open().limits().turn_ms, 300);
}

fn run(folder: &Folder, body: &str, grants: &[&str]) {
    let source = format!(
        r#"--!nocheck
local ui = require("@perigee/std")
local tuning = require("@perigee/tuning")
return function()
    ui.spawn(function()
        {body}
        error("the end")
    end)
    return ui.Show({{ when = function() return false end, render = function() error("unreachable") end }})
end"#
    );
    let plugin = TuningPlugin::new(folder.open());
    let (mut engine, ..) = host::start(plugin, &source, grants, true);
    for _ in 0..200_000 {
        engine.settle();
        if engine.handle.usage().headless_contexts.used == 0 {
            // The last line of the task ends the pack on purpose.
            let end = source
                .lines()
                .position(|line| line.contains("the end"))
                .unwrap()
                + 1;
            let failure = host::FAILURE.take();
            assert_eq!(failure, format!("main.luau:{end}: a script failed"));
            return;
        }
        std::thread::yield_now();
    }
    panic!("the pack never finished");
}

#[test]
fn a_pack_with_the_grant_saves_and_sees_what_comes_next() {
    let folder = Folder::new();
    let body = r#"
        local function rate()
            for _, value in tuning.status().values do
                if value.name == "insights.detail_rate" then return value end
            end
            error("missing")
        end
        assert(rate().min == 0 and rate().max == 1 and rate().next == nil)
        local changed = ui.await(tuning.save({ values = { ["insights.detail_rate"] = 0.5 } }))
        assert(#changed.applied == 0 and changed.next_start[1] == "insights.detail_rate")
        assert(rate().now == nil and rate().next == 0.5)
        local ok, failure = pcall(function()
            ui.await(tuning.save({ values = { ["limits.depth"] = 5 } }))
        end)
        assert(not ok and failure.code == "invalid_argument")
        assert(not tuning.status().reverted)
    "#;
    run(&folder, body, &["tuning.read", "tuning.write"]);
    assert_eq!(folder.open().section("insights")["detail_rate"], 0.5);
    let body = r#"
        assert(#tuning.status().values == 5)
        local ok, failure = pcall(tuning.reset, {})
        assert(not ok and failure.code == "denied")
    "#;
    run(&folder, body, &["tuning.read"]);
}

/// The plugin and a module that keeps the CPU busy.
#[derive(Clone)]
struct Busy(Tuning, Arc<ManualClock>, ModuleSpec);

impl Plugin for Busy {
    fn id(&self) -> &'static str {
        "@perigee/tuning"
    }
    fn api(&self) -> VersionRange {
        TuningPlugin::new(self.0.clone()).api()
    }
    fn register(&self, r: &mut Registrar) -> Result<(), PluginError> {
        r.module(Arc::new(self.clone()));
        TuningPlugin::new(self.0.clone()).register(r)
    }
}

impl ModuleFactory for Busy {
    fn spec(&self) -> &ModuleSpec {
        &self.2
    }
    fn open(&self, _: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(self.clone()))
    }
}

impl Module for Busy {
    fn call(&mut self, _: &mut Call<'_>, _: OpId, args: Value) -> Result<Reply, ModuleFault> {
        if let Value::Number(ms) = args {
            self.1.work(ms as u64);
        }
        Ok(Reply::Ready(Value::Null))
    }
}

/// The message that the pack ended with.
fn ending(body: &str) -> String {
    let folder = Folder::new();
    let tuning = folder.open();
    let clock = Arc::new(ManualClock::new());
    let spec = ModuleSpec {
        name: "@test/busy".into(),
        version: Version::new(1, 0),
        doc: String::new(),
        platforms: vec![],
        grants: vec![],
        limits: Default::default(),
        ops: vec![ModuleOpSpec::new(1, "busy", OpMode::Sync)],
    };
    let source = format!(
        r#"--!nocheck
local ui = require("@perigee/std")
local tuning = require("@perigee/tuning")
local function busy(ms) ui.call_sync("@test/busy", 1, ms) end
local function limit(ms) ui.await(tuning.save({{ values = {{ ["limits.turn_ms"] = ms }} }})) end
return function()
    ui.spawn(function()
        {body}
        error("the end")
    end)
    return ui.Show({{ when = function() return false end, render = function() error("unreachable") end }})
end"#
    );
    let limits = tuning.limits();
    let (mut engine, _) = host::start_at(
        clock.clone(),
        limits,
        Busy(tuning, clock, spec),
        &["@perigee/tuning", "@test/busy"],
        &source,
        &["tuning.read", "tuning.write"],
        true,
    );
    for _ in 0..200_000 {
        engine.settle();
        if engine.handle.usage().headless_contexts.used == 0 {
            return host::FAILURE.take();
        }
        std::thread::yield_now();
    }
    panic!("the pack never finished");
}

#[test]
fn a_running_script_gets_the_new_time_with_its_next_turn() {
    let survives = |body| ending(body).ends_with("a script failed");
    // The default is 250 ms.
    assert!(!survives("limit(250) busy(600)"));
    assert!(survives("limit(1000) busy(600)"));
    assert!(survives("limit(1000) limit(250) busy(200)"));
    assert!(!survives("limit(1000) limit(100) busy(200)"));
}
