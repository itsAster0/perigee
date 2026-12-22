#![forbid(unsafe_code)]

//! Theme springs, presence and keyed swaps, as the renderer gets them.

mod common;

use common::Screen;
use perigee_types::shared::id;
use perigee_types::{PropId, PropValue};

fn number(screen: &Screen, label: &str, prop: PropId) -> Option<f64> {
    match screen.prop(label, prop) {
        Some(PropValue::Number(value)) => Some(value),
        _ => None,
    }
}

const FADE: PropValue = PropValue::Choice(1);
const SLIDE_X: PropValue = PropValue::Choice(3);
const EXPAND: PropValue = PropValue::Choice(5);

#[test]
fn nested_themes_merge_their_springs() {
    let mut screen = Screen::of(
        "local soft, set_soft = ui.signal(true)
        return ui.View({
            ui.Button({ label = 'change', on_press = function() set_soft(false) end }),
            ui.Theme({
                motion = function()
                    return if soft()
                        then { fast_spatial = { damping = 0.5, stiffness = 300 } }
                        else {}
                end,
                render = function()
                    return ui.Theme({
                        motion = { fast_spatial = { damping = 0.9 }, slow_effects = { stiffness = 100 } },
                        render = function() return ui.Text({ text = 'inside' }) end,
                    })
                end,
            }),
            ui.Text({ text = 'outside' }),
        })",
    );
    let damping = id::MOTION_FAST_SPATIAL_DAMPING;
    let stiffness = id::MOTION_FAST_SPATIAL_STIFFNESS;
    assert_eq!(number(&screen, "inside", damping), Some(0.9));
    assert_eq!(number(&screen, "inside", stiffness), Some(300.0));
    let slow = id::MOTION_SLOW_EFFECTS_STIFFNESS;
    assert_eq!(number(&screen, "inside", slow), Some(100.0));
    assert_eq!(number(&screen, "outside", damping), None);
    assert_eq!(screen.prop("inside", id::THEME), None);

    screen.press("change");
    assert_eq!(number(&screen, "inside", damping), Some(0.9));
    assert_eq!(number(&screen, "inside", stiffness), None);
}

#[test]
fn a_theme_refuses_springs_that_never_settle() {
    for motion in [
        "5",
        "{ quick = { damping = 1 } }",
        "{ fast_spatial = 5 }",
        "{ fast_spatial = { damping = 0 } }",
        "{ fast_spatial = { stiffness = 0/0 } }",
        "{ fast_spatial = { mass = 1 } }",
    ] {
        let body = format!(
            "return ui.Catch({{
                render = function()
                    return ui.Theme({{ motion = {motion} :: any, render = function() return ui.View({{}}) end }})
                end,
                fallback = function() return ui.Text({{ text = 'refused' }}) end,
            }})"
        );
        assert_eq!(Screen::of(&body).texts(), ["refused"], "{motion}");
    }
}

#[test]
fn only_later_branches_animate_in() {
    let mut screen = Screen::of(
        "local on, set_on = ui.signal(true)
        return ui.View({
            ui.Button({ label = 'toggle', on_press = function() set_on(not on()) end }),
            ui.Show({
                when = on,
                enter = 'expand',
                exit = 'fade',
                spec = 'slow_spatial',
                render = function() return ui.Text({ text = 'panel' }) end,
            }),
        })",
    );
    assert_eq!(screen.prop("panel", id::ENTER), None);
    assert_eq!(screen.prop("panel", id::EXIT), Some(FADE));
    screen.press("toggle");
    assert_eq!(screen.texts(), ["toggle"]);
    screen.press("toggle");
    assert_eq!(screen.prop("panel", id::ENTER), Some(EXPAND));
    assert_eq!(screen.prop("panel", id::EXIT), Some(FADE));
    assert_eq!(
        screen.prop("panel", id::PRESENCE_SPEC),
        Some(PropValue::Choice(3))
    );
}

#[test]
fn new_rows_animate_in_and_rows_that_stay_do_not() {
    let mut screen = Screen::of(
        "local rows, set_rows = ui.signal({ 'a', 'b' })
        return ui.View({
            ui.Button({ label = 'more', on_press = function() set_rows({ 'c', 'b', 'a' }) end }),
            ui.For({
                each = rows,
                key = function(row) return row end,
                enter = 'fade',
                render = function(row) return ui.Text({ text = row }) end,
            }),
        })",
    );
    screen.press("more");
    assert_eq!(screen.texts(), ["more", "c", "b", "a"]);
    assert_eq!(screen.prop("c", id::ENTER), Some(FADE));
    assert_eq!(screen.prop("a", id::ENTER), None);
    assert_eq!(screen.prop("b", id::ENTER), None);
}

#[test]
fn an_inner_branch_does_not_borrow_the_outer_entrance() {
    let mut screen = Screen::of(
        "local outer, set_outer = ui.signal(false)
        local inner, set_inner = ui.signal(false)
        return ui.View({
            ui.Button({ label = 'outer', on_press = function() set_outer(true) end }),
            ui.Button({ label = 'inner', on_press = function() set_inner(true) end }),
            ui.Show({
                when = outer,
                enter = 'fade',
                render = function()
                    return ui.Theme({ override = {}, render = function()
                        return ui.Show({
                            when = inner,
                            render = function() return ui.Text({ text = 'late' }) end,
                        })
                    end })
                end,
            }),
        })",
    );
    screen.press("outer");
    screen.press("inner");
    assert_eq!(screen.prop("late", id::ENTER), None);
}

#[test]
fn swap_rebuilds_once_per_key_and_finds_its_direction() {
    let mut screen = Screen::of(
        "local step, set_step = ui.signal(1)
        local other, set_other = ui.signal(0)
        local built = 0
        return ui.View({
            ui.Button({ label = 'next', on_press = function() set_step(step() + 1) end }),
            ui.Button({ label = 'back', on_press = function() set_step(step() - 1) end }),
            ui.Button({ label = 'same', on_press = function() set_other(other() + 1) end }),
            ui.Swap({
                key = function()
                    other()
                    return step()
                end,
                transition = 'slide_x',
                render = function(at)
                    built += 1
                    return ui.Text({ text = `step {at} built {built}` })
                end,
            }),
        })",
    );
    let swap = id::SWAP_DIRECTION;
    assert_eq!(screen.prop("step 1 built 1", id::ENTER), None);
    screen.press("next");
    assert_eq!(screen.prop("step 2 built 2", id::ENTER), Some(SLIDE_X));
    assert_eq!(
        screen.prop("step 2 built 2", swap),
        Some(PropValue::Choice(1))
    );
    assert_eq!(screen.press("same"), []);
    screen.press("back");
    assert_eq!(
        screen.prop("step 1 built 3", swap),
        Some(PropValue::Choice(2))
    );
    assert_eq!(screen.prop("step 1 built 3", id::EXIT), Some(SLIDE_X));
}

#[test]
fn unknown_presets_are_refused() {
    for region in [
        "ui.Show({ when = function() return true end, enter = 'spin' :: any, render = child })",
        "ui.For({ each = function() return { 1 } end, key = tostring, exit = 4 :: any, render = child })",
        "ui.Swap({ key = function() return 1 end, transition = 'fast_effects' :: any, render = child })",
        "ui.Swap({ key = function() return 1 end, direction = 'up' :: any, render = child })",
        "ui.Swap({ key = function() return 1 end, spec = 'quick' :: any, render = child })",
    ] {
        let body = format!(
            "local function child(): any return ui.View({{}}) end
            return ui.Catch({{
                render = function() return ui.View({{ {region} }}) end,
                fallback = function() return ui.Text({{ text = 'refused' }}) end,
            }})"
        );
        assert_eq!(Screen::of(&body).texts(), ["refused"], "{region}");
    }
}

#[test]
fn loops_layout_and_pulses_are_styles() {
    let screen = Screen::of(
        "return ui.View({
            style = {
                opacity = 0.4,
                transition = 'slow_effects',
                transition_repeat = 'reverse',
                transition_layout = 'default_spatial',
                pulse_key = '3',
                pulse = 'flash',
            },
        })",
    );
    let record = &screen.records()[0];
    let get = |prop: PropId| record.props.get(&prop).cloned();
    assert_eq!(get(id::TRANSITION_REPEAT), Some(PropValue::Choice(1)));
    assert_eq!(get(id::TRANSITION_LAYOUT), Some(PropValue::Choice(2)));
    assert_eq!(get(id::PULSE_KEY), Some(PropValue::Str("3".into())));
    assert_eq!(get(id::PULSE), Some(PropValue::Choice(1)));
}
