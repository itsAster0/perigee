--!strict
-- Owner-bound state and ordered subscriptions.

local host = require("@perigee/ui")
local owner = require("@perigee/owner")
local signals = require("@perigee/signals")

type Scope = owner.Scope
export type Fault = host.FaultValue

export type StateStream<T> = {
	read value: () -> T?,
	read version: () -> number?,
	read error: () -> Fault?,
	read closed: () -> boolean,
	read close: () -> (),
}

export type OrderedOptions = {
	read on_error: ((Fault) -> ())?,
	read on_close: ((Fault?) -> ())?,
	read timeout_ms: number?,
}

export type OrderedStream = {
	read closed: () -> boolean,
	read close: () -> (),
}

type StateEntry = {
	kind: "state",
	stream_id: number,
	owner_id: number,
	scope: Scope,
	token: number,
	active: boolean,
	current_version: number?,
	value_set: (any) -> (),
	version_set: (number?) -> (),
	error_set: (Fault?) -> (),
	closed_set: (boolean) -> (),
}

type OrderedEntry = {
	kind: "ordered",
	stream_id: number,
	owner_id: number,
	scope: Scope,
	token: number,
	active: boolean,
	on_item: (any) -> (),
	on_error: ((Fault) -> ())?,
	on_close: ((Fault?) -> ())?,
	closed_set: (boolean) -> (),
}

type StreamEntry = StateEntry | OrderedEntry

local next_token = 0
local active_streams: { [number]: StreamEntry } = {}
local streams_by_scope: { [Scope]: { [StreamEntry]: true } } = {}

local function validate_stream_args(module: any, op: any, timeout_ms: any)
	if type(module) ~= "string" then
		owner.raise("invalid_argument", `module must be a string, received {type(module)}`)
	end
	if type(op) ~= "number" or op ~= op or op < 1 or op > 65535 or math.floor(op) ~= op then
		owner.raise("invalid_argument", "op must be an integer between 1 and 65535")
	end
	if timeout_ms ~= nil then
		if
			type(timeout_ms) ~= "number"
			or timeout_ms ~= timeout_ms
			or timeout_ms < 1
			or timeout_ms == math.huge
			or math.floor(timeout_ms) ~= timeout_ms
		then
			owner.raise("invalid_argument", "timeout_ms must be a positive integer")
		end
	end
end

local function detach_stream(entry: StreamEntry)
	local set = streams_by_scope[entry.scope]
	if set then
		set[entry] = nil
	end
end

local function retire_entry(entry: StreamEntry)
	entry.active = false
	if active_streams[entry.stream_id] == entry then
		active_streams[entry.stream_id] = nil
	end
	detach_stream(entry)
end

local function close_entry(entry: StreamEntry, notify_host: boolean)
	if not entry.active then
		return
	end
	retire_entry(entry)
	entry.closed_set(true)
	if notify_host then
		host.close_stream(entry.stream_id)
	end
end

local function attach_stream(scope: Scope, entry: StreamEntry)
	local set = streams_by_scope[scope]
	if not set then
		set = {}
		streams_by_scope[scope] = set
		owner.add_cleanup(scope, function()
			local active = streams_by_scope[scope]
			streams_by_scope[scope] = nil
			if active then
				for item in active do
					close_entry(item, true)
				end
			end
		end)
	end
	set[entry] = true
end

local function cleanup_wrong_outcome(outcome: host.ModuleOutcome)
	if outcome.kind == "pending" and outcome.task then
		host.cancel_task(outcome.task)
	elseif outcome.kind == "stream" and outcome.stream then
		host.close_stream(outcome.stream)
	end
end

local function fault_to_failure(fault: Fault): owner.Failure
	return owner.new_failure(
		fault.code,
		"subscription",
		`{fault.code} in subscription ({fault.incident})`,
		true
	)
end

local function subscribe_state(
	module: string,
	op: number,
	args: any,
	timeout_ms: number?,
	field: string?,
	handle: any
): StateStream<any>
	local scope = owner.current("subscribe_state")
	validate_stream_args(module, op, timeout_ms)
	local owner_id = owner.host_owner(scope)
	local outcome, code, message =
		host.call_module(owner_id, module, op, args, timeout_ms, field, handle)
	if not outcome then
		return owner.raise(code or "internal", message or "refused")
	end
	if outcome.kind ~= "stream" or not outcome.stream then
		cleanup_wrong_outcome(outcome)
		return owner.raise("internal", `subscribe_state received {outcome.kind}`)
	end
	if outcome.mode ~= "state" then
		host.close_stream(outcome.stream)
		return owner.raise(
			"internal",
			`subscribe_state requires a state stream, received {tostring(outcome.mode)}`
		)
	end

	local initial_value: any = if outcome.has_initial then outcome.value else nil
	local initial_version: number? = if outcome.has_initial then outcome.version else nil
	local value_get, value_set = signals.signal(initial_value)
	local version_get, version_set = signals.signal(initial_version)
	local error_get, error_set = signals.signal(nil :: Fault?)
	local closed_get, closed_set = signals.signal(false)

	next_token += 1
	local entry: StateEntry = {
		kind = "state",
		stream_id = outcome.stream,
		owner_id = owner_id,
		scope = scope,
		token = next_token,
		active = true,
		current_version = initial_version,
		value_set = value_set :: (any) -> (),
		version_set = version_set,
		error_set = error_set,
		closed_set = closed_set,
	}
	active_streams[entry.stream_id] = entry
	attach_stream(scope, entry)

	local function close()
		if owner.now.pure then
			owner.raise("invalid_argument", "close can't be called in a getter or computed")
		end
		close_entry(entry, true)
	end

	return table.freeze({
		value = value_get,
		version = version_get,
		error = error_get,
		closed = closed_get,
		close = close,
	})
end

local function subscribe_ordered<T>(
	module: string,
	op: number,
	args: any,
	on_item: (T) -> (),
	options: OrderedOptions?,
	field: string?,
	handle: any
): OrderedStream
	local scope = owner.current("subscribe_ordered")
	if type(on_item) ~= "function" then
		owner.raise(
			"invalid_argument",
			`subscribe_ordered expects a consumer function, received {type(on_item)}`
		)
	end
	local on_error: ((Fault) -> ())? = nil
	local on_close: ((Fault?) -> ())? = nil
	local timeout_ms: number? = nil
	if options ~= nil then
		if type(options) ~= "table" then
			owner.raise(
				"invalid_argument",
				`subscribe_ordered options must be a table, received {type(options)}`
			)
		end
		if options.on_error ~= nil then
			if type(options.on_error) ~= "function" then
				owner.raise("invalid_argument", "on_error must be a function")
			end
			on_error = options.on_error
		end
		if options.on_close ~= nil then
			if type(options.on_close) ~= "function" then
				owner.raise("invalid_argument", "on_close must be a function")
			end
			on_close = options.on_close
		end
		timeout_ms = options.timeout_ms
	end
	validate_stream_args(module, op, timeout_ms)

	local owner_id = owner.host_owner(scope)
	local outcome, code, message =
		host.call_module(owner_id, module, op, args, timeout_ms, field, handle)
	if not outcome then
		return owner.raise(code or "internal", message or "refused")
	end
	if outcome.kind ~= "stream" or not outcome.stream then
		cleanup_wrong_outcome(outcome)
		return owner.raise("internal", `subscribe_ordered received {outcome.kind}`)
	end
	if outcome.mode ~= "ordered" then
		host.close_stream(outcome.stream)
		return owner.raise(
			"internal",
			`subscribe_ordered requires an ordered stream, received {tostring(outcome.mode)}`
		)
	end

	local closed_get, closed_set = signals.signal(false)

	next_token += 1
	local entry: OrderedEntry = {
		kind = "ordered",
		stream_id = outcome.stream,
		owner_id = owner_id,
		scope = scope,
		token = next_token,
		active = true,
		on_item = on_item :: (any) -> (),
		on_error = on_error,
		on_close = on_close,
		closed_set = closed_set,
	}
	active_streams[entry.stream_id] = entry
	attach_stream(scope, entry)

	local function close()
		if owner.now.pure then
			owner.raise("invalid_argument", "close can't be called in a getter or computed")
		end
		close_entry(entry, true)
	end

	return table.freeze({
		closed = closed_get,
		close = close,
	})
end

local function deliver_state(entry: StateEntry, event: host.StreamEvent)
	local kind = event.kind
	if kind == "snapshot" then
		local version = event.version
		if version == nil then
			close_entry(entry, true)
			entry.scope.boundary.fail(
				owner.new_failure("internal", "subscription", "snapshot missing version", true)
			)
			return
		end
		if entry.current_version ~= nil and version < entry.current_version then
			return
		end
		local next_value = event.value
		signals.batch(function()
			entry.current_version = version
			entry.version_set(version)
			entry.value_set(next_value)
			entry.error_set(nil)
		end)
	elseif kind == "patch" then
		local base, version = event.base, event.version
		if base == nil or version == nil then
			close_entry(entry, true)
			entry.scope.boundary.fail(
				owner.new_failure("internal", "subscription", "patch missing version", true)
			)
			return
		end
		if entry.current_version == nil or entry.current_version ~= base or version < base then
			host.request_stream_snapshot(entry.stream_id)
			return
		end
		local next_value = event.value
		signals.batch(function()
			entry.current_version = version
			entry.version_set(version)
			entry.value_set(next_value)
			entry.error_set(nil)
		end)
	elseif kind == "refresh_error" then
		if event.fault then
			entry.error_set(event.fault)
		end
	elseif kind == "closed" then
		retire_entry(entry)
		signals.batch(function()
			if event.fault then
				entry.error_set(event.fault)
			end
			entry.closed_set(true)
		end)
	else
		close_entry(entry, true)
		entry.scope.boundary.fail(
			owner.new_failure(
				"internal",
				"subscription",
				`state stream received unexpected {kind}`,
				true
			)
		)
	end
end

local function call_back(entry: OrderedEntry, fn: (any) -> (), value: any): (boolean, any)
	local started = if owner.now.measured then host.start_span("subscription", fn) else nil
	local ok, failure =
		owner.run({ phase = "subscription", task_scope = entry.scope }, fn, value)
	if started then
		host.span("subscription", fn, started, 0, if ok then nil else failure.code)
	end
	return ok, failure
end

local function deliver_ordered(entry: OrderedEntry, event: host.StreamEvent)
	local kind = event.kind
	if kind == "items" then
		local items = event.items
		local count = event.count or 0
		if not items then
			return
		end
		for at = 1, count do
			if not entry.active or entry.scope.closed then
				return
			end
			local ok, failure = call_back(entry, entry.on_item, items[at])
			if not ok then
				close_entry(entry, true)
				if not entry.scope.closed then
					entry.scope.boundary.fail(failure)
				end
				return
			end
		end
	elseif kind == "refresh_error" then
		local on_error = entry.on_error
		if on_error and event.fault then
			local ok, failure = call_back(entry, on_error, event.fault)
			if not ok then
				close_entry(entry, true)
				if not entry.scope.closed then
					entry.scope.boundary.fail(failure)
				end
			end
		end
	elseif kind == "closed" then
		retire_entry(entry)
		entry.closed_set(true)
		local on_close = entry.on_close
		if on_close then
			local ok, failure = call_back(entry, on_close, event.fault)
			if not ok and not entry.scope.closed then
				entry.scope.boundary.fail(failure)
			end
		elseif event.fault and not entry.scope.closed then
			entry.scope.boundary.fail(fault_to_failure(event.fault))
		end
	else
		close_entry(entry, true)
		entry.scope.boundary.fail(
			owner.new_failure(
				"internal",
				"subscription",
				`ordered stream received unexpected {kind}`,
				true
			)
		)
	end
end

local function on_stream_update(stream_id: number, owner_id: number, event: host.StreamEvent)
	local entry = active_streams[stream_id]
	if not entry or not entry.active or entry.owner_id ~= owner_id or entry.scope.closed then
		return
	end
	if entry.kind == "state" then
		deliver_state(entry, event)
	else
		deliver_ordered(entry, event)
	end
end

return {
	subscribe_state = subscribe_state,
	subscribe_ordered = subscribe_ordered,
	on_stream_update = on_stream_update,
}
