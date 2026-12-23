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

local SHOW_FIELDS = { "when", "render" }
local FOR_FIELDS = { "each", "key", "render" }
local SWAP_FIELDS = { "key", "render" }
local SWAP_OPTIONS = { "transition", "direction", "spec" }
local CATCH_FIELDS = { "render", "fallback" }
local DIRECTIONS: { [string]: true } = { forward = true, backward = true }

-- Runs `step` whenever what it reads has changed. Failures go to the surrounding boundary.
local function react(scope: Scope, step: () -> ())
	signals.schedule(function(reader)
		local ok, failure = owner.run_in(scope, nil, reader, false, false, "setup", step)
		if not ok then
			scope.boundary.fail(failure)
		end
	end)
end

-- A page of a navigation stack goes by its route, which is a name in the code. Every other row goes
-- by the function that renders it.
local function site_of(item: any, render: any): any
	if owner.now.measured and type(item) == "table" then
		local route = rawget(item, "route")
		if type(route) == "string" and rawget(item, "instance_id") ~= nil then
			return `nav.{route}`
		end
	end
	return render
end

local function Show(props: {
	read when: () -> boolean,
	read render: () -> Node,
	read enter: string?,
	read exit: string?,
	read spec: string?,
}): Node
	nodes.check("Show", props, SHOW_FIELDS, nodes.PRESENCE_FIELDS)
	local when, render = props.when, props.render
	local node, region = nodes.new()
	region.presence = nodes.read_presence("Show", props)
	-- What is there from the start doesn't animate in.
	local started = false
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
			region.items = nodes.empty_items
		end
		if visible then
			local inner = owner.open(scope)
			branch = inner
			local ok, slot = nodes.build(inner, "what Show renders", render)
			if not ok then
				error(slot, 0)
			end
			slot.entering = started
			started = true
			nodes.fill(region, { slot })
		end
		started = true
	end)
	return node
end

-- One branch at a time, rebuilt when its key changes.
local function Swap(props: {
	read key: () -> any,
	read render: (any) -> Node,
	read transition: string?,
	read direction: any?,
	read spec: string?,
}): Node
	nodes.check("Swap", props, SWAP_FIELDS, SWAP_OPTIONS)
	local key, render = props.key, props.render
	local transition = props.transition or "fade"
	nodes.one_of("Swap", "transition", transition, nodes.EFFECTS)
	local spec = props.spec
	if spec ~= nil then
		nodes.one_of("Swap", "spec", spec, nodes.SPRINGS)
	end
	local direction = props.direction
	local node, region = nodes.new()
	local scope = region.scope
	local branch: Scope?
	local current: any

	local function way(next_key: any): string
		local found: any = direction
		if type(found) == "function" then
			found = signals.untrack(found)
		end
		if found ~= nil then
			if type(found) ~= "string" or not DIRECTIONS[found] then
				owner.raise("invalid_prop", "Swap · direction · expected forward or backward")
			end
			return found
		end
		-- Numbers have an order of their own.
		if type(next_key) == "number" and type(current) == "number" and next_key < current then
			return "backward"
		end
		return "forward"
	end

	react(scope, function()
		local next_key = key()
		if branch and rawequal(next_key, current) then
			return
		end
		local entering = branch ~= nil
		region.presence = {
			enter = transition,
			exit = transition,
			spec = spec,
			direction = way(next_key),
		}
		current = next_key
		if branch then
			owner.close(branch)
			branch = nil
			region.items = nodes.empty_items
		end
		local inner = owner.open(scope)
		branch = inner
		local ok, slot = nodes.build(inner, "what Swap renders", render, next_key)
		if not ok then
			error(slot, 0)
		end
		slot.entering = entering
		nodes.fill(region, { slot })
	end)
	return node
end

type Row = { scope: Scope, slot: Slot, item: any, set: (any) -> () }

-- Presses that were meant for the old item must not reach the new one.
local function rebind(scope: Scope)
	local bound = scope.bound
	if bound then
		for _, id in bound do
			local handlers = owner.handlers[id]
			if handlers then
				local events = 0
				for event in handlers do
					events += bit32.lshift(1, event - 1)
				end
				owner.expect(host.bind(id, events))
			end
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
	read enter: string?,
	read exit: string?,
	read spec: string?,
}): Node
	nodes.check("For", props, FOR_FIELDS, nodes.PRESENCE_FIELDS)
	local each, key, render = props.each, props.key, props.render
	local node, region = nodes.new()
	region.presence = nodes.read_presence("For", props)
	local started = false
	local scope = region.scope
	local rows: { [string | number]: Row } = {}
	local scratch_keys: { string | number } = {}
	local scratch_seen: { [string | number]: number } = {}
	local scratch_kept: { [string | number]: Row } = {}
	-- The items that the rows show now, in order, and where the next list differs.
	local shown: { any } = {}
	local moved: { number } = {}

	-- Checks the whole list in one protected pure scope instead of per-item `owner.run`.
	local function read_keys_inner(items: { any }, count: number): { string | number }
		table.clear(scratch_keys)
		table.clear(scratch_seen)
		for at = 1, count do
			local item = items[at]
			if item == nil then
				owner.raise("invalid_prop", `For · each · item {at} is missing`, each)
			end
			local found: any = key(item)
			if (type(found) ~= "string" and type(found) ~= "number") or found ~= found then
				local message = `For · key · item {at} needs a string or number, received {type(found)}`
				owner.raise("invalid_prop", message, key)
			end
			local twin = scratch_seen[found]
			if twin then
				-- The key itself may be private.
				owner.raise("duplicate_key", `For · key · items {twin} and {at} have the same key`, key)
			end
			scratch_seen[found] = at
			scratch_keys[at] = found
		end
		return scratch_keys
	end

	local function read_keys(items: any): { string | number }
		if type(items) ~= "table" then
			owner.raise("invalid_prop", `For · each · expected a list, received {type(items)}`, each)
		end
		-- O(1) dense-array length check; falls back to full iteration only if extra/non-dense keys exist.
		local count = #items
		if next(items, if count > 0 then count else nil) ~= nil then
			count = 0
			for _ in items do
				count += 1
			end
		end
		if count == 0 then
			table.clear(scratch_keys)
			return scratch_keys
		end
		local ok, result = owner.run_in(scope, nil, nil, true, false, "setup", read_keys_inner, items, count)
		if not ok then
			error(result, 0)
		end
		return result
	end

	local function keeps_keys(items: { any }, found: number): boolean
		for index = 1, found do
			local at = moved[index]
			local item = items[at]
			if item == nil or key(item) ~= region.items[at].key then
				return false
			end
		end
		return true
	end

	-- Most updates change a few rows and keep the order. Asks only those rows for their keys. The
	-- others show the same item, so their keys are the same. Returns false if there is more to do.
	local function update_in_place(items: any): boolean
		local count = #shown
		if
			count == 0
			or type(items) ~= "table"
			or #items ~= count
			or next(items, count) ~= nil
		then
			return false
		end
		local found = 0
		for at = 1, count do
			if
				not rawequal(shown[at], items[at])
				and not signals.same_item(shown[at], items[at])
			then
				found += 1
				moved[found] = at
			end
		end
		if found == 0 then
			return true
		end
		local ok, same =
			owner.run_in(scope, nil, nil, true, false, "setup", keeps_keys, items, found)
		-- The whole check finds the failure again and names the item.
		if not ok or not same then
			return false
		end
		for index = 1, found do
			local at = moved[index]
			local item = items[at]
			local row = rows[region.items[at].key :: any]
			shown[at] = item
			row.item = item
			row.set(item)
			rebind(row.scope)
		end
		return true
	end

	react(scope, function()
		local items = each()
		if update_in_place(items) then
			return
		end
		-- If a row fails to build, the next update has to look at everything.
		table.clear(shown)
		local keys = read_keys(items)
		local count = #keys
		local prev_items = region.items
		local prev_count = #prev_items
		local order_changed = count ~= prev_count
		local kept = scratch_kept
		table.clear(kept)
		if prev_count > 0 then
			for at = 1, count do
				local name = keys[at]
				kept[name] = rows[name]
				if not order_changed and prev_items[at].key ~= name then
					order_changed = true
				end
			end
			for at = prev_count, 1, -1 do
				local name = prev_items[at].key
				if name ~= nil and not kept[name] then
					owner.close(rows[name].scope)
				end
			end
		end
		-- Swap `rows` and `scratch_kept` to avoid allocating a fresh map on every reconciliation,
		-- and clear `scratch_kept` immediately so retired row scopes/signals can be GC'd.
		scratch_kept = rows
		table.clear(scratch_kept)
		rows = kept
		if not order_changed then
			for at = 1, count do
				local name = keys[at]
				local item = items[at]
				local row = kept[name]
				if
					not rawequal(row.item, item)
					and not signals.same_item(row.item, item)
				then
					row.item = item
					row.set(item)
					rebind(row.scope)
				end
			end
			table.move(items, 1, count, 1, shown)
			return
		end
		local order: { Slot } = table.create(count) :: any
		for at = 1, count do
			local name = keys[at]
			local item = items[at]
			local row = kept[name]
			if not row then
				local inner = owner.open(scope)
				local get, set = signals.signal(item)
				local ok, slot = nodes.build_as(site_of(item, render), inner, "a row", render, get)
				if not ok then
					error(slot, 0)
				end
				slot.key = name
				slot.entering = started
				row = { scope = inner, slot = slot, item = item, set = set }
				kept[name] = row
			elseif
				not rawequal(row.item, item)
				and not signals.same_item(row.item, item)
			then
				row.item = item
				row.set(item)
				rebind(row.scope)
			end
			order[at] = row.slot
		end
		started = true
		nodes.arrange(region, order)
		table.move(items, 1, count, 1, shown)
	end)
	return node
end

-- Resets that a fallback asked for. They wait for the next turn.
local requested: { () -> () } = {}

local function Catch(props: {
	read render: () -> Node,
	read fallback: (fault: any, reset: () -> ()) -> Node,
}): Node
	nodes.check("Catch", props, CATCH_FIELDS)
	local render, fallback = props.render, props.fallback
	local node, region = nodes.new()
	local scope = region.scope
	local attempt: () -> ()

	local function recover(failure: owner.Failure)
		region.items = nodes.empty_items
		local incident = owner.report(failure)
		if host.debug then
			host.warn(`ui.Catch [{failure.code}/{failure.phase}] {failure.message}`)
		end
		local fault = table.freeze({
			code = failure.code,
			phase = failure.phase,
			incident = incident,
			message = if host.debug then failure.message else nil,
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
					region.items = nodes.empty_items
					attempt()
				end
			end)
			host.request_turn()
		end
		local ok, result = nodes.build(inner, "the fallback", fallback, fault, reset)
		if ok then
			ok, result = owner.run_in(inner, nil, nil, false, false, "setup", nodes.fill, region, { result })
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
			ok, result = owner.run_in(inner, nil, nil, false, false, "setup", nodes.fill, region, { result })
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

return { Show = Show, For = For, Swap = Swap, Catch = Catch, run_resets = run_resets }
