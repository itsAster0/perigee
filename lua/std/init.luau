--!strict
-- Where the engine enters. Each function handles one turn completely and returns nothing, or
-- what ended the mount.

local env = require("@perigee/env")
local flow = require("@perigee/flow")
local host = require("@perigee/ui")
local nodes = require("@perigee/nodes")
local owner = require("@perigee/owner")
local signals = require("@perigee/signals")

local inspect_mod: typeof(require("@perigee/inspect"))? = nil
local streams_mod: typeof(require("@perigee/streams"))? = nil
local tasks_mod: typeof(require("@perigee/tasks"))? = nil

local function load_inspect(): typeof(require("@perigee/inspect"))
	if not inspect_mod then
		inspect_mod = require("@perigee/inspect")
	end
	return inspect_mod :: any
end

local function load_streams(): typeof(require("@perigee/streams"))
	if not streams_mod then
		streams_mod = require("@perigee/streams")
	end
	return streams_mod :: any
end

local function load_tasks(): typeof(require("@perigee/tasks"))
	if not tasks_mod then
		tasks_mod = require("@perigee/tasks")
	end
	return tasks_mod :: any
end

local root = owner.open()
root.host = 0
local surface = nodes.surface(root)
-- What the host shows on this screen. The setup function gets the getter.
local data, set_data = signals.signal(nil :: any)

local function finish(): (string?, string?, string?, boolean?)
	if not owner.now.fatal then
		signals.flush()
	end
	local fatal = owner.now.fatal
	if fatal then
		return fatal.code, fatal.phase, fatal.message, fatal.safe
	end
	return nil, nil, nil, nil
end

local function mount(setup: (input: () -> any) -> nodes.Node)
	local ok, result = nodes.build(root, "what the screen returns", setup, data)
	if ok then
		ok, result = owner.run({ scope = root, phase = "setup" }, nodes.fill, surface, { result })
	end
	if not ok then
		owner.terminal.fail(result)
	end
	return finish()
end

local function event(node: number, id: number, payload: any)
	local handlers = owner.handlers[node]
	local handler = handlers and handlers[id]
	if handler then
		local started = if owner.now.measured then host.start_span("event", handler.call) else nil
		local ok, failure =
			owner.run({ task_scope = handler.scope, phase = "event" }, handler.call, payload)
		if started then
			host.span("event", handler.call, started, 0, if ok then nil else failure.code)
		end
		if not ok then
			handler.boundary.fail(failure)
		end
	end
	return finish()
end

local function input(value: any)
	set_data(value)
	return finish()
end

local function update_env(value: any)
	env.update(value)
	return finish()
end

-- Something asked for this turn earlier.
local function again()
	local ok, failure = owner.run({ phase = "setup" }, flow.run_resets)
	if not ok then
		owner.terminal.fail(failure)
	end
	return finish()
end

local function on_task_resolved(task_id: number, owner_id: number, ok: boolean, payload: any)
	load_tasks().on_task_resolved(task_id, owner_id, ok, payload)
	return finish()
end

local function on_stream_update(stream_id: number, owner_id: number, event_data: any)
	load_streams().on_stream_update(stream_id, owner_id, event_data)
	return finish()
end

local function restore(value: any)
	owner.swap.restored = value
	return finish()
end

local function export_state(): any
	local exporter = owner.swap.exporter
	if type(exporter) ~= "function" then
		return nil
	end
	local ok, result = owner.run({ phase = "effect", untracked = true }, exporter)
	if not ok then
		return nil
	end
	return result
end

local function debug_inspect(): typeof(load_inspect().snapshot())
	if not host.debug then
		return nil
	end
	return load_inspect().snapshot()
end

local function measure(spans: boolean)
	owner.now.measured = spans
end

local function dispose()
	owner.swap.exporter = nil
	owner.swap.restored = nil
	owner.close(root)
end

return {
	mount = mount,
	event = event,
	input = input,
	env = update_env,
	again = again,
	on_task_resolved = on_task_resolved,
	on_stream_update = on_stream_update,
	restore = restore,
	export_state = export_state,
	debug_inspect = debug_inspect,
	measure = measure,
	dispose = dispose,
}
