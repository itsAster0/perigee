--!native
local function mandel(w: number, h: number, limit: number): number
	local total = 0
	for py = 0, h - 1 do
		for px = 0, w - 1 do
			local x0, y0 = px / w * 3.5 - 2.5, py / h * 2 - 1
			local x, y, n = 0, 0, 0
			while x * x + y * y <= 4 and n < limit do
				x, y = x * x - y * y + x0, 2 * x * y + y0
				n += 1
			end
			total += n
		end
	end
	return total
end
return mandel(120, 80, 200)
