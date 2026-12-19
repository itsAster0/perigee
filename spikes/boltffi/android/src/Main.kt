package dev.perigee.spike.boltffi

import android.app.Activity
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import dev.perigee.spike.ffi.*
import java.lang.ref.WeakReference
import java.util.Collections
import java.util.concurrent.ArrayBlockingQueue
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicLong
import java.util.concurrent.locks.ReentrantReadWriteLock
import kotlin.concurrent.read
import kotlin.concurrent.thread
import kotlin.concurrent.write

private const val TAG = "PERIGEE_SPIKE"
private val main = Handler(Looper.getMainLooper())

private fun check(name: String, ok: Boolean, detail: String = "") {
    Log.i(TAG, "${if (ok) "PASS" else "FAIL"} $name $detail")
}

private class UndeclaredFailure : RuntimeException("kotlin broke")
private class HostileFailure : RuntimeException() {
    override fun toString(): String = throw IllegalStateException("toString broke too")
}

/** Echoes its input so a mixed-up reply shows, and fails on request. */
private class Measurer : TextPort {
    val calls = AtomicInteger()
    val threads: MutableSet<String> = Collections.synchronizedSet(HashSet())
    val lastAt = AtomicLong()
    val maxGapNanos = AtomicLong()
    override fun measure(text: String, maxWidth: Float): TextSize {
        val now = System.nanoTime()
        val last = lastAt.getAndSet(now)
        if (last != 0L) maxGapNanos.accumulateAndGet(now - last) { a, b -> maxOf(a, b) }
        calls.incrementAndGet()
        val t = Thread.currentThread()
        threads += "${t.name}#${t.id} daemon=${t.isDaemon} looper=${Looper.myLooper() != null}"
        when (text) {
            "declared" -> throw MeasureError.Rejected("no font")
            "undeclared" -> throw UndeclaredFailure()
            "hostile" -> throw HostileFailure()
            "oom" -> throw OutOfMemoryError("synthetic")
            "overflow" -> return recurse(0)
        }
        return TextSize(maxWidth, text.length.toFloat())
    }
    private fun recurse(n: Int): TextSize {
        val deeper = recurse(n + 1)
        return TextSize(deeper.width + n, deeper.height)
    }
}

private class Sink(private val throwing: Boolean = false) : BatchSink {
    val delivered = AtomicInteger()
    val onMain = ArrayList<Int>()
    val badBytes = AtomicInteger()
    val threads: MutableSet<String> = Collections.synchronizedSet(HashSet())
    val wrongMainThread = AtomicInteger()
    val reports = ArrayBlockingQueue<RunReport>(8)
    override fun deliver(sequence: UInt, batch: ByteArray) {
        delivered.incrementAndGet()
        threads += "${Thread.currentThread().name}#${Thread.currentThread().id}"
        if (throwing) throw UndeclaredFailure()
        main.post {
            if (Looper.myLooper() != Looper.getMainLooper()) wrongMainThread.incrementAndGet()
            val n = sequence.toInt()
            if (batch.size != 256 || batch[4] != (n % 251).toByte()) badBytes.incrementAndGet()
            onMain += n
        }
    }
    override fun finished(report: RunReport) {
        reports.put(report)
    }
    fun await(): RunReport = reports.poll(60, TimeUnit.SECONDS) ?: error("no report in 60 s")
}

private fun drainMain() = CountDownLatch(1).also { l -> main.post { l.countDown() } }.await()

/** Deep enough that R8 has something to rename, with an uncaught failure at the end. */
private fun syntheticKotlinFault(depth: Int): Int {
    if (depth > 0) throw UndeclaredFailure()
    return depth
}

private fun account(): String = Account(AccountConfig("campus")).use { it.sync(); it.sync() }

class MainActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        Log.i(TAG, getString(R.string.spike_used) + resources.openRawResource(R.raw.spike_used).available())
        if (savedInstanceState != null || kept != null) {
            recreated?.countDown()
            return
        }
        val case = intent.getStringExtra("case") ?: "suite"
        thread(name = "spike-driver") {
            try {
                when (case) {
                    "suite" -> suite(intent.getStringExtra("order") ?: "engine")
                    "panic_unguarded" -> {
                        val e = createEngine(EngineConfig("x"), Measurer(), Sink())
                        Log.i(TAG, "unguarded panic returned ${runCatching { e.panicUnguarded() }}")
                    }
                    "race" -> race()
                    "crash" -> crashForSymbols(3u)
                    "kotlin_crash" -> Handler(Looper.getMainLooper()).post { syntheticKotlinFault(3) }
                }
            } catch (t: Throwable) {
                Log.i(TAG, "FAIL driver ${t}", t)
            }
            Log.i(TAG, "END $case")
        }
    }

    private fun suite(order: String) {
        // 1. Either API may touch the library first.
        val measurer = Measurer()
        val sink = Sink()
        val engine: Engine
        if (order == "app") {
            check("app exports first", account() == "campus:2")
            check("app version", appVersion() == "app-1")
            engine = createEngine(EngineConfig("spike"), measurer, sink)
        } else {
            engine = createEngine(EngineConfig("spike"), measurer, sink)
            check("engine first", liveWithin(1))
            check("app exports second", account() == "campus:2")
        }
        check("app typed error", runCatching { Account(AccountConfig("")) }.exceptionOrNull() is AccountError.Empty)
        check("constructor typed error",
            runCatching { createEngine(EngineConfig(""), Measurer(), Sink()) }.exceptionOrNull() is EngineError.InvalidConfig)

        // 2. The burst.
        engine.startRun(10_000u, 1_000u)
        val report = sink.await()
        drainMain()
        check("burst", report.measured == 10_000u && report.failed == 0u && report.delivered == 1_000u, "$report")
        check("deliveries on main, in order", sink.onMain == (0 until 1000).toList() && sink.badBytes.get() == 0 && sink.wrongMainThread.get() == 0)
        check("callback thread identity", measurer.threads.size == 1 && sink.threads.size == 1, "${measurer.threads} ${sink.threads}")
        check("extension linked", report.extensions == "campus")

        // 3. Failures. A valid call follows every failure.
        for (kind in listOf("declared", "undeclared", "hostile", "oom", "overflow")) {
            val failure = runCatching { engine.measureOnce(kind) }.exceptionOrNull()
            val next = runCatching { engine.measureOnce("ok") }
            check("measure failure $kind", failure is EngineError.Measure && next.getOrNull() == TextSize(100f, 2f), "$failure; next $next")
        }
        val panic = runCatching { engine.panicOnEngine() }.exceptionOrNull()
        check("engine panic typed", panic is EngineError.Panicked && engine.measureOnce("ok").height == 2f, "$panic")
        val guarded = runCatching { engine.panicGuarded() }.exceptionOrNull()
        check("export panic typed", guarded is EngineError.Panicked && engine.measureOnce("ok").height == 2f, "$guarded")

        val throwing = Sink(throwing = true)
        Engine(EngineConfig("t"), Measurer(), throwing).use { e ->
            e.startRun(100u, 10u)
            val r = throwing.await()
            // The trait method returns nothing, so Rust can't see the failure. Recorded, not fixed here.
            check("failing void callback survives", r.measured == 100u, "rust counted ${r.delivered} delivered although every one threw")
        }

        // 4. Main blocked for 2 s.
        val before = AtomicInteger(); val after = AtomicInteger(); val blocked = CountDownLatch(1)
        measurer.lastAt.set(0); measurer.maxGapNanos.set(0)
        sink.onMain.clear()
        val stopFeeding = java.util.concurrent.atomic.AtomicBoolean()
        val feeder = thread { while (!stopFeeding.get()) engine.measureOnce("during block") }
        main.post {
            before.set(measurer.calls.get())
            SystemClock.sleep(2000)
            after.set(measurer.calls.get())
            blocked.countDown()
        }
        blocked.await(); stopFeeding.set(true); feeder.join()
        check("measure while main blocked 2 s", after.get() - before.get() > 1000,
            "${after.get() - before.get()} calls, longest gap ${measurer.maxGapNanos.get() / 1000} us")

        // 5. The engine outlives an activity.
        kept = engine
        recreated = CountDownLatch(1)
        runOnUiThread { recreate() }
        check("activity recreated", recreated!!.await(10, TimeUnit.SECONDS))
        engine.startRun(1_000u, 100u)
        check("callbacks after recreation", sink.await().measured == 1_000u)

        // 6. Dispose. stop() joins, so no callback can arrive later.
        engine.stop(); engine.stop()
        check("call after stop is typed", runCatching { engine.measureOnce("late") }.exceptionOrNull() is EngineError.Stopped)
        engine.close(); engine.close()
        check("call after close is rejected", runCatching { engine.stop() }.exceptionOrNull() is IllegalStateException)

        // 7. Cycles: each one attaches a new Rust thread.
        val refs = ArrayList<WeakReference<Any>>()
        val names = HashSet<String>()
        var ok = 0
        repeat(20) { i -> if (cycle(i, refs, names)) ok++ }
        check("20 create and dispose cycles", ok == 20 && names.size == 20, "$ok ok, ${names.size} distinct threads")
        check("no engine threads left", liveEngineThreads() == 0u, "live ${liveEngineThreads()}")
        // Java sees attached threads as Thread-N: the Rust name doesn't carry over. Compare by that name.
        val engineNames = (names + measurer.threads).map { it.substringBefore('#') }.toSet()
        fun attached() = Thread.getAllStackTraces().keys.map { it.name }.filter { it in engineNames }
        val control = Measurer().let { m ->
            createEngine(EngineConfig("control"), m, Sink()).use { e ->
                e.measureOnce("x")
                val name = m.threads.single().substringBefore('#')
                Thread.getAllStackTraces().keys.any { it.name == name }
            }
        }
        liveWithin(0); SystemClock.sleep(100)
        check("engine threads detached", control && attached().isEmpty(), "control visible $control, attached ${attached()} of ${engineNames.size}")
        repeat(10) { Runtime.getRuntime().gc(); System.runFinalization(); SystemClock.sleep(50) }
        check("callbacks released", refs.count { it.get() != null } == 0, "alive ${refs.count { it.get() != null }} of ${refs.size}")
    }

    private fun cycle(i: Int, refs: MutableList<WeakReference<Any>>, names: MutableSet<String>): Boolean {
        val m = Measurer(); val s = Sink()
        val e = createEngine(EngineConfig("c$i"), m, s)
        e.startRun(200u, 20u)
        val r = s.await()
        names += m.threads
        // Half stop first; half only close, with work still queued.
        if (i % 2 == 0) e.stop() else e.startRun(200u, 20u)
        e.close()
        refs += WeakReference<Any>(m); refs += WeakReference<Any>(s)
        if (i % 2 == 1) liveWithin(0)
        return r.measured == 200u && r.delivered == 20u
    }

    private fun liveWithin(n: Int): Boolean {
        repeat(200) { if (liveEngineThreads().toInt() == n) return true; SystemClock.sleep(10) }
        return false
    }

    /** The generated close() doesn't wait for a running call. The adapter has to. */
    private fun race() {
        fun freed(hold: (Engine) -> Unit, close: (Engine) -> Unit): UInt {
            val before = freedWhileBorrowed()
            val e = createEngine(EngineConfig("r"), Measurer(), Sink())
            val caller = thread { hold(e) }
            SystemClock.sleep(100)
            close(e)
            caller.join()
            return freedWhileBorrowed() - before
        }
        val raw = freed({ it.hold(400u) }, { it.close() })
        Log.i(TAG, "generated close() freed a borrowed engine: $raw")
        val lock = ReentrantReadWriteLock()
        val guarded = freed({ e -> lock.read { e.hold(400u) } }, { e -> lock.write { e.close() } })
        check("guarded close waits for the call", raw == 1u && guarded == 0u, "raw $raw guarded $guarded")
    }

    companion object {
        @Volatile var kept: Engine? = null
        @Volatile var recreated: CountDownLatch? = null
    }
}
