--!strict
-- UTF-16 editor offset/sequencing helpers and keyed virtualized list state with
-- Fenwick-tree prefix sums, height caching, anchor preservation, and cell recycling.

local builtins = require("@perigee/builtins")
local component = require("@perigee/component")
local flow = require("@perigee/flow")
local owner = require("@perigee/owner")
local signals = require("@perigee/signals")

-- ============================================================================
-- UTF-16 <-> Luau UTF-8 Byte Offsets & Editor Sequencing
-- ============================================================================

export type BoundaryMode = "strict" | "clamp_start" | "clamp_end"

export type PendingReplacement = {
	read base_seq: number,
	read replacement: string,
	read start_utf16: number,
	read end_utf16: number,
}

export type EditorState = {
	read text: string,
	read seq: number,
	read composing: boolean,
	read pending: PendingReplacement?,
	read editor_id: (string | number)?,
}

export type EditStatus = "applied" | "stale" | "deferred" | "invalid"

export type EditOutcome = {
	read status: EditStatus,
	read text: string,
	read seq: number,
	read composing: boolean,
	read pending: PendingReplacement?,
	read editor_id: (string | number)?,
	read reason: string?,
}

local function is_finite_integer(value: any): boolean
	return type(value) == "number"
		and value == value
		and value ~= math.huge
		and value ~= -math.huge
		and math.floor(value) == value
end

local function assert_utf8_string(value: any, where: string): string
	if type(value) ~= "string" then
		owner.raise("invalid_argument", `{where} expects a string, received {type(value)}`)
	end
	if utf8.len(value) == nil then
		owner.raise("invalid_argument", `{where} received invalid UTF-8`)
	end
	return value
end

local function utf16_len(s: string): number
	local text = assert_utf8_string(s, "utf16.len")
	local units = 0
	for _, cp in utf8.codes(text) do
		units += if cp >= 0x10000 then 2 else 1
	end
	return units
end

local function utf16_to_byte_checked(
	text: string,
	utf16_offset: number,
	mode: BoundaryMode
): (number?, string?)
	if not is_finite_integer(utf16_offset) or utf16_offset < 0 then
		return nil, "utf16 offset must be a non-negative integer"
	end
	if utf16_offset == 0 then
		return 1, nil
	end
	local units = 0
	local byte_len = #text
	for byte_pos, cp in utf8.codes(text) do
		local width = if cp >= 0x10000 then 2 else 1
		local next_units = units + width
		if utf16_offset == units then
			return byte_pos, nil
		end
		if utf16_offset < next_units then
			-- Lands inside a UTF-16 surrogate pair (astral scalar).
			if mode == "clamp_start" then
				return byte_pos, nil
			elseif mode == "clamp_end" then
				local next_byte = byte_pos + 4
				return math.min(next_byte, byte_len + 1), nil
			end
			return nil, "utf16 offset splits a surrogate pair"
		end
		units = next_units
	end
	if utf16_offset == units then
		return byte_len + 1, nil
	end
	return nil, "utf16 offset out of range"
end

local function utf16_to_byte(s: string, utf16_offset: number, mode: BoundaryMode?): number
	local text = assert_utf8_string(s, "utf16.to_byte")
	local resolved_mode: BoundaryMode = mode or "strict"
	if
		resolved_mode ~= "strict"
		and resolved_mode ~= "clamp_start"
		and resolved_mode ~= "clamp_end"
	then
		owner.raise("invalid_argument", `utf16.to_byte unknown mode \`{tostring(resolved_mode)}\``)
	end
	local byte_pos, err = utf16_to_byte_checked(text, utf16_offset, resolved_mode)
	if not byte_pos then
		return owner.raise("invalid_argument", err or "invalid utf16 offset")
	end
	return byte_pos
end

local function utf16_from_byte(s: string, byte_offset: number): number
	local text = assert_utf8_string(s, "utf16.from_byte")
	local byte_len = #text
	if not is_finite_integer(byte_offset) or byte_offset < 1 or byte_offset > byte_len + 1 then
		return owner.raise("invalid_argument", "byte offset out of range")
	end
	local units = 0
	for byte_pos, cp in utf8.codes(text) do
		if byte_pos == byte_offset then
			return units
		end
		if byte_pos > byte_offset then
			return owner.raise("invalid_argument", "byte offset is not a UTF-8 character boundary")
		end
		units += if cp >= 0x10000 then 2 else 1
	end
	if byte_offset == byte_len + 1 then
		return units
	end
	return owner.raise("invalid_argument", "byte offset is not a UTF-8 character boundary")
end

local function make_editor_state(
	text: string,
	seq: number?,
	composing: boolean?,
	editor_id: (string | number)?
): EditorState
	local valid_text = assert_utf8_string(text, "utf16.editor_state")
	local resolved_seq = if seq ~= nil then seq else 0
	if not is_finite_integer(resolved_seq) or resolved_seq < 0 then
		owner.raise("invalid_argument", "editor seq must be a non-negative integer")
	end
	return table.freeze({
		text = valid_text,
		seq = resolved_seq,
		composing = composing == true,
		pending = nil,
		editor_id = editor_id,
	})
end

local function begin_composition(state: EditorState): EditorState
	return table.freeze({
		text = state.text,
		seq = state.seq,
		composing = true,
		pending = state.pending,
		editor_id = state.editor_id,
	})
end

local function apply_native_edit(
	state: EditorState,
	next_text: string,
	next_seq: number,
	composing: boolean?
): EditorState
	local valid_text = assert_utf8_string(next_text, "utf16.apply_native_edit")
	if not is_finite_integer(next_seq) or next_seq < state.seq then
		owner.raise("invalid_argument", "native edit seq must be monotonic")
	end
	local next_composing = if composing ~= nil then composing else state.composing
	-- If a newer native edit arrives while not composing, drop stale pending replacements.
	local next_pending = state.pending
	if next_pending ~= nil and next_seq > next_pending.base_seq and not next_composing then
		next_pending = nil
	end
	return table.freeze({
		text = valid_text,
		seq = next_seq,
		composing = next_composing,
		pending = next_pending,
		editor_id = state.editor_id,
	})
end

local function apply_edit(
	current: string | EditorState,
	seq: number,
	base_seq: number,
	replacement: string,
	start_utf16: number,
	end_utf16: number,
	composing: boolean?
): EditOutcome
	local cur_text: string
	local cur_seq: number
	local cur_composing: boolean
	local cur_pending: PendingReplacement? = nil
	local cur_editor_id: (string | number)? = nil

	if type(current) == "table" then
		cur_text = assert_utf8_string(current.text, "utf16.apply_edit")
		cur_seq = seq
		cur_composing = if composing ~= nil then composing else (current.composing == true)
		cur_pending = current.pending
		cur_editor_id = current.editor_id
	else
		cur_text = assert_utf8_string(current, "utf16.apply_edit")
		cur_seq = seq
		cur_composing = composing == true
	end

	local valid_replacement = assert_utf8_string(replacement, "utf16.apply_edit")
	if not is_finite_integer(cur_seq) or cur_seq < 0 then
		owner.raise("invalid_argument", "utf16.apply_edit seq must be a non-negative integer")
	end
	if not is_finite_integer(base_seq) or base_seq < 0 then
		owner.raise("invalid_argument", "utf16.apply_edit base_seq must be a non-negative integer")
	end

	if base_seq < cur_seq then
		return table.freeze({
			status = "stale" :: EditStatus,
			text = cur_text,
			seq = cur_seq,
			composing = cur_composing,
			pending = cur_pending,
			editor_id = cur_editor_id,
			reason = "replacement base_seq is older than current seq",
		})
	end
	if base_seq > cur_seq then
		return table.freeze({
			status = "invalid" :: EditStatus,
			text = cur_text,
			seq = cur_seq,
			composing = cur_composing,
			pending = cur_pending,
			editor_id = cur_editor_id,
			reason = "replacement base_seq is ahead of current seq",
		})
	end

	if
		not is_finite_integer(start_utf16)
		or not is_finite_integer(end_utf16)
		or start_utf16 < 0
		or end_utf16 < start_utf16
	then
		return table.freeze({
			status = "invalid" :: EditStatus,
			text = cur_text,
			seq = cur_seq,
			composing = cur_composing,
			pending = cur_pending,
			editor_id = cur_editor_id,
			reason = "invalid UTF-16 edit range",
		})
	end

	local start_byte, start_err = utf16_to_byte_checked(cur_text, start_utf16, "strict")
	if not start_byte then
		return table.freeze({
			status = "invalid" :: EditStatus,
			text = cur_text,
			seq = cur_seq,
			composing = cur_composing,
			pending = cur_pending,
			editor_id = cur_editor_id,
			reason = start_err,
		})
	end
	local end_byte, end_err = utf16_to_byte_checked(cur_text, end_utf16, "strict")
	if not end_byte then
		return table.freeze({
			status = "invalid" :: EditStatus,
			text = cur_text,
			seq = cur_seq,
			composing = cur_composing,
			pending = cur_pending,
			editor_id = cur_editor_id,
			reason = end_err,
		})
	end

	if cur_composing then
		local deferred: PendingReplacement = table.freeze({
			base_seq = base_seq,
			replacement = valid_replacement,
			start_utf16 = start_utf16,
			end_utf16 = end_utf16,
		})
		return table.freeze({
			status = "deferred" :: EditStatus,
			text = cur_text,
			seq = cur_seq,
			composing = true,
			pending = deferred,
			editor_id = cur_editor_id,
			reason = "deferred during active IME composition",
		})
	end

	local next_text = string.sub(cur_text, 1, start_byte - 1)
		.. valid_replacement
		.. string.sub(cur_text, end_byte)

	return table.freeze({
		status = "applied" :: EditStatus,
		text = next_text,
		seq = cur_seq + 1,
		composing = false,
		pending = nil,
		editor_id = cur_editor_id,
		reason = nil,
	})
end

local function commit_composition(
	state: EditorState,
	committed_text: string,
	next_seq: number
): EditOutcome
	local valid_text = assert_utf8_string(committed_text, "utf16.commit_composition")
	if not is_finite_integer(next_seq) or next_seq < state.seq then
		owner.raise("invalid_argument", "commit_composition seq must be monotonic")
	end
	local pending = state.pending
	if pending == nil then
		return table.freeze({
			status = "applied" :: EditStatus,
			text = valid_text,
			seq = next_seq,
			composing = false,
			pending = nil,
			editor_id = state.editor_id,
			reason = nil,
		})
	end
	-- Recheck the deferred replacement against the committed text and sequence.
	local committed_state: EditorState = table.freeze({
		text = valid_text,
		seq = next_seq,
		composing = false,
		pending = nil,
		editor_id = state.editor_id,
	})
	return apply_edit(
		committed_state,
		next_seq,
		pending.base_seq,
		pending.replacement,
		pending.start_utf16,
		pending.end_utf16,
		false
	)
end

local utf16 = table.freeze({
	len = utf16_len,
	to_byte = utf16_to_byte,
	from_byte = utf16_from_byte,
	editor_state = make_editor_state,
	begin_composition = begin_composition,
	apply_native_edit = apply_native_edit,
	commit_composition = commit_composition,
	apply_edit = apply_edit,
})

-- ============================================================================
-- Virtualized List State, Height Cache, Anchor Preservation & Cell Recycling
-- ============================================================================

export type RowKey = string | number

export type ListAnchor = {
	read key: RowKey?,
	read offset_px: number,
}

export type CellSlot<T> = {
	read cell_id: number,
	read key: RowKey,
	read index: number,
	read binding_gen: number,
	read top_px: number,
	read height_px: number,
	read pinned: boolean,
	read item: () -> T,
	read local_state: { [string]: any },
}

export type ViewportUpdate = {
	read viewport_top: number,
	read viewport_height: number,
	read velocity_px_per_s: number?,
	read prep_ms: number?,
	read margin_px: number?,
	read width_px: number?,
}

export type VirtualListConfig<T> = {
	read key: (item: T) -> RowKey,
	read estimate_height_px: number?,
	read estimate_height: ((item: T, metrics_gen: number) -> number)?,
	read content_rev: ((item: T) -> number)?,
	read estimate_row_bytes: ((item: T) -> number)?,
	read width_px: number?,
	read metrics_gen: number?,
	read prep_ms: number?,
	read margin_px: number?,
	read max_rows: number?,
	read max_bytes: number?,
	read max_cache_entries: number?,
}

type ListView<T> = {
	read style: component.Value<builtins.ListStyle>?,
	read axis: ("vertical" | "horizontal")?,
	read overscan: number?,
	read render: (item: () -> T) -> component.Node,
}

export type VirtualList<T> = {
	read render: (view: ListView<T>) -> component.Node,
	read set_items: (items: { T }) -> (),
	read update_viewport: (update: ViewportUpdate) -> (),
	read set_measured_height: (
		key: RowKey,
		height_px: number,
		width_px: number?,
		content_rev: number?,
		metrics_gen: number?
	) -> boolean,
	read invalidate_metrics: (new_metrics_gen: number, new_estimate_height_px: number?) -> (),
	read set_focused_key: (key: RowKey?) -> (),
	read mounted: () -> { CellSlot<T> },
	read mounted_by_key: (key: RowKey) -> CellSlot<T>?,
	read anchor: () -> ListAnchor,
	read viewport_top: () -> number,
	read total_height: () -> number,
	read item_count: () -> number,
	read window_gen: () -> number,
	read cancelled_windows: () -> number,
	read metrics_gen: () -> number,
	read row_offset: (key: RowKey) -> number?,
	read row_height: (key: RowKey) -> number?,
	read on_cell_cleanup: (cell_id: number, fn: () -> ()) -> boolean,
}

type MutableCell<T> = {
	cell_id: number,
	binding_gen: number,
	key: RowKey?,
	item_value: T?,
	item_get: (() -> T)?,
	item_set: ((T) -> ())?,
	local_state: { [string]: any },
	cleanups: { () -> () },
}

local DEFAULT_ESTIMATE_HEIGHT = 48
local DEFAULT_ROW_BYTES = 256
local DEFAULT_PREP_MS = 16
local DEFAULT_MARGIN_PX = 96
local DEFAULT_MAX_ROWS = 64
local DEFAULT_MAX_BYTES = 1024 * 1024
local DEFAULT_MAX_CACHE_ENTRIES = 20000

local function is_finite_non_negative(value: any): boolean
	return type(value) == "number"
		and value == value
		and value ~= math.huge
		and value >= 0
end

local function is_finite_positive(value: any): boolean
	return type(value) == "number"
		and value == value
		and value ~= math.huge
		and value > 0
end

local function is_valid_key(value: any): boolean
	if type(value) == "string" then
		return true
	end
	return type(value) == "number" and value == value and value ~= math.huge and value ~= -math.huge
end

local function cache_key(
	key: RowKey,
	width_px: number,
	content_rev: number,
	metrics_gen: number
): string
	local prefix = if type(key) == "string" then `s:{key}` else `n:{tostring(key)}`
	return `{prefix}\0{width_px}\0{content_rev}\0{metrics_gen}`
end

-- Lowest set bit for 1-based Fenwick tree indices.
local function lsb(x: number): number
	return bit32.band(x, bit32.bnot(x) + 1)
end

local function bit_build(heights: { number }, count: number): { number }
	local tree: { number } = table.create(count, 0)
	for i = 1, count do
		tree[i] += heights[i]
		local parent = i + lsb(i)
		if parent <= count then
			tree[parent] += tree[i]
		end
	end
	return tree
end

local function bit_add(tree: { number }, count: number, idx: number, delta: number)
	local i = idx
	while i <= count do
		tree[i] += delta
		i += lsb(i)
	end
end

local function bit_prefix_sum(tree: { number }, idx: number): number
	local sum = 0
	local i = idx
	while i > 0 do
		sum += tree[i]
		i -= lsb(i)
	end
	return sum
end

-- Smallest 1-based index whose cumulative sum is strictly greater than `target_px`.
local function bit_lower_bound(tree: { number }, count: number, target_px: number): number
	if count == 0 then
		return 0
	end
	local idx = 0
	local acc = 0
	local step = 1
	while step * 2 <= count do
		step *= 2
	end
	while step > 0 do
		local next_idx = idx + step
		if next_idx <= count and acc + tree[next_idx] <= target_px then
			idx = next_idx
			acc += tree[next_idx]
		end
		step = math.floor(step / 2)
	end
	return math.min(idx + 1, count)
end

local function create_virtual_list<T>(config: VirtualListConfig<T>): VirtualList<T>
	if type(config) ~= "table" or type(config.key) ~= "function" then
		owner.raise("invalid_argument", "virtual_list.create requires a config table with a key function")
	end

	local key_fn = config.key
	local estimate_height_fn = config.estimate_height
	local content_rev_fn = config.content_rev
	local row_bytes_fn = config.estimate_row_bytes

	local default_height = config.estimate_height_px or DEFAULT_ESTIMATE_HEIGHT
	if not is_finite_positive(default_height) then
		owner.raise("invalid_argument", "estimate_height_px must be a positive finite number")
	end

	local width_px = config.width_px or 360
	if not is_finite_positive(width_px) then
		owner.raise("invalid_argument", "width_px must be a positive finite number")
	end

	local current_metrics_gen = config.metrics_gen or 1
	local default_prep_ms = config.prep_ms or DEFAULT_PREP_MS
	local default_margin_px = config.margin_px or DEFAULT_MARGIN_PX
	local max_rows = config.max_rows or DEFAULT_MAX_ROWS
	local max_bytes = config.max_bytes or DEFAULT_MAX_BYTES
	local max_cache_entries = config.max_cache_entries or DEFAULT_MAX_CACHE_ENTRIES

	if not is_finite_integer(max_rows) or max_rows < 1 then
		owner.raise("invalid_argument", "max_rows must be a positive integer")
	end
	if not is_finite_positive(max_bytes) then
		owner.raise("invalid_argument", "max_bytes must be a positive finite number")
	end

	-- Data model (1..row_count).
	local row_count = 0
	local row_items: { T } = {}
	local row_keys: { RowKey } = {}
	local row_revs: { number } = {}
	local row_heights: { number } = {}
	local key_to_index: { [RowKey]: number } = {}
	local bit_tree: { number } = {}

	-- Height cache keyed by (key, width_px, content_rev, metrics_gen).
	local height_cache: { [string]: number } = {}
	local cache_count = 0

	-- Viewport, anchor, prefetch window, and focus pinning state.
	local current_viewport_top = 0
	local current_viewport_height = 0
	local current_velocity = 0
	local current_prep_ms = default_prep_ms
	local current_margin_px = default_margin_px
	local overscan_rows: number? = nil
	local scroll_revision = 0
	local revision_get, revision_set = signals.signal(0)
	local last_published_top = 0
	local last_direction = 0
	local prev_vis_start = 0
	local prev_vis_end = 0
	local prev_pref_start = 0
	local prev_pref_end = 0
	local prev_focused_idx: number? = nil
	local window_dirty = true
	local current_window_gen = 0
	local total_cancelled_windows = 0
	local focused_key: RowKey? = nil
	local anchor_key: RowKey? = nil
	local anchor_offset_px = 0

	-- Reusable scratch tables for `reconcile_window` to avoid per-scroll-tick allocations.
	local scratch_selected_set: { [number]: true } = {}
	local scratch_selected_indices: { number } = {}
	local scratch_desired_keys: { [RowKey]: true } = {}
	local scratch_leaving: { MutableCell<T> } = {}

	-- Cell pool and active bindings.
	local next_cell_id = 0
	local free_cells: { MutableCell<T> } = {}
	local active_cells_by_key: { [RowKey]: MutableCell<T> } = {}
	local active_cells_by_id: { [number]: MutableCell<T> } = {}
	local mounted_map: { [RowKey]: CellSlot<T> } = {}

	-- Reactive outputs.
	local mounted_get, mounted_set = signals.signal(table.freeze({}) :: { CellSlot<T> })
	local anchor_get, anchor_set = signals.signal(
		table.freeze({ key = nil :: RowKey?, offset_px = 0 }) :: ListAnchor
	)
	local viewport_top_get, viewport_top_set = signals.signal(0)
	local total_height_get, total_height_set = signals.signal(0)
	local item_count_get, item_count_set = signals.signal(0)
	local window_gen_get, window_gen_set = signals.signal(0)
	local metrics_gen_get, metrics_gen_set = signals.signal(current_metrics_gen)

	local function estimate_for(item: T): number
		if estimate_height_fn then
			local h = estimate_height_fn(item, current_metrics_gen)
			if is_finite_positive(h) then
				return h
			end
		end
		return default_height
	end

	local function bytes_for(item: T): number
		if row_bytes_fn then
			local b = row_bytes_fn(item)
			if is_finite_positive(b) then
				return b
			end
		end
		return DEFAULT_ROW_BYTES
	end

	local function lookup_height(key: RowKey, rev: number, item: T): number
		if cache_count == 0 then
			return estimate_for(item)
		end
		local cached = height_cache[cache_key(key, width_px, rev, current_metrics_gen)]
		if cached ~= nil then
			return cached
		end
		return estimate_for(item)
	end

	local function run_cell_cleanups(cell: MutableCell<T>)
		local list = cell.cleanups
		cell.cleanups = {}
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

	local function release_cell(cell: MutableCell<T>)
		local old_key = cell.key
		if old_key ~= nil and active_cells_by_key[old_key] == cell then
			active_cells_by_key[old_key] = nil
		end
		active_cells_by_id[cell.cell_id] = nil
		cell.key = nil
		cell.item_value = nil
		cell.item_get = nil
		cell.item_set = nil
		cell.local_state = {}
		run_cell_cleanups(cell)
		table.insert(free_cells, cell)
	end

	local function acquire_cell(key: RowKey, item: T): MutableCell<T>
		local existing = active_cells_by_key[key]
		if existing then
			if
				not rawequal(existing.item_value, item)
				and not signals.same_item(existing.item_value, item)
			then
				existing.item_value = item
				if existing.item_set then
					existing.item_set(item)
				end
				-- Data snapshot changed for the same key: advance binding_gen so stale events drop.
				existing.binding_gen += 1
			end
			return existing
		end
		local cell: MutableCell<T>
		if #free_cells > 0 then
			cell = table.remove(free_cells) :: MutableCell<T>
		else
			next_cell_id += 1
			local created: MutableCell<T> = {
				cell_id = next_cell_id,
				binding_gen = 0,
				key = nil,
				item_value = nil,
				item_get = nil,
				item_set = nil,
				local_state = {},
				cleanups = {},
			}
			cell = created
		end
		-- Advance binding_gen and reset item-local state BEFORE exposing the new item.
		cell.binding_gen += 1
		cell.key = key
		cell.item_value = item
		local get_item, set_item = signals.signal(item)
		cell.item_get = get_item
		cell.item_set = set_item
		cell.local_state = {}
		cell.cleanups = {}
		active_cells_by_key[key] = cell
		active_cells_by_id[cell.cell_id] = cell
		return cell
	end

	local function publish_anchor()
		anchor_set(table.freeze({
			key = anchor_key,
			offset_px = anchor_offset_px,
		}))
	end

	local function sync_anchor_from_viewport()
		if row_count == 0 then
			anchor_key = nil
			anchor_offset_px = 0
			publish_anchor()
			return
		end
		local first = bit_lower_bound(bit_tree, row_count, current_viewport_top)
		local top_px = bit_prefix_sum(bit_tree, first - 1)
		anchor_key = row_keys[first]
		anchor_offset_px = math.max(0, current_viewport_top - top_px)
		publish_anchor()
	end

	local function reconcile_window(detect_cancel: boolean, from_native: boolean?)
		local total_h = if row_count > 0 then bit_prefix_sum(bit_tree, row_count) else 0
		total_height_set(total_h)
		-- Only script-initiated movement may reposition native scrolling. A window
		-- returned during a fling must never pull it back to an earlier sample.
		if not from_native and last_published_top ~= current_viewport_top then
			scroll_revision += 1
			revision_set(scroll_revision)
		end
		last_published_top = current_viewport_top
		viewport_top_set(current_viewport_top)

		if row_count == 0 then
			local to_release: { MutableCell<T> } = {}
			for _, cell in active_cells_by_key do
				table.insert(to_release, cell)
			end
			for _, cell in to_release do
				release_cell(cell)
			end
			mounted_map = {}
			local empty_mounted: { CellSlot<T> } = {}
			mounted_set(table.freeze(empty_mounted))
			prev_vis_start = 0
			prev_vis_end = 0
			prev_pref_start = 0
			prev_pref_end = 0
			prev_focused_idx = nil
			window_dirty = false
			return
		end

		local v_top = math.max(0, current_viewport_top)
		local v_bottom = v_top + math.max(0, current_viewport_height)

		local vis_start = bit_lower_bound(bit_tree, row_count, v_top)
		local vis_end = bit_lower_bound(bit_tree, row_count, v_bottom)
		if vis_end > vis_start and bit_prefix_sum(bit_tree, vis_end - 1) >= v_bottom then
			vis_end -= 1
		end
		if current_viewport_height <= 0 then
			vis_end = vis_start
		end

		local dir = if current_velocity > 0 then 1 elseif current_velocity < 0 then -1 else 0
		local reversed = last_direction ~= 0 and dir ~= 0 and dir ~= last_direction
		local jumped = prev_vis_end > 0 and (vis_start > prev_vis_end + 1 or vis_end < prev_vis_start - 1)
		if detect_cancel and (reversed or jumped) then
			total_cancelled_windows += 1
			current_window_gen += 1
			window_gen_set(current_window_gen)
		elseif current_window_gen == 0 then
			current_window_gen = 1
			window_gen_set(1)
		end
		if dir ~= 0 then
			last_direction = dir
		end

		local travel_px = math.abs(current_velocity) * (current_prep_ms / 1000)
		local margin = if overscan_rows ~= nil then 0 else current_margin_px
		local pref_top: number
		local pref_bottom: number
		if dir > 0 then
			pref_top = math.max(0, v_top - margin)
			pref_bottom = v_bottom + travel_px + margin
		elseif dir < 0 then
			pref_top = math.max(0, v_top - travel_px - margin)
			pref_bottom = v_bottom + margin
		else
			pref_top = math.max(0, v_top - margin)
			pref_bottom = v_bottom + margin
		end

		local pref_start = bit_lower_bound(bit_tree, row_count, pref_top)
		local pref_end = bit_lower_bound(bit_tree, row_count, pref_bottom)
		if pref_end > pref_start and bit_prefix_sum(bit_tree, pref_end - 1) >= pref_bottom then
			pref_end -= 1
		end

		if overscan_rows ~= nil then
			pref_start = math.max(1, pref_start - overscan_rows)
			pref_end = math.min(row_count, pref_end + overscan_rows)
		end

		local focused_idx: number? = if focused_key ~= nil then key_to_index[focused_key] else nil

		-- O(1) no-op fast path: when scrolling stays within the exact same prefetch & visible
		-- window with no item/height/focus mutations, skip all table rebuilds and engine ops.
		if
			not window_dirty
			and prev_vis_start == vis_start
			and prev_vis_end == vis_end
			and prev_pref_start == pref_start
			and prev_pref_end == pref_end
			and prev_focused_idx == focused_idx
		then
			return
		end

		prev_vis_start = vis_start
		prev_vis_end = vis_end
		prev_pref_start = pref_start
		prev_pref_end = pref_end
		prev_focused_idx = focused_idx
		window_dirty = false

		-- Select rows in priority order: pinned focused row -> visible -> leading prefetch -> trailing margin.
		table.clear(scratch_selected_set)
		table.clear(scratch_selected_indices)
		local selected_set = scratch_selected_set
		local selected_indices = scratch_selected_indices
		local selected_count = 0
		local used_bytes = 0

		local function try_add(idx: number, force_pin: boolean): boolean
			if selected_set[idx] then
				return true
			end
			if idx < 1 or idx > row_count then
				return false
			end
			local cost = bytes_for(row_items[idx])
			if not force_pin then
				if selected_count >= max_rows then
					return false
				end
				if used_bytes + cost > max_bytes then
					return false
				end
			end
			selected_set[idx] = true
			selected_count += 1
			selected_indices[selected_count] = idx
			used_bytes += cost
			return true
		end

		if focused_idx ~= nil then
			try_add(focused_idx, true)
		end

		for idx = vis_start, vis_end do
			try_add(idx, false)
		end

		if dir >= 0 then
			for idx = vis_end + 1, pref_end do
				if not try_add(idx, false) then
					break
				end
			end
			for idx = vis_start - 1, pref_start, -1 do
				if not try_add(idx, false) then
					break
				end
			end
		else
			for idx = vis_start - 1, pref_start, -1 do
				if not try_add(idx, false) then
					break
				end
			end
			for idx = vis_end + 1, pref_end do
				if not try_add(idx, false) then
					break
				end
			end
		end

		table.sort(selected_indices)

		table.clear(scratch_desired_keys)
		local desired_keys = scratch_desired_keys
		for _, idx in selected_indices do
			desired_keys[row_keys[idx]] = true
		end

		-- Recycle cells leaving the window BEFORE acquiring cells for entering rows.
		table.clear(scratch_leaving)
		local leaving = scratch_leaving
		for key, cell in active_cells_by_key do
			if not desired_keys[key] then
				table.insert(leaving, cell)
			end
		end
		for _, cell in leaving do
			release_cell(cell)
		end

		-- Compute offsets incrementally for contiguous spans, falling back to O(log N) prefix sum on gaps.
		local next_mounted: { CellSlot<T> } = table.create(selected_count) :: any
		local next_map: { [RowKey]: CellSlot<T> } = {}
		local prev_idx = -1
		local running_top = 0
		for at, idx in selected_indices do
			local top_px: number
			if prev_idx >= 1 and idx == prev_idx + 1 then
				top_px = running_top
			else
				top_px = bit_prefix_sum(bit_tree, idx - 1)
			end
			local h = row_heights[idx]
			running_top = top_px + h
			prev_idx = idx

			local key = row_keys[idx]
			local cell = acquire_cell(key, row_items[idx])
			local previous = mounted_map[key]
			local pinned = focused_key ~= nil and key == focused_key
			-- Keep For's live row getter and handlers stable across scroll samples.
			if previous and previous.binding_gen == cell.binding_gen and previous.index == idx
				and previous.top_px == top_px and previous.height_px == h and previous.pinned == pinned then
				next_mounted[at] = previous
				next_map[key] = previous
				continue
			end
			local slot: CellSlot<T> = table.freeze({
				cell_id = cell.cell_id,
				key = key,
				index = idx,
				binding_gen = cell.binding_gen,
				top_px = top_px,
				height_px = h,
				pinned = pinned,
				item = cell.item_get :: () -> T,
				local_state = cell.local_state,
			})
			next_mounted[at] = slot
			next_map[key] = slot
		end

		mounted_map = next_map
		mounted_set(table.freeze(next_mounted))
	end

	local function rebuild_heights_preserving_anchor()
		for idx = 1, row_count do
			row_heights[idx] = lookup_height(row_keys[idx], row_revs[idx] or 0, row_items[idx])
		end
		bit_tree = bit_build(row_heights, row_count)
		if anchor_key ~= nil then
			local idx = key_to_index[anchor_key]
			if idx ~= nil then
				local new_top = bit_prefix_sum(bit_tree, idx - 1)
				current_viewport_top = math.max(0, new_top + anchor_offset_px)
				publish_anchor()
			else
				sync_anchor_from_viewport()
			end
		else
			sync_anchor_from_viewport()
		end
		window_dirty = true
		reconcile_window(false)
	end

	local function set_items(items: { T })
		if type(items) ~= "table" then
			owner.raise("invalid_argument", `virtual_list.set_items expects a list, received {type(items)}`)
		end
		local count = #items
		-- Validate keys atomically BEFORE mutating any state.
		local next_keys = table.create(count) :: { RowKey }
		local next_revs: { number } = if content_rev_fn then table.create(count, 0) else {}
		local next_items = table.create(count) :: { T }
		local next_index: { [RowKey]: number } = {}
		local rev_fn = content_rev_fn
		for idx = 1, count do
			local item = items[idx]
			if item == nil then
				owner.raise("invalid_argument", `virtual_list.set_items item {idx} is missing`)
			end
			local key = key_fn(item)
			if not is_valid_key(key) then
				owner.raise(
					"invalid_argument",
					`virtual_list key for item {idx} must be a string or finite number`
				)
			end
			local existing = next_index[key]
			if existing ~= nil then
				owner.raise(
					"duplicate_key",
					`virtual_list · key · items {existing} and {idx} have the same key`
				)
			end
			next_index[key] = idx
			next_keys[idx] = key
			next_items[idx] = item
			if rev_fn then
				next_revs[idx] = rev_fn(item)
			end
		end

		row_count = count
		row_items = next_items
		row_keys = next_keys
		row_revs = next_revs
		key_to_index = next_index
		row_heights = table.create(count, default_height)
		item_count_set(count)
		rebuild_heights_preserving_anchor()
	end

	local function apply_viewport(update: ViewportUpdate, from_native: boolean)
		if type(update) ~= "table" then
			owner.raise("invalid_argument", "update_viewport expects a table")
		end
		if not is_finite_non_negative(update.viewport_top) then
			owner.raise("invalid_argument", "viewport_top must be a non-negative finite number")
		end
		if not is_finite_non_negative(update.viewport_height) then
			owner.raise("invalid_argument", "viewport_height must be a non-negative finite number")
		end

		local width_changed = false
		if update.width_px ~= nil then
			if not is_finite_positive(update.width_px) then
				owner.raise("invalid_argument", "width_px must be a positive finite number")
			end
			if update.width_px ~= width_px then
				width_px = update.width_px
				width_changed = true
			end
		end

		current_viewport_top = update.viewport_top
		current_viewport_height = update.viewport_height
		current_velocity = update.velocity_px_per_s or 0
		if update.prep_ms ~= nil then
			current_prep_ms = math.max(0, update.prep_ms)
		end
		if update.margin_px ~= nil then
			current_margin_px = math.max(0, update.margin_px)
		end

		if width_changed and row_count > 0 and cache_count > 0 then
			-- A native resize reports an offset in the old width's geometry.
			-- Resolve its anchor before invalidating the measured heights.
			if from_native then
				sync_anchor_from_viewport()
				last_published_top = current_viewport_top
				rebuild_heights_preserving_anchor()
				return
			end
			for idx = 1, row_count do
				row_heights[idx] = lookup_height(row_keys[idx], row_revs[idx] or 0, row_items[idx])
			end
			bit_tree = bit_build(row_heights, row_count)
			window_dirty = true
		end
		sync_anchor_from_viewport()
		reconcile_window(true, from_native)
	end

	local function update_viewport(update: ViewportUpdate)
		apply_viewport(update, false)
	end

	local function set_measured_height(
		key: RowKey,
		height_px: number,
		given_width_px: number?,
		given_content_rev: number?,
		given_metrics_gen: number?
	): boolean
		if not is_valid_key(key) then
			owner.raise("invalid_argument", "set_measured_height expects a valid key")
		end
		if not is_finite_positive(height_px) then
			owner.raise("invalid_argument", "height_px must be a positive finite number")
		end
		local idx = key_to_index[key]
		local w = if given_width_px ~= nil then given_width_px else width_px
		local rev = if given_content_rev ~= nil
			then given_content_rev
			else (if idx ~= nil then row_revs[idx] or 0 else 0)
		local mg = if given_metrics_gen ~= nil then given_metrics_gen else current_metrics_gen

		local ck = cache_key(key, w, rev, mg)
		if height_cache[ck] == nil then
			if cache_count >= max_cache_entries then
				table.clear(height_cache)
				cache_count = 0
			end
			cache_count += 1
		end
		height_cache[ck] = height_px

		if idx == nil or w ~= width_px or rev ~= (row_revs[idx] or 0) or mg ~= current_metrics_gen then
			return false
		end

		local old_h = row_heights[idx]
		if old_h == height_px then
			return true
		end
		local delta = height_px - old_h
		row_heights[idx] = height_px
		bit_add(bit_tree, row_count, idx, delta)

		-- Preserve the first visible anchor when an item above the anchor changes height.
		if anchor_key ~= nil then
			local a_idx = key_to_index[anchor_key]
			if a_idx ~= nil and idx < a_idx then
				current_viewport_top = math.max(0, current_viewport_top + delta)
			end
		end
		window_dirty = true
		reconcile_window(false)
		return true
	end

	local function invalidate_metrics(new_metrics_gen: number, new_estimate_height_px: number?)
		if not is_finite_integer(new_metrics_gen) then
			owner.raise("invalid_argument", "new_metrics_gen must be a finite integer")
		end
		if new_estimate_height_px ~= nil then
			if not is_finite_positive(new_estimate_height_px) then
				owner.raise("invalid_argument", "new_estimate_height_px must be a positive finite number")
			end
			default_height = new_estimate_height_px
		end
		current_metrics_gen = new_metrics_gen
		metrics_gen_set(new_metrics_gen)
		rebuild_heights_preserving_anchor()
	end

	local function set_focused_key(key: RowKey?)
		if key ~= nil and not is_valid_key(key) then
			owner.raise("invalid_argument", "focused_key must be a string, finite number, or nil")
		end
		if focused_key == key then
			return
		end
		focused_key = key
		window_dirty = true
		reconcile_window(false)
	end

	local function mounted_by_key(key: RowKey): CellSlot<T>?
		return mounted_map[key]
	end

	local function row_offset(key: RowKey): number?
		local idx = key_to_index[key]
		if idx == nil then
			return nil
		end
		return bit_prefix_sum(bit_tree, idx - 1)
	end

	local function row_height(key: RowKey): number?
		local idx = key_to_index[key]
		if idx == nil then
			return nil
		end
		return row_heights[idx]
	end

	local function on_cell_cleanup(cell_id: number, fn: () -> ()): boolean
		if type(fn) ~= "function" then
			owner.raise("invalid_argument", "on_cell_cleanup expects a function")
		end
		local cell = active_cells_by_id[cell_id]
		if not cell then
			return false
		end
		table.insert(cell.cleanups, fn)
		return true
	end

	-- List coordinates use the same logical units as styles. Convert physical
	-- samples here once, so row offsets, estimates and corrections share a scale.
	local function render(view: ListView<T>): component.Node
		local horizontal = view.axis == "horizontal"
		local origin = signals.computed(function(): number
			local first = mounted_get()[1]
			return if first then first.top_px else 0
		end)
		return builtins.List({
			style = view.style,
			axis = view.axis,
			overscan = view.overscan,
			content_extent = total_height_get,
			window_offset = origin,
			viewport_top = viewport_top_get,
			scroll_revision = revision_get,
			anchor_key = function(): string
				return tostring(anchor_get().key or "")
			end,
			on_viewport = function(sample)
				if sample.scroll_revision ~= nil and sample.scroll_revision ~= scroll_revision then
					return
				end
				local scale = sample.density or 1
				local cross = sample.cross_px
				overscan_rows = sample.overscan or view.overscan or 4
				apply_viewport({
					viewport_top = math.max(0, sample.top_px / scale),
					viewport_height = sample.height_px / scale,
					velocity_px_per_s = sample.velocity / scale,
					width_px = if cross and cross > 0 then cross / scale else nil,
				}, true)
			end,
			flow.For({
				each = mounted_get,
				key = function(slot: CellSlot<T>): RowKey
					return slot.key
				end,
				render = function(slot: () -> CellSlot<T>): component.Node
					return builtins.View({
						style = function(): builtins.ViewStyle
							local row = slot()
							local offset = row.top_px - origin()
							-- A pinned editor can be far outside the contiguous window.
							if horizontal then
								return { position = "absolute", inset_start = offset, inset_top = 0,
									width = row.height_px, height = "100%" }
							end
							return { position = "absolute", inset_top = offset, inset_start = 0,
								height = row.height_px, width = "100%" }
						end,
						view.render(function(): T
							return slot().item()
						end),
					})
				end,
			}),
		})
	end

	return table.freeze({
		render = render,
		set_items = set_items,
		update_viewport = update_viewport,
		set_measured_height = set_measured_height,
		invalidate_metrics = invalidate_metrics,
		set_focused_key = set_focused_key,
		mounted = mounted_get,
		mounted_by_key = mounted_by_key,
		anchor = anchor_get,
		viewport_top = viewport_top_get,
		total_height = total_height_get,
		item_count = item_count_get,
		window_gen = window_gen_get,
		cancelled_windows = function(): number
			return total_cancelled_windows
		end,
		metrics_gen = metrics_gen_get,
		row_offset = row_offset,
		row_height = row_height,
		on_cell_cleanup = on_cell_cleanup,
	})
end

local virtual_list = table.freeze({
	create = create_virtual_list,
})

return table.freeze({
	utf16 = utf16,
	virtual_list = virtual_list,
})
