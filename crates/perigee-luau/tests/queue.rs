//! `@perigee/queue` with time that moves only when a case says so.

#![forbid(unsafe_code)]

mod common;

use common::Screen;

const RUNNER: &str = r#"
local ui = require("@perigee/std")
local cases = require("./cases")
return function(input)
	local name = ui.untrack(input)
	if name == nil then
		local names = {}
		for name in cases do table.insert(names, name) end
		table.sort(names)
		return ui.Text({ text = table.concat(names, "\n") })
	end
	local steps = cases[name]()
	local at = 0
	local pass, set_pass = ui.signal("0")
	return ui.View({
		ui.Button({
			label = "step",
			on_press = function()
				at += 1
				local step = steps[at]
				set_pass(if type(step) == "number" then tostring(step) else "0")
				if type(step) == "function" then step() end
			end,
		}),
		ui.Text({ text = tostring(#steps) }),
		ui.Text({ text = pass }),
		steps.screen or ui.View({}),
	})
end"#;

#[test]
fn luau_cases() {
    let cases = include_str!("../../../lua/tests/queue.test.luau");
    let files = [("main.luau", RUNNER), ("cases.luau", cases)];
    let names = Screen::mount(&files).expect("a list").texts().remove(0);
    let mut failed = Vec::new();
    for name in names.lines() {
        let mut run = || {
            let mut screen = Screen::mount_with(&files, Some(name.into()))?;
            let steps: usize = screen.texts()[1].parse().expect("a number");
            assert!(steps > 0, "{name} has no steps");
            for _ in 0..steps {
                screen.try_press("step")?;
                let ms: f64 = screen.texts()[2].parse().expect("milliseconds");
                screen.advance(ms as u64)?;
            }
            // A caller that ends with its screen is told so. The queue's own tasks never are.
            let ended = usize::from(name == "a_run_goes_on_when_every_caller_left");
            let warnings = screen.warnings();
            if warnings.len() != ended {
                failed.push(format!("{name}: {warnings:?}"));
            }
            assert_eq!(screen.reports(), [""; 0], "{name}");
            Ok(())
        };
        let result: Result<(), perigee_vm::VmFault> = run();
        if let Err(fault) = result {
            failed.push(format!("{name}: {}", fault.diagnostic.message()));
        }
    }
    assert!(names.lines().count() > 15, "{names}");
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

#[test]
fn a_drop_that_nobody_handles_keeps_its_code() {
    let mut screen = Screen::of(
        r#"
        local queue = require("@perigee/queue")
        local q = queue.create({ lanes = { start = 1 }, drop_after_ms = 10 })
        return ui.Button({
            label = "go",
            on_press = function()
                q.run({ key = "busy", work = function() ui.await(ui.sleep(100)) end })
                ui.spawn(function() ui.await(q.run({ key = "a", work = function() end })) end)
            end,
        })
        "#,
    );
    screen.press("go");
    let fault = screen.advance(11).expect_err("nothing catches it");
    assert_eq!(fault.fault.code.name(), "dropped");
}

#[test]
fn a_run_that_should_be_gone_takes_no_place_from_a_new_one() {
    let mut screen = Screen::of(
        r#"
        local queue = require("@perigee/queue")
        local q = queue.create({ lanes = { start = 1 }, drop_after_ms = 10, max_waiting = 1 })
        local log, set_log = ui.signal("")
        local function run(key)
            ui.spawn(function()
                local _, failure = pcall(function()
                    return ui.await(q.run({ key = key, work = function() ui.await(ui.sleep(1e6)) end }))
                end)
                set_log(`{ui.untrack(log)}{key} {failure.code} `)
            end)
        end
        return ui.View({
            ui.Button({ label = "busy", on_press = function() run("busy") end }),
            ui.Button({ label = "old", on_press = function() run("old") end }),
            ui.Button({ label = "new", on_press = function() run("new") end }),
            ui.Text({ text = log }),
        })
        "#,
    );
    screen.press("busy");
    // Without a timer the old run stays until something else happens.
    screen.refuse_timers();
    screen.press("old");
    screen.press("new");
    assert_eq!(
        screen.texts().pop().as_deref(),
        Some("new limit "),
        "the old run may still wait"
    );
    screen.advance(11).expect("no fault");
    screen.press("new");
    assert_eq!(
        screen.texts().pop().as_deref(),
        Some("new limit old dropped ")
    );
}
