--!strict
-- The only door to the engine. Rust passes its functions in, and nobody but the runtime may
-- import this. Every change answers with nothing, or with a code and a message.

export type Host = {
	-- Development builds also check for likely mistakes.
	read debug: boolean,
	-- A component's number in this build, or nil and what is wrong.
	read component: (name: string, fingerprint: string) -> (number?, string?),
	-- Where a function was written, or which line of the pack is running now.
	read where: (fn: any?) -> string?,

	-- These work only while the engine is running a turn.
	read open_owner: (parent: number) -> (number?, string?, string?),
	read release_owner: (owner: number) -> (string?, string?),
	read create: (owner: number, kind: number) -> (number?, string?, string?),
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
}

local host: Host = ...

return host
