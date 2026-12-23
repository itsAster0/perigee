--!nocheck
-- Each case returns steps. A step is a function that runs in its own turn, or a number of
-- milliseconds to let pass. `crates/perigee-luau/tests/queue.rs` runs them.

local ui = require("@perigee/std")
local queue = require("@perigee/queue")

local cases = {}

local function same(found, expected)
	local a = if type(found) == "table" then table.concat(found, " ") else tostring(found)
	local b = if type(expected) == "table" then table.concat(expected, " ") else tostring(expected)
	assert(a == b, `found {a}, expected {b}`)
end

local function fails(fn, words)
	local ok, failure = pcall(fn)
	assert(not ok, "it should fail")
	assert(failure.message:find(words, 1, true), failure.message)
end

local function config(changes)
	local all = {
		weights = {
			sources = { screen = 100, sync = 60, sweep = 40, history = 20, background = 0 },
			tags = { user = 2000, shown = 300 },
			waiter = 20, age_per_s = 1, age_max = 600,
		},
		lanes = { start = 1, min = 1, max = 1 },
		protected = { "user", "shown" },
	}
	for name, value in changes or {} do
		all[name] = value
	end
	return all
end

-- A queue that writes down what happens, and work that takes some time or fails.
local function rig(changes)
	local q = queue.create(config(changes))
	local log, calls = {}, {}
	q.on_event(function(event)
		local what = if event.kind == "lanes" then `{event.from}>{event.to}` else event.run.key
		table.insert(log, `{event.kind}:{what}`)
	end)
	local r = { q = q, log = log, calls = calls }
	function r.run(key, ms, options)
		local work = table.clone(options or {})
		work.key = key
		work.source = work.source or "screen"
		local code = work.code
		work.code = nil
		work.work = function()
			table.insert(calls, key)
			if ms and ms > 0 then
				ui.await(ui.sleep(ms))
			end
			if code then
				error({ code = code, detail = "mine" }, 0)
			end
			return `{key} done`
		end
		return q.run(work)
	end
	-- Waits for a run and writes down its result.
	function r.wait(key, ms, options)
		return ui.spawn(function()
			local ok, result = pcall(function()
				return ui.await(r.run(key, ms, options))
			end)
			table.insert(log, if ok then result else `{key} {result.code}`)
		end)
	end
	function r.waiting()
		local keys = {}
		for _, run in q.inspect().waiting do
			table.insert(keys, run.key)
		end
		return keys
	end
	function r.take()
		local taken = table.clone(log)
		table.clear(log)
		return taken
	end
	return r
end

function cases.runs_one_after_another_and_returns_results()
	local r = rig()
	return {
		function()
			r.wait("a", 100)
			r.wait("b", 100)
			same(r.take(), { "started:a", "queued:b" })
			same(r.calls, { "a" })
		end,
		100,
		function()
			same(r.take(), { "succeeded:a", "a done", "started:b" })
			same(r.calls, { "a", "b" })
		end,
		100,
		function()
			same(r.take(), { "succeeded:b", "b done" })
			same(#r.q.inspect().running, 0)
		end,
	}
end

function cases.scores_order_the_waiting_runs()
	local r = rig()
	return {
		function()
			r.run("busy", 1000)
			for _, source in { "background", "history", "sweep", "sync", "screen" } do
				r.run(source, 0, { source = source })
			end
			same(r.waiting(), { "screen", "sync", "sweep", "history", "background" })
			r.run("given", 0, { weight = 70 })
			r.run("asked", 0, { source = "background", tags = { "user" } })
			same(r.waiting(), {
				"asked", "screen", "given", "sync", "sweep", "history", "background",
			})
			local asked = r.q.inspect().waiting[1]
			same({ asked.score, asked.base, asked.from_tags, asked.from_waiters, asked.from_age },
				{ 2020, 0, 2000, 20, 0 })
			assert(asked.protected and asked.tags[1] == "user")
		end,
		1000,
		-- Each finishes at once and hands its lane to the next best.
		function()
			same(r.calls, {
				"busy", "asked", "screen", "given", "sync", "sweep", "history", "background",
			})
		end,
	}
end

function cases.equal_scores_start_the_oldest_then_the_first()
	local r = rig({ weights = { sources = { screen = 0 }, tags = { shown = 0 } }, protected = {} })
	return {
		function()
			r.run("busy", 5000)
			r.run("old", 0)
		end,
		400,
		function()
			r.run("b", 0)
			r.run("a", 0)
			same(r.waiting(), { "old", "b", "a" })
		end,
	}
end

function cases.age_passes_other_automatic_work_but_never_the_users()
	local r = rig()
	return {
		function()
			r.run("busy", 1e9)
			r.run("old", 0, { source = "background" })
		end,
		150000,
		function()
			r.run("fresh", 0)
			same(r.waiting(), { "old", "fresh" })
			same(r.q.inspect().waiting[1].from_age, 150)
		end,
		10000000,
		function()
			same(r.q.inspect().waiting[1].from_age, 600)
			r.run("asked", 0, { source = "background", tags = { "user" } })
			same(r.waiting()[1], "asked")
		end,
	}
end

function cases.one_run_per_key_and_joining_only_raises()
	local r = rig()
	local leaving
	return {
		function()
			r.run("busy", 1000)
			r.wait("x", 100, { source = "sweep" })
			r.run("screen", 0)
			leaving = r.wait("x", 100, { source = "history" })
			local x = r.q.inspect().waiting[2]
			same({ x.key, x.source, x.waiters, x.score }, { "x", "sweep", 2, 80 })
			r.wait("x", 100, { source = "screen", tags = { "user" } })
			x = r.q.inspect().waiting[1]
			same({ x.key, x.source, x.waiters, x.score }, { "x", "screen", 3, 2160 })
			leaving.cancel()
			same(r.q.inspect().waiting[1].waiters, 2)
			r.take()
		end,
		1100,
		function()
			same(r.calls, { "busy", "x", "screen" })
			same(r.take(), {
				"succeeded:busy", "started:x", "succeeded:x", "x done", "x done", "started:screen",
				"succeeded:screen",
			})
		end,
	}
end

function cases.a_run_goes_on_when_every_caller_left()
	local r = rig()
	local open, set_open = ui.signal(true)
	return {
		screen = ui.Show({
			when = open,
			render = function()
				r.wait("a", 100)
				return ui.View({})
			end,
		}),
		function()
			same(r.q.inspect().running[1].waiters, 1)
			set_open(false)
		end,
		function()
			same(r.q.inspect().running[1].waiters, 0)
			r.take()
		end,
		100,
		function()
			same(r.take(), { "succeeded:a" })
			assert(r.q.succeeded_within("a", 0))
		end,
	}
end

function cases.marks_count_and_end_with_their_scope()
	local r = rig()
	local open, set_open = ui.signal(false)
	local release
	return {
		screen = ui.Show({
			when = open,
			render = function()
				r.q.mark("inbox", "shown")
				return ui.View({})
			end,
		}),
		function()
			r.run("busy", 1e6)
			r.run("other", 0)
			r.run("inbox/1", 0, { group = "inbox", source = "sweep" })
			same(r.waiting(), { "other", "inbox/1" })
			release = r.q.mark("inbox", "shown")
			set_open(true)
		end,
		function()
			same(r.waiting(), { "inbox/1", "other" })
			-- Two screens show it. Both count once.
			same(r.q.inspect().waiting[1].from_tags, 300)
			release()
			release()
			same(r.waiting()[1], "inbox/1")
			set_open(false)
		end,
		function()
			same(r.waiting(), { "other", "inbox/1" })
			r.q.mark("inbox", "user")
			same(r.q.inspect().waiting[1].from_tags, 2000)
		end,
	}
end

function cases.old_runs_are_dropped_unless_protected()
	local r = rig({ drop_after_ms = 1000 })
	local release
	return {
		function()
			release = r.q.mark("shown", "shown")
			r.run("busy", 1e6)
			r.wait("auto", 0, { source = "sweep" })
			r.run("asked", 0, { tags = { "user" } })
			r.run("kept", 0, { protect = true })
			r.wait("seen", 0, { group = "shown" })
			r.take()
		end,
		1000,
		function() same(r.take(), {}) end,
		1,
		-- Nothing else happened. The queue woke up by itself.
		function()
			same(r.take(), { "dropped:auto", "auto dropped" })
			same(r.waiting(), { "asked", "seen", "kept" })
			release()
			-- An effect that runs again turns its mark off and on.
			release = r.q.mark("shown", "shown")
		end,
		5000,
		function()
			same(r.take(), {})
			release()
		end,
		1,
		function()
			same(r.take(), { "dropped:seen", "seen dropped" })
			same(r.calls, { "busy" })
			assert(not r.q.succeeded_within("seen", 1e9))
		end,
	}
end

function cases.failures_reach_every_caller_as_they_are()
	local r = rig({ lanes = { start = 8, min = 1, max = 8 } })
	local got
	return {
		function()
			ui.spawn(function()
				local _, err = pcall(function()
					return ui.await(r.run("a", 10, { code = "mine" }))
				end)
				got = err
			end)
			r.wait("a", 10)
			ui.spawn(function()
				local ok, err = pcall(function()
					return ui.await(r.q.run({ key = "b", work = function() error("plain", 0) end }))
				end)
				assert(not ok)
				same(err, "plain")
			end)
			r.take()
		end,
		10,
		function()
			same({ got.code, got.detail }, { "mine", "mine" })
			same(r.take(), { "failed:a", "a mine" })
			-- Not a network failure.
			same(r.q.lanes(), 8)
		end,
	}
end

function cases.lanes_halve_and_recover_one_by_one()
	local r = rig({ lanes = { start = 10, min = 2, max = 13, slow_ms = 4000, recent = 3 } })
	local q = r.q
	return {
		function()
			same(q.lanes(), 10)
			r.run("a", 0, { code = "unavailable" })
			same(q.lanes(), 5)
			r.run("a", 0, { code = "deadline" })
			r.run("a", 0, { code = "unavailable" })
			same(q.lanes(), 2)
			r.run("a", 0, { code = "denied" })
			same(q.lanes(), 2)
			r.take()
			r.run("a", 0)
			same(r.take(), { "started:a", "succeeded:a", "lanes:2>3" })
			-- A run without a lane says nothing about the connection.
			r.run("all", 0, { lane = false })
			r.run("all", 0, { lane = false, code = "unavailable" })
			same(q.lanes(), 3)
			for _ = 1, 20 do
				r.run("a", 0)
			end
			same(q.lanes(), 13)
			r.run("slow", 4001)
			r.run("quick", 4000)
			assert(not q.slow())
		end,
		4001,
		function()
			-- `quick` ended first, at the most. Then `slow` halved it.
			same(q.lanes(), 6)
			same(q.inspect().recent_ms, { 0, 4000, 4001 })
			assert(not q.slow())
			r.run("slow", 5000)
		end,
		5000,
		function()
			same(q.lanes(), 3)
			assert(q.slow())
			q.cancel_all()
			same(q.lanes(), 10)
			assert(not q.slow(), "what was slow before doesn't count")
			same(#q.inspect().recent_ms, 0)
		end,
	}
end

function cases.runs_without_a_lane_start_at_once()
	local r = rig()
	return {
		function()
			r.run("busy", 100)
			-- Its parts take lanes.
			ui.spawn(function()
				ui.await(r.q.run({
					key = "all",
					lane = false,
					work = function()
						for _, key in { "one", "two" } do
							ui.await(r.run(key, 10))
						end
					end,
				}))
				table.insert(r.log, "all done")
			end)
			same(r.take(), { "started:busy", "started:all", "queued:one" })
		end,
		120,
		function()
			same(r.calls, { "busy", "one", "two" })
			same(r.take()[7], "all done")
		end,
	}
end

function cases.remembers_what_succeeded()
	local r = rig({ remember = 4 })
	return {
		function()
			r.run("a", 0)
			r.run("bad", 0, { code = "denied" })
		end,
		500,
		function()
			assert(r.q.succeeded_within("a", 500) and not r.q.succeeded_within("a", 499))
			assert(not r.q.succeeded_within("bad", 1e9))
			-- A later failure doesn't undo it.
			r.run("a", 0, { code = "denied" })
			assert(r.q.succeeded_within("a", 500))
		end,
		1,
		function()
			for at = 1, 4 do
				r.run(at, 0)
			end
			assert(not r.q.succeeded_within("a", 1e9), "the oldest is forgotten")
			assert(r.q.succeeded_within(4, 0))
		end,
	}
end

function cases.never_forgets_the_newest_success()
	local steps = {}
	for remember = 1, 8 do
		table.insert(steps, function()
			local r = rig({ remember = remember })
			for at = 1, 20 do
				r.run(at, 0)
				assert(r.q.succeeded_within(at, 0), `{remember} forgot {at}`)
			end
			assert(not r.q.succeeded_within(1, 1e9))
		end)
	end
	table.insert(steps, function()
		local r = rig({ remember = 0 })
		r.run("a", 0)
		assert(not r.q.succeeded_within("a", 1e9))
	end)
	return steps
end

-- What a run waits for may end without a result. That closes the run's task.
function cases.a_run_ends_when_what_it_waits_for_is_cancelled()
	local r = rig()
	local request
	return {
		function()
			ui.spawn(function()
				local _, failure = pcall(function()
					return ui.await(r.q.run({
						key = "a",
						work = function()
							request = ui.sleep(1e6)
							ui.await(request)
							return nil
						end,
					}))
				end)
				table.insert(r.log, `a {failure.code}`)
			end)
			r.wait("next", 0)
			same(r.take(), { "started:a", "queued:next" })
			request.cancel()
			same(r.take(), {
				"failed:a", "a cancelled", "started:next", "succeeded:next", "next done",
			})
			same(#r.q.inspect().running, 0)
		end,
	}
end

function cases.cancel_all_stops_everything_and_starts_over()
	local r = rig({ lanes = { start = 2, min = 1, max = 9 } })
	return {
		function()
			r.run("done", 0)
			same(r.q.lanes(), 3)
			r.wait("a", 100)
			r.wait("b", 100)
			r.wait("c", 100)
			r.wait("d", 0)
			r.take()
			r.q.cancel_all()
			same(r.take(), {
				"cancelled:a", "a cancelled", "cancelled:b", "b cancelled", "cancelled:c",
				"c cancelled", "cancelled:d", "d cancelled", "lanes:3>2",
			})
			assert(not r.q.succeeded_within("done", 1e9))
			r.wait("a", 200)
		end,
		-- The old run of `a` would have ended by now.
		100,
		function()
			same(r.take(), { "started:a" })
			same(#r.q.inspect().running, 1)
		end,
		100,
		function() same(r.take(), { "succeeded:a", "lanes:2>3", "a done" }) end,
	}
end

function cases.work_may_cancel_its_own_queue()
	local r = rig()
	local went_on = false
	return {
		function()
			r.q.run({
				key = "sign out",
				work = function()
					r.q.cancel_all()
					ui.await(ui.sleep(1))
					went_on = true
				end,
			})
			r.wait("next", 0)
			same(r.take()[5], "next done")
		end,
		10,
		function() assert(not went_on) end,
	}
end

function cases.every_number_can_change_while_it_runs()
	local r = rig()
	local seen = {}
	ui.effect(function()
		table.insert(seen, `{r.q.lanes()}/{r.q.config().weights.waiter}`)
	end)
	return {
		function()
			r.run("busy", 1e6)
			r.run("auto", 0)
			r.run("asked", 0, { source = "history" })
			r.q.configure({
				weights = { sources = { history = 500 }, waiter = 50, age_max = 5, age_per_s = 1 },
			})
			same(r.waiting(), { "asked", "auto" })
			local kept = r.q.config()
			same({ kept.weights.sources.screen, kept.weights.tags.user, kept.lanes.max }, { 100, 2000, 1 })
			assert(table.isfrozen(kept.weights.sources) and table.isfrozen(kept.lanes.shrink_on))
		end,
		9000,
		function()
			same(r.q.inspect().waiting[1].from_age, 5)
			r.q.configure({ drop_after_ms = 9000, protected = { "user" } })
			same(#r.waiting(), 2)
		end,
		1,
		function()
			same(#r.waiting(), 0)
			-- The most wins until the least follows.
			r.q.configure({ lanes = { start = 4 } })
			same(r.q.lanes(), 1)
			r.q.configure({ lanes = { max = 6 } })
			r.q.configure({ lanes = { start = 5 } })
			same(r.q.lanes(), 5)
			r.q.configure({ lanes = { min = 6 } })
			same(r.q.lanes(), 6)
		end,
		function()
			same(seen[1], "1/20")
			same(seen[#seen], "6/50")
		end,
	}
end

function cases.mistakes_are_named()
	local r = rig({ max_waiting = 1 })
	local q = r.q
	local work = function() end
	return {
		function()
			fails(function() q.run({ key = "a", work = work, sorce = "x" }) end, "no field sorce")
			fails(function() q.run({ key = "a", work = work, source = "scren" }) end, `"scren" isn't in`)
			fails(function() q.run({ key = "a", work = work, tags = { "usr" } }) end, `"usr" is in neither`)
			fails(function() q.mark("a", "usr") end, `"usr" is in neither`)
			fails(function() q.run({ key = {}, work = work }) end, "key must be")
			fails(function() q.run({ key = "a" }) end, "work must be a function")
			fails(function() q.configure({ lanes = { stat = 1 } }) end, "no lanes.stat")
			fails(function() q.configure({ lanes = { max = 0 } }) end, "lanes.max must be at least 1")
			fails(function() q.configure({ weights = { waiter = 0 / 0 } }) end, "finite number")
			-- Nothing changes if a part of it is wrong.
			fails(function() q.configure({ drop_after_ms = 5, max_waiting = 1.5 }) end, "whole number")
			same(q.config().drop_after_ms, 0)
			r.run("busy", 10)
			r.run("one", 0)
			fails(function() r.run("two", 0) end, "1 runs are waiting already")
			-- Joining and runs without a lane need no room.
			r.run("one", 0)
			r.run("free", 0, { lane = false })
		end,
	}
end

function cases.many_instant_runs_need_no_deep_stack()
	local r = rig({ max_waiting = 2000 })
	return {
		function()
			r.run("busy", 10)
			for at = 1, 900 do
				r.run(at, 0)
			end
		end,
		10,
		function()
			same(#r.calls, 901)
			same(r.calls[901], 900)
		end,
	}
end

function cases.the_queue_ends_with_its_scope()
	local open, set_open = ui.signal(true)
	local q, result
	local worked = false
	return {
		screen = ui.Show({
			when = open,
			render = function()
				q = queue.create(config({ drop_after_ms = 50 }))
				return ui.View({})
			end,
		}),
		function()
			ui.spawn(function()
				local ok, err = pcall(function()
					return ui.await(q.run({
						key = "a",
						work = function()
							ui.await(ui.sleep(10))
							worked = true
						end,
					}))
				end)
				result = `{ok} {err.code}`
			end)
			q.run({ key = "b", work = function() worked = true end })
			set_open(false)
		end,
		100,
		function()
			same(result, "false cancelled")
			assert(not worked)
			fails(function() q.run({ key = "c", work = function() end }) end, "has ended")
		end,
	}
end

return cases
