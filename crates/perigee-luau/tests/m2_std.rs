//! M2 Wave 1B tests: strict Luau navigation, UTF-16 editor helpers,
//! virtualized lists, and debug-only inspector hooks.

#![forbid(unsafe_code)]

mod common;

use std::sync::Arc;

use common::{Screen, setup};
use perigee_luau::LuauFactory;
use perigee_sdk::limits::Pool;
use perigee_test::{ManualClock, RecordingHost};
use perigee_types::pack::Program;
use perigee_types::schema::ComponentTable;
use perigee_types::{EventId, NodeId, Value};
use perigee_vm::{ScriptInput, ScriptVm, VmConfig};

fn create_luau_vm(debug: bool) -> perigee_luau::LuauVm {
    let components = perigee_builtins::components::components();
    let components = Arc::new(ComponentTable::new(components).expect("unique names"));
    let heap = Pool::new(16 << 20).reserve(16 << 20).expect("room");
    let script = perigee_builtins::components::SCRIPT.into();
    LuauFactory::new()
        .create_luau(VmConfig {
            heap,
            turn_ms: 5_000,
            turn_elapsed_ms: 5_000,
            first_turn_ms: None,
            first_turn_elapsed_ms: None,
            clock: Arc::new(ManualClock::new()),
            components,
            scripts: Arc::new([("@perigee/builtins".to_owned(), script)].into()),
            methods: Arc::default(),
            debug,
        })
        .expect("luau vm")
}

fn program_of(body: &str) -> Program {
    Program {
        pack: "m2-test".into(),
        entry: "main.luau".into(),
        sources: [("main.luau".to_owned(), setup(body).into())].into(),
        ..Program::default()
    }
}

// ============================================================================
// 1. Navigation: Stack, Transitions, Eviction, Deep Links, Snapshot/Restore, Tabs, Sheet
// ============================================================================

#[test]
fn nav_stack_duplicate_routes_keep_distinct_instance_ids_and_drafts() {
    let mut screen = Screen::of(
        r#"
        local stack = ui.nav.create_stack({
            routes = { home = true, course = true },
            initial = "home",
        })
        local drafts: { [number]: { get: () -> string, set: (string) -> () } } = {}
        local function draft_for(id: number)
            if not drafts[id] then
                local g, s = ui.signal("")
                drafts[id] = { get = g, set = s }
            end
            return drafts[id]
        end

        local first_course = stack.push("course", { id = 101 })
        local second_course = stack.push("course", { id = 202 })
        assert(first_course ~= second_course, "same route must get distinct instance_id")
        draft_for(first_course).set("Draft A")
        draft_for(second_course).set("Draft B")

        return ui.View {
            ui.Text {
                text = function()
                    local top = stack.top()
                    local d = draft_for(top.instance_id).get()
                    return `{top.route}:{top.instance_id}:{d}`
                end,
            },
            ui.Button {
                label = "Pop",
                on_press = function()
                    assert(stack.pop() == true)
                end,
            },
        }
    "#,
    );

    let texts = screen.texts();
    assert!(texts[0].starts_with("course:"), "{texts:?}");
    assert!(texts[0].ends_with(":Draft B"), "{texts:?}");
    let top_before = texts[0].clone();

    screen.press("Pop");
    let texts_after = screen.texts();
    assert!(texts_after[0].starts_with("course:"), "{texts_after:?}");
    assert!(texts_after[0].ends_with(":Draft A"), "{texts_after:?}");
    assert_ne!(top_before, texts_after[0]);
}

#[test]
fn nav_stack_can_dismiss_blocks_pop_and_reconciles_transitions_once() {
    let mut screen = Screen::of(
        r#"
        local blocked_ids: { number } = {}
        local blocked_count, set_blocked_count = ui.signal(0)
        local stack = ui.nav.create_stack({
            routes = { home = true, edit = true, detail = true },
            initial = "home",
            on_back_blocked = function(entry)
                table.insert(blocked_ids, entry.instance_id)
                set_blocked_count(#blocked_ids)
            end,
        })
        local edit_id = stack.push("edit")
        stack.set_can_dismiss(edit_id, false)

        return ui.View {
            ui.Text {
                text = function()
                    return `{stack.top().route}|back={tostring(stack.can_go_back())}|dismiss={tostring(stack.can_dismiss())}|blocked={blocked_count()}`
                end,
            },
            ui.Button {
                label = "TryBlocked",
                on_press = function()
                    assert(stack.pop() == false)
                    assert(stack.begin_transition("t-blocked") == false)
                    assert(#blocked_ids == 2)
                    assert(blocked_ids[1] == edit_id and blocked_ids[2] == edit_id)
                end,
            },
            ui.Button {
                label = "AllowAndCancel",
                on_press = function()
                    stack.set_can_dismiss(edit_id, true)
                    assert(stack.begin_transition("t1") == true)
                    assert(stack.pending_transition() ~= nil)
                    assert(stack.cancel_transition("t1") == true)
                    -- Duplicate cancel is a no-op with zero duplicate outcomes.
                    assert(stack.cancel_transition("t1") == false)
                    assert(stack.commit_transition("t1") == false)
                    assert(stack.top().instance_id == edit_id)
                end,
            },
            ui.Button {
                label = "CommitOnce",
                on_press = function()
                    assert(stack.begin_transition("t2") == true)
                    assert(stack.commit_transition("t2") == true)
                    -- Duplicate commit and unknown tokens are ignored.
                    assert(stack.commit_transition("t2") == false)
                    assert(stack.commit_transition("unknown") == false)
                    assert(stack.top().route == "home")
                end,
            },
            ui.Button {
                label = "StaleCancelledByPush",
                on_press = function()
                    stack.push("edit")
                    assert(stack.begin_transition("t3") == true)
                    -- Conflicting stack mutation cancels the stale pending transition.
                    stack.push("detail")
                    assert(stack.pending_transition() == nil)
                    assert(stack.commit_transition("t3") == false)
                    assert(stack.top().route == "detail")
                end,
            },
        }
    "#,
    );

    assert_eq!(screen.texts()[0], "edit|back=true|dismiss=false|blocked=0");

    screen.press("TryBlocked");
    assert_eq!(screen.texts()[0], "edit|back=true|dismiss=false|blocked=2");

    screen.press("AllowAndCancel");
    assert_eq!(screen.texts()[0], "edit|back=true|dismiss=true|blocked=2");

    screen.press("CommitOnce");
    assert_eq!(screen.texts()[0], "home|back=false|dismiss=true|blocked=2");

    screen.press("StaleCancelledByPush");
    assert_eq!(screen.texts()[0], "detail|back=true|dismiss=true|blocked=2");
}

#[test]
fn nav_stack_bounded_mounted_eviction_and_deep_link_queue() {
    let screen = Screen::of(
        r#"
        local evicted: { string } = {}
        local disposed: { number } = {}
        local stack = ui.nav.create_stack({
            routes = { r1 = true, r2 = true, r3 = true, r4 = true, deep1 = true, deep2 = true },
            initial = "r1",
            max_mounted = 3,
            on_evict = function(entry)
                table.insert(evicted, entry.route)
            end,
        })
        local r1_id = stack.top().instance_id
        assert(stack.on_entry_dispose(r1_id, function()
            table.insert(disposed, r1_id)
        end))

        -- Queue deep links before mark_ready(); must NOT push yet.
        stack.enqueue_deep_link("deep1", { source = "link" })
        stack.enqueue_deep_link("deep2")
        assert(stack.pending_deep_links() == 2)
        assert(stack.top().route == "r1")

        stack.push("r2")
        stack.push("r3")
        assert(#stack.mounted_entries() == 3)
        assert(stack.entries()[1].layout_deferred == true)
        assert(stack.entries()[3].layout_deferred == false)

        -- 4th push evicts r1 (disposing its cleanups).
        stack.push("r4")
        assert(#stack.mounted_entries() == 3)
        assert(stack.entries()[1].mounted == false)
        assert(#evicted == 1 and evicted[1] == "r1")
        assert(#disposed == 1 and disposed[1] == r1_id)

        -- Begin a transition, then call mark_ready(): deep links must wait for transition settlement!
        assert(stack.begin_transition("nav-tx") == true)
        stack.mark_ready()
        assert(stack.top().route == "r4", "deep links wait for pending transition")
        assert(stack.pending_deep_links() == 2)

        -- Settling the transition immediately drains queued deep links in FIFO order.
        assert(stack.commit_transition("nav-tx") == true)
        assert(stack.pending_deep_links() == 0)
        assert(stack.top().route == "deep2")
        local entries = stack.entries()
        assert(entries[#entries - 1].route == "deep1")
        assert(entries[#entries - 1].params and entries[#entries - 1].params.source == "link")

        return ui.View {
            ui.Text { text = function() return stack.top().route end },
        }
    "#,
    );

    assert_eq!(screen.texts(), vec!["deep2"]);
}

#[test]
fn nav_stack_snapshot_validation_and_restore_fresh_ids_and_fallbacks() {
    let screen = Screen::of(
        r#"
        local stack = ui.nav.create_stack({
            routes = { home = true, course = true, removed_later = true },
            initial = "home",
        })
        local orig_home = stack.top().instance_id
        local orig_course = stack.push("course", { id = 7, nested = { ok = true } })
        local snap = stack.snapshot()
        assert(snap.version == 1)
        assert(#snap.entries == 2)
        assert(snap.entries[1].route == "home")
        assert(snap.entries[2].route == "course")
        assert(snap.entries[2].params and snap.entries[2].params.id == 7)

        -- Reject non-plain data in snapshot (functions and tables with metatables).
        stack.push("course", { bad = function() end })
        local ok_fn = pcall(stack.snapshot)
        assert(not ok_fn, "snapshot must reject functions")

        local with_meta = setmetatable({ x = 1 }, { __index = {} })
        stack.replace("course", { bad = with_meta })
        local ok_meta = pcall(stack.snapshot)
        assert(not ok_meta, "snapshot must reject tables with metatables")

        -- Restore valid snapshot into a pack that still has `course`: fresh instance_ids!
        local restored_stack = ui.nav.create_stack({
            routes = { home = true, course = true },
            initial = "home",
        })
        assert(restored_stack.restore(snap) == true)
        local r_entries = restored_stack.entries()
        assert(#r_entries == 2)
        assert(r_entries[1].route == "home" and r_entries[1].instance_id ~= orig_home)
        assert(r_entries[2].route == "course" and r_entries[2].instance_id ~= orig_course)
        assert(r_entries[2].params and r_entries[2].params.id == 7)

        -- Restore into a pack where `course` was removed: falls back cleanly to `initial`!
        local updated_pack_stack = ui.nav.create_stack({
            routes = { home = true },
            initial = "home",
        })
        assert(updated_pack_stack.restore(snap) == false)
        assert(#updated_pack_stack.entries() == 1)
        assert(updated_pack_stack.top().route == "home")

        -- Restore with unknown snapshot version: falls back cleanly to `initial`!
        assert(restored_stack.restore({ version = 99, entries = { { route = "course" } } }) == false)
        assert(#restored_stack.entries() == 1)
        assert(restored_stack.top().route == "home")

        return ui.View { ui.Text { text = "snapshot-ok" } }
    "#,
    );

    assert_eq!(screen.texts(), vec!["snapshot-ok"]);
}

#[test]
fn nav_tabs_and_sheet_independence_restore_and_can_dismiss() {
    let mut screen = Screen::of(
        r#"
        local tabs = ui.nav.create_tabs({
            tabs = {
                { id = "feed", routes = { list = true, item = true }, initial = "list" },
                { id = "profile", routes = { me = true, settings = true }, initial = "me" },
            },
            initial = "feed",
        })
        tabs.stack("feed").push("item", { id = 10 })
        tabs.select("profile")
        tabs.stack("profile").push("settings")
        tabs.select("feed")
        -- Each tab kept its own independent stack across switches.
        assert(tabs.stack("feed").top().route == "item")
        assert(tabs.stack("profile").top().route == "settings")

        local tab_snap = tabs.snapshot()
        assert(tab_snap.version == 1 and tab_snap.selected == "feed")

        -- Restore with an invalid selected tab falls back to initial tab while preserving valid stacks.
        local bad_tab_snap = {
            version = 1,
            selected = "deleted_tab",
            stacks = tab_snap.stacks,
        }
        assert(tabs.restore(bad_tab_snap) == false)
        assert(tabs.selected() == "feed")
        assert(tabs.stack("profile").top().route == "settings")

        -- Sheet respects can_dismiss and fires on_back_blocked.
        local sheet_blocked, set_sheet_blocked = ui.signal(0)
        local sheet_dismissed, set_sheet_dismissed = ui.signal(0)
        local sheet = ui.nav.create_sheet({
            open = true,
            detents = { "medium", "large" },
            can_dismiss = false,
            on_back_blocked = function()
                set_sheet_blocked(sheet_blocked() + 1)
            end,
            on_dismiss = function()
                set_sheet_dismissed(sheet_dismissed() + 1)
            end,
        })

        return ui.View {
            ui.Text {
                text = function()
                    return `open={tostring(sheet.is_open())}|blocked={sheet_blocked()}|dismissed={sheet_dismissed()}`
                end,
            },
            ui.Button {
                label = "DismissBlocked",
                on_press = function()
                    assert(sheet.request_dismiss() == false)
                    assert(sheet.begin_dismiss("s1") == false)
                end,
            },
            ui.Button {
                label = "AllowAndDismiss",
                on_press = function()
                    sheet.set_can_dismiss(true)
                    assert(sheet.begin_dismiss("s2") == true)
                    assert(sheet.cancel_dismiss("s2") == true)
                    assert(sheet.is_open() == true)
                    assert(sheet.request_dismiss() == true)
                end,
            },
        }
    "#,
    );

    assert_eq!(screen.texts()[0], "open=true|blocked=0|dismissed=0");
    screen.press("DismissBlocked");
    assert_eq!(screen.texts()[0], "open=true|blocked=2|dismissed=0");
    screen.press("AllowAndDismiss");
    assert_eq!(screen.texts()[0], "open=false|blocked=2|dismissed=1");
}

// ============================================================================
// 2. UTF-16 <-> UTF-8 Byte Offsets & TextInput Edit Sequencing
// ============================================================================

#[test]
fn utf16_round_trips_ascii_japanese_combining_and_emoji_surrogates() {
    let screen = Screen::of(
        r#"
        local u16 = ui.utf16

        -- ASCII
        assert(u16.len("") == 0)
        assert(u16.to_byte("", 0) == 1)
        assert(u16.from_byte("", 1) == 0)
        assert(u16.len("hello") == 5)
        assert(u16.to_byte("hello", 3) == 4)
        assert(u16.from_byte("hello", 4) == 3)

        -- Japanese kanji & kana (BMP: 3 UTF-8 bytes = 1 UTF-16 unit each)
        local jp = "日本語かな"
        assert(u16.len(jp) == 5)
        for u = 0, 5 do
            local b = u16.to_byte(jp, u)
            assert(b == u * 3 + 1)
            assert(u16.from_byte(jp, b) == u)
        end

        -- Combining mark: "e" (U+0065) + combining acute (U+0301, 2 UTF-8 bytes, 1 UTF-16 unit)
        local comb = "e\u{0301}x"
        assert(u16.len(comb) == 3)
        assert(u16.to_byte(comb, 0) == 1)
        assert(u16.to_byte(comb, 1) == 2)
        assert(u16.to_byte(comb, 2) == 4)
        assert(u16.to_byte(comb, 3) == 5)
        assert(u16.from_byte(comb, 4) == 2)

        -- 4-byte emoji surrogate pair: "a😀b"
        local emoji = "a😀b"
        assert(u16.len(emoji) == 4)
        assert(u16.to_byte(emoji, 0) == 1)
        assert(u16.to_byte(emoji, 1) == 2)
        assert(u16.to_byte(emoji, 3) == 6)
        assert(u16.to_byte(emoji, 4) == 7)
        assert(u16.from_byte(emoji, 1) == 0)
        assert(u16.from_byte(emoji, 2) == 1)
        assert(u16.from_byte(emoji, 6) == 3)
        assert(u16.from_byte(emoji, 7) == 4)

        -- Mid-surrogate rejected in strict mode, safely clamped when requested.
        assert(not pcall(u16.to_byte, emoji, 2))
        assert(u16.to_byte(emoji, 2, "clamp_start") == 2)
        assert(u16.to_byte(emoji, 2, "clamp_end") == 6)
        -- Out of range and mid-UTF-8 continuation byte rejected.
        assert(not pcall(u16.to_byte, emoji, -1))
        assert(not pcall(u16.to_byte, emoji, 5))
        assert(not pcall(u16.from_byte, emoji, 3))

        -- Family ZWJ emoji: 4 astral scalars (2 each = 8) + 3 ZWJ (1 each = 3) = 11 UTF-16 units.
        local family = "👨‍👩‍👧‍👦"
        assert(u16.len(family) == 11)
        local end_byte = u16.to_byte(family, 11)
        assert(end_byte == #family + 1)
        assert(u16.from_byte(family, end_byte) == 11)

        -- Round-trip every valid scalar boundary in mixed string.
        local mixed = "Hi日本e\u{0301}😀👨‍👩‍👧‍👦!"
        for byte_pos in utf8.codes(mixed) do
            local u = u16.from_byte(mixed, byte_pos)
            assert(u16.to_byte(mixed, u) == byte_pos)
        end

        return ui.View { ui.Text { text = "utf16-ok" } }
    "#,
    );

    assert_eq!(screen.texts(), vec!["utf16-ok"]);
}

#[test]
fn utf16_edit_sequencing_preserves_edit_42_and_defers_during_composition() {
    let screen = Screen::of(
        r#"
        local u16 = ui.utf16

        -- Scenario 1: User types edit 42 ("hello 😀 world") while delayed clear for edit 41 arrives.
        local current = "hello 😀 world"
        local stale = u16.apply_edit(current, 42, 41, "", 0, u16.len(current))
        assert(stale.status == "stale")
        assert(stale.text == current, "delayed clear for edit 41 must preserve edit 42")
        assert(stale.seq == 42)

        -- Scenario 2: Matching base_seq replaces emoji cleanly using UTF-16 offsets.
        local applied = u16.apply_edit(current, 42, 42, "✨", 6, 8)
        assert(applied.status == "applied")
        assert(applied.text == "hello ✨ world")
        assert(applied.seq == 43)

        -- Scenario 3: Mid-surrogate range is rejected without mutating text.
        local bad = u16.apply_edit(current, 42, 42, "X", 7, 8)
        assert(bad.status == "invalid")
        assert(bad.text == current)
        assert(bad.seq == 42)

        -- Scenario 4: Active IME composition defers programmatic replacement until commit.
        local ed = u16.editor_state("nihon", 10, false, "note-input")
        ed = u16.begin_composition(ed)
        local deferred = u16.apply_edit(ed, ed.seq, 10, "cleared", 0, 5)
        assert(deferred.status == "deferred")
        assert(deferred.text == "nihon")
        assert(deferred.composing == true)
        assert(deferred.pending ~= nil)

        -- 4a. Composition commits without advancing seq: deferred replacement applies cleanly!
        local after_same = u16.commit_composition(deferred, "nihon", 10)
        assert(after_same.status == "applied")
        assert(after_same.text == "cleared")
        assert(after_same.seq == 11)
        assert(after_same.composing == false)
        assert(after_same.pending == nil)

        -- 4b. Composition commits new kanji with newer seq 11: stale deferred replacement drops!
        local after_kanji = u16.commit_composition(deferred, "日本", 11)
        assert(after_kanji.status == "stale")
        assert(after_kanji.text == "日本")
        assert(after_kanji.seq == 11)
        assert(after_kanji.composing == false)

        return ui.View { ui.Text { text = "edit-seq-ok" } }
    "#,
    );

    assert_eq!(screen.texts(), vec!["edit-seq-ok"]);
}

// ============================================================================
// 3. Virtualized List: 10,000 rows, keys, recycling, anchor, prefetch, pinning, metrics
// ============================================================================

#[test]
fn virtual_list_10000_rows_bounded_window_and_duplicate_key_rejection() {
    let screen = Screen::of(
        r#"
        type Row = { id: string, rev: number, label: string }
        local list = ui.virtual_list.create({
            key = function(item: Row) return item.id end,
            content_rev = function(item: Row) return item.rev end,
            estimate_height_px = 50,
            max_rows = 24,
            max_bytes = 64 * 1024,
            margin_px = 100,
        })

        local rows: { Row } = {}
        for i = 1, 10000 do
            rows[i] = { id = `row-{i}`, rev = 1, label = `Item {i}` }
        end
        list.set_items(rows)
        assert(list.item_count() == 10000)
        assert(list.total_height() == 500000)

        -- Scroll to top, middle, and bottom: mounted count always bounded by max_rows.
        list.update_viewport({ viewport_top = 0, viewport_height = 500, velocity_px_per_s = 0 })
        assert(#list.mounted() > 0 and #list.mounted() <= 24)
        assert(list.anchor().key == "row-1")

        list.update_viewport({ viewport_top = 250000, viewport_height = 500, velocity_px_per_s = 1200, prep_ms = 50 })
        local mid = list.mounted()
        assert(#mid > 0 and #mid <= 24)
        assert(list.anchor().key == "row-5001")
        assert(list.row_offset("row-5001") == 250000)

        list.update_viewport({ viewport_top = 499500, viewport_height = 500, velocity_px_per_s = 0 })
        local bot = list.mounted()
        assert(#bot > 0 and #bot <= 24)
        assert(bot[#bot].key == "row-10000")

        -- Duplicate keys are rejected atomically without disturbing the 10,000 existing rows.
        local ok = pcall(list.set_items, {
            { id = "dup", rev = 1, label = "A" },
            { id = "dup", rev = 1, label = "B" },
        })
        assert(not ok, "duplicate keys must be rejected")
        assert(list.item_count() == 10000)

        return ui.View { ui.Text { text = "vlist-10k-ok" } }
    "#,
    );

    assert_eq!(screen.texts(), vec!["vlist-10k-ok"]);
}

#[test]
fn virtual_list_cell_recycling_advances_binding_gen_and_resets_local_state() {
    let screen = Screen::of(
        r#"
        type Row = { id: string, title: string }
        local list = ui.virtual_list.create({
            key = function(item: Row) return item.id end,
            estimate_height_px = 100,
            max_rows = 6,
            margin_px = 0,
        })

        local rows: { Row } = {}
        for i = 1, 50 do
            rows[i] = { id = `k{i}`, title = `T{i}` }
        end
        list.set_items(rows)
        list.update_viewport({ viewport_top = 0, viewport_height = 300 })

        local first_slot = list.mounted_by_key("k1")
        assert(first_slot ~= nil)
        local orig_cell_id = first_slot.cell_id
        local orig_gen = first_slot.binding_gen
        first_slot.local_state.draft = "unsaved-for-k1"
        local cleaned = 0
        assert(list.on_cell_cleanup(orig_cell_id, function()
            cleaned += 1
        end))

        -- Replacing the snapshot for the same key updates its live getter and advances binding_gen.
        local updated_rows: { Row } = {}
        for i = 1, 50 do
            updated_rows[i] = rows[i]
        end
        updated_rows[1] = { id = "k1", title = "T1-updated" }
        list.set_items(updated_rows)
        local updated_slot = list.mounted_by_key("k1")
        assert(updated_slot ~= nil)
        assert(updated_slot.cell_id == orig_cell_id)
        assert(updated_slot.binding_gen == orig_gen + 1)
        assert(updated_slot.item().title == "T1-updated")
        assert(updated_slot.local_state.draft == "unsaved-for-k1")

        -- Scroll far past k1 so orig_cell_id is recycled for a new row!
        list.update_viewport({ viewport_top = 2000, viewport_height = 300 })
        assert(cleaned == 1, "cleanup must run when cell leaves window")
        assert(list.mounted_by_key("k1") == nil)

        local reused = nil
        for _, slot in list.mounted() do
            if slot.cell_id == orig_cell_id then
                reused = slot
                break
            end
        end
        assert(reused ~= nil, "cell_id should be recycled from free pool")
        assert(reused.key ~= "k1")
        assert(reused.binding_gen > updated_slot.binding_gen, "binding_gen must advance on reuse")
        assert(reused.local_state.draft == nil, "item-local state must be freshly reset on reuse")

        return ui.View { ui.Text { text = "recycle-ok" } }
    "#,
    );

    assert_eq!(screen.texts(), vec!["recycle-ok"]);
}

#[test]
fn virtual_list_anchor_preservation_prefetch_cancel_pinning_and_metrics_invalidation() {
    let screen = Screen::of(
        r#"
        type Row = { id: string, rev: number }
        local list = ui.virtual_list.create({
            key = function(item: Row) return item.id end,
            content_rev = function(item: Row) return item.rev end,
            estimate_height_px = 50,
            max_rows = 12,
            max_bytes = 2048, -- 256 bytes/row -> caps mounted to 8 rows!
            margin_px = 50,
            metrics_gen = 1,
        })

        local rows: { Row } = {}
        for i = 1, 200 do
            rows[i] = { id = `r{i}`, rev = 1 }
        end
        list.set_items(rows)

        -- Pin r2 (focused editor), then scroll down with positive velocity.
        list.set_focused_key("r2")
        local r2_initial = list.mounted_by_key("r2")
        -- Mount initial viewport at r2 first so we can store local state.
        list.update_viewport({ viewport_top = 0, viewport_height = 200, velocity_px_per_s = 0 })
        r2_initial = list.mounted_by_key("r2")
        assert(r2_initial ~= nil and r2_initial.pinned == true)
        r2_initial.local_state.cursor = 4

        -- Scroll to row 51 (y = 2500 + 15px into row 51) moving downward.
        list.update_viewport({
            viewport_top = 2515,
            viewport_height = 200,
            velocity_px_per_s = 2000,
            prep_ms = 100,
        })
        assert(list.anchor().key == "r51")
        assert(list.anchor().offset_px == 15)
        -- Focused r2 stays pinned even though it's ~2,500px offscreen!
        local r2_pinned = list.mounted_by_key("r2")
        assert(r2_pinned ~= nil and r2_pinned.pinned == true)
        assert(r2_pinned.local_state.cursor == 4)
        -- Byte cap (2048 / 256 = 8 rows) enforced cleanly!
        assert(#list.mounted() <= 8)

        -- Reverse scroll direction cancels the stale prefetch window!
        local cancelled_before = list.cancelled_windows()
        local gen_before = list.window_gen()
        list.update_viewport({
            viewport_top = 2515,
            viewport_height = 200,
            velocity_px_per_s = -2000,
            prep_ms = 100,
        })
        assert(list.cancelled_windows() == cancelled_before + 1)
        assert(list.window_gen() == gen_before + 1)

        -- Update height of an offscreen row ABOVE anchor r51: anchor stays put and viewport_top shifts!
        assert(list.set_measured_height("r10", 120) == true)
        assert(list.row_height("r10") == 120)
        assert(list.anchor().key == "r51")
        assert(list.anchor().offset_px == 15)
        assert(list.viewport_top() == 2515 + 70)
        assert(list.row_offset("r51") == 2500 + 70)

        -- Insert 3 rows ABOVE anchor r51: anchor key & offset_px stay preserved!
        local with_prepended: { Row } = {
            { id = "new-1", rev = 1 },
            { id = "new-2", rev = 1 },
            { id = "new-3", rev = 1 },
        }
        for _, r in rows do
            table.insert(with_prepended, r)
        end
        list.set_items(with_prepended)
        assert(list.anchor().key == "r51")
        assert(list.anchor().offset_px == 15)
        -- r10 still cached at 120 (+70), plus 3 new rows at 50 (+150).
        assert(list.row_offset("r51") == 2500 + 70 + 150)
        assert(list.viewport_top() == 2500 + 70 + 150 + 15)

        -- Metric generation change (e.g. font scale change) invalidates old-gen heights,
        -- refreshes estimates & prefix sums, and preserves anchor (r51, 15)!
        list.invalidate_metrics(2, 80)
        assert(list.metrics_gen() == 2)
        assert(list.row_height("r10") == 80, "old metrics_gen cache entry must not apply")
        assert(list.anchor().key == "r51")
        assert(list.anchor().offset_px == 15)
        -- r51 is at index 54 (3 prepended + 51), so 53 rows above it at 80px = 4240px!
        assert(list.row_offset("r51") == 53 * 80)
        assert(list.viewport_top() == 53 * 80 + 15)

        return ui.View { ui.Text { text = "vlist-anchor-ok" } }
    "#,
    );

    assert_eq!(screen.texts(), vec!["vlist-anchor-ok"]);
}

// ============================================================================
// 4. Debug-Only Inspector Hook (Debug Mode vs Release Mode)
// ============================================================================

#[test]
fn debug_inspector_records_signal_edges_style_layers_roles_and_theme_scopes() {
    let mut vm = create_luau_vm(true);
    let mut host = RecordingHost::default();
    let program = program_of(
        r##"
        local count, setCount = ui.signal(1)
        local doubled = ui.computed(function()
            return count() * 2
        end)
        local use_override, setOverride = ui.signal(true)

        local brand = {
            fill = { kind = "color" :: "color", light = "#112233", dark = "#334455" },
            ink = { kind = "color" :: "color", light = "#ffffff", dark = "#eeeeee" },
        }
        local base: ui.ViewStyle = { padding = ui.sm, background = ui.surface.fill }
        local own: ui.ViewStyle = { padding_top = ui.lg, background = ui.accent.fill }
        local merged = ui.merge(base, own)

        return ui.Theme {
            override = function()
                if use_override() then
                    return { accent = brand }
                end
                return {}
            end,
            render = function()
                return ui.View {
                    style = merged,
                    ui.Text {
                        text = function()
                            return `Val {doubled()}`
                        end,
                        color = ui.accent.ink,
                    },
                    ui.Button {
                        label = "Toggle",
                        on_press = function()
                            setCount(count() + 1)
                            setOverride(not use_override())
                        end,
                    },
                }
            end,
        }
    "##,
    );

    vm.mount(&program, &mut host).expect("mount debug");
    let snap = vm
        .debug_inspect()
        .expect("inspect succeeds")
        .expect("debug mode returns snapshot");

    let Value::Record(root) = snap else {
        panic!("expected record snapshot, got {snap:?}");
    };
    let Value::List(nodes) = root.get("nodes").expect("nodes field") else {
        panic!("expected nodes list");
    };
    assert_eq!(nodes.len(), 3, "Text, Button, View");

    fn find_component<'a>(
        list: &'a [Value],
        name: &str,
    ) -> &'a std::collections::BTreeMap<String, Value> {
        list.iter()
            .find_map(|item| match item {
                Value::Record(map) if map.get("component") == Some(&Value::Str(name.into())) => {
                    Some(map)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing component {name} in {list:?}"))
    }

    // View with merged style (padding_bottom from layer 1, padding_top & background from layer 2)
    let view = find_component(nodes, "@perigee/view");
    let Value::Record(view_styles) = view.get("styles").expect("view styles") else {
        panic!("expected styles map");
    };
    let Value::Record(pad_top) = view_styles.get("padding_top").expect("padding_top") else {
        panic!("expected padding_top");
    };
    assert_eq!(pad_top.get("layer"), Some(&Value::Number(2.0)));
    assert_eq!(
        pad_top.get("layer_name"),
        Some(&Value::Str("layer:2".into()))
    );

    let Value::Record(pad_bottom) = view_styles.get("padding_bottom").expect("padding_bottom")
    else {
        panic!("expected padding_bottom");
    };
    assert_eq!(pad_bottom.get("layer"), Some(&Value::Number(1.0)));
    assert_eq!(
        pad_bottom.get("source_field"),
        Some(&Value::Str("padding".into()))
    );

    let Value::Record(bg) = view_styles.get("background").expect("background") else {
        panic!("expected background");
    };
    assert_eq!(bg.get("layer"), Some(&Value::Number(2.0)));
    assert_eq!(bg.get("theme_role"), Some(&Value::Str("accent".into())));
    assert_eq!(bg.get("theme_part"), Some(&Value::Str("fill".into())));
    assert_eq!(
        bg.get("scope_source"),
        Some(&Value::Str("override:1".into()))
    );

    let Value::Record(view_scope) = view.get("theme_scope").expect("theme_scope") else {
        panic!("expected theme_scope");
    };
    assert_eq!(view_scope.get("depth"), Some(&Value::Number(1.0)));
    assert_eq!(
        view_scope.get("overridden_roles"),
        Some(&Value::List(vec![Value::Str("accent".into())]))
    );

    // Text with reactive binding tracing through `doubled` computed back to `count` signal!
    let text_node = find_component(nodes, "@perigee/text");
    let Value::Record(bindings) = text_node.get("bindings").expect("bindings") else {
        panic!("expected bindings");
    };
    let Value::Record(text_binding) = bindings.get("text").expect("text binding") else {
        panic!("expected text binding");
    };
    let Value::List(deps) = text_binding.get("signals").expect("signals") else {
        panic!("expected signals list");
    };
    assert_eq!(
        deps.len(),
        2,
        "must trace both the computed and its underlying signal: {deps:?}"
    );
    // Also inherits the ancestor Theme scope on child Text!
    let Value::Record(text_styles) = text_node.get("styles").expect("text styles") else {
        panic!("expected text styles");
    };
    let Value::Record(text_color) = text_styles.get("color").expect("color style") else {
        panic!("expected color");
    };
    assert_eq!(
        text_color.get("theme_role"),
        Some(&Value::Str("accent".into()))
    );
    assert_eq!(
        text_color.get("theme_part"),
        Some(&Value::Str("ink".into()))
    );
    assert_eq!(
        text_color.get("scope_source"),
        Some(&Value::Str("override:1".into()))
    );

    // Press Toggle button: theme override clears to `{}` -> scope_source updates to `"host"`!
    let button_node = find_component(nodes, "@perigee/button");
    let Some(Value::Number(button_id)) = button_node.get("id") else {
        panic!("expected button id");
    };
    vm.dispatch(
        &ScriptInput::Event {
            node: NodeId(*button_id as u64),
            event: EventId(1),
            payload: Value::Null,
        },
        &mut host,
    )
    .expect("toggle press");

    let snap_after = vm
        .debug_inspect()
        .expect("inspect after")
        .expect("snapshot after");
    let Value::Record(root_after) = snap_after else {
        panic!("expected record");
    };
    let Value::List(nodes_after) = root_after.get("nodes").expect("nodes") else {
        panic!("expected nodes");
    };
    let text_after = find_component(nodes_after, "@perigee/text");
    let Value::Record(text_styles_after) = text_after.get("styles").expect("styles") else {
        panic!("expected styles");
    };
    let Value::Record(color_after) = text_styles_after.get("color").expect("color") else {
        panic!("expected color");
    };
    assert_eq!(
        color_after.get("scope_source"),
        Some(&Value::Str("host".into()))
    );
}

#[test]
fn debug_inspector_is_disabled_in_release_mode_with_zero_tracking() {
    let mut vm = create_luau_vm(false);
    let mut host = RecordingHost::default();
    let program = program_of(
        r#"
        local count, setCount = ui.signal(0)
        local base: ui.ViewStyle = { padding = ui.sm }
        local own: ui.ViewStyle = { background = ui.accent.fill }
        assert(ui.debug_inspect() == nil, "ui.debug_inspect() must return nil in release mode")
        return ui.View {
            style = ui.merge(base, own),
            ui.Text {
                text = function() return tostring(count()) end,
                color = ui.accent.ink,
            },
            ui.Button {
                label = "Inc",
                on_press = function()
                    setCount(count() + 1)
                    assert(ui.debug_inspect() == nil)
                end,
            },
        }
    "#,
    );

    vm.mount(&program, &mut host).expect("mount release");
    assert_eq!(
        vm.debug_inspect().expect("release inspect"),
        None,
        "LuauVm::debug_inspect must return None in release mode"
    );

    vm.dispatch(
        &ScriptInput::Event {
            node: NodeId(2),
            event: EventId(1),
            payload: Value::Null,
        },
        &mut host,
    )
    .expect("press release");
    assert_eq!(vm.debug_inspect().expect("release inspect"), None);
}

#[test]
fn debug_inspector_luau_api_and_cleanup_on_unmount() {
    let mut screen = Screen::of(
        r#"
        local shown, setShown = ui.signal(true)
        local label, setLabel = ui.signal("hi")
        return ui.View {
            ui.Show {
                when = shown,
                render = function()
                    return ui.Text {
                        text = function() return label() end,
                    }
                end,
            },
            ui.Button {
                label = "Hide",
                on_press = function()
                    setShown(false)
                end,
            },
            ui.Button {
                label = "Check",
                on_press = function()
                    local snap = ui.debug_inspect()
                    assert(snap ~= nil)
                    -- Only View + 2 Buttons remain; disposed Text was cleaned up!
                    assert(snap.node_count == 3, `expected 3 nodes, got {snap.node_count}`)
                    setLabel("checked")
                end,
            },
        }
    "#,
    );

    screen.press("Hide");
    screen.press("Check");
    assert!(screen.warnings().is_empty());
}

#[test]
fn register_icons_resolves_pack_svg_paths_for_icon_tabs_and_segmented() {
    use perigee_builtins::components::{icon, segmented, tabs};
    use perigee_types::PropValue;

    let table = ComponentTable::new(perigee_builtins::components::components()).expect("table");
    let icon_id = table.find(icon::NAME).expect("icon").0;
    let tabs_id = table.find(tabs::NAME).expect("tabs").0;
    let segmented_id = table.find(segmented::NAME).expect("segmented").0;

    let mut screen = Screen::of(
        r#"
        ui.register_icons({
            ["custom-star"] = "M12 2 L15 9 L22 9 L16 14 L18 21 L12 17 L6 21 L8 14 L2 9 L9 9 Z",
            ["custom-dot"] = {
                d = "M12 8 A4 4 0 1 0 12 16 A4 4 0 1 0 12 8 Z",
                filled = "M12 6 A6 6 0 1 0 12 18 A6 6 0 1 0 12 6 Z",
            },
        })
        local icon_name, set_icon_name = ui.signal("custom-star")
        local seg_icons, set_seg_icons = ui.signal("custom-star|home")

        return ui.View {
            ui.Icon { name = icon_name },
            ui.Tabs {
                labels = "One|Two",
                icons = "custom-star|custom-dot",
                selected = "One",
                ui.View {},
                ui.View {},
            },
            ui.Segmented {
                options = "A|B",
                icons = seg_icons,
                selected = "A",
            },
            ui.Button {
                label = "Swap",
                on_press = function()
                    set_icon_name("custom-dot")
                    set_seg_icons("home|custom-dot")
                end,
            },
        }
    "#,
    );

    let find_str = |screen: &Screen, kind, prop| -> Option<String> {
        screen.records().into_iter().find_map(|rec| {
            if rec.kind != kind {
                return None;
            }
            match rec.props.get(&prop) {
                Some(PropValue::Str(s)) => Some(s.clone()),
                _ => None,
            }
        })
    };

    assert_eq!(
        find_str(&screen, icon_id, icon::PATH).as_deref(),
        Some("M12 2 L15 9 L22 9 L16 14 L18 21 L12 17 L6 21 L8 14 L2 9 L9 9 Z")
    );
    assert_eq!(
        find_str(&screen, tabs_id, tabs::ICON_PATHS).as_deref(),
        Some(
            "M12 2 L15 9 L22 9 L16 14 L18 21 L12 17 L6 21 L8 14 L2 9 L9 9 Z|M12 8 A4 4 0 1 0 12 16 A4 4 0 1 0 12 8 Z::M12 6 A6 6 0 1 0 12 18 A6 6 0 1 0 12 6 Z"
        )
    );
    assert_eq!(
        find_str(&screen, segmented_id, segmented::ICON_PATHS).as_deref(),
        Some("M12 2 L15 9 L22 9 L16 14 L18 21 L12 17 L6 21 L8 14 L2 9 L9 9 Z|")
    );

    screen.press("Swap");

    assert_eq!(
        find_str(&screen, icon_id, icon::PATH).as_deref(),
        Some("M12 8 A4 4 0 1 0 12 16 A4 4 0 1 0 12 8 Z::M12 6 A6 6 0 1 0 12 18 A6 6 0 1 0 12 6 Z")
    );
    assert_eq!(
        find_str(&screen, segmented_id, segmented::ICON_PATHS).as_deref(),
        Some("|M12 8 A4 4 0 1 0 12 16 A4 4 0 1 0 12 8 Z::M12 6 A6 6 0 1 0 12 18 A6 6 0 1 0 12 6 Z")
    );
    assert!(screen.warnings().is_empty());
}

#[test]
fn a11y_role_accepts_radio_in_strict_luau_and_runtime() {
    use perigee_types::{PropValue, shared};

    let screen = Screen::of(
        r##"
        return ui.Theme {
            override = {
                accent_container = {
                    fill = { kind = "color", light = "#3B3B42", dark = "#D5D3DC" },
                    ink = { kind = "color", light = "#FFFFFF", dark = "#000000" },
                },
                surface_variant = {
                    fill = { kind = "color", light = "#E7E0EC", dark = "#49454F" },
                    ink = { kind = "color", light = "#49454F", dark = "#CAC4D0" },
                },
                outline_variant = {
                    fill = { kind = "color", light = "#CAC4D0", dark = "#49454F" },
                    ink = { kind = "color", light = "#1D1B20", dark = "#E6E0E9" },
                },
            },
            render = function()
                return ui.View {
                    a11y = { role = "radio", checked = "on", label = "Option A" },
                    style = {
                        background = ui.accent_container.fill,
                        border_color = ui.outline_variant.fill,
                    },
                    ui.Text { text = "Option A", color = ui.surface_variant.ink },
                }
            end,
        }
    "##,
    );
    let root = &screen.records()[0];
    assert_eq!(
        root.props.get(&shared::id::A11Y_ROLE),
        Some(&PropValue::Choice(8))
    );
    assert_eq!(
        root.props.get(&shared::id::A11Y_CHECKED),
        Some(&PropValue::Choice(2))
    );
}

#[test]
fn scroller_and_tabs_use_the_controller_and_named_pager() {
    use perigee_builtins::components::{list, scroll, tabs};
    use perigee_types::PropValue;

    let table = ComponentTable::new(perigee_builtins::components::components()).expect("table");
    let scroll_id = table.find(scroll::NAME).expect("scroll").0;
    let list_id = table.find(list::NAME).expect("list").0;
    let tabs_id = table.find(tabs::NAME).expect("tabs").0;

    let mut screen = Screen::of(
        r#"
        local scroller = ui.scroller()
        local list_scroller = ui.scroller()
        assert(not pcall(ui.Scroll, { scroll_command = "y:0:1" }))
        assert(not pcall(ui.List, { controller = list_scroller, scroll_seq = 1 }))
        list_scroller.to({ index = 1 })
        local long_pressed, set_long_pressed = ui.signal("")

        return ui.Tabs {
            labels = "Home|Feed",
            selected = "Home",
            follow = "shell",
            bar_scroll = "exit_always",
            on_select = function(ev)
                if ev.tab == "Home" then
                    scroller.to_top(true)
                end
            end,
            on_long_press = function(ev)
                set_long_pressed(ev.tab)
            end,
            ui.Scroll {
                controller = scroller,
                ui.View { style = { height = 3000 } },
                ui.Button {
                    label = "Top",
                    on_press = function()
                        scroller.to({ y = 0, animated = true })
                        list_scroller.to({ index = 4, animated = false })
                    end,
                },
            },
            ui.List {
                controller = list_scroller,
                estimated_row_height = 64,
            },
        }
    "#,
    );

    let find_prop = |screen: &Screen, kind, prop| -> Option<PropValue> {
        screen
            .records()
            .into_iter()
            .find(|rec| rec.kind == kind)
            .and_then(|rec| rec.props.get(&prop).cloned())
    };

    assert_eq!(
        find_prop(&screen, tabs_id, tabs::BAR_SCROLL),
        Some(PropValue::Choice(1))
    );
    assert_eq!(
        find_prop(&screen, tabs_id, tabs::FOLLOW),
        Some(PropValue::Str("shell".into()))
    );

    assert_eq!(
        find_prop(&screen, list_id, list::SCROLL_COMMAND),
        Some(PropValue::Str("index:1:1".into()))
    );
    screen.press("Top");

    assert_eq!(
        find_prop(&screen, scroll_id, scroll::SCROLL_COMMAND),
        Some(PropValue::Str("y:0:1".into()))
    );
    assert_eq!(
        find_prop(&screen, scroll_id, scroll::SCROLL_SEQ),
        Some(PropValue::Int(1))
    );
    assert_eq!(
        find_prop(&screen, list_id, list::SCROLL_COMMAND),
        Some(PropValue::Str("index:4:0".into()))
    );
    assert_eq!(
        find_prop(&screen, list_id, list::SCROLL_SEQ),
        Some(PropValue::Int(2))
    );
    let warnings = screen.warnings();
    assert!(warnings.is_empty(), "{warnings:?}");
}

#[test]
fn pdf_and_web_views_serialize_cookies_and_drive_web_controller() {
    use perigee_builtins::components::{pdf, web};
    use perigee_types::PropValue;

    let table = ComponentTable::new(perigee_builtins::components::components()).expect("table");
    let pdf_id = table.find(pdf::NAME).expect("pdf").0;
    let web_id = table.find(web::NAME).expect("web").0;

    let mut screen = Screen::of(
        r#"
        local ctrl = ui.web_controller()
        return ui.View {
            ui.Pdf {
                source = "f_0001a2",
                page = 2,
                zoom = 1.5,
                label = "Syllabus PDF",
            },
            ui.Web {
                url = "https://example.org/portal",
                cookies = {
                    { name = "sid", value = "abc123", domain = "example.org", path = "/", secure = true, http_only = true },
                },
                desktop_mode = true,
                controller = ctrl,
            },
            ui.Button {
                label = "Reload",
                on_press = function()
                    ctrl.reload()
                end,
            },
            ui.Button {
                label = "GoNext",
                on_press = function()
                    ctrl.load("https://example.org/next")
                end,
            },
        }
    "#,
    );

    let pdf_rec = screen
        .records()
        .into_iter()
        .find(|r| r.kind == pdf_id)
        .expect("pdf node");
    assert_eq!(
        pdf_rec.props.get(&pdf::SOURCE),
        Some(&PropValue::Str("f_0001a2".into()))
    );
    assert_eq!(pdf_rec.props.get(&pdf::PAGE), Some(&PropValue::Int(2)));
    assert_eq!(pdf_rec.props.get(&pdf::ZOOM), Some(&PropValue::Number(1.5)));

    let web_rec = |s: &Screen| {
        s.records()
            .into_iter()
            .find(|r| r.kind == web_id)
            .expect("web node")
    };
    assert_eq!(
        web_rec(&screen).props.get(&web::COOKIES),
        Some(&PropValue::Str(
            "sid=abc123; Domain=example.org; Path=/; Secure; HttpOnly".into()
        ))
    );
    assert_eq!(
        web_rec(&screen).props.get(&web::DESKTOP_MODE),
        Some(&PropValue::Bool(true))
    );
    assert_eq!(
        web_rec(&screen).props.get(&web::COMMAND_SEQ),
        Some(&PropValue::Int(0))
    );

    screen.press("Reload");
    assert_eq!(
        web_rec(&screen).props.get(&web::COMMAND),
        Some(&PropValue::Str("reload".into()))
    );
    assert_eq!(
        web_rec(&screen).props.get(&web::COMMAND_SEQ),
        Some(&PropValue::Int(1))
    );

    screen.press("GoNext");
    assert_eq!(
        web_rec(&screen).props.get(&web::COMMAND),
        Some(&PropValue::Str("load:https://example.org/next".into()))
    );
    assert_eq!(
        web_rec(&screen).props.get(&web::COMMAND_SEQ),
        Some(&PropValue::Int(2))
    );
    assert!(screen.warnings().is_empty());
}

#[test]
fn ui_platform_and_has_component_work_in_setup_without_snapshot_warnings() {
    let mut screen = Screen::of(
        r#"
        local os_name = ui.platform.os
        local is_and = ui.platform.is_android
        local is_ios = ui.platform.is_ios
        local pad = ui.platform.select({ android = 16, ios = 20, default = 12 })
        local flag = ui.platform.select({ android = false, ios = true, default = true })
        local has_btn = ui.has_component("@perigee/button")
        local has_fake = ui.has_component("@acme/missing-widget")
        local ok_mutate = pcall(function()
            (ui.platform :: any).os = "ios"
        end)
        assert(not ok_mutate, "ui.platform must be read-only")

        return ui.View {
            ui.Text {
                text = `{os_name}|{is_and}|{is_ios}|{pad}|{flag}|{has_btn}|{has_fake}`,
            },
        }
    "#,
    );

    assert_eq!(
        screen.texts(),
        vec!["android|true|false|16|false|true|false"]
    );
    assert!(
        screen.warnings().is_empty(),
        "reading ui.platform in setup must not emit snapshot warnings: {:?}",
        screen.warnings()
    );
}

#[test]
fn canvas_overlay_pressable_and_view_transforms_serialize_cleanly() {
    use perigee_builtins::components::{canvas, overlay, view};
    use perigee_types::{PropValue, shared};

    let table = ComponentTable::new(perigee_builtins::components::components()).expect("table");
    let canvas_id = table.find(canvas::NAME).expect("canvas").0;
    let overlay_id = table.find(overlay::NAME).expect("overlay").0;
    let view_id = table.find(view::NAME).expect("view").0;

    let mut screen = Screen::of(
        r##"
        return ui.View {
            style = {
                translate_x = 12,
                translate_y = -4,
                scale_x = 1.05,
                scale_y = 0.95,
                rotation = 15,
                transition = "fast_spatial",
                ripple = true,
                backdrop_blur = 8,
            },
            ui.Pressable {
                style = { radius = 16 },
                states = {
                    pressed = { scale = 0.96, radius = 8, opacity = 0.85 },
                },
                on_press = function() end,
                ui.Text { text = "Tap" },
            },
            ui.Canvas {
                path = "M0 0 L24 24",
                view_box_w = 24,
                view_box_h = 24,
                stroke = ui.accent.fill,
                stroke_width = 2.5,
                progress = 0.75,
                label = "Diagonal",
            },
            ui.Overlay {
                open = true,
                dismissible = true,
                scrim = ui.surface.fill,
                anchor_x = 100,
                anchor_y = 200,
                placement = "anchor",
                ui.Text { text = "Popover" },
            },
        }
    "##,
    );

    let recs = screen.records();
    let root = &recs[0];
    assert_eq!(root.kind, view_id);
    assert_eq!(
        root.props.get(&shared::id::TRANSLATE_X),
        Some(&PropValue::Number(12.0))
    );
    assert_eq!(
        root.props.get(&shared::id::TRANSLATE_Y),
        Some(&PropValue::Number(-4.0))
    );
    assert_eq!(
        root.props.get(&shared::id::ROTATION),
        Some(&PropValue::Number(15.0))
    );
    assert_eq!(
        root.props.get(&shared::id::RIPPLE),
        Some(&PropValue::Bool(true))
    );
    assert_eq!(
        root.props.get(&shared::id::BACKDROP_BLUR),
        Some(&PropValue::Number(8.0))
    );
    assert_eq!(
        root.props.get(&shared::id::TRANSITION),
        Some(&PropValue::Choice(1))
    );

    let pressable = recs
        .iter()
        .find(|r| r.props.contains_key(&shared::id::PRESSED_SCALE))
        .expect("pressable view");
    assert_eq!(
        pressable.props.get(&shared::id::PRESSED_SCALE),
        Some(&PropValue::Number(0.96))
    );
    assert_eq!(
        pressable.props.get(&shared::id::PRESSED_RADIUS),
        Some(&PropValue::Number(8.0))
    );
    assert_eq!(
        pressable.props.get(&shared::id::PRESSED_OPACITY),
        Some(&PropValue::Number(0.85))
    );

    let canvas_rec = recs.iter().find(|r| r.kind == canvas_id).expect("canvas");
    assert_eq!(
        canvas_rec.props.get(&canvas::PATH),
        Some(&PropValue::Str("M0 0 L24 24".into()))
    );
    assert_eq!(
        canvas_rec.props.get(&canvas::PROGRESS),
        Some(&PropValue::Number(0.75))
    );

    let overlay_rec = recs.iter().find(|r| r.kind == overlay_id).expect("overlay");
    assert_eq!(
        overlay_rec.props.get(&overlay::OPEN),
        Some(&PropValue::Bool(true))
    );
    assert_eq!(
        overlay_rec.props.get(&overlay::ANCHOR_X),
        Some(&PropValue::Number(100.0))
    );
    assert_eq!(
        overlay_rec.props.get(&overlay::ANCHOR_Y),
        Some(&PropValue::Number(200.0))
    );
    assert!(screen.warnings().is_empty());
}

#[test]
fn phase3b_m3e_controls_reactive_nil_progress_swap_and_design_theme() {
    use perigee_builtins::components::{badge, button, card, progress, text_input};
    use perigee_types::PropValue;

    let table = ComponentTable::new(perigee_builtins::components::components()).expect("table");
    let button_id = table.find(button::NAME).expect("button").0;
    let progress_id = table.find(progress::NAME).expect("progress").0;
    let text_input_id = table.find(text_input::NAME).expect("text_input").0;
    let card_id = table.find(card::NAME).expect("card").0;
    let badge_id = table.find(badge::NAME).expect("badge").0;

    let mut screen = Screen::of(
        r##"
        local theme = ui.create_design_theme({
            accent_hex = "#1B1C1C",
            motion = ui.motion,
        })
        local prog, set_prog = ui.signal(nil :: number?)
        local loading, set_loading = ui.signal(false)
        local tab, set_tab = ui.signal("first")

        return theme.Provider({
            tokens = { accent_hex = "#6750A4", motion = ui.motion },
            render = function()
                local t = theme.use()
                return ui.View({
                    ui.Button({
                        label = "Toggle",
                        loading = loading,
                        on_press = function()
                            set_loading(not loading())
                            if prog() == nil then
                                set_prog(0.6)
                                set_tab("second")
                            else
                                set_prog(nil)
                                set_tab("first")
                            end
                        end,
                    }),
                    ui.Progress({ value = prog, variant = "linear", animate = true }),
                    ui.TextInput({
                        value = "",
                        variant = "borderless",
                        content_type = "username",
                        capitalization = "none",
                        autocorrect = false,
                        ime_action = "next",
                    }),
                    ui.Card({
                        variant = "outlined",
                        ui.Badge({ count = 120, max_count = 99 }),
                        ui.Divider({ orientation = "horizontal", thickness = 1 }),
                        ui.ListItem({ headline = "Course", supporting = "CS101" }),
                        ui.BottomAppBar({ action_icons = "home|search", fab_icon = "plus" }),
                        ui.Carousel({ item_width = 200, item_spacing = 8, ui.View({}) }),
                    }),
                    ui.Tooltip({ open = false, text = "Tip" }),
                    ui.NavigationDrawer({ open = false, items = "Home|Settings", selected = "Home" }),
                    ui.Swap({
                        key = tab,
                        spec = t().motion.fast_effects,
                        render = function(k)
                            return ui.Text({ text = `tab:{k}:{t().accent_hex}` })
                        end,
                    }),
                })
            end,
        })
    "##,
    );

    let find_rec = |s: &Screen, kind| s.records().into_iter().find(|r| r.kind == kind).unwrap();
    // Initially Progress.value is nil (indeterminate -> prop omitted) and Button.loading is false.
    assert!(
        !find_rec(&screen, progress_id)
            .props
            .contains_key(&progress::VALUE)
    );
    assert_eq!(
        find_rec(&screen, button_id).props.get(&button::LOADING),
        Some(&PropValue::Bool(false))
    );
    assert_eq!(
        find_rec(&screen, text_input_id)
            .props
            .get(&text_input::VARIANT),
        Some(&PropValue::Choice(2))
    );
    assert_eq!(
        find_rec(&screen, card_id).props.get(&card::VARIANT),
        Some(&PropValue::Choice(2))
    );
    assert_eq!(
        find_rec(&screen, badge_id).props.get(&badge::COUNT),
        Some(&PropValue::Int(120))
    );
    assert!(screen.texts().contains(&"tab:first:#6750A4".to_owned()));

    // Pressing Toggle switches Progress to determinate 0.6, Button.loading to true, and Swap to "second".
    screen.press("Toggle");
    assert_eq!(
        find_rec(&screen, progress_id).props.get(&progress::VALUE),
        Some(&PropValue::Number(0.6))
    );
    assert_eq!(
        find_rec(&screen, button_id).props.get(&button::LOADING),
        Some(&PropValue::Bool(true))
    );
    assert!(screen.texts().contains(&"tab:second:#6750A4".to_owned()));

    // Pressing Toggle again resets Progress.value back to nil (indeterminate)!
    screen.press("Toggle");
    assert!(
        !find_rec(&screen, progress_id)
            .props
            .contains_key(&progress::VALUE)
    );
    assert!(screen.warnings().is_empty());
}

#[test]
fn shaped_circular_progress_and_two_tone_icon_props_serialize() {
    use perigee_builtins::components::{icon, progress, text_input};
    use perigee_types::PropValue;

    let components = ComponentTable::new(perigee_builtins::components::components()).unwrap();
    let progress_id = components.find("@perigee/progress").unwrap().0;
    let icon_id = components.find("@perigee/icon").unwrap().0;
    let text_input_id = components.find("@perigee/text-input").unwrap().0;

    let mut screen = Screen::of(
        r##"
        return ui.View({
            ui.Progress({ variant = "circular", shape = "cookie9", value = 0.6 }),
            ui.Icon({ name = "house", fill_opacity = 0.34 }),
            ui.TextInput({
                value = "",
                content_type = "one_time_code",
                keyboard_type = "ascii",
                capitalization = "none",
                autocorrect = false,
            }),
        })
    "##,
    );
    let recs = screen.records();
    let prog = recs.iter().find(|r| r.kind == progress_id).unwrap();
    let ic = recs.iter().find(|r| r.kind == icon_id).unwrap();
    let ti = recs.iter().find(|r| r.kind == text_input_id).unwrap();
    assert_eq!(
        prog.props.get(&progress::VALUE),
        Some(&PropValue::Number(0.6))
    );
    assert_eq!(
        prog.props.get(&progress::SHAPE),
        Some(&PropValue::Choice(3))
    );
    assert_eq!(
        ic.props.get(&icon::FILL_OPACITY),
        Some(&PropValue::Number(0.34))
    );
    assert_eq!(
        ti.props.get(&text_input::KEYBOARD_TYPE),
        Some(&PropValue::Choice(2))
    );
    assert!(screen.warnings().is_empty());
}

#[test]
fn stack_transition_props_and_spec_serialization() {
    use perigee_builtins::components::stack;
    use perigee_types::PropValue;

    let components = ComponentTable::new(perigee_builtins::components::components()).unwrap();
    let stack_id = components.find("@perigee/stack").unwrap().0;

    let mut screen = Screen::of(
        r#"
        return ui.View({
            ui.Stack({
                active_id = "home",
                transition = "slide",
                push_spec = "fast_spatial",
                pop_spec = { damping = 0.9, stiffness = 500 },
                ui.Screen({ route_id = "home", ui.Text({ text = "Home" }) }),
            }),
            ui.Stack({
                active_id = "second",
                transition = "none",
                push_spec = { damping = 1.0 },
                pop_spec = "none",
                ui.Screen({ route_id = "second", ui.Text({ text = "Second" }) }),
            }),
        })
    "#,
    );
    let stacks: Vec<_> = screen
        .records()
        .into_iter()
        .filter(|r| r.kind == stack_id)
        .collect();
    assert_eq!(stacks.len(), 2);
    assert_eq!(
        stacks[0].props.get(&stack::TRANSITION),
        Some(&PropValue::Choice(0))
    );
    assert_eq!(
        stacks[0].props.get(&stack::PUSH_SPEC),
        Some(&PropValue::Str("fast_spatial".into()))
    );
    assert_eq!(
        stacks[0].props.get(&stack::POP_SPEC),
        Some(&PropValue::Str("spring:0.9,500".into()))
    );
    assert_eq!(
        stacks[1].props.get(&stack::TRANSITION),
        Some(&PropValue::Choice(2))
    );
    assert_eq!(
        stacks[1].props.get(&stack::PUSH_SPEC),
        Some(&PropValue::Str("spring:1,".into()))
    );
    assert_eq!(
        stacks[1].props.get(&stack::POP_SPEC),
        Some(&PropValue::Str("none".into()))
    );
    assert!(screen.warnings().is_empty());

    let bad = Screen::try_of(
        r#"
        return ui.Stack({
            push_spec = "bogus_token",
            ui.Screen({ route_id = "home", ui.Text({ text = "Home" }) }),
        })
    "#,
    );
    assert!(bad.is_err(), "unknown motion token must be rejected");
}

#[test]
fn web_asset_cache_rules_and_load_timeout_serialize() {
    use perigee_builtins::components::web;
    use perigee_types::PropValue;

    let components = ComponentTable::new(perigee_builtins::components::components()).unwrap();
    let web_id = components.find("@perigee/web").unwrap().0;
    let prop = |screen: &Screen, id| {
        let records = screen.records();
        let node = records.into_iter().find(|r| r.kind == web_id);
        node.expect("web node").props.get(&id).cloned()
    };
    let str_prop = |text: &str| Some(PropValue::Str(text.into()));

    let mut screen = Screen::of(
        r#"
        local recheck, set_recheck = ui.signal(5000)
        local timeout, set_timeout = ui.signal(0)
        return ui.View({
            ui.Web({
                url = "https://example.com",
                asset_cache = function()
                    return {
                        { prefix = "/assets/" },
                        { prefix = "/a\"b", recheck_ms = recheck(), check_scripts_first = true },
                    }
                end,
                load_timeout_ms = timeout,
            }),
            ui.Button({
                label = "Change",
                on_press = function()
                    set_recheck(0)
                    set_timeout(9000)
                end,
            }),
        })
    "#,
    );
    let rules = |recheck: u32| {
        str_prop(&format!(
            r#"[{{"prefix":"/assets/","recheck_ms":60000,"check_scripts_first":false}},{{"prefix":"/a\"b","recheck_ms":{recheck},"check_scripts_first":true}}]"#
        ))
    };
    assert_eq!(prop(&screen, web::ASSET_CACHE), rules(5000));
    assert_eq!(prop(&screen, web::LOAD_TIMEOUT_MS), Some(PropValue::Int(0)));
    screen.press("Change");
    assert_eq!(prop(&screen, web::ASSET_CACHE), rules(0));
    assert_eq!(
        prop(&screen, web::LOAD_TIMEOUT_MS),
        Some(PropValue::Int(9000))
    );
    assert!(screen.warnings().is_empty());

    // A static list, an empty list and a ready JSON string need no grant and no getter.
    let of = |value: &str| {
        Screen::try_of(&format!(
            r#"return ui.Web({{ url = "https://example.com", asset_cache = {value} }})"#
        ))
    };
    assert_eq!(
        prop(
            &of(r#"{ { prefix = "/s/", recheck_ms = 1 } }"#).unwrap(),
            web::ASSET_CACHE
        ),
        str_prop(r#"[{"prefix":"/s/","recheck_ms":1,"check_scripts_first":false}]"#)
    );
    let empty = prop(&of("{}").unwrap(), web::ASSET_CACHE);
    assert!(empty.is_none() || empty == str_prop(""), "{empty:?}");
    assert_eq!(
        prop(&of(r#"'[{"prefix":"/s/"}]'"#).unwrap(), web::ASSET_CACHE),
        str_prop(r#"[{"prefix":"/s/"}]"#)
    );

    for bad in [
        "1",
        "{ 1 }",
        "{ {} }",
        r#"{ { prefix = "" } }"#,
        r#"{ { prefix = "assets/" } }"#,
        r#"{ { prefix = "/a", recheck_ms = -1 } }"#,
        r#"{ { prefix = "/a", recheck_ms = 0 / 0 } }"#,
        r#"{ { prefix = "/a", recheck_ms = math.huge } }"#,
        r#"{ { prefix = "/a", recheck_ms = "5" } }"#,
        r#"{ { prefix = "/a", check_scripts_first = 1 } }"#,
        r#"function() return { { prefix = "a" } } end"#,
    ] {
        assert!(of(bad).is_err(), "{bad} must be rejected");
    }
}

#[test]
fn web_scripting_grant_gating_origins_eval_and_refresh() {
    use perigee_builtins::components::web;
    use perigee_types::PropValue;

    let components = ComponentTable::new(perigee_builtins::components::components()).unwrap();
    let web_id = components.find("@perigee/web").unwrap().0;

    // 1. Without `web.script` grant, scripts / script_origins / on_message / eval are denied.
    let denied_scripts = Screen::try_of(
        r#"
        return ui.Web({
            url = "https://example.com",
            script_origins = { "https://example.com" },
            scripts = { { source = "window.perigee.postMessage('ping', 1)", at = "end" } },
        })
    "#,
    );
    assert!(denied_scripts.is_err());

    let denied_eval = Screen::try_of(
        r#"
        local ctrl = ui.web_controller()
        ctrl.eval("document.title")
        return ui.Web({ url = "https://example.com", controller = ctrl })
    "#,
    );
    assert!(denied_eval.is_err());

    // 2. Wildcards and missing script_origins when scripts is non-empty are rejected even with the grant.
    let wildcard = Screen::try_of_with_grants(
        r#"
        return ui.Web({
            url = "https://example.com",
            script_origins = { "https://*.example.com" },
        })
    "#,
        &["web.script"],
    );
    assert!(wildcard.is_err(), "wildcard script_origins must fail");

    let missing_origins = Screen::try_of_with_grants(
        r#"
        return ui.Web({
            url = "https://example.com",
            scripts = { { source = "1 + 1", at = "start" } },
        })
    "#,
        &["web.script"],
    );
    assert!(
        missing_origins.is_err(),
        "scripts without script_origins must fail"
    );

    // 3. With `web.script` grant: origins normalize, scripts serialize, refresh props wire up,
    //    and web_controller().eval() resolves and rejects via on_eval_result.
    let mut screen = Screen::of_with_grants(
        r#"
        local ctrl = ui.web_controller()
        local status, set_status = ui.signal("idle")
        local progress, set_progress = ui.signal(0)
        local refreshing, set_refreshing = ui.signal(false)
        return ui.View({
            ui.Web({
                url = "https://example.com/page",
                controller = ctrl,
                script_origins = { "HTTPS://Example.COM:443", "http://localhost:8080" },
                scripts = {
                    { source = "window.__boot = 1", at = "start" },
                    { source = "window.perigee.postMessage('title', document.title)", at = "end" },
                },
                refreshing = refreshing,
                pull_refresh_enabled = false,
                on_message = function(e)
                    set_status(`msg:{e.name}:{e.body}`)
                end,
                on_progress = function(e)
                    set_progress(e.progress)
                end,
                on_refresh = function()
                    set_refreshing(true)
                end,
            }),
            ui.Button({
                label = "RunEval",
                on_press = function()
                    ui.spawn(function()
                        local ok, res = pcall(ui.await, ctrl.eval("document.title"))
                        if ok then
                            set_status(`ok:{res}`)
                        else
                            set_status(`err:{res.code}:{res.message}`)
                        end
                    end)
                end,
            }),
            ui.Text({ text = function() return `{status()}|{progress()}|{tostring(refreshing())}` end }),
        })
    "#,
        &["web.script"],
    );

    let web_rec = screen
        .records()
        .into_iter()
        .find(|r| r.kind == web_id)
        .expect("web node");
    let web_node_id = web_rec.id;
    assert_eq!(
        web_rec.props.get(&web::SCRIPT_ORIGINS),
        Some(&PropValue::Str(
            "https://example.com\nhttp://localhost:8080".into()
        ))
    );
    assert_eq!(
        web_rec.props.get(&web::SCRIPTS),
        Some(&PropValue::Str(
            r#"[{"source":"window.__boot = 1","at":"start"},{"source":"window.perigee.postMessage('title', document.title)","at":"end"}]"#.into()
        ))
    );
    assert_eq!(
        web_rec.props.get(&web::PULL_REFRESH_ENABLED),
        Some(&PropValue::Bool(false))
    );

    // Deliver on_progress and on_refresh.
    screen
        .dispatch(&ScriptInput::Event {
            node: web_node_id,
            event: web::ON_PROGRESS,
            payload: Value::record([("progress", Value::Number(75.0))]),
        })
        .unwrap();
    screen
        .dispatch(&ScriptInput::Event {
            node: web_node_id,
            event: web::ON_REFRESH,
            payload: Value::Null,
        })
        .unwrap();
    assert!(screen.texts().contains(&"idle|75|true".to_owned()));

    // Trigger eval via button, verify eval_id/eval_source props advance, then complete via on_eval_result.
    screen.press("RunEval");
    let after_eval = screen
        .records()
        .into_iter()
        .find(|r| r.id == web_node_id)
        .unwrap();
    assert_eq!(
        after_eval.props.get(&web::EVAL_ID),
        Some(&PropValue::Int(1))
    );
    assert_eq!(
        after_eval.props.get(&web::EVAL_SOURCE),
        Some(&PropValue::Str("document.title".into()))
    );
    screen
        .dispatch(&ScriptInput::Event {
            node: web_node_id,
            event: web::ON_EVAL_RESULT,
            payload: Value::record([
                ("id", Value::Number(1.0)),
                ("ok", Value::Bool(true)),
                ("result", Value::Str("\"Example\"".into())),
            ]),
        })
        .unwrap();
    assert!(
        screen
            .texts()
            .contains(&"ok:\"Example\"|75|true".to_owned())
    );

    // Trigger a second eval and reject with denied origin.
    screen.press("RunEval");
    screen
        .dispatch(&ScriptInput::Event {
            node: web_node_id,
            event: web::ON_EVAL_RESULT,
            payload: Value::record([
                ("id", Value::Number(2.0)),
                ("ok", Value::Bool(false)),
                ("result", Value::Str("denied: origin not allowed".into())),
            ]),
        })
        .unwrap();
    assert!(
        screen
            .texts()
            .contains(&"err:denied:denied: origin not allowed|75|true".to_owned())
    );

    // Deliver on_message.
    screen
        .dispatch(&ScriptInput::Event {
            node: web_node_id,
            event: web::ON_MESSAGE,
            payload: Value::record([
                ("name", Value::Str("title".into())),
                ("body", Value::Str("\"Example\"".into())),
            ]),
        })
        .unwrap();
    assert!(
        screen
            .texts()
            .contains(&"msg:title:\"Example\"|75|true".to_owned())
    );
    assert!(screen.warnings().is_empty());
}

#[test]
fn a_folding_header_needs_both_parts_and_keeps_the_given_style() {
    let screen = Screen::of(
        r#"
        return ui.FoldingHeader({
            returns = "top",
            style = function() return { grow = 2 } end,
            header = ui.Text({ text = "head" }),
            body = ui.Scroll({ ui.Text({ text = "rows" }) }),
        })
        "#,
    );
    assert_eq!(screen.texts(), ["head", "rows"]);
    let fault = Screen::try_of("return ui.FoldingHeader({ header = ui.View({}) } :: any)")
        .err()
        .expect("no body");
    let message = fault.diagnostic.message();
    assert!(message.contains("needs a header and a body"), "{message}");
}
