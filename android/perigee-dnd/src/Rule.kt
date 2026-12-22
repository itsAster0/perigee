package dev.perigee.dnd

/** `ruleId` is the only rule that this app may look at, change or remove. */
internal data class Saved(val ruleId: String?, val schedule: DndSchedule?)

internal interface DndStore {
    fun read(): Saved
    /** Both parts or neither. */
    fun write(saved: Saved): Boolean
}

/** The calls about a rule need `granted`. */
internal interface DndSystem {
    val granted: Boolean
    /** The user's switch, or null when the rule is gone. */
    fun enabled(id: String): Boolean?
    fun add(schedule: DndSchedule): String?
    fun update(id: String, schedule: DndSchedule, enabled: Boolean): Boolean
    fun remove(id: String)
    fun setState(id: String, active: Boolean, label: String?)
    /** Replaces the pending alarm. Null cancels it. */
    fun arm(atMs: Long?)
}

/** Keeps the rule on its stored schedule. It holds no state, so any process can pick it up. */
internal class DndRule(private val system: DndSystem, private val store: DndStore) {
    fun set(schedule: DndSchedule, nowMs: Long): Boolean {
        if (!system.granted) return false
        val before = store.read()
        val kept = before.ruleId?.let(system::enabled)
        val id = (if (kept != null) before.ruleId else system.add(schedule)) ?: return false
        val done = runCatching {
            store.write(Saved(id, schedule)) && (kept == null || system.update(id, schedule, kept))
        }
        if (done.getOrDefault(false)) {
            refresh(nowMs)
            return true
        }
        store.write(before)
        if (kept == null) system.remove(id)
        return done.getOrThrow()
    }

    /** Runs on every alarm and whenever the clock or the device state may have moved. */
    fun refresh(nowMs: Long) {
        val (id, schedule) = store.read()
        if (id == null || schedule == null || !system.granted) return
        val enabled = system.enabled(id) ?: return
        val moment = schedule.windows.at(nowMs)
        // The alarm comes first, so that a failure below can't leave the rule on for good.
        system.arm(moment.nextMs)
        if (enabled) system.setState(id, moment.active, moment.label)
    }

    fun remove(): Boolean {
        val id = store.read().ruleId
        system.arm(null)
        if (id == null || !system.granted) return store.write(Saved(id, null))
        system.remove(id)
        return store.write(Saved(null, null))
    }
}
