package dev.perigee.notifications

/** One look of a notification. It is on screen from [fromMs] until just before [endMs]. */
data class NoticeFrame(val fromMs: Long, val endMs: Long, val notice: Notice)

/** The frame that an ID showed last. It stays known after the user dismissed it. */
internal data class Drawn(val fromMs: Long, val sinceMs: Long, val row: Row)

internal data class FrameGroup(
    val frames: List<NoticeFrame>,
    /** 0 never redraws. */
    val redrawEveryMs: Long,
    val target: String,
    /** A resource name, because an update of the app may change the number. */
    val icon: String,
    val drawn: Map<String, Drawn> = emptyMap(),
)

/** What frames need from the device. The key of a notification is `group/id`. */
internal interface FrameDevice {
    val enabled: Boolean
    fun load(): Map<String, FrameGroup>
    fun save(groups: Map<String, FrameGroup>): Boolean
    /** When each group needs to be looked at again. */
    fun wakes(): Map<String, Long>
    /** Keeps [wakes] and sets one alarm for the earliest, or none. */
    fun arm(wakes: Map<String, Long>)
    fun onScreen(): Set<String>
    fun icon(name: String): Int
    fun show(row: Row, nowMs: Long)
    fun hide(key: String)
    /** Hands a new token to a notification that stays. */
    fun refresh(row: Row)
}

internal const val MAX_GROUPS = 16

internal enum class Cause { Scheduled, Alarm, Restart }

/** What to do for one group now. Without [wakeMs] no frames are left. */
internal class FramePlan(val group: FrameGroup, val hide: Set<String>, val show: List<Row>, val wakeMs: Long?)

/** Depends on its arguments only, so it doesn't matter why or how late it runs. */
internal fun FrameGroup.plan(
    name: String, nowMs: Long, cause: Cause, enabled: Boolean, onScreen: Set<String>, icon: Int, fresh: () -> String,
): FramePlan {
    val left = frames.filter { it.endMs > nowMs }
    val current = mutableMapOf<String, NoticeFrame>()
    // Of two frames with one ID, the later start wins.
    if (enabled) left.filter { it.fromMs <= nowMs }.sortedBy { it.fromMs }.associateByTo(current) { it.notice.id }
    val shown = onScreen.filter { it.startsWith("$name/") }.mapTo(mutableSetOf()) { it.substringAfter('/') }
    val show = mutableListOf<Row>()
    var moving = false
    val drawn = current.mapValues { (id, frame) ->
        val notice = frame.notice
        val old = drawn[id]
        val same = old?.takeIf { it.fromMs == frame.fromMs && cause != Cause.Scheduled }
        // Dismissed, tapped or timed out: a redraw must not bring it back. A restart clears the screen.
        if (same != null && cause == Cause.Alarm && id !in shown) return@mapValues same
        val timed = notice.progress?.timed == true
        if (timed && nowMs < notice.progress.toMs) moving = true
        if (same != null && cause == Cause.Alarm && !timed) return@mapValues same
        val sinceMs = same?.sinceMs?.takeIf { id in shown } ?: nowMs
        val row = Row(tokenFor(old?.row?.takeIf { it.token.isNotEmpty() }, notice, fresh), notice, target, icon, name)
        show += row.copy(notice = notice.copy(
            onlyAlertOnce = notice.onlyAlertOnce || id in shown,
            // Android starts the timeout again with each draw.
            timeoutMs = if (notice.timeoutMs == 0L) 0 else (sinceMs + notice.timeoutMs - nowMs).coerceIn(1, notice.timeoutMs),
        ))
        Drawn(frame.fromMs, sinceMs, row)
    }
    val wakes = left.map { if (it.fromMs > nowMs) it.fromMs else it.endMs } +
        listOfNotNull((nowMs + redrawEveryMs).takeIf { moving && redrawEveryMs > 0 })
    return FramePlan(copy(frames = left, drawn = drawn), this.drawn.keys + shown - current.keys, show, wakes.minOrNull())
}

/** Runs without an engine. Callers hold the lock of this package. */
internal class Frames(private val device: FrameDevice, private val fresh: () -> String) {
    /** Returns false if the set isn't stored, or if nothing may show for now. */
    fun schedule(name: String, group: FrameGroup, nowMs: Long): Boolean {
        val groups = device.load()
        if (name !in groups && groups.size >= MAX_GROUPS) return false
        val next = group.copy(drawn = groups[name]?.drawn.orEmpty())
        return update(groups, mapOf(name to next), nowMs, Cause.Scheduled) && device.enabled
    }

    fun clear(name: String, nowMs: Long): Boolean {
        val groups = device.load()
        val empty = groups[name]?.copy(frames = emptyList()) ?: FrameGroup(emptyList(), 0, "", "")
        return update(groups, mapOf(name to empty), nowMs, Cause.Scheduled)
    }

    /** After an alarm. */
    fun wake(nowMs: Long) {
        val groups = device.load()
        val wakes = device.wakes()
        update(groups, groups.filterKeys { (wakes[it] ?: nowMs) <= nowMs }, nowMs, Cause.Alarm)
    }

    /** After a change of the clock. */
    fun recheck(nowMs: Long) = device.load().let { update(it, it, nowMs, Cause.Alarm) }

    /** After a reboot or an update of the app, which clear the screen. */
    fun restart(nowMs: Long) = device.load().let { update(it, it, nowMs, Cause.Restart) }

    fun open(key: String, token: String, action: String?): Opened? {
        val (name, id) = key.split('/').takeIf { it.size == 2 } ?: return null
        val groups = device.load()
        val group = groups[name] ?: return null
        val drawn = group.drawn[id] ?: return null
        val opened = drawn.row.open(token, action, fresh) ?: return null
        val row = opened.next ?: drawn.row.copy(token = "")
        device.save(groups + (name to group.copy(drawn = group.drawn + (id to drawn.copy(row = row)))))
        if (opened.next == null) device.hide(key) else device.refresh(row)
        return opened
    }

    private fun update(groups: Map<String, FrameGroup>, due: Map<String, FrameGroup>, nowMs: Long, cause: Cause): Boolean {
        val enabled = device.enabled
        val onScreen = device.onScreen()
        val plans = due.mapValues { (name, group) ->
            group.plan(name, nowMs, cause, enabled, onScreen, device.icon(group.icon), fresh)
        }
        val (kept, gone) = plans.entries.partition { it.value.wakeMs != null }
        val next = groups - gone.map { it.key }.toSet() + kept.associate { it.key to it.value.group }
        // A wake goes on without storage. Its worst case is a tap that does nothing.
        if (next != groups && !device.save(next) && cause == Cause.Scheduled) return false
        // The alarm comes first, so that a failure below can't end the chain.
        device.arm(device.wakes().filterKeys { it in next } - due.keys + kept.associate { it.key to it.value.wakeMs!! })
        for ((name, plan) in plans) {
            plan.hide.forEach { device.hide("$name/$it") }
            plan.show.forEach { device.show(it, nowMs) }
        }
        return true
    }
}
