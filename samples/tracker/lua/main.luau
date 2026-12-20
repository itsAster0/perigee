--!strict
-- Course & Attendance Tracker entry screen.
-- Uses strict Luau, brand Theme scope (>= 4.5:1 light/dark/high-contrast pairs),
-- Tabs (Courses, Account), Stack (overview, detail), Sheet (unsaved note guard),
-- Catch (preserves committed writes on reset), and grant-gated @tracker/repo access.

local ui = require("@perigee/std")
local Account = require("./account")
local Detail = require("./detail")
local Overview = require("./overview")
local types = require("./types")

type Course = types.Course
type CoursesSnapshot = types.CoursesSnapshot
type TrackerInput = types.TrackerInput
type WriteState = types.WriteState

local DEFAULT_ACCOUNT = "student-a"

-- Verified >= 4.5:1 contrast across light, dark, and high-contrast palettes.
local tracker_theme: ui.Overrides = {
	surface = {
		fill = {
			kind = "color",
			light = "#F8FAFC",
			dark = "#0F172A",
			light_contrast = "#FFFFFF",
			dark_contrast = "#000000",
		},
		ink = {
			kind = "color",
			light = "#0F172A",
			dark = "#F8FAFC",
			light_contrast = "#000000",
			dark_contrast = "#FFFFFF",
		},
	},
	accent = {
		fill = {
			kind = "color",
			light = "#0B57D0",
			dark = "#A8C7FA",
			light_contrast = "#06368A",
			dark_contrast = "#D3E3FD",
		},
		ink = {
			kind = "color",
			light = "#FFFFFF",
			dark = "#062E6F",
			light_contrast = "#FFFFFF",
			dark_contrast = "#041E49",
		},
	},
	critical = {
		fill = {
			kind = "color",
			light = "#B3261E",
			dark = "#F2B8B5",
			light_contrast = "#8C1D18",
			dark_contrast = "#F9DEDC",
		},
		ink = {
			kind = "color",
			light = "#FFFFFF",
			dark = "#601410",
			light_contrast = "#FFFFFF",
			dark_contrast = "#410E0B",
		},
	},
}

local function load_repo()
	return require("@tracker/repo")
end

type RepoClient = typeof(load_repo())
type SessionHandle = typeof(load_repo().open_session({ account_id = DEFAULT_ACCOUNT }))

local function TrackerApp(input: () -> TrackerInput?): ui.Node
	local account, set_account = ui.signal(DEFAULT_ACCOUNT)
	local simulate_offline, set_simulate_offline = ui.signal(false)
	local has_read, set_has_read = ui.signal(ui.has_grant("tracker.read"))
	local has_write, set_has_write = ui.signal(ui.has_grant("tracker.write"))

	local snapshot, set_snapshot = ui.signal(nil :: CoursesSnapshot?)
	local status_banner, set_status_banner = ui.signal("")
	local refreshing, set_refreshing = ui.signal(false)
	local search_query, set_search_query = ui.signal("")
	local search_seq, set_search_seq = ui.signal(0)
	local below_only, set_below_only = ui.signal(false)

	-- Committed write records survive Catch resets inside the detail panel.
	local write_state, set_write_state = ui.signal(nil :: WriteState?)
	-- Tracks an in-flight local write without flashing disabled/pending UI on fast saves.
	local write_in_flight = false
	local write_blocked = ui.computed(function(): boolean
		local st = write_state()
		return st ~= nil and st.outcome == "unknown"
	end)

	local function fault_code(err: any): string?
		if type(err) == "table" and type(err.code) == "string" then
			return err.code
		end
		return nil
	end

	-- Navigation: Tabs ("Courses" | "Account") and Stack ("overview" | "detail").
	local selected_tab, set_selected_tab = ui.signal("Courses")
	local stack = ui.nav.create_stack({
		routes = { overview = true, detail = true },
		initial = "overview",
	})

	-- Note editor Sheet state with unsaved-changes dismiss guard.
	local sheet_open, set_sheet_open = ui.signal(false)
	local sheet_course_id, set_sheet_course_id = ui.signal("")
	local sheet_initial_note, set_sheet_initial_note = ui.signal("")
	local sheet_draft_note, set_sheet_draft_note = ui.signal("")
	local sheet_edit_seq, set_sheet_edit_seq = ui.signal(0)
	local sheet_blocked_msg, set_sheet_blocked_msg = ui.signal("")

	local has_unsaved_note = ui.computed(function(): boolean
		return sheet_open() and sheet_draft_note() ~= sheet_initial_note()
	end)

	local sheet_can_dismiss = ui.computed(function(): boolean
		return not has_unsaved_note()
	end)

	local active_repo: RepoClient? = nil
	local active_session: SessionHandle? = nil
	local active_session_account: string? = nil
	local active_stream, set_active_stream = ui.signal(nil :: ui.StateStream<CoursesSnapshot>?)

	local function close_active_session()
		local stream = ui.untrack(active_stream)
		if stream ~= nil then
			set_active_stream(nil)
			pcall(stream.close)
		end
		write_in_flight = false
		if active_repo ~= nil and active_session ~= nil then
			local repo_mod = active_repo
			local handle = active_session
			active_session = nil
			active_session_account = nil
			pcall(function()
				repo_mod.close_session({ session = handle })
			end)
		else
			active_session = nil
			active_session_account = nil
		end
	end

	local function clear_note_draft()
		set_sheet_open(false)
		set_sheet_course_id("")
		set_sheet_initial_note("")
		set_sheet_draft_note("")
		set_sheet_edit_seq(ui.untrack(sheet_edit_seq) + 1)
		set_sheet_blocked_msg("")
	end

	local function handle_read_revoked()
		close_active_session()
		clear_note_draft()
		set_snapshot(nil)
		set_write_state(nil)
		set_search_query("")
		set_below_only(false)
		set_status_banner("Attendance access revoked (tracker.read required).")
		stack.reset("overview")
	end

	local function ensure_session(target_account: string)
		local read_ok = ui.has_grant("tracker.read")
		local write_ok = ui.has_grant("tracker.write")
		set_has_read(read_ok)
		set_has_write(write_ok)

		if not read_ok then
			handle_read_revoked()
			return
		end
		if not write_ok then
			clear_note_draft()
		end

		if active_session ~= nil and active_session_account == target_account then
			local current_stream = ui.untrack(active_stream)
			if current_stream ~= nil and not ui.untrack(current_stream.closed) then
				return
			end
		end

		close_active_session()
		local repo_mod: RepoClient = if active_repo ~= nil then active_repo else load_repo()
		active_repo = repo_mod
		local session = repo_mod.open_session({ account_id = target_account })
		local stream: ui.StateStream<CoursesSnapshot> = repo_mod.courses({ session = session }) :: any
		active_session = session
		active_session_account = target_account
		set_active_stream(stream)
		set_snapshot(ui.untrack(stream.value))
		set_status_banner("")
	end

	ui.on_cleanup(function()
		close_active_session()
	end)

	-- Synchronize mount input (account, offline flag, grant_rev) and repository stream.
	ui.effect(function()
		local current = input()
		local next_account = if current ~= nil and current.account ~= nil and #current.account > 0
			then current.account
			else DEFAULT_ACCOUNT
		local next_offline = if current ~= nil and current.offline ~= nil
			then current.offline
			else false

		if next_account ~= ui.untrack(account) then
			set_account(next_account)
			set_search_query("")
			set_below_only(false)
			set_write_state(nil)
			clear_note_draft()
			stack.reset("overview")
		end
		if current ~= nil and current.offline ~= nil then
			set_simulate_offline(next_offline)
		end

		ensure_session(next_account)
	end)

	-- Mirror live stream updates and detect mid-session revocation/close.
	ui.effect(function()
		local stream = active_stream()
		if stream == nil then
			return
		end
		local value = stream.value()
		local closed = stream.closed()
		if closed or not ui.has_grant("tracker.read") then
			local read_ok = ui.has_grant("tracker.read")
			local write_ok = ui.has_grant("tracker.write")
			set_has_read(read_ok)
			set_has_write(write_ok)
			if not read_ok then
				handle_read_revoked()
			elseif not write_ok then
				clear_note_draft()
			end
		elseif value ~= nil then
			set_snapshot(value)
		end
	end)

	local function route_id_for(entry: ui.StackEntry): string
		return `{entry.route}:{entry.instance_id}`
	end

	local function course_for_entry(entry: () -> ui.StackEntry): () -> Course?
		return ui.computed(function(): Course?
			local params = entry().params
			local target_id: string? = if params ~= nil and type(params.course_id) == "string"
				then params.course_id
				else nil
			if target_id == nil then
				return nil
			end
			local snap = snapshot()
			if snap == nil then
				return nil
			end
			for _, course in snap.courses do
				if course.id == target_id then
					return course
				end
			end
			return nil
		end)
	end

	local sync_status = ui.computed(function(): string
		if not has_read() then
			return "revoked"
		end
		local snap = snapshot()
		if snap == nil then
			return "loading"
		end
		return snap.status
	end)

	local function do_refresh()
		local repo_mod = active_repo
		local session = active_session
		if repo_mod == nil or session == nil or not ui.has_grant("tracker.read") then
			ensure_session(account())
			return
		end
		set_refreshing(true)
		local offline = simulate_offline()
		ui.spawn(function()
			local ok, result = pcall(function()
				return ui.await(repo_mod.refresh({
					session = session,
					simulate_offline = offline,
				}))
			end)
			set_refreshing(false)
			if not ok then
				set_status_banner("Refresh failed; cached data preserved.")
				return
			end
			if result.status == "offline_cached" then
				set_status_banner(`[Offline cache] Preserved saved courses (gen {result.query_gen})`)
			else
				set_status_banner(`[Synced] Refreshed courses (gen {result.query_gen})`)
			end
		end)
	end

	local function submit_write(
		course_id: string,
		delta_attended: number,
		delta_held: number,
		note: string?,
		label: string
	)
		if write_in_flight then
			return
		end
		local existing_write = ui.untrack(write_state)
		if existing_write ~= nil and existing_write.outcome == "unknown" then
			set_write_state({
				op_id = existing_write.op_id,
				course_id = existing_write.course_id,
				outcome = "unknown",
				message = "Reconcile the uncertain write before submitting another change.",
			})
			return
		end

		if not ui.has_grant("tracker.read") then
			handle_read_revoked()
			return
		end

		local repo_mod = active_repo
		local session = active_session
		if repo_mod == nil or session == nil or not ui.has_grant("tracker.write") then
			set_has_write(ui.has_grant("tracker.write"))
			set_write_state({
				op_id = "denied",
				course_id = course_id,
				outcome = "rejected",
				message = "Write denied: tracker.write grant is required.",
			})
			return
		end

		local id_ok, op_id_or_err = pcall(function()
			return repo_mod.next_op_id({
				session = session,
				course_id = course_id,
			})
		end)
		if not id_ok then
			if not ui.has_grant("tracker.read") then
				handle_read_revoked()
				return
			end
			set_has_write(ui.has_grant("tracker.write"))
			set_write_state({
				op_id = "denied",
				course_id = course_id,
				outcome = "rejected",
				message = `Write rejected before dispatch for {label}`,
			})
			return
		end

		local op_id = op_id_or_err
		write_in_flight = true
		ui.spawn(function()
			local dispatch_ok, pending_or_err = pcall(function()
				return repo_mod.mark_attendance({
					session = session,
					course_id = course_id,
					delta_attended = delta_attended,
					delta_held = delta_held,
					op_id = op_id,
					note = note,
				})
			end)
			if active_session ~= session then
				return
			end
			if not dispatch_ok then
				write_in_flight = false
				if not ui.has_grant("tracker.read") then
					handle_read_revoked()
					return
				end
				set_has_write(ui.has_grant("tracker.write"))
				set_write_state({
					op_id = op_id,
					course_id = course_id,
					outcome = "rejected",
					message = `Write rejected before dispatch for {label}`,
				})
				return
			end

			local await_ok, result = pcall(function()
				return ui.await(pending_or_err)
			end)
			if active_session ~= session then
				return
			end
			write_in_flight = false
			if not await_ok then
				if not ui.has_grant("tracker.read") then
					handle_read_revoked()
					return
				end
				local code = fault_code(result)
				if code == "denied" or code == "invalid_argument" then
					set_has_write(ui.has_grant("tracker.write"))
					set_write_state({
						op_id = op_id,
						course_id = course_id,
						outcome = "rejected",
						message = `Write rejected for {label}`,
					})
					return
				end
				set_write_state({
					op_id = op_id,
					course_id = course_id,
					outcome = "unknown",
					message = `Uncertain write for {label} — check status before writing again`,
				})
				return
			end
			local msg = if result.outcome == "confirmed"
				then `Saved {label} (v{result.version})`
				elseif result.outcome == "unknown"
				then `Uncertain write for {label} — check status before writing again`
				else `Write rejected for {label}`
			set_write_state({
				op_id = result.op_id,
				course_id = course_id,
				outcome = result.outcome,
				message = msg,
			})
		end)
	end

	local function reconcile_op(op_id: string)
		local repo_mod = active_repo
		local session = active_session
		local prev = ui.untrack(write_state)
		local course_id = if prev ~= nil then prev.course_id else ""
		if repo_mod == nil or session == nil then
			return
		end
		ui.spawn(function()
			local ok, result = pcall(function()
				return ui.await(repo_mod.reconcile_write({
					session = session,
					op_id = op_id,
				}))
			end)
			if active_session ~= session then
				return
			end
			if not ok then
				if not ui.has_grant("tracker.read") then
					handle_read_revoked()
					return
				end
				set_write_state({
					op_id = op_id,
					course_id = course_id,
					outcome = "unknown",
					message = "Could not verify write status — retry Check status",
				})
				return
			end
			set_write_state({
				op_id = result.op_id,
				course_id = course_id,
				outcome = result.outcome,
				message = `Reconciled status: {result.outcome}`,
			})
		end)
	end

	local function open_note_sheet(course: Course)
		if write_in_flight or ui.untrack(write_blocked) or not ui.has_grant("tracker.write") then
			return
		end
		set_sheet_course_id(course.id)
		set_sheet_initial_note(course.note)
		set_sheet_draft_note(course.note)
		set_sheet_edit_seq(ui.untrack(sheet_edit_seq) + 1)
		set_sheet_blocked_msg("")
		set_sheet_open(true)
	end

	local function close_note_sheet()
		clear_note_draft()
	end

	local function handle_sheet_back_blocked()
		set_sheet_blocked_msg("Unsaved note changes. Save or Discard before closing.")
	end

	local function save_note_sheet()
		if not ui.has_grant("tracker.read") then
			handle_read_revoked()
			return
		end
		if write_in_flight or ui.untrack(write_blocked) then
			return
		end
		if not ui.has_grant("tracker.write") then
			set_has_write(false)
			clear_note_draft()
			return
		end
		local cid = sheet_course_id()
		local next_note = sheet_draft_note()
		clear_note_draft()
		submit_write(cid, 0, 0, next_note, "course note")
	end

	return ui.Theme({
		override = tracker_theme,
		render = function(): ui.Node
			return ui.View({
				style = {
					direction = "column",
					width = "100%",
					height = "100%",
					background = ui.surface.fill,
				},
				ui.Tabs({
					labels = "Courses|Account",
					selected = selected_tab,
					style = { grow = 1, width = "100%" },
					on_select = function(ev)
						set_selected_tab(ev.tab)
					end,
					ui.Show({
						when = function(): boolean
							return selected_tab() == "Courses"
						end,
						render = function(): ui.Node
							return ui.Stack({
								active_id = function(): string
									return route_id_for(stack.top())
								end,
								can_dismiss = stack.can_dismiss,
								pending_token = function(): number
									local pending = stack.pending_transition()
									if pending ~= nil and type(pending.token) == "number" then
										return pending.token
									end
									return 0
								end,
								style = { grow = 1, width = "100%" },
								on_transition = function(ev)
									if ev.phase == "begin" then
										stack.begin_transition(ev.token)
									elseif ev.phase == "commit" then
										stack.commit_transition(ev.token)
									elseif ev.phase == "cancel" then
										stack.cancel_transition(ev.token)
									end
								end,
								ui.For({
									each = stack.mounted_entries,
									key = function(entry: ui.StackEntry): number
										return entry.instance_id
									end,
									render = function(entry: () -> ui.StackEntry): ui.Node
										local initial = ui.untrack(entry)
										local rid = route_id_for(initial)
										if initial.route == "overview" then
											return ui.Screen({
												route_id = rid,
												style = {
													position = "absolute",
													inset_start = 0,
													inset_top = 0,
													inset_end = 0,
													inset_bottom = 0,
												},
												Overview({
													account = account,
													has_read = has_read,
													snapshot = snapshot,
													search_query = search_query,
													search_seq = search_seq,
													on_search_change = function(text: string, seq: number)
														set_search_query(text)
														set_search_seq(seq)
													end,
													below_only = below_only,
													on_below_only_change = function(checked: boolean)
														set_below_only(checked)
													end,
													refreshing = refreshing,
													status_banner = status_banner,
													on_refresh = do_refresh,
													on_select_course = function(course_id: string)
														if stack.top().route == "overview" then
															stack.push("detail", { course_id = course_id })
														end
													end,
												}),
											})
										end
										local entry_course = course_for_entry(entry)
										return ui.Screen({
											route_id = rid,
											style = {
												position = "absolute",
												inset_start = 0,
												inset_top = 0,
												inset_end = 0,
												inset_bottom = 0,
											},
											ui.Catch({
												render = function(): ui.Node
													return Detail({
														course = entry_course,
														can_write = has_write,
														write_state = write_state,
														on_mark_attended = function(cid: string)
															submit_write(cid, 1, 1, nil, "attended class")
														end,
														on_mark_missed = function(cid: string)
															submit_write(cid, 0, 1, nil, "missed class")
														end,
														on_reconcile = reconcile_op,
														on_edit_note = open_note_sheet,
														on_back = function()
															stack.pop()
														end,
													})
												end,
												fallback = function(fault: ui.Fault, reset: () -> ()): ui.Node
													return ui.View({
														style = {
															direction = "column",
															gap = ui.sm,
															padding = ui.md,
															background = ui.critical.fill,
														},
														a11y = { live = "polite" },
														ui.Text({
															text = `Detail panel error ({fault.code})`,
															role = "title",
															color = ui.critical.ink,
															a11y = { role = "heading" },
														}),
														ui.Text({
															text = "Committed attendance records are preserved.",
															color = ui.critical.ink,
														}),
														ui.Button({
															label = "Retry panel",
															variant = "filled",
															style = { min_width = 128, min_height = 48 },
															on_press = reset,
														}),
													})
												end,
											}),
										})
									end,
								}),
							})
						end,
					}),
					ui.Show({
						when = function(): boolean
							return selected_tab() == "Account"
						end,
						render = function(): ui.Node
							return ui.Screen({
								route_id = "account",
								style = { grow = 1, width = "100%" },
								Account({
									account = account,
									has_read = has_read,
									has_write = has_write,
									sync_status = sync_status,
									simulate_offline = simulate_offline,
									on_toggle_offline = function(checked: boolean)
										set_simulate_offline(checked)
									end,
									on_refresh = do_refresh,
								}),
							})
						end,
					}),
				}),
				ui.Sheet({
					open = sheet_open,
					detent = "medium",
					can_dismiss = sheet_can_dismiss,
					on_dismiss = close_note_sheet,
					on_back_blocked = handle_sheet_back_blocked,
					ui.View({
						style = {
							direction = "column",
							gap = ui.sm,
							padding = ui.md,
							width = "100%",
							background = ui.surface.fill,
						},
						ui.Text({
							text = "Edit Course Note",
							role = "title",
							color = ui.surface.ink,
							a11y = { role = "heading" },
						}),
						ui.Show({
							when = function(): boolean
								return #sheet_blocked_msg() > 0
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
										text = sheet_blocked_msg,
										color = ui.critical.ink,
									}),
								})
							end,
						}),
						ui.TextInput({
							value = sheet_draft_note,
							edit_seq = sheet_edit_seq,
							placeholder = "Enter study or attendance note",
							multiline = true,
							style = { width = "100%", min_height = 72 },
							a11y = { label = "Course note" },
							on_edit = function(ev)
								set_sheet_draft_note(ev.text)
								set_sheet_edit_seq(ev.seq)
								set_sheet_blocked_msg("")
							end,
						}),
						ui.View({
							style = {
								direction = "row",
								gap = ui.sm,
							},
							ui.Button({
								label = "Save note",
								variant = "filled",
								disabled = function(): boolean
									return not has_write() or write_blocked()
								end,
								style = { grow = 1, min_height = 48 },
								on_press = save_note_sheet,
							}),
							ui.Button({
								label = "Discard",
								variant = "outlined",
								style = { grow = 1, min_height = 48 },
								on_press = close_note_sheet,
							}),
						}),
					}),
				}),
			})
		end,
	})
end

return TrackerApp
