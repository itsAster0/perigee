package dev.perigee.view

import dev.perigee.api.AppState
import kotlin.test.Test
import kotlin.test.assertEquals

class ViewAppPresenceTest {
    private val presence = ViewAppPresence()
    private val seen = mutableListOf<AppState>()
    private val listener: () -> Unit = { seen += presence.state }

    @Test
    fun leaving_and_returning_changes_the_state() {
        val activity = Any()
        assertEquals(AppState.Background, presence.state)
        presence.addListener(listener)
        presence.onStarted(activity)
        presence.onStopped(activity, recreated = false)
        presence.onStarted(activity)
        assertEquals(listOf(AppState.Active, AppState.Background, AppState.Active), seen)
        presence.removeListener(listener)
        presence.onStopped(activity, recreated = false)
        assertEquals(3, seen.size)
    }

    @Test
    fun moving_between_activities_stays_active() {
        val (first, second) = Any() to Any()
        presence.onStarted(first)
        presence.addListener(listener)
        presence.onStarted(second)
        presence.onStopped(first, recreated = false)
        presence.onStarted(first)
        presence.onStopped(second, recreated = false)
        assertEquals(setOf(AppState.Active), seen.toSet())
        presence.onStopped(first, recreated = false)
        assertEquals(AppState.Background, presence.state)
    }

    @Test
    fun recreation_is_no_trip_to_the_background() {
        val (old, new) = Any() to Any()
        presence.onStarted(old)
        presence.addListener(listener)
        presence.onStopped(old, recreated = true)
        presence.onStarted(new)
        assertEquals(listOf(AppState.Active, AppState.Active), seen)
        presence.onStopped(new, recreated = false)
        assertEquals(AppState.Background, presence.state)
    }

    @Test
    fun a_stop_nobody_saw_start_changes_nothing() {
        presence.onStarted(Any())
        presence.addListener(listener)
        presence.onStopped(Any(), recreated = false)
        assertEquals(AppState.Active, presence.state)
        assertEquals(emptyList(), seen)
    }

    @Test
    fun every_resume_asks_for_a_fresh_look_at_the_settings() {
        presence.onStarted(Any())
        presence.addListener(listener)
        presence.onResumed()
        assertEquals(listOf(AppState.Active), seen)
    }
}
