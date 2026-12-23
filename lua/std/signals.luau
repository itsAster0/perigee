--!strict
-- Values that tell their readers when they change.
--
-- A change only marks what depends on it. Computed values settle when something reads them, and
-- effects run when the turn ends, so nobody ever sees half of a change.

local host = require("@perigee/ui")
local inspect: typeof(require("@perigee/inspect"))? = if host.debug
	then require("@perigee/inspect")
	else nil
local owner = require("@perigee/owner")

type Reader = owner.Reader
type Source = owner.Source

local now = owner.now

local CLEAN = 0
-- Something further up changed, which may turn out not to matter.
local CHECK = 1
local DIRTY = 2

-- How often one effect may run in a turn before it counts as a loop.
local RERUNS = 100

-- Effects that wait for the end of the turn.
local queue: { Reader } = {}
-- Effects run in the order they were made, so a parent runs before its children.
local made = 0
local turn = 0

local warned: { [string]: true } = {}

local function warn_about_snapshot()
	local where = host.where()
	if where and not warned[where] then
		warned[where] = true
		host.warn(
			`{where}: this reads a signal once, so the result never changes. `
				.. "Pass the getter or a function that reads it, or use untrack"
		)
	end
end

local function add_sub(source: Source, reader: Reader)
	local subs = source.subs
	if subs then
		subs[reader] = true
	else
		local s1 = source.sub1
		if s1 == nil or s1 == reader then
			source.sub1 = reader
		else
			local s2 = source.sub2
			if s2 == nil or s2 == reader then
				source.sub2 = reader
			else
				source.subs = { [s1] = true, [s2] = true, [reader] = true }
				source.sub1 = nil
				source.sub2 = nil
			end
		end
	end
end

local function has_subs(source: Source): boolean
	local subs = source.subs
	if subs then
		return next(subs) ~= nil
	end
	return source.sub1 ~= nil
end

local function activate(node: any)
	if node.linked or node.closed then
		return
	end
	node.linked = true
	local deps = node.deps
	if deps then
		for _, source in deps do
			add_sub(source, node)
			if source.compute and not source.linked then
				activate(source)
			end
		end
	elseif node.dep1 then
		local source = node.dep1
		add_sub(source, node)
		if source.compute and not source.linked then
			activate(source)
		end
	end
end

local function track(source: Source)
	local reader = now.reader
	if reader then
		local deps = reader.deps
		if not deps then
			local d1 = reader.dep1
			if d1 == source then
				return
			end
			if d1 == nil then
				reader.dep1 = source
				if reader.dep_versions then
					reader.dep_versions[1] = source.version
				end
				if reader.linked ~= false then
					add_sub(source, reader)
					if source.compute and not source.linked then
						activate(source)
					end
				end
				return
			end
			-- Promote from inline single-dep slot to multi-dep table on 2nd distinct source.
			local new_deps: { Source } = { d1, source }
			local new_set: { [Source]: true } = { [d1] = true, [source] = true }
			reader.dep1 = nil
			reader.deps = new_deps
			reader.dep_set = new_set
			if reader.dep_versions then
				reader.dep_versions[2] = source.version
			end
			if reader.linked ~= false then
				add_sub(source, reader)
				if source.compute and not source.linked then
					activate(source)
				end
			end
			return
		end
		local dep_set = reader.dep_set :: { [Source]: true }
		if not dep_set[source] then
			dep_set[source] = true
			deps[#deps + 1] = source
			if reader.dep_versions then
				reader.dep_versions[#deps] = source.version
			end
			if reader.linked ~= false then
				add_sub(source, reader)
				if source.compute and not source.linked then
					activate(source)
				end
			end
		end
	elseif host.debug and now.phase == "setup" and now.scope and not now.untracked then
		warn_about_snapshot()
	end
end

local function mark(reader: Reader, state: number)
	local before = reader.state
	if before >= state then
		return
	end
	reader.state = state
	if before ~= CLEAN then
		return
	end
	if reader.compute then
		local subs = reader.subs
		if subs then
			for sub in subs do
				mark(sub, CHECK)
			end
		elseif reader.sub1 then
			mark(reader.sub1, CHECK)
			if reader.sub2 then
				mark(reader.sub2, CHECK)
			end
		end
	else
		queue[#queue + 1] = reader
	end
end

-- Compares two values without running user table metamethods. Rust-owned userdata (such as
-- sealed handles) may implement `==` safely without exposing internals.
local function same(a: any, b: any): boolean
	if rawequal(a, b) then
		return true
	end
	if type(a) == "userdata" and type(b) == "userdata" then
		return a == b
	end
	return false
end

local PLAIN: { [string]: true } = { string = true, number = true, boolean = true }

-- Whether a list shows the same for two items that aren't the same value. A module call returns new tables every time, so
-- two frozen tables of equal plain values count as one item. Anything that could change later, such
-- as a table that isn't frozen, a nested table or a function, counts as another item.
local function same_item(old: any, new: any): boolean
	if type(old) ~= "table" or type(new) ~= "table" then
		return false
	end
	if not (table.isfrozen(old) and table.isfrozen(new)) or getmetatable(old) or getmetatable(new) then
		return false
	end
	local extra = 0
	for field, value in next, new do
		if not PLAIN[type(value)] or rawget(old, field) ~= value then
			return false
		end
		extra += 1
	end
	for _ in next, old do
		extra -= 1
	end
	return extra == 0
end

-- Returns the getter and the setter.
local function signal<T>(initial: T): (() -> T, (T) -> ())
	local source: Source = { value = initial, version = 0 }
	if inspect then
		source.debug_id = inspect.register_signal(source, host.where(), "signal")
	end

	local function get(): T
		track(source)
		return source.value
	end

	-- Luau lets a caller leave out a nullable argument, which would clear the value by accident.
	local function set(...: T)
		if select("#", ...) ~= 1 then
			owner.raise("invalid_argument", `a setter takes one value, received {select("#", ...)}`)
		elseif now.pure then
			owner.raise("invalid_argument", "a getter or computed can't change a signal")
		end
		local value = ...
		if same(source.value, value) then
			return
		end
		source.value = value
		source.version += 1
		local subs = source.subs
		if subs then
			for sub in subs do
				mark(sub, DIRTY)
			end
		elseif source.sub1 then
			mark(source.sub1, DIRTY)
			if source.sub2 then
				mark(source.sub2, DIRTY)
			end
		end
	end

	return get, set
end

-- Finds out whether a possible change was a real one.
local settle: (reader: Reader) -> ()

local function update(node: any)
	if node.linked then
		settle(node)
	elseif node.state ~= DIRTY then
		local deps = node.deps
		if deps then
			for index, source in deps do
				if source.closed then
					node.state = DIRTY
					break
				end
				if source.compute then
					update(source)
				end
				if source.version ~= node.dep_versions[index] then
					node.state = DIRTY
					break
				end
			end
		elseif node.dep1 then
			local source = node.dep1
			if source.closed then
				node.state = DIRTY
			else
				if source.compute then
					update(source)
				end
				if source.version ~= node.dep_versions[1] then
					node.state = DIRTY
				end
			end
		end
	end
	if node.state ~= DIRTY then
		return
	end
	local should_link = has_subs(node)
	owner.unlink(node)
	node.linked = should_link
	node.state = CLEAN
	node.running = true
	local ok, value = owner.run_in(node.scope, nil, node, true, false, "getter", node.compute)
	node.running = false
	local changed = ok ~= node.ok or not same(value, node.value)
	node.ok, node.value = ok, value
	if changed then
		node.version += 1
	end
	if node.closed then
		-- Its scope is gone, so it can't follow anything and starts over each time.
		owner.unlink(node)
		node.state = DIRTY
		node.value = nil
	end
	if changed then
		local subs = node.subs
		if subs then
			for sub in subs do
				-- The others are running right now and get the new value anyway.
				if sub.state == CHECK then
					sub.state = DIRTY
				end
			end
		elseif node.sub1 then
			if node.sub1.state == CHECK then
				node.sub1.state = DIRTY
			end
			if node.sub2 and node.sub2.state == CHECK then
				node.sub2.state = DIRTY
			end
		end
	end
end

function settle(reader: Reader)
	if reader.state ~= CHECK then
		return
	end
	local deps = reader.deps
	if deps then
		for _, source in deps do
			if source.closed then
				reader.state = DIRTY
				return
			end
			if source.compute then
				update(source)
				if reader.state == DIRTY then
					return
				end
			end
		end
	elseif reader.dep1 then
		local source = reader.dep1
		if source.closed then
			reader.state = DIRTY
			return
		end
		if source.compute then
			update(source)
			if reader.state == DIRTY then
				return
			end
		end
	end
	reader.state = CLEAN
end

local function computed<T>(compute: () -> T): () -> T
	if type(compute) ~= "function" then
		owner.raise("invalid_argument", `computed expects a function, received {type(compute)}`)
	end
	local node: any = {
		state = DIRTY,
		dep_versions = {},
		compute = compute,
		scope = now.scope,
		running = false,
		closed = false,
		linked = false,
		version = 0,
		ok = true,
	}
	if inspect then
		node.debug_id = inspect.register_signal(node, host.where(compute), "computed")
	end
	if now.scope then
		owner.add_reader(now.scope, node)
	end

	return function(): T
		if node.running then
			owner.raise("script", "this computed reads itself", compute)
		end
		if node.closed then
			if
				not now.reader
				and host.debug
				and now.phase == "setup"
				and now.scope
				and not now.untracked
			then
				warn_about_snapshot()
			end
			node.running = true
			local ok, value =
				owner.run_in(node.scope, nil, now.reader, true, false, "getter", node.compute)
			node.running = false
			if not ok then
				error(value, 0)
			end
			return value
		end
		-- Only then does the caller follow it, so a first result doesn't count as a change.
		update(node)
		track(node)
		if not node.ok then
			-- The same failure for every reader, until something it depends on changes.
			error(node.value, 0)
		end
		return node.value
	end
end

-- `step` runs at the end of the turn, and again after a change. It reports its own failures.
local function watch(step: (reader: Reader) -> ()): Reader
	made += 1
	local scope = now.scope :: owner.Scope
	local reader: Reader = {
		state = DIRTY,
		closed = false,
		order = made,
		step = step,
		boundary = scope.boundary,
		turn = 0,
		runs = 0,
	}
	owner.add_reader(scope, reader)
	return reader
end

local function schedule(step: (reader: Reader) -> ())
	table.insert(queue, watch(step))
end

local function effect(fn: () -> ())
	local scope = owner.current("effect")
	if type(fn) ~= "function" then
		owner.raise("invalid_argument", `effect expects a function, received {type(fn)}`)
	end
	local execution: owner.Scope?
	schedule(function(reader)
		local failure = execution and owner.dispose(execution)
		if not failure then
			local inner = owner.open(scope)
			execution = inner
			local started = if now.measured then host.start_span("effect", fn) else nil
			local ok, result = owner.run_in(inner, nil, reader, false, false, "effect", fn)
			failure = if ok then nil else result
			if started then
				host.span("effect", fn, started, 0, if ok then nil else result.code)
			end
		end
		if failure then
			scope.boundary.fail(failure)
		end
	end)
end

-- Reads and applies in one protected call. Only the reading is followed and has to be pure.
local function read_and_apply(reader: any)
	local read = reader.read
	local value = read()
	now.reader, now.pure = nil, false
	reader.apply(reader.node_id, reader.field, reader.prop_num, value, read)
end

-- Shared step callback for scalar dynamic props — avoids allocating per-prop closures.
local function run_prop_step(reader: any)
	local scope = reader.scope
	local ok, failure =
		owner.run_in(scope, nil, reader, true, false, "getter", read_and_apply, reader)
	if not ok then
		scope.boundary.fail(failure)
	end
end

-- Evaluates a dynamic scalar prop getter once under tracking and returns `(reader, value)` so the
-- caller can fold the initial value directly into `host.create_node(...)` and set `reader.node_id`
-- afterwards with zero closures and zero extra host FFI calls.
local function bind_prop_initial(
	read: () -> any,
	field: string,
	prop_num: number,
	apply: (number, string, number, any, any?) -> ()
): (Reader, any)
	local scope = now.scope :: owner.Scope
	made += 1
	local reader: any = {
		state = CLEAN,
		closed = false,
		order = made,
		step = run_prop_step,
		boundary = scope.boundary,
		turn = 0,
		runs = 0,
		scope = scope,
		read = read,
		field = field,
		prop_num = prop_num,
		apply = apply,
		node_id = 0,
	}
	owner.add_reader(scope, reader)
	local ok, result = owner.run_in(scope, nil, reader, true, false, "getter", read)
	if not ok then
		error(result, 0)
	end
	return reader, result
end

-- Runs `read` now and hands the value to `apply`. Does both again after each change.
local function bind(read: () -> any, apply: (any) -> (), on_track: (({ Source }) -> ())?)
	local scope = now.scope :: owner.Scope
	local function step(reader: Reader): owner.Failure?
		local ok, result = owner.run_in(scope, nil, reader, true, false, "getter", read)
		if ok then
			if host.debug and on_track then
				local tracked = reader.deps or (if reader.dep1 then { reader.dep1 } else {})
				on_track(tracked)
			end
			ok, result = owner.run_in(scope, nil, nil, false, false, "getter", apply, result)
		end
		if ok then
			return nil
		end
		return result
	end
	local reader = watch(function(reader)
		local failure = step(reader)
		if failure then
			scope.boundary.fail(failure)
		end
	end)
	reader.state = CLEAN
	local failure = step(reader)
	if failure then
		error(failure, 0)
	end
end

-- Every turn is one batch already. This only keeps the promise that nothing can suspend it.
local function batch(fn: () -> ())
	if type(fn) ~= "function" then
		owner.raise("invalid_argument", `batch expects a function, received {type(fn)}`)
	end
	local ok, failure = owner.run_in(
		now.scope,
		now.task_scope,
		now.reader,
		now.pure,
		now.untracked,
		now.phase,
		fn
	)
	if not ok then
		error(failure, 0)
	end
end

local function untrack<T>(read: () -> T): T
	if type(read) ~= "function" then
		owner.raise("invalid_argument", `untrack expects a function, received {type(read)}`)
	end
	local ok, result =
		owner.run_in(now.scope, now.task_scope, nil, now.pure, true, now.phase, read)
	if not ok then
		error(result, 0)
	end
	return result
end

local function by_order(a: Reader, b: Reader): boolean
	return a.order < b.order
end

-- Runs what is waiting, and whatever that sets off.
local function flush()
	turn += 1
	while #queue > 0 do
		local round = queue
		queue = {}
		-- Mostly in order already, and checking that costs far less than sorting.
		local before = 0
		for _, reader in round do
			local order = reader.order
			if order < before then
				table.sort(round, by_order)
				break
			end
			before = order
		end
		for _, reader in round do
			if now.fatal then
				return
			end
			if reader.closed then
				continue
			end
			settle(reader)
			if reader.state ~= DIRTY then
				continue
			end
			if reader.turn ~= turn then
				reader.turn, reader.runs = turn, 0
			end
			reader.runs += 1
			owner.unlink(reader)
			reader.state = CLEAN
			if reader.runs > RERUNS then
				reader.boundary.fail(
					owner.new_failure("limit", "effect", "an effect keeps changing what it reads", true)
				)
			else
				reader.step(reader)
			end
		end
	end
end

return {
	signal = signal,
	computed = computed,
	effect = effect,
	batch = batch,
	untrack = untrack,
	schedule = schedule,
	same_item = same_item,
	bind = bind,
	bind_prop_initial = bind_prop_initial,
	flush = flush,
}
