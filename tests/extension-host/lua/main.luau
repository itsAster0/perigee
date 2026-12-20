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
    local draft, setDraft = ui.signal("")
    local sequence, setSequence = ui.signal(0)
    local count, setCount = ui.signal(0)
    local branded, setBranded = ui.signal(false)
    local shown, setShown = ui.signal(true)
    local name, setName = ui.signal("Count")
    return ui.View({
        style = { padding = ui.md, gap = ui.md },
        ui.Text({ text = "External plugin" }),
        ui.Theme({
            override = function() return scope(if branded() then brand else nil) end,
            render = function()
                return ui.View({
                    ui.For({
                        each = function(): { string } return if shown() then { name() } else {} end,
                        key = function(_: string) return "row" end,
                        render = function(item)
                            return chips.Chip({
                                label = function() return `{item()} {count()}` end,
                                icon = function(): "add" | "check" return if count() == 0 then "add" else "check" end,
                                on_press = function() setCount(count() + 1) end,
                            })
                        end,
                    }),
                })
            end,
        }),
        ui.Button({ label = "Rebind", on_press = function() setName("New") end }),
        ui.Button({ label = "Theme", on_press = function() setBranded(not branded()) end }),
        ui.Button({ label = "Toggle", on_press = function() setShown(not shown()) end }),
        ui.TextInput({
            value = draft,
            edit_seq = sequence,
            placeholder = "Fixture draft",
            on_edit = function(edit)
                setDraft(edit.text)
                setSequence(edit.seq)
            end,
        }),
        ui.Text({ text = function() return `Echo {draft()}` end }),
    })
end
