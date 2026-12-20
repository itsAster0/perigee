--!strict
-- What generated component modules are made of. Screens import `@perigee/std` instead.

local host = require("@perigee/ui")
local inspect = require("@perigee/inspect")
local nodes = require("@perigee/nodes")
local owner = require("@perigee/owner")
local signals = require("@perigee/signals")

export type Node = nodes.Node

-- A constant, or a getter that runs again when something it read changes.
export type Value<T> = T | (() -> T)

-- Either a role and its part, or one `#RRGGBB` for each appearance.
export type Color = {
	read kind: "color",
	read role: string?,
	read part: ("fill" | "ink")?,
	read light: string?,
	read dark: string?,
	read light_contrast: string?,
	read dark_contrast: string?,
}
export type Space = { read kind: "space", read id: string }
-- A background and the color that stays readable on it.
export type Pair = { read fill: Color, read ink: Color }

export type Span = {
	read text: string,
	read size: number?,
	read weight: number?,
	read italic: boolean?,
	read color: Color?,
}

-- Each name maps to the numbers that the engine knows it by.
type Fields = { read [string]: { number } }

export type Descriptor = {
	read name: string,
	read fingerprint: string,
	read children: "none" | "one" | "many",
	read props: Fields,
	read required: { string },
	read style: Fields,
	read a11y: Fields,
	-- Never called to find out what they are. Everything in here runs on delivery only.
	read events: { read [string]: number },
}

-- The edges that a shorthand such as `padding` stands for, learned from the descriptors.
local edges: { [string]: { string } } = {}

local function learn(fields: Fields)
	local names: { [number]: string } = {}
	for name, ids in fields do
		if #ids == 1 then
			names[ids[1]] = name
		end
	end
	for name, ids in fields do
		if #ids > 1 then
			local found = {}
			for at, id in ids do
				found[at] = names[id]
			end
			edges[name] = found
		end
	end
end

-- How many letters apart two names are, up to 2.
local function distance(a: string, b: string): number
	if math.abs(#a - #b) > 2 then
		return 3
	end
	local row: { number } = {}
	row[0] = 0
	for at = 1, #b do
		row[at] = at
	end
	for i = 1, #a do
		local corner = row[0]
		row[0] = i
		for j = 1, #b do
			local change = corner + (if a:byte(i) == b:byte(j) then 0 else 1)
			corner = row[j]
			row[j] = math.min(change, row[j] + 1, row[j - 1] + 1)
		end
	end
	return row[#b]
end

local function unknown(where: string, name: any, choices: { [string]: any }, site: any?): never
	local best, gap = nil :: string?, 3
	if type(name) == "string" then
		for choice in choices do
			local found = distance(name, choice)
			if found < gap or (found == gap and best and choice < best) then
				best, gap = choice, found
			end
		end
	end
	local hint = if best then `. Did you mean \`{best}\`?` else ""
	local shown = if type(name) == "string" then name else `a {type(name)}`
	return owner.raise("invalid_prop", `{where} · {shown} · no such prop{hint}`, site)
end

local function check_table(where: string, value: any, site: any?)
	if type(value) ~= "table" then
		owner.raise("invalid_prop", `{where} · expected a table, received {type(value)}`, site)
	elseif getmetatable(value) ~= nil then
		owner.raise("invalid_prop", `{where} · expected a plain table`, site)
	end
end

-- Replaces each shorthand in one layer with its edges. The layer itself stays as it is.
local function expand_with_sources(
	where: string,
	layer: any,
	site: any?,
	fields: Fields?
): ({ [string]: any }, { [string]: string })
	check_table(where, layer, site)
	local expanded: { [string]: any } = {}
	local from: { [string]: string } = {}
	for name, value in layer do
		if fields and not fields[name] then
			unknown(where, name, fields, site)
		end
		for _, edge in edges[name] or { name } do
			if from[edge] then
				local a, b = from[edge], name
				if b < a then
					a, b = b, a
				end
				owner.raise("invalid_prop", `{where} · {a} and {b} both set {edge}`, site)
			end
			from[edge], expanded[edge] = name, value
		end
	end
	return expanded, from
end

local function expand(where: string, layer: any, site: any?, fields: Fields?): { [string]: any }
	local expanded = expand_with_sources(where, layer, site, fields)
	return expanded
end

-- Adds what to do about it, where that is clear.
local function advise(message: string, value: any): string
	if type(value) == "number" and message:find("expected string", 1, true) then
		return `{message}. Use tostring()`
	elseif type(value) == "function" then
		return `{message}. Call it, or pass it directly as the prop`
	end
	return message
end

local function define(descriptor: Descriptor): any
	learn(descriptor.style)
	local name, children = descriptor.name, descriptor.children
	local props, events = descriptor.props, descriptor.events
	local kind: number? = nil
	local function resolve_kind(): number
		if kind == nil then
			local resolved, problem = host.component(descriptor.name, descriptor.fingerprint)
			if not resolved then
				return owner.raise("unavailable", problem or `this app has no component {name}`)
			end
			kind = resolved
		end
		return kind :: number
	end
	-- For suggestions.
	local accepted: { [string]: any } = { style = true, a11y = true }
	for prop in props do
		accepted[prop] = true
	end
	for event in events do
		accepted[event] = true
	end
	local groups: { [string]: Fields } = { style = descriptor.style, a11y = descriptor.a11y }

	-- A constant, or a getter that is followed. `put` gets each value and, for messages, the
	-- getter it came from.
	local function follow(id: number, prop_name: string, value: any, put: (value: any, site: any?) -> ())
		if type(value) == "function" then
			local on_track: (({ owner.Source }) -> ())? = nil
			if host.debug then
				local site = host.where(value)
				on_track = function(deps: { owner.Source })
					inspect.record_binding(id, prop_name, deps, site)
				end
			end
			signals.bind(value, function(found)
				put(found, value)
			end, on_track)
		else
			put(value, nil)
		end
	end

	local function put_field(id: number, field: string, number: number, value: any, site: any?)
		local code, message
		if value == nil then
			code, message = host.reset(id, number)
		else
			code, message = host.set(id, number, value, name, field)
		end
		if code then
			owner.raise(code, advise(message or "refused", value), site)
		end
		if host.debug then
			inspect.record_prop_role(id, field, value)
		end
	end

	local function put_group(id: number, group: string, fields: Fields)
		local before: { [string]: any } = {}
		return function(value: any, site: any?)
			local where = `{name} · {group}`
			local expanded, from = expand_with_sources(where, value, site, fields)
			for field in before do
				if expanded[field] == nil then
					put_field(id, field, fields[field][1], nil, site)
				end
			end
			for field, found in expanded do
				if not rawequal(before[field], found) then
					put_field(id, field, fields[field][1], found, site)
				end
			end
			before = expanded
			if host.debug and group == "style" then
				inspect.record_style(id, value, expanded, from)
			end
		end
	end

	-- Everything that can be wrong without asking the engine, before anything exists.
	local function check(given: any): number
		check_table(name, given)
		local count, last = 0, 0
		for key, value in given do
			if type(key) == "number" then
				if key < 1 or key ~= key or key == math.huge or math.floor(key) ~= key then
					owner.raise("invalid_child", `{name} · a child is missing. Use Show for optional ones`)
				end
				count += 1
				last = math.max(last, key)
			elseif events[key] then
				if type(value) ~= "function" then
					local message = `{name} · {key} · expected function, received {type(value)}`
					owner.raise("invalid_prop", message)
				end
			elseif not accepted[key] then
				unknown(name, key, accepted)
			end
		end
		for _, key in descriptor.required do
			if given[key] == nil then
				owner.raise("invalid_prop", `{name} · {key} · required`)
			end
		end
		if count ~= last then
			owner.raise("invalid_child", `{name} · a child is missing. Use Show for optional ones`)
		elseif count > 0 and children == "none" then
			owner.raise("invalid_child", `{name} takes no children`)
		elseif count > 1 and children == "one" then
			owner.raise("invalid_child", `{name} takes one child`)
		end
		return count
	end

	return function(given: any): Node
		local scope = owner.current(name)
		local resolved_kind = resolve_kind()
		local count = check(given)
		local items = {}
		for at = 1, count do
			items[at] = nodes.take(given[at], `child {at} of {name}`)
		end
		local id, code, message = host.create(owner.host_owner(scope), resolved_kind)
		if not id then
			return owner.raise(code or "internal", message or "refused")
		end
		local node, slot = nodes.new(id)
		if host.debug then
			inspect.record_node(id, name)
			table.insert(scope.cleanups, function()
				inspect.remove_node(id)
			end)
		end
		for prop, ids in props do
			local value = given[prop]
			if value ~= nil then
				follow(id, prop, value, function(found, site)
					put_field(id, prop, ids[1], found, site)
				end)
			end
		end
		for group, fields in groups do
			if given[group] ~= nil then
				follow(id, group, given[group], put_group(id, group, fields))
			end
		end
		local bound = 0
		for event, number in events do
			local call = given[event]
			if call then
				local all = owner.handlers[id] or {}
				owner.handlers[id] = all
				all[number] = { call = call, boundary = scope.boundary, scope = scope }
				bound += bit32.lshift(1, number - 1)
			end
		end
		if bound > 0 then
			table.insert(scope.bound, id)
			owner.expect(host.bind(id, bound))
		end
		nodes.fill(slot, items)
		return node
	end
end

return { define = define, expand = expand, expand_with_sources = expand_with_sources }
