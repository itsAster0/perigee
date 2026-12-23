#![forbid(unsafe_code)]
#[path = "../../../tests/native-host/headless.rs"]
mod host;
use perigee_core::Manual;
use perigee_plugin_calendar::{
    CalendarPlugin, MAX_EVENTS, modules::calendar::StatusResult, testing::FakeCalendarActions,
};
use std::sync::Arc;

fn start(fake: &Arc<FakeCalendarActions>, body: &str, allowed: bool) -> Manual {
    let source = format!(
        r##"--!strict
local ui = require("@perigee/std")
local calendar = require("@perigee/calendar")
type Event = {{
    key: string, title: string, start_ms: number, end_ms: number,
    all_day: boolean?, location: string?, description: string?,
}}
local DAY = 86400000
local function event(key: string, start_ms: number, end_ms: number): Event
    return {{ key = key, title = key, start_ms = start_ms, end_ms = end_ms }}
end
local function sync(from_ms: number, events: {{ Event }}, zone: string?): string
    local n = ui.await(calendar.sync({{
        name = "Classes", time_zone = zone or "Asia/Kolkata", from_ms = from_ms, events = events,
    }}))
    return `{{n.inserted}} {{n.updated}} {{n.deleted}} {{n.unchanged}}`
end
local function same(got: string, want: string)
    assert(got == want, `{{got}}, not {{want}}`)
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
end"##
    );
    let plugin = CalendarPlugin::new(fake.clone());
    host::start(plugin, &source, &["calendar.use"], allowed).0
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

fn named(fake: &FakeCalendarActions, name: &str) -> bool {
    fake.calendar()
        .is_some_and(|calendar| calendar.name == name)
}

/// Runs the body, then renames the calendar, which keeps all its events.
fn run(fake: &Arc<FakeCalendarActions>, body: &str) {
    let body = format!(
        r#"{body}
        ui.await(calendar.sync({{ name = "done", time_zone = "UTC", from_ms = 253402300799999, events = {{}} }}))"#
    );
    settle(&mut start(fake, &body, true), || named(fake, "done"));
}

fn keys(fake: &FakeCalendarActions) -> Vec<String> {
    let events = fake.calendar().unwrap().events;
    events.into_iter().map(|e| e.event.key).collect()
}

#[test]
fn a_sync_writes_only_what_differs() {
    let fake = Arc::new(FakeCalendarActions::new());
    run(
        &fake,
        r#"local maths, physics, exam = event("maths", 100, 200), event("physics", 300, 400), event("exam", 0, DAY)
        exam.all_day = true
        same(sync(0, { maths, physics, exam }), "3 0 0 0")
        same(sync(0, { exam, maths, physics }), "0 0 0 3")
        maths.location = ""
        same(sync(0, { maths, physics, exam }), "0 0 0 3")
        maths.location = "Room 4"
        same(sync(0, { maths, physics, exam }), "0 1 0 2")
        -- An all-day event has no zone of its own.
        same(sync(0, { maths, physics, exam }, "Europe/Paris"), "0 2 0 1")
        same(sync(0, { maths, event("lab", 500, 600) }, "Europe/Paris"), "1 0 2 1")"#,
    );
    assert_eq!(keys(&fake), ["maths", "lab"]);
    let maths = fake.event("maths").unwrap();
    assert_eq!(maths.location.as_deref(), Some("Room 4"));
}

#[test]
fn events_that_ended_before_from_ms_stay() {
    let fake = Arc::new(FakeCalendarActions::new());
    run(
        &fake,
        r#"local old, edge, new = event("old", 100, 199), event("edge", 100, 200), event("new", 300, 400)
        same(sync(0, { old, edge, new }), "3 0 0 0")
        -- An event that ends at from_ms is still managed.
        same(sync(200, { new }), "0 0 1 1")
        -- A past event is neither changed nor added.
        old.title = "Changed"
        same(sync(200, { old, event("missed", 1, 2), new }), "0 0 0 1")
        -- One that is still managed can move into the past.
        new.start_ms, new.end_ms = 50, 60
        same(sync(200, { new }), "0 1 0 0")
        same(sync(200, { new }), "0 0 0 0")
        same(sync(200, {}), "0 0 0 0")"#,
    );
    assert_eq!(keys(&fake), ["old", "new"]);
    assert_eq!(fake.event("old").unwrap().title, "old");
}

#[test]
fn a_color_stays_until_another_one_replaces_it() {
    let fake = Arc::new(FakeCalendarActions::new());
    run(
        &fake,
        r##"ui.await(calendar.sync({ name = "Classes", color = "#1A73E8", time_zone = "UTC", from_ms = 0, events = {} }))"##,
    );
    let calendar = fake.calendar().unwrap();
    assert_eq!(calendar.color.as_deref(), Some("#1A73E8"));
}

#[test]
fn removal_tells_whether_there_was_a_calendar() {
    let fake = Arc::new(FakeCalendarActions::new());
    run(
        &fake,
        r#"assert(not ui.await(calendar.remove()))
        sync(0, { event("maths", 100, 200) })
        assert(ui.await(calendar.remove()))
        assert(not ui.await(calendar.remove()))"#,
    );
    assert_eq!(keys(&fake), [""; 0]);
}

#[test]
fn a_broken_sync_changes_nothing() {
    let fake = Arc::new(FakeCalendarActions::new());
    run(
        &fake,
        r#"sync(0, { event("maths", 100, 200) })
        local late = event("late", 0, DAY + 1)
        late.all_day = true
        local broken: { { Event } } = {
            { event("", 1, 2) },
            { event("empty", 2, 2) },
            { event("twice", 1, 2), event("twice", 3, 4) },
            { late },
        }
        for _, events in broken do
            fails("invalid_argument", function() sync(0, events) end)
        end
        fails("invalid_argument", function() sync(0, {}, "") end)
        fails("invalid_argument", function()
            ui.await(calendar.sync({ name = "Classes", color = "blue", time_zone = "UTC", from_ms = 0, events = {} }))
        end)
        same(sync(0, { event("maths", 100, 200) }), "0 0 0 1")"#,
    );
}

#[test]
fn a_full_calendar_fits_one_call() {
    let fake = Arc::new(FakeCalendarActions::new());
    let body = format!(
        r#"local events: {{ Event }} = {{}}
        for at = 1, {MAX_EVENTS} do
            events[at] = {{
                key = `class-{{at}}`, title = string.rep("t", 60), all_day = false,
                start_ms = 1800000000000 + at * 10, end_ms = 1800000000005 + at * 10,
                location = string.rep("l", 40), description = string.rep("d", 80),
            }}
        end
        same(sync(0, events), "{MAX_EVENTS} 0 0 0")
        same(sync(0, events), "0 0 0 {MAX_EVENTS}")
        events[{MAX_EVENTS} + 1] = event("more", 1, 2)
        fails("invalid_argument", function() sync(0, events) end)"#
    );
    run(&fake, &body);
    assert_eq!(keys(&fake).len(), MAX_EVENTS);
}

#[test]
fn without_access_changes_are_denied() {
    for status in [StatusResult::Denied, StatusResult::Undetermined] {
        let fake = Arc::new(FakeCalendarActions::new());
        run(&fake, r#"sync(0, { event("maths", 100, 200) })"#);
        let before = fake.calendar();
        fake.set_status(status);
        let mut engine = start(
            &fake,
            r#"assert(ui.await(calendar.status()) ~= "granted")
            fails("denied", function() sync(0, {}) end)
            fails("denied", function() ui.await(calendar.remove()) end)
            while ui.await(calendar.status()) ~= "granted" do end
            sync(0, {})"#,
            true,
        );
        // Only the last loop asks this often, so every refusal came before.
        let enough = fake.asked() + 20;
        settle(&mut engine, || fake.asked() >= enough);
        assert_eq!(fake.calendar(), before);
        fake.set_status(StatusResult::Granted);
        settle(&mut engine, || named(&fake, "Classes"));
        assert_eq!(keys(&fake), [""; 0]);
    }
}

#[test]
fn every_call_needs_the_grant() {
    let calls = [
        "sync(0, {})",
        "ui.await(calendar.status()) sync(0, {})",
        "ui.await(calendar.remove())",
    ];
    for call in calls {
        let fake = Arc::new(FakeCalendarActions::new());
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
fn jobs_cannot_ask_for_access() {
    let fake = Arc::new(FakeCalendarActions::new());
    run(
        &fake,
        r#"fails("unavailable", function() ui.await(calendar.request()) end)"#,
    );
    assert_eq!(fake.prompts(), 0);
}
