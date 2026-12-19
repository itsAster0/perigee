local ui = require("@perigee/std")
local Card = require("./card")
local theme = require("./theme")

local card: ui.ViewStyle = { padding = ui.md, background = ui.accent.fill }

local function Main()
	local count, setCount = ui.signal(0)
	local selected, setSelected = ui.signal(nil :: string?)
	local campus, setCampus = ui.signal(false)
	local items = ui.signal({ { id = "a", title = "Alpha" } })

	-- A table that leaves out optional fields needs its type.
	local add: ui.ButtonProps = {
		label = "Add",
		on_press = function()
			setCount(count() + 1)
			setSelected("a")
			setSelected(nil)
		end,
	}

	return ui.View({
		style = function(): ui.ViewStyle
			return { gap = if count() > 3 then ui.sm else 12, direction = "row", width = "50%" }
		end,
		a11y = { label = "Counter", role = "heading" },

		ui.Text({ text = function() return `Count {count()}` end, role = "title" }),
		ui.Text({ text = { { text = "bold", weight = 700 }, { text = " plain" } } }),
		ui.Button(add),
		ui.View({ style = card, on_press = function() setCampus(not campus()) end }),
		ui.Theme({
			override = { accent = theme.campus },
			render = function() return Card({ title = function() return selected() or "None" end }) end,
		}),
		ui.Theme({
			override = function(): ui.Overrides
				return if campus() then { accent = theme.campus } else {}
			end,
			render = function() return ui.Scroll({ axis = "horizontal" }) end,
		}),
		ui.For({
			each = items,
			key = function(item) return item.id end,
			render = function(item)
				return ui.Text({ text = function() return item().title end })
			end,
		}),
		ui.Catch({
			render = function()
				return ui.Show({ when = campus, render = function() return ui.Text({ text = "on" }) end })
			end,
			fallback = function(fault, reset)
				return ui.Button({ label = `Retry {fault.code}`, on_press = reset })
			end,
		}),
		ui.Catch({
			render = function() return ui.Text({ text = "a" }) end,
			fallback = function() return ui.Text({ text = "b" }) end,
		}),
	})
end

return Main
