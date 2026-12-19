local ui = require("@perigee/std")
local _count, setCount = ui.signal(0)
setCount("one") -- error
return nil
