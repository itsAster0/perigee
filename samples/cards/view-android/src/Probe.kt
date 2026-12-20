package dev.perigee.cards.view

import android.os.Build
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.view.MotionEvent
import android.view.View
import android.view.ViewTreeObserver

const val BENCH_TAG = "PERIGEE_BENCH"

/**
 * Times a change from its cause to the frame that shows it. The end is the commit callback of the
 * first frame that drew the expected state: a draw-only proxy, not the panel's present time.
 * Registers its pre-draw listener only while an expectation is pending to avoid idle frame churn.
 */
class Probe(private val view: View) {
    private class Pending(
        val name: String,
        val start: Long,
        val beforeDraw: () -> Boolean,
        val afterDraw: () -> Boolean,
        val done: () -> Unit,
        var commitRegistered: Boolean = false,
    )

    private var pending: Pending? = null
    private var listening: Boolean = false
    private var touchUp = 0L
    private val main = Handler.createAsync(Looper.getMainLooper())

    val pendingName: String? get() = pending?.name

    private val preDrawListener = ViewTreeObserver.OnPreDrawListener {
        val p = pending
        if (p == null) {
            detachListener()
            return@OnPreDrawListener true
        }
        if (!p.commitRegistered && p.beforeDraw()) {
            p.commitRegistered = true
            val committed = Runnable { committed(p) }
            if (Build.VERSION.SDK_INT >= 29) view.viewTreeObserver.registerFrameCommitCallback(committed)
            else view.post { view.post(committed) }
        }
        true
    }

    private fun attachListener() {
        if (listening) return
        val observer = view.viewTreeObserver
        if (observer.isAlive) {
            observer.addOnPreDrawListener(preDrawListener)
            listening = true
        }
    }

    private fun detachListener() {
        if (!listening) return
        listening = false
        val observer = view.viewTreeObserver
        if (observer.isAlive) {
            observer.removeOnPreDrawListener(preDrawListener)
        }
    }

    fun touched(event: MotionEvent) {
        if (event.actionMasked == MotionEvent.ACTION_UP) touchUp = event.eventTime * 1_000_000
    }

    fun expect(
        name: String,
        start: Long = System.nanoTime(),
        beforeDraw: () -> Boolean = { true },
        afterDraw: () -> Boolean = { true },
        done: () -> Unit = {},
    ) {
        pending?.let { Log.i(BENCH_TAG, "missed ${it.name}") }
        pending = Pending(name, start, beforeDraw, afterDraw, done)
        attachListener()
    }

    fun expectFromTouch(
        name: String,
        beforeDraw: () -> Boolean,
        afterDraw: () -> Boolean = { true },
        done: () -> Unit = {},
    ) = expect(name, touchUp, beforeDraw, afterDraw, done)

    fun clear() {
        pending = null
        detachListener()
    }

    private fun committed(p: Pending) {
        val at = System.nanoTime()
        if (!finish(p, at)) {
            main.post {
                if (!finish(p, at) && p === pending) {
                    p.commitRegistered = false
                }
            }
        }
    }

    private fun finish(p: Pending, at: Long): Boolean {
        if (p !== pending || !p.afterDraw()) return false
        pending = null
        detachListener()
        Log.i(BENCH_TAG, "${p.name} ${(at - p.start) / 1000} us")
        p.done()
        return true
    }
}
