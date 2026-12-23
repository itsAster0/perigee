//! The standard library over a real tree. Cases about values alone are in `lua/tests`.

#![forbid(unsafe_code)]

mod common;

use std::sync::Arc;

use common::{Screen, ending, setup};
use perigee_builtins::components::text;
use perigee_types::env::AppState;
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
    assert_eq!(
        screen.press("Add"),
        [Op::SetText {
            id,
            prop: text::TEXT,
            text: "Count 1".into(),
        }]
    );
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
fn keyed_for_uses_lis_to_minimize_place_calls() {
    use perigee_luau::LuauFactory;
    use perigee_sdk::limits::Pool;
    use perigee_test::{ManualClock, Mirror};
    use perigee_types::error::Diagnostic;
    use perigee_types::pack::Program;
    use perigee_types::schema::ComponentTable;
    use perigee_types::{ComponentId, EventId, EventSet, Fault, NodeId, OwnerId, PropId};
    use perigee_ui::{Tree, UiLimits};
    use perigee_vm::{Host, HostError, VmConfig, VmFactory};

    struct CountingHost<'a, 'b> {
        txn: &'a mut perigee_ui::Txn<'b>,
        places: usize,
    }
    fn map<T>(r: Result<T, perigee_ui::UiFault>) -> Result<T, HostError> {
        r.map_err(|f| HostError::new(f.code, f.message))
    }
    impl Host for CountingHost<'_, '_> {
        fn open_owner(&mut self, parent: OwnerId) -> Result<OwnerId, HostError> {
            map(self.txn.open_owner(parent))
        }
        fn release_owner(&mut self, owner: OwnerId) -> Result<(), HostError> {
            map(self.txn.release_owner(owner))
        }
        fn create(&mut self, owner: OwnerId, kind: ComponentId) -> Result<NodeId, HostError> {
            map(self.txn.create(owner, kind))
        }
        fn set(&mut self, id: NodeId, prop: PropId, value: &Value) -> Result<(), HostError> {
            map(self.txn.set(id, prop, value))
        }
        fn reset(&mut self, id: NodeId, prop: PropId) -> Result<(), HostError> {
            map(self.txn.reset(id, prop))
        }
        fn bind(&mut self, id: NodeId, events: EventSet) -> Result<(), HostError> {
            map(self.txn.bind(id, events))
        }
        fn place(
            &mut self,
            parent: NodeId,
            id: NodeId,
            before: Option<NodeId>,
        ) -> Result<(), HostError> {
            self.places += 1;
            map(self.txn.place(parent, id, before))
        }
        fn remove(&mut self, id: NodeId) -> Result<(), HostError> {
            map(self.txn.remove(id))
        }
        fn report(&mut self, _: Fault, _: Diagnostic) {}
        fn warn(&mut self, _: &str) {}
        fn request_turn(&mut self) {}
    }

    let components =
        Arc::new(ComponentTable::new(perigee_builtins::components::components()).expect("unique"));
    let scripts = Arc::new(
        [(
            "@perigee/builtins".to_owned(),
            perigee_builtins::components::SCRIPT.into(),
        )]
        .into(),
    );
    let heap = Pool::new(8 << 20).reserve(8 << 20).expect("room");
    let mut vm = LuauFactory::new()
        .create(VmConfig {
            heap,
            turn_ms: 1_000,
            turn_elapsed_ms: 1_000,
            first_turn_ms: None,
            first_turn_elapsed_ms: None,
            clock: Arc::new(ManualClock::new()),
            components: components.clone(),
            scripts,
            methods: Arc::default(),
            debug: true,
        })
        .expect("vm");
    let mut tree = Tree::new(
        components,
        UiLimits {
            nodes: 5_000,
            depth: 50,
        },
    );
    let mut mirror = Mirror::default();

    let main = setup(
        "local items, set = ui.signal({ 1, 2, 3, 4, 5, 6, 7, 8, 9, 10 })
        local hide_even, set_hide_even = ui.signal(false)
        local function step(label, run) return ui.Button({ label = label, on_press = run }) end
        return ui.View({
            ui.For({
                each = items,
                key = function(n) return n end,
                render = function(n)
                    return ui.Show({
                        when = function() return not hide_even() or n() % 2 == 1 end,
                        render = function() return ui.Text({ text = function() return tostring(n()) end }) end,
                    })
                end,
            }),
            step('last_to_front', function() set({ 10, 1, 2, 3, 4, 5, 6, 7, 8, 9 }) end),
            step('front_to_last', function() set({ 1, 2, 3, 4, 5, 6, 7, 8, 9, 10 }) end),
            step('mixed', function() set({ 10, 2, 11, 4, 5, 12, 1 }) end),
            step('hide_even', function() set_hide_even(true) end),
            step('show_even', function() set_hide_even(false) end),
        })",
    );
    let program = Program {
        pack: "test".into(),
        entry: "main.luau".into(),
        sources: [("main.luau".to_owned(), main.into())].into(),
        ..Program::default()
    };
    {
        let mut txn = tree.begin();
        let mut host = CountingHost {
            txn: &mut txn,
            places: 0,
        };
        vm.mount(&program, &mut host).expect("mount");
        let changes = txn.commit();
        mirror.apply(&changes.ops);
        assert_eq!(mirror.records(), tree.snapshot());
    }

    let texts = |tree: &Tree| -> Vec<String> {
        tree.snapshot()
            .into_iter()
            .filter_map(|node| match node.props.get(&text::TEXT) {
                Some(PropValue::Str(s)) => Some(s.clone()),
                _ => None,
            })
            .take_while(|s| s != "last_to_front")
            .collect()
    };
    assert_eq!(
        texts(&tree),
        ["1", "2", "3", "4", "5", "6", "7", "8", "9", "10"]
    );
    let mut press = |label: &str| -> (usize, Vec<String>) {
        let node = tree
            .snapshot()
            .into_iter()
            .find(|node| {
                matches!(
                    node.props.get(&text::TEXT),
                    Some(PropValue::Str(s)) if s == label
                )
            })
            .expect("button")
            .id;
        let mut txn = tree.begin();
        let mut host = CountingHost {
            txn: &mut txn,
            places: 0,
        };
        vm.dispatch(
            &ScriptInput::Event {
                node,
                event: EventId(1),
                payload: Value::Null,
            },
            &mut host,
        )
        .expect("dispatch");
        let places = host.places;
        let changes = txn.commit();
        mirror.apply(&changes.ops);
        assert_eq!(mirror.records(), tree.snapshot());
        (places, texts(&tree))
    };

    // Moving the last item to the front only needs a single host.place call (LIS = [1..9]).
    let (places, order) = press("last_to_front");
    assert!(
        places <= 1,
        "expected at most 1 host.place call for last-to-front reorder, got {places}"
    );
    assert_eq!(order, ["10", "1", "2", "3", "4", "5", "6", "7", "8", "9"]);

    // Moving the first item to the end also only needs a single host.place call (LIS = [1..9]).
    let (places, order) = press("front_to_last");
    assert!(
        places <= 1,
        "expected at most 1 host.place call for front-to-last reorder, got {places}"
    );
    assert_eq!(order, ["1", "2", "3", "4", "5", "6", "7", "8", "9", "10"]);

    // Hide even rows (creating empty Show regions), then perform a mixed insert/delete/reorder,
    // then unhide even rows to verify slot.up/slot.index stayed accurate for nested regions.
    let (_, order) = press("hide_even");
    assert_eq!(order, ["1", "3", "5", "7", "9"]);
    let (_, order) = press("mixed");
    assert_eq!(order, ["11", "5", "1"]);
    let (_, order) = press("show_even");
    assert_eq!(order, ["10", "2", "11", "4", "5", "12", "1"]);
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

const COUNTED_ROWS: &str = "local items, set = ui.signal({
            { id = 'a', title = 'A' }, { id = 'b', title = 'B' }, { id = 'c', title = 'C' },
        })
        local shown, show = ui.signal('')
        local asked = 0
        local function step(label, run) return ui.Button({ label = label, on_press = run }) end
        local a, b, c = unpack(items())
        return ui.View({
            ui.For({
                each = items,
                key = function(item) asked += 1 return item.id end,
                render = function(item)
                    return ui.Text({ text = function() return item().title end })
                end,
            }),
            ui.Text({ text = function() return 'log ' .. shown() end }),
            step('rename', function() set({ a, { id = 'b', title = 'B2' }, c }) end),
            step('back', function() set({ a, b, c }) end),
            step('replace', function() set({ a, { id = 'd', title = 'D' }, c }) end),
            step('twin', function() set({ a, { id = 'a', title = 'A2' }, c }) end),
            step('count', function() show(tostring(asked)) asked = 0 end),
        })";

#[test]
fn keyed_for_asks_only_changed_rows_for_their_keys() {
    let mut screen = Screen::of(COUNTED_ROWS);
    screen.press("count");
    assert_eq!(rows(&screen), "A B C log 3");
    let ops = screen.press("rename");
    assert!(matches!(ops[..], [Op::SetText { .. }]), "{ops:?}");
    screen.press("count");
    assert_eq!(rows(&screen), "A B2 C log 1");
    screen.press("back");
    assert_eq!(rows(&screen), "A B C log 1");
}

#[test]
fn keyed_for_sees_a_new_key_at_the_same_length() {
    let mut screen = Screen::of(COUNTED_ROWS);
    screen.press("rename");
    let ops = screen.press("replace");
    assert!(
        ops.iter().any(|op| matches!(op, Op::Create { .. })),
        "{ops:?}"
    );
    assert_eq!(rows(&screen), "A D C log ");
    // The quick path works again on what the whole check left.
    screen.press("back");
    screen.press("rename");
    assert_eq!(rows(&screen), "A B2 C log ");
}

const COPIED_ROWS: &str = "local tags = { 'x' }
        local function copy(title, more)
            local row = { id = 'a', title = title }
            for name, value in more or {} do row[name] = value end
            return row
        end
        local items, set = ui.signal({ table.freeze(copy('A')) })
        local shown, show = ui.signal('')
        local runs = 0
        local function step(label, row)
            return ui.Button({ label = label, on_press = function() set({ row() }) end })
        end
        return ui.View({
            ui.For({
                each = items,
                key = function(item) return item.id end,
                render = function(item)
                    return ui.Text({ text = function()
                        runs += 1
                        local row = item()
                        return row.title .. (if row.tags then row.tags[1] else '')
                    end })
                end,
            }),
            ui.Text({ text = function() return 'log ' .. shown() end }),
            step('copy', function() return table.freeze(copy('A')) end),
            step('edit', function() return table.freeze(copy('B')) end),
            step('extra', function() return table.freeze(copy('A', { due = 1 })) end),
            step('open', function() return copy('A') end),
            step('nested', function() return table.freeze(copy('A', { tags = tags })) end),
            ui.Button({ label = 'retag', on_press = function() tags[1] = 'y' end }),
            ui.Button({ label = 'count', on_press = function() show(tostring(runs)) runs = 0 end }),
        })";

#[test]
fn a_frozen_copy_of_a_row_is_the_same_row() {
    let mut screen = Screen::of(COPIED_ROWS);
    screen.press("count");
    let mut runs = |step: &str| {
        let ops = screen.press(step);
        screen.press("count");
        (ops.len(), rows(&screen))
    };
    assert_eq!(runs("copy"), (0, "A log 0".to_owned()));
    assert_eq!(runs("edit").1, "B log 1");
    assert_eq!(runs("copy").1, "A log 1");
    // One more field, then one fewer.
    assert_eq!(runs("extra").1, "A log 1");
    assert_eq!(runs("copy").1, "A log 1");
}

#[test]
fn a_row_that_could_have_changed_is_another_row() {
    let mut screen = Screen::of(COPIED_ROWS);
    screen.press("open");
    screen.press("count");
    screen.press("open");
    screen.press("count");
    assert_eq!(rows(&screen), "A log 1");
    screen.press("nested");
    assert_eq!(rows(&screen), "Ax log 1");
    screen.press("retag");
    screen.press("nested");
    assert_eq!(rows(&screen), "Ay log 1");
}

#[test]
fn bad_lists_change_nothing() {
    let mut screen = Screen::of(COUNTED_ROWS);
    let before = screen.tree.snapshot();
    let failure = ending(screen.try_press("twin"));
    assert!(
        failure.contains("items 1 and 2 have the same key"),
        "{failure}"
    );
    assert_eq!(screen.tree.snapshot(), before);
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
                    assert(fault.incident ~= '' and type(fault.message) == 'string' and fault.message ~= '')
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
fn a_screen_reacts_when_the_app_returns_and_when_the_clock_changes() {
    let mut screen = Screen::of(
        "local returns, set_returns = ui.signal(0)
        local previous: ui.AppState, count = ui.env.app_state(), 0
        ui.effect(function()
            local state: ui.AppState = ui.env.app_state()
            if state == 'active' and previous == 'background' then
                count += 1
                set_returns(count)
            end
            previous = state
        end)
        return ui.View({
            ui.Text({ text = ui.env.app_state }),
            ui.Text({ text = function() return if ui.env.is_24_hour() then '18:30' else '6:30 PM' end }),
            ui.Text({ text = function() return 'returns ' .. tostring(returns()) end }),
        })",
    );
    assert_eq!(screen.texts(), ["active", "6:30 PM", "returns 0"]);
    let mut env = Env::default();
    let mut show = |change: fn(&mut Env)| {
        change(&mut env);
        let changes = screen.dispatch(&ScriptInput::Env(Arc::new(env.clone())));
        (changes.expect("fine").ops.len(), screen.texts())
    };

    let (ops, texts) = show(|env| env.app_state = AppState::Background);
    assert_eq!(
        (ops, &*texts[0], &*texts[2]),
        (1, "background", "returns 0")
    );
    let (ops, texts) = show(|env| env.app_state = AppState::Active);
    assert_eq!((ops, &*texts[0], &*texts[2]), (2, "active", "returns 1"));
    let (ops, texts) = show(|env| env.is_24_hour = true);
    assert_eq!((ops, &*texts[1]), (1, "18:30"));
    let (ops, _) = show(|env| env.theme_rev += 1);
    assert_eq!(ops, 0, "nobody asked for it");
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

#[test]
fn child_rule_one_is_enforced_in_component_check() {
    use perigee_luau::LuauFactory;
    use perigee_sdk::limits::Pool;
    use perigee_test::ManualClock;
    use perigee_types::error::Diagnostic;
    use perigee_types::pack::Program;
    use perigee_types::schema::{
        A11yRole, A11ySpec, ChildRule, ComponentSpec, ComponentTable, Measure, Platform, Version,
    };
    use perigee_types::{ComponentId, EventSet, Fault, NodeId, OwnerId, PropId};
    use perigee_ui::{Tree, UiLimits};
    use perigee_vm::{Host, HostError, VmConfig, VmFactory};

    let slot_spec = ComponentSpec {
        name: "@test/slot".into(),
        version: Version::new(1, 0),
        fingerprint: 0x0123_4567_89ab_cdef,
        groups: vec![],
        props: vec![],
        events: vec![],
        children: ChildRule::One,
        measure: Measure::Container,
        a11y: A11ySpec {
            role: A11yRole::None,
            name_from: None,
        },
        platforms: vec![Platform::Android, Platform::Ios],
        behaviors: vec![],
        variants: None,
        grants: vec![],
    };
    let slot_script = r#"--!strict
local component = require("@perigee/component")
return table.freeze({
    Slot = component.define({
        name = "@test/slot",
        fingerprint = "0123456789abcdef",
        children = "one",
        props = {},
        required = {},
        style = {},
        a11y = {},
        events = {},
    }),
})"#;

    let run = |body: &str| {
        let mut specs = perigee_builtins::components::components();
        specs.push(slot_spec.clone());
        let components = Arc::new(ComponentTable::new(specs).expect("unique"));
        let scripts = Arc::new(
            [
                (
                    "@perigee/builtins".to_owned(),
                    perigee_builtins::components::SCRIPT.into(),
                ),
                ("@test/slot".to_owned(), slot_script.into()),
            ]
            .into(),
        );
        let heap = Pool::new(8 << 20).reserve(8 << 20).expect("room");
        let mut vm = LuauFactory::new()
            .create(VmConfig {
                heap,
                turn_ms: 1_000,
                turn_elapsed_ms: 1_000,
                first_turn_ms: None,
                first_turn_elapsed_ms: None,
                clock: Arc::new(ManualClock::new()),
                components: components.clone(),
                scripts,
                methods: Arc::default(),
                debug: true,
            })
            .expect("vm");
        let mut tree = Tree::new(
            components,
            UiLimits {
                nodes: 5_000,
                depth: 50,
            },
        );
        struct Direct<'a, 'b>(&'a mut perigee_ui::Txn<'b>);
        fn map<T>(r: Result<T, perigee_ui::UiFault>) -> Result<T, HostError> {
            r.map_err(|f| HostError::new(f.code, f.message))
        }
        impl Host for Direct<'_, '_> {
            fn open_owner(&mut self, parent: OwnerId) -> Result<OwnerId, HostError> {
                map(self.0.open_owner(parent))
            }
            fn release_owner(&mut self, owner: OwnerId) -> Result<(), HostError> {
                map(self.0.release_owner(owner))
            }
            fn create(&mut self, owner: OwnerId, kind: ComponentId) -> Result<NodeId, HostError> {
                map(self.0.create(owner, kind))
            }
            fn set(&mut self, id: NodeId, prop: PropId, value: &Value) -> Result<(), HostError> {
                map(self.0.set(id, prop, value))
            }
            fn reset(&mut self, id: NodeId, prop: PropId) -> Result<(), HostError> {
                map(self.0.reset(id, prop))
            }
            fn bind(&mut self, id: NodeId, events: EventSet) -> Result<(), HostError> {
                map(self.0.bind(id, events))
            }
            fn place(
                &mut self,
                parent: NodeId,
                id: NodeId,
                before: Option<NodeId>,
            ) -> Result<(), HostError> {
                map(self.0.place(parent, id, before))
            }
            fn remove(&mut self, id: NodeId) -> Result<(), HostError> {
                map(self.0.remove(id))
            }
            fn report(&mut self, _: Fault, _: Diagnostic) {}
            fn warn(&mut self, _: &str) {}
            fn request_turn(&mut self) {}
        }
        let main = format!(
            "local ui = require('@perigee/std')\nlocal ext = require('@test/slot')\nreturn function() {body} end"
        );
        let program = Program {
            pack: "test".into(),
            entry: "main.luau".into(),
            sources: [("main.luau".to_owned(), main.into())].into(),
            ..Program::default()
        };
        let res = {
            let mut txn = tree.begin();
            let res = vm.mount(&program, &mut Direct(&mut txn));
            if res.is_ok() {
                txn.commit();
            }
            res
        };
        (res, tree.len())
    };

    assert!(run("return ext.Slot({})").0.is_ok());
    assert!(
        run("return ext.Slot({ ui.Text({ text = 'ok' }) })")
            .0
            .is_ok()
    );

    let (err, _) = run("return ext.Slot({ ui.Text({ text = 'a' }), ui.Text({ text = 'b' }) })");
    let found = ending(err);
    assert!(found.starts_with("invalid_child in setup:"), "{found}");
    assert!(found.contains("@test/slot takes one child"), "{found}");

    // Even two hidden Show regions are two positional children and must be rejected in check().
    let (err, _) = run(
        "local function off() return ui.Show({ when = function() return false end, render = function() return ui.View({}) end }) end
        return ext.Slot({ off(), off() })",
    );
    let found = ending(err);
    assert!(found.starts_with("invalid_child in setup:"), "{found}");
    assert!(found.contains("@test/slot takes one child"), "{found}");

    // Rejected before creating any node inside Catch.
    let (ok, count) = run("return ui.View({
            ui.Catch({
                render = function()
                    return ext.Slot({ ui.Text({ text = 'a' }), ui.Text({ text = 'b' }) })
                end,
                fallback = function() return ui.Text({ text = 'safe' }) end,
            }),
        })");
    assert!(ok.is_ok());
    assert_eq!(count, 2, "only root View and fallback Text");
}

#[test]
fn catch_fallback_placement_error_terminates_cleanly() {
    // At root, even inside an outer Catch: a fallback that fails placement must end the mount.
    let found = refusal(
        "return ui.Catch({
            render = function()
                return ui.Catch({
                    render = function() error('first') end,
                    fallback = function()
                        return ui.For({
                            each = function() return { 1, 2 } end,
                            key = tostring,
                            render = function() return ui.View({}) end,
                        })
                    end,
                })
            end,
            fallback = function() return ui.Text({ text = 'outer must not catch' }) end,
        })",
    );
    assert!(found.starts_with("invalid_child in setup:"), "{found}");
    assert!(found.contains("a screen has one root"), "{found}");

    // On an event turn, a fallback placement error (depth limit) terminates with `limit`, not `script`.
    let mut screen = Screen::of(
        "local function deep(n)
            if n == 0 then return ui.Text({ text = 'leaf' }) end
            return ui.View({ deep(n - 1) })
        end
        return ui.View({
            ui.Catch({
                render = function()
                    return ui.Button({ label = 'Go', on_press = function() error('boom') end })
                end,
                fallback = function() return deep(55) end,
            }),
        })",
    );
    let found = ending(screen.try_press("Go"));
    assert!(found.starts_with("limit in setup:"), "{found}");
    assert!(found.contains("more than 50 levels"), "{found}");
}

#[test]
fn theme_preserves_empty_override_scopes() {
    let mut screen = Screen::of(
        "local function pair(light)
            local color = { kind = 'color', light = light, dark = light }
            return { fill = color, ink = color }
        end
        local ov, set_ov = ui.signal({ accent = pair('#111111') })
        return ui.View({
            ui.Theme({
                override = {},
                render = function() return ui.Text({ text = 'empty' }) end,
            }),
            ui.Theme({
                override = ov,
                render = function() return ui.Text({ text = 'toggle' }) end,
            }),
            ui.Button({ label = 'clear', on_press = function() set_ov({}) end }),
        })",
    );
    assert_eq!(
        screen.prop("empty", id::THEME),
        Some(PropValue::Scopes(vec![Default::default()]))
    );
    screen.press("clear");
    assert_eq!(
        screen.prop("toggle", id::THEME),
        Some(PropValue::Scopes(vec![Default::default()]))
    );
}

#[test]
fn theme_validates_overrides_eagerly_without_children() {
    let hidden = "ui.Show({ when = function() return false end, render = function() return ui.View({}) end })";
    for bad in [
        "{ brand = ui.surface }",
        "{ accent = { fill = ui.accent.fill } }",
        "{ accent = { fill = { kind = 'color', light = 'bad', dark = '#000000' }, ink = ui.accent.ink } }",
        "setmetatable({}, {})",
    ] {
        let body = format!(
            "return ui.View({{ ui.Theme({{ override = {bad}, render = function() return {hidden} end }}) }})"
        );
        let found = refusal(&body);
        assert!(
            found.starts_with("invalid_prop in setup:"),
            "{bad} -> {found}"
        );
    }

    let mut screen = Screen::of(&format!(
        "local ov, set_ov = ui.signal({{}})
        return ui.View({{
            ui.Theme({{ override = ov, render = function() return {hidden} end }}),
            ui.Button({{ label = 'break', on_press = function() set_ov({{ brand = ui.surface }}) end }}),
        }})"
    ));
    let found = ending(screen.try_press("break"));
    assert!(found.starts_with("invalid_prop in getter:"), "{found}");
}

#[test]
fn batch_and_untrack_reject_non_functions_with_invalid_argument() {
    for (call, expected) in [
        ("ui.batch(5)", "batch expects a function"),
        ("ui.batch(nil)", "batch expects a function"),
        ("ui.untrack('no')", "untrack expects a function"),
        ("ui.untrack(nil)", "untrack expects a function"),
    ] {
        let found = refusal(&format!("{call} return ui.View({{}})"));
        assert!(
            found.starts_with("invalid_argument in setup:"),
            "{call} -> {found}"
        );
        assert!(found.contains(expected), "{call} -> {found}");
    }
}

#[test]
fn mixed_platform_plugin_imports_lazily_and_rejects_missing_control_on_call() {
    use perigee_luau::LuauFactory;
    use perigee_sdk::limits::Pool;
    use perigee_test::ManualClock;
    use perigee_types::error::Diagnostic;
    use perigee_types::pack::Program;
    use perigee_types::schema::{
        A11yRole, A11ySpec, ChildRule, ComponentSpec, ComponentTable, Measure, Platform, Version,
    };
    use perigee_types::{ComponentId, EventSet, Fault, NodeId, OwnerId, PropId};
    use perigee_ui::{Tree, UiLimits};
    use perigee_vm::{Host, HostError, VmConfig, VmFactory};

    let portable_spec = ComponentSpec {
        name: "@mixed/portable".into(),
        version: Version::new(1, 0),
        fingerprint: 0x1111_2222_3333_4444,
        groups: vec![],
        props: vec![],
        events: vec![],
        children: ChildRule::Many,
        measure: Measure::Container,
        a11y: A11ySpec {
            role: A11yRole::None,
            name_from: None,
        },
        platforms: vec![Platform::Android, Platform::Ios],
        behaviors: vec![],
        variants: None,
        grants: vec![],
    };
    let stale_spec = ComponentSpec {
        name: "@mixed/stale".into(),
        version: Version::new(1, 0),
        fingerprint: 0xaaaa_bbbb_cccc_dddd,
        groups: vec![],
        props: vec![],
        events: vec![],
        children: ChildRule::None,
        measure: Measure::Container,
        a11y: A11ySpec {
            role: A11yRole::None,
            name_from: None,
        },
        platforms: vec![Platform::Android, Platform::Ios],
        behaviors: vec![],
        variants: None,
        grants: vec![],
    };
    // Note: `@mixed/ios_only` is intentionally omitted from `ComponentTable`, and `@mixed/stale`
    // has a mismatched fingerprint in the generated script.
    let mixed_script = r#"--!strict
local component = require("@perigee/component")
return table.freeze({
    Portable = component.define({
        name = "@mixed/portable",
        fingerprint = "1111222233334444",
        children = "many",
        props = {},
        required = {},
        style = {},
        a11y = {},
        events = {},
    }),
    IosOnly = component.define({
        name = "@mixed/ios_only",
        fingerprint = "5555666677778888",
        children = "none",
        props = {},
        required = {},
        style = {},
        a11y = {},
        events = {},
    }),
    Stale = component.define({
        name = "@mixed/stale",
        fingerprint = "0000000000000000",
        children = "none",
        props = {},
        required = {},
        style = {},
        a11y = {},
        events = {},
    }),
})"#;

    let mut specs = perigee_builtins::components::components();
    specs.push(portable_spec);
    specs.push(stale_spec);
    let components = Arc::new(ComponentTable::new(specs).expect("unique"));
    let scripts = Arc::new(
        [
            (
                "@perigee/builtins".to_owned(),
                perigee_builtins::components::SCRIPT.into(),
            ),
            ("@mixed/controls".to_owned(), mixed_script.into()),
        ]
        .into(),
    );
    let heap = Pool::new(8 << 20).reserve(8 << 20).expect("room");
    let mut vm = LuauFactory::new()
        .create(VmConfig {
            heap,
            turn_ms: 1_000,
            turn_elapsed_ms: 1_000,
            first_turn_ms: None,
            first_turn_elapsed_ms: None,
            clock: Arc::new(ManualClock::new()),
            components: components.clone(),
            scripts,
            methods: Arc::default(),
            debug: true,
        })
        .expect("vm");
    let mut tree = Tree::new(
        components,
        UiLimits {
            nodes: 5_000,
            depth: 50,
        },
    );
    struct Direct<'a, 'b> {
        txn: &'a mut perigee_ui::Txn<'b>,
        reports: Vec<String>,
    }
    fn map<T>(r: Result<T, perigee_ui::UiFault>) -> Result<T, HostError> {
        r.map_err(|f| HostError::new(f.code, f.message))
    }
    impl Host for Direct<'_, '_> {
        fn open_owner(&mut self, parent: OwnerId) -> Result<OwnerId, HostError> {
            map(self.txn.open_owner(parent))
        }
        fn release_owner(&mut self, owner: OwnerId) -> Result<(), HostError> {
            map(self.txn.release_owner(owner))
        }
        fn create(&mut self, owner: OwnerId, kind: ComponentId) -> Result<NodeId, HostError> {
            map(self.txn.create(owner, kind))
        }
        fn set(&mut self, id: NodeId, prop: PropId, value: &Value) -> Result<(), HostError> {
            map(self.txn.set(id, prop, value))
        }
        fn reset(&mut self, id: NodeId, prop: PropId) -> Result<(), HostError> {
            map(self.txn.reset(id, prop))
        }
        fn bind(&mut self, id: NodeId, events: EventSet) -> Result<(), HostError> {
            map(self.txn.bind(id, events))
        }
        fn place(
            &mut self,
            parent: NodeId,
            id: NodeId,
            before: Option<NodeId>,
        ) -> Result<(), HostError> {
            map(self.txn.place(parent, id, before))
        }
        fn remove(&mut self, id: NodeId) -> Result<(), HostError> {
            map(self.txn.remove(id))
        }
        fn report(&mut self, fault: Fault, diagnostic: Diagnostic) {
            self.reports.push(format!(
                "{} in {}: {}",
                fault.code.name(),
                fault.phase.name(),
                diagnostic.message()
            ));
        }
        fn warn(&mut self, _: &str) {}
        fn request_turn(&mut self) {}
    }

    let main = r#"
        local ui = require("@perigee/std")
        local mixed = require("@mixed/controls")
        return function()
            return mixed.Portable({
                ui.Text({ text = "portable-ok" }),
                ui.Catch({
                    render = function()
                        return mixed.IosOnly({})
                    end,
                    fallback = function(fault)
                        return ui.Text({ text = `ios:{fault.code}:{fault.phase}` })
                    end,
                }),
                ui.Catch({
                    render = function()
                        return mixed.Stale({})
                    end,
                    fallback = function(fault)
                        return ui.Text({ text = `stale:{fault.code}:{fault.phase}` })
                    end,
                }),
            })
        end
    "#;
    let program = Program {
        pack: "test".into(),
        entry: "main.luau".into(),
        sources: [("main.luau".to_owned(), main.into())].into(),
        ..Program::default()
    };
    let reports = {
        let mut txn = tree.begin();
        let mut host = Direct {
            txn: &mut txn,
            reports: Vec::new(),
        };
        vm.mount(&program, &mut host)
            .expect("importing mixed plugin and rendering portable part must succeed");
        let reports = host.reports;
        txn.commit();
        reports
    };

    let texts: Vec<String> = tree
        .snapshot()
        .into_iter()
        .filter_map(|node| match node.props.get(&text::TEXT) {
            Some(PropValue::Str(s)) => Some(s.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        texts,
        [
            "portable-ok",
            "ios:unavailable:setup",
            "stale:unavailable:setup"
        ]
    );
    assert!(
        reports
            .iter()
            .any(|r| r.contains("this app has no component @mixed/ios_only")),
        "{reports:#?}"
    );
    assert!(
        reports
            .iter()
            .any(|r| r.contains("another version of its descriptor")),
        "{reports:#?}"
    );
}

#[test]
fn unscoped_computed_subscriptions_do_not_pin_memory_on_long_lived_signal() {
    use perigee_luau::LuauFactory;
    use perigee_sdk::limits::Pool;
    use perigee_test::ManualClock;
    use perigee_types::error::Diagnostic;
    use perigee_types::pack::Program;
    use perigee_types::schema::ComponentTable;
    use perigee_types::{ComponentId, EventId, EventSet, Fault, NodeId, OwnerId, PropId};
    use perigee_ui::{Tree, UiLimits};
    use perigee_vm::{Host, HostError, VmConfig, VmFactory};

    let components =
        Arc::new(ComponentTable::new(perigee_builtins::components::components()).expect("unique"));
    let scripts = Arc::new(
        [(
            "@perigee/builtins".to_owned(),
            perigee_builtins::components::SCRIPT.into(),
        )]
        .into(),
    );
    // Deliberately tight heap (2 MiB): mount fits comfortably, while retaining 500 temporary
    // unscoped computeds that each capture an 8 KiB string would require > 4 MiB and fail OOM
    // during `Churn` if `source.subs` keeps them alive.
    let heap = Pool::new(4 << 20).reserve(2 << 20).expect("room");
    let mut vm = LuauFactory::new()
        .create(VmConfig {
            heap,
            turn_ms: 5_000,
            turn_elapsed_ms: 5_000,
            first_turn_ms: None,
            first_turn_elapsed_ms: None,
            clock: Arc::new(ManualClock::new()),
            components: components.clone(),
            scripts,
            methods: Arc::default(),
            debug: false,
        })
        .expect("vm");
    let mut tree = Tree::new(
        components,
        UiLimits {
            nodes: 5_000,
            depth: 50,
        },
    );
    struct Direct<'a, 'b>(&'a mut perigee_ui::Txn<'b>);
    fn map<T>(r: Result<T, perigee_ui::UiFault>) -> Result<T, HostError> {
        r.map_err(|f| HostError::new(f.code, f.message))
    }
    impl Host for Direct<'_, '_> {
        fn open_owner(&mut self, parent: OwnerId) -> Result<OwnerId, HostError> {
            map(self.0.open_owner(parent))
        }
        fn release_owner(&mut self, owner: OwnerId) -> Result<(), HostError> {
            map(self.0.release_owner(owner))
        }
        fn create(&mut self, owner: OwnerId, kind: ComponentId) -> Result<NodeId, HostError> {
            map(self.0.create(owner, kind))
        }
        fn set(&mut self, id: NodeId, prop: PropId, value: &Value) -> Result<(), HostError> {
            map(self.0.set(id, prop, value))
        }
        fn reset(&mut self, id: NodeId, prop: PropId) -> Result<(), HostError> {
            map(self.0.reset(id, prop))
        }
        fn bind(&mut self, id: NodeId, events: EventSet) -> Result<(), HostError> {
            map(self.0.bind(id, events))
        }
        fn place(
            &mut self,
            parent: NodeId,
            id: NodeId,
            before: Option<NodeId>,
        ) -> Result<(), HostError> {
            map(self.0.place(parent, id, before))
        }
        fn remove(&mut self, id: NodeId) -> Result<(), HostError> {
            map(self.0.remove(id))
        }
        fn report(&mut self, _: Fault, _: Diagnostic) {}
        fn warn(&mut self, _: &str) {}
        fn request_turn(&mut self) {}
    }

    let main = setup(
        r#"
        local n, set_n = ui.signal(0)
        local last, set_last = ui.signal(0)
        local active, set_active = ui.signal(nil :: (() -> number)?)
        return ui.View({
            ui.Text({ text = function() return tostring(last()) end }),
            ui.Show({
                when = function() return active() ~= nil end,
                render = function()
                    ui.effect(function()
                        local getter = active()
                        if getter then
                            set_last(getter())
                        end
                    end)
                    return ui.View({})
                end,
            }),
            ui.Button({
                label = "Churn",
                on_press = function()
                    for i = 1, 500 do
                        local payload = string.rep("x", 8192) .. tostring(i)
                        local c = ui.computed(function()
                            return n() + #payload
                        end)
                        set_last(c())
                    end
                    set_n(n() + 1)
                end,
            }),
            ui.Button({
                label = "ShowOne",
                on_press = function()
                    local payload = string.rep("y", 8192) .. tostring(n())
                    local c = ui.computed(function()
                        return n() + #payload
                    end)
                    set_active(c)
                end,
            }),
            ui.Button({
                label = "HideOne",
                on_press = function()
                    set_active(nil)
                    set_n(n() + 1)
                end,
            }),
        })
    "#,
    );
    let program = Program {
        pack: "test".into(),
        entry: "main.luau".into(),
        sources: [("main.luau".to_owned(), main.into())].into(),
        ..Program::default()
    };
    {
        let mut txn = tree.begin();
        vm.mount(&program, &mut Direct(&mut txn)).expect("mount");
        txn.commit();
    }
    let find_button = |tree: &Tree, label: &str| {
        tree.snapshot()
            .into_iter()
            .find(
                |node| matches!(node.props.get(&text::TEXT), Some(PropValue::Str(s)) if s == label),
            )
            .expect("button")
            .id
    };
    let churn_id = find_button(&tree, "Churn");
    let show_id = find_button(&tree, "ShowOne");
    let hide_id = find_button(&tree, "HideOne");
    {
        let mut txn = tree.begin();
        vm.dispatch(
            &ScriptInput::Event {
                node: churn_id,
                event: EventId(1),
                payload: Value::Null,
            },
            &mut Direct(&mut txn),
        )
        .expect("temporary unscoped computeds must not leak and exhaust the 2 MiB heap");
        txn.commit();
    }
    // Also churn 400 unscoped computeds subscribed via Show branches and then hidden.
    for _ in 0..400 {
        for button in [show_id, hide_id] {
            let mut txn = tree.begin();
            vm.dispatch(
                &ScriptInput::Event {
                    node: button,
                    event: EventId(1),
                    payload: Value::Null,
                },
                &mut Direct(&mut txn),
            )
            .expect("disposed Show branches must release unscoped computed subscriptions");
            txn.commit();
        }
    }
}

#[test]
fn cross_pack_require_resolves_entry_and_subpaths_and_blocks_escapes() {
    use std::collections::BTreeMap;

    use perigee_luau::LuauFactory;
    use perigee_sdk::limits::Pool;
    use perigee_test::{ManualClock, RecordingHost};
    use perigee_types::pack::Program;
    use perigee_types::schema::ComponentTable;
    use perigee_vm::{ScriptVm, VmConfig};

    let components = Arc::new(
        ComponentTable::new(perigee_builtins::components::components()).expect("unique names"),
    );
    let scripts = Arc::new(BTreeMap::from([(
        "@perigee/builtins".to_owned(),
        perigee_builtins::components::SCRIPT.into(),
    )]));
    let mut vm = LuauFactory::new()
        .create_luau(VmConfig {
            heap: Pool::new(4 << 20).reserve(4 << 20).expect("room"),
            turn_ms: 1_000,
            turn_elapsed_ms: 1_000,
            first_turn_ms: None,
            first_turn_elapsed_ms: None,
            clock: Arc::new(ManualClock::new()),
            components: components.clone(),
            scripts: scripts.clone(),
            methods: Arc::default(),
            debug: true,
        })
        .expect("vm");

    let program = Program {
        pack: "app".into(),
        entry: "main.luau".into(),
        sources: [(
            "main.luau".to_owned(),
            r#"
local ui = require("@perigee/std")
local kit = require("@acme/ui")
local badge = require("@acme/ui/badge")
return function()
    return ui.View({
        ui.Text({ text = kit.prefix .. ":" .. badge.format(42) }),
    })
end
"#
            .into(),
        )]
        .into(),
        pack_entries: [("@acme/ui".to_owned(), "index.luau".to_owned())].into(),
        extra_packs: [(
            "@acme/ui".to_owned(),
            [
                (
                    "index.luau".to_owned(),
                    "local t = require('./tokens')\nreturn { prefix = t.brand }\n".into(),
                ),
                (
                    "tokens.luau".to_owned(),
                    "return { brand = 'M3E' }\n".into(),
                ),
                (
                    "badge.luau".to_owned(),
                    "local t = require('./tokens')\nreturn { format = function(n) return t.brand .. '-' .. tostring(n) end }\n".into(),
                ),
            ]
            .into(),
        )]
        .into(),
        ..Program::default()
    };

    let mut host = RecordingHost::default();
    vm.mount(&program, &mut host)
        .expect("cross-pack require mounts cleanly");
    assert!(
        host.changes
            .iter()
            .any(|entry| format!("{entry:?}").contains("M3E:M3E-42")),
        "expected cross-pack text in host changes: {:?}",
        host.changes
    );

    // Path traversal inside cross-pack require must be refused.
    let escape_program = Program {
        pack: "app".into(),
        entry: "main.luau".into(),
        sources: [(
            "main.luau".to_owned(),
            "local bad = require('@acme/ui/../secret')\nreturn function() return bad end\n".into(),
        )]
        .into(),
        pack_entries: program.pack_entries,
        extra_packs: program.extra_packs,
        ..Program::default()
    };
    let mut vm2 = LuauFactory::new()
        .create_luau(VmConfig {
            heap: Pool::new(4 << 20).reserve(4 << 20).expect("room"),
            turn_ms: 1_000,
            turn_elapsed_ms: 1_000,
            first_turn_ms: None,
            first_turn_elapsed_ms: None,
            clock: Arc::new(ManualClock::new()),
            components,
            scripts,
            methods: Arc::default(),
            debug: true,
        })
        .expect("vm2");
    assert!(
        vm2.mount(&escape_program, &mut RecordingHost::default())
            .is_err()
    );
}

#[test]
fn codegen_preference_selective_native_and_local_bytecode_prep_enforce_sandbox() {
    use std::collections::BTreeMap;

    use perigee_luau::{
        LuauFactory, compile_source, has_native_annotation, prepare_program_bytecode,
        should_enable_native,
    };
    use perigee_sdk::limits::Pool;
    use perigee_test::{ManualClock, RecordingHost};
    use perigee_types::pack::{CodegenPreference, Program};
    use perigee_types::schema::ComponentTable;
    use perigee_vm::{ScriptVm, VmConfig};

    let native_file = "--!strict\n--!native\nreturn function() return 1 end\n";
    let native_fn =
        "--!strict\n@native\nlocal function hot(n: number) return n * 2 end\nreturn hot\n";
    let plain_ui = "--!strict\nlocal ui = require('@perigee/std')\n-- --!native in body\nreturn function() return ui.View({}) end\n";

    assert!(has_native_annotation(native_file));
    assert!(has_native_annotation(native_fn));
    assert!(!has_native_annotation(plain_ui));

    // Never disables native even when --!native or factory_native is set.
    assert!(!should_enable_native(
        true,
        CodegenPreference::Never,
        native_file
    ));
    assert!(!should_enable_native(
        false,
        CodegenPreference::Never,
        native_fn
    ));
    // Auto enables native selectively for --!native/@native chunks, keeping cold UI interpreted.
    assert!(should_enable_native(
        false,
        CodegenPreference::Auto,
        native_file
    ));
    assert!(should_enable_native(
        false,
        CodegenPreference::Auto,
        native_fn
    ));
    assert!(!should_enable_native(
        false,
        CodegenPreference::Auto,
        plain_ui
    ));
    assert!(should_enable_native(
        true,
        CodegenPreference::Auto,
        plain_ui
    ));
    // Eager enables native for all pack chunks.
    assert!(should_enable_native(
        false,
        CodegenPreference::Eager,
        plain_ui
    ));

    // Untrusted binary chunks passed to compile_source are always refused.
    assert!(compile_source("\x03\x00binary").is_err());

    // prepare_program_bytecode compiles entry + extra pack sources locally and mounts cleanly.
    let mut program = Program {
        pack: "perf".into(),
        entry: "main.luau".into(),
        codegen: CodegenPreference::Auto,
        sources: [(
            "main.luau".to_owned(),
            r#"
--!native
local ui = require("@perigee/std")
local math_lib = require("@acme/math")
return function()
    return ui.View({
        ui.Text({ text = "SUM:" .. tostring(math_lib.sum(10)) }),
    })
end
"#
            .into(),
        )]
        .into(),
        pack_entries: [("@acme/math".to_owned(), "init.luau".to_owned())].into(),
        extra_packs: [(
            "@acme/math".to_owned(),
            [(
                "init.luau".to_owned(),
                "@native\nlocal function sum(n)\n    local s = 0\n    for i = 1, n do s += i end\n    return s\nend\nreturn { sum = sum }\n".into(),
            )]
            .into(),
        )]
        .into(),
        ..Program::default()
    };
    assert_eq!(prepare_program_bytecode(&mut program), 2);
    assert_eq!(program.compiled_bytecode.len(), 2);

    let components = Arc::new(
        ComponentTable::new(perigee_builtins::components::components()).expect("unique names"),
    );
    let scripts = Arc::new(BTreeMap::from([(
        "@perigee/builtins".to_owned(),
        perigee_builtins::components::SCRIPT.into(),
    )]));
    let mut vm = LuauFactory::new()
        .create_luau(VmConfig {
            heap: Pool::new(4 << 20).reserve(4 << 20).expect("room"),
            turn_ms: 1_000,
            turn_elapsed_ms: 1_000,
            first_turn_ms: None,
            first_turn_elapsed_ms: None,
            clock: Arc::new(ManualClock::new()),
            components,
            scripts,
            methods: Arc::default(),
            debug: false,
        })
        .expect("vm");
    let mut host = RecordingHost::default();
    vm.mount(&program, &mut host)
        .expect("mount precompiled native pack");
    assert!(
        host.changes
            .iter()
            .any(|entry| format!("{entry:?}").contains("SUM:55"))
    );
}

#[test]
fn env_exposes_reactive_color_scheme_dark_and_app_version_and_cookie12_shape() {
    use std::collections::BTreeMap;

    use perigee_luau::LuauFactory;
    use perigee_sdk::limits::Pool;
    use perigee_test::{ManualClock, RecordingHost};
    use perigee_types::Env;
    use perigee_types::pack::Program;
    use perigee_types::schema::ComponentTable;
    use perigee_vm::{ScriptInput, ScriptVm, VmConfig};

    let components = Arc::new(
        ComponentTable::new(perigee_builtins::components::components()).expect("unique names"),
    );
    let scripts = Arc::new(BTreeMap::from([(
        "@perigee/builtins".to_owned(),
        perigee_builtins::components::SCRIPT.into(),
    )]));
    let mut vm = LuauFactory::new()
        .create_luau(VmConfig {
            heap: Pool::new(4 << 20).reserve(4 << 20).expect("room"),
            turn_ms: 1_000,
            turn_elapsed_ms: 1_000,
            first_turn_ms: None,
            first_turn_elapsed_ms: None,
            clock: Arc::new(ManualClock::new()),
            components,
            scripts,
            methods: Arc::default(),
            debug: true,
        })
        .expect("vm");

    let program = Program {
        pack: "env-test".into(),
        entry: "main.luau".into(),
        sources: [(
            "main.luau".to_owned(),
            r#"
local ui = require("@perigee/std")
return function()
    return ui.View({
        style = { width = 48, height = 48, shape = "cookie12", transition = "fast_spatial" },
        ui.Text({
            text = function()
                local ver = ui.env.app_version()
                return ui.env.color_scheme() .. ":" .. tostring(ui.env.dark()) .. ":" .. ver.name .. "(" .. ver.build .. ")"
            end,
        }),
    })
end
"#
            .into(),
        )]
        .into(),
        ..Program::default()
    };

    let mut host = RecordingHost::default();
    let light_env = Arc::new(Env {
        viewport_px: (800, 1600),
        density: 2.0,
        dark: false,
        app_version_name: "2.4.1".to_owned(),
        app_version_build: "420".to_owned(),
        ..Env::default()
    });
    vm.dispatch(&ScriptInput::Env(light_env), &mut host)
        .expect("light env");
    vm.mount(&program, &mut host).expect("mount");
    assert!(
        host.changes
            .iter()
            .any(|c| format!("{c:?}").contains("light:false:2.4.1(420)")),
        "expected light env + version in changes: {:?}",
        host.changes
    );

    host.changes.clear();
    let dark_env = Arc::new(Env {
        viewport_px: (800, 1600),
        density: 2.0,
        dark: true,
        app_version_name: "2.4.1".to_owned(),
        app_version_build: "420".to_owned(),
        ..Env::default()
    });
    vm.dispatch(&ScriptInput::Env(dark_env), &mut host)
        .expect("dark env");
    assert!(
        host.changes
            .iter()
            .any(|c| format!("{c:?}").contains("dark:true:2.4.1(420)")),
        "expected reactive dark env update: {:?}",
        host.changes
    );
}

#[test]
fn catch_exposes_fault_message_and_warns_in_debug_only() {
    use std::collections::BTreeMap;

    use perigee_luau::LuauFactory;
    use perigee_sdk::limits::Pool;
    use perigee_test::{ManualClock, RecordingHost};
    use perigee_types::pack::Program;
    use perigee_types::schema::ComponentTable;
    use perigee_vm::{ScriptVm, VmConfig};

    let program = Program {
        pack: "catch-diag".into(),
        entry: "main.luau".into(),
        sources: [(
            "main.luau".to_owned(),
            r#"
local ui = require("@perigee/std")
return function()
    return ui.Catch({
        render = function()
            error("kaboom-bad-style")
        end,
        fallback = function(f)
            return ui.Text({ text = f.code .. "|" .. tostring(f.message) })
        end,
    })
end
"#
            .into(),
        )]
        .into(),
        ..Program::default()
    };

    let run_mode = |debug: bool| {
        let components = Arc::new(
            ComponentTable::new(perigee_builtins::components::components()).expect("unique names"),
        );
        let scripts = Arc::new(BTreeMap::from([(
            "@perigee/builtins".to_owned(),
            perigee_builtins::components::SCRIPT.into(),
        )]));
        let mut vm = LuauFactory::new()
            .create_luau(VmConfig {
                heap: Pool::new(4 << 20).reserve(4 << 20).expect("room"),
                turn_ms: 1_000,
                turn_elapsed_ms: 1_000,
                first_turn_ms: Some(1_000),
                first_turn_elapsed_ms: Some(1_000),
                clock: Arc::new(ManualClock::new()),
                components,
                scripts,
                methods: Arc::default(),
                debug,
            })
            .expect("vm");
        let mut host = RecordingHost::default();
        vm.mount(&program, &mut host).expect("mount");
        host
    };

    let debug_host = run_mode(true);
    assert!(
        debug_host
            .changes
            .iter()
            .any(|c| format!("{c:?}").contains("kaboom-bad-style")),
        "debug Fault.message should reach fallback: {:?}",
        debug_host.changes
    );
    assert!(
        debug_host
            .warnings
            .iter()
            .any(|w| w.contains("ui.Catch") && w.contains("kaboom-bad-style")),
        "debug ui.Catch should log host.warn: {:?}",
        debug_host.warnings
    );

    let release_host = run_mode(false);
    assert!(
        release_host
            .changes
            .iter()
            .any(|c| format!("{c:?}").contains("script|nil")),
        "release Fault.message must stay nil: {:?}",
        release_host.changes
    );
    assert!(
        release_host.warnings.is_empty(),
        "release ui.Catch must not emit debug warnings: {:?}",
        release_host.warnings
    );
}
