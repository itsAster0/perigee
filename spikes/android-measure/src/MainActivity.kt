package dev.perigee.spike.measure

import android.content.Context
import android.graphics.Typeface
import android.os.Bundle
import android.os.Debug
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.view.FrameMetrics
import android.view.View
import android.view.ViewGroup
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.graphics.layer.GraphicsLayer
import androidx.compose.ui.graphics.layer.drawLayer
import androidx.compose.ui.graphics.rememberGraphicsLayer
import androidx.compose.ui.layout.layout
import androidx.compose.ui.node.RootForTest
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFontFamilyResolver
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.text
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.font.AndroidFont
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontListFontFamily
import androidx.compose.ui.text.font.FontLoadingStrategy
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontVariation
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import java.util.concurrent.Executors
import kotlin.math.ceil

private const val TAG = "PERIGEE_SPIKE"
private fun info(name: String, detail: String) = Log.i(TAG, "$name INFO $detail").let {}
private fun check(name: String, ok: Boolean, detail: String = "") =
    Log.i(TAG, "$name ${if (ok) "PASS" else "FAIL"} $detail").let {}

/** Budget for 200 cards (400 labels) on the worker, layout cache off. Set before profiling. */
private const val COLD_BUDGET_MS = 100.0
private const val WARM_BUDGET_MS = 32.0

/** Main-thread work done inside Compose's own text measurement. */
private object Native {
    var ns = 0L
    var measures = 0
    var layouts = 0
    fun reset() { ns = 0; measures = 0; layouts = 0 }
    override fun toString() = "measures=$measures layouts=$layouts ms=%.2f".format(ns / 1e6)
}

/** Places a child at exactly [w] px, the way the renderer will. */
private fun Modifier.exactWidth(w: Int) = layout { child, _ ->
    val start = System.nanoTime()
    val p = traced("compose.text.measure") { child.measure(fixedWidth(w)) }
    Native.ns += System.nanoTime() - start
    Native.measures++
    layout(p.width, p.height) { p.place(0, 0) }
}

/** Resolves 400 ms late and never blocks, like a downloadable font. */
private class LateFont : AndroidFont(FontLoadingStrategy.Async, Loader, FontVariation.Settings()) {
    override val weight = FontWeight.Normal
    override val style = FontStyle.Normal

    private object Loader : TypefaceLoader {
        override fun loadBlocking(context: Context, font: AndroidFont): Typeface? = null
        override suspend fun awaitLoad(context: Context, font: AndroidFont): Typeface {
            delay(400)
            return Typeface.MONOSPACE
        }
    }
}

class MainActivity : ComponentActivity() {
    private val scope = MainScope()
    private val worker = Executors.newSingleThreadExecutor { Thread(it, "engine") }.asCoroutineDispatcher()
    private var scene by mutableStateOf<@Composable () -> Unit>({})
    private val env = CompletableDeferred<Env>()
    private var frameTotals = mutableListOf<Long>()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.addOnFrameMetricsAvailableListener(
            { _, m, _ -> synchronized(frameTotals) { frameTotals += m.getMetric(FrameMetrics.TOTAL_DURATION) } },
            Handler(Looper.getMainLooper()),
        )
        setContent {
            env.complete(Env(LocalFontFamilyResolver.current, LocalDensity.current, LocalTextStyle.current))
            scene()
        }
        scope.launch { runAll() }
    }

    override fun onDestroy() {
        scope.coroutineContext[kotlinx.coroutines.Job]?.cancel()
        super.onDestroy()
    }

    private suspend fun runAll() {
        val env = env.await()
        val samples = loadSamples(this)
        val d = env.density
        info(
            "env",
            "density=${d.density} fontScale=${d.fontScale} class=${d::class.simpleName} " +
                "sp14=${with(d) { 14.sp.toPx() }} sp30=${with(d) { 30.sp.toPx() }} emojiCompat=${emojiState()}",
        )
        try {
            perf(env, samples)
            parity(env, samples)
            ambientStyle(env, samples)
            emojiSettled(env, samples)
            stall(env, samples)
            concurrent(env, samples)
            cache(env)
            lateFont(env)
            paletteAndFont(env, samples)
            reuse(env, samples)
            check("finished", true)
        } catch (e: Throwable) {
            check("finished", false, Log.getStackTraceString(e))
        }
    }

    private fun emojiState(): String = runCatching {
        val c = Class.forName("androidx.emoji2.text.EmojiCompat")
        if (c.getMethod("isConfigured").invoke(null) != true) return "unconfigured"
        val i = c.getMethod("get").invoke(null)
        "loadState=" + c.getMethod("getLoadState").invoke(i)
    }.getOrElse { "absent(${it::class.simpleName})" }

    // Drawing ---------------------------------------------------------------------------------

    @Composable
    private fun Drawn(spec: Spec, onLayout: (TextLayoutResult) -> Unit) {
        CompositionLocalProvider(LocalLayoutDirection provides spec.dir) {
            Text(
                spec.text,
                Modifier.exactWidth(spec.width),
                style = spec.style,
                overflow = spec.overflow,
                maxLines = spec.maxLines,
                onTextLayout = { Native.layouts++; onLayout(it) },
            )
        }
    }

    /** Draws every spec with `Text` and returns the layouts Compose drew. */
    private suspend fun draw(specs: List<Spec>): List<TextLayoutResult> {
        val out = arrayOfNulls<TextLayoutResult>(specs.size)
        val done = CompletableDeferred<Unit>()
        scene = {
            key(specs) {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    specs.forEachIndexed { i, s ->
                        Drawn(s) { r -> out[i] = r; if (out.all { it != null }) done.complete(Unit) }
                    }
                }
            }
        }
        done.await()
        settle()
        return out.map { it!! }
    }

    /** Waits for the frame after the last change to finish. */
    private suspend fun settle() = delay(150)

    private val styles = mapOf(
        "body" to TextStyle(fontSize = 14.sp, lineHeight = 20.sp),
        "title" to TextStyle(fontSize = 22.sp, lineHeight = 28.sp, fontWeight = FontWeight.Medium, letterSpacing = 0.2.sp),
    )

    // Checks ----------------------------------------------------------------------------------

    /** Every sample at a wrap point ±1 px, both directions, capped and uncapped. */
    private suspend fun specsAtWrapPoints(env: Env, samples: List<Sample>): List<Spec> = withContext(worker) {
        val m = env.measurer()
        buildList {
            for (s in samples) for ((role, style) in styles) for (dir in LayoutDirection.entries) {
                val probe = m.run(Spec(s.id, s.text, style, 600, dir), env)
                // The tightest width that still holds the longest line is where one pixel matters.
                val w = (0 until probe.lineCount).maxOf { ceil(probe.getLineRight(it) - probe.getLineLeft(it)).toInt() }
                for (dw in -1..1) for (max in listOf(Int.MAX_VALUE, 2)) {
                    add(Spec("${s.id}/$role/$dir/w${if (dw < 0) "" else "+"}$dw/max$max", s.text, style, w + dw, dir, max))
                }
            }
        }
    }

    private suspend fun parity(env: Env, samples: List<Sample>) {
        val specs = specsAtWrapPoints(env, samples)
        val measured = withContext(worker) {
            val m = env.measurer()
            specs.map { m.run(it, env).lines() }
        }
        var bad = 0
        specs.zip(measured).chunked(240).forEach { part ->
            val drawn = draw(part.map { it.first })
            part.zip(drawn).forEach { (p, r) ->
                diff(p.second, r.lines())?.let { bad++; check("parity.${p.first.id}", false, it) }
            }
        }
        // Proves the widths probe real wrap points, not slack.
        val rewraps = specs.zip(measured).filter { it.first.maxLines == Int.MAX_VALUE }.chunked(3)
            .count { (a, b, _) -> a.second.ends != b.second.ends }
        check("parity", bad == 0, "cases=${specs.size} mismatches=$bad rewrapsAtWMinus1=$rewraps/${specs.size / 6}")

        // Intrinsic width, rounded up, must not introduce a wrap.
        val wrapped = withContext(worker) {
            val m = env.measurer()
            samples.filter { '\n' !in it.text }.filter { s ->
                val style = styles.getValue("body")
                val wide = m.measure(s.text, style, constraints = Constraints())
                m.run(Spec(s.id, s.text, styles.getValue("body"), wide.size.width), env).lineCount != 1
            }.map { it.id }
        }
        check("intrinsic_width_never_wraps", wrapped.isEmpty(), "$wrapped")
        // A word wider than its box must report lines that stay inside it.
        val url = specs.indices.filter { specs[it].id.startsWith("url-long") }
        val worst = url.maxBy { i -> measured[i].rights.max() - specs[i].width }
        val overhang = measured[worst].rights.max() - specs[worst].width
        check("long_url_stays_inside", overhang < 1f, "worst overhang px=$overhang in ${specs[worst].id}")
    }

    /** Negative control: measuring with a style `Text` doesn't use must be caught. */
    private suspend fun ambientStyle(env: Env, samples: List<Sample>) {
        val specs = samples.map { Spec(it.id, it.text, styles.getValue("body"), 400) }
        val measured = withContext(worker) { env.measurer().let { m -> specs.map { m.run(it, env, mergeAmbient = true).lines() } } }
        val bad = draw(specs).zip(measured).count { (r, l) -> diff(l, r.lines()) != null }
        check("wrong_style_is_detected", bad > 0, "mismatches=$bad/${specs.size} lineHeightStyle=${env.ambient.lineHeightStyle} platform=${env.ambient.platformStyle}")
    }

    /** EmojiCompat loads its font in the background. Does that move text measured earlier? */
    private fun emojiSpecs(samples: List<Sample>) = samples.filter { it.script == "Emoji" || it.script == "Mixed" }
        .map { Spec(it.id, it.text, styles.getValue("body"), 400) }

    private var emojiBefore: Pair<String, List<Lines>>? = null

    private suspend fun emojiSettled(env: Env, samples: List<Sample>) {
        val specs = emojiSpecs(samples)
        val (state, before) = emojiBefore!!
        withTimeoutOrNull(8000) { while (emojiState() == "loadState=0") delay(100) }
        val after = withContext(worker) { env.measurer().let { m -> specs.map { m.run(it, env).lines() } } }
        val drawn = draw(specs).map { it.lines() }
        info("emoji_state", "$state -> ${emojiState()} changed=${before.zip(after).count { it.first != it.second }}")
        check("emoji_after_load", after.zip(drawn).all { diff(it.first, it.second) == null })
    }

    private fun cards(samples: List<Sample>, salt: String) = List(200) { i ->
        val a = samples[i % samples.size].text
        val b = samples[(i * 7 + 3) % samples.size].text
        // The index keeps each label distinct so the platform's word cache can't hide the work.
        "$salt$i ${a.split(' ').take(4).joinToString(" ")}" to "$b $salt${i * 31}"
    }

    private suspend fun perf(env: Env, samples: List<Sample>) = withContext(worker) {
        val m = env.measurer()
        val title = styles.getValue("title")
        val body = styles.getValue("body")
        fun batch(cards: List<Pair<String, String>>, c: Constraints) = cards.forEach { (t, b) ->
            m.measure(AnnotatedString(t), title, constraints = c, maxLines = 1)
            m.measure(AnnotatedString(b), body, constraints = c)
        }
        val cold = millis { traced("worker.text.measure.cold") { batch(cards(samples, "c"), fixedWidth(900)) } }
        check("cold_final_width", cold <= COLD_BUDGET_MS, "ms=%.1f budget=$COLD_BUDGET_MS".format(cold))
        emojiBefore = emojiState() to emojiSpecs(samples).map { m.run(it, env).lines() }
        repeat(5) { batch(cards(samples, "w$it"), fixedWidth(900)) }
        val fresh = List(10) { i -> millis { batch(cards(samples, "f$i"), fixedWidth(900)) } }.sorted()
        val same = cards(samples, "same")
        batch(same, fixedWidth(900))
        val again = List(10) { millis { traced("worker.text.measure.warm") { batch(same, fixedWidth(900)) } } }.sorted()
        val intrinsic = List(10) { millis { batch(same, Constraints()) } }.sorted()
        check("warm_new_text", fresh[5] <= WARM_BUDGET_MS, "median=%.1f max=%.1f budget=$WARM_BUDGET_MS".format(fresh[5], fresh[9]))
        info("warm_same_text", "median=%.1f max=%.1f".format(again[5], again[9]))
        info("warm_intrinsic", "median=%.1f max=%.1f".format(intrinsic[5], intrinsic[9]))
        val before = allocated()
        batch(same, fixedWidth(900))
        info("worker_alloc_400_labels", "bytes=${allocated() - before}")
    }

    private fun allocated() = Debug.getRuntimeStat("art.gc.bytes-allocated").toLong()

    private suspend fun stall(env: Env, samples: List<Sample>) {
        var finished = 0L
        val job = scope.async(worker) {
            Thread.sleep(200) // Let main enter its block first.
            val m = env.measurer()
            var thread = ""
            val ms = millis {
                cards(samples, "stall").forEach { (t, b) ->
                    m.run(Spec("", t, styles.getValue("title"), 900), env)
                    m.run(Spec("", b, styles.getValue("body"), 900), env)
                }
                // A family nobody has resolved yet, so resolution can't wait on main either.
                m.run(Spec("", "serif", TextStyle(fontFamily = FontFamily.Serif, fontWeight = FontWeight.Black), 900), env)
                thread = Thread.currentThread().name
            }
            finished = System.nanoTime()
            ms to thread
        }
        Thread.sleep(2000)
        val unblocked = System.nanoTime()
        val (ms, thread) = job.await()
        check("main_stall", finished < unblocked, "worker=%.1fms thread=$thread finishedBeforeUnblock=%.0fms".format(ms, (unblocked - finished) / 1e6))
    }

    /** One measurer per thread, one shared resolver, while main draws. */
    private suspend fun concurrent(env: Env, samples: List<Sample>) {
        val specs = samples.map { Spec(it.id, it.text, styles.getValue("body"), 500) }
        val want = withContext(worker) { env.measurer().let { m -> specs.map { m.run(it, env).lines() } } }
        val pool = Executors.newFixedThreadPool(4)
        val jobs = List(4) {
            scope.async(pool.asCoroutineDispatcher()) {
                val m = env.measurer()
                (0 until 100).sumOf { specs.zip(want).count { (s, w) -> m.run(s, env).lines() != w } }
            }
        }
        val drawn = draw(specs).map { it.lines() }
        val bad = jobs.sumOf { it.await() } + drawn.zip(want).count { it.first != it.second }
        pool.shutdown()
        check("shared_resolver_across_threads", bad == 0, "runs=8000 mismatches=$bad")
    }

    private suspend fun cache(env: Env) = withContext(worker) {
        val m = env.measurer(cacheSize = 8)
        val base = Spec("", "Cached label that wraps onto a second line", styles.getValue("body"), 300)
        val first = m.run(base, env)
        val red = m.run(base.copy(style = base.style.copy(color = Color.Red)), env)
        check("colour_reuses_layout", first.multiParagraph === red.multiParagraph)
        val serif = m.run(base.copy(style = base.style.copy(fontFamily = FontFamily.Monospace)), env)
        check("font_invalidates_cache", first.multiParagraph !== serif.multiParagraph && first.lines() != serif.lines())
    }

    private suspend fun lateFont(env: Env) {
        fun family() = FontFamily(LateFont())
        val text = "Late font iiii llll wraps differently once it arrives"
        suspend fun track(cacheSize: Int): Triple<Lines, Lines, Lines> {
            val spec = Spec("late", text, TextStyle(fontSize = 14.sp, fontFamily = family()), 400)
            val m = withContext(worker) { env.measurer(cacheSize) }
            val early = withContext(worker) { m.run(spec, env).lines() }
            val seen = mutableListOf<Lines>()
            scene = { key(spec) { Drawn(spec) { seen += it.lines() } } }
            delay(1200)
            val late = withContext(worker) { m.run(spec, env).lines() }
            info("late_font.cache$cacheSize", "composeRelayouts=${seen.size} early=${early.ends} late=${late.ends} drawn=${seen.last().ends}")
            return Triple(early, late, seen.last())
        }
        val (early, late, drawn) = track(0)
        check("late_font_changes_metrics", early != late)
        check("late_font_remeasure_matches", late == drawn)
        val (_, cachedLate, cachedDrawn) = track(8)
        info("late_font_cached_measurer_is_stale", "${cachedLate != cachedDrawn}")
    }

    // Main-thread cost ------------------------------------------------------------------------

    private class Cost(val frames: List<Long>, val alloc: Long, val native: String) {
        override fun toString() =
            "frames=${frames.size} worst=%.1fms sum=%.1fms alloc=$alloc $native".format((frames.maxOrNull() ?: 0) / 1e6, frames.sum() / 1e6)
    }

    private suspend fun cost(change: () -> Unit): Cost {
        delay(400)
        synchronized(frameTotals) { frameTotals.clear() }
        Native.reset()
        val alloc = allocated()
        change()
        delay(900)
        val used = allocated() - alloc
        return Cost(synchronized(frameTotals) { frameTotals.toList() }, used, Native.toString())
    }

    private suspend fun paletteAndFont(env: Env, samples: List<Sample>) {
        val rows = cards(samples, "p").flatMap { listOf(it.first, it.second) }
        var color by mutableStateOf(Color.Black)
        var family by mutableStateOf<FontFamily>(FontFamily.Default)
        var last = emptyMap<Int, Lines>()
        @Composable fun rows(row: @Composable (Int, String) -> Unit) =
            Column(Modifier.verticalScroll(rememberScrollState())) { rows.forEachIndexed { i, t -> row(i, t) } }

        val style = styles.getValue("body")
        scene = {
            rows { i, t ->
                Text(t, Modifier.exactWidth(900), color = color, style = style.copy(fontFamily = family), onTextLayout = {
                    Native.layouts++
                    last = last + (i to it.lines())
                })
            }
        }
        info("palette.color_parameter_new_callback", "${cost { color = Color.Blue }}")
        // A callback that never changes isolates what the colour alone costs.
        scene = { rows { _, t -> Text(t, Modifier.exactWidth(900), color = color, style = style, onTextLayout = countLayout) } }
        info("palette.color_parameter", "${cost { color = Color.Magenta }}")
        scene = {
            rows { _, t ->
                BasicText(t, Modifier.exactWidth(900), style = style, color = { color }, onTextLayout = countLayout)
            }
        }
        val paletteOnly = cost { color = Color.Red }
        info("palette.color_producer", "$paletteOnly")
        check("palette_only_skips_text_layout", "measures=0 layouts=0" in paletteOnly.native, paletteOnly.native)
        scene = {
            rows { i, t ->
                Text(t, Modifier.exactWidth(900), style = style.copy(fontFamily = family), onTextLayout = {
                    Native.layouts++
                    last = last + (i to it.lines())
                })
            }
        }
        info("font_change", "${cost { family = FontFamily.Monospace }}")
        val want = withContext(worker) {
            val m = env.measurer()
            rows.map { m.run(Spec("", it, style.copy(fontFamily = FontFamily.Monospace), 900), env).lines() }
        }
        check("font_change_reflows_to_match", want.indices.all { last[it] == want[it] })
    }

    /** Normal `Text` against drawing the worker's own layout on main. */
    private suspend fun reuse(env: Env, samples: List<Sample>) {
        val style = styles.getValue("body")
        val specs = cards(samples, "r").flatMap { listOf(it.first, it.second) }.map { Spec("", it, style, 900) }
        val results = withContext(worker) { env.measurer().let { m -> specs.map { m.run(it, env) } } }

        @Composable fun premeasured(r: TextLayoutResult) = androidx.compose.foundation.layout.Spacer(
            Modifier
                .layout { child, _ ->
                    val p = child.measure(Constraints.fixed(r.size.width, r.size.height))
                    layout(p.width, p.height) { p.place(0, 0) }
                }
                .semantics { text = r.layoutInput.text }
                .drawBehind { drawText(r) },
        )
        @Composable fun scroll(content: @Composable () -> Unit) =
            Column(Modifier.verticalScroll(rememberScrollState())) { content() }

        repeat(4) { round ->
            scene = {}
            val text = cost { scene = { scroll { specs.forEach { s -> Drawn(s) {} } } } }
            scene = {}
            val pre = cost { scene = { scroll { results.forEach { premeasured(it) } } } }
            info("reuse.text.$round", "$text")
            info("reuse.premeasured.$round", "$pre")
        }

        // Same pixels, different semantics.
        val few = samples.map { Spec(it.id, it.text, style, 600) }
        val fewResults = withContext(worker) { env.measurer().let { m -> few.map { m.run(it, env) } } }
        val a = capture { few.forEach { s -> Drawn(s) {} } }
        val aKeys = semanticKeys()
        val b = capture { fewResults.forEach { premeasured(it) } }
        val bKeys = semanticKeys()
        val pa = pixels(a)
        val pb = pixels(b)
        check("premeasured_pixels_match", pa.contentEquals(pb), "size=${pa.size} vs ${pb.size} differing=${if (pa.size == pb.size) pa.indices.count { pa[it] != pb[it] } else -1}")
        info("semantics.text", "$aKeys")
        info("semantics.premeasured", "$bKeys")
    }

    private val countLayout: (TextLayoutResult) -> Unit = { Native.layouts++ }
    private lateinit var layer: GraphicsLayer

    private suspend fun capture(content: @Composable () -> Unit): android.graphics.Bitmap {
        scene = {
            val l = rememberGraphicsLayer()
            layer = l
            Column(Modifier.verticalScroll(rememberScrollState()).drawWithContent {
                l.record { this@drawWithContent.drawContent() }
                drawLayer(l)
            }) { content() }
        }
        delay(500)
        return layer.toImageBitmap().asAndroidBitmap().copy(android.graphics.Bitmap.Config.ARGB_8888, false)
    }

    private fun pixels(b: android.graphics.Bitmap) = IntArray(b.width * b.height).also { b.getPixels(it, 0, b.width, 0, 0, b.width, b.height) }

    private fun semanticKeys(): List<String> {
        fun find(v: View): RootForTest? = v as? RootForTest
            ?: (v as? ViewGroup)?.let { g -> (0 until g.childCount).firstNotNullOfOrNull { find(g.getChildAt(it)) } }
        fun leaf(n: SemanticsNode): SemanticsNode = n.children.firstOrNull()?.let(::leaf) ?: n
        return leaf(find(window.decorView)!!.semanticsOwner.rootSemanticsNode).config.map { it.key.name }
    }
}
