package dev.perigee.compose

import android.content.Context
import androidx.compose.runtime.Immutable
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.MultiParagraphIntrinsics
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextMeasurer
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.createFontFamilyResolver
import androidx.compose.ui.text.resolveDefaults
import androidx.compose.ui.text.style.ResolvedTextDirection
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.sp
import dev.perigee.api.ControlMetrics
import dev.perigee.api.Flow
import dev.perigee.api.Metrics
import dev.perigee.api.TextMetrics
import dev.perigee.api.TextPort
import dev.perigee.api.TextRecipe
import dev.perigee.api.TextRequest
import dev.perigee.api.TextSpan
import dev.perigee.api.TextUnavailableException
import dev.perigee.api.TextWidth
import dev.perigee.api.TypeRole
import kotlin.math.ceil

@Immutable
data class TextStyles(
    val body: TextStyle,
    val title: TextStyle,
    val label: TextStyle,
    val display: TextStyle = title.copy(fontSize = 36.sp, lineHeight = 44.sp),
    val headline: TextStyle = title.copy(fontSize = 24.sp, lineHeight = 32.sp),
)

/** Everything that text depends on. It never changes, so any thread may measure with it. */
@Immutable
class TextEnvironment internal constructor(
    val styles: TextStyles,
    /** Carries the platform's font scaling, which isn't a single factor. */
    val density: Density,
    internal val fonts: FontFamily.Resolver,
    /** What the families are right now. A font that loads later changes it. */
    internal val typefaces: List<Any>,
    val metrics: Metrics,
    val fontRevision: Int,
    internal val selectionKey: String = "",
    internal val port: ComposeTextPort? = null,
) {
    internal val defaultBodyStyle: TextStyle = styles.body.copy(textDirection = TextDirection.Content)
    internal val defaultTitleStyle: TextStyle = styles.title.copy(textDirection = TextDirection.Content)
    internal val defaultLabelStyle: TextStyle = styles.label.copy(textDirection = TextDirection.Content)
    internal val defaultDisplayStyle: TextStyle = styles.display.copy(textDirection = TextDirection.Content)
    internal val defaultHeadlineStyle: TextStyle = styles.headline.copy(textDirection = TextDirection.Content)

    internal fun matches(
        styles: TextStyles,
        density: Density,
        typefaces: List<Any>,
        controls: Map<String, ControlMetrics>,
        selectionKey: String,
    ) = this.styles == styles &&
        this.density == density &&
        this.typefaces == typefaces &&
        metrics.controls == controls &&
        this.selectionKey == selectionKey
}

internal data class TextLayoutKey(
    val generation: Int,
    val spans: List<TextSpan>,
    val recipe: TextRecipe,
    val ellipsis: Boolean,
    val maxLines: Int?,
    val rtl: Boolean,
    val widthPx: Int,
)

internal data class NaturalTextKey(
    val generation: Int,
    val spans: List<TextSpan>,
    val recipe: TextRecipe,
    val ellipsis: Boolean,
    val maxLines: Int?,
    val rtl: Boolean,
)

/**
 * Thread-safe bounded LRU cache handing shaped layouts from the engine thread to the Compose UI
 * thread so texts are shaped once instead of twice.
 */
internal class TextLayoutCache<T>(maxEntries: Int = MAX_CACHED_LAYOUTS) {
    internal class Entry<T>(
        val value: T,
        val width: Int,
        val height: Int,
        val lineCount: Int,
        val hasVisualOverflow: Boolean,
        val isLtrOrEmpty: Boolean,
    ) {
        fun fitsDefinite(constraints: Constraints): Boolean =
            width in constraints.minWidth..constraints.maxWidth && height <= constraints.maxHeight

        fun fitsNatural(constraints: Constraints, rtl: Boolean): Boolean {
            if (lineCount != 1 || hasVisualOverflow) return false
            if (width > constraints.maxWidth || height > constraints.maxHeight) return false
            if (constraints.minWidth > width) return !rtl && isLtrOrEmpty
            return true
        }
    }

    private val lock = Any()
    private val definite = lruMap<TextLayoutKey, Entry<T>>(maxEntries)
    private val natural = lruMap<NaturalTextKey, Entry<T>>(maxEntries)

    fun putDefinite(key: TextLayoutKey, entry: Entry<T>) {
        synchronized(lock) { definite[key] = entry }
    }

    fun putNatural(key: NaturalTextKey, entry: Entry<T>) {
        if (entry.lineCount != 1 || entry.hasVisualOverflow) return
        synchronized(lock) { natural[key] = entry }
    }

    fun lookup(
        generation: Int,
        spans: List<TextSpan>,
        recipe: TextRecipe,
        ellipsis: Boolean,
        maxLines: Int?,
        rtl: Boolean,
        constraints: Constraints,
    ): T? {
        if (constraints.hasFixedWidth) {
            val definiteKey = TextLayoutKey(
                generation, spans, recipe, ellipsis, maxLines, rtl, constraints.maxWidth,
            )
            val hit = synchronized(lock) { definite[definiteKey] }
            if (hit != null && hit.fitsDefinite(constraints)) return hit.value
        }
        val naturalKey = NaturalTextKey(generation, spans, recipe, ellipsis, maxLines, rtl)
        val nat = synchronized(lock) { natural[naturalKey] }
        if (nat != null && nat.fitsNatural(constraints, rtl)) return nat.value
        return null
    }

    val definiteSize: Int get() = synchronized(lock) { definite.size }
    val naturalSize: Int get() = synchronized(lock) { natural.size }

    private companion object {
        const val MAX_CACHED_LAYOUTS = 512

        fun <K, V> lruMap(maxEntries: Int) = object : LinkedHashMap<K, V>(64, 0.75f, true) {
            override fun removeEldestEntry(eldest: MutableMap.MutableEntry<K, V>): Boolean = size > maxEntries
        }
    }
}

/**
 * Measures on the engine's thread with the same resources that drawing uses. One port belongs to
 * one engine and outlives its activities, so it holds nothing of theirs.
 */
class ComposeTextPort internal constructor(internal val fonts: FontFamily.Resolver) : TextPort {
    constructor(context: Context) : this(createFontFamilyResolver(context.applicationContext))

    /** Newest last. Older ones stay a while, because the engine may still ask about them. */
    private val known = ArrayDeque<TextEnvironment>()
    @Volatile
    private var latest: TextEnvironment? = null
    private var generation = 0
    private val lock = Any()
    internal val layoutCache = TextLayoutCache<TextLayoutResult>()

    /** The same inputs give the same environment, also after a rotation. */
    fun environment(
        styles: TextStyles,
        density: Density,
        typefaces: List<Any>,
        controls: Map<String, ControlMetrics>,
        selectionKey: String = "",
    ): TextEnvironment = synchronized(lock) {
        known.find { it.matches(styles, density, typefaces, controls, selectionKey) }?.let { found ->
            known.remove(found)
            known.addLast(found)
            latest = found
            return found
        }
        val before = known.lastOrNull()
        val fontRevision = (before?.fontRevision ?: 0) + if (before != null && before.typefaces != typefaces) 1 else 0
        generation += 1
        val made = TextEnvironment(
            styles, density, fonts, typefaces, Metrics(generation, controls), fontRevision, selectionKey, this,
        )
        known.addLast(made)
        latest = made
        if (known.size > KEPT) known.removeFirst()
        made
    }

    internal fun find(generation: Int): TextEnvironment {
        latest?.let { if (it.metrics.generation == generation) return it }
        return synchronized(lock) {
            for (i in known.lastIndex downTo 0) {
                val env = known[i]
                if (env.metrics.generation == generation) return env
            }
            throw TextUnavailableException("generation $generation is gone")
        }
    }

    // Not safe to share between threads, so each measuring thread gets its own.
    private val measurers = ThreadLocal<TextMeasurer>()

    private fun measurerFor(density: Density, direction: LayoutDirection): TextMeasurer =
        measurers.get() ?: TextMeasurer(fonts, density, direction, cacheSize = 0).also(measurers::set)

    private fun measureWith(request: TextRequest, text: TextEnvironment, measurer: TextMeasurer): TextMetrics {
        val style = measureStyleFor(request.recipe, text)
        val spans = measureAnnotated(request.spans)
        val direction = if (request.rtl) LayoutDirection.Rtl else LayoutDirection.Ltr
        val reqDensity = request.density.toFloat().takeIf { it.isFinite() && it > 0f } ?: text.density.density
        val effectiveDensity = if (reqDensity == text.density.density) {
            text.density
        } else {
            Density(reqDensity, text.density.fontScale)
        }
        val constraints = when (val width = request.width) {
            is TextWidth.Definite -> Constraints(minWidth = width.px, maxWidth = width.px)
            TextWidth.Max -> Constraints()
            TextWidth.Min -> {
                val intrinsics = MultiParagraphIntrinsics(
                    spans, resolveDefaults(style, direction), emptyList(), effectiveDensity, fonts, softWrap = true,
                )
                Constraints(maxWidth = ceil(intrinsics.minIntrinsicWidth).toInt())
            }
        }
        // The engine has its own cache, with a limit.
        val result = measurer.measure(
            text = spans,
            style = style,
            overflow = overflow(request.ellipsis),
            softWrap = true,
            maxLines = request.maxLines ?: Int.MAX_VALUE,
            placeholders = emptyList(),
            constraints = constraints,
            layoutDirection = direction,
            density = effectiveDensity,
            fontFamilyResolver = fonts,
            skipCache = true,
        )
        cacheResult(request, result)
        return result.metrics()
    }

    private fun cacheResult(request: TextRequest, result: TextLayoutResult) {
        when (val width = request.width) {
            is TextWidth.Definite -> layoutCache.putDefinite(
                TextLayoutKey(
                    request.generation, request.spans, request.recipe,
                    request.ellipsis, request.maxLines, request.rtl, width.px,
                ),
                result.toCacheEntry(),
            )
            TextWidth.Max -> if (result.lineCount == 1 && !result.hasVisualOverflow) {
                layoutCache.putNatural(
                    NaturalTextKey(
                        request.generation, request.spans, request.recipe,
                        request.ellipsis, request.maxLines, request.rtl,
                    ),
                    result.toCacheEntry(),
                )
            }
            TextWidth.Min -> Unit
        }
    }

    override fun measure(request: TextRequest): TextMetrics = traceSection("perigee.measure") {
        val text = find(request.generation)
        val direction = if (request.rtl) LayoutDirection.Rtl else LayoutDirection.Ltr
        measureWith(request, text, measurerFor(text.density, direction))
    }

    override fun measureBatch(requests: List<TextRequest>): List<TextMetrics> = measureBatchRequests(requests)

    /** Measures a batch of requests in one pass, reusing the thread-local measurer and generation lookup. */
    fun measureBatchRequests(requests: List<TextRequest>): List<TextMetrics> = traceSection("perigee.measureBatch") {
        if (requests.isEmpty()) return emptyList()
        var cachedGen = Int.MIN_VALUE
        var cachedEnv: TextEnvironment? = null
        var measurer = measurers.get()
        ArrayList<TextMetrics>(requests.size).apply {
            for (i in requests.indices) {
                val request = requests[i]
                val env = if (request.generation == cachedGen && cachedEnv != null) {
                    cachedEnv
                } else {
                    find(request.generation).also {
                        cachedGen = request.generation
                        cachedEnv = it
                    }
                }
                val activeMeasurer = measurer ?: measurerFor(
                    env.density, if (request.rtl) LayoutDirection.Rtl else LayoutDirection.Ltr,
                ).also { measurer = it }
                add(measureWith(request, env, activeMeasurer))
            }
        }
    }

    internal fun lookupCachedLayout(
        generation: Int,
        spans: List<TextSpan>,
        recipe: TextRecipe,
        ellipsis: Boolean,
        maxLines: Int?,
        rtl: Boolean,
        constraints: Constraints,
    ): TextLayoutResult? = layoutCache.lookup(generation, spans, recipe, ellipsis, maxLines, rtl, constraints)

    /** Returns a cached layout from the engine thread if valid for [constraints], or shapes on demand. */
    internal fun resolveForDraw(
        environment: TextEnvironment,
        spans: List<TextSpan>,
        recipe: TextRecipe,
        ellipsis: Boolean,
        maxLines: Int?,
        rtl: Boolean,
        constraints: Constraints,
        annotated: AnnotatedString,
        style: TextStyle,
    ): TextLayoutResult {
        lookupCachedLayout(
            environment.metrics.generation, spans, recipe, ellipsis, maxLines, rtl, constraints,
        )?.let { return it }
        val direction = if (rtl) LayoutDirection.Rtl else LayoutDirection.Ltr
        val measurer = measurerFor(environment.density, direction)
        return measurer.measure(
            text = annotated,
            style = style,
            overflow = overflow(ellipsis),
            softWrap = true,
            maxLines = maxLines ?: Int.MAX_VALUE,
            placeholders = emptyList(),
            constraints = constraints,
            layoutDirection = direction,
            density = environment.density,
            fontFamilyResolver = fonts,
            skipCache = true,
        )
    }

    private companion object {
        const val KEPT = 16
    }
}

private fun TextLayoutResult.toCacheEntry() = TextLayoutCache.Entry(
    value = this,
    width = size.width,
    height = size.height,
    lineCount = lineCount,
    hasVisualOverflow = hasVisualOverflow,
    isLtrOrEmpty = layoutInput.text.isEmpty() || getParagraphDirection(0) == ResolvedTextDirection.Ltr,
)

private val EMPTY_ANNOTATED = AnnotatedString("")

internal fun measureAnnotated(spans: List<TextSpan>): AnnotatedString {
    if (spans.isEmpty()) return EMPTY_ANNOTATED
    if (spans.size == 1) {
        val only = spans[0]
        if (only.size == null && only.weight == null && !only.italic) {
            return AnnotatedString(only.text)
        }
    }
    return annotated(spans)
}

internal fun measureStyleFor(recipe: TextRecipe, text: TextEnvironment): TextStyle {
    if (recipe.size == null && recipe.weight == null && recipe.tracking == null &&
        recipe.leading == null && recipe.direction == Flow.Content && !recipe.tabularNums && !recipe.emphasized
    ) {
        return when (recipe.role) {
            TypeRole.Body -> text.defaultBodyStyle
            TypeRole.Title -> text.defaultTitleStyle
            TypeRole.Label -> text.defaultLabelStyle
            TypeRole.Display -> text.defaultDisplayStyle
            TypeRole.Headline -> text.defaultHeadlineStyle
        }
    }
    return textStyleFor(recipe, text)
}

internal fun overflow(ellipsis: Boolean) = if (ellipsis) TextOverflow.Ellipsis else TextOverflow.Clip

internal fun TextLayoutResult.metrics() = TextMetrics(
    width = size.width,
    height = size.height,
    baselines = FloatArray(lineCount) { getLineBaseline(it) },
    lineEnds = IntArray(lineCount) { getLineEnd(it) },
    lines = lineCount,
    overflow = hasVisualOverflow,
)
