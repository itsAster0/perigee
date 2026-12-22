package dev.perigee.notifications

import kotlin.test.*

class EventLogTest {
    private class Disk(var saved: List<ActionEvent> = emptyList(), var works: Boolean = true) : EventStore {
        override fun read() = saved
        override fun write(events: List<ActionEvent>) = works.also { if (it) saved = events }
    }

    private fun event(at: Int) = ActionEvent("one", "pause", mapOf("at" to "$at"), at.toLong())

    @Test fun pressesOutliveTheProcessAndDrainOnce() {
        val disk = Disk()
        EventLog().press(disk, event(1))
        assertTrue(EventLog().press(disk, event(2)))
        val restarted = EventLog()
        assertEquals(listOf(event(1), event(2)), restarted.drain(disk))
        assertEquals(emptyList(), restarted.drain(disk))
    }

    @Test fun aFailedClearHandsOutNothing() {
        val disk = Disk(listOf(event(1)), works = false)
        assertFails { EventLog().drain(disk) }
        assertFalse(EventLog().press(disk, event(2)))
        disk.works = true
        assertEquals(listOf(event(1)), EventLog().drain(disk))
    }

    @Test fun theOldestPressMakesRoom() {
        val disk = Disk()
        val log = EventLog()
        repeat(MAX_EVENTS + 3) { log.press(disk, event(it)) }
        assertEquals(MAX_EVENTS, disk.saved.size)
        assertEquals(event(3), disk.saved.first())
    }

    @Test fun aListenerHearsWaitingAndNewPresses() {
        val disk = Disk()
        val log = EventLog()
        val heard = mutableListOf<Int>()
        log.press(disk, event(1))
        log.watch(disk, heard::add)
        log.press(disk, event(2))
        log.drain(disk)
        log.press(disk, event(3))
        assertEquals(listOf(1, 2, 1), heard)
    }
}
