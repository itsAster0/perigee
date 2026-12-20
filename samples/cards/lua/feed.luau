-- Maintains the feed's card list across full-list snapshots and incremental deltas (`edit`,
-- `reorder`), keeping unchanged card tables by reference so `For` only updates what changed.
-- `reorder` uses 1-based list indices (`from` and `to` in `1..#cards`).
local ui = require("@perigee/std")

export type Card = { read id: number, read title: string, read body: string }

export type FullInput = {
	read op: nil,
	read cards: { Card },
}

export type EditInput = {
	read op: "edit",
	read seq: number,
	read card: Card,
}

export type ReorderInput = {
	read op: "reorder",
	read seq: number,
	read from: number,
	read to: number,
}

export type Input = FullInput | EditInput | ReorderInput

return function(read: () -> Input)
	local known: { [number]: Card } = {}
	local positions: { [number]: number } = {}
	local items: { Card } = {}

	local cards = ui.computed(function(): { Card }
		local msg = read()
		if msg.op == "edit" then
			local card = msg.card
			local at = positions[card.id]
			if at == nil then
				return items
			end
			local before = items[at]
			if before ~= nil and before.title == card.title and before.body == card.body then
				return items
			end
			local next_list = table.clone(items)
			next_list[at] = card
			known[card.id] = card
			items = next_list
			return items
		elseif msg.op == "reorder" then
			local count = #items
			local from = msg.from
			local to = msg.to
			if from < 1 or from > count or to < 1 or to > count or from == to then
				return items
			end
			local next_list = table.clone(items)
			local moved = table.remove(next_list, from)
			if moved == nil then
				return items
			end
			table.insert(next_list, to, moved)
			local lo = math.min(from, to)
			local hi = math.max(from, to)
			for at = lo, hi do
				positions[next_list[at].id] = at
			end
			items = next_list
			return items
		else
			local incoming = msg.cards
			local current: { [number]: Card } = {}
			local next_positions: { [number]: number } = {}
			local list: { Card } = {}
			local changed = #incoming ~= #items
			for at, card in incoming do
				local before = known[card.id]
				local same = before ~= nil and before.title == card.title and before.body == card.body
				local kept = if same then before else card
				current[card.id] = kept
				next_positions[card.id] = at
				list[at] = kept
				if not changed and items[at] ~= kept then
					changed = true
				end
			end
			-- Leaves out what is gone.
			known = current
			positions = next_positions
			if changed then
				items = list
			end
			return items
		end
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
