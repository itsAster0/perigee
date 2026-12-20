local ui = require("@perigee/std")

type Input = { read title: string }

local base: ui.ViewStyle = { padding = 12, gap = ui.sm }
local compact: ui.ViewStyle = { padding = 8 }

local Screen: ui.Screen<Input> = function(input)
	return ui.View({
		style = function(): ui.ViewStyle
			return ui.merge(base, if ui.env.width() < 400 then compact else nil)
		end,
		ui.Text({ text = function() return input().title end }),
	})
end

return Screen
