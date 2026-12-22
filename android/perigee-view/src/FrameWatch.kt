package dev.perigee.view

import android.app.Activity
import android.app.Application
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.HandlerThread
import android.view.FrameMetrics
import android.view.Window

/**
 * Measures the frames of every activity, off the main thread. The system reports only frames that
 * it drew, so a still screen costs nothing.
 *
 * [report] gets durations in microseconds and how many refreshes passed without a new frame. [save]
 * runs when an activity leaves the screen, since the process may end there. Both run on a thread of
 * this object.
 */
class FrameWatch private constructor(
    report: (IntArray, Int) -> Unit,
    private val save: () -> Unit,
) : Application.ActivityLifecycleCallbacks {
    private val thread = HandlerThread("perigee-frames").apply { start() }
    private val handler = Handler(thread.looper)
    private val batch = FrameBatch(report)
    private val flush = Runnable { batch.flush() }

    /** Each window has its own refresh rate, read where the window may be touched. */
    private inner class Listener(private val refreshNs: Long) : Window.OnFrameMetricsAvailableListener {
        override fun onFrameMetricsAvailable(window: Window, metrics: FrameMetrics, dropped: Int) {
            // Building a window always takes longer than a frame.
            if (metrics.getMetric(FrameMetrics.FIRST_DRAW_FRAME) == 1L) return
            val deadline =
                if (Build.VERSION.SDK_INT >= 31) metrics.getMetric(FrameMetrics.DEADLINE) else refreshNs
            if (batch.isEmpty) handler.postDelayed(flush, FLUSH_MS)
            batch.add(metrics.getMetric(FrameMetrics.TOTAL_DURATION), deadline, refreshNs)
            if (batch.isEmpty) handler.removeCallbacks(flush)
        }
    }

    private val listeners = java.util.IdentityHashMap<Activity, Listener>()

    override fun onActivityStarted(activity: Activity) {
        if (activity in listeners) return
        @Suppress("DEPRECATION")
        val rate = activity.windowManager.defaultDisplay.refreshRate.takeIf { it > 1f } ?: 60f
        val listener = Listener((1_000_000_000 / rate).toLong())
        listeners[activity] = listener
        activity.window.addOnFrameMetricsAvailableListener(listener, handler)
    }

    override fun onActivityStopped(activity: Activity) {
        val listener = listeners.remove(activity) ?: return
        activity.window.removeOnFrameMetricsAvailableListener(listener)
        handler.removeCallbacks(flush)
        handler.post {
            batch.flush()
            save()
        }
    }

    override fun onActivityCreated(activity: Activity, savedInstanceState: Bundle?) = Unit
    override fun onActivityResumed(activity: Activity) = Unit
    override fun onActivityPaused(activity: Activity) = Unit
    override fun onActivitySaveInstanceState(activity: Activity, outState: Bundle) = Unit
    override fun onActivityDestroyed(activity: Activity) = Unit

    companion object {
        private const val FLUSH_MS = 1_000L

        /** Call it once, in `Application.onCreate`. */
        fun follow(application: Application, report: (IntArray, Int) -> Unit, save: () -> Unit) {
            application.registerActivityLifecycleCallbacks(FrameWatch(report, save))
        }
    }
}

/** Hands over many frames at once. One thread only. */
internal class FrameBatch(private val report: (IntArray, Int) -> Unit) {
    private val durations = IntArray(SIZE)
    private var count = 0
    private var missed = 0

    val isEmpty: Boolean
        get() = count == 0

    /** A frame should be done after [deadlineNs]. From then on it holds up one refresh after another. */
    fun add(totalNs: Long, deadlineNs: Long, refreshNs: Long) {
        if (totalNs <= 0) return
        durations[count++] = (totalNs / 1_000).coerceAtMost(Int.MAX_VALUE.toLong()).toInt()
        val late = totalNs - deadlineNs
        if (late > 0 && deadlineNs > 0 && refreshNs > 0) {
            missed += ((late + refreshNs - 1) / refreshNs).coerceAtMost(MAX_MISSED).toInt()
        }
        if (count == SIZE) flush()
    }

    fun flush() {
        if (count == 0) return
        val done = durations.copyOf(count)
        val late = missed
        count = 0
        missed = 0
        report(done, late)
    }

    companion object {
        const val SIZE = 120

        /** One frame can't make the sum overflow. */
        private const val MAX_MISSED = 100_000L
    }
}
