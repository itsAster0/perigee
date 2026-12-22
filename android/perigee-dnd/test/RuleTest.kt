package dev.perigee.dnd

import kotlin.test.*

class RuleTest {
    private data class Installed(val name: String, var enabled: Boolean = true, var active: Boolean = false, var label: String? = null)

    /** The system's side. Every rule here but `mine` belongs to someone else. */
    private class Phone : DndSystem {
        override var granted = true
        val rules = mutableMapOf("theirs" to Installed("Theirs"))
        var alarm: Long? = null
        var updates = true
        val touched = mutableSetOf<String>()

        private fun checked(id: String) = rules[id].also { check(granted); touched += id }
        override fun enabled(id: String) = checked(id)?.enabled
        override fun add(schedule: DndSchedule): String {
            check(granted)
            return "mine${rules.size}".also { rules[it] = Installed(schedule.name) }
        }
        override fun update(id: String, schedule: DndSchedule, enabled: Boolean): Boolean {
            // Android deactivates a rule when its definition changes.
            if (updates) checked(id)?.let { rules[id] = Installed(schedule.name, enabled) }
            return updates
        }
        override fun remove(id: String) { checked(id); rules.remove(id) }
        override fun setState(id: String, active: Boolean, label: String?) {
            checked(id)!!.let { it.active = active; it.label = label }
        }
        override fun arm(atMs: Long?) { alarm = atMs }
        val mine get() = rules.filterKeys { it != "theirs" }.values.singleOrNull()
    }

    private class Disk(var saved: Saved = Saved(null, null), var works: Boolean = true) : DndStore {
        override fun read() = saved
        override fun write(saved: Saved) = works.also { if (it) this.saved = saved }
    }

    private val phone = Phone()
    private val disk = Disk()
    private val rule get() = DndRule(phone, disk)
    private fun schedule(name: String, vararg windows: Pair<Long, Long>) =
        DndSchedule(name, "In class", windows.map { DndWindow(it.first, it.second, name) })

    @AfterTest fun otherRulesAreNeverTouched() {
        assertFalse("theirs" in phone.touched)
        assertEquals(Installed("Theirs"), phone.rules["theirs"])
    }

    @Test fun alarmsCarryTheRuleThroughItsSchedule() {
        assertTrue(rule.set(schedule("Classes", 10L to 20L, 15L to 30L, 50L to 60L), 0))
        assertEquals(false to 10L, phone.mine!!.active to phone.alarm)
        // Each step is a fresh process that only has the stored schedule.
        val steps = listOf(10L, 30L, 50L, 60L).map { rule.refresh(it); phone.mine!!.active to phone.alarm }
        assertEquals(listOf(true to 30L, false to 50L, true to 60L, false to null), steps)
        assertNull(phone.mine!!.label)
    }

    @Test fun aScheduleReplacesTheLastOneInTheSameRule() {
        rule.set(schedule("Classes", 10L to 20L), 15)
        assertEquals("Classes", phone.mine!!.label)
        assertTrue(rule.set(schedule("Exams", 5L to 40L), 15))
        assertEquals(Installed("Exams", enabled = true, active = true, label = "Exams") to 40L, phone.mine to phone.alarm)
        assertTrue(rule.set(schedule("Exams"), 16))
        assertEquals(false to null, phone.mine!!.active to phone.alarm)
    }

    @Test fun aRuleTheUserTurnedOffStaysOff() {
        rule.set(schedule("Classes", 10L to 20L, 30L to 40L), 0)
        phone.mine!!.enabled = false
        rule.refresh(10)
        assertEquals(Triple(false, false, 20L), Triple(phone.mine!!.enabled, phone.mine!!.active, phone.alarm))
        assertTrue(rule.set(schedule("Exams", 10L to 20L, 30L to 40L), 11))
        assertEquals(Installed("Exams", enabled = false), phone.mine)
        // Once the user turns it back on, the next change picks it up.
        phone.mine!!.enabled = true
        rule.refresh(30)
        assertTrue(phone.mine!!.active)
    }

    @Test fun aDeletedRuleReturnsOnlyWithANewSchedule() {
        rule.set(schedule("Classes", 10L to 20L), 0)
        phone.rules.remove(disk.saved.ruleId)
        rule.refresh(10)
        assertNull(phone.mine)
        assertTrue(rule.set(schedule("Classes", 10L to 20L), 11))
        assertTrue(phone.mine!!.active)
    }

    @Test fun withoutAccessEverythingIsQuiet() {
        rule.set(schedule("Classes", 10L to 20L), 0)
        val before = disk.saved
        phone.granted = false
        rule.refresh(10)
        assertFalse(phone.mine!!.active)
        assertFalse(rule.set(schedule("Exams", 5L to 40L), 10))
        assertEquals(before, disk.saved)
        assertTrue(rule.remove())
        assertNull(phone.alarm)
        // The rule may outlive the access, so its ID stays known for the next schedule.
        assertEquals(Saved(before.ruleId, null), disk.saved)
        phone.granted = true
        rule.refresh(10)
        assertFalse(phone.mine!!.active)
        assertTrue(rule.set(schedule("Exams", 5L to 40L), 10))
        assertEquals("Exams", phone.mine!!.name)
    }

    @Test fun aFailedChangeKeepsTheOldSchedule() {
        disk.works = false
        assertFalse(rule.set(schedule("Classes", 10L to 20L), 0))
        assertNull(phone.mine)
        disk.works = true
        rule.set(schedule("Classes", 10L to 20L), 0)
        val before = disk.saved
        phone.updates = false
        assertFalse(rule.set(schedule("Exams", 5L to 40L), 0))
        assertEquals(before to 10L, disk.saved to phone.alarm)
    }

    @Test fun removalLeavesNothingBehind() {
        assertTrue(rule.remove())
        rule.set(schedule("Classes", 10L to 20L), 15)
        assertTrue(rule.remove())
        assertEquals(Triple(null, null, Saved(null, null)), Triple(phone.mine, phone.alarm, disk.saved))
        rule.refresh(15)
        assertNull(phone.alarm)
    }
}
