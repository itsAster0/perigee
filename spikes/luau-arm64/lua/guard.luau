--!strict
-- Runs once, before the sandbox freezes globals. `denied` is a one-byte buffer Rust also holds.
-- Writing to it allocates nothing, so it works when the heap is full.
local denied: buffer = ...
local rawPcall, rawXpcall, rawResume = pcall, xpcall, coroutine.resume
local rawClose = coroutine.close
local write = buffer.writeu8
local OOM = "not enough memory"

local function note(ok: boolean, ...: any)
	if not ok and (...) == OOM then
		write(denied, 0, 1)
	end
	return ok, ...
end

local function guardedPcall(f: any, ...: any)
	return note(rawPcall(f, ...))
end
local function guardedXpcall(f: any, handler: any, ...: any)
	return rawXpcall(f, function(err: any)
		-- The handler may replace the error, so look first.
		if err == OOM then
			write(denied, 0, 1)
		end
		return handler(err)
	end, ...)
end
local function guardedResume(co: any, ...: any)
	return note(rawResume(co, ...))
end
local function guardedClose(co: any)
	return note(rawClose(co))
end

local env: any = getfenv(0)
env.pcall, env.xpcall = guardedPcall, guardedXpcall
local co: any = table.clone(coroutine)
co.resume, co.close = guardedResume, guardedClose
env.coroutine = table.freeze(co)
