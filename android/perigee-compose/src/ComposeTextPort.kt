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
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.LayoutDirection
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
data class TextStyles(val body: TextStyle, val title: TextStyle, val label: TextStyle)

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
) {
    internal val defaultBodyStyle: TextStyle = styles.body.copy(textDirection = TextDirection.Content)
    internal val defaultTitleStyle: TextStyle = styles.title.copy(textDirection = TextDirection.Content)
    internal val defaultLabelStyle: TextStyle = styles.label.copy(textDirection = TextDirection.Content)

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
            styles, density, fonts, typefaces, Metrics(generation, controls), fontRevision, selectionKey,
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

    override fun measure(request: TextRequest): TextMetrics = traceSection("perigee.measure") {
        val text = find(request.generation)
        val style = measureStyleFor(request.recipe, text)
        val spans = measureAnnotated(request.spans)
        val direction = if (request.rtl) LayoutDirection.Rtl else LayoutDirection.Ltr
        val constraints = when (val width = request.width) {
            is TextWidth.Definite -> Constraints(minWidth = width.px, maxWidth = width.px)
            TextWidth.Max -> Constraints()
            TextWidth.Min -> {
                val intrinsics = MultiParagraphIntrinsics(
                    spans, resolveDefaults(style, direction), emptyList(), text.density, fonts, softWrap = true,
                )
                Constraints(maxWidth = ceil(intrinsics.minIntrinsicWidth).toInt())
            }
        }
        // The engine has its own cache, with a limit.
        val measurer = measurers.get()
            ?: TextMeasurer(fonts, text.density, direction, cacheSize = 0).also(measurers::set)
        measurer.measure(
            text = spans,
            style = style,
            overflow = overflow(request.ellipsis),
            softWrap = true,
            maxLines = request.maxLines ?: Int.MAX_VALUE,
            placeholders = emptyList(),
            constraints = constraints,
            layoutDirection = direction,
            density = text.density,
            fontFamilyResolver = fonts,
            skipCache = true,
        ).metrics()
    }

    private companion object {
        const val KEPT = 16
    }
}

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
        recipe.leading == null && recipe.direction == Flow.Content
    ) {
        return when (recipe.role) {
            TypeRole.Body -> text.defaultBodyStyle
            TypeRole.Title -> text.defaultTitleStyle
            TypeRole.Label -> text.defaultLabelStyle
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
