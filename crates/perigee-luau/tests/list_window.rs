//! The Todo fixture must mount actual rows and accept the renderer's viewport events.
#![forbid(unsafe_code)]

mod common;

use common::Screen;
use perigee_builtins::components::list;
use perigee_types::shared::id::{HEIGHT, INSET_TOP};
use perigee_types::value::Length;
use perigee_types::{PropValue, Value};
use perigee_vm::ScriptInput;

#[test]
fn todo_scrolls_to_last_window_and_rejects_pre_correction_viewports() {
    let mut screen = Screen::mount(&[(
        "main.luau",
        include_str!("../../../tests/extension-host/todo/todo.luau"),
    )])
    .unwrap_or_else(|fault| panic!("{}", fault.diagnostic.message()));
    let node = screen
        .records()
        .into_iter()
        .find(|node| node.props.get(&list::ANCHOR_KEY) == Some(&PropValue::Str("1".into())))
        .expect("Todo must mount List");
    assert!(screen.find("Task #1").is_some());
    let viewport = |top, revision| ScriptInput::Event {
        node: node.id,
        event: list::ON_VIEWPORT,
        payload: Value::record([
            ("top_px", Value::Number(top)),
            ("height_px", Value::Number(960.0)),
            ("velocity", Value::Number(0.0)),
            ("density", Value::Number(2.0)),
            ("overscan", Value::Number(2.0)),
            ("scroll_revision", Value::Number(revision)),
        ]),
    };
    // The second task begins at 40 units, not the 48-unit average.
    screen
        .dispatch(&viewport(82.0, 0.0))
        .expect("partial scroll");
    let records = screen.records();
    let updated = records
        .iter()
        .find(|row| row.id == node.id)
        .expect("same list");
    assert_eq!(
        updated.props.get(&list::ANCHOR_KEY),
        Some(&PropValue::Str("2".into()))
    );
    let rows: Vec<_> = records
        .iter()
        .filter(|row| row.parent == Some(node.id))
        .collect();
    assert_eq!(
        rows[0].props.get(&HEIGHT),
        Some(&PropValue::Length(Length::Fixed(40.0)))
    );
    assert_eq!(
        rows[1].props.get(&INSET_TOP),
        Some(&PropValue::Length(Length::Fixed(40.0)))
    );
    assert_eq!(
        rows[1].props.get(&HEIGHT),
        Some(&PropValue::Length(Length::Fixed(56.0)))
    );
    for step in 1..=20 {
        screen
            .dispatch(&viewport(f64::from(step) * 47952.0, 0.0))
            .expect("scroll");
        assert!(
            screen
                .records()
                .iter()
                .filter(|row| row.parent == Some(node.id))
                .count()
                <= 24
        );
    }
    assert!(screen.find("Task #1").is_none());
    assert!(screen.find("Task #10000").is_some());
    assert!(screen.find("Task #9989").is_some());
    assert!(screen.find("Task #9988").is_none());
    let end = screen.records();
    let final_window = end.iter().find(|row| row.id == node.id).expect("same list");
    assert_eq!(
        final_window.props.get(&list::WINDOW_OFFSET),
        Some(&PropValue::Number(479424.0))
    );
    assert_eq!(
        final_window.props.get(&list::CONTENT_EXTENT),
        Some(&PropValue::Number(480000.0))
    );
    screen.press("PrependRows");
    screen.dispatch(&viewport(0.0, 0.0)).expect("late scroll");
    assert!(screen.find("Task #10000").is_some());
    screen.dispatch(&viewport(0.0, 1.0)).expect("scroll home");
    assert!(screen.find("Urgent #1").is_some());
    assert!(screen.find("Task #10000").is_none());
}

#[test]
fn measured_corrections_and_width_changes_move_the_native_anchor() {
    let mut screen = Screen::of(
        r#"
        local list = ui.virtual_list.create({
            key = function(n: number) return n end,
            estimate_height_px = 50,
            width_px = 100,
            margin_px = 0,
        })
        list.set_items({1, 2, 3, 4, 5, 6})
        list.update_viewport({viewport_top = 115, viewport_height = 50})
        return ui.View({
            list.render({
                overscan = 0,
                render = function(item)
                    return ui.Text({ text = function() return tostring(item()) end })
                end,
            }),
            ui.Button({ label = "Measure", on_press = function()
                list.set_measured_height(1, 80)
            end }),
        })
    "#,
    );
    screen.press("Measure");
    let node = screen
        .records()
        .into_iter()
        .find(|node| node.props.contains_key(&list::CONTENT_EXTENT))
        .expect("List");
    assert_eq!(
        node.props.get(&list::CONTENT_EXTENT),
        Some(&PropValue::Number(330.0))
    );
    assert_eq!(
        node.props.get(&list::WINDOW_OFFSET),
        Some(&PropValue::Number(130.0))
    );
    assert_eq!(
        node.props.get(&list::VIEWPORT_TOP),
        Some(&PropValue::Number(145.0))
    );
    assert_eq!(
        node.props.get(&list::SCROLL_REVISION),
        Some(&PropValue::Int(2))
    );
    screen
        .dispatch(&ScriptInput::Event {
            node: node.id,
            event: list::ON_VIEWPORT,
            payload: Value::record([
                ("top_px", Value::Number(145.0)),
                ("height_px", Value::Number(50.0)),
                ("velocity", Value::Number(0.0)),
                ("cross_px", Value::Number(120.0)),
                ("scroll_revision", Value::Number(2.0)),
            ]),
        })
        .expect("resize");
    let resized = screen
        .records()
        .into_iter()
        .find(|other| other.id == node.id)
        .expect("same list");
    assert_eq!(
        resized.props.get(&list::VIEWPORT_TOP),
        Some(&PropValue::Number(115.0))
    );
    assert_eq!(
        resized.props.get(&list::SCROLL_REVISION),
        Some(&PropValue::Int(3))
    );
}

#[test]
fn negative_top_px_on_viewport_clamps_to_zero_without_faulting() {
    let mut screen = Screen::of(
        r#"
        local list = ui.virtual_list.create({
            key = function(n: number) return n end,
            estimate_height_px = 50,
            width_px = 100,
            margin_px = 0,
        })
        list.set_items({1, 2, 3, 4, 5, 6})
        list.update_viewport({viewport_top = 100, viewport_height = 50})
        return ui.View({
            list.render({
                overscan = 0,
                render = function(item)
                    return ui.Text({ text = function() return tostring(item()) end })
                end,
            }),
        })
    "#,
    );
    let node = screen
        .records()
        .into_iter()
        .find(|node| node.props.contains_key(&list::CONTENT_EXTENT))
        .expect("List");
    assert_eq!(
        node.props.get(&list::VIEWPORT_TOP),
        Some(&PropValue::Number(100.0))
    );

    screen
        .dispatch(&ScriptInput::Event {
            node: node.id,
            event: list::ON_VIEWPORT,
            payload: Value::record([
                ("top_px", Value::Number(-40.0)),
                ("height_px", Value::Number(100.0)),
                ("velocity", Value::Number(0.0)),
                ("density", Value::Number(2.0)),
                ("scroll_revision", Value::Number(1.0)),
            ]),
        })
        .expect("overscroll negative top_px must clamp to zero without faulting");

    let clamped = screen
        .records()
        .into_iter()
        .find(|other| other.id == node.id)
        .expect("same list");
    assert_eq!(
        clamped.props.get(&list::VIEWPORT_TOP),
        Some(&PropValue::Number(0.0))
    );
}
