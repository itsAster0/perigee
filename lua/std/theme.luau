--!strict
-- Roles that mean something else in one part of the screen, and styles made of layers.

local component = require("@perigee/component")
local host = require("@perigee/ui")
local inspect: typeof(require("@perigee/inspect"))? = if host.debug
	then require("@perigee/inspect")
	else nil
local nodes = require("@perigee/nodes")
local owner = require("@perigee/owner")
local signals = require("@perigee/signals")

type LayerOrigin = {
	read layer: number,
	read layer_name: string,
	read source_field: string,
}

local ROLES: { [string]: true } = {
	surface = true,
	accent = true,
	critical = true,
	secondary = true,
	tertiary = true,
	surface_lowest = true,
	surface_low = true,
	surface_container = true,
	surface_high = true,
	surface_highest = true,
	outline = true,
	accent_container = true,
	secondary_container = true,
	tertiary_container = true,
	surface_variant = true,
	outline_variant = true,
}
local PARTS: { [string]: true } = { fill = true, ink = true }
local PAIR_KEYS: { [string]: true } = { fill = true, ink = true }
local ROLE_KEYS: { [string]: true } = { kind = true, role = true, part = true }
local LITERAL_KEYS: { [string]: true } = {
	kind = true,
	light = true,
	dark = true,
	light_contrast = true,
	dark_contrast = true,
}

local function is_hex(value: string): boolean
	return string.match(value, "^#%x%x%x%x%x%x$") ~= nil
		or string.match(value, "^#%x%x%x%x%x%x%x%x$") ~= nil
end

local function plain_table(value: any, message: string, site: any?): { [any]: any }
	if type(value) ~= "table" or getmetatable(value) ~= nil then
		owner.raise("invalid_prop", message, site)
	end
	return value :: { [any]: any }
end

local function check_color(value: any, site: any?): { [string]: any }
	local message = "Theme · override · expected a color such as ui.accent.fill"
	local fields = plain_table(value, message, site)
	if fields.kind ~= "color" then
		owner.raise("invalid_prop", message, site)
	end
	if fields.role ~= nil then
		for key in fields do
			if type(key) ~= "string" or not ROLE_KEYS[key] then
				owner.raise("invalid_prop", message, site)
			end
		end
		if type(fields.role) ~= "string" then
			owner.raise("invalid_prop", message, site)
		elseif not ROLES[fields.role] then
			owner.raise("invalid_prop", `Theme · override · no role is called \`{fields.role}\``, site)
		end
		if type(fields.part) ~= "string" or not PARTS[fields.part] then
			owner.raise("invalid_prop", message, site)
		end
		return { kind = "color", role = fields.role, part = fields.part }
	end
	for key in fields do
		if type(key) ~= "string" or not LITERAL_KEYS[key] then
			owner.raise("invalid_prop", message, site)
		end
	end
	if fields.light == nil or fields.dark == nil then
		owner.raise("invalid_prop", "Theme · override · a literal color needs light and dark", site)
	end
	for _, key in { "light", "dark", "light_contrast", "dark_contrast" } do
		local found = fields[key]
		if found ~= nil then
			if type(found) ~= "string" then
				owner.raise("invalid_prop", message, site)
			elseif not is_hex(found) then
				owner.raise("invalid_prop", "Theme · override · expected #RRGGBB or #RRGGBBAA", site)
			end
		end
	end
	local copy: { [string]: any } = { kind = "color", light = fields.light, dark = fields.dark }
	if fields.light_contrast ~= nil then
		copy.light_contrast = fields.light_contrast
	end
	if fields.dark_contrast ~= nil then
		copy.dark_contrast = fields.dark_contrast
	end
	return copy
end

local function check_override(value: any, site: any?): { [string]: any }
	if type(value) ~= "table" then
		local message = `Theme · override · expected a table of pairs, received {type(value)}`
		owner.raise("invalid_prop", message, site)
	elseif getmetatable(value) ~= nil then
		owner.raise("invalid_prop", "Theme · override · expected a plain table", site)
	end
	local checked: { [string]: any } = {}
	for name, pair in value :: { [any]: any } do
		if type(name) ~= "string" or not ROLES[name] then
			local shown = if type(name) == "string" then name else `a {type(name)}`
			owner.raise("invalid_prop", `Theme · override · no role is called \`{shown}\``, site)
		end
		local fields = plain_table(pair, "Theme · override · a pair needs fill and ink colors", site)
		for key in fields do
			if type(key) ~= "string" or not PAIR_KEYS[key] then
				owner.raise("invalid_prop", "Theme · override · a pair needs fill and ink colors", site)
			end
		end
		if fields.fill == nil or fields.ink == nil then
			owner.raise("invalid_prop", "Theme · override · a pair needs fill and ink colors", site)
		end
		checked[name] = {
			fill = check_color(fields.fill, site),
			ink = check_color(fields.ink, site),
		}
	end
	return checked
end

-- Lowest and highest value, and the offset from the token's first prop.
local SPRING_PARTS: { [string]: { number } } = { damping = { 0.1, 4, 0 }, stiffness = { 1, 100000, 1 } }

type DisplayScaleEntry = {
	value: number,
}

local display_scale_stack: { DisplayScaleEntry } = {}

local function check_display_scale(value: any, site: any?): number
	if type(value) ~= "number" or value ~= value or value == math.huge or value == -math.huge or value <= 0 then
		owner.raise("invalid_argument", "display_scale must be a positive finite number", site)
	end
	return value
end

local function apply_host_display_scale(factor: number, site: any?)
	local code, message = host.set_display_scale(factor)
	if code ~= nil then
		owner.raise(code, message or "failed to set display_scale", site)
	end
end

local function set_display_scale(factor: number)
	local checked = check_display_scale(factor, nil)
	apply_host_display_scale(checked, nil)
end

-- Checks the springs a theme replaces. Returns them by shared prop.
local function check_motion(value: any, site: any?): { [number]: number }
	local fields = plain_table(value, "Theme · motion · expected a table of springs", site)
	local springs: { [number]: number } = {}
	for token, spring in fields do
		local base = if type(token) == "string" then nodes.SPRINGS[token] else nil
		if not base then
			owner.raise("invalid_prop", `Theme · motion · no token is called \`{tostring(token)}\``, site)
		end
		local parts = plain_table(spring, `Theme · motion · {token} needs damping and stiffness`, site)
		for name, part in parts do
			local range: any = if type(name) == "string" then SPRING_PARTS[name] else nil
			if not range then
				owner.raise("invalid_prop", `Theme · motion · {token} · {tostring(name)} · no such field`, site)
			end
			if type(part) ~= "number" or not (part >= range[1] and part <= range[2]) then
				local message = `Theme · motion · {token} · {name} · expected {range[1]} to {range[2]}`
				owner.raise("invalid_prop", message, site)
			end
			springs[base + range[3]] = part
		end
	end
	return springs
end

local function Theme(props: {
	read override: any?,
	read motion: any?,
	read display_scale: any?,
	read render: () -> nodes.Node,
}): nodes.Node
	if type(props) ~= "table" then
		owner.raise("invalid_argument", `Theme expects a table, received {type(props)}`)
	end
	nodes.check("Theme", { render = props.render }, { "render" })
	for name in props :: any do
		if name ~= "override" and name ~= "motion" and name ~= "display_scale" and name ~= "render" then
			owner.raise("invalid_prop", `Theme · {tostring(name)} · no such prop`)
		end
	end
	local override = props.override
	local motion = props.motion
	local display_scale = props.display_scale
	local node, region = nodes.new()

	if motion ~= nil then
		local motion_site = if type(motion) == "function" then motion else nil
		local function apply_motion(value: any)
			region.motion = check_motion(value, motion_site)
			nodes.retheme(region)
		end
		if type(motion) == "function" then
			signals.bind(motion, apply_motion)
		else
			apply_motion(motion)
		end
	end

	if override ~= nil or (display_scale == nil and motion == nil) then
		local site = if type(override) == "function" then override else nil
		local function apply(value: any)
			region.override = check_override(value, site)
			nodes.retheme(region)
		end

		if type(override) == "function" then
			signals.bind(override, apply)
		else
			apply(override)
		end
	end

	if display_scale ~= nil then
		local scale_site = if type(display_scale) == "function" then display_scale else nil
		local entry: DisplayScaleEntry = { value = 1 }
		table.insert(display_scale_stack, entry)
		owner.on_cleanup(function()
			for i = #display_scale_stack, 1, -1 do
				if display_scale_stack[i] == entry then
					table.remove(display_scale_stack, i)
					break
				end
			end
			local top = display_scale_stack[#display_scale_stack]
			apply_host_display_scale(if top then top.value else 1, nil)
		end)
		local function apply_scale(value: any)
			local checked = check_display_scale(value, scale_site)
			entry.value = checked
			if display_scale_stack[#display_scale_stack] == entry then
				apply_host_display_scale(checked, scale_site)
			end
		end
		if type(display_scale) == "function" then
			signals.bind(display_scale, apply_scale)
		else
			apply_scale(display_scale)
		end
	end

	local ok, slot = nodes.build(owner.open(region.scope), "what Theme renders", props.render)
	if not ok then
		error(slot, 0)
	end
	nodes.fill(region, { slot })
	return node
end

-- Later layers win, field by field. `padding` counts as its four sides.
local function merge(...: any): any
	local merged: { [any]: any } = {}
	if not inspect then
		for at = 1, select("#", ...) do
			local layer = select(at, ...)
			if layer ~= nil then
				for name, value in component.expand("merge", layer) do
					merged[name] = value
				end
			end
		end
		return merged
	end
	local origins: { [string]: LayerOrigin } = {}
	local layer_offset = 0
	for at = 1, select("#", ...) do
		local layer = select(at, ...)
		if layer ~= nil then
			local expanded, from = component.expand_with_sources("merge", layer)
			local nested = inspect.get_merge_origins(layer)
			if nested then
				local max_sub = 0
				for name, value in expanded do
					merged[name] = value
					local prev = nested[name]
					if prev then
						local idx = prev.layer + layer_offset
						if prev.layer > max_sub then
							max_sub = prev.layer
						end
						origins[name] = {
							layer = idx,
							layer_name = `layer:{idx}`,
							source_field = prev.source_field,
						}
					else
						local idx = layer_offset + 1
						if 1 > max_sub then
							max_sub = 1
						end
						origins[name] = {
							layer = idx,
							layer_name = `layer:{idx}`,
							source_field = from[name] or name,
						}
					end
				end
				layer_offset += max_sub
			else
				layer_offset += 1
				local idx = layer_offset
				local tag = `layer:{idx}`
				for name, value in expanded do
					merged[name] = value
					origins[name] = {
						layer = idx,
						layer_name = tag,
						source_field = from[name] or name,
					}
				end
			end
		end
	end
	inspect.record_merge(merged, origins)
	return merged
end

export type DesignThemeMotion = {
	read fast_spatial: string,
	read default_spatial: string,
	read slow_spatial: string,
	read fast_effects: string,
	read default_effects: string,
	read slow_effects: string,
}

export type DesignTheme<T> = {
	read defaults: T,
	read Provider: (props: {
		read tokens: T | () -> T,
		read override: (any)?,
		read motion: (any)?,
		read display_scale: (number | () -> number)?,
		read render: () -> any,
	}) -> any,
	read use: () -> () -> T,
}

local function create_design_theme<T>(defaults: T): DesignTheme<T>
	local stack: { () -> T } = {}

	local function use(): () -> T
		local current = stack[#stack]
		if current ~= nil then
			return current
		end
		return function(): T
			return defaults
		end
	end

	local function Provider(props: {
		read tokens: T | () -> T,
		read override: (any)?,
		read motion: (any)?,
		read display_scale: (number | () -> number)?,
		read render: () -> any,
	}): any
		local getter: () -> T = if type(props.tokens) == "function"
			then props.tokens :: () -> T
			else function(): T
				return props.tokens :: T
			end

		local function build_inner(): any
			table.insert(stack, getter)
			local ok, result = pcall(props.render)
			table.remove(stack)
			if not ok then
				error(result, 0)
			end
			return result
		end

		if props.override ~= nil or props.motion ~= nil or props.display_scale ~= nil then
			return Theme({
				override = props.override,
				motion = props.motion,
				display_scale = props.display_scale,
				render = build_inner,
			})
		end
		return build_inner()
	end

	return table.freeze({
		defaults = defaults,
		Provider = Provider,
		use = use,
	})
end

return {
	Theme = Theme,
	merge = merge,
	set_display_scale = set_display_scale,
	create_design_theme = create_design_theme,
}
