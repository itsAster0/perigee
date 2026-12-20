--!strict
-- Pure Luau reactive navigation state: stacks, tabs, and modal sheets.
-- Native renders platform chrome and owns gestures; Lua owns the route state,
-- transition reconciliation, deep-link queue, and versioned snapshots.

local owner = require("@perigee/owner")
local signals = require("@perigee/signals")

export type RouteParams = { [string]: any }

export type StackEntry = {
	read instance_id: number,
	read route: string,
	read params: RouteParams?,
	read can_dismiss: boolean,
	read mounted: boolean,
	read active: boolean,
	read layout_deferred: boolean,
}

export type SnapshotEntry = {
	read route: string,
	read params: RouteParams?,
}

export type StackSnapshot = {
	read version: number,
	read entries: { SnapshotEntry },
}

export type PendingTransition = {
	read token: string | number,
	read from_instance_id: number,
}

export type StackConfig = {
	read routes: { [string]: any },
	read initial: string,
	read initial_params: RouteParams?,
	read max_mounted: number?,
	read max_deep_links: number?,
	read restore: any?,
	read allow_route: ((route: string, params: RouteParams?) -> boolean)?,
	read on_back_blocked: ((entry: StackEntry) -> ())?,
	read on_evict: ((entry: StackEntry) -> ())?,
	read on_deep_link_dropped: ((route: string, params: RouteParams?) -> ())?,
}

export type Stack = {
	read push: (route: string, params: RouteParams?) -> number,
	read pop: (force: boolean?) -> boolean,
	read replace: (route: string, params: RouteParams?) -> number,
	read reset: (route: string, params: RouteParams?) -> number,
	read entries: () -> { StackEntry },
	read top: () -> StackEntry,
	read can_go_back: () -> boolean,
	read can_dismiss: () -> boolean,
	read mounted_entries: () -> { StackEntry },
	read pending_transition: () -> PendingTransition?,
	read is_ready: () -> boolean,
	read pending_deep_links: () -> number,
	read set_can_dismiss: (instance_id: number, allowed: boolean) -> boolean,
	read on_entry_dispose: (instance_id: number, cleanup: () -> ()) -> boolean,
	read begin_transition: (token: string | number) -> boolean,
	read commit_transition: (token: string | number) -> boolean,
	read cancel_transition: (token: string | number) -> boolean,
	read enqueue_deep_link: (route: string, params: RouteParams?) -> (),
	read mark_ready: () -> (),
	read snapshot: () -> StackSnapshot,
	read restore: (saved: any) -> boolean,
}

export type TabDef = {
	read id: string,
	read routes: { [string]: any },
	read initial: string,
	read initial_params: RouteParams?,
	read max_mounted: number?,
	read max_deep_links: number?,
	read allow_route: ((route: string, params: RouteParams?) -> boolean)?,
	read on_back_blocked: ((entry: StackEntry) -> ())?,
	read on_evict: ((entry: StackEntry) -> ())?,
	read on_deep_link_dropped: ((route: string, params: RouteParams?) -> ())?,
}

export type TabsSnapshot = {
	read version: number,
	read selected: string,
	read stacks: { [string]: StackSnapshot },
}

export type TabsConfig = {
	read tabs: { TabDef },
	read initial: string?,
	read restore: any?,
}

export type Tabs = {
	read selected: () -> string,
	read select: (id: string) -> (),
	read stack: (id: string?) -> Stack,
	read tab_ids: () -> { string },
	read snapshot: () -> TabsSnapshot,
	read restore: (saved: any) -> boolean,
}

export type SheetDetent = "small" | "medium" | "large" | number

export type SheetConfig = {
	read open: boolean?,
	read detents: { SheetDetent }?,
	read initial_detent: SheetDetent?,
	read can_dismiss: boolean?,
	read on_dismiss: (() -> ())?,
	read on_back_blocked: (() -> ())?,
}

export type Sheet = {
	read is_open: () -> boolean,
	read open: (detent: SheetDetent?) -> (),
	read close: () -> (),
	read detents: () -> { SheetDetent },
	read detent: () -> SheetDetent,
	read set_detent: (detent: SheetDetent) -> (),
	read can_dismiss: () -> boolean,
	read set_can_dismiss: (allowed: boolean) -> (),
	read request_dismiss: () -> boolean,
	read begin_dismiss: (token: string | number) -> boolean,
	read commit_dismiss: (token: string | number) -> boolean,
	read cancel_dismiss: (token: string | number) -> boolean,
}

local SNAPSHOT_VERSION = 1
local DEFAULT_MAX_MOUNTED = 5
local DEFAULT_MAX_DEEP_LINKS = 32
local MAX_SNAPSHOT_DEPTH = 32

-- Monotonic across the context so restored or duplicate routes always get fresh IDs.
local next_instance_id = 0

local function alloc_instance_id(): number
	next_instance_id += 1
	return next_instance_id
end

local function is_finite_number(value: any): boolean
	return type(value) == "number"
		and value == value
		and value ~= math.huge
		and value ~= -math.huge
end

local function is_valid_token(token: any): boolean
	if type(token) == "string" then
		return #token > 0
	end
	return is_finite_number(token)
end

-- Deeply validates and clones plain serializable data (no functions, metatables,
-- non-finite numbers, userdata, threads, or cycles).
local function clone_plain(
	value: any,
	seen: { [any]: true },
	depth: number
): (boolean, any, string?)
	if value == nil or type(value) == "boolean" or type(value) == "string" then
		return true, value, nil
	end
	if type(value) == "number" then
		if not is_finite_number(value) then
			return false, nil, "snapshot data contains a non-finite number"
		end
		return true, value, nil
	end
	if type(value) ~= "table" then
		return false, nil, `snapshot data contains unsupported {type(value)}`
	end
	if getmetatable(value) ~= nil then
		return false, nil, "snapshot data contains a table with a metatable"
	end
	if depth > MAX_SNAPSHOT_DEPTH then
		return false, nil, "snapshot data exceeds maximum nesting depth"
	end
	if seen[value] then
		return false, nil, "snapshot data contains a cycle"
	end
	seen[value] = true
	local copy: { [any]: any } = {}
	for k, v in value do
		if type(k) ~= "string" and not is_finite_number(k) then
			seen[value] = nil
			return false, nil, `snapshot data has unsupported key type {type(k)}`
		end
		local ok, cloned, err = clone_plain(v, seen, depth + 1)
		if not ok then
			seen[value] = nil
			return false, nil, err
		end
		copy[k] = cloned
	end
	seen[value] = nil
	return true, table.freeze(copy), nil
end

local function check_params(params: any, where: string): RouteParams?
	if params == nil then
		return nil
	end
	if type(params) ~= "table" then
		owner.raise("invalid_argument", `{where} params must be a table or nil, received {type(params)}`)
	end
	return params
end

type MutableEntry = {
	instance_id: number,
	route: string,
	params: RouteParams?,
	can_dismiss: boolean,
	mounted: boolean,
	active: boolean,
	cleanups: { () -> () },
}

type DeepLink = {
	route: string,
	params: RouteParams?,
}

local function freeze_entry(item: MutableEntry): StackEntry
	return table.freeze({
		instance_id = item.instance_id,
		route = item.route,
		params = item.params,
		can_dismiss = item.can_dismiss,
		mounted = item.mounted,
		active = item.active,
		layout_deferred = not item.active,
	})
end

local function create_stack(config: StackConfig): Stack
	if type(config) ~= "table" then
		owner.raise("invalid_argument", `nav.create_stack expects a table, received {type(config)}`)
	end
	if type(config.routes) ~= "table" then
		owner.raise("invalid_argument", "nav.create_stack requires a routes table")
	end
	if type(config.initial) ~= "string" or config.routes[config.initial] == nil then
		owner.raise("invalid_argument", "nav.create_stack initial route must exist in routes")
	end

	local max_mounted = DEFAULT_MAX_MOUNTED
	if config.max_mounted ~= nil then
		local m = config.max_mounted
		if not is_finite_number(m) or m < 1 or math.floor(m) ~= m then
			owner.raise("invalid_argument", "max_mounted must be a positive integer")
		end
		max_mounted = m
	end

	local max_deep_links = DEFAULT_MAX_DEEP_LINKS
	if config.max_deep_links ~= nil then
		local limit = config.max_deep_links
		if not is_finite_number(limit) or limit < 1 or math.floor(limit) ~= limit then
			owner.raise("invalid_argument", "max_deep_links must be a positive integer")
		end
		max_deep_links = limit
	end

	local routes = config.routes
	local initial_route = config.initial
	local initial_params = check_params(config.initial_params, "nav.create_stack")
	local allow_route = config.allow_route
	local on_back_blocked = config.on_back_blocked
	local on_evict = config.on_evict
	local on_deep_link_dropped = config.on_deep_link_dropped

	local function validate_route(route: any, where: string): string
		if type(route) ~= "string" or routes[route] == nil then
			owner.raise("invalid_argument", `{where}: unknown route \`{tostring(route)}\``)
		end
		return route
	end

	local function new_entry(route: string, params: RouteParams?): MutableEntry
		return {
			instance_id = alloc_instance_id(),
			route = route,
			params = params,
			can_dismiss = true,
			mounted = true,
			active = true,
			cleanups = {},
		}
	end

	local function dispose_entry(entry: MutableEntry)
		local list = entry.cleanups
		entry.cleanups = {}
		local reported = 0
		for at = #list, 1, -1 do
			local ok, failure = owner.run({ phase = "effect", untracked = true }, list[at])
			if not ok then
				reported += 1
				if reported <= 4 then
					owner.report(failure)
				end
			end
		end
	end

	local items: { MutableEntry } = {}
	local pending: PendingTransition? = nil
	local ready = false
	local deep_links: { DeepLink } = {}

	local entries_get, entries_set = signals.signal(table.freeze({}) :: { StackEntry })
	local pending_get, pending_set = signals.signal(nil :: PendingTransition?)
	local ready_get, ready_set = signals.signal(false)

	local top_get = signals.computed(function(): StackEntry
		local list = entries_get()
		return list[#list]
	end)

	local can_go_back_get = signals.computed(function(): boolean
		return #entries_get() > 1
	end)

	local can_dismiss_get = signals.computed(function(): boolean
		return top_get().can_dismiss
	end)

	local mounted_entries_get = signals.computed(function(): { StackEntry }
		local list = entries_get()
		local out: { StackEntry } = {}
		for _, entry in list do
			if entry.mounted then
				table.insert(out, entry)
			end
		end
		return table.freeze(out)
	end)

	local function publish()
		local count = #items
		local evicted: { StackEntry } = {}
		local mount_floor = math.max(1, count - max_mounted + 1)
		for idx = 1, count do
			local entry = items[idx]
			local should_mount = idx >= mount_floor
			local should_be_active = idx == count
			if entry.mounted and not should_mount then
				entry.mounted = false
				entry.active = false
				dispose_entry(entry)
				table.insert(evicted, freeze_entry(entry))
			else
				entry.mounted = should_mount
				entry.active = should_be_active
			end
		end
		local frozen: { StackEntry } = {}
		for idx = 1, count do
			frozen[idx] = freeze_entry(items[idx])
		end
		entries_set(table.freeze(frozen))
		if on_evict then
			for _, entry in evicted do
				on_evict(entry)
			end
		end
	end

	local function clear_pending()
		if pending ~= nil then
			pending = nil
			pending_set(nil)
		end
	end

	local function route_allowed(route: string, params: RouteParams?): boolean
		if routes[route] == nil then
			return false
		end
		if allow_route then
			return allow_route(route, params) == true
		end
		return true
	end

	local function push_internal(route: string, params: RouteParams?): number
		clear_pending()
		local entry = new_entry(route, params)
		table.insert(items, entry)
		publish()
		return entry.instance_id
	end

	local function drain_deep_links()
		if not ready or pending ~= nil then
			return
		end
		while ready and pending == nil and #deep_links > 0 do
			local next_link = table.remove(deep_links, 1) :: DeepLink
			if route_allowed(next_link.route, next_link.params) then
				push_internal(next_link.route, next_link.params)
			end
		end
	end

	local function push(route: string, params: RouteParams?): number
		local valid_route = validate_route(route, "nav.push")
		local valid_params = check_params(params, "nav.push")
		return push_internal(valid_route, valid_params)
	end

	local function pop(force: boolean?): boolean
		if #items <= 1 then
			return false
		end
		local current_top = items[#items]
		if not force and not current_top.can_dismiss then
			if on_back_blocked then
				on_back_blocked(freeze_entry(current_top))
			end
			return false
		end
		clear_pending()
		local removed = table.remove(items) :: MutableEntry
		removed.mounted = false
		removed.active = false
		dispose_entry(removed)
		publish()
		return true
	end

	local function replace(route: string, params: RouteParams?): number
		local valid_route = validate_route(route, "nav.replace")
		local valid_params = check_params(params, "nav.replace")
		clear_pending()
		if #items > 0 then
			local removed = table.remove(items) :: MutableEntry
			removed.mounted = false
			removed.active = false
			dispose_entry(removed)
		end
		local entry = new_entry(valid_route, valid_params)
		table.insert(items, entry)
		publish()
		return entry.instance_id
	end

	local function reset(route: string, params: RouteParams?): number
		local valid_route = validate_route(route, "nav.reset")
		local valid_params = check_params(params, "nav.reset")
		clear_pending()
		local old_items = items
		items = { new_entry(valid_route, valid_params) }
		for idx = #old_items, 1, -1 do
			old_items[idx].mounted = false
			old_items[idx].active = false
			dispose_entry(old_items[idx])
		end
		publish()
		return items[1].instance_id
	end

	local function set_can_dismiss(instance_id: number, allowed: boolean): boolean
		if type(allowed) ~= "boolean" then
			owner.raise("invalid_argument", "set_can_dismiss expects a boolean")
		end
		for _, entry in items do
			if entry.instance_id == instance_id then
				if entry.can_dismiss ~= allowed then
					entry.can_dismiss = allowed
					publish()
				end
				return true
			end
		end
		return false
	end

	local function on_entry_dispose(instance_id: number, cleanup: () -> ()): boolean
		if type(cleanup) ~= "function" then
			owner.raise("invalid_argument", "on_entry_dispose expects a function")
		end
		for _, entry in items do
			if entry.instance_id == instance_id then
				if not entry.mounted then
					return false
				end
				table.insert(entry.cleanups, cleanup)
				return true
			end
		end
		return false
	end

	local function begin_transition(token: string | number): boolean
		if not is_valid_token(token) then
			owner.raise("invalid_argument", "begin_transition expects a non-empty string or finite number token")
		end
		if #items <= 1 then
			return false
		end
		local current_top = items[#items]
		if not current_top.can_dismiss then
			if on_back_blocked then
				on_back_blocked(freeze_entry(current_top))
			end
			return false
		end
		if pending ~= nil and pending.token == token then
			return false
		end
		local next_pending: PendingTransition = table.freeze({
			token = token,
			from_instance_id = current_top.instance_id,
		})
		pending = next_pending
		pending_set(next_pending)
		return true
	end

	local function commit_transition(token: string | number): boolean
		local active = pending
		if active == nil or active.token ~= token then
			return false
		end
		clear_pending()
		if #items <= 1 then
			drain_deep_links()
			return false
		end
		local current_top = items[#items]
		if current_top.instance_id ~= active.from_instance_id then
			drain_deep_links()
			return false
		end
		local removed = table.remove(items) :: MutableEntry
		removed.mounted = false
		removed.active = false
		dispose_entry(removed)
		publish()
		drain_deep_links()
		return true
	end

	local function cancel_transition(token: string | number): boolean
		local active = pending
		if active == nil or active.token ~= token then
			return false
		end
		clear_pending()
		drain_deep_links()
		return true
	end

	local function enqueue_deep_link(route: string, params: RouteParams?)
		if type(route) ~= "string" then
			owner.raise("invalid_argument", `enqueue_deep_link expects a string route, received {type(route)}`)
		end
		local valid_params = check_params(params, "enqueue_deep_link")
		local dropped: { DeepLink } = {}
		while #deep_links >= max_deep_links do
			local removed = table.remove(deep_links, 1) :: DeepLink
			table.insert(dropped, removed)
		end
		table.insert(deep_links, { route = route, params = valid_params })
		if on_deep_link_dropped then
			for _, item in dropped do
				on_deep_link_dropped(item.route, item.params)
			end
		end
		drain_deep_links()
	end

	local function mark_ready()
		if not ready then
			ready = true
			ready_set(true)
		end
		drain_deep_links()
	end

	local function snapshot(): StackSnapshot
		local out: { SnapshotEntry } = {}
		for idx, entry in items do
			local cloned_params: RouteParams? = nil
			if entry.params ~= nil then
				local ok, cloned, err = clone_plain(entry.params, {}, 0)
				if not ok then
					owner.raise("invalid_argument", err or "snapshot params must be plain data")
				end
				cloned_params = cloned
			end
			out[idx] = table.freeze({
				route = entry.route,
				params = cloned_params,
			})
		end
		return table.freeze({
			version = SNAPSHOT_VERSION,
			entries = table.freeze(out),
		})
	end

	local function validate_snapshot(saved: any): (boolean, { MutableEntry }?)
		if type(saved) ~= "table" or getmetatable(saved) ~= nil then
			return false, nil
		end
		if saved.version ~= SNAPSHOT_VERSION then
			return false, nil
		end
		local raw_entries = saved.entries
		if type(raw_entries) ~= "table" or getmetatable(raw_entries) ~= nil then
			return false, nil
		end
		local count = #raw_entries
		if count < 1 then
			return false, nil
		end
		-- Reject non-array keys or gaps in entries.
		local key_count = 0
		for _ in raw_entries do
			key_count += 1
		end
		if key_count ~= count then
			return false, nil
		end
		local built: { MutableEntry } = {}
		for idx = 1, count do
			local raw = raw_entries[idx]
			if type(raw) ~= "table" or getmetatable(raw) ~= nil then
				return false, nil
			end
			if type(raw.route) ~= "string" then
				return false, nil
			end
			local cloned_params: RouteParams? = nil
			if raw.params ~= nil then
				if type(raw.params) ~= "table" then
					return false, nil
				end
				local ok, cloned = clone_plain(raw.params, {}, 0)
				if not ok then
					return false, nil
				end
				cloned_params = cloned
			end
			if not route_allowed(raw.route, cloned_params) then
				return false, nil
			end
			built[idx] = new_entry(raw.route, cloned_params)
		end
		return true, built
	end

	local function restore(saved: any): boolean
		clear_pending()
		local ok, built = validate_snapshot(saved)
		local old_items = items
		local restored = ok and built ~= nil
		if restored and built then
			items = built
		else
			items = { new_entry(initial_route, initial_params) }
		end
		for idx = #old_items, 1, -1 do
			old_items[idx].mounted = false
			old_items[idx].active = false
			dispose_entry(old_items[idx])
		end
		publish()
		return restored
	end

	-- Initialize stack from restore snapshot (if supplied) or initial route.
	if config.restore ~= nil then
		restore(config.restore)
	else
		items = { new_entry(initial_route, initial_params) }
		publish()
	end

	return table.freeze({
		push = push,
		pop = pop,
		replace = replace,
		reset = reset,
		entries = entries_get,
		top = top_get,
		can_go_back = can_go_back_get,
		can_dismiss = can_dismiss_get,
		mounted_entries = mounted_entries_get,
		pending_transition = pending_get,
		is_ready = ready_get,
		pending_deep_links = function(): number
			return #deep_links
		end,
		set_can_dismiss = set_can_dismiss,
		on_entry_dispose = on_entry_dispose,
		begin_transition = begin_transition,
		commit_transition = commit_transition,
		cancel_transition = cancel_transition,
		enqueue_deep_link = enqueue_deep_link,
		mark_ready = mark_ready,
		snapshot = snapshot,
		restore = restore,
	})
end

local function create_tabs(config: TabsConfig): Tabs
	if type(config) ~= "table" or type(config.tabs) ~= "table" or #config.tabs < 1 then
		owner.raise("invalid_argument", "nav.create_tabs requires a non-empty tabs list")
	end

	local ids: { string } = {}
	local stacks: { [string]: Stack } = {}
	for _, tab in config.tabs do
		if type(tab) ~= "table" or type(tab.id) ~= "string" or #tab.id == 0 then
			owner.raise("invalid_argument", "each tab requires a non-empty string id")
		end
		if stacks[tab.id] ~= nil then
			owner.raise("invalid_argument", `duplicate tab id \`{tab.id}\``)
		end
		table.insert(ids, tab.id)
		stacks[tab.id] = create_stack({
			routes = tab.routes,
			initial = tab.initial,
			initial_params = tab.initial_params,
			max_mounted = tab.max_mounted,
			max_deep_links = tab.max_deep_links,
			allow_route = tab.allow_route,
			on_back_blocked = tab.on_back_blocked,
			on_evict = tab.on_evict,
			on_deep_link_dropped = tab.on_deep_link_dropped,
		})
	end

	local initial_id = config.initial or ids[1]
	if stacks[initial_id] == nil then
		owner.raise("invalid_argument", `nav.create_tabs initial tab \`{tostring(initial_id)}\` does not exist`)
	end

	local current_selected = initial_id
	local selected_get, selected_set = signals.signal(initial_id)
	local frozen_ids = table.freeze(ids)

	local function select_tab(id: string)
		if type(id) ~= "string" or stacks[id] == nil then
			owner.raise("invalid_argument", `nav.tabs.select: unknown tab \`{tostring(id)}\``)
		end
		current_selected = id
		selected_set(id)
	end

	local function stack_of(id: string?): Stack
		local target = if id ~= nil then id else current_selected
		local found = stacks[target]
		if not found then
			owner.raise("invalid_argument", `nav.tabs.stack: unknown tab \`{tostring(target)}\``)
		end
		return found
	end

	local function snapshot(): TabsSnapshot
		local stack_snaps: { [string]: StackSnapshot } = {}
		for _, id in frozen_ids do
			stack_snaps[id] = stacks[id].snapshot()
		end
		return table.freeze({
			version = SNAPSHOT_VERSION,
			selected = current_selected,
			stacks = table.freeze(stack_snaps),
		})
	end

	local function restore(saved: any): boolean
		if type(saved) ~= "table" or getmetatable(saved) ~= nil or saved.version ~= SNAPSHOT_VERSION then
			current_selected = initial_id
			selected_set(initial_id)
			for _, id in frozen_ids do
				stacks[id].restore(nil)
			end
			return false
		end
		local all_ok = true
		if type(saved.selected) == "string" and stacks[saved.selected] ~= nil then
			current_selected = saved.selected
			selected_set(saved.selected)
		else
			current_selected = initial_id
			selected_set(initial_id)
			all_ok = false
		end
		local saved_stacks = if type(saved.stacks) == "table" then saved.stacks else nil
		for _, id in frozen_ids do
			local tab_snap = if saved_stacks then saved_stacks[id] else nil
			local ok = stacks[id].restore(tab_snap)
			if not ok then
				all_ok = false
			end
		end
		return all_ok
	end

	if config.restore ~= nil then
		restore(config.restore)
	end

	return table.freeze({
		selected = selected_get,
		select = select_tab,
		stack = stack_of,
		tab_ids = function(): { string }
			return frozen_ids
		end,
		snapshot = snapshot,
		restore = restore,
	})
end

local function valid_detent(value: any): boolean
	if value == "small" or value == "medium" or value == "large" then
		return true
	end
	return is_finite_number(value) and value > 0 and value <= 1
end

local function create_sheet(config: SheetConfig?): Sheet
	local cfg: SheetConfig = if config ~= nil then config else {}
	if type(cfg) ~= "table" then
		owner.raise("invalid_argument", `nav.create_sheet expects a table or nil, received {type(cfg)}`)
	end

	local raw_detents: { SheetDetent } = if cfg.detents ~= nil
		then cfg.detents
		else { "medium" :: SheetDetent, "large" :: SheetDetent }
	if type(raw_detents) ~= "table" or #raw_detents < 1 then
		owner.raise("invalid_argument", "nav.create_sheet detents must be a non-empty list")
	end
	local detents_copy: { SheetDetent } = {}
	for idx, d in raw_detents do
		if not valid_detent(d) then
			owner.raise("invalid_argument", "invalid sheet detent")
		end
		detents_copy[idx] = d
	end
	local frozen_detents = table.freeze(detents_copy)

	local initial_detent: SheetDetent = cfg.initial_detent or frozen_detents[1]
	if not valid_detent(initial_detent) then
		owner.raise("invalid_argument", "invalid initial_detent")
	end

	local current_open = cfg.open == true
	local current_dismissible = if cfg.can_dismiss == nil then true else cfg.can_dismiss == true
	local open_get, open_set = signals.signal(current_open)
	local detent_get, detent_set = signals.signal(initial_detent)
	local can_dismiss_get, can_dismiss_set = signals.signal(current_dismissible)
	local pending_token: (string | number)? = nil

	local on_dismiss = cfg.on_dismiss
	local on_back_blocked = cfg.on_back_blocked

	local function open_sheet(d: SheetDetent?)
		pending_token = nil
		if d ~= nil then
			if not valid_detent(d) then
				owner.raise("invalid_argument", "invalid sheet detent")
			end
			detent_set(d)
		end
		current_open = true
		open_set(true)
	end

	local function close_sheet()
		pending_token = nil
		local was_open = current_open
		current_open = false
		open_set(false)
		if was_open and on_dismiss then
			on_dismiss()
		end
	end

	local function set_detent(d: SheetDetent)
		if not valid_detent(d) then
			owner.raise("invalid_argument", "invalid sheet detent")
		end
		detent_set(d)
	end

	local function set_can_dismiss(allowed: boolean)
		if type(allowed) ~= "boolean" then
			owner.raise("invalid_argument", "set_can_dismiss expects a boolean")
		end
		current_dismissible = allowed
		can_dismiss_set(allowed)
	end

	local function request_dismiss(): boolean
		if not current_open then
			return false
		end
		if not current_dismissible then
			if on_back_blocked then
				on_back_blocked()
			end
			return false
		end
		close_sheet()
		return true
	end

	local function begin_dismiss(token: string | number): boolean
		if not is_valid_token(token) then
			owner.raise("invalid_argument", "begin_dismiss expects a valid token")
		end
		if not current_open then
			return false
		end
		if not current_dismissible then
			if on_back_blocked then
				on_back_blocked()
			end
			return false
		end
		if pending_token == token then
			return false
		end
		pending_token = token
		return true
	end

	local function commit_dismiss(token: string | number): boolean
		if pending_token == nil or pending_token ~= token then
			return false
		end
		pending_token = nil
		if not current_open then
			return false
		end
		close_sheet()
		return true
	end

	local function cancel_dismiss(token: string | number): boolean
		if pending_token == nil or pending_token ~= token then
			return false
		end
		pending_token = nil
		return true
	end

	return table.freeze({
		is_open = open_get,
		open = open_sheet,
		close = close_sheet,
		detents = function(): { SheetDetent }
			return frozen_detents
		end,
		detent = detent_get,
		set_detent = set_detent,
		can_dismiss = can_dismiss_get,
		set_can_dismiss = set_can_dismiss,
		request_dismiss = request_dismiss,
		begin_dismiss = begin_dismiss,
		commit_dismiss = commit_dismiss,
		cancel_dismiss = cancel_dismiss,
	})
end

return table.freeze({
	SNAPSHOT_VERSION = SNAPSHOT_VERSION,
	DEFAULT_MAX_MOUNTED = DEFAULT_MAX_MOUNTED,
	DEFAULT_MAX_DEEP_LINKS = DEFAULT_MAX_DEEP_LINKS,
	create_stack = create_stack,
	create_tabs = create_tabs,
	create_sheet = create_sheet,
})
