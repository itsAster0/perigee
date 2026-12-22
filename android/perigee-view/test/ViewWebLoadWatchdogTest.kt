package dev.perigee.view

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

class ViewWebLoadWatchdogTest {
    private var timer: Long? = null
    private var arms = 0
    private val stalls = mutableListOf<String>()
    private val dog = WebLoadWatchdog(
        arm = {
            timer = it
            arms++
        },
        disarm = { timer = null },
        onStall = { stalls += it },
    )

    private fun expire() {
        assertEquals(dog.timeoutMs.toLong(), timer, "a timer must be running")
        timer = null
        dog.fire()
    }

    @Test
    fun aStalledLoadReportsOnce() {
        dog.pageStarted(A)
        assertEquals(15_000L, timer)
        expire()
        dog.progress(50)
        dog.fire()
        assertNull(timer)
        assertEquals(listOf(A), stalls)

        dog.pageStarted(B)
        expire()
        assertEquals(listOf(A, B), stalls)
    }

    @Test
    fun onlyAdvancingProgressRestartsTheTimer() {
        dog.pageStarted(A)
        dog.progress(10)
        assertEquals(2, arms)
        dog.progress(10)
        dog.progress(5)
        assertEquals(2, arms)
        dog.progress(11)
        assertEquals(3, arms)
        dog.progress(100)
        assertNull(timer)
        assertEquals(emptyList(), stalls)
    }

    @Test
    fun everyEndingStopsTheTimer() {
        for (end in listOf({ dog.finished(A) }, dog::failed, dog::stop, { dog.timeoutMs = 0 })) {
            dog.timeoutMs = 15_000
            dog.pageStarted(A)
            end()
            assertNull(timer)
            dog.progress(20)
            dog.fire()
            assertNull(timer)
        }
        assertEquals(emptyList(), stalls)
    }

    @Test
    fun aNewTimeoutAppliesToTheRunningLoadAndZeroNeverStarts() {
        dog.pageStarted(A)
        dog.timeoutMs = 3_000
        assertEquals(3_000L, timer)
        dog.timeoutMs = 0
        dog.requested(B)
        dog.pageStarted(B)
        assertNull(timer)
        dog.timeoutMs = 3_000
        assertNull(timer, "a load that started unwatched stays unwatched")
    }

    @Test
    fun aServerThatNeverAnswersIsReportedBeforeThePageStarts() {
        dog.requested(A)
        dog.progress(10)
        dog.progress(100) // From the load before.
        expire()
        assertEquals(listOf(A), stalls)

        // The answer comes after the report. It is still the same load.
        dog.pageStarted(A)
        assertNull(timer)
        dog.pageStarted(B)
        expire()
        assertEquals(listOf(A, B), stalls)
    }

    @Test
    fun aRetryOutlivesTheEndOfTheLoadThatItReplaced() {
        dog.requested("$A/")
        expire()
        dog.requested(A)
        dog.finished("$A/") // WebView ends the replaced load late.
        expire()
        assertEquals(listOf("$A/", A), stalls)

        dog.requested(B)
        dog.finished(A)
        dog.finished(B)
        assertNull(timer)
    }

    private companion object {
        const val A = "https://a.test"
        const val B = "https://b.test"
    }
}
