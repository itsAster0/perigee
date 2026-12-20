-- UI test fixture. It counts what the native gestures report, so a test can check every event.
local ui = require("@perigee/std")

local function App(_input: () -> any): ui.Node
	local begins, set_begins = ui.signal(0)
	local commits, set_commits = ui.signal(0)
	local cancels, set_cancels = ui.signal(0)
	local blocks, set_blocks = ui.signal(0)
	local open, set_open = ui.signal(false)
	local locked, set_locked = ui.signal(false)
	local dismissals, set_dismissals = ui.signal(0)
	local sheet_blocks, set_sheet_blocks = ui.signal(0)

	local stack = ui.nav.create_stack({
		routes = { Home = true, Detail = true },
		initial = "Home",
	})

	local function sheet_status(): string
		return `Sheet: dismissed {dismissals()}, blocked {sheet_blocks()}`
	end

	return ui.View({
		style = { grow = 1, background = ui.surface.fill },
		ui.Text({
			text = function()
				return `Stack: begin {begins()}, commit {commits()}, cancel {cancels()}, blocked {blocks()}`
			end,
		}),
		ui.Text({ text = sheet_status }),
		ui.Stack({
			active_id = function() return stack.top().route end,
			can_dismiss = stack.can_dismiss,
			style = { grow = 1, basis = 0, width = "100%" },
			on_back_blocked = function() set_blocks(blocks() + 1) end,
			on_transition = function(ev)
				if ev.phase == "begin" then
					set_begins(begins() + 1)
					stack.begin_transition(ev.token)
				elseif ev.phase == "commit" then
					set_commits(commits() + 1)
					stack.commit_transition(ev.token)
				else
					set_cancels(cancels() + 1)
					stack.cancel_transition(ev.token)
				end
			end,
			ui.For({
				each = stack.mounted_entries,
				key = function(entry) return entry.instance_id end,
				render = function(entry)
					local id = entry().instance_id
					local route = entry().route
					return ui.Screen({
						route_id = route,
						title = route,
						style = { width = "100%", height = "100%", background = ui.surface.fill },
						ui.View({
							style = { padding = 16, gap = 12 },
							ui.Text({ text = `{route} content` }),
							if route == "Home"
								then ui.Button({ label = "Open detail", on_press = function() stack.push("Detail") end })
								else ui.Button({
									label = function() return if entry().can_dismiss then "Lock screen" else "Unlock screen" end,
									on_press = function() stack.set_can_dismiss(id, not entry().can_dismiss) end,
								}),
							ui.Button({ label = "Open sheet", on_press = function() set_open(true) end }),
						}),
					})
				end,
			}),
		}),
		ui.Sheet({
			open = open,
			detent = "medium",
			can_dismiss = function() return not locked() end,
			on_dismiss = function()
				set_dismissals(dismissals() + 1)
				set_open(false)
			end,
			on_back_blocked = function() set_sheet_blocks(sheet_blocks() + 1) end,
			ui.View({
				style = { padding = 24, gap = 12, width = "100%" },
				ui.Text({ text = "Sheet content" }),
				ui.Text({ text = sheet_status }),
				ui.Button({
					label = function() return if locked() then "Unlock sheet" else "Lock sheet" end,
					on_press = function() set_locked(not locked()) end,
				}),
				ui.Button({ label = "Close sheet", on_press = function() set_open(false) end }),
			}),
		}),
	})
end

return App
