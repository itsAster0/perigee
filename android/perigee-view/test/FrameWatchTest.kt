package dev.perigee.view

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

class FrameWatchTest {
    private val seen = mutableListOf<Pair<List<Int>, Int>>()
    private val batch = FrameBatch { durations, missed -> seen += durations.toList() to missed }
    private val refresh = 10_000_000L

    @Test
    fun a_late_frame_counts_the_refreshes_it_held_up() {
        batch.add(8_000_000, 12_000_000, refresh)
        batch.add(12_000_000, 12_000_000, refresh)
        batch.add(12_000_001, 12_000_000, refresh)
        batch.add(42_000_000, 12_000_000, refresh)
        batch.flush()
        assertEquals(listOf(listOf(8_000, 12_000, 12_000, 42_000) to 4), seen)
        batch.flush()
        assertEquals(1, seen.size)
    }

    @Test
    fun a_full_batch_reports_itself() {
        repeat(FrameBatch.SIZE + 1) { batch.add(1_000_000, refresh, refresh) }
        assertEquals(listOf(FrameBatch.SIZE), seen.map { it.first.size })
        batch.flush()
        assertEquals(1, seen.last().first.size)
        assertTrue(batch.isEmpty)
    }

    @Test
    fun a_frame_without_numbers_changes_nothing() {
        batch.add(0, refresh, refresh)
        batch.add(-1, refresh, refresh)
        assertTrue(batch.isEmpty)
        batch.add(Long.MAX_VALUE, refresh, refresh)
        batch.add(50_000_000, 0, refresh)
        batch.flush()
        assertEquals(listOf(Int.MAX_VALUE, 50_000), seen.single().first)
        assertEquals(100_000, seen.single().second)
    }
}
