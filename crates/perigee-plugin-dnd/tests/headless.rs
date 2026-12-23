#![forbid(unsafe_code)]
#[path = "../../../tests/native-host/headless.rs"]
mod host;
use perigee_core::Manual;
use perigee_plugin_dnd::{DndPlugin, MAX_WINDOWS, testing::FakeDndActions};
use std::sync::Arc;

fn start(fake: &Arc<FakeDndActions>, body: &str, allowed: bool) -> Manual {
    let source = format!(
        r#"--!strict
local ui = require("@perigee/std")
local dnd = require("@perigee/dnd")
type Window = {{ from_ms: number, to_ms: number, label: string }}
local function set(name: string, windows: {{ Window }}): boolean
    return ui.await(dnd.set_rule({{ name = name, trigger_description = "In class", windows = windows }}))
end
local function fails(code: string, call: () -> ())
    local ok, err = pcall(call)
    assert(not ok and err.code == code, `expected {{code}}`)
end
return function()
    ui.spawn(function()
        {body}
    end)
    return ui.Show({{ when = function() return false end, render = function() error("unreachable") end }})
end"#
    );
    host::start(DndPlugin::new(fake.clone()), &source, &["dnd.use"], allowed).0
}

fn settle(engine: &mut Manual, done: impl Fn() -> bool) {
    for _ in 0..200_000 {
        engine.settle();
        if done() || engine.handle.usage().headless_contexts.used == 0 {
            break;
        }
        std::thread::yield_now();
    }
    assert!(done(), "the pack stopped early");
}

/// Runs the body until it sets a rule called `done`.
fn run(fake: &Arc<FakeDndActions>, body: &str) {
    let body = format!("{body}\n        assert(set(\"done\", {{}}))");
    settle(&mut start(fake, &body, true), || named(fake, "done"));
}

fn named(fake: &FakeDndActions, name: &str) -> bool {
    fake.rule().is_some_and(|rule| rule.name == name)
}

const CLASSES: &str = r#"assert(set("Classes", {
            { from_ms = 500, to_ms = 600, label = "Chemistry" },
            { from_ms = 100, to_ms = 200, label = "Maths" },
            { from_ms = 150, to_ms = 180, label = "Quiz" },
            { from_ms = 200, to_ms = 300, label = "Physics" },
        }))"#;

fn classes(fake: &Arc<FakeDndActions>) {
    settle(&mut start(fake, CLASSES, true), || named(fake, "Classes"));
}

#[test]
fn windows_reach_the_host_as_one_schedule() {
    let fake = Arc::new(FakeDndActions::new());
    classes(&fake);
    let rule = fake.rule().unwrap();
    assert_eq!(rule.trigger_description, "In class");
    assert_eq!(rule.windows.len(), 4);
    assert_eq!(fake.spans(), [(100, 300), (500, 600)]);

    let active: Vec<_> = [99, 100, 199, 200, 299, 300, 500, 600]
        .into_iter()
        .filter(|&at| fake.is_active_at(at))
        .collect();
    assert_eq!(active, [100, 199, 200, 299, 500]);
    let labels = [120, 160, 190, 250, 400].map(|at| fake.active_label_at(at));
    assert_eq!(
        labels.each_ref().map(|label| label.as_deref()),
        [
            Some("Maths"),
            Some("Quiz"),
            Some("Maths"),
            Some("Physics"),
            None
        ]
    );
    let next = [0, 100, 299, 300, 500, 600].map(|at| fake.next_transition_after(at));
    assert_eq!(
        next,
        [Some(100), Some(300), Some(300), Some(500), Some(600), None]
    );
}

#[test]
fn a_new_schedule_replaces_the_old_one_and_removal_clears_it() {
    let fake = Arc::new(FakeDndActions::new());
    classes(&fake);
    run(
        &fake,
        r#"assert(set("Exam", { { from_ms = 900, to_ms = 950, label = "Exam" } }))
        fails("invalid_argument", function()
            set("Broken", { { from_ms = 5, to_ms = 5, label = "" } })
        end)
        fails("invalid_argument", function() set("", {}) end)
        assert(ui.await(dnd.remove_rule()))"#,
    );
    assert_eq!(fake.spans(), []);
}

#[test]
fn a_full_schedule_fits_one_call() {
    let fake = Arc::new(FakeDndActions::new());
    let body = format!(
        r#"local windows: {{ Window }} = {{}}
        for at = 1, {MAX_WINDOWS} do
            windows[at] = {{ from_ms = 1800000000000 + at * 10, to_ms = 1800000000005 + at * 10, label = string.rep("l", 128) }}
        end
        local name = string.rep("n", 128)
        assert(ui.await(dnd.set_rule({{ name = name, trigger_description = string.rep("t", 256), windows = windows }})))"#
    );
    settle(&mut start(&fake, &body, true), || fake.rule().is_some());
    assert_eq!(fake.spans().len(), MAX_WINDOWS);
}

#[test]
fn a_rule_the_user_turned_off_stays_off() {
    let fake = Arc::new(FakeDndActions::new());
    assert!(!fake.set_rule_enabled(false));
    classes(&fake);
    assert!(fake.is_active_at(150));
    assert!(fake.set_rule_enabled(false));
    classes(&fake);
    assert!(!fake.is_active_at(150));
    assert_eq!(fake.active_label_at(150), None);
    assert!(fake.set_rule_enabled(true));
    assert!(fake.is_active_at(150));
}

#[test]
fn without_access_nothing_changes() {
    let fake = Arc::new(FakeDndActions::new());
    classes(&fake);
    fake.set_granted(false);
    assert!(fake.rule().is_none());
    let mut engine = start(
        &fake,
        r#"local status = ui.await(dnd.status())
        assert(status.supported and not status.granted)
        assert(not set("Refused", {}))
        while not ui.await(dnd.status()).granted do end
        set("done", {})"#,
        true,
    );
    // Only the loop asks this often, so the refusal came before.
    let enough = fake.asked() + 20;
    settle(&mut engine, || fake.asked() >= enough);
    assert!(fake.rule().is_none());
    fake.set_granted(true);
    settle(&mut engine, || named(&fake, "done"));
}

#[test]
fn every_call_needs_the_grant() {
    let calls = [
        CLASSES,
        "ui.await(dnd.status()) set(\"status\", {})",
        "ui.await(dnd.remove_rule())",
    ];
    for call in calls {
        let fake = Arc::new(FakeDndActions::new());
        run(&fake, "");
        // The refusal ends the job.
        let mut engine = start(&fake, call, false);
        let ended = |engine: &Manual| engine.handle.usage().headless_contexts.used == 0;
        for _ in 0..200_000 {
            engine.settle();
            if ended(&engine) {
                break;
            }
            std::thread::yield_now();
        }
        assert!(ended(&engine), "{call}");
        assert!(named(&fake, "done"), "{call}");
    }
}

#[test]
fn jobs_cannot_open_the_settings() {
    let fake = Arc::new(FakeDndActions::new());
    run(
        &fake,
        r#"fails("unavailable", function() ui.await(dnd.open_access_settings()) end)"#,
    );
    assert_eq!(fake.settings_opened(), 0);
}
