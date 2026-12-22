--!strict
-- The public module. Screens write `local ui = require("@perigee/std")`.

local builtins = require("@perigee/builtins")
local component = require("@perigee/component")
local environment = require("@perigee/env")
local flow = require("@perigee/flow")
local host = require("@perigee/ui")
local owner = require("@perigee/owner")
local signals = require("@perigee/signals")
local theme = require("@perigee/theme")

export type Node = component.Node
export type Value<T> = component.Value<T>
export type Color = component.Color
export type Space = component.Space
export type Pair = component.Pair
export type Span = component.Span
export type Insets = environment.Insets
export type ColorScheme = environment.ColorScheme
export type AppVersion = environment.AppVersion
export type AppState = environment.AppState
export type Platform = environment.Platform
export type PlatformChoices<T> = environment.PlatformChoices<T>
export type PlatformInfo = environment.PlatformInfo

export type A11y = builtins.A11y
export type ViewStyle = builtins.ViewStyle
export type ViewProps = builtins.ViewProps
export type TextStyle = builtins.TextStyle
export type TextProps = builtins.TextProps
export type AppBarStyle = builtins.AppBarStyle
export type AppBarProps = builtins.AppBarProps
export type ButtonStyle = builtins.ButtonStyle
export type ButtonProps = builtins.ButtonProps
export type ButtonGroupStyle = builtins.ButtonGroupStyle
export type ButtonGroupProps = builtins.ButtonGroupProps
export type CheckboxStyle = builtins.CheckboxStyle
export type CheckboxProps = builtins.CheckboxProps
export type ChipStyle = builtins.ChipStyle
export type ChipProps = builtins.ChipProps
export type DialogStyle = builtins.DialogStyle
export type DialogProps = builtins.DialogProps
export type FabStyle = builtins.FabStyle
export type FabProps = builtins.FabProps
export type FabMenuStyle = builtins.FabMenuStyle
export type FabMenuProps = builtins.FabMenuProps
export type FloatingToolbarStyle = builtins.FloatingToolbarStyle
export type FloatingToolbarProps = builtins.FloatingToolbarProps
export type IconStyle = builtins.IconStyle
export type IconProps = builtins.IconProps
export type IconButtonStyle = builtins.IconButtonStyle
export type IconButtonProps = builtins.IconButtonProps
export type ImageStyle = builtins.ImageStyle
export type ImageProps = builtins.ImageProps
export type ListStyle = builtins.ListStyle
export type LoadingIndicatorStyle = builtins.LoadingIndicatorStyle
export type LoadingIndicatorProps = builtins.LoadingIndicatorProps
export type MenuStyle = builtins.MenuStyle
export type MenuProps = builtins.MenuProps
export type NavRailStyle = builtins.NavRailStyle
export type NavRailProps = builtins.NavRailProps
export type PagerStyle = builtins.PagerStyle
export type PagerProps = builtins.PagerProps
export type PickerStyle = builtins.PickerStyle
export type PickerProps = builtins.PickerProps
export type ProgressStyle = builtins.ProgressStyle
export type ProgressProps = builtins.ProgressProps
export type RadioStyle = builtins.RadioStyle
export type RadioProps = builtins.RadioProps
export type ScreenStyle = builtins.ScreenStyle
export type ScreenProps = builtins.ScreenProps
export type SearchBarStyle = builtins.SearchBarStyle
export type SearchBarProps = builtins.SearchBarProps
export type SegmentedStyle = builtins.SegmentedStyle
export type SegmentedProps = builtins.SegmentedProps
export type SheetStyle = builtins.SheetStyle
export type SheetProps = builtins.SheetProps
export type SliderStyle = builtins.SliderStyle
export type SliderProps = builtins.SliderProps
export type SnackbarStyle = builtins.SnackbarStyle
export type SnackbarProps = builtins.SnackbarProps
export type SplitButtonStyle = builtins.SplitButtonStyle
export type SplitButtonProps = builtins.SplitButtonProps
export type StackStyle = builtins.StackStyle
export type StackTransition = "slide" | "slide_fade" | "none"
export type StackMotionSpec = "none" | MotionToken | Spring
export type StackProps = {
	read active_id: Value<string?>?,
	read can_dismiss: Value<boolean?>?,
	read pending_token: Value<number?>?,
	read transition: Value<StackTransition?>?,
	read push_spec: Value<StackMotionSpec?>?,
	read pop_spec: Value<StackMotionSpec?>?,
	read on_back_blocked: (() -> ())?,
	read on_transition: (({ read token: number, read phase: "begin" | "commit" | "cancel" }) -> ())?,
	read style: Value<StackStyle>?,
	read a11y: Value<A11y>?,
	read [number]: Node,
}
export type SwitchStyle = builtins.SwitchStyle
export type SwitchProps = builtins.SwitchProps
export type TabsStyle = builtins.TabsStyle
export type TabsProps = builtins.TabsProps
export type TextInputStyle = builtins.TextInputStyle
export type TextInputProps = builtins.TextInputProps
export type ScrollStyle = builtins.ScrollStyle

-- What went wrong, without private details in release builds. `message` is populated in debug builds.
export type Fault = { read code: string, read phase: string, read incident: string, read message: string? }

export type Pending<T> = {
	read kind: "pending",
	read cancel: () -> (),
	read _value: (() -> T)?,
}

export type CanvasStyle = builtins.CanvasStyle
export type CanvasProps = builtins.CanvasProps
export type OverlayStyle = builtins.OverlayStyle
export type OverlayProps = builtins.OverlayProps
export type PressableStateStyle = {
	read scale: number?,
	read radius: number?,
	read opacity: number?,
}
export type PressableStates = {
	read pressed: PressableStateStyle?,
}
export type PressableProps = builtins.ViewProps & {
	read states: PressableStates?,
}
export type TaskHandle = {
	read cancel: () -> (),
	read done: () -> boolean,
}
export type ScopeHandle = {
	read kind: "scope",
}
export type SpawnOptions = {
	read scope: ("current" | "root" | ScopeHandle)?,
}

export type StateStream<T> = {
	read value: () -> T?,
	read version: () -> number?,
	read error: () -> Fault?,
	read closed: () -> boolean,
	read close: () -> (),
}

export type OrderedOptions = {
	read on_error: ((Fault) -> ())?,
	read on_close: ((Fault?) -> ())?,
	read timeout_ms: number?,
}

export type OrderedStream = {
	read closed: () -> boolean,
	read close: () -> (),
}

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
	read style: Value<ListStyle>?,
	read axis: ("vertical" | "horizontal")?,
	read overscan: number?,
	read render: (item: () -> T) -> Node,
}

export type VirtualList<T> = {
	read render: (view: ListView<T>) -> Node,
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

export type Overrides = {
	read surface: Pair?,
	read accent: Pair?,
	read critical: Pair?,
	read secondary: Pair?,
	read tertiary: Pair?,
	read surface_lowest: Pair?,
	read surface_low: Pair?,
	read surface_container: Pair?,
	read surface_high: Pair?,
	read surface_highest: Pair?,
	read outline: Pair?,
	read accent_container: Pair?,
	read secondary_container: Pair?,
	read tertiary_container: Pair?,
	read surface_variant: Pair?,
	read outline_variant: Pair?,
}

export type IconSpec = string | {
	read d: string,
	read filled: string?,
	read fill_only: boolean?,
}

export type PdfProps = builtins.PdfProps

export type WebCookie = {
	read name: string,
	read value: string,
	read domain: string?,
	read path: string?,
	read secure: boolean?,
	read http_only: boolean?,
}

export type WebScript = {
	read source: string,
	read at: ("start" | "end")?,
}

-- Android keeps static files under `prefix` on disk and fetches them without cookies.
export type WebAssetCacheRule = {
	read prefix: string,
	-- How long a kept file is served before asking the server again. 60000 unless set.
	read recheck_ms: number?,
	-- Ask about an old `.js` file before serving it, not after.
	read check_scripts_first: boolean?,
}

export type WebController = {
	read back: () -> (),
	read forward: () -> (),
	read reload: () -> (),
	read stop: () -> (),
	read load: (url: string) -> (),
	read eval: (source: string) -> Pending<string>,
	read command: () -> string,
	read command_seq: () -> number,
}

export type ScrollTarget = {
	read x: number?,
	read y: number?,
	read index: number?,
	read animated: boolean?,
}

export type Scroller = {
	read to: (target: ScrollTarget) -> (),
	read to_top: (animated: boolean?) -> (),
	read scroll_command: () -> string,
	read scroll_seq: () -> number,
}

export type ScrollProps = {
	read axis: Value<("vertical" | "horizontal")?>?,
	read refreshing: Value<boolean?>?,
	read content_inset: Value<("none" | "safe_area")?>?,
	read sticky_indices: Value<string?>?,
	read controller: Scroller?,
	read on_refresh: (() -> ())?,
	read on_scroll: (({
		read x: number,
		read y: number,
		read dx: number,
		read dy: number,
		read viewport_height: number?,
		read content_height: number?,
	}) -> ())?,
	read style: Value<builtins.ScrollStyle>?,
	read a11y: A11y?,
	read [number]: Node,
}

export type FoldingHeaderProps = {
	-- Folds away while the content is dragged up.
	read header: Node,
	-- What scrolls: a `Scroll`, a `List`, or a `Pager` of them.
	read body: Node,
	read returns: Value<("always" | "top")?>?,
	read snap: Value<boolean?>?,
	read style: Value<ViewStyle>?,
	read a11y: A11y?,
}

export type ListProps = {
	read estimated_row_height: Value<number?>?,
	read anchor_key: Value<string?>?,
	read overscan: Value<number?>?,
	read axis: Value<("vertical" | "horizontal")?>?,
	read content_extent: Value<number?>?,
	read window_offset: Value<number?>?,
	read viewport_top: Value<number?>?,
	read scroll_revision: Value<number?>?,
	read refreshing: Value<boolean?>?,
	read sticky_indices: Value<string?>?,
	read controller: Scroller?,
	read on_viewport: (({
		read top_px: number,
		read height_px: number,
		read velocity: number,
		read density: number?,
		read overscan: number?,
		read scroll_revision: number?,
		read cross_px: number?,
	}) -> ())?,
	read on_refresh: (() -> ())?,
	read on_scroll: (({
		read offset: number,
		read viewport_height: number,
		read content_height: number,
	}) -> ())?,
	read style: Value<builtins.ListStyle>?,
	read a11y: A11y?,
	read [number]: Node,
}

export type WebProps = {
	read style: builtins.WebStyle?,
	read a11y: A11y?,
	read url: Value<string>?,
	read cookies: Value<string | { WebCookie }>?,
	read user_agent: Value<string>?,
	read desktop_mode: Value<boolean>?,
	read command: Value<string>?,
	read command_seq: Value<number>?,
	read javascript_enabled: Value<boolean>?,
	read scripts: Value<string | { WebScript }>?,
	read script_origins: Value<string | { string }>?,
	read refreshing: Value<boolean>?,
	read pull_refresh_enabled: Value<boolean>?,
	read asset_cache: Value<string | { WebAssetCacheRule }>?,
	read load_timeout_ms: Value<number?>?,
	read controller: WebController?,
	read on_navigate: (({
		read url: string,
		read title: string,
		read loading: boolean,
		read can_go_back: boolean,
		read can_go_forward: boolean,
	}) -> ())?,
	read on_download: (({
		read url: string,
		read mime: string,
		read filename: string,
	}) -> ())?,
	read on_error: (({
		read url: string,
		read message: string,
		read status: number?,
		read kind: ("http" | "network" | "timeout" | "process_lost")?,
	}) -> ())?,
	read on_message: (({
		read name: string,
		read body: string,
	}) -> ())?,
	read on_progress: (({
		read progress: number,
	}) -> ())?,
	read on_refresh: (() -> ())?,
}

-- A spring for one motion token. A missing half keeps the outer theme's.
export type Spring = { read damping: number?, read stiffness: number? }
export type MotionScheme = {
	read fast_spatial: Spring?,
	read default_spatial: Spring?,
	read slow_spatial: Spring?,
	read fast_effects: Spring?,
	read default_effects: Spring?,
	read slow_effects: Spring?,
}
export type MotionToken =
	"fast_spatial"
	| "default_spatial"
	| "slow_spatial"
	| "fast_effects"
	| "default_effects"
	| "slow_effects"
export type Presence = "none" | "fade" | "scale" | "slide_y" | "expand"

export type ThemeProps = {
	read override: Value<Overrides>?,
	-- Springs that replace the platform's for everything in the theme.
	read motion: Value<MotionScheme>?,
	read display_scale: Value<number>?,
	read render: () -> Node,
}
export type ShowProps = {
	read when: () -> boolean,
	read render: () -> Node,
	-- How the branch arrives and leaves after the first build.
	read enter: Presence?,
	read exit: Presence?,
	read spec: MotionToken?,
}
export type ForProps<T> = {
	read each: () -> { T },
	read key: (T) -> string | number,
	read render: (item: () -> T) -> Node,
	-- How rows arrive and leave after the first build.
	read enter: Presence?,
	read exit: Presence?,
	read spec: MotionToken?,
}
export type CatchProps = {
	read render: () -> Node,
	read fallback: (fault: Fault, reset: () -> ()) -> Node,
}

-- What a pack's entry module returns. `input` reads what the host shows on the screen.
export type Screen<T> = (input: () -> T) -> Node

-- Lazy loaders for heavier optional subsystems so simple screens never load them.
local inspect_mod: typeof(require("@perigee/inspect"))? = nil
local list_mod: typeof(require("@perigee/list"))? = nil
local nav_mod: typeof(require("@perigee/nav"))? = nil
local streams_mod: typeof(require("@perigee/streams"))? = nil
local tasks_mod: typeof(require("@perigee/tasks"))? = nil

local function load_inspect(): typeof(require("@perigee/inspect"))
	if not inspect_mod then
		inspect_mod = require("@perigee/inspect")
	end
	return inspect_mod :: any
end

local function load_list(): typeof(require("@perigee/list"))
	if not list_mod then
		list_mod = require("@perigee/list")
	end
	return list_mod :: any
end

local function load_nav(): typeof(require("@perigee/nav"))
	if not nav_mod then
		nav_mod = require("@perigee/nav")
	end
	return nav_mod :: any
end

local function load_streams(): typeof(require("@perigee/streams"))
	if not streams_mod then
		streams_mod = require("@perigee/streams")
	end
	return streams_mod :: any
end

local function load_tasks(): typeof(require("@perigee/tasks"))
	if not tasks_mod then
		tasks_mod = require("@perigee/tasks")
	end
	return tasks_mod :: any
end

local function has_module(name: string): boolean
	return load_tasks().has_module(name)
end

local function has_grant(grant: string): boolean
	return load_tasks().has_grant(grant)
end

local function has_component(name: string): boolean
	return load_tasks().has_component(name)
end

local function call_sync(module: string, op: number, args: any, timeout_ms: number?): any
	return load_tasks().call_sync(module, op, args, timeout_ms)
end

local function call_async(module: string, op: number, args: any, timeout_ms: number?): Pending<any>
	return load_tasks().call_async(module, op, args, timeout_ms)
end

local function spawn(fn: () -> (), options: SpawnOptions?): TaskHandle
	return load_tasks().spawn(fn, options)
end

local function spawn_in(scope: ScopeHandle, fn: () -> ()): TaskHandle
	return load_tasks().spawn_in(scope, fn)
end

local function current_scope(): ScopeHandle
	return load_tasks().current_scope()
end

local function await<T>(handle: Pending<T>): T
	return load_tasks().await(handle)
end

-- The `call` of the native log lines that this work caused. See `@perigee/logs`.
local function call_id(handle: Pending<any>): number?
	return load_tasks().call_id(handle)
end

-- Measures `fn` under a name for `@perigee/insights` and other observers, and returns its result.
-- The name must come from the code, never from data. In a task `fn` may wait.
local function span<T>(name: string, fn: () -> T): T
	if type(name) ~= "string" or #name > 64 or not string.find(name, "^[%w_%-%./]+$") then
		owner.raise(
			"invalid_argument",
			"span expects a name of up to 64 letters, digits and the characters _ - . /"
		)
	end
	if type(fn) ~= "function" then
		owner.raise("invalid_argument", `span expects a function, received {type(fn)}`)
	end
	if not owner.now.measured then
		return fn()
	end
	return load_tasks().span(name, fn)
end

local function sleep(ms: number): Pending<number>
	return load_tasks().sleep(ms)
end

local function clock(interval_ms: number?): () -> number
	return load_tasks().clock(interval_ms)
end

local function subscribe_state(
	module: string,
	op: number,
	args: any,
	timeout_ms: number?
): StateStream<any>
	return load_streams().subscribe_state(module, op, args, timeout_ms)
end

local function subscribe_ordered<T>(
	module: string,
	op: number,
	args: any,
	on_item: (T) -> (),
	options: OrderedOptions?
): OrderedStream
	return load_streams().subscribe_ordered(module, op, args, on_item, options)
end

local nav = table.freeze({
	SNAPSHOT_VERSION = 1,
	DEFAULT_MAX_MOUNTED = 5,
	DEFAULT_MAX_DEEP_LINKS = 32,
	create_stack = function(config: StackConfig): Stack
		return load_nav().create_stack(config)
	end,
	create_tabs = function(config: TabsConfig): Tabs
		return load_nav().create_tabs(config)
	end,
	create_sheet = function(config: SheetConfig?): Sheet
		return load_nav().create_sheet(config)
	end,
})

local utf16 = table.freeze({
	len = function(s: string): number
		return load_list().utf16.len(s)
	end,
	to_byte = function(s: string, utf16_offset: number, mode: BoundaryMode?): number
		return load_list().utf16.to_byte(s, utf16_offset, mode)
	end,
	from_byte = function(s: string, byte_offset: number): number
		return load_list().utf16.from_byte(s, byte_offset)
	end,
	editor_state = function(
		text: string,
		seq: number?,
		composing: boolean?,
		editor_id: (string | number)?
	): EditorState
		return load_list().utf16.editor_state(text, seq, composing, editor_id)
	end,
	begin_composition = function(state: EditorState): EditorState
		return load_list().utf16.begin_composition(state)
	end,
	apply_native_edit = function(
		state: EditorState,
		next_text: string,
		next_seq: number,
		composing: boolean?
	): EditorState
		return load_list().utf16.apply_native_edit(state, next_text, next_seq, composing)
	end,
	commit_composition = function(
		state: EditorState,
		committed_text: string,
		next_seq: number
	): EditOutcome
		return load_list().utf16.commit_composition(state, committed_text, next_seq)
	end,
	apply_edit = function(
		current: string | EditorState,
		seq: number,
		base_seq: number,
		replacement: string,
		start_utf16: number,
		end_utf16: number,
		composing: boolean?
	): EditOutcome
		return load_list().utf16.apply_edit(
			current,
			seq,
			base_seq,
			replacement,
			start_utf16,
			end_utf16,
			composing
		)
	end,
})

local virtual_list = table.freeze({
	create = function<T>(config: VirtualListConfig<T>): VirtualList<T>
		return load_list().virtual_list.create(config)
	end,
})

local function debug_inspect(): DebugSnapshot?
	if not host.debug then
		return nil
	end
	return load_inspect().snapshot()
end

local function pair(role: string): Pair
	local fill: Color = { kind = "color", role = role, part = "fill" }
	local ink: Color = { kind = "color", role = role, part = "ink" }
	return table.freeze({ fill = table.freeze(fill), ink = table.freeze(ink) })
end

local function space(id: string): Space
	local found: Space = { kind = "space", id = id }
	return table.freeze(found)
end

local custom_icons: { [string]: string } = {}

local function normalize_icon_name(raw: string): string
	local trimmed = string.match(raw, "^%s*(.-)%s*$") or ""
	local normalized = string.gsub(string.lower(trimmed), "_", "-")
	return normalized
end

local function encode_icon_spec(spec: IconSpec): string?
	if type(spec) == "string" then
		return if spec ~= "" then spec else nil
	elseif type(spec) == "table" then
		local outline = spec.d
		if type(outline) ~= "string" or outline == "" then
			return nil
		end
		local filled = spec.filled
		if type(filled) == "string" and filled ~= "" then
			if spec.fill_only == true then
				return outline .. "::fill::" .. filled
			end
			return outline .. "::" .. filled
		end
		return outline
	end
	return nil
end

local function register_icons(icons: { [string]: IconSpec }): ()
	for name, spec in icons do
		if type(name) == "string" then
			local key = normalize_icon_name(name)
			local encoded = encode_icon_spec(spec)
			if key ~= "" and encoded ~= nil then
				custom_icons[key] = encoded
			end
		end
	end
end

local function resolve_icon_paths(icons_spec: string): string?
	if icons_spec == "" or next(custom_icons) == nil then
		return nil
	end
	local delim = if string.find(icons_spec, "|", 1, true) ~= nil then "|" else ","
	local parts: { string } = {}
	local any_found = false
	local start = 1
	local len = #icons_spec
	while true do
		local found = string.find(icons_spec, delim, start, true)
		local seg = if found ~= nil
			then string.sub(icons_spec, start, found - 1)
			else string.sub(icons_spec, start, len)
		local path = custom_icons[normalize_icon_name(seg)]
		if path ~= nil then
			any_found = true
			table.insert(parts, path)
		else
			table.insert(parts, "")
		end
		if found == nil then
			break
		end
		start = found + 1
	end
	if not any_found then
		return nil
	end
	return table.concat(parts, "|")
end

local function Icon(props: builtins.IconProps): Node
	if next(custom_icons) == nil or props.path ~= nil then
		return builtins.Icon(props)
	end
	local name = props.name
	if type(name) == "string" then
		local found = custom_icons[normalize_icon_name(name)]
		if found == nil then
			return builtins.Icon(props)
		end
		local copy: any = table.clone(props :: any)
		copy.path = found
		return builtins.Icon(copy)
	elseif type(name) == "function" then
		local name_fn = name :: () -> string
		local copy: any = table.clone(props :: any)
		copy.path = function(): string
			return custom_icons[normalize_icon_name(name_fn())] or ""
		end
		return builtins.Icon(copy)
	end
	return builtins.Icon(props)
end

local function with_icon_paths(props: any): any
	if next(custom_icons) == nil or props == nil or props.icon_paths ~= nil or props.icons == nil then
		return props
	end
	local icons_prop = props.icons
	if type(icons_prop) == "string" then
		local resolved = resolve_icon_paths(icons_prop)
		if resolved == nil then
			return props
		end
		local copy = table.clone(props)
		copy.icon_paths = resolved
		return copy
	elseif type(icons_prop) == "function" then
		local icons_fn = icons_prop :: () -> string
		local copy = table.clone(props)
		copy.icon_paths = function(): string
			return resolve_icon_paths(icons_fn()) or ""
		end
		return copy
	end
	return props
end

local function Tabs(props: builtins.TabsProps?): Node
	return builtins.Tabs(with_icon_paths(props))
end

local function Segmented(props: builtins.SegmentedProps): Node
	return builtins.Segmented(with_icon_paths(props))
end

local function serialize_web_cookies(raw: any): string
	if type(raw) == "string" then
		return raw
	end
	if type(raw) ~= "table" then
		return ""
	end
	local lines: { string } = {}
	for _, cookie in raw do
		if type(cookie) == "table" and type(cookie.name) == "string" and cookie.name ~= "" then
			local parts: { string } = { `{cookie.name}={tostring(cookie.value or "")}` }
			if type(cookie.domain) == "string" and cookie.domain ~= "" then
				table.insert(parts, `Domain={cookie.domain}`)
			end
			if type(cookie.path) == "string" and cookie.path ~= "" then
				table.insert(parts, `Path={cookie.path}`)
			end
			if cookie.secure == true then
				table.insert(parts, "Secure")
			end
			if cookie.http_only == true then
				table.insert(parts, "HttpOnly")
			end
			table.insert(lines, table.concat(parts, "; "))
		end
	end
	return table.concat(lines, "\n")
end

export type SwapProps<T> = {
	read key: () -> T,
	read render: (T) -> Node,
	-- "fade" unless set.
	read transition: ("none" | "fade" | "slide_x" | "slide_y" | "scale")?,
	-- Which way a slide goes. Number keys find it by themselves.
	read direction: Value<"forward" | "backward">?,
	read spec: MotionToken?,
	read style: Value<builtins.ViewStyle>?,
}

local function Swap<T>(props: SwapProps<T>): Node
	local copy: any = if type(props) == "table" then table.clone(props :: any) else props
	local style = nil
	if type(copy) == "table" then
		style = copy.style
		copy.style = nil
	end
	return builtins.View({ style = style, flow.Swap(copy) })
end

local function json_quote(raw: string): string
	local out = string.gsub(raw, '[\\"%c]', function(ch: string): string
		if ch == "\\" then
			return "\\\\"
		elseif ch == '"' then
			return '\\"'
		elseif ch == "\n" then
			return "\\n"
		elseif ch == "\r" then
			return "\\r"
		elseif ch == "\t" then
			return "\\t"
		elseif ch == "\b" then
			return "\\b"
		elseif ch == "\f" then
			return "\\f"
		else
			return string.format("\\u%04x", string.byte(ch))
		end
	end)
	return `"{out}"`
end

local function validate_web_origin(raw: string): string
	local trimmed = string.match(raw, "^%s*(.-)%s*$") or ""
	if trimmed == "" then
		owner.raise("invalid_argument", "Web · script_origins entry must not be empty")
	end
	if string.find(trimmed, "*", 1, true) ~= nil then
		owner.raise("invalid_argument", "Web · script_origins does not allow wildcards")
	end
	local scheme, rest = string.match(trimmed, "^([Hh][Tt][Tt][Pp][Ss]?)://(.+)$")
	if not scheme or not rest then
		owner.raise("invalid_argument", "Web · script_origins must use exact http:// or https:// origins")
		return ""
	end
	if string.find(rest, "[/?#@%s]") ~= nil then
		owner.raise("invalid_argument", "Web · script_origins must contain only scheme://host[:port]")
		return ""
	end
	local host, port_str = string.match(rest, "^(%[[^%]]+%]):?(%d*)$")
	if not host then
		host, port_str = string.match(rest, "^([^:]+):?(%d*)$")
	end
	if not host or host == "" then
		owner.raise("invalid_argument", "Web · script_origins entry is missing a host")
		return ""
	end
	local lower_scheme = string.lower(scheme)
	local lower_host = string.lower(host)
	if port_str and port_str ~= "" then
		local port = tonumber(port_str)
		if not port or port < 1 or port > 65535 then
			owner.raise("invalid_argument", "Web · script_origins entry has an invalid port")
			return ""
		end
		if (lower_scheme == "http" and port == 80) or (lower_scheme == "https" and port == 443) then
			return `{lower_scheme}://{lower_host}`
		end
		return `{lower_scheme}://{lower_host}:{port}`
	end
	return `{lower_scheme}://{lower_host}`
end

local function serialize_web_script_origins(raw: any): string
	if raw == nil then
		return ""
	end
	local origins: { string } = {}
	if type(raw) == "string" then
		local trimmed = string.match(raw, "^%s*(.-)%s*$") or ""
		if trimmed == "" then
			return ""
		end
		for line in string.gmatch(trimmed, "[^\r\n]+") do
			local cleaned = string.match(line, "^%s*(.-)%s*$") or ""
			if cleaned ~= "" then
				table.insert(origins, validate_web_origin(cleaned))
			end
		end
	elseif type(raw) == "table" then
		for _, entry in raw do
			if type(entry) ~= "string" then
				owner.raise("invalid_argument", "Web · script_origins entries must be strings")
			end
			table.insert(origins, validate_web_origin(entry))
		end
	else
		owner.raise("invalid_argument", "Web · script_origins must be a list of origin strings or a string")
	end
	return table.concat(origins, "\n")
end

local function serialize_web_scripts(raw: any): string
	if raw == nil then
		return ""
	end
	if type(raw) == "string" then
		return raw
	end
	if type(raw) ~= "table" then
		owner.raise("invalid_argument", "Web · scripts must be a list of { source, at? } or a JSON string")
	end
	local items: { string } = {}
	for _, entry in raw do
		if type(entry) ~= "table" or type(entry.source) ~= "string" or entry.source == "" then
			owner.raise("invalid_argument", "Web · scripts entries require a non-empty source string")
		end
		local at = if entry.at == nil then "end" else entry.at
		if at ~= "start" and at ~= "end" then
			owner.raise("invalid_argument", "Web · scripts entry.at must be 'start' or 'end'")
		end
		table.insert(items, `\{"source":{json_quote(entry.source)},"at":{json_quote(at)}\}`)
	end
	if #items == 0 then
		return ""
	end
	return `[{table.concat(items, ",")}]`
end

local function serialize_web_asset_cache(raw: any): string
	if raw == nil then
		return ""
	end
	if type(raw) == "string" then
		return raw
	end
	if type(raw) ~= "table" then
		owner.raise("invalid_argument", "Web · asset_cache must be a list of { prefix, recheck_ms?, check_scripts_first? } or a JSON string")
	end
	local items: { string } = {}
	for _, entry in raw do
		if type(entry) ~= "table" or type(entry.prefix) ~= "string" or string.sub(entry.prefix, 1, 1) ~= "/" then
			owner.raise("invalid_argument", "Web · asset_cache entries require a prefix that starts with '/'")
		end
		local recheck_ms = if entry.recheck_ms == nil then 60000 else entry.recheck_ms
		if type(recheck_ms) ~= "number" or not (recheck_ms >= 0 and recheck_ms < math.huge) then
			owner.raise("invalid_argument", "Web · asset_cache entry.recheck_ms must be a finite number of at least 0")
		end
		local scripts_first = if entry.check_scripts_first == nil then false else entry.check_scripts_first
		if type(scripts_first) ~= "boolean" then
			owner.raise("invalid_argument", "Web · asset_cache entry.check_scripts_first must be a boolean")
		end
		table.insert(
			items,
			`\{"prefix":{json_quote(entry.prefix)},"recheck_ms":{recheck_ms},"check_scripts_first":{scripts_first}\}`
		)
	end
	if #items == 0 then
		return ""
	end
	return `[{table.concat(items, ",")}]`
end

type WebEvalEntry = {
	id: number,
	source: string,
	settle: (boolean, any) -> (),
}

type WebControllerInternal = {
	eval_source: () -> string,
	eval_id: () -> number,
	on_eval_result: (e: { read id: number, read ok: boolean, read result: string }) -> (),
	on_unmount: () -> (),
}

local web_controller_internals: { [any]: WebControllerInternal } = setmetatable({}, { __mode = "k" }) :: any

local function create_web_controller(): WebController
	local command, set_command = signals.signal("")
	local seq, set_seq = signals.signal(0)
	local eval_source, set_eval_source = signals.signal("")
	local eval_id, set_eval_id = signals.signal(0)
	local next_eval_id = 0
	local active_eval: WebEvalEntry? = nil
	local queue: { WebEvalEntry } = {}
	local pending_by_id: { [number]: WebEvalEntry } = {}

	local function pump_eval()
		if active_eval ~= nil then
			return
		end
		while #queue > 0 do
			local head = table.remove(queue, 1) :: WebEvalEntry
			if pending_by_id[head.id] == head then
				active_eval = head
				signals.batch(function()
					set_eval_source(head.source)
					set_eval_id(head.id)
				end)
				return
			end
		end
	end

	local function send(cmd: string): ()
		signals.batch(function()
			set_command(cmd)
			set_seq(signals.untrack(seq) + 1)
		end)
	end

	local ctrl: WebController = table.freeze({
		back = function()
			send("back")
		end,
		forward = function()
			send("forward")
		end,
		reload = function()
			send("reload")
		end,
		stop = function()
			send("stop")
		end,
		load = function(url: string)
			send(`load:{url}`)
		end,
		eval = function(source: string): Pending<string>
			if not has_grant("web.script") then
				owner.raise("denied", "Web · eval requires the web.script grant")
			end
			if type(source) ~= "string" or source == "" then
				owner.raise("invalid_argument", "Web · eval requires a non-empty JavaScript source string")
			end
			next_eval_id += 1
			local id = next_eval_id
			local pending, settle = load_tasks().deferred(function()
				pending_by_id[id] = nil
				if active_eval and active_eval.id == id then
					active_eval = nil
					pump_eval()
				end
			end)
			local entry: WebEvalEntry = {
				id = id,
				source = source,
				settle = settle,
			}
			pending_by_id[id] = entry
			table.insert(queue, entry)
			pump_eval()
			return pending :: any
		end,
		command = command,
		command_seq = seq,
	})

	web_controller_internals[ctrl] = {
		eval_source = eval_source,
		eval_id = eval_id,
		on_eval_result = function(e)
			local entry = pending_by_id[e.id]
			pending_by_id[e.id] = nil
			if active_eval and active_eval.id == e.id then
				active_eval = nil
			end
			if entry then
				if e.ok then
					entry.settle(true, e.result)
				else
					local code = "script"
					if string.sub(e.result, 1, 7) == "denied:" then
						code = "denied"
					elseif string.sub(e.result, 1, 6) == "limit:" then
						code = "limit"
					end
					entry.settle(false, { code = code, message = e.result })
				end
			end
			pump_eval()
		end,
		on_unmount = function()
			local all = pending_by_id
			pending_by_id = {}
			active_eval = nil
			queue = {}
			for _, entry in all do
				entry.settle(false, { code = "cancelled", message = "Web view unmounted" })
			end
		end,
	}

	return ctrl
end

local function create_scroller(): Scroller
	local scroll_command, set_scroll_command = signals.signal("")
	local scroll_seq, set_scroll_seq = signals.signal(0)
	local function send(cmd: string): ()
		signals.batch(function()
			set_scroll_command(cmd)
			set_scroll_seq(signals.untrack(scroll_seq) + 1)
		end)
	end
	return table.freeze({
		to = function(target: ScrollTarget)
			local anim = if target.animated == false then "0" else "1"
			if target.index ~= nil then
				send(`index:{math.floor(target.index)}:{anim}`)
			elseif target.y ~= nil then
				send(`y:{target.y}:{anim}`)
			elseif target.x ~= nil then
				send(`x:{target.x}:{anim}`)
			else
				send(`y:0:{anim}`)
			end
		end,
		to_top = function(animated: boolean?)
			local anim = if animated == false then "0" else "1"
			send(`y:0:{anim}`)
		end,
		scroll_command = scroll_command,
		scroll_seq = scroll_seq,
	})
end

local function with_scroller(props: any): any
	if props == nil then
		return nil
	end
	assert(props.scroll_command == nil and props.scroll_seq == nil, "Use a scroller as controller")
	if props.controller == nil then
		return props
	end
	local copy: any = table.clone(props)
	local ctrl = copy.controller :: Scroller
	copy.controller = nil
	copy.scroll_command = ctrl.scroll_command
	copy.scroll_seq = ctrl.scroll_seq
	return copy
end

local function Scroll(props: ScrollProps?): Node
	return builtins.Scroll(with_scroller(props))
end

local function List(props: ListProps?): Node
	return builtins.List(with_scroller(props))
end

-- The content is as high as the whole component, so folding the header never resizes it.
local function FoldingHeader(props: FoldingHeaderProps): Node
	local given: any = props
	local copy: any = table.clone(given)
	copy.header, copy.body = nil, nil
	if given.header == nil or given.body == nil then
		owner.raise("invalid_prop", "FoldingHeader needs a header and a body")
	end
	local base = { grow = 1, basis = 0, min_height = 0 }
	local style = given.style
	if type(style) == "function" then
		copy.style = function(): any
			return theme.merge(base, (style :: any)())
		end
	else
		copy.style = theme.merge(base, style)
	end
	local folds = has_component("@perigee/folding-header")
	copy[1] = builtins.View({ style = { shrink = 0 }, given.header })
	copy[2] = builtins.View({
		style = if folds
			then { height = "100%", shrink = 0 }
			else { grow = 1, basis = 0, min_height = 0 },
		given.body,
	} :: any)
	if folds then
		return builtins.FoldingHeader(copy)
	end
	-- Here the header stays where it is.
	copy.returns, copy.snap = nil, nil
	return builtins.View(copy)
end

local VALID_STACK_SPECS: { [string]: boolean } = {
	none = true,
	fast_spatial = true,
	default_spatial = true,
	slow_spatial = true,
	fast_effects = true,
	default_effects = true,
	slow_effects = true,
}

local function serialize_stack_spec(raw: any, prop_name: string): string
	if raw == nil then
		return ""
	end
	if type(raw) == "string" then
		if raw == "" or VALID_STACK_SPECS[raw] then
			return raw
		end
		owner.raise(
			"invalid_argument",
			`Stack · {prop_name} must be a motion token name, 'none', or \{ damping, stiffness \}`
		)
	end
	if type(raw) ~= "table" then
		owner.raise(
			"invalid_argument",
			`Stack · {prop_name} must be a motion token name, 'none', or \{ damping, stiffness \}`
		)
	end
	local damping: number? = nil
	local stiffness: number? = nil
	for key, val in raw do
		if key == "damping" then
			if type(val) ~= "number" or val ~= val or val < 0.1 or val > 4 then
				owner.raise("invalid_argument", `Stack · {prop_name}.damping must be a number between 0.1 and 4`)
			end
			damping = val
		elseif key == "stiffness" then
			if type(val) ~= "number" or val ~= val or val < 1 or val > 100000 then
				owner.raise("invalid_argument", `Stack · {prop_name}.stiffness must be a number between 1 and 100000`)
			end
			stiffness = val
		else
			owner.raise("invalid_argument", `Stack · {prop_name} only accepts damping and stiffness`)
		end
	end
	if damping == nil and stiffness == nil then
		return ""
	end
	local d = if damping ~= nil then tostring(damping) else ""
	local s = if stiffness ~= nil then tostring(stiffness) else ""
	return `spring:{d},{s}`
end

local function Stack(props: StackProps?): Node
	if props == nil then
		return builtins.Stack({})
	end
	local p: any = props
	if p.push_spec == nil and p.pop_spec == nil then
		return builtins.Stack(p)
	end
	local copy: any = table.clone(p)
	if copy.push_spec ~= nil then
		local raw = copy.push_spec
		if type(raw) == "function" then
			local fn = raw :: () -> any
			copy.push_spec = function(): string
				return serialize_stack_spec(fn(), "push_spec")
			end
		else
			copy.push_spec = serialize_stack_spec(raw, "push_spec")
		end
	end
	if copy.pop_spec ~= nil then
		local raw = copy.pop_spec
		if type(raw) == "function" then
			local fn = raw :: () -> any
			copy.pop_spec = function(): string
				return serialize_stack_spec(fn(), "pop_spec")
			end
		else
			copy.pop_spec = serialize_stack_spec(raw, "pop_spec")
		end
	end
	return builtins.Stack(copy)
end

local function Web(props: WebProps?): Node
	if props == nil then
		return builtins.Web({})
	end
	local p: any = props
	local uses_script_features = p.scripts ~= nil or p.script_origins ~= nil or p.on_message ~= nil
	if uses_script_features and not has_grant("web.script") then
		owner.raise("denied", "Web scripting requires the web.script grant")
	end
	local needs_clone = p.controller ~= nil
		or (p.cookies ~= nil and type(p.cookies) ~= "string")
		or p.scripts ~= nil
		or p.script_origins ~= nil
		or (p.asset_cache ~= nil and type(p.asset_cache) ~= "string")
	if not needs_clone then
		return builtins.Web(p)
	end
	local copy: any = table.clone(p)
	if copy.controller ~= nil then
		local ctrl = copy.controller :: WebController
		copy.controller = nil
		if copy.command == nil then
			copy.command = ctrl.command
		end
		if copy.command_seq == nil then
			copy.command_seq = ctrl.command_seq
		end
		local internal = web_controller_internals[ctrl]
		if internal and has_grant("web.script") then
			if copy.eval_source == nil then
				copy.eval_source = internal.eval_source
			end
			if copy.eval_id == nil then
				copy.eval_id = internal.eval_id
			end
			if copy.on_eval_result == nil then
				copy.on_eval_result = internal.on_eval_result
			end
			owner.on_cleanup(internal.on_unmount)
		end
	end
	if copy.cookies ~= nil and type(copy.cookies) ~= "string" then
		local raw_cookies = copy.cookies
		if type(raw_cookies) == "function" then
			local fn = raw_cookies :: () -> any
			copy.cookies = function(): string
				return serialize_web_cookies(fn())
			end
		else
			copy.cookies = serialize_web_cookies(raw_cookies)
		end
	end
	if copy.asset_cache ~= nil and type(copy.asset_cache) ~= "string" then
		local raw_rules = copy.asset_cache
		if type(raw_rules) == "function" then
			local fn = raw_rules :: () -> any
			copy.asset_cache = function(): string
				return serialize_web_asset_cache(fn())
			end
		else
			copy.asset_cache = serialize_web_asset_cache(raw_rules)
		end
	end
	if copy.script_origins ~= nil then
		local raw_origins = copy.script_origins
		if type(raw_origins) == "function" then
			local fn = raw_origins :: () -> any
			copy.script_origins = function(): string
				return serialize_web_script_origins(fn())
			end
		else
			copy.script_origins = serialize_web_script_origins(raw_origins)
		end
	end
	if copy.scripts ~= nil then
		local raw_scripts = copy.scripts
		if type(raw_scripts) == "function" then
			local fn = raw_scripts :: () -> any
			local origins_val = copy.script_origins
			copy.scripts = function(): string
				local serialized = serialize_web_scripts(fn())
				if serialized ~= "" then
					local origins_str = if type(origins_val) == "function"
						then (origins_val :: () -> string)()
						elseif type(origins_val) == "string" then origins_val
						else ""
					if origins_str == "" then
						owner.raise("invalid_argument", "Web · scripts requires non-empty script_origins")
					end
				end
				return serialized
			end
		else
			local serialized = serialize_web_scripts(raw_scripts)
			if serialized ~= "" then
				local origins_val = copy.script_origins
				local origins_str = if type(origins_val) == "function"
					then (origins_val :: () -> string)()
					elseif type(origins_val) == "string" then origins_val
					else ""
				if origins_str == "" then
					owner.raise("invalid_argument", "Web · scripts requires non-empty script_origins")
				end
			end
			copy.scripts = serialized
		end
	end
	return builtins.Web(copy)
end

return table.freeze({
	signal = signals.signal,
	computed = signals.computed,
	effect = signals.effect,
	batch = signals.batch,
	untrack = signals.untrack,
	on_cleanup = owner.on_cleanup,
	env = environment.env,
	platform = environment.platform,
	insets = environment.env.insets,
	set_display_scale = theme.set_display_scale :: (factor: number) -> (),
	register_icons = register_icons,
	has_module = has_module,
	has_grant = has_grant,
	has_component = has_component,
	call_sync = call_sync,
	call_async = call_async,
	spawn = spawn,
	spawn_in = spawn_in,
	current_scope = current_scope,
	await = await,
	call_id = call_id,
	span = span,
	sleep = sleep,
	clock = clock,
	subscribe_state = subscribe_state,
	subscribe_ordered = subscribe_ordered,
	nav = nav,
	utf16 = utf16,
	virtual_list = virtual_list,
	debug_inspect = debug_inspect,
	on_export_state = function(fn: () -> any)
		if type(fn) ~= "function" then
			owner.raise("invalid_argument", `on_export_state expects a function, received {type(fn)}`)
		end
		owner.swap.exporter = fn
		local scope = owner.now.scope
		if scope then
			owner.add_cleanup(scope, function()
				if owner.swap.exporter == fn then
					owner.swap.exporter = nil
				end
			end)
		end
	end,
	restored_state = function(): any
		return owner.swap.restored
	end,

	View = builtins.View,
	Pressable = function(props: PressableProps): Node
		local p: any = props
		local states = p.states
		if states == nil or states.pressed == nil then
			return builtins.View(p)
		end
		local copy: any = table.clone(p)
		copy.states = nil
		local base_style = if type(copy.style) == "table" then table.clone(copy.style) else {}
		local pressed = states.pressed
		if pressed.scale ~= nil and base_style.pressed_scale == nil then
			base_style.pressed_scale = pressed.scale
		end
		if pressed.radius ~= nil and base_style.pressed_radius == nil then
			base_style.pressed_radius = pressed.radius
		end
		if pressed.opacity ~= nil and base_style.pressed_opacity == nil then
			base_style.pressed_opacity = pressed.opacity
		end
		copy.style = base_style
		return builtins.View(copy)
	end,
	Canvas = builtins.Canvas,
	Overlay = builtins.Overlay,
	Card = builtins.Card,
	Badge = builtins.Badge,
	Divider = builtins.Divider,
	ListItem = builtins.ListItem,
	Tooltip = builtins.Tooltip,
	NavigationDrawer = builtins.NavigationDrawer,
	BottomAppBar = builtins.BottomAppBar,
	Carousel = builtins.Carousel,
	Swap = Swap,
	create_design_theme = theme.create_design_theme,
	motion = table.freeze({
		none = "none" :: "none",
		fast_spatial = "fast_spatial" :: "fast_spatial",
		default_spatial = "default_spatial" :: "default_spatial",
		slow_spatial = "slow_spatial" :: "slow_spatial",
		fast_effects = "fast_effects" :: "fast_effects",
		default_effects = "default_effects" :: "default_effects",
		slow_effects = "slow_effects" :: "slow_effects",
	}),
	Text = builtins.Text,
	AppBar = builtins.AppBar,
	Button = builtins.Button,
	ButtonGroup = builtins.ButtonGroup,
	Checkbox = builtins.Checkbox,
	Chip = builtins.Chip,
	Dialog = builtins.Dialog,
	Fab = builtins.Fab,
	FabMenu = builtins.FabMenu,
	FloatingToolbar = builtins.FloatingToolbar,
	FoldingHeader = FoldingHeader,
	Icon = Icon,
	IconButton = builtins.IconButton,
	Image = builtins.Image,
	List = List,
	LoadingIndicator = builtins.LoadingIndicator,
	Menu = builtins.Menu,
	NavRail = builtins.NavRail,
	Pager = builtins.Pager,
	Pdf = builtins.Pdf,
	Picker = builtins.Picker,
	Progress = builtins.Progress,
	Radio = builtins.Radio,
	Screen = builtins.Screen,
	SearchBar = builtins.SearchBar,
	Segmented = Segmented,
	Sheet = builtins.Sheet,
	Slider = builtins.Slider,
	Snackbar = builtins.Snackbar,
	SplitButton = builtins.SplitButton,
	Stack = Stack,
	Switch = builtins.Switch,
	Tabs = Tabs,
	TextInput = builtins.TextInput,
	Web = Web,
	web_controller = create_web_controller,
	Scroll = Scroll,
	scroller = create_scroller,
	Theme = theme.Theme :: (ThemeProps) -> Node,
	Show = flow.Show :: (ShowProps) -> Node,
	For = flow.For :: <T>(ForProps<T>) -> Node,
	Catch = flow.Catch :: (CatchProps) -> Node,
	-- Combines styles. Later ones win, field by field.
	merge = theme.merge :: <S>(S, ...S?) -> S,

	surface = pair("surface"),
	accent = pair("accent"),
	critical = pair("critical"),
	secondary = pair("secondary"),
	tertiary = pair("tertiary"),
	surface_lowest = pair("surface_lowest"),
	surface_low = pair("surface_low"),
	surface_container = pair("surface_container"),
	surface_high = pair("surface_high"),
	surface_highest = pair("surface_highest"),
	outline = pair("outline"),
	accent_container = pair("accent_container"),
	secondary_container = pair("secondary_container"),
	tertiary_container = pair("tertiary_container"),
	surface_variant = pair("surface_variant"),
	outline_variant = pair("outline_variant"),
	xs = space("xs"),
	sm = space("sm"),
	md = space("md"),
	lg = space("lg"),
	xl = space("xl"),
	shape = table.freeze({
		none = 0,
		xs = 4,
		sm = 8,
		md = 12,
		lg = 16,
		lg_increased = 20,
		xl = 28,
		xl_increased = 32,
		xxl = 48,
		full = 999,
	}),
	elevation = table.freeze({
		level0 = 0,
		level1 = 1,
		level2 = 3,
		level3 = 6,
		level4 = 8,
		level5 = 12,
	}),
})
