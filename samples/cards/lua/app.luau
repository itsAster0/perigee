local ui = require("@perigee/std")
local Card = require("./card")
local feed = require("./feed")
local newSelection = require("./selection")

type Input = { read cards: { feed.Card } }

local function Header(props: {
	read title: () -> string,
	read count: () -> number,
	read add: () -> (),
	read clear: () -> (),
})
	return ui.View({
		style = { direction = "row", gap = 8, align = "center" },
		ui.Text({
			text = props.title,
			role = "title",
			style = { grow = 1, basis = 0 },
			a11y = { role = "heading" },
		}),
		ui.Text({ text = function() return `Count: {props.count()}` end }),
		ui.Button({ label = "Add", on_press = props.add }),
		ui.Button({ label = "Clear", on_press = props.clear }),
	})
end

local App: ui.Screen<Input> = function(input)
	local count, setCount = ui.signal(0)
	local selection = newSelection()
	local all = feed(function() return input().cards end)

	ui.effect(function() selection.keep(all.exists) end)

	return ui.View({
		style = { grow = 1, padding = 16, gap = 8, background = ui.surface.fill },
		Header({
			title = selection.title,
			count = count,
			add = function() setCount(count() + 1) end,
			clear = selection.clear,
		}),
		ui.Scroll({
			style = { grow = 1, basis = 0, gap = 8 },
			ui.For({
				each = all.cards,
				key = function(card) return card.id end,
				render = function(card) return Card({ card = card, pick = selection.pick }) end,
			}),
		}),
	})
end

return App
