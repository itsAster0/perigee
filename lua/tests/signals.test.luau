--!nocheck
-- Each case returns steps. The first part runs during setup and each step in its own turn, so
-- effects settle in between. `crates/perigee-luau/tests/std.rs` runs them.

local ui = require("@perigee/std")
local signal, computed, effect = ui.signal, ui.computed, ui.effect

local cases = {}

local function fails(fn, words)
	local ok, failure = pcall(fn)
	assert(not ok, "it should fail")
	local message = if type(failure) == "table" then failure.message else tostring(failure)
	assert(message:find(words, 1, true), message)
end

local function same(found, expected)
	local a, b = table.concat(found, " "), table.concat(expected, " ")
	assert(a == b, `found {a}, expected {b}`)
end

function cases.setters_take_exactly_one_value()
	local selected, set = signal(nil)
	return {
		function()
			set("a")
			assert(selected() == "a")
			fails(function() set() end, "received 0")
			fails(function() set("b", "c") end, "received 2")
			assert(selected() == "a", "nothing changed")
			set(nil)
			assert(selected() == nil)
		end,
	}
end

function cases.raw_equality_skips_same_table()
	local inner = { n = 1 }
	local old = { inner = inner, other = {} }
	local state, set = signal(old)
	local runs = 0
	effect(function()
		state()
		runs += 1
	end)
	return {
		function() set(old) end,
		function()
			assert(runs == 1)
			local changed = table.clone(old)
			changed.inner = { n = 2 }
			set(changed)
		end,
		function()
			assert(runs == 2)
			assert(old.inner.n == 1 and state().inner.n == 2 and state().other == old.other)
		end,
	}
end

function cases.diamond_updates_once()
	local n, set = signal(1)
	local seen = {}
	local double = computed(function() return n() * 2 end)
	local triple = computed(function() return n() * 3 end)
	effect(function() table.insert(seen, double() + triple()) end)
	return {
		function() set(2) end,
		function() same(seen, { 5, 10 }) end,
	}
end

function cases.unchanged_computed_skips_effect()
	local n, set = signal(1)
	local runs, derived = 0, 0
	local big = computed(function()
		derived += 1
		return n() > 10
	end)
	effect(function()
		big()
		runs += 1
	end)
	return {
		function() set(2) end,
		function()
			assert(runs == 1 and derived == 2)
			set(11)
		end,
		function() assert(runs == 2 and derived == 3) end,
	}
end

function cases.computed_is_lazy_and_cached()
	local n, set = signal(1)
	local runs = 0
	local value = computed(function()
		runs += 1
		return n()
	end)
	return {
		function()
			assert(runs == 0)
			assert(value() == 1 and value() == 1 and runs == 1)
			set(2)
			set(3)
			assert(runs == 1)
			assert(value() == 3 and runs == 2)
		end,
	}
end

function cases.branch_unlinks_old_reads()
	local left, pick = signal(true)
	local a, set_a = signal("a")
	local b, set_b = signal("b")
	local seen = {}
	effect(function() table.insert(seen, if left() then a() else b()) end)
	return {
		function() set_b("b2") end,
		function() pick(false) end,
		function() set_a("a2") end,
		function() set_b("b3") end,
		function() same(seen, { "a", "b2", "b3" }) end,
	}
end

function cases.nested_batch_reads_fresh_values()
	local n, set = signal(0)
	local double = computed(function() return n() * 2 end)
	local seen = {}
	effect(function() table.insert(seen, n()) end)
	return {
		function()
			ui.batch(function()
				set(1)
				ui.batch(function()
					set(2)
					assert(n() == 2 and double() == 4)
				end)
				assert(#seen == 1, "still waiting")
			end)
		end,
		function() same(seen, { 0, 2 }) end,
	}
end

function cases.initial_effect_waits_for_outer_batch()
	local n, set = signal(0)
	local seen = {}
	ui.batch(function()
		effect(function() table.insert(seen, n()) end)
		set(1)
		assert(#seen == 0)
	end)
	return {
		function() same(seen, { 1 }) end,
	}
end

function cases.failed_batch_keeps_writes()
	local n, set = signal(0)
	local seen = {}
	effect(function() table.insert(seen, n()) end)
	return {
		function()
			fails(function()
				ui.batch(function()
					set(1)
					error("later")
				end)
			end, "later")
			assert(n() == 1)
			set(2)
		end,
		function() same(seen, { 0, 2 }) end,
	}
end

function cases.computed_rejects_changes()
	local n, set = signal(0)
	local write = computed(function() set(1) end)
	local hidden = computed(function()
		ui.untrack(function() set(1) end)
	end)
	local nested = computed(function() effect(function() end) end)
	local cleanup = computed(function() ui.on_cleanup(function() end) end)
	return {
		function()
			fails(write, "can't change a signal")
			fails(hidden, "can't change a signal")
			fails(nested, "can't be used in a getter or computed")
			fails(cleanup, "can't be used in a getter or computed")
			assert(n() == 0)
		end,
	}
end

function cases.recursive_read_fails()
	local value
	value = computed(function() return value() end)
	local a, b
	a = computed(function() return b() end)
	b = computed(function() return a() end)
	return {
		function()
			fails(value, "reads itself")
			fails(a, "reads itself")
		end,
	}
end

function cases.failed_computed_reaches_every_reader_and_recovers()
	local n, set = signal(2)
	local runs = 0
	local value = computed(function()
		runs += 1
		if n() == 2 then error(nil) end
		return n()
	end)
	return {
		function()
			local ok_a, a = pcall(value)
			local ok_b, b = pcall(value)
			assert(not ok_a and not ok_b and a == b and runs == 1)
			set(3)
			assert(value() == 3)
		end,
	}
end

function cases.nil_and_false_are_results()
	local n, set = signal(0)
	local none = computed(function()
		n()
		return nil
	end)
	local no = computed(function()
		n()
		return false
	end)
	local runs = 0
	effect(function()
		assert(none() == nil and no() == false)
		runs += 1
	end)
	return {
		function() set(1) end,
		function() assert(runs == 1) end,
	}
end

function cases.untrack_reads_without_following()
	local n, set = signal(0)
	local runs = 0
	local cleaned = 0
	effect(function()
		runs += 1
		ui.untrack(function()
			n()
			-- The owner is still the effect.
			ui.on_cleanup(function() cleaned += 1 end)
		end)
	end)
	return {
		function() set(1) end,
		function() assert(runs == 1 and cleaned == 0) end,
	}
end

function cases.yield_cannot_leak_tracking_or_batch_depth()
	local n, set = signal(0)
	local runs = 0
	local value = computed(function()
		coroutine.yield()
		return n()
	end)
	effect(function()
		n()
		runs += 1
	end)
	return {
		function()
			for _, scoped in { ui.batch, ui.untrack } do
				local thread = coroutine.create(function()
					fails(function() scoped(coroutine.yield) end, "can't yield here")
					return "done"
				end)
				local ok, result = coroutine.resume(thread)
				assert(ok and result == "done", "it ran to the end")
			end
			coroutine.wrap(function() fails(value, "can't yield here") end)()
			fails(value, "yield")
			fails(coroutine.yield, "yield")
			set(1)
		end,
		function() assert(runs == 2, "nothing is stuck") end,
	}
end

function cases.effects_run_in_the_order_they_were_made()
	local n, set = signal(0)
	local seen = {}
	for name = 1, 5 do
		effect(function()
			n()
			table.insert(seen, name)
		end)
	end
	return {
		function()
			table.clear(seen)
			set(1)
		end,
		function() same(seen, { 1, 2, 3, 4, 5 }) end,
	}
end

function cases.cleanup_once_before_rerun_and_on_dispose()
	local n, set = signal(0)
	local shown, show = signal(true)
	local seen = {}
	local screen = ui.Show({
		when = shown,
		render = function()
			effect(function()
				local now = n()
				table.insert(seen, `run{now}`)
				ui.on_cleanup(function() table.insert(seen, `first{now}`) end)
				ui.on_cleanup(function() table.insert(seen, `last{now}`) end)
				effect(function()
					ui.on_cleanup(function() table.insert(seen, `child{now}`) end)
				end)
				-- Its own branch goes away in the same turn.
				if now == 2 then show(false) end
			end)
			return ui.View({})
		end,
	})
	return {
		screen = screen,
		function()
			same(seen, { "run0" })
			set(1)
		end,
		function()
			same(seen, { "run0", "child0", "last0", "first0", "run1" })
			table.clear(seen)
			set(2)
		end,
		function()
			-- The inner effect of the last run was gone before its turn came.
			same(seen, { "child1", "last1", "first1", "run2", "last2", "first2" })
			set(3)
		end,
		function() assert(#seen == 6) end,
	}
end

function cases.effects_that_settle_are_not_loops()
	local n, set = signal(0)
	effect(function()
		if n() < 50 then set(n() + 1) end
	end)
	return {
		function() assert(n() == 50) end,
	}
end

function cases.handlers_own_nothing()
	return {
		function()
			fails(function() effect(function() end) end, "needs a component")
			fails(function() ui.on_cleanup(function() end) end, "needs a component")
			fails(function() ui.View({}) end, "needs a component")
		end,
	}
end

function cases.closed_computed_never_returns_stale_cached_value()
	local n, set_n = signal(1)
	local shown, set_shown = signal(true)
	local leaked = nil
	local runs = 0
	local screen = ui.Show({
		when = shown,
		render = function()
			leaked = computed(function()
				runs += 1
				return n() * 10
			end)
			assert(leaked() == 10 and leaked() == 10 and runs == 1)
			return ui.View({})
		end,
	})
	local observe, set_observe = signal(false)
	local seen = {}
	effect(function()
		if observe() and leaked then
			table.insert(seen, leaked())
		end
	end)
	return {
		screen = screen,
		function()
			set_shown(false)
		end,
		function()
			set_n(2)
			-- Reading a closed computed must recompute fresh rather than returning cached 10.
			assert(leaked() == 20, `expected 20, got {leaked()}`)
			set_n(3)
			assert(leaked() == 30, `expected 30, got {leaked()}`)
			set_observe(true)
		end,
		function()
			same(seen, { 30 })
			-- Live effect reading a closed computed must still update when underlying signal changes.
			set_n(4)
		end,
		function()
			same(seen, { 30, 40 })
		end,
	}
end

function cases.unscoped_computed_caches_and_releases_subscriptions()
	local n, set_n = signal(1)
	local shown, set_shown = signal(false)
	local runs = 0
	local outer_runs = 0
	local unscoped = nil
	local chained = nil
	local seen = {}
	local screen = ui.Show({
		when = shown,
		render = function()
			effect(function()
				if chained then
					table.insert(seen, chained())
				end
			end)
			return ui.View({})
		end,
	})
	return {
		screen = screen,
		function()
			-- Created inside an event handler where `now.scope == nil`.
			unscoped = computed(function()
				runs += 1
				return n() * 2
			end)
			chained = computed(function()
				outer_runs += 1
				return unscoped() + 1
			end)
			assert(runs == 0 and outer_runs == 0)
			assert(chained() == 3 and chained() == 3)
			assert(runs == 1 and outer_runs == 1)
			set_n(2)
			assert(runs == 1 and outer_runs == 1)
			assert(chained() == 5 and runs == 2 and outer_runs == 2)
			set_shown(true)
		end,
		function()
			same(seen, { 5 })
			assert(runs == 2 and outer_runs == 2)
			set_n(3)
		end,
		function()
			same(seen, { 5, 7 })
			assert(runs == 3 and outer_runs == 3)
			set_shown(false)
		end,
		function()
			-- While unobserved, updates to `n` must not compute anything.
			set_n(4)
			set_n(5)
			assert(runs == 3 and outer_runs == 3)
			set_shown(true)
		end,
		function()
			same(seen, { 5, 7, 11 })
			assert(runs == 4 and outer_runs == 4)
			set_n(6)
		end,
		function()
			same(seen, { 5, 7, 11, 13 })
		end,
	}
end

return cases
