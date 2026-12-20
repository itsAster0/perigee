package dev.perigee.cards

import android.os.Build
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.view.MotionEvent
import android.view.View

const val TAG = "PERIGEE_BENCH"

/**
 * Times a change from its cause to the frame that shows it. The end is the commit callback of the
 * first frame that drew the expected state: a draw-only proxy, not the panel's present time.
 */
class Probe(private val view: View) {
    private class Pending(
        val name: String,
        val start: Long,
        val beforeDraw: () -> Boolean,
        val afterDraw: () -> Boolean,
        val done: () -> Unit,
    )

    private var pending: Pending? = null
    private var touchUp = 0L
    private val main = Handler.createAsync(Looper.getMainLooper())

    val pendingName: String? get() = pending?.name

    init {
        // A commit callback belongs to the frame being drawn only if registered before the draw.
        view.viewTreeObserver.addOnPreDrawListener {
            pending?.let { p ->
                if (p.beforeDraw()) {
                    val committed = Runnable { committed(p) }
                    if (Build.VERSION.SDK_INT >= 29) view.viewTreeObserver.registerFrameCommitCallback(committed)
                    else view.post { view.post(committed) }
                }
            }
            true
        }
    }

    fun touched(event: MotionEvent) {
        if (event.actionMasked == MotionEvent.ACTION_UP) touchUp = event.eventTime * 1_000_000
    }

    /**
     * Expects a frame where [beforeDraw] holds when the draw pass starts and [afterDraw] holds when
     * the frame commits. [start] defaults to now, on the uptime clock.
     */
    fun expect(
        name: String,
        start: Long = System.nanoTime(),
        beforeDraw: () -> Boolean = { true },
        afterDraw: () -> Boolean = { true },
        done: () -> Unit = {},
    ) {
        pending?.let { Log.i(TAG, "missed ${it.name}") }
        pending = Pending(name, start, beforeDraw, afterDraw, done)
    }

    fun expectFromTouch(
        name: String,
        beforeDraw: () -> Boolean,
        afterDraw: () -> Boolean = { true },
        done: () -> Unit = {},
    ) = expect(name, touchUp, beforeDraw, afterDraw, done)

    fun clear() {
        pending = null
    }

    /**
     * The commit callback jumps the main queue, ahead of what the draw itself posted, such as the
     * renderer's note that a revision was drawn. So look again behind it, with this frame's time.
     */
    private fun committed(p: Pending) {
        val at = System.nanoTime()
        if (!finish(p, at)) main.post { finish(p, at) }
    }

    private fun finish(p: Pending, at: Long): Boolean {
        if (p !== pending || !p.afterDraw()) return false
        pending = null
        Log.i(TAG, "${p.name} ${(at - p.start) / 1000} us")
        p.done()
        return true
    }
}
