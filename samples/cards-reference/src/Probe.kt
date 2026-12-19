package dev.perigee.cards.reference

import android.os.Build
import android.util.Log
import android.view.MotionEvent
import android.view.View

const val TAG = "PERIGEE_BENCH"

/**
 * Times a change from its cause to the frame that shows it. The end is the commit callback of the
 * first frame that drew the expected value: a draw-only proxy, not the panel's present time.
 */
class Probe(private val view: View) {
    private class Pending(val name: String, val key: String, val value: Any?, val start: Long, val done: () -> Unit) {
        var drawn = false
    }
    private var pending: Pending? = null
    private var touchUp = 0L

    init {
        // A commit callback belongs to the frame being drawn only if registered before the draw.
        view.viewTreeObserver.addOnPreDrawListener {
            pending?.let { p ->
                val committed = Runnable { finish(p) }
                if (Build.VERSION.SDK_INT >= 29) view.viewTreeObserver.registerFrameCommitCallback(committed)
                else view.post(committed)
            }
            true
        }
    }

    fun touched(event: MotionEvent) {
        if (event.actionMasked == MotionEvent.ACTION_UP) touchUp = event.eventTime * 1_000_000
    }

    /** Expects [key] to be drawn with [value]. [start] defaults to now, on the uptime clock. */
    fun expect(name: String, key: String, value: Any?, start: Long = System.nanoTime(), done: () -> Unit = {}) {
        pending?.let { Log.i(TAG, "missed ${it.name}") }
        pending = Pending(name, key, value, start, done)
    }

    fun expectFromTouch(name: String, key: String, value: Any?) = expect(name, key, value, touchUp)

    fun drawn(key: String, value: Any?) {
        pending?.let { if (it.key == key && it.value == value) it.drawn = true }
    }

    private fun finish(p: Pending) {
        if (p !== pending || !p.drawn) return
        pending = null
        Log.i(TAG, "${p.name} ${(System.nanoTime() - p.start) / 1000} us")
        p.done()
    }
}
