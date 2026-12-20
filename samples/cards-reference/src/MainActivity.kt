package dev.perigee.cards.reference

import android.content.Intent
import android.os.Bundle
import android.os.Debug
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import android.view.MotionEvent
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue

/**
 * Commands, sent as `am start` string extra `do`:
 *   Shared with Perigee Cards: workload:edit|reorder|bulk|none   palette   font
 *   Reference-only: time:<workload>   alloc:<workload>   mounts:<n>
 * Launch extras: `workload` (shared); `host` (empty screen for in-host mounts) and `press` (`x`, `y`)
 * are reference-only.
 */
class MainActivity : ComponentActivity() {
    private val main = Handler(Looper.getMainLooper())
    private var state by mutableStateOf<CardsState?>(null)
    private lateinit var probe: Probe
    private var workload = "edit"
    private var timed = false

    private val ticker = object : Runnable {
        override fun run() {
            if (workload != "none") state?.let { update(it, workload) }
            main.postDelayed(this, 500)
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        probe = Probe(window.decorView)
        val host = intent.hasExtra("host")
        workload = intent.getStringExtra("workload") ?: "edit"
        if (!host) {
            state = CardsState(loadCards(this))
            probe.expect("usable", "palette", false, SystemClock.uptimeMillis() * 1_000_000) {
                reportFullyDrawn()
                if (intent.hasExtra("press")) press()
            }
        }
        setContent {
            state?.let { s -> CardsScreen(s, probe::drawn) }
        }
        main.postDelayed(ticker, 500)
    }

    override fun onDestroy() {
        main.removeCallbacks(ticker)
        super.onDestroy()
    }

    /** Times each update when [timed]. Taps and updates share one probe, so never time both at once. */
    private fun update(state: CardsState, workload: String) {
        val start = System.nanoTime()
        val (key, value) = state.update(workload)
        if (timed) probe.expect("update-$workload", key, value, start)
    }

    override fun dispatchTouchEvent(event: MotionEvent): Boolean {
        probe.touched(event)
        val before = state?.let { it.count to it.selected }
        return super.dispatchTouchEvent(event).also {
            // Compose runs the click inside dispatch, so the new value is known here.
            val s = state ?: return@also
            if (s.count != before?.first) probe.expectFromTouch("tap", "count", s.count)
            else if (s.selected != before.second) probe.expectFromTouch("select", "selected", s.selected)
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        val command = intent.getStringExtra("do") ?: return
        val s = state
        when (val name = command.substringBefore(':')) {
            "workload" -> { workload = command.substringAfter(':'); timed = false }
            "time" -> { workload = command.substringAfter(':'); timed = workload != "none" }
            "palette" -> s!!.let { it.dark = !it.dark; probe.expect(name, "palette", it.dark) }
            "font" -> s!!.let { it.fontScale = if (it.fontScale == 1f) 1.3f else 1f; probe.expect(name, "font", it.fontScale) }
            "alloc" -> allocations(command.substringAfter(':'))
            "mounts" -> mounts(command.substringAfter(':').toInt())
        }
        Log.i(TAG, "did $command")
    }

    /** Presses Add from inside the process, so no adb delay hides a late first input. */
    private fun press() {
        val view = window.decorView
        val x = intent.getFloatExtra("x", 0f); val y = intent.getFloatExtra("y", 0f)
        val now = SystemClock.uptimeMillis()
        for (action in listOf(MotionEvent.ACTION_DOWN, MotionEvent.ACTION_UP)) {
            MotionEvent.obtain(now, now, action, x, y, 0).also { view.dispatchTouchEvent(it); it.recycle() }
        }
        Log.i(TAG, "press count=${state?.count}")
    }

    private fun allocated() = Debug.getRuntimeStat("art.gc.bytes-allocated").toLong()

    /** Java bytes allocated per update, over 40 updates. `none` gives the cost of the measurement. */
    private fun allocations(workload: String) {
        this.workload = "none"
        val s = state!!
        val start = allocated()
        var left = 40
        main.postDelayed(object : Runnable {
            override fun run() {
                if (workload != "none") update(s, workload)
                if (--left > 0) main.postDelayed(this, 100)
                else main.postDelayed({ Log.i(TAG, "alloc-$workload ${(allocated() - start) / 40} bytes") }, 500)
            }
        }, 100)
    }

    /** Mounts and disposes the screen inside the running host. */
    private fun mounts(count: Int) {
        if (count == 0) { Log.i(TAG, "mounts done"); return }
        val start = System.nanoTime()
        val s = CardsState(loadCards(this))
        probe.expect("mount", "palette", false, start) {
            main.postDelayed({ state = null; main.postDelayed({ mounts(count - 1) }, 250) }, 250)
        }
        state = s
    }
}
