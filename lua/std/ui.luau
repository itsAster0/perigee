--!strict
-- The only door to the engine. Rust passes its functions in, and nobody but the runtime may
-- import this. Every change answers with nothing, or with a code and a message.

export type FaultValue = {
	read code: string,
	read phase: string,
	read incident: string,
	read message: string?,
}

export type ModuleOutcome = {
	read kind: "ready" | "pending" | "stream",
	read value: any,
	read task: number?,
	read stream: number?,
	read mode: ("state" | "ordered")?,
	read has_initial: boolean?,
	read version: number?,
}

export type StreamEvent = {
	read kind: "snapshot" | "patch" | "items" | "refresh_error" | "closed",
	read version: number?,
	read base: number?,
	read value: any,
	read count: number?,
	read items: { any }?,
	read fault: FaultValue?,
}

export type Host = {
	-- Development builds also check for likely mistakes.
	read debug: boolean,
	-- A component's number in this build, or nil and what is wrong.
	read component: (name: string, fingerprint: string) -> (number?, string?),
	-- Where a function was written, or which line of the pack is running now.
	read where: (fn: any?) -> string?,
	-- Extracts a known fault code from a Rust error userdata, if any.
	read error_code: (err: any) -> string?,

	-- These work only while the engine is running a turn.
	read open_owner: (parent: number) -> (number?, string?, string?),
	read release_owner: (owner: number) -> (string?, string?),
	read create: (owner: number, kind: number) -> (number?, string?, string?),
	read create_node: (
		owner: number,
		kind: number,
		prop_ids: { number },
		prop_vals: { any },
		prop_fields: { string },
		prop_count: number,
		component: string,
		bound: number,
		child_ids: { number },
		child_count: number
	) -> (number?, string?, string?, any),
	-- The names are for messages about values that no prop could hold.
	read set: (
		id: number,
		prop: number,
		value: any,
		component: string,
		field: string
	) -> (string?, string?),
	read reset: (id: number, prop: number) -> (string?, string?),
	read bind: (id: number, events: number) -> (string?, string?),
	read place: (parent: number, id: number, before: number?) -> (string?, string?),
	-- Notes a contained failure and returns the number that finds it again.
	read report: (code: string, phase: string, message: string, safe: boolean) -> string,
	read warn: (message: string) -> (),
	-- Asks for another turn after this one.
	read request_turn: () -> (),

	-- Module dispatch, grants, tasks, and owner-bound subscriptions.
	read has_module: (name: string) -> boolean,
	read has_grant: (grant: string) -> boolean,
	read has_component: (name: string) -> boolean,
	read call_module: (
		owner: number,
		module: string,
		op: number,
		args: any,
		timeout_ms: number?,
		-- For a method: the argument that takes its handle, and the handle.
		field: string?,
		handle: any
	) -> (ModuleOutcome?, string?, string?),
	read cancel_task: (task: number) -> (),
	read close_stream: (stream: number) -> (),
	read request_stream_snapshot: (stream: number) -> (),
	-- Engine-owned scoped timers and wall-clock milliseconds.
	read schedule_timer: (
		owner: number,
		delay_ms: number,
		pause_when_detached: boolean?
	) -> (number?, string?, string?),
	read wall_ms: () -> number,
	-- While spans are measured: the clock, a span that starts now and one that ends now. Both clocks
	-- come together: time that passed, and CPU time of the engine. `site` is the span's function or
	-- its name, and `code` says why it failed. Without details there is no CPU time. `cpu_us` is needed only if it began in an earlier
	-- turn. If the turn is stopped, the engine ends what is open.
	read clock_us: () -> (number, number?),
	read start_span: (
		kind: "build" | "event" | "effect" | "task" | "subscription" | "custom",
		site: any
	) -> (number, number?),
	read span: (
		kind: "build" | "event" | "effect" | "task" | "subscription" | "custom",
		site: any,
		started_us: number,
		wait_us: number,
		code: string?,
		cpu_us: number?
	) -> (),
	-- Sets the reactive surface-root display density scale multiplier (default 1.0).
	read set_display_scale: (factor: number) -> (string?, string?),
}

local host: Host = ...

return host
