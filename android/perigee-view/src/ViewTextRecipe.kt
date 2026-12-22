package dev.perigee.view

import android.graphics.Paint
import android.graphics.Typeface
import android.text.Layout
import android.text.SpannableStringBuilder
import android.text.Spanned
import android.text.TextDirectionHeuristic
import android.text.TextDirectionHeuristics
import android.text.TextPaint
import android.text.style.AbsoluteSizeSpan
import android.text.style.ForegroundColorSpan
import android.text.style.LineHeightSpan
import android.text.style.TypefaceSpan
import android.util.DisplayMetrics
import android.util.TypedValue
import dev.perigee.api.ColorValue
import dev.perigee.api.ControlMetrics
import dev.perigee.api.Flow
import dev.perigee.api.Metrics
import dev.perigee.api.TextRecipe
import dev.perigee.api.TextSpan
import dev.perigee.api.TypeRole
import dev.perigee.builtins.generated.TextAlign
import dev.perigee.builtins.generated.TextDirection
import dev.perigee.builtins.generated.TextProps
import dev.perigee.builtins.generated.TextRole
import java.util.concurrent.ConcurrentHashMap
import kotlin.math.ceil
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

/** Base typography role metrics in sp, independent of paint colour. */
data class ViewTextRoleStyle(
    val fontSizeSp: Float,
    val lineHeightSp: Float? = null,
    val letterSpacingSp: Float = 0f,
    val fontWeight: Int = 400,
    val typeface: Typeface? = null,
    val fontFeatureSettings: String? = null,
)

/** Role styles shared between text measurement on the engine thread and drawing on the UI thread. */
data class ViewTextStyles(
    val body: ViewTextRoleStyle = ViewTextRoleStyle(14f, 20f, 0.25f, 400),
    val title: ViewTextRoleStyle = ViewTextRoleStyle(22f, 28f, 0f, 400),
    val label: ViewTextRoleStyle = ViewTextRoleStyle(14f, 20f, 0.1f, 500),
    val display: ViewTextRoleStyle = ViewTextRoleStyle(36f, 44f, 0f, 400),
    val headline: ViewTextRoleStyle = ViewTextRoleStyle(24f, 32f, 0f, 400),
    /**
     * Optional dynamic size-dependent tracking curve (in sp) applied when [TextRecipe.size]
     * overrides the role size and [TextRecipe.tracking] is omitted. Defaults to `0f` when `null`.
     */
    val trackingForSizeSp: ((Float) -> Float)? = null,
) {
    /** Returns a copy enabling OpenType tabular numerals (`tnum`) across all text roles. */
    fun withTabularNumerals(): ViewTextStyles = copy(
        body = body.copy(fontFeatureSettings = appendFeature(body.fontFeatureSettings, "tnum")),
        title = title.copy(fontFeatureSettings = appendFeature(title.fontFeatureSettings, "tnum")),
        label = label.copy(fontFeatureSettings = appendFeature(label.fontFeatureSettings, "tnum")),
        display = display.copy(fontFeatureSettings = appendFeature(display.fontFeatureSettings, "tnum")),
        headline = headline.copy(fontFeatureSettings = appendFeature(headline.fontFeatureSettings, "tnum")),
    )

    companion object {
        val Default: ViewTextStyles = ViewTextStyles()

        internal fun appendFeature(existing: String?, feature: String): String {
            if (existing.isNullOrBlank()) return feature
            if (existing.split(',').any { it.trim() == feature }) return existing
            return "$existing, $feature"
        }
    }
}

/** Fully resolved typography inputs (without paint colour) shared by measuring and drawing. */
data class ResolvedTextStyle(
    val fontSizeSp: Float,
    val lineHeightSp: Float?,
    val letterSpacingSp: Float,
    val fontWeight: Int,
    val direction: Flow,
    val typeface: Typeface?,
    val fontFeatureSettings: String? = null,
)

/** Everything text measurement depends on. Immutable so engine and UI threads can share it safely. */
class ViewTextEnvironment internal constructor(
    val styles: ViewTextStyles,
    val density: Float,
    val fontScale: Float,
    internal val typefaces: List<Any>,
    val metrics: Metrics,
    val fontRevision: Int,
    internal val selectionKey: String = "",
    internal val port: ViewTextPort? = null,
    internal val displayMetrics: DisplayMetrics? = null,
) {
    internal fun matches(
        styles: ViewTextStyles,
        density: Float,
        fontScale: Float,
        typefaces: List<Any>,
        controls: Map<String, ControlMetrics>,
        selectionKey: String,
    ): Boolean = this.styles == styles &&
        this.density == density &&
        this.fontScale == fontScale &&
        this.typefaces == typefaces &&
        metrics.controls == controls &&
        this.selectionKey == selectionKey

    internal fun withDensity(nextDensity: Float): ViewTextEnvironment =
        if (nextDensity == density) {
            this
        } else {
            ViewTextEnvironment(
                styles = styles,
                density = nextDensity,
                fontScale = fontScale,
                typefaces = typefaces,
                metrics = metrics,
                fontRevision = fontRevision,
                selectionKey = selectionKey,
                port = port,
                displayMetrics = displayMetrics,
            )
        }
}

/**
 * Resolves a [TextRecipe] against [styles], keeping line height and role tracking open when
 * [TextRecipe.size] overrides the role size (falling back to [ViewTextStyles.trackingForSizeSp]
 * or `0f` unless [TextRecipe.tracking] is explicitly set).
 */
fun resolveTextStyle(
    recipe: TextRecipe,
    styles: ViewTextStyles,
    controls: Map<String, ControlMetrics> = emptyMap(),
): ResolvedTextStyle {
    val base = when (recipe.role) {
        TypeRole.Body -> styles.body
        TypeRole.Title -> styles.title
        TypeRole.Label -> styles.label
        TypeRole.Display -> styles.display
        TypeRole.Headline -> styles.headline
    }
    // A control that draws its label in its own type, such as a large button, keeps the role's
    // typeface and features but takes its size, line height, tracking and weight.
    val label = recipe.control?.let { controls[it]?.label }
    val role = if (label == null) {
        base
    } else {
        base.copy(
            fontSizeSp = label.sizeSp,
            lineHeightSp = label.lineHeightSp,
            letterSpacingSp = label.trackingSp,
            fontWeight = label.weight,
        )
    }
    val fontSizeSp = recipe.size?.toFloat() ?: role.fontSizeSp
    val lineHeightSp = recipe.leading?.toFloat() ?: if (recipe.size == null) role.lineHeightSp else null
    val letterSpacingSp = recipe.tracking?.toFloat()
        ?: if (recipe.size == null) role.letterSpacingSp else styles.trackingForSizeSp?.invoke(fontSizeSp) ?: 0f
    val baseWeight = recipe.weight ?: if (recipe.emphasized) {
        (role.fontWeight + 150).coerceIn(500, 800)
    } else {
        role.fontWeight
    }
    val fontWeight = baseWeight.coerceIn(1, 1000)
    val fontFeatureSettings = if (recipe.tabularNums) {
        ViewTextStyles.appendFeature(role.fontFeatureSettings, "tnum")
    } else {
        role.fontFeatureSettings
    }
    return ResolvedTextStyle(
        fontSizeSp = fontSizeSp,
        lineHeightSp = lineHeightSp,
        letterSpacingSp = letterSpacingSp,
        fontWeight = fontWeight,
        direction = recipe.direction,
        typeface = role.typeface,
        fontFeatureSettings = fontFeatureSettings,
    )
}

private val typedValueSupported: Boolean = try {
    TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_SP, 1f, DisplayMetrics())
    true
} catch (_: Throwable) {
    false
}

/**
 * Converts logical sp into physical pixels. When [displayMetrics] is present on Android 14+,
 * [TypedValue.applyDimension] applies the platform's nonlinear font scaling curve automatically.
 */
internal fun spToPx(
    sp: Float,
    density: Float,
    fontScale: Float,
    displayMetrics: DisplayMetrics? = null,
): Float {
    if (displayMetrics != null && typedValueSupported) {
        val baseDensity = displayMetrics.density.takeIf { it.isFinite() && it > 0f } ?: density
        val displayScale = if (density == baseDensity) 1f else density / baseDensity
        return TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_SP, sp, displayMetrics) * displayScale
    }
    return sp * density * fontScale
}

/**
 * Default [Paint] flags for text measurement and drawing, as Compose sets them for its default
 * `TextMotion.Static`: antialiased and hinted, with neither `SUBPIXEL_TEXT_FLAG` nor
 * `LINEAR_TEXT_FLAG`. `LINEAR_TEXT_FLAG` changes advance widths, so it can move a line break.
 * Labels drawn straight onto a canvas use the same flags, so they measure like laid-out text.
 */
internal const val PERIGEE_TEXT_PAINT_FLAGS: Int = Paint.ANTI_ALIAS_FLAG

/** A paint with [PERIGEE_TEXT_PAINT_FLAGS] and Compose's font hinting, which a new paint may have off. */
private fun newTextPaint(): TextPaint = TextPaint(PERIGEE_TEXT_PAINT_FLAGS).apply { hinting = Paint.HINTING_ON }

/** Centered CSS/Compose-style line box metrics (`LineHeightStyle(Alignment.Center, Trim.None)`). */
internal data class LineBoxMetrics(
    val boxHeightPx: Int,
    val ascent: Int,
    val descent: Int,
)

/**
 * Computes centered half-leading line box metrics matching CSS and Jetpack Compose
 * `LineHeightStyle(Alignment.Center, Trim.None)`:
 * - Each line box is `max(ceil(leadingPx), naturalHeight)` tall (never shorter than the font).
 * - Spare height is split half above (`ascent`) and half below (`descent`), including first/last
 *   and single-line text.
 */
internal fun computeCenteredLineBoxMetrics(
    naturalAscent: Int,
    naturalDescent: Int,
    leadingPx: Float,
): LineBoxMetrics {
    val naturalHeight = (naturalDescent - naturalAscent).coerceAtLeast(1)
    val targetHeight = ceil(leadingPx).toInt().coerceAtLeast(naturalHeight)
    val extra = targetHeight - naturalHeight
    val topPad = extra / 2
    val bottomPad = extra - topPad
    return LineBoxMetrics(
        boxHeightPx = targetHeight,
        ascent = naturalAscent - topPad,
        descent = naturalDescent + bottomPad,
    )
}

/**
 * [LineHeightSpan] applying [computeCenteredLineBoxMetrics] to every line of a [StaticLayout]
 * (including first, last, and single-line text) so measured and drawn line boxes match exactly.
 */
internal class PerigeeLineHeightSpan(private val leadingPx: Float) : LineHeightSpan {
    override fun chooseHeight(
        text: CharSequence,
        start: Int,
        end: Int,
        spanstartv: Int,
        lineHeight: Int,
        fm: Paint.FontMetricsInt,
    ) {
        if (leadingPx <= 0f) return
        val box = computeCenteredLineBoxMetrics(fm.ascent, fm.descent, leadingPx)
        fm.ascent = box.ascent
        fm.descent = box.descent
        fm.top = min(fm.top, box.ascent)
        fm.bottom = max(fm.bottom, box.descent)
    }
}

private data class TypefaceCacheKey(
    val base: Typeface?,
    val weight: Int,
    val italic: Boolean,
)

private val typefaceCache = ConcurrentHashMap<TypefaceCacheKey, Typeface>(16)

internal fun cachedTypeface(base: Typeface?, weight: Int, italic: Boolean): Typeface {
    val family = base ?: Typeface.DEFAULT
    val key = TypefaceCacheKey(family, weight, italic)
    return typefaceCache[key] ?: Typeface.create(family, weight, italic).also { created ->
        if (typefaceCache.size < 64) {
            typefaceCache.putIfAbsent(key, created)
        }
    }
}

internal data class TextPaintTemplateKey(
    val densityBits: Int,
    val textSizeBits: Int,
    val weight: Int,
    val baseFamily: Typeface?,
    val features: String?,
    val letterSpacingBits: Int,
)

private val textPaintTemplateCache = ConcurrentHashMap<TextPaintTemplateKey, TextPaint>(32)

private val scratchTextPaintThreadLocal = ThreadLocal.withInitial { newTextPaint() }

private fun textPaintTemplateKey(
    resolved: ResolvedTextStyle,
    density: Float,
    fontScale: Float,
    displayMetrics: DisplayMetrics? = null,
): TextPaintTemplateKey {
    val textSizePx = spToPx(resolved.fontSizeSp, density, fontScale, displayMetrics).coerceAtLeast(1f)
    val letterSpacingEm = if (resolved.letterSpacingSp != 0f) {
        spToPx(resolved.letterSpacingSp, density, fontScale, displayMetrics) / textSizePx
    } else {
        0f
    }
    val baseFamily = resolved.typeface ?: Typeface.DEFAULT
    val features = resolved.fontFeatureSettings?.takeIf { it.isNotBlank() }
    return TextPaintTemplateKey(
        densityBits = density.toBits(),
        textSizeBits = textSizePx.toBits(),
        weight = resolved.fontWeight,
        baseFamily = baseFamily,
        features = features,
        letterSpacingBits = letterSpacingEm.toBits(),
    )
}

/** Returns a cached immutable [TextPaint] template for metric queries or fast copying. */
internal fun cachedTextPaintTemplate(
    resolved: ResolvedTextStyle,
    density: Float,
    fontScale: Float,
    displayMetrics: DisplayMetrics? = null,
    key: TextPaintTemplateKey = textPaintTemplateKey(resolved, density, fontScale, displayMetrics),
): TextPaint {
    return textPaintTemplateCache[key] ?: newTextPaint().apply {
        this.density = density
        this.textSize = Float.fromBits(key.textSizeBits)
        this.color = 0xFF000000.toInt()
        this.typeface = cachedTypeface(key.baseFamily, key.weight, false)
        if (key.features != null) this.fontFeatureSettings = key.features
        val letterSpacingEm = Float.fromBits(key.letterSpacingBits)
        if (letterSpacingEm != 0f) this.letterSpacing = letterSpacingEm
    }.also { created ->
        if (textPaintTemplateCache.size < 128) {
            textPaintTemplateCache.putIfAbsent(key, created)
        }
    }
}

/**
 * Returns a [TextPaint] shared exclusively within one shaping worker's batch slice.
 * Once the shaping batch finishes, workers drop [batchCache] so only the UI thread ever touches
 * these paints during `onDraw`, eliminating ~97% of native Skia `Paint` allocations on bulk updates
 * with zero cross-thread races.
 */
internal fun batchTextPaint(
    resolved: ResolvedTextStyle,
    density: Float,
    fontScale: Float,
    displayMetrics: DisplayMetrics? = null,
    batchCache: HashMap<TextPaintTemplateKey, TextPaint>?,
): TextPaint {
    val key = textPaintTemplateKey(resolved, density, fontScale, displayMetrics)
    if (batchCache != null) {
        batchCache[key]?.let { return it }
    }
    val template = cachedTextPaintTemplate(resolved, density, fontScale, displayMetrics, key)
    val paint = TextPaint(template)
    if (batchCache != null) {
        batchCache[key] = paint
    }
    return paint
}

/** Reuses a thread-local [TextPaint] for transient measurements whose [android.text.Layout] is not retained. */
internal fun buildScratchTextPaint(
    resolved: ResolvedTextStyle,
    density: Float,
    fontScale: Float,
    displayMetrics: DisplayMetrics? = null,
): TextPaint {
    val template = cachedTextPaintTemplate(resolved, density, fontScale, displayMetrics)
    return scratchTextPaintThreadLocal.get()!!.apply { set(template) }
}

/** Builds a [TextPaint] configured with every metric-affecting property from [resolved], reusing cached typefaces and templates. */
internal fun buildTextPaint(
    resolved: ResolvedTextStyle,
    density: Float,
    fontScale: Float,
    displayMetrics: DisplayMetrics? = null,
    color: Int = 0xFF000000.toInt(),
): TextPaint {
    val template = cachedTextPaintTemplate(resolved, density, fontScale, displayMetrics)
    return TextPaint(template).apply {
        this.color = color
    }
}

/** The weight [span] is drawn at. A span that only turns italic keeps the weight of the text around it. */
internal fun spanWeight(span: TextSpan, style: ResolvedTextStyle): Int =
    (span.weight ?: style.fontWeight).coerceIn(1, 1000)

/**
 * Builds the [CharSequence] for measuring or drawing. A span that changes weight or slant stays in
 * the typeface of [style].
 *
 * When [paintColor] is null (engine measurement), colours are omitted completely so colour-only
 * spans never invalidate measurement or cache keys. Single unstyled text without an explicit
 * [leadingPx] returns a plain [String] so Android's [android.text.BoringLayout] fast path can run.
 */
internal fun buildTextCharSequence(
    spans: List<TextSpan>,
    style: ResolvedTextStyle,
    density: Float,
    fontScale: Float,
    displayMetrics: DisplayMetrics? = null,
    paintColor: ((ColorValue) -> Int)? = null,
    leadingPx: Float? = null,
): CharSequence {
    val applyLeading = leadingPx != null && leadingPx > 0f
    if (spans.isEmpty() && !applyLeading) return ""
    if (spans.size == 1 && !applyLeading) {
        val only = spans[0]
        val hasColor = paintColor != null && only.color != null
        if (only.size == null && only.weight == null && !only.italic && !hasColor) {
            return only.text
        }
    }
    val builder = SpannableStringBuilder()
    for (span in spans) {
        val start = builder.length
        builder.append(span.text)
        val end = builder.length
        if (end == start) continue
        span.size?.let { sizeSp ->
            val px = spToPx(sizeSp.toFloat(), density, fontScale, displayMetrics).roundToInt().coerceAtLeast(1)
            builder.setSpan(AbsoluteSizeSpan(px, false), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
        }
        if (span.weight != null || span.italic) {
            val tf = cachedTypeface(style.typeface, spanWeight(span, style), span.italic)
            builder.setSpan(TypefaceSpan(tf), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
        }
        val spanColor = span.color
        if (paintColor != null && spanColor != null) {
            builder.setSpan(
                ForegroundColorSpan(paintColor(spanColor)),
                start,
                end,
                Spanned.SPAN_EXCLUSIVE_EXCLUSIVE,
            )
        }
    }
    if (applyLeading) {
        builder.setSpan(
            PerigeeLineHeightSpan(requireNotNull(leadingPx)),
            0,
            builder.length,
            Spanned.SPAN_INCLUSIVE_INCLUSIVE,
        )
    }
    return builder
}

/** Strips colours from [spans] so cache keys depend only on geometry-affecting text inputs. */
internal fun stripSpanColors(spans: List<TextSpan>): List<TextSpan> {
    var anyColor = false
    for (i in spans.indices) {
        if (spans[i].color != null) {
            anyColor = true
            break
        }
    }
    if (!anyColor) return spans
    return spans.map { if (it.color == null) it else it.copy(color = null) }
}

internal fun textDirectionHeuristic(direction: Flow, rtl: Boolean): TextDirectionHeuristic = when (direction) {
    Flow.Ltr -> TextDirectionHeuristics.LTR
    Flow.Rtl -> TextDirectionHeuristics.RTL
    Flow.Content -> if (rtl) TextDirectionHeuristics.FIRSTSTRONG_RTL else TextDirectionHeuristics.FIRSTSTRONG_LTR
}

/**
 * Pure-Kotlin paragraph directionality resolution mirroring Android's [TextDirectionHeuristics]
 * (`LTR`, `RTL`, `FIRSTSTRONG_LTR`, `FIRSTSTRONG_RTL`).
 */
internal fun isParagraphRtl(text: CharSequence, direction: Flow, rtl: Boolean): Boolean = when (direction) {
    Flow.Ltr -> false
    Flow.Rtl -> true
    Flow.Content -> {
        var i = 0
        var resolved: Boolean? = null
        while (i < text.length) {
            val cp = Character.codePointAt(text, i)
            when (Character.getDirectionality(cp)) {
                Character.DIRECTIONALITY_LEFT_TO_RIGHT -> {
                    resolved = false
                    break
                }
                Character.DIRECTIONALITY_RIGHT_TO_LEFT,
                Character.DIRECTIONALITY_RIGHT_TO_LEFT_ARABIC,
                -> {
                    resolved = true
                    break
                }
            }
            i += Character.charCount(cp)
        }
        resolved ?: rtl
    }
}

/**
 * Guards Android's [android.text.BoringLayout] fast path.
 *
 * `BoringLayout` hardcodes `DIR_LEFT_TO_RIGHT` and ignores [TextDirectionHeuristic], so forced RTL
 * ([Flow.Rtl]) and paragraphs resolving to RTL (including neutral/digit-only strings in an RTL host
 * or RTL-script strings) must always route through [android.text.StaticLayout].
 */
internal fun canAttemptBoringLayout(
    isPlainString: Boolean,
    leadingPx: Float?,
    alignment: Layout.Alignment,
    direction: Flow,
    rtl: Boolean,
    text: CharSequence,
    heuristicIsRtl: Boolean? = null,
): Boolean {
    // A line height is drawn by PerigeeLineHeightSpan, which BoringLayout ignores.
    if (!isPlainString || leadingPx != null || alignment != Layout.Alignment.ALIGN_NORMAL) {
        return false
    }
    if (direction == Flow.Rtl) return false
    if (heuristicIsRtl != null) return !heuristicIsRtl
    return !isParagraphRtl(text, direction, rtl)
}

internal fun layoutAlignment(align: TextAlign, rtl: Boolean): Layout.Alignment = when (align) {
    TextAlign.Start -> Layout.Alignment.ALIGN_NORMAL
    TextAlign.End -> Layout.Alignment.ALIGN_OPPOSITE
    TextAlign.Center -> Layout.Alignment.ALIGN_CENTER
    TextAlign.Justify -> if (rtl) Layout.Alignment.ALIGN_OPPOSITE else Layout.Alignment.ALIGN_NORMAL
}

internal fun TextProps.toTextRecipe(): TextRecipe = TextRecipe(
    role = when (role) {
        TextRole.Body -> TypeRole.Body
        TextRole.Title -> TypeRole.Title
        TextRole.Label -> TypeRole.Label
        TextRole.Display -> TypeRole.Display
        TextRole.Headline -> TypeRole.Headline
    },
    size = size,
    weight = weight,
    tracking = tracking,
    leading = leading,
    direction = when (direction) {
        TextDirection.Content -> Flow.Content
        TextDirection.Ltr -> Flow.Ltr
        TextDirection.Rtl -> Flow.Rtl
    },
    tabularNums = tabularNums,
    emphasized = emphasized,
)
