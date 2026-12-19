package dev.perigee.spike.counter

import android.os.Bundle
import android.os.Debug
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import android.view.MotionEvent
import android.view.View
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.layout.positionInWindow
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFontFamilyResolver
import androidx.compose.ui.text.TextMeasurer
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import dev.perigee.spike.counter.ffi.*
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import kotlin.concurrent.thread
import kotlin.math.ceil

const val TAG = "PERIGEE_SPIKE"
fun check(name: String, ok: Boolean, detail: String = "") = Log.i(TAG, "${if (ok) "PASS" else "FAIL"} $name $detail").let {}
fun info(text: String) = Log.i(TAG, "INFO $text").let {}

/** Measures on whichever thread calls. One measurer per thread. */
class ComposeText(private val fonts: FontFamily.Resolver, private val density: Density, private val styles: Styles) : HostText {
    private val measurers = ThreadLocal.withInitial { TextMeasurer(fonts, density, LayoutDirection.Ltr, 0) }
    fun size(text: String, role: Int, width: Int): IntArray {
        val constraints = if (width >= 0) Constraints(maxWidth = width) else Constraints()
        if (width == -2) {
            val intrinsics = androidx.compose.ui.text.MultiParagraphIntrinsics(
                androidx.compose.ui.text.AnnotatedString(text), styles[role], emptyList(), density, fonts)
            return intArrayOf(ceil(intrinsics.minIntrinsicWidth).toInt(), 0, 0)
        }
        val l = measurers.get()!!.measure(text, styles[role], constraints = constraints)
        return intArrayOf(l.size.width, l.size.height, l.lineCount)
    }
    override fun measure(requests: ByteArray): ByteArray {
        val r = Reader(requests)
        val n = r.i32()
        if (n > r.left / 12) throw BridgeError.Failed("bad count")
        val out = ByteBuffer.allocate(n * 12).order(ByteOrder.LITTLE_ENDIAN)
        repeat(n) {
            val role = r.i32(); val width = r.i32()
            for (v in size(r.string(), role, width)) out.putInt(v)
        }
        return out.array()
    }
}

class Trip(val total: Long, val toMain: Long, val apply: Long, val toCommit: Long, val t: TurnTiming, val deliver: Long)

class MainActivity : ComponentActivity() {
    private val main = Handler(Looper.getMainLooper())
    /** Async messages pass the barrier that holds ordinary ones while a frame is pending. */
    private val delivery by lazy { if (intent.getStringExtra("order") == "sync") main else Handler.createAsync(Looper.getMainLooper()) }
    private val tree = Tree()
    private var engine: Counter? = null
    private lateinit var text: ComposeText
    private val seq = AtomicInteger()
    private var wrongs = 0
    private var buttonAt = 0f to 0f
    private val batches = AtomicInteger()
    private var stoppedWith: String? = null
    private val stopped = CountDownLatch(1)

    // The press being traced.
    @Volatile private var pressedAt = 0L
    @Volatile private var deliveredAt = 0L
    private var appliedFrom = 0L
    private var appliedAt = 0L
    private var lastTiming: TurnTiming? = null
    private var expected: String? = null
    private var seen = false
    private var done: ((Trip) -> Unit)? = null

    private val sink = object : HostSink {
        override fun deliver(batch: ByteArray, timing: TurnTiming) {
            deliveredAt = System.nanoTime()
            batches.incrementAndGet()
            delivery.post {
                appliedFrom = System.nanoTime()
                tree.apply(batch)
                engine?.ack(tree.rev)
                lastTiming = timing
                appliedAt = System.nanoTime()
            }
        }
        override fun stopped(reason: String) { stoppedWith = reason; stopped.countDown() }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val case = intent.getStringExtra("case") ?: "trip"
        if (case == "metrics") { setContent { MaterialTheme { Metrics(this) } }; return }
        if (case == "expand") { setContent { MaterialTheme { Expanding(this) } }; return }
        window.decorView.viewTreeObserver.addOnPreDrawListener {
            if (expected != null && android.os.Build.VERSION.SDK_INT >= 29)
                window.decorView.viewTreeObserver.registerFrameCommitCallback { committed() }
            true
        }
        setContent {
            MaterialTheme {
                val styles = styles(); val density = LocalDensity.current; val fonts = LocalFontFamilyResolver.current
                text = ComposeText(fonts, density, styles)
                Surface(Modifier.fillMaxSize()) {
                    Box(Modifier.safeDrawingPadding().onSizeChanged { if (engine == null && case !in setOf("text", "wire")) start(it, density) }) {
                        Render(tree.root, styles, ::press, ::drawn) { wrongs++; info("mismatch $it") }
                        Box(Modifier.onGloballyPositioned { origin = it.positionInWindow().let { p -> p.x to p.y } })
                    }
                }
            }
        }
        thread(name = "spike-driver") {
            try {
                SystemClock.sleep(1500)
                when (case) {
                    "trip" -> trip()
                    "wrap" -> wrap()
                    "stall" -> stall()
                    "text" -> textBudget()
                    "wire" -> wireBench()
                }
            } catch (t: Throwable) { Log.i(TAG, "FAIL driver $t", t) }
            info("END $case")
        }
    }

    private var origin = 0f to 0f

    private fun start(size: IntSize, density: Density) = with(density) {
        engine = Counter(
            HostEnv(size.width, size.height, density.density, density.fontScale,
                24.dp.roundToPx(), 8.dp.roundToPx(), 58.dp.roundToPx(), 40.dp.roundToPx()),
            tagged = intent.getStringExtra("order") != "schema", prefetch = intent.getStringExtra("order") == "prefetch",
            text = text, sink = sink)
    }

    private fun press(node: Node) {
        engine!!.press(node.id, node.binding, seq.incrementAndGet().toLong())
    }

    private fun drawn(node: Node, text: String) {
        if (text == expected) seen = true
    }

    private fun committed() {
        if (!seen) return
        val now = System.nanoTime()
        expected = null; seen = false
        done?.invoke(Trip(now - pressedAt, appliedFrom - deliveredAt, appliedAt - appliedFrom, now - appliedAt, lastTiming!!, deliveredAt - pressedAt))
    }

    /** A real press through the window, from inside the process. */
    private fun tap(view: View = window.decorView) {
        val r = tree.find(3).single().rect
        // The button sits inside the padded view at the origin of the safe area.
        val x = origin.first + r.center.x; val y = origin.second + r.center.y
        val t = SystemClock.uptimeMillis()
        pressedAt = System.nanoTime()
        for (action in listOf(MotionEvent.ACTION_DOWN, MotionEvent.ACTION_UP))
            finger(t, action, x, y).also { view.dispatchTouchEvent(it); it.recycle() }
    }

    private fun label(i: Int) = tree.find(2)[i].props[1] as String
    private fun <T> onMain(f: () -> T): T {
        var out: Result<T>? = null; val l = CountDownLatch(1)
        main.post { out = runCatching(f); l.countDown() }
        l.await(); return out!!.getOrThrow()
    }

    private fun trip() {
        val trips = ArrayList<Trip>()
        for (i in 1..1050) {
            val l = CountDownLatch(1)
            main.post {
                expected = "Count: $i"
                done = { trips += it; l.countDown() }
                tap()
            }
            if (!l.await(5, TimeUnit.SECONDS)) { check("trip", false, "press $i never appeared: ${onMain { label(0) }}"); return }
            SystemClock.sleep(5L + i % 17)
        }
        val warm = trips.drop(50)
        fun stat(name: String, f: (Trip) -> Long) {
            val v = warm.map(f).sorted()
            info("%-28s median %7.2f  p95 %7.2f  max %7.2f ms".format(name, v[v.size / 2] / 1e6, v[v.size * 95 / 100] / 1e6, v.last() / 1e6))
        }
        info("first press ${trips[0].total / 1000000.0} ms")
        stat("press to frame commit") { it.total }
        stat("  press to delivery") { it.deliver }
        stat("    queue wait") { it.t.queued }
        stat("    vm") { it.t.vm }
        stat("    layout, all") { it.t.layout }
        stat("      text port with jni") { it.t.measure }
        stat("    encode") { it.t.encode }
        stat("  delivery to main") { it.toMain }
        stat("  apply") { it.apply }
        stat("  apply to frame commit") { it.toCommit }
        info("text calls per press ${warm.map { it.t.measureCalls }.average()}, requests ${warm.map { it.t.measureRequests }.average()}")
        check("trip", warm.size == 1000 && wrongs == 0, "$wrongs mismatches")
        onMain { engine!!.dispose() }
        check("dispose", stopped.await(2, TimeUnit.SECONDS) && stoppedWith == "", "$stoppedWith")
    }

    private fun wrap() {
        val before = onMain { tree.find(2)[2].rect.top to tree.find(2)[1].rect.height }
        for (i in 1..23) { onMain { tap() }; SystemClock.sleep(60) }
        val after = onMain { tree.find(2)[2].rect.top to tree.find(2)[1].rect.height }
        val grew = after.second - before.second
        check("text wraps and pushes the next line", grew > 0 && after.first - before.first == grew && wrongs == 0, "$before to $after, $wrongs mismatches")
        onMain { engine!!.dispose() }
    }

    private fun stall() {
        val start = batches.get(); val refused = AtomicInteger()
        val entered = CountDownLatch(1); val left = CountDownLatch(1)
        main.post { entered.countDown(); SystemClock.sleep(2000); left.countDown() }
        entered.await()
        var sent = 0
        while (left.count > 0) { if (!engine!!.hostInput(++sent)) refused.incrementAndGet(); SystemClock.sleep(1) }
        while (!engine!!.hostInput(1_000_000)) SystemClock.sleep(1)
        val during = batches.get() - start
        SystemClock.sleep(500)
        check("stall keeps two batches at most", during <= 4, "$sent updates, $during batches, ${refused.get()} refused")
        check("stall recovers to the newest state", onMain { label(2) } == "Host update 1000000", onMain { label(2) })
        onMain { tap() }; SystemClock.sleep(200)
        check("press after a stall", onMain { label(0) } == "Count: 1")
        onMain { engine!!.dispose() }
    }

    private fun textBudget() {
        // The workload of task 1: 200 cards, two labels each, at one width.
        val json = org.json.JSONArray(assets.open("text-strings.json").bufferedReader().readText())
        val strings = List(json.length()) { json.getJSONObject(it).getString("text") }
        val texts = List(400) { "${it} ${strings[it % strings.size]}" }
        fun direct(): Long {
            val t = System.nanoTime(); texts.forEachIndexed { i, s -> text.size(s, i % 2, 900) }; return (System.nanoTime() - t) / 1000
        }
        val order = intent.getStringExtra("order")
        info("cold text, $order: ${if (order == "batched") measureBench(text, texts, 900, true) else measureBench(text, texts, 900, false)} us for 400 labels (budget 100000)")
        repeat(20) { measureBench(text, texts, 900, it % 2 == 0); direct() }
        fun median(f: () -> Long) = List(31) { f() }.sorted()[15]
        info("warm text: one by one ${median { measureBench(text, texts, 900, false) }} us, batched ${median { measureBench(text, texts, 900, true) }} us, no jni ${median { direct() }} us (budget 32000)")
        val t = System.nanoTime(); repeat(100_000) { emptyCall() }
        info("empty export call ${(System.nanoTime() - t) / 100_000} ns")
        val empty = object : HostText { override fun measure(requests: ByteArray) = ByteArray(12) }
        info("empty callback ${median { measureBench(empty, List(10_000) { "x" }, 900, false) } / 10.0} ns")
    }

    private fun wireBench() {
        for ((name, tagged) in listOf("tagged" to true, "schema" to false)) {
            val samples = wireSamples(tagged)
            fun run(): Int {
                val r = Reader(samples); var n = 0
                while (r.left > 0) decodeProps(if (tagged) 0 else 1, TEXT, Reader(r.bytes())) { _, _ -> n++ }
                return n
            }
            repeat(300) { run() }
            val before = Debug.getRuntimeStat("art.gc.bytes-allocated").toLong()
            val times = List(101) { val t = System.nanoTime(); run(); System.nanoTime() - t }.sorted()
            val allocated = (Debug.getRuntimeStat("art.gc.bytes-allocated").toLong() - before) / 101
            check("wire $name", run() == 800, "${wireBench(tagged)}; kotlin decode ${times[50] / 1e6} ms, $allocated bytes allocated")
            // Every truncated or damaged payload must throw, never crash or over-allocate.
            val one = Reader(samples).bytes()
            val cut = (0 until one.size).count { n -> runCatching { decodeProps(if (tagged) 0 else 1, TEXT, Reader(one, 0, n)) { _, _ -> } }.isFailure }
            check("wire $name rejects truncation", cut == one.size, "$cut of ${one.size}")
        }
        fun le(vararg parts: Number) = ByteBuffer.allocate(256).order(ByteOrder.LITTLE_ENDIAN).run {
            for (p in parts) when (p) { is Byte -> put(p); is Short -> putShort(p); is Int -> putInt(p); is Long -> putLong(p); else -> error("type") }
            array().copyOf(position())
        }
        val one: Short = 1; val b = { n: Int -> n.toByte() }; val h = { n: Int -> n.toShort() }
        fun head(base: Long, count: Int) = arrayOf<Number>(one, base, base + 1, b(0), count)
        val props = mapOf(
            "unknown prop" to le(one, h(99), b(2), 1), "wrong type" to le(one, h(2), b(1), b(1)),
            "bad tag" to le(one, h(2), b(9), 1), "huge length" to le(one, h(1), b(4), Int.MAX_VALUE),
            "negative length" to le(one, h(1), b(4), -1), "too many" to le(h(60000)))
        for ((name, bytes) in props) check("kotlin rejects $name",
            runCatching { decodeProps(0, TEXT, Reader(bytes)) { _, _ -> } }.exceptionOrNull() is WireException)
        val batches = mapOf(
            "protocol" to le(h(9)), "revision gap" to le(*head(5, 0)), "unknown node" to le(*head(0, 1), b(5), 77L, 1),
            "unknown op" to le(*head(0, 1), b(42)), "op count" to le(*head(0, Int.MAX_VALUE)),
            "unknown component" to le(*head(0, 2), b(1), 5L, h(999), b(2), 5L, b(0), 2, h(0)))
        for ((name, bytes) in batches) check("kotlin rejects bad $name",
            onMain { runCatching { Tree().apply(bytes) }.exceptionOrNull() } is WireException)
    }
}
