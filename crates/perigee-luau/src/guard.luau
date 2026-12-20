--!strict
-- Runs once, before the globals freeze. `denied` is a one-byte buffer that Rust also holds.
-- Writing to it allocates nothing, so it works when the heap is full.
local denied: buffer, env: any = ...
local raw_pcall, raw_xpcall = pcall, xpcall
local raw_resume, raw_close = coroutine.resume, coroutine.close
local write = buffer.writeu8
local FULL = "not enough memory"

local function note(ok: boolean, ...: any)
	if not ok and (...) == FULL then
		write(denied, 0, 1)
	end
	return ok, ...
end

local function guarded_pcall(f: any, ...: any)
	return note(raw_pcall(f, ...))
end

local function guarded_xpcall(f: any, handler: any, ...: any)
	return raw_xpcall(f, function(err: any)
		-- The handler may replace the error, so look first.
		if err == FULL then
			write(denied, 0, 1)
		end
		return handler(err)
	end, ...)
end

local function guarded_resume(co: any, ...: any)
	return note(raw_resume(co, ...))
end

local function guarded_close(co: any)
	return note(raw_close(co))
end

env.pcall, env.xpcall = guarded_pcall, guarded_xpcall
env.coroutine.resume, env.coroutine.close = guarded_resume, guarded_close
