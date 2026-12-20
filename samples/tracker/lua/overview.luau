--!strict
-- Course attendance overview screen with search filter, below-target toggle,
-- offline/stale live announcement, and virtualized course list.

local ui = require("@perigee/std")
local types = require("./types")

type Course = types.Course
type OverviewProps = types.OverviewProps

local TARGET_PERCENT = types.TARGET_PERCENT

local function matches_filter(course: Course, query: string, below_only: boolean): boolean
	if below_only and course.percent >= TARGET_PERCENT then
		return false
	end
	if #query == 0 then
		return true
	end
	local needle = string.lower(query)
	local code_match = string.find(string.lower(course.code), needle, 1, true) ~= nil
	local title_match = string.find(string.lower(course.title), needle, 1, true) ~= nil
	return code_match or title_match
end

local function course_a11y_label(course: Course): string
	local status_text = if course.percent < TARGET_PERCENT then "below 75% target" else "on target"
	return `{course.code} {course.title}, {course.percent}% attendance, {course.attended} of {course.held} classes, {status_text}`
end

local function Overview(props: OverviewProps): ui.Node
	local filtered = ui.computed(function(): { Course }
		local snap = props.snapshot()
		if snap == nil then
			return {}
		end
		local query = props.search_query()
		local below_only = props.below_only()
		local out: { Course } = {}
		for _, course in snap.courses do
			if matches_filter(course, query, below_only) then
				table.insert(out, course)
			end
		end
		return out
	end)

	local vlist = ui.virtual_list.create({
		key = function(course: Course): ui.RowKey
			return course.id
		end,
		estimate_height_px = 88,
		content_rev = function(course: Course): number
			return course.version
		end,
		width_px = 360,
		max_rows = 32,
	})
	vlist.update_viewport({ viewport_top = 0, viewport_height = 600 })

	ui.effect(function()
		vlist.set_items(filtered())
	end)

	local summary_text = ui.computed(function(): string
		local snap = props.snapshot()
		if snap == nil then
			return "No attendance records loaded"
		end
		local indicator = if snap.below_target > 0
			then `[!] {snap.below_target} below 75%`
			else "[OK] All on target"
		return `{snap.total_courses} courses · {snap.below_target} below 75% · {indicator}`
	end)

	local live_status_text = ui.computed(function(): string
		local banner = props.status_banner()
		if #banner > 0 then
			return banner
		end
		local snap = props.snapshot()
		if snap == nil then
			return "Waiting for course data"
		end
		if snap.status == "stale" then
			return "[Offline cache] Showing saved courses (stale)"
		elseif snap.status == "offline" then
			return "[Offline] Showing saved courses"
		end
		return `[Synced] Up to date (gen {snap.query_gen})`
	end)

	return ui.View({
		style = {
			direction = "column",
			gap = ui.sm,
			padding = ui.md,
			grow = 1,
			background = ui.surface.fill,
		},
		ui.Text({
			text = "Course Attendance",
			role = "title",
			color = ui.surface.ink,
			a11y = { role = "heading" },
		}),
		ui.Show({
			when = function(): boolean
				return not props.has_read()
			end,
			render = function(): ui.Node
				return ui.View({
					style = {
						direction = "column",
						gap = ui.xs,
						padding = ui.md,
						radius = 12,
						background = ui.critical.fill,
					},
					a11y = { live = "polite" },
					ui.Text({
						text = "[Revoked] Attendance access unavailable",
						role = "title",
						color = ui.critical.ink,
						a11y = { role = "heading" },
					}),
					ui.Text({
						text = "Grant tracker.read permission to view your courses.",
						color = ui.critical.ink,
					}),
				})
			end,
		}),
		ui.Show({
			when = props.has_read,
			render = function(): ui.Node
				return ui.View({
					style = {
						direction = "column",
						gap = ui.sm,
						grow = 1,
					},
					ui.Text({
						text = summary_text,
						color = ui.surface.ink,
					}),
					ui.View({
						style = function(): ui.ViewStyle
							local snap = props.snapshot()
							local is_stale = snap ~= nil and snap.status ~= "ready"
							return {
								padding = ui.sm,
								radius = 8,
								background = if is_stale then ui.critical.fill else ui.accent.fill,
							}
						end,
						a11y = { live = "polite" },
						ui.Text({
							text = live_status_text,
							color = function(): ui.Color
								local snap = props.snapshot()
								local is_stale = snap ~= nil and snap.status ~= "ready"
								return if is_stale then ui.critical.ink else ui.accent.ink
							end,
						}),
					}),
					ui.TextInput({
						value = props.search_query,
						edit_seq = props.search_seq,
						placeholder = "Filter by code or title",
						style = { width = "100%", min_height = 48 },
						a11y = { label = "Filter courses" },
						on_edit = function(ev)
							props.on_search_change(ev.text, ev.seq)
						end,
					}),
					ui.View({
						style = {
							direction = "row",
							align = "center",
							justify = "between",
							gap = ui.sm,
							min_height = 48,
						},
						ui.View({
							style = {
								direction = "row",
								align = "center",
								gap = ui.sm,
							},
							ui.Switch({
								checked = props.below_only,
								label = "Below 75% only",
								style = { min_width = 52, min_height = 48 },
								a11y = { label = "Below 75% only" },
								on_change = function(ev)
									props.on_below_only_change(ev.checked)
								end,
							}),
							ui.Text({
								text = "Below 75% only",
								color = ui.surface.ink,
							}),
						}),
						ui.Button({
							label = function(): string
								return if props.refreshing() then "Refreshing..." else "Refresh"
							end,
							variant = "tonal",
							disabled = props.refreshing,
							style = { min_width = 96, min_height = 48 },
							on_press = props.on_refresh,
						}),
					}),
					ui.Show({
						when = function(): boolean
							return #filtered() == 0
						end,
						render = function(): ui.Node
							return ui.Text({
								text = "No courses match the current filter.",
								color = ui.surface.ink,
								a11y = { live = "polite" },
							})
						end,
					}),
					vlist.render({
						style = { grow = 1, min_height = 240, width = "100%" },
						overscan = 2,
						render = function(item: () -> Course): ui.Node
							return ui.View({
								style = {
									direction = "row",
									align = "center",
									justify = "between",
									padding = ui.sm,
									margin_bottom = ui.xs,
									min_height = 72,
									radius = 10,
									border_width = 1,
									border_color = ui.accent.fill,
									background = ui.surface.fill,
								},
								a11y = function(): ui.A11y
									return {
										label = course_a11y_label(item()),
										role = "button",
										group = true,
									}
								end,
								on_press = function()
									props.on_select_course(item().id)
								end,
								ui.View({
									style = {
										direction = "column",
										gap = ui.xs,
										shrink = 1,
									},
									ui.Text({
										text = function(): string
											local c = item()
											return `{c.code} · {c.title}`
										end,
										weight = 600,
										color = ui.surface.ink,
									}),
									ui.Text({
										text = function(): string
											local c = item()
											return `{c.attended} of {c.held} classes`
										end,
										color = ui.surface.ink,
									}),
								}),
								ui.View({
									style = function(): ui.ViewStyle
										local c = item()
										local low = c.percent < TARGET_PERCENT
										return {
											direction = "column",
											align = "end",
											padding_x = ui.sm,
											padding_y = ui.xs,
											radius = 8,
											background = if low then ui.critical.fill else ui.accent.fill,
										}
									end,
									ui.Text({
										text = function(): string
											local c = item()
											local tag = if c.percent < TARGET_PERCENT then "[!] Low" else "[OK]"
											return `{c.percent}% {tag}`
										end,
										weight = 700,
										color = function(): ui.Color
											local c = item()
											return if c.percent < TARGET_PERCENT
												then ui.critical.ink
												else ui.accent.ink
										end,
									}),
								}),
							})
						end,
					}),
				})
			end,
		}),
	})
end

return Overview
