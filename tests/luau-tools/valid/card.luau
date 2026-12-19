local ui = require("@perigee/std")

local function Card(props: { read title: () -> string })
	return ui.View({
		style = { background = ui.accent.fill, padding_x = ui.lg, padding_y = 8 },
		ui.Text({ text = props.title, color = ui.accent.ink }),
	})
end

return Card
