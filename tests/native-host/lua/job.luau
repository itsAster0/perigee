--!strict
local ui = require("@perigee/std")
local bg = require("@perigee/background")
local notices = require("@perigee/notifications")

local handlers: { [string]: (string) -> string } = {
    refresh = function(input: string): string
        local created = ui.await(notices.channel({
            id = "news", name = "News", description = "Course news", silent = true,
        }))
        if not created then
            return "failure"
        end
        -- Buttons pressed since the last run, even while no process was alive.
        local read = 0
        for _, event in ui.await(notices.drain_events()) do
            if event.action == "read" then
                read += 1
            end
        end
        local posted = ui.await(notices.post({
            id = "latest", channel = "news", title = "Updates", body = `{read} marked as read`,
            big_text = "Open the inbox to read the latest course updates.", sub_text = "Courses",
            route = "inbox", params = { section = input },
            auto_cancel = false, only_alert_once = true,
            progress = { value = 3, segments = { 4, 5 }, points = { 4 }, promoted = true },
            short_text = "3/9",
            actions = {
                { id = "read", title = "Mark read", kind = "event", params = { section = input } },
                { id = "settings", title = "Settings", kind = "route", route = "settings" },
            },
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
