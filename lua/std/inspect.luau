--!strict
-- Debug-only inspection hooks. In release builds (`host.debug == false`) every hook is a no-op
-- and `snapshot()` returns `nil` with zero tracking allocations.

local host = require("@perigee/ui")
local owner = require("@perigee/owner")

export type SignalInfo = {
	read id: number,
	read kind: "signal" | "computed",
	read where: string?,
}

export type BindingEdge = {
	read prop: string,
	read site: string?,
	read signals: { SignalInfo },
}

export type StyleFieldInfo = {
	read field: string,
	read layer: number,
	read layer_name: string,
	read source_field: string,
	read theme_role: string?,
	read theme_part: string?,
	read scope_source: string?,
}

export type ThemeScopeInfo = {
	read depth: number,
	read overridden_roles: { string },
}

export type NodeInspect = {
	read id: number,
	read component: string,
	read bindings: { [string]: BindingEdge },
	read styles: { [string]: StyleFieldInfo },
	read theme_scope: ThemeScopeInfo,
}

export type DebugSnapshot = {
	read nodes: { NodeInspect },
	read node_count: number,
	read signal_count: number,
}

export type LayerOrigin = {
	read layer: number,
	read layer_name: string,
	read source_field: string,
}

type MutableStyleField = {
	field: string,
	layer: number,
	layer_name: string,
	source_field: string,
	theme_role: string?,
	theme_part: string?,
	scope_source: string?,
}

type NodeRecord = {
	id: number,
	component: string,
	bindings: { [string]: BindingEdge },
	styles: { [string]: MutableStyleField },
	scope_depth: number,
	role_scope: { [string]: number },
}

local enabled = host.debug == true

local next_signal_id = 0
-- Weak-keyed by signal/computed source table so retired or unreachable signals are reclaimed
-- automatically and never grow the UI heap in debug builds.
local signal_info: { [owner.Source]: SignalInfo }? = if enabled
	then (setmetatable({}, { __mode = "k" }) :: any)
	else nil
local node_records: { [number]: NodeRecord } = {}
local merge_origins: { [any]: { [string]: LayerOrigin } }? = if enabled
	then (setmetatable({}, { __mode = "k" }) :: any)
	else nil

local function register_signal(
	source: owner.Source,
	where: string?,
	kind: ("signal" | "computed")?
): number
	local map = signal_info
	if not enabled or not map then
		return 0
	end
	next_signal_id += 1
	local id = next_signal_id
	local entry: SignalInfo = table.freeze({
		id = id,
		kind = kind or ("signal" :: "signal"),
		where = where,
	})
	map[source] = entry
	return id
end

local function remove_signal(source: owner.Source)
	local map = signal_info
	if not enabled or not map then
		return
	end
	map[source] = nil
end

local function scope_source_for(record: NodeRecord, role: string?): string?
	if not role then
		return nil
	end
	local depth = record.role_scope[role]
	if depth then
		return `override:{depth}`
	end
	return "host"
end

local function ensure_node(node_id: number, component_name: string?): NodeRecord
	local existing = node_records[node_id]
	if existing then
		if component_name then
			existing.component = component_name
		end
		return existing
	end
	local created: NodeRecord = {
		id = node_id,
		component = component_name or "unknown",
		bindings = {},
		styles = {},
		scope_depth = 0,
		role_scope = {},
	}
	node_records[node_id] = created
	return created
end

local function record_node(node_id: number, component_name: string)
	if not enabled then
		return
	end
	ensure_node(node_id, component_name)
end

local function remove_node(node_id: number)
	if not enabled then
		return
	end
	node_records[node_id] = nil
end

local function collect_deps(
	deps: { owner.Source },
	seen: { [number]: true },
	out: { SignalInfo }
)
	local map = signal_info
	if not map then
		return
	end
	for _, source in deps do
		local info = map[source]
		if info and not seen[info.id] then
			seen[info.id] = true
			table.insert(out, info)
		end
		local nested = source.deps
		if type(nested) == "table" then
			collect_deps(nested :: { owner.Source }, seen, out)
		elseif source.dep1 then
			collect_deps({ source.dep1 }, seen, out)
		end
	end
end

local function record_binding(
	node_id: number,
	prop: string,
	deps: { owner.Source },
	site: string?
)
	if not enabled then
		return
	end
	local record = ensure_node(node_id, nil)
	local collected: { SignalInfo } = {}
	local seen: { [number]: true } = {}
	collect_deps(deps, seen, collected)
	table.sort(collected, function(a: SignalInfo, b: SignalInfo): boolean
		return a.id < b.id
	end)
	local edge: BindingEdge = table.freeze({
		prop = prop,
		site = site,
		signals = table.freeze(collected),
	})
	record.bindings[prop] = edge
end

local function record_merge(merged: { [any]: any }, origins: { [string]: LayerOrigin })
	local map = merge_origins
	if not enabled or not map then
		return
	end
	map[merged] = origins
end

local function get_merge_origins(layer: any): { [string]: LayerOrigin }?
	local map = merge_origins
	if not enabled or not map then
		return nil
	end
	return map[layer]
end

local function extract_color_role(value: any): (string?, string?)
	if type(value) == "table" and value.kind == "color" and type(value.role) == "string" then
		local part = if type(value.part) == "string" then value.part else nil
		return value.role, part
	end
	return nil, nil
end

local function record_style(
	node_id: number,
	raw_style: any,
	expanded: { [string]: any },
	shorthand_from: { [string]: string }
)
	if not enabled then
		return
	end
	local record = ensure_node(node_id, nil)
	local merged_layers = get_merge_origins(raw_style)
	local preserved_color = record.styles["color"]
	local next_styles: { [string]: MutableStyleField } = {}
	if preserved_color and expanded["color"] == nil then
		next_styles["color"] = preserved_color
	end
	for field, value in expanded do
		local origin = if merged_layers then merged_layers[field] else nil
		local layer = if origin then origin.layer else 1
		local layer_name = if origin then origin.layer_name else "direct"
		local source_field = if origin
			then origin.source_field
			else (shorthand_from[field] or field)
		local role, part = extract_color_role(value)
		next_styles[field] = {
			field = field,
			layer = layer,
			layer_name = layer_name,
			source_field = source_field,
			theme_role = role,
			theme_part = part,
			scope_source = scope_source_for(record, role),
		}
	end
	record.styles = next_styles
end

local function record_prop_role(node_id: number, prop: string, value: any)
	if not enabled then
		return
	end
	if prop ~= "color" then
		return
	end
	local record = ensure_node(node_id, nil)
	if value == nil then
		record.styles[prop] = nil
		return
	end
	local role, part = extract_color_role(value)
	if role then
		record.styles[prop] = {
			field = prop,
			layer = 1,
			layer_name = "direct",
			source_field = prop,
			theme_role = role,
			theme_part = part,
			scope_source = scope_source_for(record, role),
		}
	else
		record.styles[prop] = nil
	end
end

local function record_theme_scope(node_id: number, overrides: { { [string]: any } })
	if not enabled then
		return
	end
	local record = ensure_node(node_id, nil)
	record.scope_depth = #overrides
	local role_scope: { [string]: number } = {}
	for depth, layer in overrides do
		for role_name in layer do
			if type(role_name) == "string" then
				role_scope[role_name] = depth
			end
		end
	end
	record.role_scope = role_scope
	for _, style_field in record.styles do
		if style_field.theme_role then
			style_field.scope_source = scope_source_for(record, style_field.theme_role)
		end
	end
end

local function snapshot(): DebugSnapshot?
	if not enabled then
		return nil
	end
	local ids: { number } = {}
	for id in node_records do
		table.insert(ids, id)
	end
	table.sort(ids)

	local frozen_nodes: { NodeInspect } = {}
	for _, id in ids do
		local rec = node_records[id]
		local bindings_copy: { [string]: BindingEdge } = {}
		for prop, edge in rec.bindings do
			bindings_copy[prop] = edge
		end
		local styles_copy: { [string]: StyleFieldInfo } = {}
		for field, info in rec.styles do
			styles_copy[field] = table.freeze({
				field = info.field,
				layer = info.layer,
				layer_name = info.layer_name,
				source_field = info.source_field,
				theme_role = info.theme_role,
				theme_part = info.theme_part,
				scope_source = info.scope_source,
			})
		end
		local overridden: { string } = {}
		for role_name in rec.role_scope do
			table.insert(overridden, role_name)
		end
		table.sort(overridden)
		local theme_scope: ThemeScopeInfo = table.freeze({
			depth = rec.scope_depth,
			overridden_roles = table.freeze(overridden),
		})
		table.insert(
			frozen_nodes,
			table.freeze({
				id = rec.id,
				component = rec.component,
				bindings = table.freeze(bindings_copy),
				styles = table.freeze(styles_copy),
				theme_scope = theme_scope,
			})
		)
	end

	local live_signals = 0
	if signal_info then
		for _ in signal_info do
			live_signals += 1
		end
	end

	return table.freeze({
		nodes = table.freeze(frozen_nodes),
		node_count = #frozen_nodes,
		signal_count = live_signals,
	})
end

return {
	enabled = enabled,
	register_signal = register_signal,
	remove_signal = remove_signal,
	record_node = record_node,
	remove_node = remove_node,
	record_binding = record_binding,
	record_merge = record_merge,
	get_merge_origins = get_merge_origins,
	record_style = record_style,
	record_prop_role = record_prop_role,
	record_theme_scope = record_theme_scope,
	snapshot = snapshot,
}
