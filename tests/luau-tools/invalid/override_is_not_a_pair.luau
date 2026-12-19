local ui = require("@perigee/std")
return ui.Theme({
	override = { accent = ui.accent.fill }, -- error
	render = function() return ui.Text({ text = "a" }) end,
})
