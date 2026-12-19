local function label(n)
	return "Card " .. tostring(n)
end
local function row(i)
	return {
		kind = "View",
		style = { gap = 8, padding = 12 },
		children = {
			{ kind = "Text", text = label(i) },
			{ kind = "Button", label = "Open", on_press = function() return i end },
		},
	}
end
local sum = 0
for i = 1, 2000 do
	local r = row(i)
	sum += #r.children[1].text + r.children[2].on_press()
end
return sum
