package dev.perigee.background

import kotlin.test.*

class JobsTest {
    @Test fun stopDoesNotReleaseTheRunningSlot() {
        val runs = Runs()
        val first = assertNotNull(runs.begin(7))
        assertNull(runs.begin(7))
        runs.stop(7)
        assertTrue(first.stopped)
        assertNull(runs.begin(7))
        runs.end(7, first)
        val next = assertNotNull(runs.begin(7))
        runs.end(7, first)
        assertNull(runs.begin(7))
        assertFalse(next.stopped)
    }

    @Test fun aWakeDuringARunFollowsIt() {
        val runs = Runs()
        fun wake(input: String) = Wake(Job("push", "push", input, true, 0, 0), "hash")
        assertFalse(runs.follow(1, wake("early")))
        val run = assertNotNull(runs.begin(1))
        assertTrue(runs.follow(1, wake("one")))
        assertTrue(runs.follow(1, wake("two")))
        assertFalse(run.stopped)
        // The latest one covers those before it.
        assertEquals("two", runs.end(1, run)?.job?.input)
        assertFalse(runs.follow(1, wake("late")))
        assertNull(runs.end(1, assertNotNull(runs.begin(1))))
    }
}
