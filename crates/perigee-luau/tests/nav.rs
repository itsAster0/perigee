//! Dedicated Luau navigation tests: bounded deep-link queue and interrupted transition recovery.

#![forbid(unsafe_code)]

mod common;

use common::Screen;

#[test]
fn nav_deep_link_queue_enforces_default_and_custom_bounds() {
    let screen = Screen::of(
        r#"
        local default_limit = ui.nav.DEFAULT_MAX_DEEP_LINKS
        assert(type(default_limit) == "number" and default_limit >= 1, "DEFAULT_MAX_DEEP_LINKS must be positive")

        -- 1. Default bound prevents unbounded growth before mark_ready().
        local default_stack = ui.nav.create_stack({
            routes = { home = true, item = true },
            initial = "home",
        })
        for i = 1, default_limit + 50 do
            default_stack.enqueue_deep_link("item", { id = i })
        end
        assert(
            default_stack.pending_deep_links() == default_limit,
            `expected bounded queue {default_limit}, got {default_stack.pending_deep_links()}`
        )
        default_stack.mark_ready()
        assert(default_stack.pending_deep_links() == 0)
        assert(default_stack.top().route == "item")
        assert(default_stack.top().params and default_stack.top().params.id == default_limit + 50)

        -- 2. Custom max_deep_links evicts oldest entries, reports them, and drains newest FIFO.
        local dropped: { string } = {}
        local stack = ui.nav.create_stack({
            routes = { home = true, a = true, b = true, c = true, d = true, e = true },
            initial = "home",
            max_deep_links = 3,
            on_deep_link_dropped = function(route: string, params: ui.RouteParams?)
                local tag = if params and params.n then `{route}:{params.n}` else route
                table.insert(dropped, tag)
            end,
        })
        stack.enqueue_deep_link("a", { n = 1 })
        stack.enqueue_deep_link("b", { n = 2 })
        stack.enqueue_deep_link("c", { n = 3 })
        stack.enqueue_deep_link("d", { n = 4 })
        stack.enqueue_deep_link("e", { n = 5 })
        assert(stack.pending_deep_links() == 3)
        assert(#dropped == 2 and dropped[1] == "a:1" and dropped[2] == "b:2")

        stack.mark_ready()
        assert(stack.pending_deep_links() == 0)
        local entries = stack.entries()
        assert(#entries == 4)
        assert(entries[1].route == "home")
        assert(entries[2].route == "c")
        assert(entries[3].route == "d")
        assert(entries[4].route == "e")

        -- 3. Bounded while blocked by a pending transition as well.
        assert(stack.begin_transition(1) == true)
        stack.enqueue_deep_link("a", { n = 10 })
        stack.enqueue_deep_link("b", { n = 11 })
        stack.enqueue_deep_link("c", { n = 12 })
        stack.enqueue_deep_link("d", { n = 13 })
        assert(stack.pending_deep_links() == 3)
        assert(#dropped == 3 and dropped[3] == "a:10")
        assert(stack.cancel_transition(1) == true)
        assert(stack.pending_deep_links() == 0)
        assert(stack.top().route == "d")

        -- 4. Tabs pass max_deep_links through to each tab stack.
        local tab_dropped = 0
        local tabs = ui.nav.create_tabs({
            tabs = {
                {
                    id = "main",
                    routes = { root = true, page = true },
                    initial = "root",
                    max_deep_links = 2,
                    on_deep_link_dropped = function()
                        tab_dropped += 1
                    end,
                },
            },
        })
        local main_stack = tabs.stack("main")
        main_stack.enqueue_deep_link("page", { id = 1 })
        main_stack.enqueue_deep_link("page", { id = 2 })
        main_stack.enqueue_deep_link("page", { id = 3 })
        assert(main_stack.pending_deep_links() == 2)
        assert(tab_dropped == 1)

        -- 5. Invalid max_deep_links values are rejected.
        assert(not pcall(ui.nav.create_stack, { routes = { home = true }, initial = "home", max_deep_links = 0 }))
        assert(not pcall(ui.nav.create_stack, { routes = { home = true }, initial = "home", max_deep_links = -4 }))
        assert(not pcall(ui.nav.create_stack, { routes = { home = true }, initial = "home", max_deep_links = 1.5 }))
        assert(not pcall(ui.nav.create_stack, { routes = { home = true }, initial = "home", max_deep_links = math.huge }))

        return ui.View { ui.Text { text = "deep-links-bounded" } }
    "#,
    );

    assert_eq!(screen.texts(), vec!["deep-links-bounded"]);
}

#[test]
fn nav_interrupted_transition_cancel_clears_pending_and_drains_deep_links() {
    let screen = Screen::of(
        r#"
        local stack = ui.nav.create_stack({
            routes = { home = true, detail = true, deep = true },
            initial = "home",
        })
        stack.push("detail")
        stack.mark_ready()

        -- Reconnection cancels only the token carried by the snapshot
        -- and immediately drains queued deep links.
        assert(stack.begin_transition(7) == true)
        assert(stack.pending_transition() ~= nil)
        stack.enqueue_deep_link("deep", { from = "reconnect" })
        assert(stack.pending_deep_links() == 1)
        assert(stack.top().route == "detail")

        -- A mismatched token still fails and leaves pending untouched.
        assert(stack.cancel_transition(8) == false)
        assert(stack.cancel_transition("other") == false)
        assert(stack.pending_transition() ~= nil)
        assert(stack.pending_deep_links() == 1)

        assert(stack.cancel_transition(0) == false)
        assert(stack.cancel_transition(7) == true)
        assert(stack.pending_transition() == nil)
        assert(stack.pending_deep_links() == 0)
        assert(stack.top().route == "deep")
        assert(stack.cancel_transition(0) == false)

        -- A delayed reconnect must leave a newer gesture alone.
        assert(stack.begin_transition("gesture-2") == true)
        assert(stack.cancel_transition(7) == false)
        assert(stack.cancel_transition("gesture-2") == true)
        assert(stack.pending_transition() == nil)
        assert(stack.cancel_transition("gesture-2") == false)

        -- Sheet cancellation also requires the exact token.
        local sheet = ui.nav.create_sheet({ open = true })
        assert(sheet.begin_dismiss("sheet-1") == true)
        assert(sheet.cancel_dismiss("wrong") == false)
        assert(sheet.cancel_dismiss(0) == false)
        assert(sheet.cancel_dismiss("sheet-1") == true)
        assert(sheet.cancel_dismiss("sheet-1") == false)
        assert(sheet.is_open() == true)

        return ui.View { ui.Text { text = "cancel-recovery-ok" } }
    "#,
    );

    assert_eq!(screen.texts(), vec!["cancel-recovery-ok"]);
}
