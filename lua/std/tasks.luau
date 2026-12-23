--!strict
-- Scoped module calls and owner-bound coroutine tasks.

local host = require("@perigee/ui")
local owner = require("@perigee/owner")
local signals = require("@perigee/signals")

type Scope = owner.Scope

export type Pending<T> = {
	read kind: "pending",
	read cancel: () -> (),
	read _value: (() -> T)?,
}

export type TaskHandle = {
	read cancel: () -> (),
	read done: () -> boolean,
}

export type ScopeHandle = {
	read kind: "scope",
}

export type SpawnOptions = {
	read scope: ("current" | "root" | ScopeHandle)?,
}

type PendingRecord = {
	task_id: number,
	owner_id: number,
	scope: Scope,
	state: "pending" | "awaited" | "resolved" | "consumed" | "cancelled",
	waiter: TaskRecord?,
	token: number?,
	ok: boolean?,
	result: any,
	-- The failure goes to the waiter as it is.
	raw: boolean?,
	on_cancel: (() -> ())?,
	-- A module works on it. The engine then gives the call and the task the same number.
	called: boolean?,
}

type TaskRecord = {
	scope: Scope,
	thread: thread,
	done: boolean,
	cancelled: boolean,
	warned_branch_cancel: boolean?,
	active_token: number?,
	active_pending: PendingRecord?,
	fn: () -> (),
	-- Called when the task is closed before it ended by itself.
	on_closed: (() -> ())?,
	-- While spans are measured: how long it has waited, and since when it waits now.
	waited_us: number,
	yielded_us: number?,
	-- The same for CPU time, which others used meanwhile.
	others_cpu_us: number,
	yielded_cpu_us: number?,
}

local AWAIT_SENTINEL: any = table.freeze({})

local next_token = 0
local current_task: TaskRecord? = nil

local pending_by_id: { [number]: PendingRecord } = {}
local pending_by_handle: { [any]: PendingRecord } = setmetatable({}, { __mode = "k" }) :: any
local scope_by_handle: { [any]: Scope } = setmetatable({}, { __mode = "k" }) :: any
local pending_by_scope: { [Scope]: { [PendingRecord]: true } } = {}
local tasks_by_scope: { [Scope]: { [TaskRecord]: true } } = {}

local function validate_call_args(module: any, op: any, timeout_ms: any)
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

local function detach_pending(rec: PendingRecord)
	local set = pending_by_scope[rec.scope]
	if set then
		set[rec] = nil
	end
end

local function detach_task(task: TaskRecord)
	local set = tasks_by_scope[task.scope]
	if set then
		set[task] = nil
	end
end

local function close_task(task: TaskRecord)
	task.done = true
	task.cancelled = true
	task.active_token = nil
	task.active_pending = nil
	detach_task(task)
	if coroutine.status(task.thread) == "suspended" then
		coroutine.close(task.thread)
	end
	local on_closed = task.on_closed
	if on_closed then
		task.on_closed = nil
		on_closed()
	end
end

local function warn_if_branch_cancelled(task: TaskRecord)
	if
		host.debug
		and task.scope.parent ~= nil
		and not task.done
		and not task.cancelled
		and not task.warned_branch_cancel
		and task.active_pending ~= nil
	then
		task.warned_branch_cancel = true
		host.warn(
			"spawned task cancelled while awaiting because its owning branch unmounted; pass { scope = 'root' } or use ui.spawn_in(scope, fn) if it should outlive the branch"
		)
	end
end

local function cancel_pending(rec: PendingRecord, from_scope_close: boolean?)
	if rec.state == "cancelled" or rec.state == "consumed" then
		return
	end
	local state = rec.state
	local waiter = rec.waiter
	if from_scope_close and waiter and waiter.active_pending == rec then
		warn_if_branch_cancelled(waiter)
	end
	rec.state = "cancelled"
	rec.waiter = nil
	rec.token = nil
	rec.result = nil
	detach_pending(rec)
	if waiter and waiter.active_pending == rec then
		close_task(waiter)
	end
	if state == "pending" or state == "awaited" then
		if rec.on_cancel then
			local cb = rec.on_cancel
			rec.on_cancel = nil
			cb()
		elseif pending_by_id[rec.task_id] == rec then
			pending_by_id[rec.task_id] = nil
			host.cancel_task(rec.task_id)
		end
	end
end

local function attach_pending(scope: Scope, rec: PendingRecord)
	local set = pending_by_scope[scope]
	if not set then
		set = {}
		pending_by_scope[scope] = set
		owner.add_cleanup(scope, function()
			local active = pending_by_scope[scope]
			pending_by_scope[scope] = nil
			if active then
				for item in active do
					cancel_pending(item, true)
				end
			end
		end)
	end
	set[rec] = true
end

local function cancel_task(task: TaskRecord)
	if task.done then
		return
	end
	local active_pending = task.active_pending
	close_task(task)
	if active_pending then
		cancel_pending(active_pending)
	end
end

local function attach_task(scope: Scope, task: TaskRecord)
	local set = tasks_by_scope[scope]
	if not set then
		set = {}
		tasks_by_scope[scope] = set
		owner.add_cleanup(scope, function()
			local active = tasks_by_scope[scope]
			tasks_by_scope[scope] = nil
			if active then
				for item in active do
					warn_if_branch_cancelled(item)
					cancel_task(item)
				end
			end
		end)
	end
	set[task] = true
end

local function cleanup_wrong_outcome(outcome: host.ModuleOutcome)
	if outcome.kind == "pending" and outcome.task then
		host.cancel_task(outcome.task)
	elseif outcome.kind == "stream" and outcome.stream then
		host.close_stream(outcome.stream)
	end
end

local function has_module(name: string): boolean
	if type(name) ~= "string" then
		owner.raise("invalid_argument", `has_module expects a string, received {type(name)}`)
	end
	return host.has_module(name)
end

local function has_grant(grant: string): boolean
	if type(grant) ~= "string" then
		owner.raise("invalid_argument", `has_grant expects a string, received {type(grant)}`)
	end
	return host.has_grant(grant)
end

local function has_component(name: string): boolean
	if type(name) ~= "string" then
		owner.raise("invalid_argument", `has_component expects a string, received {type(name)}`)
	end
	return host.has_component(name)
end

-- `field` and `handle` are for methods. See `ui.luau`.
local function call_sync(
	module: string,
	op: number,
	args: any,
	timeout_ms: number?,
	field: string?,
	handle: any
): any
	local scope = owner.sync_scope("call_sync")
	validate_call_args(module, op, timeout_ms)
	local outcome, code, message =
		host.call_module(owner.host_owner(scope), module, op, args, timeout_ms, field, handle)
	if not outcome then
		return owner.raise(code or "internal", message or "refused")
	end
	if outcome.kind ~= "ready" then
		cleanup_wrong_outcome(outcome)
		return owner.raise("internal", `sync operation returned {outcome.kind}`)
	end
	return outcome.value
end

local function call_async(
	module: string,
	op: number,
	args: any,
	timeout_ms: number?,
	field: string?,
	receiver: any
): Pending<any>
	local scope = owner.task_scope("call_async")
	validate_call_args(module, op, timeout_ms)
	local owner_id = owner.host_owner(scope)
	local outcome, code, message =
		host.call_module(owner_id, module, op, args, timeout_ms, field, receiver)
	if not outcome then
		return owner.raise(code or "internal", message or "refused")
	end
	if outcome.kind ~= "pending" or not outcome.task then
		cleanup_wrong_outcome(outcome)
		return owner.raise("internal", `async operation returned {outcome.kind}`)
	end
	local rec: PendingRecord = {
		task_id = outcome.task,
		owner_id = owner_id,
		scope = scope,
		state = "pending",
		waiter = nil,
		token = nil,
		ok = nil,
		result = nil,
		called = true,
	}
	pending_by_id[rec.task_id] = rec
	attach_pending(scope, rec)
	local handle: Pending<any> = {
		kind = "pending" :: "pending",
		cancel = function()
			if owner.now.pure then
				owner.raise("invalid_argument", "cancel can't be called in a getter or computed")
			end
			cancel_pending(rec)
		end,
	}
	table.freeze(handle)
	pending_by_handle[handle] = rec
	return handle
end

-- What native log lines name as their cause. Nil for a pending handle that no module works on.
local function call_id(handle: Pending<any>): number?
	local rec = pending_by_handle[handle]
	if not rec then
		return owner.raise("invalid_argument", "call_id expects a pending handle")
	end
	return if rec.called then rec.task_id else nil
end

local function fault_to_failure(fault: any): owner.Failure
	if type(fault) == "table" and type(fault.code) == "string" then
		if type(fault.message) == "string" and fault.message ~= "" then
			return owner.new_failure(fault.code, "task", fault.message, true)
		end
		local incident = if type(fault.incident) == "string" then fault.incident else "0"
		return owner.new_failure(fault.code, "task", `{fault.code} in task ({incident})`, true)
	end
	return owner.new_failure("internal", "task", "task failed", true)
end

local function deliver_await_result(ok: boolean, payload: any, raw: boolean?): any
	if ok then
		return payload
	elseif raw then
		error(payload, 0)
	end
	error(fault_to_failure(payload), 0)
end

local function await<T>(handle: Pending<T>): T
	local task = current_task
	if not task or coroutine.running() ~= task.thread or not coroutine.isyieldable() then
		return owner.raise("invalid_argument", "await can only be used inside spawn")
	end
	if task.cancelled or task.done or task.scope.closed then
		return owner.raise("cancelled", "this task was cancelled")
	end
	local rec = pending_by_handle[handle]
	if not rec then
		return owner.raise("invalid_argument", "await expects a pending handle")
	end
	if rec.state == "consumed" or rec.state == "awaited" then
		return owner.raise("stale_handle", "this pending handle was already awaited")
	end
	if rec.state == "cancelled" or rec.scope.closed then
		return owner.raise("cancelled", "this pending handle was cancelled")
	end
	if rec.state == "resolved" then
		local ok = rec.ok == true
		local result = rec.result
		rec.state = "consumed"
		rec.result = nil
		detach_pending(rec)
		return deliver_await_result(ok, result, rec.raw)
	end
	next_token += 1
	local token = next_token
	rec.state = "awaited"
	rec.waiter = task
	rec.token = token
	task.active_token = token
	task.active_pending = rec
	local ok, payload = coroutine.yield(AWAIT_SENTINEL, token)
	return deliver_await_result(ok, payload, rec.raw)
end

local function step_task(task: TaskRecord, ...: any)
	if task.done or task.cancelled or task.scope.closed then
		return
	end
	local now = owner.now
	local prev_scope, prev_task_scope = now.scope, now.task_scope
	local prev_reader, prev_pure = now.reader, now.pure
	local prev_phase, prev_untracked = now.phase, now.untracked
	local prev_task = current_task

	now.scope = nil
	now.task_scope = task.scope
	now.reader = nil
	now.pure = false
	now.phase = "task"
	now.untracked = true
	current_task = task

	local resumed: number?, resumed_cpu: number?
	if now.measured then
		resumed, resumed_cpu = host.start_span("task", task.fn)
	end
	local since = task.yielded_us
	local waited = if resumed and since then math.max(0, resumed - since) else 0
	task.waited_us += waited
	if resumed_cpu and task.yielded_cpu_us then
		task.others_cpu_us += math.max(0, resumed_cpu - task.yielded_cpu_us)
	end
	local ok, first, second = coroutine.resume(task.thread, ...)
	local failure = if ok then nil else owner.to_failure(first, "task")
	if resumed then
		host.span("task", task.fn, resumed - waited, waited, failure and failure.code)
		task.yielded_us, task.yielded_cpu_us = host.clock_us()
	end

	current_task = prev_task
	now.scope, now.task_scope = prev_scope, prev_task_scope
	now.reader, now.pure = prev_reader, prev_pure
	now.phase, now.untracked = prev_phase, prev_untracked

	if task.cancelled or task.scope.closed then
		local active_pending = task.active_pending
		close_task(task)
		if active_pending then
			cancel_pending(active_pending)
		end
		return
	end

	if not ok then
		local active_pending = task.active_pending
		task.done = true
		task.active_token = nil
		task.active_pending = nil
		detach_task(task)
		if active_pending then
			cancel_pending(active_pending)
		end
		if not task.cancelled and not task.scope.closed then
			task.scope.boundary.fail(failure :: owner.Failure)
		end
		return
	end

	if coroutine.status(task.thread) == "dead" then
		local active_pending = task.active_pending
		task.done = true
		task.active_token = nil
		task.active_pending = nil
		detach_task(task)
		if active_pending then
			cancel_pending(active_pending)
		end
		return
	end

	-- Only yields originating from `await` are permitted inside a spawned task.
	if not rawequal(first, AWAIT_SENTINEL) or second ~= task.active_token then
		cancel_task(task)
		if not task.scope.closed then
			task.scope.boundary.fail(
				owner.new_failure("script", "task", "can't yield directly inside a task; use await", true)
			)
		end
	end
end

-- Runs `fn` as one measured piece of work. It may wait, which counts separately.
local function span<T>(name: string, fn: () -> T): T
	local now = owner.now
	local task = current_task
	local mine = task ~= nil and coroutine.running() == task.thread
	local started, cpu_us = host.start_span("custom", name)
	local waited = if task and mine then task.waited_us else 0
	local others = if task and mine then task.others_cpu_us else 0
	local ok, result
	if mine then
		ok, result = pcall(fn)
	else
		ok, result = owner.run_in(
			now.scope,
			now.task_scope,
			now.reader,
			now.pure,
			now.untracked,
			now.phase,
			fn
		)
	end
	local code = if ok then nil else owner.to_failure(result, now.phase).code
	local wait_us = if task and mine then task.waited_us - waited else 0
	if cpu_us and task and mine then
		cpu_us += task.others_cpu_us - others
	end
	host.span("custom", name, started, wait_us, code, cpu_us)
	if not ok then
		error(result, 0)
	end
	return result
end

local function root_of(scope: Scope): Scope
	local current = scope
	while current.parent ~= nil do
		current = current.parent
	end
	return current
end

local function current_scope(): ScopeHandle
	local scope = owner.task_scope("current_scope")
	local handle: ScopeHandle = table.freeze({ kind = "scope" :: "scope" })
	scope_by_handle[handle] = scope
	return handle
end

local function resolve_spawn_scope(options: SpawnOptions?): Scope
	local active = owner.task_scope("spawn")
	if options == nil then
		return active
	end
	if type(options) ~= "table" then
		owner.raise("invalid_argument", `spawn options must be a table, received {type(options)}`)
	end
	local requested = (options :: any).scope
	if requested == nil or requested == "current" then
		return active
	end
	if requested == "root" then
		return root_of(active)
	end
	local captured = scope_by_handle[requested]
	if not captured then
		owner.raise("invalid_argument", "spawn options.scope must be 'current', 'root', or a handle from ui.current_scope()")
	end
	if captured.closed then
		owner.raise("cancelled", "cannot spawn into a closed scope")
	end
	return captured
end

local function start_task(fn: () -> (), options: SpawnOptions?, on_closed: (() -> ())?): TaskHandle
	local scope = resolve_spawn_scope(options)
	if type(fn) ~= "function" then
		owner.raise("invalid_argument", `spawn expects a function, received {type(fn)}`)
	end
	local task: TaskRecord = {
		scope = scope,
		thread = coroutine.create(fn),
		done = false,
		cancelled = false,
		active_token = nil,
		active_pending = nil,
		fn = fn,
		on_closed = on_closed,
		waited_us = 0,
		others_cpu_us = 0,
	}
	attach_task(scope, task)
	step_task(task)
	return table.freeze({
		cancel = function()
			if owner.now.pure then
				owner.raise("invalid_argument", "cancel can't be called in a getter or computed")
			end
			cancel_task(task)
		end,
		done = function(): boolean
			return task.done
		end,
	})
end

local function spawn(fn: () -> (), options: SpawnOptions?): TaskHandle
	return start_task(fn, options)
end

-- A task ends without an error when what it awaits is cancelled, or its scope ends. `on_closed`
-- hears of that. It isn't called after `fn` returned or failed.
local function spawn_watched(fn: () -> (), on_closed: () -> ()): TaskHandle
	return start_task(fn, nil, on_closed)
end

local function spawn_in(scope: ScopeHandle, fn: () -> ()): TaskHandle
	return spawn(fn, { scope = scope })
end

local function on_task_resolved(task_id: number, owner_id: number, ok: boolean, payload: any)
	local rec = pending_by_id[task_id]
	if not rec then
		return
	end
	pending_by_id[task_id] = nil
	if rec.owner_id ~= owner_id or rec.scope.closed then
		cancel_pending(rec)
		return
	end
	if rec.state == "pending" then
		rec.state = "resolved"
		rec.ok = ok
		rec.result = payload
		return
	end
	if rec.state ~= "awaited" then
		detach_pending(rec)
		return
	end
	local waiter = rec.waiter
	local token = rec.token
	rec.state = "consumed"
	rec.waiter = nil
	rec.token = nil
	detach_pending(rec)
	if
		not waiter
		or waiter.done
		or waiter.cancelled
		or waiter.scope.closed
		or waiter.active_token ~= token
		or coroutine.status(waiter.thread) ~= "suspended"
	then
		return
	end
	waiter.active_token = nil
	waiter.active_pending = nil
	signals.batch(function()
		step_task(waiter, ok, payload)
	end)
end

local function schedule_timer_pending(
	delay_ms: number,
	pause_when_detached: boolean
): Pending<number>
	local scope = owner.task_scope("sleep")
	if
		type(delay_ms) ~= "number"
		or delay_ms ~= delay_ms
		or delay_ms < 0
		or delay_ms == math.huge
	then
		return owner.raise("invalid_argument", "sleep delay_ms must be a non-negative finite number")
	end
	local owner_id = owner.host_owner(scope)
	local ms = math.floor(delay_ms)
	local task_id, code, message = host.schedule_timer(owner_id, ms, pause_when_detached)
	if not task_id then
		return owner.raise(code or "internal", message or "refused")
	end
	local rec: PendingRecord = {
		task_id = task_id,
		owner_id = owner_id,
		scope = scope,
		state = "pending",
		waiter = nil,
		token = nil,
		ok = nil,
		result = nil,
	}
	pending_by_id[rec.task_id] = rec
	attach_pending(scope, rec)
	local handle: Pending<number> = {
		kind = "pending" :: "pending",
		cancel = function()
			if owner.now.pure then
				owner.raise("invalid_argument", "cancel can't be called in a getter or computed")
			end
			cancel_pending(rec)
		end,
	}
	table.freeze(handle)
	pending_by_handle[handle] = rec
	return handle
end

local function sleep(ms: number): Pending<number>
	return schedule_timer_pending(ms, false)
end

local function clock(interval_ms: number?): () -> number
	local scope = owner.task_scope("clock")
	local raw = if interval_ms == nil then 1000 else interval_ms
	if type(raw) ~= "number" or raw ~= raw or raw <= 0 or raw == math.huge then
		return owner.raise("invalid_argument", "clock interval_ms must be a positive finite number")
	end
	local interval = math.max(100, math.floor(raw))
	local now, set_now = signals.signal(host.wall_ms())
	spawn(function()
		while not scope.closed do
			local current = host.wall_ms()
			local rem = current % interval
			local delay = if rem == 0 then interval else interval - rem
			local tick = await(schedule_timer_pending(delay, true))
			set_now(tick)
		end
	end)
	return now
end

-- With `raw`, a failure reaches the waiter as it is, not as a fault of the engine.
local function deferred<T>(on_cancel: (() -> ())?): (Pending<T>, (boolean, any, boolean?) -> ())
	local scope = owner.task_scope("deferred")
	local owner_id = owner.host_owner(scope)
	local rec: PendingRecord = {
		task_id = 0,
		owner_id = owner_id,
		scope = scope,
		state = "pending",
		waiter = nil,
		token = nil,
		ok = nil,
		result = nil,
		on_cancel = on_cancel,
	}
	attach_pending(scope, rec)
	local handle: Pending<T> = {
		kind = "pending" :: "pending",
		cancel = function()
			if owner.now.pure then
				owner.raise("invalid_argument", "cancel can't be called in a getter or computed")
			end
			cancel_pending(rec)
		end,
	}
	table.freeze(handle)
	pending_by_handle[handle] = rec
	local function settle(ok: boolean, payload: any, raw: boolean?)
		if rec.state == "cancelled" or rec.state == "consumed" then
			return
		end
		rec.on_cancel = nil
		if rec.scope.closed then
			cancel_pending(rec)
			return
		end
		rec.raw = raw
		if rec.state == "pending" then
			rec.state = "resolved"
			rec.ok = ok
			rec.result = payload
			-- Nobody may ever wait for it, so its scope mustn't keep it.
			detach_pending(rec)
			return
		end
		if rec.state ~= "awaited" then
			detach_pending(rec)
			return
		end
		local waiter = rec.waiter
		local token = rec.token
		rec.state = "consumed"
		rec.waiter = nil
		rec.token = nil
		detach_pending(rec)
		if
			not waiter
			or waiter.done
			or waiter.cancelled
			or waiter.scope.closed
			or waiter.active_token ~= token
			or coroutine.status(waiter.thread) ~= "suspended"
		then
			return
		end
		waiter.active_token = nil
		waiter.active_pending = nil
		signals.batch(function()
			step_task(waiter, ok, payload)
		end)
	end
	return handle, settle
end

return {
	has_module = has_module,
	has_grant = has_grant,
	has_component = has_component,
	call_sync = call_sync,
	call_async = call_async,
	call_id = call_id,
	deferred = deferred,
	spawn = spawn,
	spawn_in = spawn_in,
	spawn_watched = spawn_watched,
	current_scope = current_scope,
	await = await,
	sleep = sleep,
	clock = clock,
	span = span,
	on_task_resolved = on_task_resolved,
}
