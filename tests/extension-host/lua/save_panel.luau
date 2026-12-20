--!strict
-- Pure save-panel reducer and shared retry budget for deterministic replay.

local ui = require("@perigee/std")

export type SaveOutcome = "not_sent" | "rejected" | "confirmed" | "unknown"
export type RetryReason = "reconnect" | "renewal" | "route_fallback"

export type PanelState =
	{ read kind: "idle", read saved: boolean }
	| { read kind: "saving", read op: string, read id: number, read expected: number, read payload: string }
	| { read kind: "failed", read id: number, read code: string, read outcome: "not_sent" | "rejected" }
	| { read kind: "unknown", read op: string, read id: number, read expected: number, read checking: boolean }

export type PanelEvent =
	{ read kind: "save", read id: number, read version: number, read payload: string, read op: string }
	| { read kind: "result", read op: string, read outcome: SaveOutcome, read code: string? }
	| { read kind: "check_status" }
	| { read kind: "reconcile", read op: string, read status: "confirmed" | "not_found", read authoritative: boolean }

export type Command =
	{
		read kind: "submit",
		read id: number,
		read expected: number,
		read payload: string,
		read op: string,
	}
	| { read kind: "check_status", read id: number, read op: string }

export type CommandRunner = (command: Command, dispatch: (event: PanelEvent) -> ()) -> ()

export type SavePanel = {
	read state: () -> PanelState,
	read status: () -> string,
	read saved: () -> boolean,
	read can_check_status: () -> boolean,
	read pending_op: () -> string?,
	read save: (id: number, version: number, payload: string) -> (),
	read check_status: () -> (),
	read dispatch: (event: PanelEvent) -> (),
}

export type RetryBudget = {
	read consume: (reason: RetryReason) -> boolean,
	read remaining: () -> number,
	read used: () -> number,
	read history: () -> { RetryReason },
	read reset: () -> (),
}

local function initial_state(): PanelState
	return table.freeze({ kind = "idle" :: "idle", saved = false })
end

local function update(panel: PanelState, event: PanelEvent): (PanelState, Command?)
	if event.kind == "save" then
		if panel.kind == "idle" or panel.kind == "failed" then
			local next_state: PanelState = table.freeze({
				kind = "saving" :: "saving",
				op = event.op,
				id = event.id,
				expected = event.version,
				payload = event.payload,
			})
			local cmd: Command = table.freeze({
				kind = "submit" :: "submit",
				id = event.id,
				expected = event.version,
				payload = event.payload,
				op = event.op,
			})
			return next_state, cmd
		end
		return panel, nil
	end

	if event.kind == "result" then
		if panel.kind == "saving" or panel.kind == "unknown" then
			if event.op ~= panel.op then
				return panel, nil
			end
			if event.outcome == "confirmed" then
				return table.freeze({ kind = "idle" :: "idle", saved = true }), nil
			end
			if event.outcome == "not_sent" then
				return table.freeze({
					kind = "failed" :: "failed",
					id = panel.id,
					code = event.code or "unavailable",
					outcome = "not_sent" :: "not_sent",
				}),
					nil
			end
			if event.outcome == "rejected" then
				return table.freeze({
					kind = "failed" :: "failed",
					id = panel.id,
					code = event.code or "denied",
					outcome = "rejected" :: "rejected",
				}),
					nil
			end
			return table.freeze({
				kind = "unknown" :: "unknown",
				op = panel.op,
				id = panel.id,
				expected = panel.expected,
				checking = false,
			}),
				nil
		end
		return panel, nil
	end

	if event.kind == "check_status" then
		if panel.kind == "unknown" then
			if panel.checking then
				return panel, nil
			end
			local next_state: PanelState = table.freeze({
				kind = "unknown" :: "unknown",
				op = panel.op,
				id = panel.id,
				expected = panel.expected,
				checking = true,
			})
			local cmd: Command = table.freeze({
				kind = "check_status" :: "check_status",
				id = panel.id,
				op = panel.op,
			})
			return next_state, cmd
		end
		return panel, nil
	end

	if event.kind == "reconcile" then
		if panel.kind == "unknown" then
			if event.op ~= panel.op then
				return panel, nil
			end
			if event.status == "confirmed" then
				return table.freeze({ kind = "idle" :: "idle", saved = true }), nil
			end
			-- A stale read cannot prove non-submission: stay unknown until an authoritative read.
			if event.authoritative then
				return table.freeze({
					kind = "failed" :: "failed",
					id = panel.id,
					code = "not_found",
					outcome = "not_sent" :: "not_sent",
				}),
					nil
			end
			return table.freeze({
				kind = "unknown" :: "unknown",
				op = panel.op,
				id = panel.id,
				expected = panel.expected,
				checking = false,
			}),
				nil
		end
		return panel, nil
	end

	return panel, nil
end

local function new_save_panel(run: CommandRunner, next_id: () -> string): SavePanel
	local panel, set_panel = ui.signal(initial_state())

	local function dispatch(event: PanelEvent)
		local next_state, command = update(ui.untrack(panel), event)
		set_panel(next_state)
		if command then
			run(command, dispatch)
		end
	end

	return table.freeze({
		state = panel,
		status = function(): string
			local current = panel()
			if current.kind == "idle" then
				return if current.saved then "confirmed" else "idle"
			end
			if current.kind == "failed" then
				return current.outcome
			end
			return current.kind
		end,
		saved = function(): boolean
			local current = panel()
			return current.kind == "idle" and current.saved
		end,
		can_check_status = function(): boolean
			local current = panel()
			return current.kind == "unknown" and not current.checking
		end,
		pending_op = function(): string?
			local current = panel()
			if current.kind == "saving" or current.kind == "unknown" then
				return current.op
			end
			return nil
		end,
		save = function(id: number, version: number, payload: string)
			dispatch({
				kind = "save",
				id = id,
				version = version,
				payload = payload,
				op = next_id(),
			})
		end,
		check_status = function()
			dispatch({ kind = "check_status" })
		end,
		dispatch = dispatch,
	})
end

-- One shared retry budget across reconnect, renewal and route fallback.
local function new_retry_budget(max_attempts: number, window_ms: number, now_ms: () -> number): RetryBudget
	local timestamps: { number } = {}
	local log: { RetryReason } = {}

	local function prune(now: number)
		local kept: { number } = {}
		for _, at in timestamps do
			if now - at < window_ms then
				table.insert(kept, at)
			end
		end
		timestamps = kept
	end

	return table.freeze({
		consume = function(reason: RetryReason): boolean
			local now = now_ms()
			prune(now)
			if #timestamps >= max_attempts then
				return false
			end
			table.insert(timestamps, now)
			table.insert(log, reason)
			return true
		end,
		remaining = function(): number
			prune(now_ms())
			local left = max_attempts - #timestamps
			return if left > 0 then left else 0
		end,
		used = function(): number
			prune(now_ms())
			return #timestamps
		end,
		history = function(): { RetryReason }
			return table.clone(log)
		end,
		reset = function()
			timestamps = {}
			log = {}
		end,
	})
end

return table.freeze({
	initial_state = initial_state,
	update = update,
	new_save_panel = new_save_panel,
	new_retry_budget = new_retry_budget,
})
