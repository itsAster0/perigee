--!strict
local ui = require("@perigee/std")
local bg = require("@perigee/background")
local notices = require("@perigee/notifications")

local handlers: { [string]: (string) -> string } = {
    refresh = function(input: string): string
        if not ui.await(notices.channel({ id = "news", name = "News" })) then
            return "failure"
        end
        local posted = ui.await(notices.post({
            id = "latest", channel = "news", title = "Updates", body = "Open inbox",
            route = "inbox", params = { section = input },
        }))
        return if posted then "success" else "failure"
    end,
}

return function(input: () -> any)
    local job = input()
    ui.spawn(function()
        local handler = handlers[job.handler]
        local ok, result = pcall(handler, job.input)
        bg.finish({ result = if ok then result else "failure" })
    end)
    -- An empty region satisfies the entry contract without creating native nodes.
    return ui.Show({ when = function() return false end, render = function() error("unreachable") end })
end
