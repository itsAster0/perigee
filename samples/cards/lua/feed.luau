-- The host sends all cards each time, as new tables. This keeps the table of every card that
-- hasn't changed, so only the others do any work.
local ui = require("@perigee/std")

export type Card = { read id: number, read title: string, read body: string }

return function(read: () -> { Card })
	local known: { [number]: Card } = {}
	local cards = ui.computed(function(): { Card }
		local current: { [number]: Card } = {}
		local list: { Card } = {}
		for at, card in read() do
			local before = known[card.id]
			local same = before ~= nil and before.title == card.title and before.body == card.body
			local kept = if same then before else card
			current[card.id], list[at] = kept, kept
		end
		-- Leaves out what is gone.
		known = current
		return list
	end)
	return {
		cards = cards,
		-- Follows the list.
		exists = function(id: number): boolean
			cards()
			return known[id] ~= nil
		end,
	}
end
