local ui = require("@perigee/std")
local feed = require("./feed")

local style: ui.ViewStyle = {
	padding = 12,
	gap = 4,
	radius = 12,
	clip = true,
	background = { kind = "color", light = "#ECE6F0", dark = "#2B2930" },
}

return function(props: { read card: () -> feed.Card, read pick: (id: number) -> () })
	local card = props.card
	return ui.View({
		style = style,
		on_press = function() props.pick(card().id) end,
		ui.Text({
			text = function() return card().title end,
			size = 16,
			weight = 500,
			tracking = 0.15,
			leading = 24,
		}),
		ui.Text({ text = function() return card().body end }),
	})
end
