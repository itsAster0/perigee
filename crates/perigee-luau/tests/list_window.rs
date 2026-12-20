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

#[test]
fn virtual_list_thrown_cell_cleanups_finish_remaining_cells_and_recycle_pool() {
    let mut screen = Screen::of(
        r#"
        local list = ui.virtual_list.create({
            key = function(n: number) return n end,
            estimate_height_px = 50,
            width_px = 100,
            margin_px = 0,
        })
        local items = {}
        for i = 1, 20 do
            items[i] = i
        end
        list.set_items(items)
        list.update_viewport({ viewport_top = 0, viewport_height = 100 })

        -- Rows 1 and 2 are mounted. Register throwing cleanups on both cells.
        local initial = list.mounted()
        assert(#initial == 2, `expected 2 mounted cells, got {#initial}`)
        local c1 = initial[1].cell_id
        local c2 = initial[2].cell_id

        local log: { string } = {}
        local function attach(cell_id: number, tag: string)
            assert(list.on_cell_cleanup(cell_id, function()
                table.insert(log, `{tag}:first`)
            end))
            assert(list.on_cell_cleanup(cell_id, function()
                error(`{tag}:boom`)
            end))
            assert(list.on_cell_cleanup(cell_id, function()
                table.insert(log, `{tag}:last`)
            end))
        end
        attach(c1, "cell1")
        attach(c2, "cell2")

        -- Scroll far away so BOTH cells leave the window together.
        list.update_viewport({ viewport_top = 500, viewport_height = 100 })

        -- Mounted window must advance to rows 11 and 12 AND reuse the exact 2 recycled cell_ids!
        local after_scroll = list.mounted()
        assert(#after_scroll == 2, `expected 2 mounted cells after scroll, got {#after_scroll}`)
        assert(after_scroll[1].key == 11 and after_scroll[2].key == 12)
        local reused = { [c1] = true, [c2] = true }
        assert(
            reused[after_scroll[1].cell_id] and reused[after_scroll[2].cell_id],
            "failing cell cleanups must not leak cells from the recycle pool"
        )

        -- Both cells must have run their last AND first cleanups despite the middle throw.
        local ran_c1_last, ran_c1_first, ran_c2_last, ran_c2_first = false, false, false, false
        for _, entry in log do
            if entry == "cell1:last" then ran_c1_last = true end
            if entry == "cell1:first" then ran_c1_first = true end
            if entry == "cell2:last" then ran_c2_last = true end
            if entry == "cell2:first" then ran_c2_first = true end
        end
        assert(ran_c1_last and ran_c1_first and ran_c2_last and ran_c2_first, table.concat(log, ","))

        -- Also verify throwing cleanup on set_items({}) clears mounted cleanly.
        local c3 = after_scroll[1].cell_id
        local cleared = false
        assert(list.on_cell_cleanup(c3, function() cleared = true end))
        assert(list.on_cell_cleanup(c3, function() error("clear:boom") end))
        list.set_items({})
        assert(cleared, "earlier cleanup must still run on set_items({})")
        assert(#list.mounted() == 0)

        return ui.View({ ui.Text({ text = "list-cleanups-isolated" }) })
    "#,
    );

    assert_eq!(screen.texts(), vec!["list-cleanups-isolated"]);
    let reports = screen.reports();
    assert_eq!(
        reports.len(),
        3,
        "all 3 thrown cell cleanups must be reported: {reports:#?}"
    );
    assert!(
        reports.iter().any(|r| r.contains("cell1:boom")),
        "{reports:#?}"
    );
    assert!(
        reports.iter().any(|r| r.contains("cell2:boom")),
        "{reports:#?}"
    );
    assert!(
        reports.iter().any(|r| r.contains("clear:boom")),
        "{reports:#?}"
    );
}
