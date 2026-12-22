--!strict
-- Who owns what, what is running now, and where failures go.

local host = require("@perigee/ui")

export type Phase = "setup" | "getter" | "effect" | "event" | "task" | "subscription"

-- Anything that went wrong, in a form that can travel and be reported once.
export type Failure = {
	read code: string,
	read phase: Phase,
	read message: string,
	-- The runtime wrote the message, so it holds no values from the app.
	read safe: boolean,
	incident: string?,
}

-- Where the failures of a scope end up.
export type Boundary = { read fail: (Failure) -> () }

-- Something that can be read and tells its readers when it changes.
export type Source = {
	sub1: Reader?,
	sub2: Reader?,
	subs: { [Reader]: true }?,
	version: number,
	[string]: any,
}

-- Something that runs again when what it read has changed.
export type Reader = {
	state: number,
	dep1: Source?,
	deps: { Source }?,
	dep_set: { [Source]: true }?,
	closed: boolean,
	[string]: any,
}

export type Scope = {
	read boundary: Boundary,
	parent: Scope?,
	-- Children, newest first.
	last: Scope?,
	prev: Scope?,
	next: Scope?,
	-- The engine's number for it, once it has nodes.
	host: number?,
	closed: boolean,
	cleanups: { () -> () }?,
	readers: { Reader }?,
	-- Nodes with event handlers.
	bound: { number }?,
}

export type Handler = { read call: (...any) -> (), read boundary: Boundary, read scope: Scope }

-- What is running. `run` sets it and puts it back.
local now = {
	scope = nil :: Scope?,
	task_scope = nil :: Scope?,
	reader = nil :: Reader?,
	-- Inside a calculation, which must not change anything.
	pure = false,
	phase = "setup" :: Phase,
	-- Reads on purpose without following.
	untracked = false,
	-- The failure that ends the mount.
	fatal = nil :: Failure?,
	-- Somebody wants to know how long things take.
	measured = false,
}

local handlers: { [number]: { [number]: Handler } } = {}

-- Bounded state handoff across live hot-reload / OTA swaps.
local swap = {
	restored = nil :: any,
	exporter = nil :: (() -> any)?,
}

-- Failures

local known: { [any]: true } = setmetatable({}, { __mode = "k" }) :: any

local function new_failure(code: string, phase: Phase, message: string, safe: boolean): Failure
	local failure: Failure = { code = code, phase = phase, message = message, safe = safe }
	known[failure] = true
	return failure
end

-- Stops with a message that starts with the line to look at. `site` is the function whose
-- result is wrong. Without it, that is the line of the pack that is running.
local function raise(code: string, message: string, site: any?): never
	local where = host.where(site) or host.where()
	local text = if where then `{where}: {message}` else message
	error(new_failure(code, now.phase, text, true), 0)
end

-- For answers from the engine.
local function expect(code: string?, message: string?, site: any?)
	if code then
		raise(code, message or "refused", site)
	end
end

local function to_failure(err: any, phase: Phase): Failure
	if known[err] then
		return err
	elseif type(err) == "string" then
		return new_failure("script", phase, err, false)
	elseif type(err) == "userdata" then
		-- Only Rust makes these, so describing one runs no script. Opaque handles refuse
		-- `tostring`, so guard it with `pcall`.
		local code = host.error_code(err)
		local ok, text = pcall(tostring, err)
		if code then
			local message = if ok and type(text) == "string" then text else code
			return new_failure(code, phase, message, true)
		end
		if ok and type(text) == "string" then
			return new_failure("script", phase, text, false)
		end
		return new_failure("script", phase, "threw a userdata", true)
	end
	-- A table could have a `__tostring` that fails or tells too much.
	return new_failure("script", phase, `threw a {type(err)}`, true)
end

-- Several readers can meet the same failure. It is one incident.
local function report(failure: Failure): string
	local incident = failure.incident
		or host.report(failure.code, failure.phase, failure.message, failure.safe)
	failure.incident = incident
	return incident
end

local terminal: Boundary = {
	fail = function(failure)
		now.fatal = now.fatal or failure
	end,
}

-- Running code of the app

-- Inside a coroutine of the app, a yield would leave our own functions half finished. Another
-- coroutine in between catches it.
local function protect(fn: (...any) -> any, ...: any): (boolean, any)
	if not coroutine.isyieldable() then
		return pcall(fn, ...)
	end
	local thread = coroutine.create(fn)
	local ok, result = coroutine.resume(thread, ...)
	if ok and coroutine.status(thread) ~= "dead" then
		coroutine.close(thread)
		return false, "can't yield here"
	end
	return ok, result
end

export type Context = {
	scope: Scope?,
	task_scope: Scope?,
	reader: Reader?,
	pure: boolean?,
	untracked: boolean?,
	phase: Phase,
}

-- Zero-allocation fast path of `run`: takes context fields positionally instead of a table.
local function run_in(
	next_scope: Scope?,
	next_task_scope: Scope?,
	next_reader: Reader?,
	next_pure: boolean,
	next_untracked: boolean,
	next_phase: Phase,
	fn: (...any) -> any,
	...: any
): (boolean, any)
	local scope, task_scope = now.scope, now.task_scope
	local reader, pure = now.reader, now.pure
	local phase, untracked = now.phase, now.untracked
	now.scope, now.task_scope = next_scope, next_task_scope
	now.reader, now.pure = next_reader, next_pure
	now.phase, now.untracked = next_phase, next_untracked
	local ok, result = protect(fn, ...)
	if not ok then
		result = to_failure(result, next_phase)
	end
	now.scope, now.task_scope = scope, task_scope
	now.reader, now.pure = reader, pure
	now.phase, now.untracked = phase, untracked
	return ok, result
end

-- Returns `true` and the result, or `false` and the failure. Both can be nil or false.
local function run(context: Context, fn: (...any) -> any, ...: any): (boolean, any)
	return run_in(
		context.scope,
		context.task_scope,
		context.reader,
		context.pure or false,
		context.untracked or false,
		context.phase,
		fn,
		...
	)
end

-- Scopes

local function open(parent: Scope?, boundary: Boundary?): Scope
	if parent and parent.closed then
		raise("stale_handle", "this part of the screen is gone")
	end
	local scope: Scope = {
		boundary = boundary or (if parent then parent.boundary else terminal),
		parent = parent,
		closed = false,
	}
	if parent then
		local prev = parent.last
		if prev then
			prev.next = scope
			scope.prev = prev
		end
		parent.last = scope
	end
	return scope
end

local function current(what: string): Scope
	local scope = now.scope
	if now.pure then
		return raise("invalid_argument", `{what} can't be used in a getter or computed`)
	elseif not scope then
		return raise("invalid_argument", `{what} needs a component, an effect or a branch around it`)
	elseif scope.closed then
		return raise("stale_handle", "this part of the screen is gone")
	end
	return scope
end

local function task_scope(what: string): Scope
	local scope = now.scope or now.task_scope
	if now.pure then
		return raise("invalid_argument", `{what} can't be used in a getter or computed`)
	elseif not scope then
		return raise(
			"invalid_argument",
			`{what} needs a component, an effect, a branch or an event around it`
		)
	elseif scope.closed then
		return raise("stale_handle", "this part of the screen is gone")
	end
	return scope
end

-- Pure synchronous module calls may run inside getters and computeds too.
local function sync_scope(what: string): Scope
	local scope = now.scope or now.task_scope
	if not scope then
		return raise(
			"invalid_argument",
			`{what} needs a component, an effect, a branch, a getter or an event around it`
		)
	elseif scope.closed then
		return raise("stale_handle", "this part of the screen is gone")
	end
	return scope
end

-- The engine's number of a scope. Most scopes never need one.
local function host_owner(scope: Scope): number
	if scope.host then
		return scope.host
	end
	local parent = if scope.parent then host_owner(scope.parent) else 0
	local id, code, message = host.open_owner(parent)
	if not id then
		return raise(code or "internal", message or "refused")
	end
	scope.host = id
	return id
end

local function add_reader(scope: Scope, reader: Reader)
	local list = scope.readers
	if list then
		list[#list + 1] = reader
	else
		scope.readers = { reader }
	end
end

local function add_bound(scope: Scope, id: number)
	local list = scope.bound
	if list then
		list[#list + 1] = id
	else
		scope.bound = { id }
	end
end

local function add_cleanup(scope: Scope, fn: () -> ())
	local list = scope.cleanups
	if list then
		list[#list + 1] = fn
	else
		scope.cleanups = { fn }
	end
end

local deactivate: (node: Reader) -> ()

local function remove_sub(source: Source, reader: Reader)
	local subs = source.subs
	if subs then
		subs[reader] = nil
		if source.linked and next(subs) == nil then
			deactivate(source :: any)
		end
	elseif source.sub1 == reader then
		source.sub1 = source.sub2
		source.sub2 = nil
		if source.linked and source.sub1 == nil then
			deactivate(source :: any)
		end
	elseif source.sub2 == reader then
		source.sub2 = nil
	end
end

function deactivate(node: Reader)
	if not node.linked then
		return
	end
	node.linked = false
	local deps = node.deps
	if deps then
		for _, source in deps do
			remove_sub(source, node)
		end
	elseif node.dep1 then
		remove_sub(node.dep1, node)
	end
end

local function unlink(reader: Reader)
	local deps = reader.deps
	if deps then
		if reader.linked ~= false then
			for _, source in deps do
				remove_sub(source, reader)
			end
			if reader.linked ~= nil then
				reader.linked = false
			end
		end
		table.clear(deps)
		local dep_set = reader.dep_set
		if dep_set then
			table.clear(dep_set)
		end
	else
		local d1 = reader.dep1
		if d1 then
			if reader.linked ~= false then
				remove_sub(d1, reader)
				if reader.linked ~= nil then
					reader.linked = false
				end
			end
			reader.dep1 = nil
		elseif reader.linked then
			reader.linked = false
		end
	end
	if reader.dep_versions then
		table.clear(reader.dep_versions)
	end
end

-- Nothing in the scope can be called any more, before the first cleanup runs.
local function retire(scope: Scope)
	scope.closed = true
	local readers = scope.readers
	if readers then
		for _, reader in readers do
			unlink(reader)
			reader.closed = true
			if reader.compute then
				reader.state = 2
				reader.value = nil
				if reader.version ~= nil then
					reader.version += 1
				end
			end
		end
		table.clear(readers)
	end
	local bound = scope.bound
	if bound then
		for _, id in bound do
			handlers[id] = nil
		end
		table.clear(bound)
	end
	local child = scope.last
	while child do
		retire(child)
		child = child.prev
	end
end

local REPORTED_CLEANUPS = 4

local function clean(scope: Scope, failures: { Failure })
	local child = scope.last
	while child do
		clean(child, failures)
		child = child.prev
	end
	local cleanups = scope.cleanups
	if cleanups then
		for at = #cleanups, 1, -1 do
			local ok, failure = run_in(nil, nil, nil, false, false, "effect", cleanups[at])
			if not ok then
				table.insert(failures, failure)
			end
		end
		table.clear(cleanups)
	end
	scope.last = nil
end

-- Runs every cleanup, whatever the others do. Returns the first failure and reports the rest.
local function dispose(scope: Scope): Failure?
	if scope.closed then
		return nil
	end
	retire(scope)
	local failures: { Failure } = {}
	clean(scope, failures)
	for at = 2, math.min(#failures, REPORTED_CLEANUPS) do
		report(failures[at])
	end
	local parent = scope.parent
	if parent then
		if parent.last == scope then
			parent.last = scope.prev
		end
		if scope.prev then
			scope.prev.next = scope.next
		end
		if scope.next then
			scope.next.prev = scope.prev
		end
	end
	if scope.host then
		expect(host.release_owner(scope.host))
	end
	return failures[1]
end

-- For branches that end normally. A failed cleanup is noted and changes nothing.
local function close(scope: Scope)
	local failure = dispose(scope)
	if failure then
		report(failure)
	end
end

local function on_cleanup(fn: () -> ())
	local scope = current("on_cleanup")
	if type(fn) ~= "function" then
		raise("invalid_argument", `on_cleanup expects a function, received {type(fn)}`)
	end
	add_cleanup(scope, fn)
end

return {
	now = now,
	handlers = handlers,
	swap = swap,
	terminal = terminal,
	new_failure = new_failure,
	to_failure = to_failure,
	raise = raise,
	expect = expect,
	report = report,
	run = run,
	run_in = run_in,
	open = open,
	current = current,
	task_scope = task_scope,
	sync_scope = sync_scope,
	host_owner = host_owner,
	add_reader = add_reader,
	add_bound = add_bound,
	add_cleanup = add_cleanup,
	unlink = unlink,
	dispose = dispose,
	close = close,
	on_cleanup = on_cleanup,
}
