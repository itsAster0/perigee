//! The standard library over a real tree. Cases about values alone are in `lua/tests`.

#![forbid(unsafe_code)]

mod common;

use std::sync::Arc;

use common::{Screen, ending, setup};
use perigee_builtins::components::text;
use perigee_types::shared::id;
use perigee_types::value::{Color, ColorRole, Length};
use perigee_types::wire::Op;
use perigee_types::{Env, PropValue, Value};
use perigee_vm::ScriptInput;

const RUNNER: &str = r#"
local ui = require("@perigee/std")
local cases = require("./cases")
return function(input)
	local name = ui.untrack(input)
	if name == nil then
		local names = {}
		for name in cases do table.insert(names, name) end
		return ui.Text({ text = table.concat(names, "\n") })
	end
	local steps = cases[name]()
	local at = 0
	return ui.View({
		ui.Button({
			label = "step",
			on_press = function()
				at += 1
				if steps[at] then steps[at]() end
			end,
		}),
		ui.Text({ text = tostring(#steps) }),
		steps.screen or ui.View({}),
	})
end"#;

#[test]
fn luau_cases() {
    let cases = include_str!("../../../lua/tests/signals.test.luau");
    let files = [("main.luau", RUNNER), ("cases.luau", cases)];
    let names = Screen::mount(&files).expect("a list").texts().remove(0);
    let mut failed = Vec::new();
    for name in names.lines() {
        let run = || {
            let mut screen = Screen::mount_with(&files, Some(name.into()))?;
            let steps: usize = screen.texts()[1].parse().expect("a number");
            assert!(steps > 0, "{name} has no steps");
            (0..steps).try_for_each(|_| screen.try_press("step").map(drop))
        };
        if let Err(fault) = run() {
            failed.push(format!("{name}: {}", fault.diagnostic.message()));
        }
    }
    assert!(names.lines().count() > 15, "{names}");
    assert!(failed.is_empty(), "{failed:#?}");
}

fn refusal(body: &str) -> String {
    ending(Screen::try_of(body))
}

fn number(value: f64) -> Option<PropValue> {
    Some(PropValue::Length(Length::Fixed(value)))
}

// Components

#[test]
fn counter_update_touches_one_node() {
    let mut screen = Screen::of(
        "local count, set = ui.signal(0)
        return ui.View({
            ui.Text({ text = function() return `Count {count()}` end }),
            ui.Text({ text = 'other' }),
            ui.Button({ label = 'Add', on_press = function() set(count() + 1) end }),
        })",
    );
    assert_eq!(screen.texts(), ["Count 0", "other", "Add"]);
    let id = screen.find("Count 0").expect("the counter");
    let props = [(text::TEXT, PropValue::Str("Count 1".into()))].into();
    assert_eq!(screen.press("Add"), [Op::Set { id, props }]);
    assert_eq!(screen.warnings(), [""; 0]);
}

#[test]
fn repeated_writes_dedup_and_handlers_wait_for_a_press() {
    let mut screen = Screen::of(
        "local n, set = ui.signal(0)
        local runs = 0
        return ui.View({
            ui.Text({ text = function() runs += 1 return `{n()} after {runs}` end }),
            ui.Button({ label = 'Go', on_press = function() set(1) set(2) set(3) end }),
        })",
    );
    assert_eq!(screen.texts(), ["0 after 1", "Go"]);
    assert_eq!(screen.press("Go").len(), 1);
    assert_eq!(screen.texts(), ["3 after 2", "Go"]);
}

#[test]
fn unknown_and_missing_props_are_refused() {
    for (body, message) in [
        (
            "return ui.Button({ label = 'Go', on_pres = error })",
            "@perigee/button · on_pres · no such prop. Did you mean `on_press`?",
        ),
        (
            "return ui.Button({ on_press = function() end })",
            "@perigee/button · label · required",
        ),
        (
            "return ui.Button({ label = 'Go', on_press = 'go' })",
            "@perigee/button · on_press · expected function, received string",
        ),
        (
            "return ui.View({ style = { paddding = 4 } })",
            "@perigee/view · style · paddding · no such prop. Did you mean `padding`?",
        ),
        (
            "return ui.View({ style = { padding = 4, padding_x = 8 } })",
            "padding and padding_x both set padding_",
        ),
        (
            "return ui.Text({ text = 'a', style = { padding = 4 } })",
            "@perigee/text · style · padding · no such prop",
        ),
        (
            "return ui.View({ style = { gap = -4 } })",
            "_gap · out of range",
        ),
        (
            "return ui.Text({ text = 5 })",
            "@perigee/text · text · expected string or spans, received number. Use tostring()",
        ),
        (
            "return ui.Text({ text = { { text = error } } })",
            "@perigee/text · text · it contains a function",
        ),
        (
            "return ui.Text({ text = { { text = 'a' }, extra = 1 } })",
            "@perigee/text · text · it mixes a list with named fields",
        ),
        (
            "return ui.View(setmetatable({}, { __index = {} }))",
            "@perigee/view · expected a plain table",
        ),
        (
            "return ui.View()",
            "@perigee/view · expected a table, received nil",
        ),
    ] {
        let found = refusal(body);
        assert!(found.contains(message), "{found}");
        assert!(found.starts_with("invalid_prop in "), "{found}");
        assert!(found.contains(": main.luau:1: "), "{found}");
    }
}

#[test]
fn bad_children_are_refused_before_anything_is_staged() {
    for (body, message) in [
        (
            "return ui.View({ ui.View({}), nil, ui.View({}) })",
            "a child is missing. Use Show",
        ),
        (
            "return ui.View({ [2] = ui.View({}) })",
            "a child is missing",
        ),
        (
            "return ui.View({ 'words' })",
            "child 1 of @perigee/view must be a component, received a string",
        ),
        (
            "return ui.View({ { kind = 'node' } })",
            "must be a component, received a table",
        ),
        (
            "local a = ui.View({}) return ui.View({ a, a })",
            "already in another place",
        ),
        (
            "return ui.Text({ text = 'a', ui.View({}) })",
            "@perigee/text takes no children",
        ),
        (
            "",
            "what the screen returns must be a component, received nothing",
        ),
        (
            "return ui.For({ each = function() return { 1, 2 } end, key = tostring, render = function() return ui.View({}) end })",
            "a screen has one root",
        ),
    ] {
        let found = refusal(body);
        assert!(found.contains(message), "{found}");
        assert!(found.starts_with("invalid_child in "), "{found}");
    }

    // With something wrong in a later child, the first ones never reach the tree.
    let screen = Screen::of(
        "local on, set = ui.signal(false)
        return ui.View({
            ui.Button({ label = 'Go', on_press = function() set(true) end }),
            ui.Catch({
                render = function()
                    return ui.View({ ui.Text({ text = 'fine' }), if on() then 5 else nil, ui.View({}) })
                end,
                fallback = function() return ui.Text({ text = 'sorry' }) end,
            }),
        })",
    );
    assert_eq!(screen.texts(), ["Go", "sorry"]);
    assert_eq!(screen.tree.len(), 3, "no leftovers");
}

#[test]
fn bad_getter_results_name_the_binding_and_no_value() {
    let main = "local ui = require('@perigee/std')
local secret = require('./secret')
return function()
    return ui.View({
        ui.Button({ label = 'Go', on_press = function() secret.set(12345) end }),
        secret.Card(),
    })
end";
    let secret = "local ui = require('@perigee/std')
local value, set = ui.signal('fine' :: any)
return {
    set = set,
    Card = function()
        return ui.Text({
            role = 'title',
            text = function() return value() end,
        })
    end,
}";
    let mut screen =
        Screen::mount(&[("main.luau", main), ("secret.luau", secret)]).expect("a mount");
    let message = ending(screen.try_press("Go"));
    assert_eq!(
        message,
        "invalid_prop in getter: secret.luau:8: @perigee/text · text · \
         expected string or spans, received number. Use tostring()"
    );
    assert!(!message.contains("12345"));
}

#[test]
fn style_layers_merge_field_by_field() {
    let mut screen = Screen::of(
        "local compact, set_compact = ui.signal(false)
        local own, set_own = ui.signal(nil :: number?)
        local base = { padding = 12, clip = false, background = ui.accent.fill }
        local small = { padding = 8 }
        local function step(label, run) return ui.Button({ label = label, on_press = run }) end
        return ui.View({
            ui.View({
                style = function()
                    return ui.merge(
                        base,
                        if compact() then small else nil,
                        if own() then { padding_x = own() } else nil
                    )
                end,
                ui.Text({ text = 'inside' }),
            }),
            step('compact', function() set_compact(true) end),
            step('zero', function() set_own(0) end),
            step('clear', function() set_own(nil) end),
            step('normal', function() set_compact(false) end),
            step('check', function() assert(base.padding == 12 and base.padding_top == nil) end),
        })",
    );
    let padding = |screen: &Screen| {
        let records = screen.records();
        let panel = &records[1].props;
        assert_eq!(panel.get(&id::CLIP), Some(&PropValue::Bool(false)));
        [id::PADDING_START, id::PADDING_TOP].map(|prop| panel.get(&prop).cloned())
    };
    assert_eq!(padding(&screen), [number(12.0), number(12.0)]);
    screen.press("compact");
    assert_eq!(padding(&screen), [number(8.0), number(8.0)]);
    screen.press("zero");
    assert_eq!(padding(&screen), [number(0.0), number(8.0)]);
    screen.press("clear");
    assert_eq!(padding(&screen), [number(8.0), number(8.0)]);
    screen.press("normal");
    assert_eq!(padding(&screen), [number(12.0), number(12.0)]);
    screen.press("check");
}

#[test]
fn absent_style_fields_are_reset() {
    let mut screen = Screen::of(
        "local on, set = ui.signal(true)
        return ui.View({
            style = function() return if on() then { gap = 4, clip = false } else { clip = false } end,
            ui.Button({ label = 'Go', on_press = function() set(false) end }),
        })",
    );
    let root = screen.records()[0].id;
    let reset = |prop| Op::Reset { id: root, prop };
    assert_eq!(
        screen.press("Go"),
        [reset(id::ROW_GAP), reset(id::COLUMN_GAP)]
    );
}

#[test]
fn signal_read_outside_scope_warns() {
    let main = "local ui = require('@perigee/std')
return function()
    local n, set = ui.signal(0)
    local twice = ui.computed(function() return n() * 2 end)
    ui.untrack(n)
    for _ = 1, 3 do
        n()
    end
    return ui.View({
        ui.Text({ text = tostring(twice()) }),
        ui.Text({ text = function() return tostring(n()) end }),
        ui.Button({ label = 'Go', on_press = function() set(n() + 1) end }),
    })
end";
    let mut screen = Screen::mount(&[("main.luau", main)]).expect("a mount");
    screen.press("Go");
    let warnings = screen.warnings();
    assert_eq!(warnings.len(), 2, "{warnings:#?}");
    assert!(warnings[0].starts_with("main.luau:7: this reads a signal once"));
    assert!(warnings[1].starts_with("main.luau:10: "));

    let mut release = Screen::new(false);
    release.start(&[("main.luau", main)]).expect("a mount");
    assert_eq!(release.warnings(), [""; 0]);
}

// Show and For

const ROWS: &str = "local items, set = ui.signal({
            { id = 'a', title = 'A' }, { id = 'b', title = 'B' }, { id = 'c', title = 'C' },
        })
        local log, note = ui.signal('')
        local function step(label, run) return ui.Button({ label = label, on_press = run }) end
        local a, b, c = unpack(items())
        return ui.View({
            ui.For({
                each = items,
                key = function(item) return item.id end,
                render = function(item)
                    ui.on_cleanup(function() note(log() .. '-' .. item().id) end)
                    return ui.Button({
                        label = function() return item().title end,
                        on_press = function() note(log() .. '+' .. item().title) end,
                    })
                end,
            }),
            ui.Text({ text = function() return 'log ' .. log() end }),
            step('reverse', function() set({ c, b, a }) end),
            step('last first', function() set({ c, a, b }) end),
            step('rename', function() set({ a, { id = 'b', title = 'B2' }, c }) end),
            step('drop', function() set({ a, c }) end),
            step('add', function() set({ a, { id = 'd', title = 'D' }, b, c }) end),
            step('clear', function() set({}) end),
            step('twice', function() set({ a, b, a }) end),
            step('no key', function() set({ a, {} }) end),
            step('not a list', function() set(nil) end),
        })";

fn rows(screen: &Screen) -> String {
    let texts = screen.texts();
    let log = texts.iter().position(|text| text.starts_with("log"));
    texts[..=log.expect("the log")].join(" ")
}

#[test]
fn keyed_for_reorders_with_move_not_recreate() {
    let mut screen = Screen::of(ROWS);
    assert_eq!(rows(&screen), "A B C log ");
    let ops = screen.press("last first");
    assert!(matches!(ops[..], [Op::Move { index: 0, .. }]), "{ops:?}");
    assert_eq!(rows(&screen), "C A B log ");
    let ops = screen.press("reverse");
    assert!(matches!(ops[..], [Op::Move { .. }]), "{ops:?}");
    assert_eq!(rows(&screen), "C B A log ");
}

#[test]
fn same_key_new_item_updates_accessor_and_retires_old_presses() {
    let mut screen = Screen::of(ROWS);
    let row = screen.find("B").expect("the row");
    let before = screen.tree.binding(row).expect("bound");
    let ops = screen.press("rename");
    assert_eq!(rows(&screen), "A B2 C log ");
    assert_eq!(ops.len(), 2, "its label and its binding: {ops:?}");
    assert_eq!(screen.find("B2"), Some(row));
    let after = screen.tree.binding(row).expect("bound");
    assert!(after.generation > before.generation);
    assert_eq!(after.events, before.events);
    screen.press("B2");
    assert_eq!(rows(&screen), "A B2 C log +B2");
}

#[test]
fn key_removal_disposes_once() {
    let mut screen = Screen::of(ROWS);
    let gone = screen.find("B").expect("the row");
    screen.press("drop");
    assert_eq!(rows(&screen), "A C log -b");
    assert_eq!(screen.press_node(gone).expect("ignored"), []);
    screen.press("add");
    assert_eq!(rows(&screen), "A D B C log -b");
    screen.press("clear");
    assert_eq!(rows(&screen), "log -b-c-b-d-a");
    let nodes = screen.tree.len();
    screen.dispose();
    assert!(nodes > 0 && screen.tree.is_empty());
}

#[test]
fn bad_lists_change_nothing() {
    for (press, message) in [
        (
            "twice",
            "duplicate_key in setup: main.luau:10: For · key · items 1 and 3 have the same key",
        ),
        (
            "no key",
            "invalid_prop in setup: main.luau:10: For · key · item 2 needs a string or number, received nil",
        ),
        ("not a list", "invalid_prop in setup: "),
    ] {
        let mut screen = Screen::of(ROWS);
        let found = ending(screen.try_press(press));
        assert!(found.starts_with(message), "{found}");
        assert_eq!(rows(&screen), "A B C log ", "the turn was dropped");
    }
}

#[test]
fn hidden_branches_do_no_work() {
    let mut screen = Screen::of(
        "local shown, show = ui.signal(false)
        local n, set = ui.signal(0)
        local log = {}
        local function step(label, run) return ui.Button({ label = label, on_press = run }) end
        return ui.View({
            ui.Show({
                when = shown,
                render = function()
                    table.insert(log, 'built')
                    ui.effect(function() table.insert(log, n()) end)
                    ui.on_cleanup(function() table.insert(log, 'closed') end)
                    return ui.Text({ text = 'branch' })
                end,
            }),
            ui.Text({ text = 'after' }),
            step('add', function() set(n() + 1) end),
            step('show', function() show(true) end),
            step('hide', function() show(false) end),
            step('check', function()
                local found = table.concat(log, ' ')
                assert(found == 'built 1 2 closed', found)
            end),
        })",
    );
    screen.press("add");
    assert_eq!(screen.find("branch"), None);
    screen.press("show");
    assert_eq!(screen.texts()[..2], ["branch", "after"]);
    screen.press("add");
    assert_eq!(screen.press("show"), [], "it is shown already");
    assert!(matches!(screen.press("hide")[..], [Op::Remove { .. }]));
    assert_eq!(screen.press("add"), []);
    screen.press("check");
}

#[test]
fn late_branches_find_their_place() {
    let mut screen = Screen::of(
        "local on, set = ui.signal({})
        local function part(name)
            return ui.Show({
                when = function() return on()[name] end,
                render = function()
                    return ui.Show({
                        when = function() return true end,
                        render = function() return ui.Text({ text = name }) end,
                    })
                end,
            })
        end
        local function step(label, value)
            return ui.Button({ label = label, on_press = function() set(value) end })
        end
        return ui.View({
            part('1'), part('2'), part('3'), ui.Text({ text = '4' }), part('5'),
            step('last', { ['5'] = true }),
            step('outer', { ['1'] = true, ['3'] = true }),
            step('all', { ['1'] = true, ['2'] = true, ['3'] = true, ['5'] = true }),
        })",
    );
    let order = |screen: &Screen| screen.texts()[..screen.texts().len() - 3].concat();
    assert_eq!(order(&screen), "4");
    for (step, found) in [("last", "45"), ("outer", "134"), ("all", "12345")] {
        screen.press(step);
        assert_eq!(order(&screen), found);
    }
}

// Failures

const PANEL: &str = "local n, set = ui.signal(1)
        local log = {}
        local function step(label, run) return ui.Button({ label = label, on_press = run }) end
        return ui.View({
            ui.Catch({
                render = function()
                    ui.on_cleanup(function() table.insert(log, 'first') end)
                    ui.on_cleanup(function() error('second') end)
                    ui.on_cleanup(function() table.insert(log, 'third') end)
                    return ui.View({
                        ui.Text({ text = function()
                            if n() == 2 then error('private') end
                            return `panel {n()}`
                        end }),
                        step('break', function() error('in the handler') end),
                        ui.Show({
                            when = function() return n() == 5 end,
                            render = function() error({}) end,
                        }),
                    })
                end,
                fallback = function(fault, reset)
                    assert(fault.incident ~= '' and fault.message == nil)
                    reset()
                    return ui.Button({ label = `{fault.code} in {fault.phase}`, on_press = function()
                        reset()
                        reset()
                    end })
                end,
            }),
            ui.Text({ text = function() return `healthy {n()}` end }),
            step('add', function() set(n() + 1) end),
            step('five', function() set(5) end),
            step('log', function()
                local found = table.concat(log, ' ')
                assert(found == 'third first', found)
            end),
        })";

#[test]
fn catch_drains_healthy_sibling_in_same_turn() {
    let mut screen = Screen::of(PANEL);
    assert_eq!(screen.texts()[..3], ["panel 1", "break", "healthy 1"]);
    screen.press("add");
    assert_eq!(screen.texts()[..2], ["script in getter", "healthy 2"]);
    // The failed cleanup didn't stop the others, and the getter is the reason that counts.
    let reports = screen.reports();
    assert_eq!(reports.len(), 2, "{reports:#?}");
    assert!(
        reports
            .iter()
            .any(|report| report.contains("getter: main.luau:12: private"))
    );
    assert!(
        reports
            .iter()
            .any(|report| report.contains("effect: main.luau:8: second"))
    );
    screen.press("log");
}

#[test]
fn every_kind_of_failure_reaches_the_boundary() {
    for (press, label, report) in [
        ("break", "script in event", "main.luau:15: in the handler"),
        ("five", "script in setup", "threw a table"),
    ] {
        let mut screen = Screen::of(PANEL);
        screen.press(press);
        assert_eq!(screen.texts()[0], label);
        assert!(screen.reports().iter().any(|found| found.ends_with(report)));
    }
}

#[test]
fn a_reset_waits_for_its_own_turn_and_counts_once() {
    let mut screen = Screen::of(PANEL);
    screen.press("break");
    let fallback = screen.find("script in event").expect("the fallback");
    assert_eq!(screen.press("script in event"), [], "not yet");
    screen.again().expect("a fresh panel");
    assert_eq!(screen.texts()[..2], ["panel 1", "break"]);
    assert!(screen.dispatch(&ScriptInput::Again).is_ok());
    assert_eq!(screen.press_node(fallback).expect("stale"), []);

    // It fails again, for a reason that is still there, and shows a fresh fallback.
    screen.press("add");
    assert_eq!(screen.texts()[0], "script in getter");
    screen.press("script in getter");
    screen.again().expect("another try");
    assert_eq!(screen.texts()[0], "script in getter");
    screen.press("add");
    screen.press("script in getter");
    screen.again().expect("another try");
    assert_eq!(screen.texts()[0], "panel 3");
}

#[test]
fn catch_discards_staged_subtree() {
    let mut screen = Screen::of(
        "return ui.View({
            ui.Catch({
                render = function()
                    local lost = ui.Button({ label = 'lost', on_press = function() end })
                    return ui.View({ lost, ui.Catch({
                        render = function() error('inner') end,
                        fallback = function() return ui.Text({ text = 'inner fallback' }) end,
                    }), ui.Show({
                        when = function() return true end,
                        render = function() error('outer') end,
                    }) })
                end,
                fallback = function() return ui.Text({ text = 'outer fallback' }) end,
            }),
            ui.Text({ text = 'healthy' }),
        })",
    );
    assert_eq!(screen.texts(), ["outer fallback", "healthy"]);
    assert_eq!(screen.tree.len(), 3);
    assert_eq!(screen.reports().len(), 2);
}

#[test]
fn a_shared_failure_is_one_incident() {
    let mut screen = Screen::of(
        "local n, set = ui.signal(1)
        local shared = ui.computed(function()
            if n() == 2 then error('shared') end
            return n()
        end)
        local function panel(name)
            return ui.Catch({
                render = function()
                    return ui.Text({ text = function() return `{name} {shared()}` end })
                end,
                fallback = function(fault) return ui.Text({ text = fault.incident }) end,
            })
        end
        return ui.View({
            panel('a'), panel('b'),
            ui.Button({ label = 'Go', on_press = function() set(2) end }),
        })",
    );
    assert_eq!(screen.texts(), ["a 1", "b 1", "Go"]);
    screen.press("Go");
    assert_eq!(screen.texts()[0], screen.texts()[1]);
    assert_eq!(screen.reports().len(), 1);
}

#[test]
fn error_in_catch_fallback_terminates_mount() {
    let setup_fails = refusal(
        "return ui.Catch({
            render = function() error('first') end,
            fallback = function() error('second') end,
        })",
    );
    assert_eq!(setup_fails, "script in setup: main.luau:3: second");

    // Later, in one of its bindings, even inside another Catch.
    let mut screen = Screen::of(
        "local n, set = ui.signal(1)
        local ran = 0
        return ui.Catch({
            render = function()
                return ui.View({
                    ui.Catch({
                        render = function() error('first') end,
                        fallback = function()
                            return ui.Text({ text = function()
                                if n() == 2 then error('later') end
                                return 'sorry'
                            end })
                        end,
                    }),
                    ui.Button({ label = 'Go', on_press = function() set(2) end }),
                })
            end,
            fallback = function() return ui.Text({ text = 'never' }) end,
        })",
    );
    assert_eq!(screen.texts(), ["sorry", "Go"]);
    let first = screen.try_press("Go").expect_err("the fallback failed");
    assert!(first.diagnostic.message().ends_with("later"));
    assert_eq!(screen.try_press("Go"), Err(first), "nothing runs any more");
    assert_eq!(screen.texts(), ["sorry", "Go"]);
}

#[test]
fn a_failed_cleanup_cancels_the_rerun() {
    let mut screen = Screen::of(
        "local n, set = ui.signal(0)
        local runs = 0
        return ui.View({
            ui.Catch({
                render = function()
                    ui.effect(function()
                        runs += 1
                        n()
                        ui.on_cleanup(function() error('stuck') end)
                    end)
                    return ui.Text({ text = 'panel' })
                end,
                fallback = function(fault) return ui.Text({ text = fault.phase }) end,
            }),
            ui.Button({ label = 'Go', on_press = function() set(1) end }),
            ui.Button({ label = 'check', on_press = function() assert(runs == 1) end }),
        })",
    );
    screen.press("Go");
    assert_eq!(screen.texts()[0], "effect");
    assert_eq!(screen.reports().len(), 1);
    screen.press("check");
}

#[test]
fn cyclic_flush_capped() {
    let mut screen = Screen::of(
        "local on, start = ui.signal(false)
        local n, set = ui.signal(0)
        return ui.View({
            ui.Catch({
                render = function()
                    ui.effect(function() if on() then set(n() + 1) end end)
                    return ui.Text({ text = 'panel' })
                end,
                fallback = function(fault) return ui.Text({ text = fault.code }) end,
            }),
            ui.Text({ text = 'healthy' }),
            ui.Button({ label = 'Go', on_press = function() start(true) end }),
        })",
    );
    screen.press("Go");
    assert_eq!(screen.texts(), ["limit", "healthy", "Go"]);
}

#[test]
fn objects_that_describe_themselves_are_never_asked() {
    let found = refusal("error(setmetatable({}, { __tostring = function() error('asked') end }))");
    assert_eq!(found, "script in setup: threw a table");
}

#[test]
fn release_builds_report_the_line_and_nothing_else() {
    let mut screen = Screen::new(false);
    let body = "local name = 'private'\nerror('for ' .. name)";
    let found = ending(screen.start(&[("main.luau", &setup(body))]));
    assert_eq!(found, "script in setup: main.luau:2: a script failed");
    let mut screen = Screen::new(false);
    let found = ending(screen.start(&[("main.luau", "error('private')")]));
    assert_eq!(found, "script in setup: main.luau:1: a script failed");
    // Our own messages hold no values, so they stay.
    let mut screen = Screen::new(false);
    let found = ending(screen.start(&[("main.luau", &setup("return ui.Text({ text = 5 })"))]));
    assert!(found.contains("received number"), "{found}");
}

// Theme

#[test]
fn theme_scopes_follow_their_place() {
    let mut screen = Screen::of(
        "local function pair(light)
            local color = { kind = 'color', light = light, dark = light }
            return { fill = color, ink = color }
        end
        local outer, set_outer = ui.signal({ accent = pair('#111111') })
        local inner, set_inner = ui.signal({ accent = pair('#222222') })
        local late, set_late = ui.signal({})
        local builds = 0
        local function step(label, run) return ui.Button({ label = label, on_press = run }) end
        local function words(text) return ui.Text({ text = text, color = ui.accent.ink }) end
        return ui.View({
            ui.Theme({ override = outer, render = function()
                return ui.Theme({ override = inner, render = function()
                    builds += 1
                    return ui.View({ words('in both') })
                end })
            end }),
            ui.Theme({ override = outer, render = function()
                return ui.View({
                    ui.Theme({ override = inner, render = function()
                        return ui.For({
                            each = late,
                            key = function(name) return name end,
                            render = function() return words('late') end,
                        })
                    end }),
                    words('in outer'),
                })
            end }),
            words('outside'),
            step('row', function() set_late({ 'row' }) end),
            step('clear', function() set_inner({}) end),
            step('equal', function() set_inner(outer()) end),
            step('change', function() set_outer({ accent = pair('#333333') }) end),
            step('check', function() assert(builds == 1) end),
        })",
    );
    let accent = |screen: &Screen, label: &str| {
        let records = screen.records();
        let mut next = screen.find(label);
        while let Some(id) = next {
            let node = records.iter().find(|node| node.id == id).expect("listed");
            if let Some(PropValue::Scopes(scopes)) = node.props.get(&id::THEME) {
                for scope in scopes.iter().rev() {
                    if let Some((Color::Literal(fill), _)) = scope.get(&ColorRole::Accent) {
                        return Some(fill.light & 0xFF);
                    }
                }
            }
            next = node.parent;
        }
        None
    };
    screen.press("row");
    assert_eq!(accent(&screen, "in both"), Some(0x22));
    assert_eq!(accent(&screen, "late"), Some(0x22));
    assert_eq!(accent(&screen, "in outer"), Some(0x11));
    assert_eq!(accent(&screen, "outside"), None);
    let ops = screen.press("clear");
    let scoped = |op: &Op| match op {
        Op::Set { props, .. } => props.contains_key(&id::THEME),
        Op::Reset { prop, .. } => *prop == id::THEME,
        _ => false,
    };
    assert!(ops.len() == 2 && ops.iter().all(scoped), "{ops:?}");
    assert_eq!(accent(&screen, "in both"), Some(0x11));
    assert_eq!(accent(&screen, "late"), Some(0x11));
    // Today's colors match, but one follows the parent and the other doesn't.
    screen.press("equal");
    screen.press("change");
    assert_eq!(accent(&screen, "in both"), Some(0x11));
    assert_eq!(accent(&screen, "in outer"), Some(0x33));
    screen.press("clear");
    assert_eq!(accent(&screen, "late"), Some(0x33));
    screen.press("check");
}

#[test]
fn a_failed_theme_leaves_nothing_behind() {
    for theme in [
        "ui.Theme({ override = { accent = ui.surface }, render = function() error('x') end })",
        "ui.Theme({ override = { brand = ui.surface }, render = function() return ui.View({}) end })",
        "ui.Theme({ override = { accent = { fill = ui.accent.fill } }, render = function() return ui.View({}) end })",
        "ui.Theme({ override = 5, render = function() return ui.View({}) end })",
    ] {
        let body = format!(
            "return ui.View({{
                ui.Catch({{
                    render = function() return ui.View({{ {theme} }}) end,
                    fallback = function() return ui.Text({{ text = 'plain' }}) end,
                }}),
            }})"
        );
        let screen = Screen::of(&body);
        assert_eq!(screen.texts(), ["plain"]);
        let themed = (screen.records().iter()).any(|node| node.props.contains_key(&id::THEME));
        assert!(!themed, "{theme}");
    }
}

// The host

#[test]
fn data_reaches_the_first_screen_and_later_ones() {
    let main = setup(
        "return ui.View({
            ui.Text({ text = function() return input().title end }),
            ui.Text({ text = function() return tostring(ui.env.width()) end }),
        })",
    );
    let data = |title: &str| Value::record([("title", title.into())]);
    let mut screen =
        Screen::mount_with(&[("main.luau", &main)], Some(data("one"))).expect("a mount");
    assert_eq!(screen.texts(), ["one", "0"]);
    let changes = screen.dispatch(&ScriptInput::Data(data("two")));
    assert_eq!(changes.expect("fine").ops.len(), 1);
    let mut env = Env {
        viewport_px: (800, 600),
        density: 2.0,
        ..Env::default()
    };
    env.insets_px.start = 20;
    let changes = screen.dispatch(&ScriptInput::Env(Arc::new(env.clone())));
    assert_eq!(changes.expect("fine").ops.len(), 1);
    assert_eq!(screen.texts(), ["two", "390"]);
    env.theme_rev += 1;
    let changes = screen.dispatch(&ScriptInput::Env(Arc::new(env)));
    assert_eq!(changes.expect("nobody asked for it").ops, []);
}

#[test]
fn repeated_failed_replacements_preserve_the_sibling() {
    let mut screen = Screen::of(
        "local n, set = ui.signal(0)
        return ui.View({
            ui.Catch({
                render = function()
                    local lost = ui.Button({ label = 'lost', on_press = function() error('stale') end })
                    error('broken panel')
                end,
                fallback = function(_, reset)
                    return ui.Button({ label = 'retry', on_press = reset })
                end,
            }),
            ui.Button({ label = function() return tostring(n()) end, on_press = function() set(n()+1) end }),
        })",
    );
    for i in 0..110 {
        assert_eq!(screen.reports().len(), 1);
        screen.press("retry");
        screen.again().expect("reset turn");
        screen.press(&i.to_string());
        assert_eq!(screen.tree.len(), 3);
        assert_eq!(screen.texts(), ["retry".to_owned(), (i + 1).to_string()]);
    }
}
