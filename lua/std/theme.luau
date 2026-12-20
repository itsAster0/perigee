--!strict
-- Roles that mean something else in one part of the screen, and styles made of layers.

local component = require("@perigee/component")
local nodes = require("@perigee/nodes")
local owner = require("@perigee/owner")
local signals = require("@perigee/signals")

local function Theme(props: { read override: any, read render: () -> nodes.Node }): nodes.Node
	if type(props) ~= "table" then
		owner.raise("invalid_argument", `Theme expects a table, received {type(props)}`)
	end
	nodes.check("Theme", { render = props.render }, { "render" })
	for name in props :: any do
		if name ~= "override" and name ~= "render" then
			owner.raise("invalid_prop", `Theme · {tostring(name)} · no such prop`)
		end
	end
	local override = props.override
	local node, region = nodes.new()

	local function apply(value: any)
		if type(value) ~= "table" then
			local message = `Theme · override · expected a table of pairs, received {type(value)}`
			owner.raise("invalid_prop", message, if type(override) == "function" then override else nil)
		end
		region.override = value
		nodes.retheme(region)
	end

	if type(override) == "function" then
		signals.bind(override, apply)
	else
		apply(override)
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

return { Theme = Theme, merge = merge }
