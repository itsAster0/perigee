-- What the checks look at: one style under two themes, text that wraps above a neighbour, and
-- failures on command.
local ui = require("@perigee/std")

type Input = { read command: string }

local campus: ui.Pair = {
	fill = { kind = "color", light = "#0B57D0", dark = "#A8C7FA" },
	ink = { kind = "color", light = "#FFFFFF", dark = "#062E6F" },
}

local style: ui.ViewStyle = { padding = ui.md, background = ui.accent.fill }

local function Card(props: { read title: () -> string, read pick: () -> () })
	return ui.View({
		style = style,
		on_press = props.pick,
		ui.Text({ role = "title", text = props.title, color = ui.accent.ink }),
	})
end

local Scene: ui.Screen<Input> = function(input)
	local themed, setThemed = ui.signal(false)
	local picked, setPicked = ui.signal("none")
	local presses, setPresses = ui.signal(0)
	local setups = 0

	local function Counted(name: string)
		setups += 1
		return Card({
			title = function() return `{name} {picked()}` end,
			pick = function() setPicked(name) end,
		})
	end

	local function Press(label: string, variant: "filled" | "tonal" | "outlined" | "plain", disabled: boolean)
		return ui.Button({
			label = label,
			variant = variant,
			disabled = disabled,
			on_press = function() setPresses(presses() + 1) end,
		})
	end

	local function command(): string return input().command end

	ui.effect(function()
		local now = command()
		if now == "fail" then
			error("asked to fail")
		elseif now == "spin" then
			while true do
			end
		end
	end)

	return ui.View({
		style = { grow = 1, gap = 12, padding = 16, background = ui.surface.fill },
		Counted("parent"),
		ui.Theme({
			override = function(): ui.Overrides return if themed() then { accent = campus } else {} end,
			render = function() return Counted("preview") end,
		}),
		ui.Button({
			label = function() return if themed() then "Use parent theme" else "Preview campus" end,
			on_press = function() setThemed(not themed()) end,
		}),
		ui.Text({
			text = "Seats are limited, so this sentence is long enough to need another line at a larger size.",
		}),
		ui.View({
			style = { direction = "row", wrap = true, gap = 8 },
			Press("Filled", "filled", false),
			Press("Tonal", "tonal", false),
			Press("Outlined", "outlined", false),
			Press("Plain", "plain", false),
			Press("Disabled", "filled", true),
		}),
		ui.Text({ text = function() return `presses {presses()}` end }),
		ui.Text({ text = function() return `setups {setups}, command {command()}` end }),
	})
end

return Scene
