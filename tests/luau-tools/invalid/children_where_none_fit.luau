local ui = require("@perigee/std")
return ui.Button({ label = "a", ui.Text({ text = "b" }) }) -- error
