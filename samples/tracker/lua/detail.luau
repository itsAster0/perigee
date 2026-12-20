--!strict
-- Course attendance detail panel: stats, + Attended / + Missed write actions,
-- read-only grant guard, inline write outcome & reconciliation, and note sheet trigger.

local ui = require("@perigee/std")
local types = require("./types")

type DetailProps = types.DetailProps

local TARGET_PERCENT = types.TARGET_PERCENT

local function Detail(props: DetailProps): ui.Node
	local has_course = ui.computed(function(): boolean
		return props.course() ~= nil
	end)

	local header_text = ui.computed(function(): string
		local c = props.course()
		if c == nil then
			return "Course Detail"
		end
		return `{c.code} · {c.title}`
	end)

	local stats_text = ui.computed(function(): string
		local c = props.course()
		if c == nil then
			return ""
		end
		local tag = if c.percent < TARGET_PERCENT then "[!] Below 75% target" else "[OK] Meets 75% target"
		return `{c.percent}% attendance · {c.attended} of {c.held} classes · {tag} · v{c.version}`
	end)

	local note_text = ui.computed(function(): string
		local c = props.course()
		if c == nil or #c.note == 0 then
			return "No course note recorded yet."
		end
		return `Note: {c.note}`
	end)

	local write_blocked = ui.computed(function(): boolean
		local st = props.write_state()
		return st ~= nil and (st.outcome == "pending" or st.outcome == "unknown")
	end)

	local active_write = ui.computed(function(): types.WriteState?
		local c = props.course()
		local st = props.write_state()
		if st == nil then
			return nil
		end
		if st.outcome == "pending" or st.outcome == "unknown" then
			return st
		end
		if c == nil or st.course_id ~= c.id then
			return nil
		end
		return st
	end)

	local write_banner_text = ui.computed(function(): string
		local st = active_write()
		if st == nil then
			return ""
		end
		return `[{st.outcome}] {st.message} ({st.op_id})`
	end)

	local can_reconcile = ui.computed(function(): boolean
		local st = active_write()
		return st ~= nil and st.outcome == "unknown"
	end)

	return ui.Scroll({
		style = {
			direction = "column",
			gap = ui.md,
			padding = ui.md,
			grow = 1,
			background = ui.surface.fill,
		},
		ui.View({
			style = {
				direction = "row",
				align = "center",
				justify = "between",
				gap = ui.sm,
			},
			ui.Button({
				label = "Back",
				variant = "outlined",
				style = { min_width = 88, min_height = 48 },
				on_press = props.on_back,
			}),
			ui.Text({
				text = header_text,
				role = "title",
				color = ui.surface.ink,
				style = { shrink = 1 },
				a11y = { role = "heading" },
			}),
		}),
		ui.Show({
			when = function(): boolean
				return not has_course()
			end,
			render = function(): ui.Node
				return ui.Text({
					text = "Selected course is no longer available.",
					color = ui.surface.ink,
				})
			end,
		}),
		ui.Show({
			when = has_course,
			render = function(): ui.Node
				return ui.View({
					style = {
						direction = "column",
						gap = ui.md,
					},
					ui.View({
						style = {
							direction = "column",
							gap = ui.xs,
							padding = ui.md,
							radius = 12,
							border_width = 1,
							border_color = ui.accent.fill,
							background = ui.surface.fill,
						},
						ui.Text({
							text = stats_text,
							weight = 600,
							color = ui.surface.ink,
						}),
						ui.Text({
							text = note_text,
							color = ui.surface.ink,
						}),
					}),
					ui.Show({
						when = function(): boolean
							return not props.can_write()
						end,
						render = function(): ui.Node
							return ui.View({
								style = {
									padding = ui.sm,
									radius = 8,
									background = ui.critical.fill,
								},
								a11y = { live = "polite" },
								ui.Text({
									text = "Read-only access: tracker.write grant is required to record attendance or edit notes.",
									color = ui.critical.ink,
								}),
							})
						end,
					}),
					ui.View({
						style = {
							direction = "row",
							gap = ui.sm,
						},
						ui.Button({
							label = "+ Attended",
							variant = "filled",
							disabled = function(): boolean
								return not props.can_write() or write_blocked()
							end,
							style = { grow = 1, min_height = 48 },
							on_press = function()
								local c = props.course()
								if c ~= nil then
									props.on_mark_attended(c.id)
								end
							end,
						}),
						ui.Button({
							label = "+ Missed",
							variant = "tonal",
							disabled = function(): boolean
								return not props.can_write() or write_blocked()
							end,
							style = { grow = 1, min_height = 48 },
							on_press = function()
								local c = props.course()
								if c ~= nil then
									props.on_mark_missed(c.id)
								end
							end,
						}),
					}),
					ui.Button({
						label = "Edit note",
						variant = "outlined",
						disabled = function(): boolean
							return not props.can_write() or write_blocked()
						end,
						style = { width = "100%", min_height = 48 },
						on_press = function()
							local c = props.course()
							if c ~= nil then
								props.on_edit_note(c)
							end
						end,
					}),
					ui.Show({
						when = function(): boolean
							return active_write() ~= nil
						end,
						render = function(): ui.Node
							return ui.View({
								style = {
									direction = "column",
									gap = ui.sm,
									padding = ui.sm,
									radius = 8,
									background = ui.accent.fill,
								},
								a11y = { live = "polite" },
								ui.Text({
									text = write_banner_text,
									color = ui.accent.ink,
								}),
								ui.Show({
									when = can_reconcile,
									render = function(): ui.Node
										return ui.Button({
											label = "Check status",
											variant = "filled",
											style = { min_width = 128, min_height = 48 },
											on_press = function()
												local st = active_write()
												if st ~= nil then
													props.on_reconcile(st.op_id)
												end
											end,
										})
									end,
								}),
							})
						end,
					}),
				})
			end,
		}),
	})
end

return Detail
