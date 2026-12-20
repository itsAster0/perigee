--!strict
local ui = require("@perigee/std")
local chips = require("@example/chips")

local brand: ui.Pair = {
    fill = { kind = "color", light = "#0B57D0", dark = "#A8C7FA" },
    ink = { kind = "color", light = "#FFFFFF", dark = "#062E6F" },
}

local function scope(optional: ui.Pair?): ui.Overrides
    return if optional then { accent = optional } else {}
end

return function()
    local count, setCount = ui.signal(0)
    local branded, setBranded = ui.signal(false)
    local shown, setShown = ui.signal(true)
    return ui.View({
        style = { padding = ui.md, gap = ui.md },
        ui.Text({ text = "External plugin" }),
        ui.Theme({
            override = function() return scope(if branded() then brand else nil) end,
            render = function()
                return ui.View({
                    ui.Show({
                        when = shown,
                        render = function()
                            return chips.Chip({
                                label = function() return `Count {count()}` end,
                                icon = function(): "add" | "check" return if count() == 0 then "add" else "check" end,
                                on_press = function() setCount(count() + 1) end,
                            })
                        end,
                    }),
                })
            end,
        }),
        ui.Button({ label = "Theme", on_press = function() setBranded(not branded()) end }),
        ui.Button({ label = "Toggle", on_press = function() setShown(not shown()) end }),
    })
end
