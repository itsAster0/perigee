package dev.perigee.compose

import android.content.Context
import androidx.compose.runtime.Immutable
import androidx.compose.ui.text.MultiParagraphIntrinsics
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextMeasurer
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.createFontFamilyResolver
import androidx.compose.ui.text.resolveDefaults
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.LayoutDirection
import dev.perigee.api.ControlMetrics
import dev.perigee.api.Metrics
import dev.perigee.api.TextMetrics
import dev.perigee.api.TextPort
import dev.perigee.api.TextRequest
import dev.perigee.api.TextUnavailableException
import dev.perigee.api.TextWidth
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
            return found
        }
        val before = known.lastOrNull()
        val fontRevision = (before?.fontRevision ?: 0) + if (before != null && before.typefaces != typefaces) 1 else 0
        generation += 1
        val made = TextEnvironment(
            styles, density, fonts, typefaces, Metrics(generation, controls), fontRevision, selectionKey,
        )
        known.addLast(made)
        if (known.size > KEPT) known.removeFirst()
        made
    }

    private fun find(generation: Int): TextEnvironment = synchronized(lock) {
        known.find { it.metrics.generation == generation }
            ?: throw TextUnavailableException("generation $generation is gone")
    }

    // Not safe to share between threads, so each measuring thread gets its own.
    private val measurers = ThreadLocal<TextMeasurer>()

    override fun measure(request: TextRequest): TextMetrics {
        val text = find(request.generation)
        val style = textStyleFor(request.recipe, text)
        val spans = annotated(request.spans)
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
        return measurer.measure(
            text = spans,
            style = style,
            overflow = overflow(request.ellipsis),
            maxLines = request.maxLines ?: Int.MAX_VALUE,
            constraints = constraints,
            layoutDirection = direction,
            density = text.density,
            fontFamilyResolver = fonts,
        ).metrics()
    }

    private companion object {
        const val KEPT = 16
    }
}

internal fun overflow(ellipsis: Boolean) = if (ellipsis) TextOverflow.Ellipsis else TextOverflow.Clip

internal fun TextLayoutResult.metrics() = TextMetrics(
    width = size.width,
    height = size.height,
    baselines = FloatArray(lineCount, ::getLineBaseline),
    lineEnds = IntArray(lineCount) { getLineEnd(it) },
    lines = lineCount,
    overflow = hasVisualOverflow,
)
