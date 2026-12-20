-- Which card is picked. Each screen makes its own.
local ui = require("@perigee/std")

return function()
	local selected, setSelected = ui.signal(nil :: number?)
	return {
		title = ui.computed(function()
			local id = selected()
			return if id == nil then "Cards" else `Card {id}`
		end),
		pick = function(id: number) setSelected(id) end,
		clear = function() setSelected(nil) end,
		-- Forgets a card that is no longer there.
		keep = function(exists: (id: number) -> boolean)
			local id = selected()
			if id ~= nil and not exists(id) then
				setSelected(nil)
			end
		end,
	}
end
