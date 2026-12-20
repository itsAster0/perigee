--!strict
-- Branches that come and go. Each builds its content in a scope of its own, at the end of the
-- turn, when its place in the tree is known.

local host = require("@perigee/ui")
local nodes = require("@perigee/nodes")
local owner = require("@perigee/owner")
local signals = require("@perigee/signals")

type Node = nodes.Node
type Slot = nodes.Slot
type Scope = owner.Scope

-- Runs `step` whenever what it reads has changed. Failures go to the surrounding boundary.
local function react(scope: Scope, step: () -> ())
	signals.schedule(function(reader)
		local context: owner.Context = { scope = scope, reader = reader, phase = "setup" }
		local ok, failure = owner.run(context, step)
		if not ok then
			scope.boundary.fail(failure)
		end
	end)
end

-- Reads without following, as part of a step.
local function aside<T>(scope: Scope, phase: owner.Phase, fn: (...any) -> T, ...: any): T
	local ok, result = owner.run({ scope = scope, pure = true, phase = phase }, fn, ...)
	if not ok then
		error(result, 0)
	end
	return result
end

local function Show(props: { read when: () -> boolean, read render: () -> Node }): Node
	nodes.check("Show", props, { "when", "render" })
	local when, render = props.when, props.render
	local node, region = nodes.new()
	local scope = region.scope
	local shown = signals.computed(function()
		return if when() then true else false
	end)
	local branch: Scope?
	react(scope, function()
		local visible = shown()
		if branch then
			owner.close(branch)
			branch = nil
			region.items = {}
		end
		if visible then
			local inner = owner.open(scope)
			branch = inner
			local ok, slot = nodes.build(inner, "what Show renders", render)
			if not ok then
				error(slot, 0)
			end
			nodes.fill(region, { slot })
		end
	end)
	return node
end

type Row = { scope: Scope, slot: Slot, item: any, set: (any) -> () }

-- Presses that were meant for the old item must not reach the new one.
local function rebind(scope: Scope)
	for _, id in scope.bound do
		local handlers = owner.handlers[id]
		if handlers then
			local events = 0
			for event in handlers do
				events += bit32.lshift(1, event - 1)
			end
			owner.expect(host.bind(id, events))
		end
	end
	local child = scope.last
	while child do
		rebind(child)
		child = child.prev
	end
end

local function For(props: {
	read each: () -> { any },
	read key: (any) -> string | number,
	read render: (item: () -> any) -> Node,
}): Node
	nodes.check("For", props, { "each", "key", "render" })
	local each, key, render = props.each, props.key, props.render
	local node, region = nodes.new()
	local scope = region.scope
	local rows: { [string | number]: Row } = {}

	-- Checks the whole list before anything changes.
	local function read_keys(items: any): { string | number }
		if type(items) ~= "table" then
			owner.raise("invalid_prop", `For · each · expected a list, received {type(items)}`, each)
		end
		local keys: { string | number } = {}
		local seen: { [string | number]: number } = {}
		local count = 0
		for _ in items do
			count += 1
		end
		for at = 1, count do
			local item = items[at]
			if item == nil then
				owner.raise("invalid_prop", `For · each · item {at} is missing`, each)
			end
			local found: any = aside(scope, "setup", key, item)
			if (type(found) ~= "string" and type(found) ~= "number") or found ~= found then
				local message = `For · key · item {at} needs a string or number, received {type(found)}`
				owner.raise("invalid_prop", message, key)
			end
			local twin = seen[found]
			if twin then
				-- The key itself may be private.
				owner.raise("duplicate_key", `For · key · items {twin} and {at} have the same key`, key)
			end
			seen[found] = at
			keys[at] = found
		end
		return keys
	end

	react(scope, function()
		local items = each()
		local keys = read_keys(items)
		local kept: { [string | number]: Row } = {}
		for _, name in keys do
			kept[name] = rows[name]
		end
		for at = #region.items, 1, -1 do
			local name = region.items[at].key
			if name ~= nil and not kept[name] then
				owner.close(rows[name].scope)
			end
		end
		rows = kept
		local order: { Slot } = {}
		for at, name in keys do
			local item = items[at]
			local row = kept[name]
			if not row then
				local inner = owner.open(scope)
				local get, set = signals.signal(item)
				local ok, slot = nodes.build(inner, "a row", render, get)
				if not ok then
					error(slot, 0)
				end
				slot.key = name
				row = { scope = inner, slot = slot, item = item, set = set }
				kept[name] = row
			elseif not rawequal(row.item, item) then
				row.item = item
				row.set(item)
				rebind(row.scope)
			end
			order[at] = row.slot
		end
		nodes.arrange(region, order)
	end)
	return node
end

-- Resets that a fallback asked for. They wait for the next turn.
local requested: { () -> () } = {}

local function Catch(props: {
	read render: () -> Node,
	read fallback: (fault: any, reset: () -> ()) -> Node,
}): Node
	nodes.check("Catch", props, { "render", "fallback" })
	local render, fallback = props.render, props.fallback
	local node, region = nodes.new()
	local scope = region.scope
	local attempt: () -> ()

	local function recover(failure: owner.Failure)
		region.items = {}
		local fault = table.freeze({
			code = failure.code,
			phase = failure.phase,
			incident = owner.report(failure),
		})
		-- Nothing catches a fallback, or one broken screen could replace another forever.
		local inner = owner.open(scope, owner.terminal)
		local used = false
		local function reset()
			if used or inner.closed or owner.now.phase ~= "event" then
				return
			end
			used = true
			table.insert(requested, function()
				if not inner.closed then
					owner.close(inner)
					region.items = {}
					attempt()
				end
			end)
			host.request_turn()
		end
		local ok, result = nodes.build(inner, "the fallback", fallback, fault, reset)
		if ok then
			ok, result = owner.run({ scope = inner, phase = "setup" }, nodes.fill, region, { result })
		end
		if not ok then
			owner.terminal.fail(result)
		end
	end

	function attempt()
		local inner: Scope
		local boundary = {
			fail = function(failure: owner.Failure)
				if not inner.closed then
					owner.close(inner)
					recover(failure)
				end
			end,
		}
		inner = owner.open(scope, boundary)
		local ok, result = nodes.build(inner, "what Catch renders", render)
		if ok then
			ok, result = owner.run({ scope = inner, phase = "setup" }, nodes.fill, region, { result })
		end
		if not ok then
			boundary.fail(result)
		end
	end

	react(scope, attempt)
	return node
end

local function run_resets()
	local round = requested
	requested = {}
	for _, reset in round do
		reset()
	end
end

return { Show = Show, For = For, Catch = Catch, run_resets = run_resets }
