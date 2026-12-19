--!strict
local ui = require("@perigee/std")

return function()
	local count, setCount = ui.signal(0)
	return ui.View {
		padding = 16,
		gap = 8,
		ui.Text {
			role = 1,
			text = function()
				return "Count: " .. count()
			end,
		},
		ui.Button {
			label = "Add",
			on_press = function()
				setCount(count() + 1)
			end,
		},
		-- Grows by a word per press, so it wraps and pushes the last line down.
		ui.Text {
			text = function()
				return "Pressed" .. string.rep(" again", count() % 24)
			end,
		},
		ui.Text {
			text = function()
				return "Host update " .. ui.tick()
			end,
		},
	}
end
