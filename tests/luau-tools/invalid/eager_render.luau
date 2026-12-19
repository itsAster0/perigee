local ui = require("@perigee/std")
return ui.Show({ when = function() return true end, render = ui.Text({ text = "a" }) }) -- error
