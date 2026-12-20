--!strict
-- The public module. Screens write `local ui = require("@perigee/std")`.

local builtins = require("@perigee/builtins")
local component = require("@perigee/component")
local environment = require("@perigee/env")
local flow = require("@perigee/flow")
local inspect = require("@perigee/inspect")
local list = require("@perigee/list")
local nav = require("@perigee/nav")
local owner = require("@perigee/owner")
local signals = require("@perigee/signals")
local streams = require("@perigee/streams")
local tasks = require("@perigee/tasks")
local theme = require("@perigee/theme")

export type Node = component.Node
export type Value<T> = component.Value<T>
export type Color = component.Color
export type Space = component.Space
export type Pair = component.Pair
export type Span = component.Span

export type A11y = builtins.A11y
export type ViewStyle = builtins.ViewStyle
export type ViewProps = builtins.ViewProps
export type TextStyle = builtins.TextStyle
export type TextProps = builtins.TextProps
export type ButtonStyle = builtins.ButtonStyle
export type ButtonProps = builtins.ButtonProps
export type ImageStyle = builtins.ImageStyle
export type ImageProps = builtins.ImageProps
export type ListStyle = builtins.ListStyle
export type ListProps = builtins.ListProps
export type ScreenStyle = builtins.ScreenStyle
export type ScreenProps = builtins.ScreenProps
export type SheetStyle = builtins.SheetStyle
export type SheetProps = builtins.SheetProps
export type SliderStyle = builtins.SliderStyle
export type SliderProps = builtins.SliderProps
export type StackStyle = builtins.StackStyle
export type StackProps = builtins.StackProps
export type SwitchStyle = builtins.SwitchStyle
export type SwitchProps = builtins.SwitchProps
export type TabsStyle = builtins.TabsStyle
export type TabsProps = builtins.TabsProps
export type TextInputStyle = builtins.TextInputStyle
export type TextInputProps = builtins.TextInputProps
export type ScrollStyle = builtins.ScrollStyle
export type ScrollProps = builtins.ScrollProps

-- What went wrong, without private details.
export type Fault = { read code: string, read phase: string, read incident: string }

export type Pending<T> = tasks.Pending<T>
export type TaskHandle = tasks.TaskHandle
export type StateStream<T> = streams.StateStream<T>
export type OrderedOptions = streams.OrderedOptions
export type OrderedStream = streams.OrderedStream

export type RouteParams = nav.RouteParams
export type StackEntry = nav.StackEntry
export type SnapshotEntry = nav.SnapshotEntry
export type StackSnapshot = nav.StackSnapshot
export type PendingTransition = nav.PendingTransition
export type StackConfig = nav.StackConfig
export type Stack = nav.Stack
export type TabDef = nav.TabDef
export type TabsSnapshot = nav.TabsSnapshot
export type TabsConfig = nav.TabsConfig
export type Tabs = nav.Tabs
export type SheetDetent = nav.SheetDetent
export type SheetConfig = nav.SheetConfig
export type Sheet = nav.Sheet

export type BoundaryMode = list.BoundaryMode
export type PendingReplacement = list.PendingReplacement
export type EditorState = list.EditorState
export type EditStatus = list.EditStatus
export type EditOutcome = list.EditOutcome
export type RowKey = list.RowKey
export type ListAnchor = list.ListAnchor
export type CellSlot<T> = list.CellSlot<T>
export type ViewportUpdate = list.ViewportUpdate
export type VirtualListConfig<T> = list.VirtualListConfig<T>
export type VirtualList<T> = list.VirtualList<T>

export type SignalInfo = inspect.SignalInfo
export type BindingEdge = inspect.BindingEdge
export type StyleFieldInfo = inspect.StyleFieldInfo
export type ThemeScopeInfo = inspect.ThemeScopeInfo
export type NodeInspect = inspect.NodeInspect
export type DebugSnapshot = inspect.DebugSnapshot

export type Overrides = { read surface: Pair?, read accent: Pair?, read critical: Pair? }

export type ThemeProps = { read override: Value<Overrides>, read render: () -> Node }
export type ShowProps = { read when: () -> boolean, read render: () -> Node }
export type ForProps<T> = {
	read each: () -> { T },
	read key: (T) -> string | number,
	read render: (item: () -> T) -> Node,
}
export type CatchProps = {
	read render: () -> Node,
	read fallback: (fault: Fault, reset: () -> ()) -> Node,
}

-- What a pack's entry module returns. `input` reads what the host shows on the screen.
export type Screen<T> = (input: () -> T) -> Node

local function pair(role: string): Pair
	local fill: Color = { kind = "color", role = role, part = "fill" }
	local ink: Color = { kind = "color", role = role, part = "ink" }
	return table.freeze({ fill = table.freeze(fill), ink = table.freeze(ink) })
end

local function space(id: string): Space
	local found: Space = { kind = "space", id = id }
	return table.freeze(found)
end

return table.freeze({
	signal = signals.signal,
	computed = signals.computed,
	effect = signals.effect,
	batch = signals.batch,
	untrack = signals.untrack,
	on_cleanup = owner.on_cleanup,
	env = environment.env,
	has_module = tasks.has_module,
	has_grant = tasks.has_grant,
	call_sync = tasks.call_sync,
	call_async = tasks.call_async,
	spawn = tasks.spawn,
	await = tasks.await,
	subscribe_state = streams.subscribe_state,
	subscribe_ordered = streams.subscribe_ordered,
	nav = nav,
	utf16 = list.utf16,
	virtual_list = list.virtual_list,
	debug_inspect = inspect.snapshot,

	View = builtins.View,
	Text = builtins.Text,
	Button = builtins.Button,
	Image = builtins.Image,
	List = builtins.List,
	Screen = builtins.Screen,
	Sheet = builtins.Sheet,
	Slider = builtins.Slider,
	Stack = builtins.Stack,
	Switch = builtins.Switch,
	Tabs = builtins.Tabs,
	TextInput = builtins.TextInput,
	Scroll = builtins.Scroll,
	Theme = theme.Theme :: (ThemeProps) -> Node,
	Show = flow.Show :: (ShowProps) -> Node,
	For = flow.For :: <T>(ForProps<T>) -> Node,
	Catch = flow.Catch :: (CatchProps) -> Node,
	-- Combines styles. Later ones win, field by field.
	merge = theme.merge :: <S>(S, ...S?) -> S,

	surface = pair("surface"),
	accent = pair("accent"),
	critical = pair("critical"),
	xs = space("xs"),
	sm = space("sm"),
	md = space("md"),
	lg = space("lg"),
	xl = space("xl"),
})
