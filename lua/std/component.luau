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
local learned: { [Fields]: true } = setmetatable({}, { __mode = "k" }) :: any

local function learn(fields: Fields)
	if learned[fields] then
		return
	end
	learned[fields] = true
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
		local expanded_edges = edges[name]
		if expanded_edges then
			for _, edge in expanded_edges do
				local prior = from[edge]
				if prior then
					local a, b = prior, name
					if b < a then
						a, b = b, a
					end
					owner.raise("invalid_prop", `{where} · {a} and {b} both set {edge}`, site)
				end
				from[edge], expanded[edge] = name, value
			end
		else
			local prior = from[name]
			if prior then
				local a, b = prior, name
				if b < a then
					a, b = b, a
				end
				owner.raise("invalid_prop", `{where} · {a} and {b} both set {name}`, site)
			end
			from[name], expanded[name] = name, value
		end
	end
	return expanded, from
end

-- Reusable scratch tables for static style/a11y expansion and batched node creation in release mode.
local scratch_expanded: { [string]: any } = {}
local scratch_from: { [string]: string } = {}
local batch_prop_ids: { number } = table.create(32) :: any
local batch_prop_vals: { any } = table.create(32) :: any
local batch_prop_fields: { string } = table.create(32) :: any
local batch_child_ids: { number } = table.create(16) :: any
local batch_dyn_keys: { string } = table.create(8) :: any
local batch_dyn_vals: { any } = table.create(8) :: any
local batch_event_nums: { number } = table.create(4) :: any
local batch_event_fns: { any } = table.create(4) :: any

local function expand_into_scratch(where: string, layer: any, site: any?, fields: Fields)
	check_table(where, layer, site)
	table.clear(scratch_expanded)
	table.clear(scratch_from)
	for name, value in layer do
		if not fields[name] then
			unknown(where, name, fields, site)
		end
		local expanded_edges = edges[name]
		if expanded_edges then
			for _, edge in expanded_edges do
				local prior = scratch_from[edge]
				if prior then
					local a, b = prior, name
					if b < a then
						a, b = b, a
					end
					owner.raise("invalid_prop", `{where} · {a} and {b} both set {edge}`, site)
				end
				scratch_from[edge], scratch_expanded[edge] = name, value
			end
		else
			local prior = scratch_from[name]
			if prior then
				local a, b = prior, name
				if b < a then
					a, b = b, a
				end
				owner.raise("invalid_prop", `{where} · {a} and {b} both set {name}`, site)
			end
			scratch_from[name], scratch_expanded[name] = name, value
		end
	end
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

local function compile_component(descriptor: Descriptor): (any) -> Node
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
	-- Pre-flattened single-integer prop ID tables so release builds avoid `ids[1]` indirection.
	local prop_id_map: { [string]: number } = {}
	local accepted: { [string]: any } = { style = true, a11y = true }
	for prop, ids in props do
		accepted[prop] = true
		prop_id_map[prop] = ids[1]
	end
	for event in events do
		accepted[event] = true
	end
	local group_flat: { [string]: { [string]: number } } = {}
	local style_flat: { [string]: number } = {}
	for field, ids in descriptor.style do
		if #ids == 1 then
			style_flat[field] = ids[1]
		end
	end
	local a11y_flat: { [string]: number } = {}
	for field, ids in descriptor.a11y do
		if #ids == 1 then
			a11y_flat[field] = ids[1]
		end
	end
	group_flat.style = style_flat
	group_flat.a11y = a11y_flat
	local groups: { [string]: Fields } = { style = descriptor.style, a11y = descriptor.a11y }
	local group_wheres: { [string]: string } = {
		style = `{name} · style`,
		a11y = `{name} · a11y`,
	}
	local required = descriptor.required
	local has_required = #required > 0
	local is_debug = host.debug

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
		if is_debug then
			inspect.record_prop_role(id, field, value)
		end
	end

	-- Binds a dynamic getter to `put`. Static values bypass `follow` completely at call sites.
	local function bind_getter(id: number, prop_name: string, getter: () -> any, put: (value: any, site: any?) -> ())
		local on_track: (({ owner.Source }) -> ())? = nil
		if is_debug then
			local site = host.where(getter)
			on_track = function(deps: { owner.Source })
				inspect.record_binding(id, prop_name, deps, site)
			end
		end
		signals.bind(getter, function(found)
			put(found, getter)
		end, on_track)
	end

	local function put_static_group(id: number, group: string, fields: Fields, value: any)
		local where = group_wheres[group]
		if is_debug then
			local expanded, from = expand_with_sources(where, value, nil, fields)
			for field, found in expanded do
				put_field(id, field, fields[field][1], found, nil)
			end
			if group == "style" then
				inspect.record_style(id, value, expanded, from)
			end
			return
		end
		expand_into_scratch(where, value, nil, fields)
		for field, found in scratch_expanded do
			local code, message = host.set(id, fields[field][1], found, name, field)
			if code then
				owner.raise(code, advise(message or "refused", found), nil)
			end
		end
	end

	local function put_dynamic_group(id: number, group: string, fields: Fields)
		local before: { [string]: any } = {}
		local where = group_wheres[group]
		return function(value: any, site: any?)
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
			if is_debug and group == "style" then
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
				if key > last then
					last = key
				end
			elseif events[key] then
				if type(value) ~= "function" then
					local message = `{name} · {key} · expected function, received {type(value)}`
					owner.raise("invalid_prop", message)
				end
			elseif not accepted[key] then
				unknown(name, key, accepted)
			end
		end
		if has_required then
			for _, key in required do
				if given[key] == nil then
					owner.raise("invalid_prop", `{name} · {key} · required`)
				end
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
		if not is_debug then
			-- Release single-pass fast path: validate keys/children AND collect all static props,
			-- static style/a11y fields, dynamic bindings, and events in ONE iteration over `given`,
			-- then execute create + set* + bind + place* in a single Luau->Rust crossing.
			check_table(name, given)
			local count, last = 0, 0
			local prop_count = 0
			local dyn_count = 0
			local event_count = 0
			local bound = 0
			for key, value in given do
				if type(key) == "number" then
					if key < 1 or key ~= key or key == math.huge or math.floor(key) ~= key then
						owner.raise("invalid_child", `{name} · a child is missing. Use Show for optional ones`)
					end
					count += 1
					if key > last then
						last = key
					end
				elseif type(key) == "string" then
					local prop_num = prop_id_map[key]
					if prop_num then
						if type(value) == "function" then
							dyn_count += 1
							batch_dyn_keys[dyn_count] = key
							batch_dyn_vals[dyn_count] = value
						else
							prop_count += 1
							batch_prop_ids[prop_count] = prop_num
							batch_prop_vals[prop_count] = value
							batch_prop_fields[prop_count] = key
						end
					else
						local event_num = events[key]
						if event_num then
							if type(value) ~= "function" then
								local message = `{name} · {key} · expected function, received {type(value)}`
								owner.raise("invalid_prop", message)
							end
							event_count += 1
							batch_event_nums[event_count] = event_num
							batch_event_fns[event_count] = value
							bound += bit32.lshift(1, event_num - 1)
						else
							local fields = groups[key]
							if fields then
								if type(value) == "function" then
									dyn_count += 1
									batch_dyn_keys[dyn_count] = key
									batch_dyn_vals[dyn_count] = value
								else
									expand_into_scratch(group_wheres[key], value, nil, fields)
									local flat = group_flat[key]
									for field, found in scratch_expanded do
										prop_count += 1
										batch_prop_ids[prop_count] = flat[field]
										batch_prop_vals[prop_count] = found
										batch_prop_fields[prop_count] = field
									end
								end
							else
								unknown(name, key, accepted)
							end
						end
					end
				else
					unknown(name, key, accepted)
				end
			end
			if has_required then
				for _, rkey in required do
					if given[rkey] == nil then
						owner.raise("invalid_prop", `{name} · {rkey} · required`)
					end
				end
			end
			if count ~= last then
				owner.raise("invalid_child", `{name} · a child is missing. Use Show for optional ones`)
			elseif count > 0 and children == "none" then
				owner.raise("invalid_child", `{name} takes no children`)
			elseif count > 1 and children == "one" then
				owner.raise("invalid_child", `{name} takes one child`)
			end

			local items: { nodes.Slot }
			local batch_place_count = 0
			if count > 0 then
				items = table.create(count) :: any
				local all_direct = (dyn_count == 0)
				for at = 1, count do
					local child_slot = nodes.take_child(given[at], name, at)
					items[at] = child_slot
					if all_direct then
						if not child_slot.id or child_slot.themed then
							all_direct = false
						else
							batch_child_ids[at] = child_slot.id
						end
					end
				end
				if all_direct then
					batch_place_count = count
				end
			else
				items = nodes.empty_items
			end

			-- Fast path: fold a single dynamic scalar prop's initial value directly into
			-- `host.create_node(...)` with zero closures and zero follow-up `host.set` FFI call.
			local folded_reader: any = nil
			local folded_getter: any = nil
			if dyn_count == 1 then
				local dkey = batch_dyn_keys[1]
				local prop_num = prop_id_map[dkey]
				if prop_num then
					local dval = batch_dyn_vals[1]
					-- Snapshot static arrays only if re-entrancy could clobber scratch; scalar
					-- getters are pure reads, never constructing nodes, so scratch stays intact.
					local reader, initial =
						signals.bind_prop_initial(dval, dkey, prop_num, put_field)
					folded_reader = reader
					folded_getter = dval
					dyn_count = 0
					if initial ~= nil then
						prop_count += 1
						batch_prop_ids[prop_count] = prop_num
						batch_prop_vals[prop_count] = initial
						batch_prop_fields[prop_count] = dkey
					end
				end
			end

			local id, code, message, bad_val = host.create_node(
				owner.host_owner(scope),
				resolved_kind,
				batch_prop_ids,
				batch_prop_vals,
				batch_prop_fields,
				prop_count,
				name,
				bound,
				batch_child_ids,
				batch_place_count
			)
			if code then
				return owner.raise(code, advise(message or "refused", bad_val), folded_getter)
			end
			if not id then
				return owner.raise("internal", "refused")
			end
			if folded_reader then
				folded_reader.node_id = id
			end
			local node, slot = nodes.new(id)
			if event_count > 0 then
				local all = owner.handlers[id]
				if not all then
					all = {}
					owner.handlers[id] = all
				end
				for i = 1, event_count do
					all[batch_event_nums[i]] = {
						call = batch_event_fns[i],
						boundary = scope.boundary,
						scope = scope,
					}
				end
				table.insert(scope.bound, id)
			end
			-- Copy dynamic bindings out of scratch before `bind_getter` runs user getters (re-entrant).
			if dyn_count == 1 then
				local dkey = batch_dyn_keys[1]
				local dval = batch_dyn_vals[1]
				local ids = props[dkey]
				if ids then
					local prop_num = ids[1]
					bind_getter(id, dkey, dval, function(found, site)
						put_field(id, dkey, prop_num, found, site)
					end)
				else
					local fields = groups[dkey]
					bind_getter(id, dkey, dval, put_dynamic_group(id, dkey, fields))
				end
			elseif dyn_count > 1 then
				local dk: { string } = table.create(dyn_count) :: any
				local dv: { any } = table.create(dyn_count) :: any
				for i = 1, dyn_count do
					dk[i] = batch_dyn_keys[i]
					dv[i] = batch_dyn_vals[i]
				end
				for i = 1, dyn_count do
					local dkey = dk[i]
					local dval = dv[i]
					local ids = props[dkey]
					if ids then
						local prop_num = ids[1]
						bind_getter(id, dkey, dval, function(found, site)
							put_field(id, dkey, prop_num, found, site)
						end)
					else
						local fields = groups[dkey]
						bind_getter(id, dkey, dval, put_dynamic_group(id, dkey, fields))
					end
				end
			end
			if count > 0 then
				if batch_place_count == count then
					for index = 1, count do
						local item = items[index]
						item.up, item.index = slot, index
					end
					slot.items = items
				else
					nodes.fill(slot, items)
				end
			end
			return node
		end

		local count = check(given)
		local items: { nodes.Slot }
		if count > 0 then
			items = table.create(count) :: any
			for at = 1, count do
				items[at] = nodes.take_child(given[at], name, at)
			end
		else
			items = nodes.empty_items
		end
		local id, code, message = host.create(owner.host_owner(scope), resolved_kind)
		if not id then
			return owner.raise(code or "internal", message or "refused")
		end
		local node, slot = nodes.new(id)
		if is_debug then
			inspect.record_node(id, name)
			table.insert(scope.cleanups, function()
				inspect.remove_node(id)
			end)
		end
		local bound = 0
		for key, value in given do
			if type(key) == "string" then
				local ids = props[key]
				if ids then
					local prop_num = ids[1]
					if type(value) == "function" then
						bind_getter(id, key, value, function(found, site)
							put_field(id, key, prop_num, found, site)
						end)
					else
						put_field(id, key, prop_num, value, nil)
					end
				else
					local fields = groups[key]
					if fields then
						if type(value) == "function" then
							bind_getter(id, key, value, put_dynamic_group(id, key, fields))
						else
							put_static_group(id, key, fields, value)
						end
					else
						local event_num = events[key]
						if event_num then
							local all = owner.handlers[id]
							if not all then
								all = {}
								owner.handlers[id] = all
							end
							all[event_num] = { call = value, boundary = scope.boundary, scope = scope }
							bound += bit32.lshift(1, event_num - 1)
						end
					end
				end
			end
		end
		if bound > 0 then
			table.insert(scope.bound, id)
			owner.expect(host.bind(id, bound))
		end
		if count > 0 then
			nodes.fill(slot, items)
		end
		return node
	end
end

local function define(descriptor: Descriptor): any
	learn(descriptor.style)
	local compiled: ((any) -> Node)? = nil
	return function(given: any): Node
		local fn = compiled
		if fn then
			return fn(given)
		end
		local built = compile_component(descriptor)
		compiled = built
		return built(given)
	end
end

return { define = define, expand = expand, expand_with_sources = expand_with_sources }
