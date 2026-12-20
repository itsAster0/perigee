--!strict
-- Live label consumer typed against `@example/work`'s exported `Work` interface.
-- Runs identically against the real external Rust plugin and a plain Luau fake without casts.

local ui = require("@perigee/std")
local work = require("@example/work")

export type WorkClient = work.Work

export type LiveStatusProps = {
	read source: work.Work,
	read topic: string,
	read fallback: string?,
}

export type FakeStatusController = {
	read push_state: (topic: string, version: number, value: string) -> (),
	read push_error: (topic: string, fault: work.Fault) -> (),
	read close_state: (topic: string, fault: work.Fault?) -> (),
	read push_event: (topic: string, item: string) -> (),
	read disconnect_count: () -> number,
}

local function LiveStatus(props: LiveStatusProps): ui.Node
	local stream = props.source.status({ topic = props.topic })
	local fallback = props.fallback or "loading"

	local label = ui.computed(function(): string
		local current = stream.value() or fallback
		local fault = stream.error()
		if fault ~= nil then
			return `error:{fault.code}:{current}`
		end
		if stream.closed() then
			return `closed:{current}`
		end
		return current
	end)

	return ui.View({
		ui.Text({ text = label }),
	})
end

type FakeStateSub = {
	topic: string,
	active: boolean,
	set_value: (string?) -> (),
	set_version: (number?) -> (),
	set_error: (work.Fault?) -> (),
	set_closed: (boolean) -> (),
}

type FakeOrderedSub = {
	topic: string,
	active: boolean,
	on_item: (item: string) -> (),
	set_closed: (boolean) -> (),
}

local function new_fake_work(initial: { [string]: string }?): (work.Work, FakeStatusController)
	local state_subs: { FakeStateSub } = {}
	local ordered_subs: { FakeOrderedSub } = {}
	local disconnects = 0

	local client: work.Work = {
		echo = function(args: work.EchoArgs): work.EchoResult
			return args.text
		end,
		compute = function(_args: work.ComputeArgs): work.Pending<work.ComputeResult>
			local handle: work.Pending<work.ComputeResult> = {
				kind = "pending",
				cancel = function() end,
			}
			return table.freeze(handle)
		end,
		submit = function(_args: work.SubmitArgs): work.Pending<work.SubmitResult>
			local handle: work.Pending<work.SubmitResult> = {
				kind = "pending",
				cancel = function() end,
			}
			return table.freeze(handle)
		end,
		status = function(args: work.StatusArgs): work.StateStream<work.StatusResult>
			local seed: string? = if initial then initial[args.topic] else nil
			local value_get, value_set = ui.signal(seed)
			local version_get, version_set = ui.signal(if seed ~= nil then 1 else nil :: number?)
			local error_get, error_set = ui.signal(nil :: work.Fault?)
			local closed_get, closed_set = ui.signal(false)
			local entry: FakeStateSub = {
				topic = args.topic,
				active = true,
				set_value = value_set,
				set_version = version_set,
				set_error = error_set,
				set_closed = closed_set,
			}
			table.insert(state_subs, entry)
			local function close()
				if not entry.active then
					return
				end
				entry.active = false
				disconnects += 1
				entry.set_closed(true)
			end
			ui.on_cleanup(close)
			local stream: work.StateStream<work.StatusResult> = {
				value = value_get,
				version = version_get,
				error = error_get,
				closed = closed_get,
				close = close,
			}
			return table.freeze(stream)
		end,
		events = function(
			args: work.EventsArgs,
			on_item: (item: work.EventsResult) -> (),
			_options: work.OrderedOptions?
		): work.OrderedStream
			local closed_get, closed_set = ui.signal(false)
			local entry: FakeOrderedSub = {
				topic = args.topic,
				active = true,
				on_item = on_item,
				set_closed = closed_set,
			}
			table.insert(ordered_subs, entry)
			local function close()
				if not entry.active then
					return
				end
				entry.active = false
				disconnects += 1
				entry.set_closed(true)
			end
			ui.on_cleanup(close)
			local stream: work.OrderedStream = {
				closed = closed_get,
				close = close,
			}
			return table.freeze(stream)
		end,
	}

	local controller: FakeStatusController = {
		push_state = function(topic: string, version: number, value: string)
			ui.batch(function()
				for _, sub in state_subs do
					if sub.active and sub.topic == topic then
						sub.set_version(version)
						sub.set_value(value)
						sub.set_error(nil)
					end
				end
			end)
		end,
		push_error = function(topic: string, fault: work.Fault)
			for _, sub in state_subs do
				if sub.active and sub.topic == topic then
					sub.set_error(fault)
				end
			end
		end,
		close_state = function(topic: string, fault: work.Fault?)
			ui.batch(function()
				for _, sub in state_subs do
					if sub.active and sub.topic == topic then
						sub.active = false
						if fault then
							sub.set_error(fault)
						end
						sub.set_closed(true)
					end
				end
			end)
		end,
		push_event = function(topic: string, item: string)
			for _, sub in ordered_subs do
				if sub.active and sub.topic == topic then
					sub.on_item(item)
				end
			end
		end,
		disconnect_count = function(): number
			return disconnects
		end,
	}

	return table.freeze(client), table.freeze(controller)
end

-- Compile-time proof: the exact same consumer accepts both `@example/work` and the plain Luau fake.
local function with_real_plugin(topic: string): ui.Node
	return LiveStatus({ source = work, topic = topic })
end

local function with_fake_source(topic: string, initial: string?): (ui.Node, FakeStatusController)
	local fake, controller = new_fake_work(if initial ~= nil then { [topic] = initial } else nil)
	return LiveStatus({ source = fake, topic = topic }), controller
end

return table.freeze({
	LiveStatus = LiveStatus,
	new_fake_work = new_fake_work,
	with_real_plugin = with_real_plugin,
	with_fake_source = with_fake_source,
})
