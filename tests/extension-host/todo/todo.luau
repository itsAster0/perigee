--!strict
-- Interactive M2 Todo fixture exercising:
--   * Navigation stack (ID-only params, duplicate route instances with isolated drafts,
--     can_dismiss back blocking, predictive back cancel/commit, versioned snapshot/restore fallback)
--   * Tabs and modal sheets inheriting outer `ui.Theme` logical scope
--   * Virtualized 10,000-row list with keyed identity, anchor preservation, focused pinning,
--     metrics invalidation, and `binding_gen` advancement on cell recycling
--   * UTF-16 editor sequencing with Japanese IME composition, multi-code-unit emoji deletion,
--     and stale edit-41 rejection preserving edit-42
--   * Debug inspector (`ui.debug_inspect()`) tracing signal dependencies and style layer/role/scope

local ui = require("@perigee/std")

-- The fixture stores task numbers and formats titles only for mounted rows.
-- Negative numbers are urgent tasks inserted before the original records.
type TodoItem = number

local TOTAL_INITIAL_ITEMS = 10000
local LIST_HEIGHT = 480

local brand_accent: ui.Pair = {
	fill = { kind = "color", light = "#0B57D0", dark = "#A8C7FA" },
	ink = { kind = "color", light = "#FFFFFF", dark = "#062E6F" },
}

local base_card_style: ui.ViewStyle = {
	padding = ui.sm,
	background = ui.surface.fill,
}

local accent_card_style: ui.ViewStyle = {
	background = ui.accent.fill,
}

local function build_initial_todos(): { TodoItem }
	local list: { TodoItem } = table.create(TOTAL_INITIAL_ITEMS, 0)
	for i = 1, TOTAL_INITIAL_ITEMS do
		list[i] = i
	end
	return list
end

local function TodoApp(): ui.Node
	-- 1. Navigation: tabs + stack + modal sheet
	local back_blocked, set_back_blocked = ui.signal(0)
	local disposed_count, set_disposed_count = ui.signal(0)
	local nav_log, set_nav_log = ui.signal("nav:init")

	local drafts: { [number]: string } = {}
	local detail_a_id: number? = nil
	local detail_b_id: number? = nil

	local tabs = ui.nav.create_tabs({
		tabs = {
			{
				id = "todos",
				routes = { list = true, detail = true },
				initial = "list",
				on_back_blocked = function(entry: ui.StackEntry)
					set_back_blocked(back_blocked() + 1)
					set_nav_log(`blocked:{entry.route}:{entry.instance_id}`)
				end,
			},
			{
				id = "archive",
				routes = { archive = true },
				initial = "archive",
			},
		},
		initial = "todos",
	})

	local stack = tabs.stack("todos")
	local sheet = ui.nav.create_sheet({
		detents = { "medium" :: ui.SheetDetent, "large" :: ui.SheetDetent },
		initial_detent = "medium",
		can_dismiss = true,
	})

	-- 2. Virtualized 10,000-row todo list
	local items = build_initial_todos()
	local vlist = ui.virtual_list.create({
		key = function(item: TodoItem): ui.RowKey
			return item
		end,
		-- Every pair spans 96 logical units, alternating short and tall rows.
		estimate_height = function(item: TodoItem, generation: number): number
			local base = if generation == 1 then 48 else 60
			return if item < 0 then base elseif item % 2 == 1 then base - 8 else base + 8
		end,
		width_px = 360,
		metrics_gen = 1,
		max_rows = 24,
	})
	vlist.set_items(items)
	vlist.update_viewport({ viewport_top = 0, viewport_height = LIST_HEIGHT })

	local list_log, set_list_log = ui.signal("list:init")
	local saved_cell_id: number? = nil
	local saved_cell_gen = 0
	local focused_key_saved: ui.RowKey? = nil

	-- 3. UTF-16 editor state (Japanese IME + emoji + edit 41 vs edit 42)
	local editor_state, set_editor_state = ui.signal(ui.utf16.editor_state("Hello 👨‍👩‍👧‍👦!", 40))
	local ime_log, set_ime_log = ui.signal("ime:init")

	-- 4. Debug inspector summary
	local inspect_log, set_inspect_log = ui.signal("inspect:idle")

	local nav_summary = ui.computed(function(): string
		local top = stack.top()
		local draft = drafts[top.instance_id] or "none"
		local pending = stack.pending_transition()
		local pending_tag = if pending then tostring(pending.token) else "none"
		local item_id = if top.params and top.params.id then tostring(top.params.id) else "none"
		return `tab={tabs.selected()};route={top.route};id={item_id};inst={top.instance_id};depth={#stack.entries()};draft={draft};blocked={back_blocked()};disposed={disposed_count()};pending={pending_tag};sheet={if sheet.is_open() then "open" else "closed"};log={nav_log()}`
	end)

	local list_summary = ui.computed(function(): string
		local anchor = vlist.anchor()
		local mounted = vlist.mounted()
		local pinned_ok = false
		local recycled_gen = 0
		for _, slot in mounted do
			if focused_key_saved ~= nil and slot.key == focused_key_saved and slot.pinned then
				pinned_ok = true
			end
			if saved_cell_id ~= nil and slot.cell_id == saved_cell_id then
				recycled_gen = slot.binding_gen
			end
		end
		local key = anchor.key
		local id = if type(key) == "number" and key < 0 then `todo-new-{-key}` else `todo-{key}`
		return `count={vlist.item_count()};mounted={#mounted};anchor={id}@{anchor.offset_px};vtop={vlist.viewport_top()};mgen={vlist.metrics_gen()};pinned={if pinned_ok then "yes" else "no"};rgen={recycled_gen}>{saved_cell_gen};log={list_log()}`
	end)

	local editor_summary = ui.computed(function(): string
		local st = editor_state()
		return `text={st.text};seq={st.seq};composing={if st.composing then "yes" else "no"};log={ime_log()}`
	end)

	local merged_sheet_style: ui.ViewStyle = ui.merge(base_card_style, accent_card_style)

	return ui.Theme({
		override = { accent = brand_accent },
		render = function(): ui.Node
			return ui.Scroll({
				style = { padding = ui.md, gap = ui.sm },
				vlist.render({
					style = { height = LIST_HEIGHT },
					overscan = 2,
					render = function(item: () -> TodoItem): ui.Node
						return ui.Text({ text = function(): string
							local id = item()
							return if id < 0 then `Urgent #{-id}` else `Task #{id}`
						end })
					end,
				}),
				ui.Text({ text = nav_summary }),
				ui.Text({ text = list_summary }),
				ui.Text({ text = editor_summary }),
				ui.Text({ text = inspect_log }),
				ui.View({
					style = ui.merge(base_card_style, accent_card_style),
					ui.Text({ text = nav_summary, color = ui.accent.ink }),
				}),
				ui.Show({
					when = sheet.is_open,
					render = function(): ui.Node
						return ui.View({
							style = merged_sheet_style,
							ui.Text({ text = "SheetScopeContent", color = ui.accent.ink }),
						})
					end,
				}),
				-- Navigation controls
				ui.Button({
					label = "OpenDetailA",
					on_press = function()
						local id = stack.push("detail", { id = "todo-10" })
						detail_a_id = id
						drafts[id] = "Draft-A"
						stack.set_can_dismiss(id, false)
						stack.on_entry_dispose(id, function()
							drafts[id] = nil
							set_disposed_count(disposed_count() + 1)
						end)
						set_nav_log(`openedA:{id}`)
					end,
				}),
				ui.Button({
					label = "OpenDetailB",
					on_press = function()
						local id = stack.push("detail", { id = "todo-20" })
						detail_b_id = id
						drafts[id] = "Draft-B"
						stack.set_can_dismiss(id, false)
						stack.on_entry_dispose(id, function()
							drafts[id] = nil
							set_disposed_count(disposed_count() + 1)
						end)
						set_nav_log(`openedB:{id};distinct={if detail_a_id ~= detail_b_id then "yes" else "no"}`)
					end,
				}),
				ui.Button({
					label = "TryBackBlocked",
					on_press = function()
						local popped = stack.pop()
						if popped then
							set_nav_log("unexpected_pop")
						end
					end,
				}),
				ui.Button({
					label = "CancelPredictiveBack",
					on_press = function()
						local top = stack.top()
						stack.set_can_dismiss(top.instance_id, true)
						local started = stack.begin_transition("pred-cancel")
						local cancelled = stack.cancel_transition("pred-cancel")
						set_nav_log(`cancel:{if started then "ok" else "no"}:{if cancelled then "ok" else "no"}`)
					end,
				}),
				ui.Button({
					label = "CommitPredictiveBack",
					on_press = function()
						local started = stack.begin_transition("pred-commit")
						local committed = stack.commit_transition("pred-commit")
						set_nav_log(`commit:{if started then "ok" else "no"}:{if committed then "ok" else "no"}`)
					end,
				}),
				ui.Button({
					label = "RestoreRemovedRoute",
					on_press = function()
						local valid_snap = stack.snapshot()
						local tampered = {
							version = valid_snap.version,
							entries = {
								{ route = "list" },
								{ route = "removed_route", params = { id = "gone" } },
							},
						}
						local ok = stack.restore(tampered)
						set_nav_log(`restore_removed:{if ok then "ok" else "fallback"}`)
					end,
				}),
				ui.Button({
					label = "ToggleSheet",
					on_press = function()
						if sheet.is_open() then
							sheet.close()
						else
							sheet.open("large")
						end
					end,
				}),
				ui.Button({
					label = "SwitchTab",
					on_press = function()
						if tabs.selected() == "todos" then
							tabs.select("archive")
						else
							tabs.select("todos")
						end
					end,
				}),
				-- Virtualized 10k list controls
				ui.Button({
					label = "ScrollMid",
					on_press = function()
						vlist.update_viewport({
							viewport_top = 240000,
							viewport_height = LIST_HEIGHT,
							velocity_px_per_s = 1200,
						})
						local first = vlist.mounted()[1]
						if first then
							saved_cell_id = first.cell_id
							saved_cell_gen = first.binding_gen
						end
						set_list_log("scrolled_mid")
					end,
				}),
				ui.Button({
					label = "PrependRows",
					on_press = function()
						local before_anchor = vlist.anchor()
						local before_vtop = vlist.viewport_top()
						local prepended: { TodoItem } = table.create(#items + 5, 0)
						for i = 1, 5 do
							prepended[i] = -(#items - TOTAL_INITIAL_ITEMS + i)
						end
						for i = 1, #items do
							prepended[i + 5] = items[i]
						end
						items = prepended
						vlist.set_items(items)
						local after_anchor = vlist.anchor()
						local delta = vlist.viewport_top() - before_vtop
						set_list_log(
							`prepended:same_anchor={if before_anchor.key == after_anchor.key then "yes" else "no"};delta={delta}`
						)
					end,
				}),
				ui.Button({
					label = "FocusAndScrollAway",
					on_press = function()
						local anchor = vlist.anchor()
						focused_key_saved = anchor.key
						vlist.set_focused_key(anchor.key)
						vlist.update_viewport({
							viewport_top = 360000,
							viewport_height = LIST_HEIGHT,
							velocity_px_per_s = 2000,
						})
						set_list_log("focused_and_scrolled")
					end,
				}),
				ui.Button({
					label = "BumpMetrics",
					on_press = function()
						local before_anchor = vlist.anchor()
						vlist.invalidate_metrics(2, 60)
						local after_anchor = vlist.anchor()
						set_list_log(
							`metrics_bumped:same_anchor={if before_anchor.key == after_anchor.key then "yes" else "no"}`
						)
					end,
				}),
				-- UTF-16 IME + Emoji + Stale Edit 41 vs Edit 42 control
				ui.Button({
					label = "RunImeAndEmoji",
					on_press = function()
						local st0 = editor_state()
						local emoji_units = ui.utf16.len("👨‍👩‍👧‍👦")
						-- Delete "👨‍👩‍👧‍👦" (UTF-16 offsets 6..17) from "Hello 👨‍👩‍👧‍👦!" -> "Hello !" (seq 41).
						local del = ui.utf16.apply_edit(st0, st0.seq, 40, "", 6, 17)
						local st1 = ui.utf16.editor_state(del.text, del.seq)
						-- Begin Japanese IME composition ("にほんご") at seq 41.
						local st_comp = ui.utf16.begin_composition(st1)
						local st_ime = ui.utf16.apply_native_edit(st_comp, "Hello にほんご!", 41, true)
						-- Programmatic clear targeting edit 41 during active composition is deferred.
						local deferred_clear = ui.utf16.apply_edit(
							st_ime,
							41,
							41,
							"",
							0,
							ui.utf16.len(st_ime.text)
						)
						local st_with_pending: ui.EditorState = table.freeze({
							text = deferred_clear.text,
							seq = deferred_clear.seq,
							composing = deferred_clear.composing,
							pending = deferred_clear.pending,
							editor_id = deferred_clear.editor_id,
						})
						-- Native user commits "Hello 日本語!" at seq 42: deferred clear for edit 41
						-- is stale and MUST preserve edit 42!
						local committed = ui.utf16.commit_composition(st_with_pending, "Hello 日本語!", 42)
						local direct_stale = ui.utf16.apply_edit(
							committed.text,
							committed.seq,
							41,
							"",
							0,
							ui.utf16.len(committed.text)
						)
						set_editor_state(ui.utf16.editor_state(committed.text, committed.seq, false))
						set_ime_log(
							`emoji={emoji_units};del={del.status}:{del.text};def={deferred_clear.status};commit={committed.status};stale41={direct_stale.status}`
						)
					end,
				}),
				-- Debug inspector trigger
				ui.Button({
					label = "RunInspect",
					on_press = function()
						local snap = ui.debug_inspect()
						if snap == nil then
							set_inspect_log("inspect:unavailable")
							return
						end
						local has_binding = false
						local win_layer = 0
						local win_role = "none"
						local win_scope = "none"
						local sheet_scope = "none"
						for _, node in snap.nodes do
							local text_edge = node.bindings["text"]
							if text_edge ~= nil and #text_edge.signals > 0 then
								has_binding = true
							end
							local bg = node.styles["background"]
							if bg ~= nil and bg.layer >= 2 and bg.theme_role == "accent" then
								win_layer = bg.layer
								win_role = bg.theme_role or "none"
								win_scope = bg.scope_source or "none"
							end
							local color_info = node.styles["color"]
							if color_info ~= nil and color_info.theme_role == "accent" and node.theme_scope.depth >= 1 then
								sheet_scope = color_info.scope_source or "none"
							end
						end
						set_inspect_log(
							`inspect:nodes={snap.node_count};signals={snap.signal_count};binding={if has_binding then "yes" else "no"};layer={win_layer};role={win_role};scope={win_scope};sheet_scope={sheet_scope}`
						)
					end,
				}),
			})
		end,
	})
end

return TodoApp
