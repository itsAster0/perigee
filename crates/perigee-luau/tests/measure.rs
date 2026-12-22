//! What the script runtime reports about the time it takes.

#![forbid(unsafe_code)]

mod common;

use common::{Screen, setup};
use perigee_test::ManualClock;
use perigee_types::error::FaultCode;

fn measured(body: &str) -> Screen {
    let mut screen = Screen::new(true);
    screen.measure(true);
    screen
        .start(&[("main.luau", &setup(body))])
        .unwrap_or_else(|fault| panic!("{}", fault.diagnostic.message()));
    screen
}

const COUNTER: &str = r#"
    local count, set_count = ui.signal(0)
    ui.effect(function()
        count()
    end)
    local function press()
        set_count(ui.untrack(count) + 1)
    end
    local function details()
        return ui.Text({ text = "details" })
    end
    return ui.View({
        ui.Button({ label = "add", on_press = press }),
        ui.Show({ when = function() return count() > 0 end, render = details }),
    })"#;

#[test]
fn builds_events_and_effects_are_named_after_their_functions() {
    let mut screen = measured(COUNTER);
    let mount = screen.spans();
    assert!(mount.contains(&"effect main.luau:3".into()), "{mount:?}");
    assert!(mount.contains(&"build main.luau:1".into()), "{mount:?}");
    screen.press("add");
    let mut press = screen.spans();
    press.sort();
    assert_eq!(
        press,
        [
            "build main.luau:9 details",
            "effect main.luau:3",
            "event main.luau:6 press"
        ]
    );
}

#[test]
fn nothing_is_measured_unless_somebody_asks() {
    let mut screen = Screen::of(COUNTER);
    screen.press("add");
    assert!(screen.spans().is_empty());
    screen.measure(true);
    screen.press("add");
    assert!(!screen.spans().is_empty());
    screen.measure(false);
    screen.press("add");
    assert!(screen.spans().is_empty());
}

#[test]
fn a_task_reports_each_step_and_a_span_adds_up_its_waits() {
    let mut screen = measured(
        r#"
        ui.spawn(function()
            local value = ui.span("load", function()
                local ok, failure = pcall(function()
                    ui.await(ui.sleep(30))
                    error("no")
                end)
                assert(not ok and string.find(tostring(failure), "no"))
                ui.await(ui.sleep(20))
                return 7
            end)
            assert(value == 7)
        end)
        return ui.View({})"#,
    );
    screen.advance(100).unwrap();
    let spans = screen.spans();
    let of = |kind: &str| -> Vec<_> { spans.iter().filter(|it| it.starts_with(kind)).collect() };
    assert_eq!(
        of("task"),
        [
            "task main.luau:2",
            "task main.luau:2 waited 30",
            "task main.luau:2 waited 20"
        ]
    );
    assert_eq!(of("custom"), ["custom load waited 50"]);
}

#[test]
fn a_span_outside_a_task_measures_and_passes_errors_on() {
    let mut screen = measured(
        r#"
        assert(ui.span("a/b-1.c", function() return 3 end) == 3)
        local ok, failure = pcall(ui.span, "bad", function() error("told") end)
        assert(not ok and string.find(tostring(if type(failure) == "table" then failure.message else failure), "told"))
        for _, name in { "", "has space", string.rep("a", 65) } do
            assert(not pcall(ui.span, name, function() return nil end), name)
        end
        return ui.View({})"#,
    );
    let spans = screen.spans();
    assert_eq!(spans[..2], ["custom a/b-1.c", "custom bad script"]);
}

#[test]
fn pages_are_named_after_their_route() {
    let mut screen = measured(
        r#"
        local stack = ui.nav.create_stack({ routes = { home = true, item = true }, initial = "home" })
        local function page() return ui.Text({ text = "page" }) end
        return ui.View({
            ui.Button({ label = "go", on_press = function() stack.push("item", { id = "private" }) end }),
            ui.For({ each = stack.mounted_entries, key = function(entry) return entry.instance_id end, render = page }),
        })"#,
    );
    assert!(screen.spans().contains(&"build nav.home".into()));
    screen.press("go");
    let spans = screen.spans();
    assert!(spans.contains(&"build nav.item".into()), "{spans:?}");
    assert!(!spans.iter().any(|span| span.contains("private")));
}

/// A mounted screen whose turns end after a while, however little they do.
fn rushed(body: &str) -> Screen {
    let mut screen = Screen::with_clock(true, ManualClock::ticking(1));
    screen.measure(true);
    if let Err(fault) = screen.start(&[("main.luau", &setup(body))]) {
        panic!("{}", fault.diagnostic.message());
    }
    screen.spans();
    screen
}

#[test]
fn a_stopped_turn_names_everything_that_was_running() {
    let mut screen = rushed(
        r#"
        local on, set_on = ui.signal(false)
        local function forever()
            ui.span("finished", function() return nil end)
            ui.span("parse", function()
                -- Catching the end of the turn doesn't help.
                while true do pcall(function() while true do end end) end
            end)
        end
        local function details()
            forever()
            return ui.Text({ text = "never" })
        end
        return ui.View({
            ui.Button({ label = "go", on_press = function() set_on(true) end }),
            ui.Show({ when = on, render = details }),
        })"#,
    );
    let fault = screen.try_press("go").expect_err("it never ends");
    assert_eq!(fault.fault.code, FaultCode::Deadline);
    assert_eq!(
        screen.spans(),
        [
            "event main.luau:15 on_press",
            "custom finished",
            "custom parse deadline",
            "build main.luau:10 details deadline",
        ]
    );
}

#[test]
fn a_task_that_waited_is_named_too() {
    let mut screen = rushed(
        r#"
        ui.spawn(function()
            ui.span("load", function() ui.await(ui.sleep(5)) end)
            while true do end
        end)
        return ui.View({})"#,
    );
    let fault = screen.advance(10).expect_err("it never ends");
    assert_eq!(fault.fault.code, FaultCode::Deadline);
    assert_eq!(
        screen.spans(),
        ["custom load waited 5", "task main.luau:2 deadline"]
    );
}

#[test]
fn a_script_without_memory_is_named_and_nothing_is_without_measuring() {
    const GROW: &str = r#"
        local kept = {}
        local function grow()
            while true do table.insert(kept, table.create(10000, 1)) end
        end
        return ui.Button({ label = "go", on_press = grow })"#;
    let mut screen = measured(GROW);
    screen.spans();
    let fault = screen.try_press("go").expect_err("it needs too much");
    assert_eq!(fault.fault.code, FaultCode::Limit);
    assert_eq!(screen.spans(), ["event main.luau:3 grow limit"]);

    let mut screen = Screen::of(GROW);
    assert!(screen.try_press("go").is_err());
    assert!(screen.spans().is_empty());
}

#[test]
fn a_turn_that_is_stopped_early_says_why_it_ran_and_where() {
    let mut screen = rushed(
        r#"
        local on, set_on = ui.signal(false)
        local function total()
            while on() do end
            return "0"
        end
        return ui.View({
            ui.Button({ label = "go", on_press = function() set_on(true) end }),
            ui.Text({ text = total }),
        })"#,
    );
    let fault = screen.try_press("go").expect_err("it never ends");
    assert_eq!(fault.fault.code, FaultCode::Deadline);
    assert_eq!(
        screen.spans(),
        [
            "event main.luau:8 on_press",
            "turn event main.luau:3 total deadline"
        ]
    );
}
