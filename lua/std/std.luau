--!strict
-- The public module. Screens write `local ui = require("@perigee/std")`.

local builtins = require("@perigee/builtins")
local component = require("@perigee/component")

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
export type ScrollStyle = builtins.ScrollStyle
export type ScrollProps = builtins.ScrollProps

-- What went wrong, without private details.
export type Fault = { read code: string, read phase: string, read incident: string }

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

local function pending(): any
	error("the runtime needs the engine")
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

local function signal<T>(_initial: T): (() -> T, (T) -> ())
	return pending()
end

local function computed<T>(_compute: () -> T): () -> T
	return pending()
end

local function effect(_run: () -> ())
	pending()
end

local function batch(_run: () -> ())
	pending()
end

local function untrack<T>(_read: () -> T): T
	return pending()
end

local function on_cleanup(_run: () -> ())
	pending()
end

local function Theme(_props: ThemeProps): Node
	return pending()
end

local function Show(_props: ShowProps): Node
	return pending()
end

local function For<T>(_props: ForProps<T>): Node
	return pending()
end

local function Catch(_props: CatchProps): Node
	return pending()
end

return table.freeze({
	signal = signal,
	computed = computed,
	effect = effect,
	batch = batch,
	untrack = untrack,
	on_cleanup = on_cleanup,

	View = builtins.View,
	Text = builtins.Text,
	Button = builtins.Button,
	Scroll = builtins.Scroll,
	Theme = Theme,
	Show = Show,
	For = For,
	Catch = Catch,

	surface = pair("surface"),
	accent = pair("accent"),
	critical = pair("critical"),
	xs = space("xs"),
	sm = space("sm"),
	md = space("md"),
	lg = space("lg"),
	xl = space("xl"),
})
