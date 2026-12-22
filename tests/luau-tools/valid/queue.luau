--!strict
-- A queue keeps the type of what its work returns.
local queue = require("@perigee/queue")
local ui = require("@perigee/std")

type Page = { read title: string }

return function(): ui.Node
	local q = queue.create({
		weights = { sources = { screen = 100, sync = 60 }, tags = { user = 2000, shown = 300 }, waiter = 20 },
		lanes = { start = 10, min = 2, max = 40 },
		drop_after_ms = 60000,
		protected = { "user", "shown" },
	})
	local title, set_title = ui.signal("")
	ui.effect(function()
		q.mark("inbox", "shown")
	end)
	q.on_event(function(event)
		if event.kind == "lanes" then
			set_title(`{event.from} to {event.to}`)
		else
			set_title(`{event.kind} {event.run.key} {event.run.score}`)
		end
	end)
	ui.spawn(function()
		local page = ui.await(q.run({
			key = "inbox/1",
			group = "inbox",
			source = "screen",
			tags = { "user" },
			work = function(): Page
				return { title = "Inbox" }
			end,
		}))
		set_title(page.title)
		ui.await(q.run({
			key = "read",
			work = function()
				set_title("Read")
				return nil
			end,
		}))
	end)
	return ui.FoldingHeader({
		returns = "top",
		snap = true,
		header = ui.Button({
			label = title,
			on_press = function()
				q.configure({ weights = { waiter = 50 }, lanes = { slow_ms = 2000 } })
				q.cancel_all()
			end,
		}),
		body = ui.Scroll({ ui.Text({ text = function() return `{q.lanes()} {q.slow()} {#q.inspect().waiting}` end }) }),
	})
end
