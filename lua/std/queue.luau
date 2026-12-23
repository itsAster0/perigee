--!strict
-- A priority queue for work that a pack starts, such as requests. It knows no names of its own:
-- sources, tags and groups come from the pack. Loaded only when a pack imports it.

local host = require("@perigee/ui")
local owner = require("@perigee/owner")
local signals = require("@perigee/signals")
local tasks = require("@perigee/tasks")

export type Weights = {
	-- What a run starts from, by the name of its source.
	read sources: { [string]: number },
	-- Added once for each tag that is on the run or on its group.
	read tags: { [string]: number },
	-- Added for each caller that waits for the run.
	read waiter: number,
	-- Added for each full second a run waited, up to `age_max`.
	read age_per_s: number,
	read age_max: number,
}

export type Lanes = {
	-- How many runs may work at once: at first, at least and at most. The most wins if they cross.
	read start: number,
	read min: number,
	read max: number,
	-- A success that took longer halves the lanes. Any other success adds one.
	read slow_ms: number,
	-- How many of the last successes decide `slow()`.
	read recent: number,
	-- Failures with one of these codes halve the lanes too.
	read shrink_on: { string },
}

export type Config = {
	read weights: Weights,
	read lanes: Lanes,
	-- Drops a run that waited longer. 0 never does.
	read drop_after_ms: number,
	-- A run is never dropped while it or its group has one of these tags.
	read protected: { string },
	-- How many runs may wait. One more fails with `limit`.
	read max_waiting: number,
	-- How many keys `succeeded_within` remembers.
	read remember: number,
}

-- What to change. Named weights are added or replaced one by one, lists as a whole.
export type Changes = {
	read weights: {
		read sources: { [string]: number }?,
		read tags: { [string]: number }?,
		read waiter: number?,
		read age_per_s: number?,
		read age_max: number?,
	}?,
	read lanes: {
		read start: number?,
		read min: number?,
		read max: number?,
		read slow_ms: number?,
		read recent: number?,
		read shrink_on: { string }?,
	}?,
	read drop_after_ms: number?,
	read protected: { string }?,
	read max_waiting: number?,
	read remember: number?,
}

export type Key = string | number

export type Work<T> = {
	-- One run per key. Another caller with the same key joins it.
	read key: Key,
	-- The type checker asks work without a result to end with `return nil`.
	read work: () -> T,
	read group: string?,
	read source: string?,
	-- Used instead of the weight of the source.
	read weight: number?,
	read tags: { string }?,
	-- Never drop this run.
	read protect: boolean?,
	-- False starts it at once without taking a lane.
	read lane: boolean?,
}

export type Entry = {
	read key: Key,
	read group: string?,
	read source: string?,
	-- Tags of the run and those that are on for its group.
	read tags: { string },
	read waiters: number,
	read lane: boolean,
	read protected: boolean,
	read waited_ms: number,
	read ran_ms: number,
	read score: number,
	-- What the score is made of.
	read base: number,
	read from_tags: number,
	read from_waiters: number,
	read from_age: number,
}

export type Snapshot = {
	read lanes: number,
	read slow: boolean,
	read recent_ms: { number },
	-- Oldest first.
	read running: { Entry },
	-- In the order they would start now.
	read waiting: { Entry },
}

export type RunEvent = "queued" | "started" | "succeeded" | "failed" | "dropped" | "cancelled"

export type Event = {
	read kind: RunEvent,
	read run: Entry,
	read code: string?,
} | {
	read kind: "lanes",
	read from: number,
	read to: number,
}

export type Queue = {
	-- Fails with what `work` threw, or with the code `dropped`, `cancelled` or `limit`.
	read run: <T>(work: Work<T>) -> tasks.Pending<T>,
	-- Turns a tag on for a group until the scope ends or the result is called.
	read mark: (group: string, tag: string) -> () -> (),
	read succeeded_within: (key: Key, ms: number) -> boolean,
	-- Stops every run, forgets what succeeded and how long it took, and starts from `lanes.start`
	-- again.
	read cancel_all: () -> (),
	read configure: (changes: Changes) -> (),
	-- These follow changes when they are read in a getter, computed or effect.
	read config: () -> Config,
	read lanes: () -> number,
	read slow: () -> boolean,
	read inspect: () -> Snapshot,
	-- Returns a function that stops it. It also stops when the scope ends.
	read on_event: (listener: (Event) -> ()) -> () -> (),
}

type Set = { [string]: true }

type Caller = { settle: (boolean, any, boolean?) -> () }

type Run = {
	id: number,
	key: Key,
	work: () -> any,
	group: string?,
	source: string?,
	weight: number?,
	tags: Set,
	protect: boolean,
	lane: boolean,
	state: "waiting" | "running" | "over",
	callers: { [Caller]: true },
	waiters: number,
	at: number,
	started: number,
	task: tasks.TaskHandle?,
	score: number,
}

local DEFAULTS: Config = table.freeze({
	weights = table.freeze({
		sources = table.freeze({}) :: { [string]: number },
		tags = table.freeze({}) :: { [string]: number },
		waiter = 0,
		age_per_s = 0,
		age_max = 0,
	}),
	lanes = table.freeze({
		start = 4,
		min = 1,
		max = 16,
		slow_ms = 4000,
		recent = 3,
		-- What the HTTP plugin fails with when the network does.
		shrink_on = table.freeze({ "unavailable", "deadline" }),
	}),
	drop_after_ms = 0,
	protected = table.freeze({}) :: { string },
	max_waiting = 1000,
	remember = 1000,
})

-- Checks

local function bad(message: string): never
	return owner.raise("invalid_argument", message)
end

local function check_number(name: string, value: any, least: number?, whole: boolean?): number
	if type(value) ~= "number" or value ~= value or math.abs(value) == math.huge then
		bad(`{name} must be a finite number, received {type(value)}`)
	elseif least and value < least then
		bad(`{name} must be at least {least}`)
	elseif whole and math.floor(value) ~= value then
		bad(`{name} must be a whole number`)
	end
	return value
end

local function check_name(name: string, value: any): string
	if type(value) ~= "string" or value == "" then
		bad(`{name} must be a name, received {type(value)}`)
	end
	return value
end

local function check_key(value: any): Key
	if (type(value) ~= "string" and type(value) ~= "number") or value ~= value then
		bad(`key must be a string or number, received {type(value)}`)
	end
	return value
end

local function check_table(name: string, value: any): { [any]: any }
	if type(value) ~= "table" then
		bad(`{name} must be a table, received {type(value)}`)
	end
	return value
end

local function check_names(name: string, value: any): { string }
	local names = table.clone(check_table(name, value))
	for at, found in names do
		if type(at) ~= "number" then
			bad(`{name} must be a list of names`)
		end
		check_name(`{name}[{at}]`, found)
	end
	return table.freeze(names)
end

local LEAST: { [string]: { least: number?, whole: boolean? } } = {
	["weights.waiter"] = {},
	["weights.age_per_s"] = {},
	["weights.age_max"] = { least = 0 },
	["lanes.start"] = { least = 1, whole = true },
	["lanes.min"] = { least = 1, whole = true },
	["lanes.max"] = { least = 1, whole = true },
	["lanes.slow_ms"] = { least = 0 },
	["lanes.recent"] = { least = 1, whole = true },
	["drop_after_ms"] = { least = 0 },
	["max_waiting"] = { least = 1, whole = true },
	["remember"] = { least = 0, whole = true },
}

-- Returns a changed copy, or fails without changing anything.
local function merge(before: any, changes: any, path: string): any
	local after = table.clone(before)
	for name, value in check_table(if path == "" then "the config" else path, changes) do
		local full = if path == "" then tostring(name) else `{path}.{name}`
		local old = before[name]
		if path == "weights.sources" or path == "weights.tags" then
			check_name(`a name in {path}`, name)
			after[name] = check_number(full, value)
		elseif old == nil then
			bad(`the config has no {full}`)
		elseif LEAST[full] then
			after[name] = check_number(full, value, LEAST[full].least, LEAST[full].whole)
		elseif full == "protected" or full == "lanes.shrink_on" then
			after[name] = check_names(full, value)
		else
			after[name] = merge(old, value, full)
		end
	end
	return table.freeze(after)
end

local WORK_FIELDS: Set = {
	key = true,
	work = true,
	group = true,
	source = true,
	weight = true,
	tags = true,
	protect = true,
	lane = true,
}

local function before(a: Run, b: Run): boolean
	if a.score ~= b.score then
		return a.score > b.score
	elseif a.at ~= b.at then
		return a.at < b.at
	end
	return a.id < b.id
end

local function older(a: Run, b: Run): boolean
	return a.id < b.id
end

local function create(changes: Changes?): Queue
	local scope = owner.task_scope("queue.create")
	local config: Config = merge(DEFAULTS, changes or {}, "")
	local version, set_version = signals.signal(0)
	local closed = false

	-- Every run that isn't over, by key.
	local runs: { [Key]: Run } = {}
	-- Those that want a lane.
	local waiting: { Run } = {}
	local busy = 0
	local next_id = 1
	-- How often each tag was turned on, by group.
	local marks: { [string]: { [string]: number } } = {}
	-- `order` tells apart what ended in the same millisecond.
	local succeeded: { [Key]: { at: number, order: number } } = {}
	local next_order = 1
	local remembered = 0
	local recent: { number } = {}
	local limit_start = config.lanes.start
	local limit = math.min(math.max(limit_start, config.lanes.min), config.lanes.max)
	local timer: tasks.TaskHandle?
	local timer_due = 0
	local listeners: { [(Event) -> ()]: number } = {}

	-- Time

	-- The device's clock goes on while it sleeps, but the user can set it back. This one never
	-- goes back.
	local wall = host.wall_ms()
	local elapsed = 0
	local function time(): number
		local read = host.wall_ms()
		elapsed += math.max(0, read - wall)
		wall = read
		return elapsed
	end

	-- Calls into the pack wait here until the queue's own state is complete.
	local outbox: { () -> () } = {}
	local draining = false

	local function drain()
		if draining then
			return
		end
		draining = true
		local at = 1
		while at <= #outbox do
			local ok, failure = owner.run_in(nil, scope, nil, false, true, "task", outbox[at])
			at += 1
			if not ok and not scope.closed then
				scope.boundary.fail(failure)
			end
		end
		table.clear(outbox)
		draining = false
	end

	local function touch()
		set_version(signals.untrack(version) + 1)
	end

	-- Scores

	local function group_tags(run: Run): { [string]: number }?
		return if run.group then marks[run.group] else nil
	end

	local function has_tag(run: Run, tag: string): boolean
		local on = group_tags(run)
		return run.tags[tag] ~= nil or (on ~= nil and on[tag] ~= nil)
	end

	local function is_protected(run: Run): boolean
		if run.protect then
			return true
		end
		for _, tag in config.protected do
			if has_tag(run, tag) then
				return true
			end
		end
		return false
	end

	local function base_of(source: string?, weight: number?): number
		return weight or (if source then config.weights.sources[source] else nil) or 0
	end

	local function score(run: Run, now: number): (number, number, number, number, number)
		local weights = config.weights
		local base = base_of(run.source, run.weight)
		local from_tags = 0
		for tag in run.tags do
			from_tags += weights.tags[tag] or 0
		end
		local on = group_tags(run)
		if on then
			for tag in on do
				if not run.tags[tag] then
					from_tags += weights.tags[tag] or 0
				end
			end
		end
		local from_waiters = run.waiters * weights.waiter
		local waited = (if run.state == "waiting" then now else run.started) - run.at
		local from_age = math.min(math.floor(waited / 1000) * weights.age_per_s, weights.age_max)
		return base + from_tags + from_waiters + from_age, base, from_tags, from_waiters, from_age
	end

	local function entry(run: Run, now: number): Entry
		local total, base, from_tags, from_waiters, from_age = score(run, now)
		local tags = {}
		for tag in run.tags do
			table.insert(tags, tag)
		end
		for tag in group_tags(run) or {} do
			if not run.tags[tag] then
				table.insert(tags, tag)
			end
		end
		table.sort(tags)
		local is_waiting = run.state == "waiting"
		return table.freeze({
			key = run.key,
			group = run.group,
			source = run.source,
			tags = table.freeze(tags),
			waiters = run.waiters,
			lane = run.lane,
			protected = is_protected(run),
			waited_ms = (if is_waiting then now else run.started) - run.at,
			ran_ms = if is_waiting then 0 else now - run.started,
			score = total,
			base = base,
			from_tags = from_tags,
			from_waiters = from_waiters,
			from_age = from_age,
		})
	end

	local function in_order(now: number): { Run }
		local ordered = table.clone(waiting)
		for _, run in ordered do
			run.score = score(run, now)
		end
		table.sort(ordered, before)
		return ordered
	end

	-- Events

	local function tell(event: Event)
		table.freeze(event :: any)
		for listener in table.clone(listeners) do
			table.insert(outbox, function()
				if listeners[listener] then
					listener(event)
				end
			end)
		end
	end

	local function tell_run(kind: RunEvent, run: Run, now: number, code: string?)
		if next(listeners) then
			tell({ kind = kind, run = entry(run, now), code = code })
		end
	end

	-- Lanes

	local function set_limit(to: number)
		local lanes = config.lanes
		local clamped = math.min(math.max(to, lanes.min), lanes.max)
		if clamped ~= limit then
			tell({ kind = "lanes", from = limit, to = clamped })
			limit = clamped
		end
	end

	local function is_slow(): boolean
		local sorted = table.clone(recent)
		table.sort(sorted)
		local median = sorted[math.ceil(#sorted / 2)]
		return median ~= nil and median > config.lanes.slow_ms
	end

	-- Runs

	local advance: () -> ()

	local function forget_oldest()
		-- A quarter at a time, so a full memory isn't sorted for every run.
		local keys = {}
		for key in succeeded do
			table.insert(keys, key)
		end
		table.sort(keys, function(a, b)
			return succeeded[a].order > succeeded[b].order
		end)
		-- Rounded up, so the newest one stays however few are kept.
		local kept = math.ceil(config.remember * 0.75)
		for at = kept + 1, #keys do
			succeeded[keys[at]] = nil
		end
		remembered = math.min(#keys, kept)
	end

	-- Hands the result to every caller. The run is over before any of them continues.
	local function settle(run: Run, ok: boolean, result: any, raw: boolean)
		run.state = "over"
		if runs[run.key] == run then
			runs[run.key] = nil
		end
		local callers = run.callers
		run.callers = {}
		for caller in callers do
			table.insert(outbox, function()
				caller.settle(ok, result, raw)
			end)
		end
	end

	local function stop(run: Run, code: string, message: string)
		settle(run, false, owner.new_failure(code, "task", message, true), true)
	end

	local function finish(run: Run, ok: boolean, result: any)
		if run.state ~= "running" then
			return
		end
		local now = time()
		local took = now - run.started
		local code: string? = nil
		local lanes = limit
		if run.lane then
			busy -= 1
		end
		if ok then
			if succeeded[run.key] == nil then
				remembered += 1
			end
			succeeded[run.key] = { at = now, order = next_order }
			next_order += 1
			if remembered > config.remember then
				forget_oldest()
			end
			if run.lane then
				table.insert(recent, took)
				while #recent > config.lanes.recent do
					table.remove(recent, 1)
				end
				lanes = if took > config.lanes.slow_ms then limit // 2 else limit + 1
			end
		else
			code = if type(result) == "table" and type(result.code) == "string"
				then result.code
				else "script"
			if run.lane and table.find(config.lanes.shrink_on, code :: string) then
				lanes = limit // 2
			end
		end
		tell_run(if ok then "succeeded" else "failed", run, now, code)
		set_limit(lanes)
		settle(run, ok, result, true)
		advance()
	end

	local function start(run: Run, now: number)
		run.state = "running"
		run.started = now
		if run.lane then
			busy += 1
		end
		tell_run("started", run, now)
		table.insert(outbox, function()
			if run.state ~= "running" then
				return
			end
			local task = tasks.spawn_watched(function()
				local ok, result = pcall(run.work)
				finish(run, ok, result)
			end, function()
				local message = "what the run waited for was cancelled"
				finish(run, false, owner.new_failure("cancelled", "task", message, true))
			end)
			if run.state == "running" then
				run.task = task
			else
				-- The work itself cancelled the queue.
				task.cancel()
			end
		end)
	end

	-- Drops

	local function next_drop(): number?
		local first: number? = nil
		if config.drop_after_ms > 0 then
			for _, run in waiting do
				if (first == nil or run.at < first) and not is_protected(run) then
					first = run.at
				end
			end
		end
		return if first then first + config.drop_after_ms + 1 else nil
	end

	local function arm()
		local due = next_drop()
		if timer and due and timer_due <= due then
			return
		end
		if timer then
			timer.cancel()
			timer = nil
		end
		if not due then
			return
		end
		timer_due = due
		local ms = math.max(1, due - time())
		table.insert(outbox, function()
			if closed or timer or timer_due ~= due then
				return
			end
			local sleeper = tasks.spawn(function()
				local ok, slept = pcall(tasks.sleep, ms)
				if ok then
					tasks.await(slept)
					timer = nil
					advance()
				end
			end)
			-- Refused a timer, runs are still dropped when something else happens.
			timer = if sleeper.done() then nil else sleeper
		end)
	end

	-- Drops what waited too long and fills the free lanes, best first.
	function advance()
		if closed then
			return
		end
		local now = time()
		local after = config.drop_after_ms
		if after > 0 then
			local kept = {}
			for _, run in waiting do
				if now - run.at > after and not is_protected(run) then
					tell_run("dropped", run, now)
					stop(run, "dropped", "the run waited too long in its queue")
				else
					table.insert(kept, run)
				end
			end
			waiting = kept
		end
		if busy < limit and #waiting > 0 then
			for _, run in waiting do
				run.score = score(run, now)
			end
			-- Usually one lane is free, so finding the best is cheaper than sorting.
			while busy < limit and #waiting > 0 do
				local best = 1
				for at = 2, #waiting do
					if before(waiting[at], waiting[best]) then
						best = at
					end
				end
				start(table.remove(waiting, best) :: Run, now)
			end
		end
		arm()
		touch()
		drain()
	end

	-- What runs carry must have a weight or protect them, so a misspelled name is found.
	local function check_tag(tag: any): string
		check_name("a tag", tag)
		if config.weights.tags[tag] == nil and not table.find(config.protected, tag) then
			bad(`tag "{tag}" is in neither weights.tags nor protected`)
		end
		return tag
	end

	local function open_scope(what: string): owner.Scope
		local caller = owner.task_scope(what)
		if closed then
			owner.raise("stale_handle", "the scope that made this queue has ended")
		end
		return caller
	end

	local function run_work(work: Work<any>): tasks.Pending<any>
		open_scope("queue.run")
		for name in check_table("the work", work) do
			if not WORK_FIELDS[name] then
				bad(`a run has no field {tostring(name)}`)
			end
		end
		local key = check_key(work.key)
		if type(work.work) ~= "function" then
			bad(`work must be a function, received {type(work.work)}`)
		end
		local group = if work.group ~= nil then check_name("group", work.group) else nil
		local source = if work.source ~= nil then check_name("source", work.source) else nil
		if source and config.weights.sources[source] == nil then
			bad(`source "{source}" isn't in weights.sources`)
		end
		local weight = if work.weight ~= nil then check_number("weight", work.weight) else nil
		local tags: Set = {}
		for _, tag in check_table("tags", work.tags or {}) do
			tags[check_tag(tag)] = true
		end
		local protect = work.protect == true
		local lane = work.lane ~= false

		local function is_full(): boolean
			return runs[key] == nil and lane and busy >= limit and #waiting >= config.max_waiting
		end
		if is_full() and config.drop_after_ms > 0 then
			-- Runs that should be gone may still wait, since a timer can be late or refused.
			advance()
			open_scope("queue.run")
		end
		local run = runs[key]
		if is_full() then
			owner.raise("limit", `{#waiting} runs are waiting already`)
		end
		local now = time()
		local joined = run ~= nil
		if not run then
			run = {
				id = next_id,
				key = key,
				work = work.work,
				group = group,
				source = source,
				weight = weight,
				tags = tags,
				protect = protect,
				lane = lane,
				state = "waiting" :: "waiting",
				callers = {},
				waiters = 0,
				at = now,
				started = now,
				score = 0,
			} :: Run
			next_id += 1
		else
			-- A caller can only raise what is there.
			if base_of(source, weight) > base_of(run.source, run.weight) then
				run.source, run.weight = source, weight
			end
			for tag in tags do
				run.tags[tag] = true
			end
			run.group = run.group or group
			run.protect = run.protect or protect
		end
		local active: Run = run
		local caller: Caller
		local pending, settle_caller = tasks.deferred(function()
			-- The caller left. The run goes on, since its result may still be useful.
			if active.callers[caller] then
				active.callers[caller] = nil
				active.waiters -= 1
				touch()
			end
		end)
		caller = { settle = settle_caller }
		active.callers[caller] = true
		active.waiters += 1
		if joined then
			-- It may need no timer any more. The lanes are as full as before.
			arm()
			touch()
			drain()
			return pending
		end
		runs[key] = active
		if lane then
			table.insert(waiting, active)
		else
			start(active, now)
		end
		-- Tells that the run waits before the events of what runs next.
		if lane and busy >= limit then
			tell_run("queued", active, now)
		end
		advance()
		return pending
	end

	-- Ends with the scope that asked for it, or when the result is called.
	local ends: { [owner.Scope]: { [() -> ()]: true } } = setmetatable({}, { __mode = "k" }) :: any
	local function until_end(caller: owner.Scope, finish_it: () -> ()): () -> ()
		local set = ends[caller]
		if not set then
			local fresh: { [() -> ()]: true } = {}
			set = fresh
			ends[caller] = fresh
			owner.add_cleanup(caller, function()
				ends[caller] = nil
				for call in table.clone(fresh) do
					call()
				end
			end)
		end
		local active = set :: { [() -> ()]: true }
		local function once()
			if active[once] then
				active[once] = nil
				finish_it()
			end
		end
		active[once] = true
		return once
	end

	local function mark(group: string, tag: string): () -> ()
		local caller = open_scope("queue.mark")
		check_name("group", group)
		check_tag(tag)
		local on = marks[group] or {}
		marks[group] = on
		on[tag] = (on[tag] or 0) + 1
		arm()
		touch()
		drain()
		return until_end(caller, function()
			on[tag] -= 1
			if on[tag] == 0 then
				on[tag] = nil :: any
				if next(on) == nil then
					marks[group] = nil :: any
				end
			end
			if not closed then
				-- A run that lost its protection goes with the timer, not here. An effect turns
				-- its mark off and on again each time it runs.
				arm()
				touch()
				drain()
			end
		end)
	end

	local function cancel_runs(message: string)
		local all: { Run } = {}
		for _, run in runs do
			table.insert(all, run)
		end
		table.sort(all, older)
		waiting = {}
		busy = 0
		local now = time()
		for _, run in all do
			tell_run("cancelled", run, now)
			stop(run, "cancelled", message)
			local task = run.task
			if task then
				table.insert(outbox, task.cancel)
			end
		end
	end

	-- In a scope of its own, which ends before the tasks of `scope` do.
	owner.add_cleanup(owner.open(scope), function()
		closed = true
		if timer then
			timer.cancel()
			timer = nil
		end
		table.clear(listeners)
		cancel_runs("the queue has ended")
		drain()
	end)

	return table.freeze({
		run = run_work :: any,
		mark = mark,
		succeeded_within = function(key: Key, ms: number): boolean
			version()
			local last = succeeded[check_key(key)]
			return last ~= nil and time() - last.at <= check_number("ms", ms)
		end,
		cancel_all = function()
			open_scope("queue.cancel_all")
			cancel_runs("every run was cancelled")
			table.clear(succeeded)
			remembered = 0
			table.clear(recent)
			limit_start = config.lanes.start
			set_limit(limit_start)
			advance()
		end,
		configure = function(next_changes: Changes)
			open_scope("queue.configure")
			config = merge(config, next_changes, "")
			while #recent > config.lanes.recent do
				table.remove(recent, 1)
			end
			if remembered > config.remember then
				forget_oldest()
			end
			if config.lanes.start ~= limit_start then
				limit_start = config.lanes.start
				set_limit(limit_start)
			else
				set_limit(limit)
			end
			advance()
		end,
		config = function(): Config
			version()
			return config
		end,
		lanes = function(): number
			version()
			return limit
		end,
		slow = function(): boolean
			version()
			return is_slow()
		end,
		inspect = function(): Snapshot
			version()
			local now = time()
			local active: { Run } = {}
			for _, run in runs do
				if run.state == "running" then
					table.insert(active, run)
				end
			end
			table.sort(active, older)
			local function entries(list: { Run }): { Entry }
				local found: { Entry } = {}
				for at, run in list do
					found[at] = entry(run, now)
				end
				return table.freeze(found) :: any
			end
			return table.freeze({
				lanes = limit,
				slow = is_slow(),
				recent_ms = table.freeze(table.clone(recent)),
				running = entries(active),
				waiting = entries(in_order(now)),
			})
		end,
		on_event = function(listener: (Event) -> ()): () -> ()
			local caller = open_scope("queue.on_event")
			if type(listener) ~= "function" then
				bad(`on_event expects a function, received {type(listener)}`)
			end
			listeners[listener] = (listeners[listener] or 0) + 1
			return until_end(caller, function()
				local left = (listeners[listener] or 1) - 1
				listeners[listener] = if left > 0 then left else nil :: any
			end)
		end,
	})
end

return table.freeze({ create = create })
