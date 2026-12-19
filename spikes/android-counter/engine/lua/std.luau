--!strict
-- The smallest standard library that can run the counter. Not the M1 design.
local host: any = ...

type Effect = { run: () -> (), queued: boolean }
type Source = { [Effect]: boolean }

local active: Effect? = nil
local queue: { Effect } = {}
local callbacks: { [number]: (any) -> () } = {}
local nextCallback = 0

local function register(f: (any) -> ()): number
	nextCallback += 1
	callbacks[nextCallback] = f
	return nextCallback
end

local function signal(initial: any): (() -> any, (any) -> ())
	local value = initial
	local readers: Source = {}
	return function()
		if active then
			readers[active] = true
		end
		return value
	end, function(new: any)
		if rawequal(value, new) then
			return
		end
		value = new
		for effect in readers do
			if not effect.queued then
				effect.queued = true
				table.insert(queue, effect)
			end
		end
	end
end

local function watch(f: () -> ())
	local effect: Effect
	effect = {
		queued = false,
		run = function()
			local before = active
			active = effect
			f()
			active = before
		end,
	}
	effect.run()
end

local function flush()
	local rounds = 0
	while #queue > 0 do
		rounds += 1
		if rounds > 100 then
			error("updates never settle")
		end
		local now = queue
		queue = {}
		for _, effect in now do
			effect.queued = false
			effect.run()
		end
	end
end

local function component(kind: number, fields: { [string]: number })
	return function(props: any): number
		local id = host.create(kind)
		local fixed: { [number]: any } = {}
		for name, value in props do
			if type(name) == "number" then
				continue
			elseif name == "on_press" then
				host.bind(id, register(value))
				continue
			end
			local prop = fields[name]
			if not prop then
				error("unknown prop " .. name)
			end
			if type(value) == "function" then
				watch(function()
					host.set(id, kind, { [prop] = value() })
				end)
			else
				fixed[prop] = value
			end
		end
		if next(fixed) ~= nil then
			host.set(id, kind, fixed)
		end
		for index, child in ipairs(props) do
			host.insert(id, child, index - 1)
		end
		return id
	end
end

local tick, setTick = signal(0)

return table.freeze({
	signal = signal,
	tick = tick,
	View = component(1, { padding = 1, gap = 2, row = 3 }),
	Text = component(2, { text = 1, role = 2 }),
	Button = component(3, { label = 1, variant = 2 }),
	after = function(ms: number, f: () -> ())
		host.after(ms, register(f))
	end,
	job = function(name: string, f: (number?) -> ()): () -> ()
		local callback = register(f)
		host.job(name, callback)
		return function()
			host.cancel(callback)
		end
	end,
}),
	{
		mount = function(app: () -> number)
			host.insert(1, app(), 0)
			flush()
		end,
		call = function(callback: number, argument: any)
			callbacks[callback](argument)
			flush()
		end,
		host = function(value: number)
			setTick(value)
			flush()
		end,
	}
