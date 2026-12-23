package dev.perigee.view

import android.content.Context
import android.text.BoringLayout
import android.text.Layout
import android.text.StaticLayout
import android.text.TextPaint
import android.text.TextUtils
import android.util.DisplayMetrics
import dev.perigee.api.ControlMetrics
import dev.perigee.api.Metrics
import dev.perigee.api.TextMetrics
import dev.perigee.api.TextPort
import dev.perigee.api.TextRecipe
import dev.perigee.api.TextRequest
import dev.perigee.api.TextSpan
import dev.perigee.api.TextUnavailableException
import dev.perigee.api.TextWidth
import dev.perigee.builtins.generated.TextAlign
import java.util.concurrent.CountDownLatch
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.ThreadPoolExecutor
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicLong
import java.util.concurrent.atomic.AtomicReference
import kotlin.math.ceil
import kotlin.math.max

/**
 * Cache key for a shaped text layout at a definite pixel width.
 * Never includes paint colour so palette changes reuse measured layouts with zero re-measurement.
 */
data class ViewTextLayoutKey(
    val generation: Int,
    val spans: List<TextSpan>,
    val recipe: TextRecipe,
    val ellipsis: Boolean,
    val maxLines: Int?,
    val rtl: Boolean,
    val widthPx: Int,
    val align: TextAlign = TextAlign.Start,
    val densityBits: Int = 0,
)

/** Cache key for an unconstrained single-line shaped text layout. */
internal data class ViewNaturalTextKey(
    val generation: Int,
    val spans: List<TextSpan>,
    val recipe: TextRecipe,
    val ellipsis: Boolean,
    val maxLines: Int?,
    val rtl: Boolean,
    val align: TextAlign = TextAlign.Start,
    val densityBits: Int = 0,
)

/** One shaped text result held in [ViewTextLayoutCache], pairing Android's [Layout] with [TextMetrics]. */
class ViewShapedText(
    val layout: Layout?,
    val metrics: TextMetrics,
    val isBoring: Boolean,
    val isLtrOrEmpty: Boolean,
) {
    internal fun fitsDefinite(widthPx: Int): Boolean = metrics.width == widthPx

    internal fun fitsNatural(widthPx: Int, rtl: Boolean): Boolean {
        if (metrics.lines != 1 || metrics.overflow) return false
        if (metrics.width > widthPx) return false
        if (widthPx > metrics.width) return !rtl && isLtrOrEmpty
        return true
    }
}

/**
 * Thread-safe bounded LRU cache handing shaped [StaticLayout] / [BoringLayout] instances from the
 * engine thread to [PerigeeTextView.onDraw] on the UI thread so text is shaped once, not twice.
 */
class ViewTextLayoutCache(
    maxEntries: Int = MAX_CACHED_LAYOUTS,
    maxBytes: Int = 1024 * 1024,
) {
    private val lock = Any()
    private val budget = maxBytes.coerceAtLeast(0).toLong()
    // Give each lookup mode its own share so a stream of measurements cannot flush draw layouts.
    private val definite = WeightedLru<ViewTextLayoutKey, ViewShapedText>(maxEntries, budget / 2) { key, entry ->
        estimate(key.spans, entry.metrics, true)
    }
    private val natural = WeightedLru<ViewNaturalTextKey, ViewShapedText>(maxEntries, budget * 3 / 8) { key, entry ->
        estimate(key.spans, entry.metrics, true)
    }
    private val minWidth = WeightedLru<ViewNaturalTextKey, TextMetrics>(maxEntries / 2, budget / 8) { key, metrics ->
        estimate(key.spans, metrics, false)
    }
    internal val estimatedBytes: Long get() = synchronized(lock) { definite.bytes + natural.bytes + minWidth.bytes }

    // Estimates include keys, metrics arrays, UTF-16 text, spans and per-line layout storage.
    // Android does not expose the retained size of Layout or its native backing objects.
    private fun estimate(spans: List<TextSpan>, metrics: TextMetrics, shaped: Boolean): Long {
        var bytes = if (shaped) 768L + 64L * metrics.lines.coerceAtLeast(0) else 192L
        bytes += 4L * (metrics.baselines.size.toLong() + metrics.lineEnds.size)
        for (span in spans) bytes += 96L + (if (shaped) 4L else 2L) * span.text.length
        return bytes
    }

    private class WeightedLru<K, V>(
        private val limit: Int,
        private val budget: Long,
        private val weight: (K, V) -> Long,
    ) {
        private class Entry<V>(val value: V, val bytes: Long)
        private val entries = LinkedHashMap<K, Entry<V>>(128, 0.75f, true)
        var bytes = 0L
            private set
        val size: Int get() = entries.size
        operator fun get(key: K): V? = entries[key]?.value

        operator fun set(key: K, value: V) {
            val charge = weight(key, value)
            if (limit <= 0 || charge > budget) {
                bytes -= entries.remove(key)?.bytes ?: 0L
                return
            }
            val old = entries.put(key, Entry(value, charge))
            bytes += charge - (old?.bytes ?: 0L)
            if (bytes > budget || size > limit) {
                val oldest = entries.values.iterator()
                while (bytes > budget || size > limit) {
                    bytes -= oldest.next().bytes
                    oldest.remove()
                }
            }
        }

        fun clear() {
            entries.clear()
            bytes = 0L
        }
    }

    fun putDefinite(key: ViewTextLayoutKey, entry: ViewShapedText) {
        val normalized = key.copy(spans = stripSpanColors(key.spans))
        synchronized(lock) { definite[normalized] = entry }
    }

    internal fun putDefiniteNormalized(key: ViewTextLayoutKey, entry: ViewShapedText) {
        synchronized(lock) { definite[key] = entry }
    }

    internal fun putNatural(key: ViewNaturalTextKey, entry: ViewShapedText) {
        if (entry.metrics.lines != 1 || entry.metrics.overflow) return
        val normalized = key.copy(spans = stripSpanColors(key.spans))
        synchronized(lock) { natural[normalized] = entry }
    }

    internal fun putNaturalNormalized(key: ViewNaturalTextKey, entry: ViewShapedText) {
        if (entry.metrics.lines != 1 || entry.metrics.overflow) return
        synchronized(lock) { natural[key] = entry }
    }

    internal fun putMinNormalized(key: ViewNaturalTextKey, metrics: TextMetrics) {
        synchronized(lock) { minWidth[key] = metrics }
    }

    internal fun lookupNaturalNormalized(key: ViewNaturalTextKey): ViewShapedText? =
        synchronized(lock) { natural[key] }

    internal fun lookupMinNormalized(key: ViewNaturalTextKey): TextMetrics? =
        synchronized(lock) { minWidth[key] }

    fun lookup(key: ViewTextLayoutKey): ViewShapedText? {
        val normalizedSpans = stripSpanColors(key.spans)
        val definiteKey = if (normalizedSpans === key.spans) key else key.copy(spans = normalizedSpans)
        return lookupNormalized(definiteKey)
    }

    internal fun lookupNormalized(definiteKey: ViewTextLayoutKey): ViewShapedText? {
        synchronized(lock) {
            definite[definiteKey]?.let { hit ->
                if (hit.fitsDefinite(definiteKey.widthPx)) return hit
            }
            val naturalKey = ViewNaturalTextKey(
                definiteKey.generation,
                definiteKey.spans,
                definiteKey.recipe,
                definiteKey.ellipsis,
                definiteKey.maxLines,
                definiteKey.rtl,
                definiteKey.align,
                definiteKey.densityBits,
            )
            natural[naturalKey]?.let { nat ->
                if (nat.fitsNatural(definiteKey.widthPx, definiteKey.rtl)) return nat
            }
        }
        return null
    }

    internal inline fun <R> withLock(block: () -> R): R = synchronized(lock) { block() }

    internal fun lookupDefiniteUnlocked(definiteKey: ViewTextLayoutKey): ViewShapedText? {
        definite[definiteKey]?.let { hit ->
            if (hit.fitsDefinite(definiteKey.widthPx)) return hit
        }
        val naturalKey = ViewNaturalTextKey(
            definiteKey.generation,
            definiteKey.spans,
            definiteKey.recipe,
            definiteKey.ellipsis,
            definiteKey.maxLines,
            definiteKey.rtl,
            definiteKey.align,
            definiteKey.densityBits,
        )
        natural[naturalKey]?.let { nat ->
            if (nat.fitsNatural(definiteKey.widthPx, definiteKey.rtl)) return nat
        }
        return null
    }

    internal fun lookupNaturalUnlocked(key: ViewNaturalTextKey): ViewShapedText? = natural[key]
    internal fun lookupMinUnlocked(key: ViewNaturalTextKey): TextMetrics? = minWidth[key]
    internal fun putDefiniteUnlocked(key: ViewTextLayoutKey, entry: ViewShapedText) { definite[key] = entry }
    internal fun putNaturalUnlocked(key: ViewNaturalTextKey, entry: ViewShapedText) {
        if (entry.metrics.lines == 1 && !entry.metrics.overflow) natural[key] = entry
    }
    internal fun putMinUnlocked(key: ViewNaturalTextKey, metrics: TextMetrics) { minWidth[key] = metrics }

    fun lookupLayout(key: ViewTextLayoutKey): Layout? = lookup(key)?.layout

    fun clear() {
        synchronized(lock) {
            definite.clear()
            natural.clear()
            minWidth.clear()
        }
    }

    val definiteSize: Int get() = synchronized(lock) { definite.size }
    val naturalSize: Int get() = synchronized(lock) { natural.size }

    companion object {
        const val MAX_CACHED_LAYOUTS: Int = 768

    }
}

/** Backend shaping engine: real Android [BoringLayout]/[StaticLayout] on device, deterministic shaper in JVM tests. */
internal interface ViewTextShaper {
    fun shape(
        spans: List<TextSpan>,
        recipe: TextRecipe,
        ellipsis: Boolean,
        maxLines: Int?,
        rtl: Boolean,
        width: TextWidth,
        environment: ViewTextEnvironment,
        align: TextAlign = TextAlign.Start,
        batchPaints: HashMap<TextPaintTemplateKey, TextPaint>? = null,
    ): ViewShapedText
}

/** Production Android shaper using [BoringLayout.isBoring] fast path and [StaticLayout.Builder]. */
internal object AndroidViewTextShaper : ViewTextShaper {
    private val scratchBoringMetrics = ThreadLocal.withInitial { BoringLayout.Metrics() }

    override fun shape(
        spans: List<TextSpan>,
        recipe: TextRecipe,
        ellipsis: Boolean,
        maxLines: Int?,
        rtl: Boolean,
        width: TextWidth,
        environment: ViewTextEnvironment,
        align: TextAlign,
        batchPaints: HashMap<TextPaintTemplateKey, TextPaint>?,
    ): ViewShapedText {
        val resolved = resolveTextStyle(recipe, environment.styles, environment.metrics.controls)
        val paint = if (width is TextWidth.Min) {
            buildScratchTextPaint(resolved, environment.density, environment.fontScale, environment.displayMetrics)
        } else {
            batchTextPaint(resolved, environment.density, environment.fontScale, environment.displayMetrics, batchPaints)
        }
        val leadingPx = resolved.lineHeightSp?.let {
            spToPx(it, environment.density, environment.fontScale, environment.displayMetrics)
        }
        val text = buildTextCharSequence(
            spans = spans,
            style = resolved,
            density = environment.density,
            fontScale = environment.fontScale,
            displayMetrics = environment.displayMetrics,
            leadingPx = leadingPx,
        )
        val direction = textDirectionHeuristic(resolved.direction, rtl)
        val alignment = layoutAlignment(align, rtl)
        val maxLineCount = maxLines?.coerceAtLeast(1) ?: Int.MAX_VALUE

        val maxDefinitePx = (width as? TextWidth.Definite)?.px ?: Int.MAX_VALUE
        // Skip BoringLayout.isBoring when a definite width guarantees multi-line wrapping (avoids
        // double Minikin shaping passes on multi-line paragraphs), and reuse a scratch Metrics box.
        val likelySingleLine = width !is TextWidth.Definite ||
            maxLineCount == 1 ||
            text.length * (paint.textSize * 0.42f) <= maxDefinitePx * 1.15f
        val boringMetrics = if (
            likelySingleLine &&
            width !is TextWidth.Min &&
            canAttemptBoringLayout(
                isPlainString = text is String,
                leadingPx = leadingPx,
                alignment = alignment,
                direction = resolved.direction,
                rtl = rtl,
                text = text,
                heuristicIsRtl = direction.isRtl(text, 0, text.length),
            )
        ) {
            BoringLayout.isBoring(text, paint, scratchBoringMetrics.get())
        } else {
            null
        }
        val canUseBoring = boringMetrics != null &&
            (width is TextWidth.Max || (width is TextWidth.Definite && boringMetrics.width <= width.px)) &&
            (maxLineCount == 1 || boringMetrics.width <= maxDefinitePx)

        if (canUseBoring) {
            val scratch = requireNotNull(boringMetrics)
            val metrics = BoringLayout.Metrics().also {
                it.top = scratch.top
                it.ascent = scratch.ascent
                it.descent = scratch.descent
                it.bottom = scratch.bottom
                it.leading = scratch.leading
                it.width = scratch.width
            }
            val outerWidth = when (width) {
                is TextWidth.Definite -> width.px.coerceAtLeast(0)
                TextWidth.Max -> metrics.width.coerceAtLeast(0)
                TextWidth.Min -> metrics.width.coerceAtLeast(0)
            }
            val layout = BoringLayout.make(
                text,
                paint,
                outerWidth,
                alignment,
                1f,
                0f,
                metrics,
                false,
                if (ellipsis) TextUtils.TruncateAt.END else null,
                outerWidth,
            )
            val measuredWidth = when (width) {
                is TextWidth.Definite -> width.px.coerceAtLeast(0)
                else -> boringMetrics.width.coerceAtLeast(0)
            }
            return shapedFromLayout(layout, text, measuredWidth, isBoring = true)
        }

        val targetWidthPx = when (width) {
            is TextWidth.Definite -> width.px.coerceAtLeast(0)
            TextWidth.Max -> ceil(Layout.getDesiredWidth(text, paint)).toInt().coerceAtLeast(0)
            TextWidth.Min -> minWordWidthPx(text, paint)
        }

        val builder = StaticLayout.Builder.obtain(text, 0, text.length, paint, targetWidthPx)
            .setAlignment(alignment)
            .setTextDirection(direction)
            .setIncludePad(false)
            .setMaxLines(maxLineCount)
        if (ellipsis) {
            builder.setEllipsize(TextUtils.TruncateAt.END)
            builder.setEllipsizedWidth(targetWidthPx)
        }
        if (align == TextAlign.Justify) {
            builder.setJustificationMode(Layout.JUSTIFICATION_MODE_INTER_WORD)
        }
        val layout = builder.build()
        val measuredWidth = when (width) {
            is TextWidth.Definite -> targetWidthPx
            else -> maxLineWidth(layout)
        }
        return shapedFromLayout(layout, text, measuredWidth, isBoring = false)
    }

    private fun minWordWidthPx(text: CharSequence, paint: TextPaint): Int {
        if (text.isEmpty()) return 0
        var widest = 0f
        var start = 0
        val length = text.length
        while (start < length) {
            while (start < length && text[start].isWhitespace()) start++
            var end = start
            while (end < length && !text[end].isWhitespace()) end++
            if (end > start) {
                widest = max(widest, Layout.getDesiredWidth(text, start, end, paint))
            }
            start = end
        }
        return ceil(widest).toInt().coerceAtLeast(0)
    }

    private fun maxLineWidth(layout: Layout): Int {
        var widest = 0f
        for (i in 0 until layout.lineCount) {
            widest = max(widest, layout.getLineWidth(i))
        }
        return ceil(widest).toInt().coerceAtLeast(0)
    }

    private fun shapedFromLayout(
        layout: Layout,
        text: CharSequence,
        measuredWidth: Int,
        isBoring: Boolean,
    ): ViewShapedText {
        val count = layout.lineCount
        val baselines = FloatArray(count) { layout.getLineBaseline(it).toFloat() }
        val lineEnds = IntArray(count) { layout.getLineEnd(it) }
        val lastEnd = if (count > 0) lineEnds[count - 1] else 0
        val ellipsized = count > 0 && layout.getEllipsisCount(count - 1) > 0
        val overflow = ellipsized || lastEnd < text.length
        val isLtrOrEmpty = text.isEmpty() || (count > 0 && layout.getParagraphDirection(0) == Layout.DIR_LEFT_TO_RIGHT)
        val metrics = TextMetrics(
            width = measuredWidth,
            height = layout.height.coerceAtLeast(0),
            baselines = baselines,
            lineEnds = lineEnds,
            lines = count,
            overflow = overflow,
        )
        return ViewShapedText(layout, metrics, isBoring, isLtrOrEmpty)
    }
}

/**
 * Pure-JVM deterministic shaper for headless tests running on stubbed `android.jar`.
 * Exercises the exact same [ViewTextPort], [ViewTextLayoutCache], and typography resolution paths.
 */
internal object HeadlessViewTextShaper : ViewTextShaper {
    override fun shape(
        spans: List<TextSpan>,
        recipe: TextRecipe,
        ellipsis: Boolean,
        maxLines: Int?,
        rtl: Boolean,
        width: TextWidth,
        environment: ViewTextEnvironment,
        align: TextAlign,
        batchPaints: HashMap<TextPaintTemplateKey, TextPaint>?,
    ): ViewShapedText {
        val resolved = resolveTextStyle(recipe, environment.styles, environment.metrics.controls)
        val plain = buildString { spans.forEach { append(it.text) } }
        val fontPx = spToPx(resolved.fontSizeSp, environment.density, environment.fontScale, null)
        val naturalLineH = ceil(fontPx * 1.25f).toInt().coerceAtLeast(1)
        val lineH = resolved.lineHeightSp?.let {
            val px = spToPx(it, environment.density, environment.fontScale, null)
            ceil(px).toInt().coerceAtLeast(naturalLineH)
        } ?: naturalLineH
        val trackingPx = spToPx(resolved.letterSpacingSp, environment.density, environment.fontScale, null)
        val charAdvance = (fontPx * 0.55f + trackingPx).coerceAtLeast(1f)
        val maxLineCount = maxLines?.coerceAtLeast(1) ?: Int.MAX_VALUE

        val isPlainSingle = spans.size <= 1 &&
            spans.all { it.size == null && it.weight == null && !it.italic } &&
            '\n' !in plain &&
            resolved.lineHeightSp == null

        val rawLines = plain.split('\n')
        val wrapped = ArrayList<Pair<String, Int>>()
        val constraintWidth = when (width) {
            is TextWidth.Definite -> width.px.coerceAtLeast(0)
            TextWidth.Max -> Int.MAX_VALUE
            TextWidth.Min -> {
                val longestWord = plain.split(Regex("\\s+")).maxOfOrNull { it.length } ?: 0
                ceil(longestWord * charAdvance).toInt().coerceAtLeast(1)
            }
        }
        val charsPerLine = if (constraintWidth == Int.MAX_VALUE) {
            Int.MAX_VALUE
        } else {
            (constraintWidth / charAdvance).toInt().coerceAtLeast(1)
        }

        var cursor = 0
        for ((idx, paragraph) in rawLines.withIndex()) {
            if (paragraph.isEmpty()) {
                wrapped += "" to cursor
            } else {
                var offset = 0
                while (offset < paragraph.length) {
                    val take = minOf(charsPerLine, paragraph.length - offset)
                    val end = offset + take
                    wrapped += paragraph.substring(offset, end) to (cursor + end)
                    offset = end
                }
            }
            cursor += paragraph.length + if (idx < rawLines.lastIndex) 1 else 0
        }

        val overflow = wrapped.size > maxLineCount
        val kept = if (overflow) wrapped.take(maxLineCount) else wrapped
        val count = kept.size.coerceAtLeast(1)
        val baselines = FloatArray(count) { i -> (i + 1) * lineH - lineH * 0.2f }
        val lineEnds = IntArray(count) { i -> kept.getOrNull(i)?.second ?: 0 }
        val naturalWidth = kept.maxOfOrNull { ceil(it.first.length * charAdvance).toInt() } ?: 0
        val measuredWidth = when (width) {
            is TextWidth.Definite -> width.px.coerceAtLeast(0)
            TextWidth.Max -> naturalWidth
            TextWidth.Min -> constraintWidth.coerceAtMost(naturalWidth)
        }
        val metrics = TextMetrics(
            width = measuredWidth,
            height = count * lineH,
            baselines = baselines,
            lineEnds = lineEnds,
            lines = count,
            overflow = overflow,
        )
        val alignment = layoutAlignment(align, rtl)
        val paragraphRtl = isParagraphRtl(plain, resolved.direction, rtl)
        val isBoring = canAttemptBoringLayout(
            isPlainString = isPlainSingle,
            leadingPx = resolved.lineHeightSp,
            alignment = alignment,
            direction = resolved.direction,
            rtl = rtl,
            text = plain,
            heuristicIsRtl = paragraphRtl,
        ) && count == 1 && !overflow && (width is TextWidth.Max || (width is TextWidth.Definite && naturalWidth <= width.px))
        return ViewShapedText(
            layout = null,
            metrics = metrics,
            isBoring = isBoring,
            isLtrOrEmpty = plain.isEmpty() || !paragraphRtl,
        )
    }
}

/**
 * Thread-safe [TextPort] backed by Android's [BoringLayout] and [StaticLayout].
 *
 * One port belongs to one engine and outlives Activities. Engine-thread measurements populate
 * [layoutCache] so [PerigeeTextView.onDraw] draws the exact shaped [Layout] without re-measuring.
 */
class ViewTextPort internal constructor(
    private val shaper: ViewTextShaper,
    private val defaultDisplayMetrics: DisplayMetrics? = null,
) : TextPort, AutoCloseable {
    constructor(context: Context) : this(
        shaper = AndroidViewTextShaper,
        defaultDisplayMetrics = runCatching { context.applicationContext.resources.displayMetrics }.getOrNull(),
    )

    private val lock = Any()
    private val poolLock = Any()
    private val known = ArrayDeque<ViewTextEnvironment>()

    @Volatile
    private var latest: ViewTextEnvironment? = null
    private var generation = 0

    @Volatile
    private var closed = false
    private var shapePool: ThreadPoolExecutor? = null

    val layoutCache: ViewTextLayoutCache = ViewTextLayoutCache()

    private fun acquireShapePool(): ThreadPoolExecutor? {
        if (closed) return null
        shapePool?.let { if (!it.isShutdown) return it }
        return synchronized(poolLock) {
            if (closed) return null
            shapePool?.takeIf { !it.isShutdown } ?: ThreadPoolExecutor(
                SHAPE_WORKERS - 1,
                SHAPE_WORKERS - 1,
                SHAPE_IDLE_KEEP_ALIVE_SECONDS,
                TimeUnit.SECONDS,
                LinkedBlockingQueue(),
            ) { runnable ->
                Thread(runnable, "perigee-text-shape-${workerSeq.incrementAndGet()}").apply {
                    isDaemon = true
                }
            }.apply {
                allowCoreThreadTimeOut(true)
                shapePool = this
            }
        }
    }

    /** Releases retained layout entries and shuts down this port's idle-expiring shaping workers. */
    override fun close() {
        val pool = synchronized(poolLock) {
            closed = true
            shapePool.also { shapePool = null }
        }
        pool?.shutdownNow()
        layoutCache.clear()
    }

    private val measureCounter = AtomicLong(0L)
    private val cacheHitCounter = AtomicLong(0L)
    private val drawReuseCounter = AtomicLong(0L)

    /** Total text measurements executed via [measure] / [measureBatchRequests]. */
    val measureCalls: Long get() = measureCounter.get()

    /** Total lookups satisfied from [layoutCache] without re-shaping. */
    val cacheHits: Long get() = cacheHitCounter.get()

    /** Total draw-time lookups satisfied by reusing an engine-measured layout. */
    val drawReuses: Long get() = drawReuseCounter.get()

    fun resetDiagnostics() {
        measureCounter.set(0L)
        cacheHitCounter.set(0L)
        drawReuseCounter.set(0L)
    }

    /** Returns an immutable [ViewTextEnvironment], reusing the same generation for identical inputs. */
    fun environment(
        styles: ViewTextStyles = ViewTextStyles.Default,
        density: Float,
        fontScale: Float = 1f,
        typefaces: List<Any> = emptyList(),
        controls: Map<String, ControlMetrics> = emptyMap(),
        selectionKey: String = "",
        displayMetrics: DisplayMetrics? = defaultDisplayMetrics,
    ): ViewTextEnvironment = synchronized(lock) {
        known.find { it.matches(styles, density, fontScale, typefaces, controls, selectionKey) }?.let { found ->
            known.remove(found)
            known.addLast(found)
            latest = found
            return found
        }
        val before = known.lastOrNull()
        val fontRevision = (before?.fontRevision ?: 0) +
            if (before != null && before.typefaces != typefaces) 1 else 0
        generation += 1
        val made = ViewTextEnvironment(
            styles = styles,
            density = density,
            fontScale = fontScale,
            typefaces = typefaces,
            metrics = Metrics(generation, controls),
            fontRevision = fontRevision,
            selectionKey = selectionKey,
            port = this,
            displayMetrics = displayMetrics,
        )
        known.addLast(made)
        latest = made
        if (known.size > KEPT_ENVIRONMENTS) known.removeFirst()
        made
    }

    internal fun find(generation: Int): ViewTextEnvironment {
        latest?.let { if (it.metrics.generation == generation) return it }
        return synchronized(lock) {
            for (i in known.lastIndex downTo 0) {
                val env = known[i]
                if (env.metrics.generation == generation) return env
            }
            throw TextUnavailableException("generation $generation is gone")
        }
    }

    override fun measure(request: TextRequest): TextMetrics = viewTraceSection("perigee.view.measure") {
        val env = find(request.generation)
        measureWith(request, env)
    }

    override fun measureBatch(requests: List<TextRequest>): List<TextMetrics> = measureBatchRequests(requests)

    /** Measures a batch of requests in one pass, batching cache lock acquisitions across the whole batch. */
    fun measureBatchRequests(requests: List<TextRequest>): List<TextMetrics> =
        viewTraceSection("perigee.view.measureBatch") {
            val size = requests.size
            if (size == 0) return emptyList()
            if (size == 1) return listOf(measure(requests[0]))

            val results = arrayOfNulls<TextMetrics>(size)
            val envs = arrayOfNulls<ViewTextEnvironment>(size)
            val normSpans = arrayOfNulls<List<TextSpan>>(size)
            val missIndices = IntArray(size)
            val missKeys = arrayOfNulls<Any>(size)
            var misses = 0
            var cachedGen = Int.MIN_VALUE
            var cachedEnv: ViewTextEnvironment? = null
            var hits = 0L

            // Pass 1: resolve environments & look up all hits under ONE lock acquisition.
            layoutCache.withLock {
                for (i in 0 until size) {
                    val request = requests[i]
                    val baseEnv = if (request.generation == cachedGen && cachedEnv != null) {
                        cachedEnv
                    } else {
                        find(request.generation).also {
                            cachedGen = request.generation
                            cachedEnv = it
                        }
                    }
                    val reqDensity = request.density.toFloat().takeIf { it.isFinite() && it > 0f } ?: baseEnv.density
                    val env = baseEnv.withDensity(reqDensity)
                    val densityBits = env.density.toBits()
                    envs[i] = env
                    val spans = stripSpanColors(request.spans)
                    normSpans[i] = spans
                    when (val w = request.width) {
                        is TextWidth.Definite -> {
                            val widthPx = w.px.coerceAtLeast(0)
                            val key = ViewTextLayoutKey(
                                generation = request.generation,
                                spans = spans,
                                recipe = request.recipe,
                                ellipsis = request.ellipsis,
                                maxLines = request.maxLines,
                                rtl = request.rtl,
                                widthPx = widthPx,
                                densityBits = densityBits,
                            )
                            val cached = layoutCache.lookupDefiniteUnlocked(key)
                            if (cached != null) {
                                hits++
                                val m = cached.metrics
                                results[i] = if (m.width == widthPx) {
                                    m
                                } else {
                                    TextMetrics(
                                        width = widthPx,
                                        height = m.height,
                                        baselines = m.baselines,
                                        lineEnds = m.lineEnds,
                                        lines = m.lines,
                                        overflow = m.overflow,
                                    )
                                }
                            } else {
                                missKeys[i] = key
                                missIndices[misses++] = i
                            }
                        }
                        TextWidth.Max -> {
                            val key = ViewNaturalTextKey(
                                generation = request.generation,
                                spans = spans,
                                recipe = request.recipe,
                                ellipsis = request.ellipsis,
                                maxLines = request.maxLines,
                                rtl = request.rtl,
                                densityBits = densityBits,
                            )
                            val cached = layoutCache.lookupNaturalUnlocked(key)
                            if (cached != null) {
                                hits++
                                results[i] = cached.metrics
                            } else {
                                missKeys[i] = key
                                missIndices[misses++] = i
                            }
                        }
                        TextWidth.Min -> {
                            val key = ViewNaturalTextKey(
                                generation = request.generation,
                                spans = spans,
                                recipe = request.recipe,
                                ellipsis = request.ellipsis,
                                maxLines = request.maxLines,
                                rtl = request.rtl,
                                densityBits = densityBits,
                            )
                            val cached = layoutCache.lookupMinUnlocked(key)
                            if (cached != null) {
                                hits++
                                results[i] = cached
                            } else {
                                missKeys[i] = key
                                missIndices[misses++] = i
                            }
                        }
                    }
                }
            }
            if (hits > 0L) cacheHitCounter.addAndGet(hits)
            if (misses == 0) {
                return ArrayList<TextMetrics>(size).apply {
                    for (i in 0 until size) add(results[i]!!)
                }
            }

            // Pass 2: shape all misses outside the cache lock (parallelized for batches >= 8).
            // Each worker slice shares batch-local TextPaints per style (race-free: workers drop
            // the map before Pass 3 publishes layouts to the UI thread).
            val shapedList = arrayOfNulls<ViewShapedText>(size)
            measureCounter.addAndGet(misses.toLong())
            val pool = if (misses >= 8) acquireShapePool() else null
            if (pool == null) {
                val localPaints = HashMap<TextPaintTemplateKey, TextPaint>(4)
                for (m in 0 until misses) {
                    val idx = missIndices[m]
                    val request = requests[idx]
                    val shaped = shaper.shape(
                        spans = normSpans[idx]!!,
                        recipe = request.recipe,
                        ellipsis = request.ellipsis,
                        maxLines = request.maxLines,
                        rtl = request.rtl,
                        width = request.width,
                        environment = envs[idx]!!,
                        batchPaints = localPaints,
                    )
                    shapedList[idx] = shaped
                    results[idx] = shaped.metrics
                }
            } else {
                val workers = minOf(misses, SHAPE_WORKERS)
                val chunk = (misses + workers - 1) / workers
                val latch = CountDownLatch(workers - 1)
                val failure = AtomicReference<Throwable?>(null)
                for (w in 1 until workers) {
                    val start = w * chunk
                    val end = minOf(misses, start + chunk)
                    pool.execute {
                        val workerPaints = HashMap<TextPaintTemplateKey, TextPaint>(4)
                        try {
                            for (m in start until end) {
                                if (failure.get() != null) break
                                val idx = missIndices[m]
                                val request = requests[idx]
                                val shaped = shaper.shape(
                                    spans = normSpans[idx]!!,
                                    recipe = request.recipe,
                                    ellipsis = request.ellipsis,
                                    maxLines = request.maxLines,
                                    rtl = request.rtl,
                                    width = request.width,
                                    environment = envs[idx]!!,
                                    batchPaints = workerPaints,
                                )
                                shapedList[idx] = shaped
                                results[idx] = shaped.metrics
                            }
                        } catch (t: Throwable) {
                            failure.compareAndSet(null, t)
                        } finally {
                            latch.countDown()
                        }
                    }
                }
                val mainEnd = minOf(misses, chunk)
                val mainPaints = HashMap<TextPaintTemplateKey, TextPaint>(4)
                try {
                    for (m in 0 until mainEnd) {
                        if (failure.get() != null) break
                        val idx = missIndices[m]
                        val request = requests[idx]
                        val shaped = shaper.shape(
                            spans = normSpans[idx]!!,
                            recipe = request.recipe,
                            ellipsis = request.ellipsis,
                            maxLines = request.maxLines,
                            rtl = request.rtl,
                            width = request.width,
                            environment = envs[idx]!!,
                            batchPaints = mainPaints,
                        )
                        shapedList[idx] = shaped
                        results[idx] = shaped.metrics
                    }
                } catch (t: Throwable) {
                    failure.compareAndSet(null, t)
                }
                latch.await()
                failure.get()?.let { throw it }
            }

            // Pass 3: insert all newly shaped entries under ONE lock acquisition, reusing Pass 1 keys.
            layoutCache.withLock {
                for (m in 0 until misses) {
                    val i = missIndices[m]
                    val shaped = shapedList[i] ?: continue
                    val key = missKeys[i] ?: continue
                    when (requests[i].width) {
                        is TextWidth.Definite -> layoutCache.putDefiniteUnlocked(key as ViewTextLayoutKey, shaped)
                        TextWidth.Max -> layoutCache.putNaturalUnlocked(key as ViewNaturalTextKey, shaped)
                        TextWidth.Min -> layoutCache.putMinUnlocked(key as ViewNaturalTextKey, shaped.metrics)
                    }
                }
            }

            ArrayList<TextMetrics>(size).apply {
                for (i in 0 until size) add(results[i]!!)
            }
        }

    private fun measureWith(request: TextRequest, baseEnv: ViewTextEnvironment): TextMetrics {
        val reqDensity = request.density.toFloat().takeIf { it.isFinite() && it > 0f } ?: baseEnv.density
        val env = baseEnv.withDensity(reqDensity)
        val densityBits = env.density.toBits()
        val normalizedSpans = stripSpanColors(request.spans)
        when (val w = request.width) {
            is TextWidth.Definite -> {
                val widthPx = w.px.coerceAtLeast(0)
                val key = ViewTextLayoutKey(
                    generation = request.generation,
                    spans = normalizedSpans,
                    recipe = request.recipe,
                    ellipsis = request.ellipsis,
                    maxLines = request.maxLines,
                    rtl = request.rtl,
                    widthPx = widthPx,
                    densityBits = densityBits,
                )
                layoutCache.lookupNormalized(key)?.let { cached ->
                    cacheHitCounter.incrementAndGet()
                    val m = cached.metrics
                    return if (m.width == widthPx) {
                        m
                    } else {
                        TextMetrics(
                            width = widthPx,
                            height = m.height,
                            baselines = m.baselines,
                            lineEnds = m.lineEnds,
                            lines = m.lines,
                            overflow = m.overflow,
                        )
                    }
                }
            }
            TextWidth.Max -> {
                val key = ViewNaturalTextKey(
                    generation = request.generation,
                    spans = normalizedSpans,
                    recipe = request.recipe,
                    ellipsis = request.ellipsis,
                    maxLines = request.maxLines,
                    rtl = request.rtl,
                    densityBits = densityBits,
                )
                layoutCache.lookupNaturalNormalized(key)?.let { cached ->
                    cacheHitCounter.incrementAndGet()
                    return cached.metrics
                }
            }
            TextWidth.Min -> {
                val key = ViewNaturalTextKey(
                    generation = request.generation,
                    spans = normalizedSpans,
                    recipe = request.recipe,
                    ellipsis = request.ellipsis,
                    maxLines = request.maxLines,
                    rtl = request.rtl,
                    densityBits = densityBits,
                )
                layoutCache.lookupMinNormalized(key)?.let { cached ->
                    cacheHitCounter.incrementAndGet()
                    return cached
                }
            }
        }
        measureCounter.incrementAndGet()
        val shaped = shaper.shape(
            spans = normalizedSpans,
            recipe = request.recipe,
            ellipsis = request.ellipsis,
            maxLines = request.maxLines,
            rtl = request.rtl,
            width = request.width,
            environment = env,
        )
        cacheShaped(request, normalizedSpans, shaped, densityBits)
        return shaped.metrics
    }

    private fun cacheShaped(
        request: TextRequest,
        normalizedSpans: List<TextSpan>,
        shaped: ViewShapedText,
        densityBits: Int,
    ) {
        when (val width = request.width) {
            is TextWidth.Definite -> layoutCache.putDefiniteNormalized(
                ViewTextLayoutKey(
                    generation = request.generation,
                    spans = normalizedSpans,
                    recipe = request.recipe,
                    ellipsis = request.ellipsis,
                    maxLines = request.maxLines,
                    rtl = request.rtl,
                    widthPx = width.px.coerceAtLeast(0),
                    densityBits = densityBits,
                ),
                shaped,
            )
            TextWidth.Max -> if (shaped.metrics.lines == 1 && !shaped.metrics.overflow) {
                layoutCache.putNaturalNormalized(
                    ViewNaturalTextKey(
                        generation = request.generation,
                        spans = normalizedSpans,
                        recipe = request.recipe,
                        ellipsis = request.ellipsis,
                        maxLines = request.maxLines,
                        rtl = request.rtl,
                        densityBits = densityBits,
                    ),
                    shaped,
                )
            }
            TextWidth.Min -> layoutCache.putMinNormalized(
                ViewNaturalTextKey(
                    generation = request.generation,
                    spans = normalizedSpans,
                    recipe = request.recipe,
                    ellipsis = request.ellipsis,
                    maxLines = request.maxLines,
                    rtl = request.rtl,
                    densityBits = densityBits,
                ),
                shaped.metrics,
            )
        }
    }

    /** Looks up a previously measured Android [Layout] so [PerigeeTextView.onDraw] never re-measures. */
    fun lookupLayout(key: ViewTextLayoutKey): Layout? = lookupShapedForDraw(key)?.layout

    /** Looks up a previously measured [ViewShapedText] and records cache/draw reuse counters on hit. */
    fun lookupShapedForDraw(key: ViewTextLayoutKey): ViewShapedText? {
        val hit = layoutCache.lookup(key) ?: return null
        cacheHitCounter.incrementAndGet()
        drawReuseCounter.incrementAndGet()
        return hit
    }

    /**
     * Returns the cached layout shaped on the engine thread when available, or shapes once on demand
     * (e.g. for aligned multi-line text or an uncached width) and caches the result.
     */
    fun resolveForDraw(
        environment: ViewTextEnvironment,
        spans: List<TextSpan>,
        recipe: TextRecipe,
        ellipsis: Boolean,
        maxLines: Int?,
        rtl: Boolean,
        widthPx: Int,
        align: TextAlign = TextAlign.Start,
    ): ViewShapedText {
        val key = ViewTextLayoutKey(
            generation = environment.metrics.generation,
            spans = stripSpanColors(spans),
            recipe = recipe,
            ellipsis = ellipsis,
            maxLines = maxLines,
            rtl = rtl,
            widthPx = widthPx.coerceAtLeast(0),
            align = align,
            densityBits = environment.density.toBits(),
        )
        lookupShapedForDraw(key)?.let { return it }
        // Single-line / normal-aligned text measured with default Start alignment can also be reused for LTR Justify.
        if (align == TextAlign.Justify && !rtl) {
            val defaultKey = key.copy(align = TextAlign.Start)
            layoutCache.lookup(defaultKey)?.takeIf { it.metrics.lines == 1 && it.isLtrOrEmpty }?.let {
                cacheHitCounter.incrementAndGet()
                drawReuseCounter.incrementAndGet()
                return it
            }
        }
        measureCounter.incrementAndGet()
        val shaped = shaper.shape(
            spans = key.spans,
            recipe = recipe,
            ellipsis = ellipsis,
            maxLines = maxLines,
            rtl = rtl,
            width = TextWidth.Definite(key.widthPx),
            environment = environment,
            align = align,
        )
        layoutCache.putDefinite(key, shaped)
        return shaped
    }

    companion object {
        private const val KEPT_ENVIRONMENTS = 16
        private const val SHAPE_IDLE_KEEP_ALIVE_SECONDS = 30L
        private val SHAPE_WORKERS: Int = Runtime.getRuntime().availableProcessors().coerceIn(2, 6)
        private val workerSeq = AtomicInteger(0)

        /** Creates a headless [ViewTextPort] suitable for JVM unit tests without an Android runtime. */
        internal fun headless(): ViewTextPort = ViewTextPort(HeadlessViewTextShaper)
    }
}
