--!strict
local ui = require("@perigee/std")
local bg = require("@perigee/background")
local notices = require("@perigee/notifications")

-- Follows the clock after this job ended. iOS has no such notifications.
local function schedule_session(now: number): boolean
    local minute = 60000
    local ok, result = pcall(function(): any
        return ui.await(notices.schedule_frames({
            group = "today",
            redraw_every_ms = minute,
            frames = {
                {
                    id = "session", from_ms = now, to_ms = now + 3 * minute,
                    content = {
                        channel = "news", title = "Session", body = "Now", route = "inbox",
                        ongoing = true, auto_cancel = false, countdown_to_ms = now + 3 * minute,
                        progress = { from_ms = now, to_ms = now + 3 * minute },
                        actions = { { id = "read", title = "Done", kind = "event", dismiss = true } },
                    },
                },
                {
                    id = "session", from_ms = now + 3 * minute, to_ms = now + 5 * minute,
                    content = { channel = "news", title = "Break", body = "Two minutes", route = "inbox" },
                },
            },
        }))
    end)
    return if ok then result else result.code == "unsupported"
end

local handlers: { [string]: (string, number) -> string } = {
    refresh = function(input: string, now: number): string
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
            title_tone = { from = 1, to = #"Updates", tone = "info" },
            progress = {
                value = 3, segments = { 4, 5 }, segment_tones = { "safe", "none" },
                points = { 4 }, point_tones = { "caution" }, promoted = true,
            },
            short_text = "3/9",
            actions = {
                { id = "read", title = "Mark read", kind = "event", params = { section = input } },
                { id = "settings", title = "Settings", kind = "route", route = "settings" },
                { id = "done", title = "Done", kind = "event", dismiss = true },
            },
        }))
        return if posted and schedule_session(now) then "success" else "failure"
    end,
    -- The host wakes this one for messages that arrive while the app isn't on screen.
    push = function(): string
        ui.await(notices.channel({ id = "messages", name = "Messages" }))
        for _, message in ui.await(notices.drain_messages()) do
            ui.await(notices.post({
                id = "message", channel = "messages",
                title = message.title or message.data.title or "Message",
                body = message.body or message.data.body or "",
                route = "inbox", params = { topic = message.data.topic or "" },
            }))
        end
        return "success"
    end,
}

return function(input: () -> any)
    local job = input()
    local now = ui.clock(60000)
    ui.spawn(function()
        local handler = handlers[job.handler]
        local ok, result = pcall(handler, job.input, now())
        bg.finish({ result = if ok then result else "failure" })
    end)
    -- An empty region satisfies the entry contract without creating native nodes.
    return ui.Show({ when = function() return false end, render = function() error("unreachable") end })
end
