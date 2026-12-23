--!strict
-- The functions behind the methods of handles. The engine asks for them by what the modules
-- published, and a script gets one only through a handle. The engine also adds the handle to the
-- arguments, under the name `field`, and checks it.

local tasks = require("@perigee/tasks")

type Mode = "sync" | "async" | "stream.state" | "stream.ordered"

return function(module: string, op: number, mode: Mode, field: string): any
	if mode == "sync" then
		return function(handle: any, args: any): any
			return tasks.call_sync(module, op, args, nil, field, handle)
		end
	elseif mode == "async" then
		return function(handle: any, args: any): any
			return tasks.call_async(module, op, args, nil, field, handle)
		end
	end

	local streams = require("@perigee/streams")
	if mode == "stream.state" then
		return function(handle: any, args: any): any
			return streams.subscribe_state(module, op, args, nil, field, handle)
		end
	end
	return function(handle: any, args: any, on_item: any, options: any): any
		-- Without other arguments the consumer comes first.
		if type(args) == "function" then
			args, on_item, options = nil, args, on_item
		end
		return streams.subscribe_ordered(module, op, args, on_item, options, field, handle)
	end
end
