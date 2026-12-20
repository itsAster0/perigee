--!strict
-- Shared plain-data types for the Course & Attendance Tracker screens.

export type TrackerInput = {
	read account: string?,
	read offline: boolean?,
	read grant_rev: number?,
}

export type Course = {
	read id: string,
	read code: string,
	read title: string,
	read attended: number,
	read held: number,
	read percent: number,
	read note: string,
	read version: number,
}

export type CoursesSnapshot = {
	read query_gen: number,
	read account: string,
	read status: "ready" | "stale" | "offline",
	read total_courses: number,
	read below_target: number,
	read courses: { Course },
}

export type WriteState = {
	read op_id: string,
	read course_id: string,
	read outcome: "pending" | "confirmed" | "rejected" | "unknown" | "not_sent",
	read message: string,
}

export type OverviewProps = {
	read account: () -> string,
	read has_read: () -> boolean,
	read snapshot: () -> CoursesSnapshot?,
	read search_query: () -> string,
	read search_seq: () -> number,
	read on_search_change: (text: string, seq: number) -> (),
	read below_only: () -> boolean,
	read on_below_only_change: (checked: boolean) -> (),
	read refreshing: () -> boolean,
	read status_banner: () -> string,
	read on_refresh: () -> (),
	read on_select_course: (course_id: string) -> (),
}

export type DetailProps = {
	read course: () -> Course?,
	read can_write: () -> boolean,
	read write_state: () -> WriteState?,
	read on_mark_attended: (course_id: string) -> (),
	read on_mark_missed: (course_id: string) -> (),
	read on_reconcile: (op_id: string) -> (),
	read on_edit_note: (course: Course) -> (),
	read on_back: () -> (),
}

export type AccountProps = {
	read account: () -> string,
	read has_read: () -> boolean,
	read has_write: () -> boolean,
	read sync_status: () -> string,
	read simulate_offline: () -> boolean,
	read on_toggle_offline: (checked: boolean) -> (),
	read on_refresh: () -> (),
}

return table.freeze({
	TARGET_PERCENT = 75,
})
