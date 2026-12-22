package dev.perigee.view

import android.app.Activity
import android.app.Application
import android.os.Bundle
import dev.perigee.api.AppState
import java.util.IdentityHashMap

/**
 * Whether any activity of this app is on screen. Every [PerigeeViewSurface] in the process shares
 * one, so moving from one activity to another, or recreating one, is not a trip to the background.
 * Main thread only.
 */
internal class ViewAppPresence {
    private val started = IdentityHashMap<Any, Unit>()
    private var recreating = false
    private val listeners = LinkedHashSet<() -> Unit>()

    val state: AppState
        get() = if (started.isEmpty() && !recreating) AppState.Background else AppState.Active

    /** [listener] also runs on every resume: the user may have changed a setting next to the app. */
    fun addListener(listener: () -> Unit) {
        listeners += listener
    }

    fun removeListener(listener: () -> Unit) {
        listeners -= listener
    }

    fun onStarted(activity: Any) {
        recreating = false
        started[activity] = Unit
        notifyListeners()
    }

    fun onResumed() = notifyListeners()

    /** An activity that stops to be [recreated] starts again at once. */
    fun onStopped(activity: Any, recreated: Boolean) {
        if (!started.containsKey(activity)) return
        started.remove(activity)
        if (recreated) recreating = true
        notifyListeners()
    }

    private fun notifyListeners() {
        for (listener in listeners.toList()) listener()
    }

    private fun follow(application: Application) {
        application.registerActivityLifecycleCallbacks(
            object : Application.ActivityLifecycleCallbacks {
                override fun onActivityCreated(activity: Activity, savedInstanceState: Bundle?) = Unit
                override fun onActivityStarted(activity: Activity) = onStarted(activity)
                override fun onActivityResumed(activity: Activity) = onResumed()
                override fun onActivityPaused(activity: Activity) = Unit
                override fun onActivityStopped(activity: Activity) =
                    onStopped(activity, activity.isChangingConfigurations)
                override fun onActivitySaveInstanceState(activity: Activity, outState: Bundle) = Unit
                override fun onActivityDestroyed(activity: Activity) = Unit
            },
        )
    }

    companion object {
        private var shared: ViewAppPresence? = null

        /** The one for this process. It follows [application] from the first call on. */
        fun of(application: Application): ViewAppPresence =
            shared ?: ViewAppPresence().also {
                it.follow(application)
                shared = it
            }
    }
}
