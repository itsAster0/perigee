--!strict
-- Where nodes are. `Show`, `For`, `Catch` and `Theme` add no node of their own. They are regions
-- between their neighbours, so a late branch has to find its place.

local host = require("@perigee/ui")
local inspect: typeof(require("@perigee/inspect"))? = if host.debug
	then require("@perigee/inspect")
	else nil
local owner = require("@perigee/owner")

-- What scripts hold. It tells them nothing.
export type Node = { read kind: "node" }

-- How what a region renders arrives and leaves. The renderer runs it.
export type Presence = {
	read enter: string?,
	read exit: string?,
	read spec: string?,
	read direction: string?,
}

export type Slot = {
	-- The engine's number, or nil for a region.
	id: number?,
	read scope: owner.Scope,
	up: Slot?,
	-- Its position in `up.items`.
	index: number,
	items: { Slot },
	-- What a `Theme` overrides for everything in it.
	override: any,
	themed: boolean,
	-- The springs a `Theme` replaces for everything in it, by shared prop.
	motion: { [number]: number }?,
	presence: Presence?,
	-- Came after its region was first filled, so it may animate in.
	entering: boolean?,
	-- The motion props the node has now.
	animated: { [number]: any }?,
	-- Something has it, or is about to.
	taken: boolean,
	-- Which row of a `For` it is.
	key: (string | number)?,
}

-- The shared prop that carries the overrides between a node and its parent, outermost first.
local THEME = 0xA001
-- Damping, then stiffness.
local SPRINGS: { [string]: number } = {
	fast_spatial = 0xA010,
	default_spatial = 0xA012,
	slow_spatial = 0xA014,
	fast_effects = 0xA016,
	default_effects = 0xA018,
	slow_effects = 0xA01A,
}
local ENTER = 0xA020
local EXIT = 0xA021
local PRESENCE_SPEC = 0xA022
local SWAP_DIRECTION = 0xA023

local slots: { [any]: Slot } = setmetatable({}, { __mode = "k" }) :: any
local EMPTY_ITEMS: { Slot } = table.freeze({}) :: any

local function new(id: number?): (Node, Slot)
	local scope = owner.current("a component")
	local slot: Slot = {
		id = id,
		scope = scope,
		index = 0,
		items = EMPTY_ITEMS,
		themed = false,
		taken = false,
	}
	local node: Node = table.freeze({ kind = "node" :: "node" })
	slots[node] = slot
	return node, slot
end

-- The surface, which holds the root.
local function surface(scope: owner.Scope): Slot
	return { id = 0, scope = scope, index = 0, items = EMPTY_ITEMS, themed = false, taken = false }
end

-- `what` names the place in messages, and `site` the function that gave the node.
local function take(node: any, what: string, site: any?): Slot
	local slot = slots[node]
	if not slot then
		local found = if node == nil then "nothing" else `a {type(node)}`
		owner.raise("invalid_child", `{what} must be a component, received {found}`, site)
	elseif slot.taken then
		owner.raise("invalid_child", `{what} is already in another place. Make a new one`, site)
	elseif slot.scope.closed then
		owner.raise("stale_handle", `{what} belongs to a branch that is gone`, site)
	end
	slot.taken = true
	return slot
end

-- Fast path for indexed children: avoids string interpolation unless an error is raised.
local function take_child(node: any, parent_name: string, index: number): Slot
	local slot = slots[node]
	if slot and not slot.taken and not slot.scope.closed then
		slot.taken = true
		return slot
	end
	return take(node, `child {index} of {parent_name}`)
end

local function parent_of(slot: Slot): number?
	local up = slot.up
	while up and not up.id do
		up = up.up
	end
	return if up then up.id else nil
end

local function first(slot: Slot): number?
	if slot.id then
		return slot.id
	end
	for _, item in slot.items do
		local id = first(item)
		if id then
			return id
		end
	end
	return nil
end

-- The node that comes after this place, in the same parent.
local function following(slot: Slot): number?
	local from = slot
	local up = slot.up
	while up do
		for at = from.index + 1, #up.items do
			local id = first(up.items[at])
			if id then
				return id
			end
		end
		if up.id then
			return nil
		end
		from, up = up, up.up
	end
	return nil
end

-- The nearest region that made new content decides how it arrives. The nearest one that names an
-- exit decides how it leaves.
local function wanted_motion(slot: Slot): { [number]: any }?
	local wanted: { [number]: any }? = nil
	local decided = false
	local from, up = slot, slot.up
	while up and not up.id do
		local springs, presence = up.motion, up.presence
		if springs or presence then
			local found: { [number]: any } = wanted or {}
			wanted = found
			if springs then
				for prop, value in springs do
					if found[prop] == nil then
						found[prop] = value
					end
				end
			end
			if presence then
				if not decided and from.entering and presence.enter then
					found[ENTER] = presence.enter
				end
				if found[EXIT] == nil and presence.exit then
					found[EXIT] = presence.exit
				end
				if (found[ENTER] or found[EXIT]) and found[PRESENCE_SPEC] == nil then
					found[PRESENCE_SPEC] = presence.spec
					found[SWAP_DIRECTION] = presence.direction
				end
			end
		end
		decided = decided or from.entering == true
		from, up = up, up.up
	end
	return wanted
end

local function set_motion(slot: Slot)
	local old, wanted = slot.animated, wanted_motion(slot)
	if not old and not wanted then
		return
	end
	local id = slot.id :: number
	if old then
		for prop in old do
			if not wanted or wanted[prop] == nil then
				owner.expect(host.reset(id, prop))
			end
		end
	end
	if wanted then
		for prop, value in wanted do
			if not old or old[prop] ~= value then
				owner.expect(host.set(id, prop, value, "Theme", "motion"))
			end
		end
	end
	slot.animated = wanted
end

local function set_theme(slot: Slot)
	set_motion(slot)
	local up = slot.up
	if not up or up.id then
		if slot.themed then
			slot.themed = false
			owner.expect(host.reset(slot.id :: number, THEME))
		end
		return
	end
	local overrides: { any }? = nil
	while up and not up.id do
		if up.override ~= nil then
			if overrides == nil then
				overrides = { up.override }
			else
				table.insert(overrides, 1, up.override)
			end
		end
		up = up.up
	end
	local id = slot.id :: number
	if overrides ~= nil then
		slot.themed = true
		owner.expect(host.set(id, THEME, overrides, "Theme", "override"))
	elseif slot.themed then
		slot.themed = false
		owner.expect(host.reset(id, THEME))
	end
end

local function collect_effective_overrides(slot: Slot): { { [string]: any } }
	local overrides: { { [string]: any } } = {}
	local up = slot.up
	while up do
		if up.override ~= nil then
			table.insert(overrides, 1, up.override)
		end
		up = up.up
	end
	return overrides
end

local function refresh_inspect_theme(slot: Slot)
	if not inspect then
		return
	end
	if slot.id then
		inspect.record_theme_scope(slot.id, collect_effective_overrides(slot))
	end
	for _, child in slot.items do
		refresh_inspect_theme(child)
	end
end

-- Puts everything in the slot before `before` in forward order so appending (`before == nil`)
-- pushes at the end in O(1) instead of inserting at index 0 in O(N).
local function place_forward(slot: Slot, parent: number, before: number?)
	if slot.id then
		set_theme(slot)
		if inspect then
			refresh_inspect_theme(slot)
		end
		owner.expect(host.place(parent, slot.id, before))
		return
	end
	for at = 1, #slot.items do
		place_forward(slot.items[at], parent, before)
	end
end

-- Puts everything in the slot before `before`. Returns what comes first now.
local function place(slot: Slot, parent: number, before: number?): number?
	if slot.id then
		set_theme(slot)
		if inspect then
			refresh_inspect_theme(slot)
		end
		owner.expect(host.place(parent, slot.id, before))
		return slot.id
	end
	for at = #slot.items, 1, -1 do
		before = place(slot.items[at], parent, before)
	end
	return before
end

-- Fills a slot that has nothing in it yet.
local function fill(up: Slot, items: { Slot })
	if #items == 0 then
		up.items = EMPTY_ITEMS
		return
	end
	for index, item in items do
		item.up, item.index = up, index
	end
	up.items = items
	local parent = up.id or parent_of(up)
	if parent then
		local before = if up.id then nil else following(up)
		for at = 1, #items do
			place_forward(items[at], parent, before)
		end
	end
end

-- The most surviving slots that can stay because they are already in the right order.
local function longest_run(order: { Slot }, old_index: { [Slot]: number }): { [Slot]: true }
	-- For each length, the `order` index and `old` index of the run that ends earliest.
	local ends: { number } = {}
	local end_pos: { number } = {}
	local back: { [number]: number } = {}
	for index = 1, #order do
		local pos = old_index[order[index]]
		if pos ~= nil then
			local lo = 1
			local hi = #ends + 1
			while lo < hi do
				local mid = math.floor((lo + hi) / 2)
				if end_pos[mid] < pos then
					lo = mid + 1
				else
					hi = mid
				end
			end
			if lo > 1 then
				back[index] = ends[lo - 1]
			end
			ends[lo] = index
			end_pos[lo] = pos
		end
	end
	local stay: { [Slot]: true } = {}
	local next_index: number? = if #ends > 0 then ends[#ends] else nil
	while next_index ~= nil do
		stay[order[next_index]] = true
		next_index = back[next_index]
	end
	return stay
end

-- For rows that stay: `order` is the new content. Only rows that are new or out of order move.
local function arrange(up: Slot, order: { Slot })
	local old = up.items
	local new_len = #order
	local old_len = #old
	if new_len == old_len then
		local identical = true
		for index = 1, new_len do
			if old[index] ~= order[index] then
				identical = false
				break
			end
		end
		if identical then
			return
		end
	end
	for index = 1, new_len do
		local slot = order[index]
		slot.up, slot.index = up, index
	end
	up.items = if new_len == 0 then EMPTY_ITEMS else order
	local parent = parent_of(up)
	if not parent or new_len == 0 then
		return
	end
	if old_len == 0 then
		-- Initial population: place in forward order so appending to `parent` is O(1) per row.
		local before = following(up)
		for index = 1, new_len do
			place_forward(order[index], parent, before)
		end
		return
	end
	local old_index: { [Slot]: number } = {}
	for index = 1, old_len do
		old_index[old[index]] = index
	end
	local stay = longest_run(order, old_index)
	local before = following(up)
	for index = new_len, 1, -1 do
		local slot = order[index]
		if stay[slot] then
			before = first(slot) or before
		else
			before = place(slot, parent, before)
		end
	end
end

-- After an override changed. Nodes further down find it by themselves.
local function retheme(region: Slot)
	for _, item in region.items do
		if item.id then
			if parent_of(item) then
				set_theme(item)
				if inspect then
					refresh_inspect_theme(item)
				end
			end
		else
			retheme(item)
		end
	end
end

-- Builds a branch in its own scope. Returns `true` and its slot, or `false` and the failure.
-- `site` is what a measurement calls it.
local function build_as(
	site: any,
	scope: owner.Scope,
	what: string,
	render: (...any) -> Node,
	...: any
): (boolean, any)
	local started = if owner.now.measured then host.start_span("build", site) else nil
	local ok, node = owner.run_in(scope, nil, nil, false, false, "setup", render, ...)
	if ok then
		ok, node = owner.run_in(scope, nil, nil, false, false, "setup", take, node, what, render)
	end
	if started then
		host.span("build", site, started, 0, if ok then nil else node.code)
	end
	return ok, node
end

local function build(scope: owner.Scope, what: string, render: (...any) -> Node, ...: any)
	return build_as(render, scope, what, render, ...)
end

local PRESENCE_FIELDS = { "enter", "exit", "spec" }
local EFFECTS: { [string]: true } =
	{ none = true, fade = true, scale = true, slide_x = true, slide_y = true, expand = true }

local function one_of(what: string, name: string, value: any, names: { [string]: any })
	if type(value) ~= "string" or (value ~= "none" and not names[value]) then
		local found = if type(value) == "string" then `\`{value}\`` else type(value)
		owner.raise("invalid_prop", `{what} · {name} · no such motion: {found}`)
	end
end

-- Reads `enter`, `exit` and `spec`. Nil when the region doesn't animate.
local function read_presence(what: string, props: any): Presence?
	local enter, exit, spec = props.enter, props.exit, props.spec
	if spec ~= nil then
		one_of(what, "spec", spec, SPRINGS)
	end
	if enter ~= nil then
		one_of(what, "enter", enter, EFFECTS)
	end
	if exit ~= nil then
		one_of(what, "exit", exit, EFFECTS)
	end
	if enter == nil and exit == nil then
		return nil
	end
	return { enter = enter, exit = exit, spec = spec }
end

-- Every named field of a region must be a function. `optional` ones are checked by the region.
local function check(what: string, props: any, fields: { string }, optional: { string }?)
	if type(props) ~= "table" then
		owner.raise("invalid_argument", `{what} expects a table, received {type(props)}`)
	end
	for name in props do
		if not table.find(fields, name) and not (optional and table.find(optional, name)) then
			owner.raise("invalid_prop", `{what} · {tostring(name)} · no such prop`)
		end
	end
	for _, name in fields do
		local kind = type(props[name])
		if kind ~= "function" then
			local found = if kind == "nil" then "nothing" else kind
			owner.raise("invalid_prop", `{what} · {name} · expected a function, received {found}`)
		end
	end
end

return {
	new = new,
	surface = surface,
	take = take,
	take_child = take_child,
	empty_items = EMPTY_ITEMS,
	fill = fill,
	arrange = arrange,
	retheme = retheme,
	build = build,
	build_as = build_as,
	check = check,
	one_of = one_of,
	read_presence = read_presence,
	PRESENCE_FIELDS = PRESENCE_FIELDS,
	EFFECTS = EFFECTS,
	SPRINGS = SPRINGS,
}
