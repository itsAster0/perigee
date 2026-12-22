package dev.perigee.view

import android.animation.ValueAnimator
import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.RectF
import android.graphics.Typeface
import android.os.Looper
import android.text.TextPaint
import android.text.TextUtils
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import android.view.animation.LinearInterpolator
import dev.perigee.api.ColorPart
import dev.perigee.api.ColorRole
import dev.perigee.api.ControlMetrics
import dev.perigee.api.Edges
import dev.perigee.api.TextRecipe
import dev.perigee.api.TypeRole
import dev.perigee.builtins.generated.FabCodec
import dev.perigee.builtins.generated.FabProps
import dev.perigee.builtins.generated.FabSize
import dev.perigee.builtins.generated.FabVariant
import dev.perigee.builtins.generated.FloatingToolbarCodec
import dev.perigee.builtins.generated.FloatingToolbarProps
import dev.perigee.builtins.generated.LoadingIndicatorCodec
import dev.perigee.builtins.generated.LoadingIndicatorProps
import dev.perigee.builtins.generated.ProgressCodec
import dev.perigee.builtins.generated.ProgressProps
import dev.perigee.builtins.generated.ProgressShape
import dev.perigee.builtins.generated.ProgressVariant
import dev.perigee.builtins.generated.SegmentedCodec
import dev.perigee.builtins.generated.SegmentedProps
import dev.perigee.builtins.generated.SplitButtonCodec
import dev.perigee.builtins.generated.SplitButtonProps
import dev.perigee.builtins.generated.SplitButtonVariant
import android.graphics.Path
import android.graphics.PathMeasure
import kotlin.math.PI
import kotlin.math.min
import kotlin.math.roundToInt
import kotlin.math.sin

internal val VIEW_SEGMENTED_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 140f, 48f)
internal val VIEW_PROGRESS_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 40f, 40f)
internal val VIEW_LOADING_INDICATOR_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 48f, 48f)

internal fun SplitButtonVariant.metricKey(): String = "split_button.${name.lowercase()}"
internal fun FabSize.metricKey(): String = "fab.${name.lowercase()}"

internal val VIEW_SPLIT_BUTTON_METRICS: Map<String, ControlMetrics> = SplitButtonVariant.entries.associate { variant ->
    variant.metricKey() to ControlMetrics(
        inset = Edges(16f, 10f, 56f, 10f),
        minWidth = 98f,
        minHeight = 48f,
    )
}

internal val VIEW_FAB_METRICS: Map<String, ControlMetrics> = mapOf(
    FabSize.Small.metricKey() to ControlMetrics(Edges(16f, 8f, 16f, 8f), 40f, 40f),
    FabSize.Baseline.metricKey() to ControlMetrics(Edges(16f, 12f, 16f, 12f), 56f, 56f),
    FabSize.Medium.metricKey() to ControlMetrics(Edges(26f, 20f, 26f, 20f), 80f, 80f),
    FabSize.Large.metricKey() to ControlMetrics(Edges(24f, 16f, 24f, 16f), 96f, 96f),
)

internal fun parseSegmentedOptions(options: String): List<String> {
    if (options.isBlank()) return emptyList()
    val delimiter = if ('|' in options) '|' else ','
    return options.split(delimiter).map(String::trim).filter(String::isNotEmpty)
}

internal fun resolvedSegmentedIndex(options: List<String>, selected: String): Int =
    if (options.isEmpty() || selected.isEmpty()) -1 else options.indexOf(selected)

internal fun clampProgressFraction(value: Double): Float {
    if (!value.isFinite()) return 0f
    return value.toFloat().coerceIn(0f, 1f)
}

internal fun defaultProgressLabel(props: ProgressProps): String =
    props.value?.let { "${(clampProgressFraction(it) * 100f).roundToInt()}%" } ?: "Loading"

/** False off the main thread, and when the system asks for reduced motion. */
internal fun canRunViewAnimators(): Boolean =
    runCatching { Looper.myLooper() != null && ValueAnimator.areAnimatorsEnabled() }.getOrDefault(false)

// --- Segmented Control (`@perigee/segmented`) ---

/** Pure Android View segmented single-choice control with smooth sliding selection pill. */
open class PerigeeSegmentedView(context: Context) : View(context), ViewPagerFollower {
    protected var props: SegmentedProps = SegmentedCodec.initial
    protected var options: List<String> = emptyList()
    protected var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Light }
    protected var textEnv: ViewTextEnvironment? = null
    protected var hostDensity: Float = 1f
    protected var rtlMirror: Boolean = false
    protected var onChangeCallback: ((String, Int) -> Unit)? = null

    private val slide = ViewSpringAnimation(-1f, 0.002f) { invalidate() }

    /** Where the selection is on its way, or below -0.5 when nothing is selected. */
    protected val animatedIndex: Float get() = slide.value

    override val followedPager: String get() = props.follow

    override fun onPagerPosition(position: Float) = slide.snapTo(position)

    private val trackPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val borderPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE }
    private val dividerPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val pillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val labelPaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply { textAlign = Paint.Align.CENTER }
    private val rectF = RectF()

    init {
        isClickable = true
        isFocusable = true
    }

    open fun bindSegmented(node: ViewNodeScope<SegmentedProps>) {
        val nextProps = node.props
        val nextOptions = parseSegmentedOptions(nextProps.options)
        val nextIndex = resolvedSegmentedIndex(nextOptions, nextProps.selected)
        val prevIndex = resolvedSegmentedIndex(options, props.selected)

        props = nextProps
        options = nextOptions
        themeScope = node.theme
        textEnv = node.textEnvironment
        hostDensity = node.density
        rtlMirror = node.rtl
        onChangeCallback = { value, index -> node.emit(SegmentedCodec.onChange(value, index)) }

        isEnabled = !props.disabled
        isClickable = !props.disabled
        val targetAlpha = node.shared.opacity.toFloat().coerceIn(0f, 1f)
        if (alpha != targetAlpha) alpha = targetAlpha

        animateSelection(prevIndex = prevIndex, targetIndex = nextIndex)

        applyViewAccessibility(
            this,
            resolveAccessibilityMetadata(
                shared = node.shared,
                defaultLabel = props.label ?: props.selected.takeIf { it.isNotEmpty() },
                defaultRoleClassName = "android.widget.RadioGroup",
                interactive = true,
                enabled = !props.disabled,
                density = node.density,
            ),
        )
        invalidate()
    }

    open fun refreshPalette(theme: ViewTheme) {
        themeScope = theme
        invalidate()
    }

    protected fun animateSelection(prevIndex: Int, targetIndex: Int) {
        val linked = ViewPagerLinks.position(this)
        when {
            linked != null -> slide.snapTo(linked)
            targetIndex < 0 || prevIndex < 0 || !isAttachedToWindow -> slide.snapTo(targetIndex.toFloat())
            else -> slide.animateTo(targetIndex.toFloat(), themeScope.motion.fastSpatial)
        }
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        ViewPagerLinks.attach(this)
    }

    override fun onDetachedFromWindow() {
        ViewPagerLinks.detach(this)
        slide.finish()
        super.onDetachedFromWindow()
    }

    protected fun segmentIndexAt(x: Float): Int {
        if (options.isEmpty() || width <= 0) return -1
        val cellW = width.toFloat() / options.size.toFloat()
        val raw = (x / cellW).toInt().coerceIn(0, options.lastIndex)
        return if (rtlMirror) options.lastIndex - raw else raw
    }

    protected fun selectIndex(index: Int) {
        if (props.disabled || index !in options.indices) return
        onChangeCallback?.invoke(options[index], index)
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (props.disabled || options.isEmpty() || width <= 0) return super.onTouchEvent(event)
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> return true
            MotionEvent.ACTION_UP -> {
                val index = segmentIndexAt(event.x)
                if (index in options.indices) {
                    selectIndex(index)
                }
                return true
            }
        }
        return super.onTouchEvent(event)
    }

    override fun onKeyUp(keyCode: Int, event: KeyEvent?): Boolean {
        if (props.disabled || options.isEmpty()) return super.onKeyUp(keyCode, event)
        val current = resolvedSegmentedIndex(options, props.selected).coerceAtLeast(0)
        val delta = when (keyCode) {
            KeyEvent.KEYCODE_DPAD_RIGHT -> if (rtlMirror) -1 else 1
            KeyEvent.KEYCODE_DPAD_LEFT -> if (rtlMirror) 1 else -1
            KeyEvent.KEYCODE_SPACE, KeyEvent.KEYCODE_ENTER -> 1
            else -> return super.onKeyUp(keyCode, event)
        }
        val next = (current + delta + options.size) % options.size
        selectIndex(next)
        return true
    }

    override fun onDraw(canvas: Canvas) {
        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0f || h <= 0f || options.isEmpty()) return

        val fade = if (props.disabled) 0.38f else 1f
        val visualH = (40f * hostDensity).coerceAtMost(h)
        val top = (h - visualH) / 2f
        val bottom = top + visualH
        val radius = visualH / 2f

        val surface = themeScope.resolve(ColorRole.Surface, ColorPart.Fill)
        val surfaceInk = themeScope.resolve(ColorRole.Surface, ColorPart.Ink)
        val tonal = themeScope.palette.tonal
        val tonalInk = themeScope.palette.tonalInk
        val outline = themeScope.palette.outline

        // Container background & outline.
        trackPaint.color = argbWithAlpha(surface, fade)
        rectF.set(0f, top, w, bottom)
        canvas.drawRoundRect(rectF, radius, radius, trackPaint)

        computeBorderGeometry(w, visualH, 1f * hostDensity, radius)?.let { g ->
            borderPaint.color = argbWithAlpha(outline, fade * 0.7f)
            borderPaint.strokeWidth = g.strokeWidth
            rectF.set(g.left, top + g.top, g.right, top + g.bottom)
            canvas.drawRoundRect(rectF, g.cornerRadius, g.cornerRadius, borderPaint)
        }

        val count = options.size
        val cellW = w / count.toFloat()
        val selectedIndex = resolvedSegmentedIndex(options, props.selected)

        // Subtle dividers between segments.
        val divW = 1f * hostDensity
        dividerPaint.color = argbWithAlpha(outline, fade * 0.35f)
        for (i in 1 until count) {
            val x = cellW * i
            canvas.drawRect(x - divW / 2f, top + 6f * hostDensity, x + divW / 2f, bottom - 6f * hostDensity, dividerPaint)
        }

        // Animated active selection pill.
        if (selectedIndex in 0 until count) {
            val logicalPos = if (animatedIndex > -0.5f) animatedIndex.coerceIn(0f, (count - 1).toFloat()) else selectedIndex.toFloat()
            val visualPos = if (rtlMirror) (count - 1).toFloat() - logicalPos else logicalPos
            val inset = 2f * hostDensity
            val pillLeft = visualPos * cellW + inset
            val pillRight = (visualPos + 1f) * cellW - inset
            val pillRadius = ((visualH - inset * 2f) / 2f).coerceAtLeast(0f)
            pillPaint.color = argbWithAlpha(tonal, fade)
            rectF.set(pillLeft, top + inset, pillRight, bottom - inset)
            canvas.drawRoundRect(rectF, pillRadius, pillRadius, pillPaint)
        }

        // Option labels.
        val env = textEnv
        val style = resolveTextStyle(TextRecipe(TypeRole.Label), env?.styles ?: ViewTextStyles.Default)
        labelPaint.textSize = spToPx(style.fontSizeSp, hostDensity, env?.fontScale ?: 1f, env?.displayMetrics)
        val fm = labelPaint.fontMetrics
        val baseline = top + visualH / 2f - (fm.ascent + fm.descent) / 2f
        val maxTextW = (cellW - 12f * hostDensity).coerceAtLeast(0f)

        for (i in 0 until count) {
            val isSelected = i == selectedIndex
            val visualIdx = if (rtlMirror) count - 1 - i else i
            val cx = cellW * (visualIdx + 0.5f)
            labelPaint.color = argbWithAlpha(if (isSelected) tonalInk else surfaceInk, fade)
            labelPaint.typeface = resolvedLabelTypeface(env, if (isSelected) 600 else 400)
            val drawn = TextUtils.ellipsize(options[i], labelPaint, maxTextW, TextUtils.TruncateAt.END).toString()
            canvas.drawText(drawn, cx, baseline, labelPaint)
        }
    }
}

internal object ViewSegmentedBinding : ViewComponentBinding<SegmentedProps> {
    override val codec = SegmentedCodec
    override val id = ViewBuiltinsPlugin.SEGMENTED
    override val design = ViewBuiltinsPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "focus", "keyboard", "selection")
    override val metrics = mapOf("segmented" to VIEW_SEGMENTED_METRICS)

    override fun createView(context: Context): View = PerigeeSegmentedView(context)

    override fun updateView(view: View, node: ViewNodeScope<SegmentedProps>) {
        (view as PerigeeSegmentedView).bindSegmented(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<SegmentedProps>) {
        (view as PerigeeSegmentedView).refreshPalette(node.theme)
    }
}

// --- Progress Indicator (`@perigee/progress`) ---

/** Pure Android View linear and circular progress indicator (determinate and indeterminate). */
open class PerigeeProgressView(context: Context) : View(context) {
    protected var props: ProgressProps = ProgressCodec.initial
    protected var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Light }
    protected var hostDensity: Float = 1f
    protected var rtlMirror: Boolean = false
    protected var indeterminatePhase: Float = 0f
    private var indeterminateAnimator: ValueAnimator? = null
    private val shown = ViewSpringAnimation(0f, 0.001f) { invalidate() }

    /** The determinate fraction to draw now, on its way to the real one. */
    protected val shownFraction: Float get() = shown.value.coerceIn(0f, 1f)

    private fun syncFraction() {
        val value = props.value
        when {
            // The next determinate value grows from nothing again.
            value == null -> shown.snapTo(0f)
            props.animate -> shown.animateTo(clampProgressFraction(value), themeScope.motion.slowEffects)
            else -> shown.snapTo(clampProgressFraction(value))
        }
    }

    private val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeCap = Paint.Cap.ROUND
        strokeJoin = Paint.Join.ROUND
    }
    private val rectF = RectF()
    protected val progressShapePath = Path()
    protected val progressSegmentPath = Path()

    open fun bindProgress(node: ViewNodeScope<ProgressProps>) {
        props = node.props
        themeScope = node.theme
        hostDensity = node.density
        rtlMirror = node.rtl

        val targetAlpha = node.shared.opacity.toFloat().coerceIn(0f, 1f)
        if (alpha != targetAlpha) alpha = targetAlpha

        applyViewAccessibility(
            this,
            resolveAccessibilityMetadata(
                shared = node.shared,
                defaultLabel = props.label ?: defaultProgressLabel(props),
                defaultRoleClassName = "android.widget.ProgressBar",
                interactive = false,
                enabled = true,
                density = node.density,
            ),
        )
        syncIndeterminateAnimation()
        syncFraction()
        invalidate()
    }

    open fun refreshPalette(theme: ViewTheme) {
        themeScope = theme
        invalidate()
    }

    protected open fun resolveIndicatorColors(): Pair<Int, Int> {
        val custom = props.color?.let(themeScope::resolve)
        val active = custom ?: themeScope.resolve(ColorRole.Accent, ColorPart.Fill)
        val customTrack = props.trackColor?.let(themeScope::resolve)
        val track = customTrack ?: if (custom != null) argbWithAlpha(custom, 0.22f) else themeScope.resolve(ColorRole.Secondary, ColorPart.Fill)
        return active to track
    }

    protected fun resolvedLinearStrokePx(defaultDp: Float, h: Float): Float {
        val dp = props.strokeWidth?.toFloat() ?: defaultDp
        return (dp * hostDensity).coerceAtMost(h).coerceAtLeast(1f)
    }

    protected fun resolvedCircularStrokePx(defaultDp: Float, minDim: Float): Float {
        val dp = props.strokeWidth?.toFloat() ?: defaultDp
        return (dp * hostDensity).coerceAtMost(minDim / 2f).coerceAtLeast(1.5f)
    }

    private fun syncIndeterminateAnimation() {
        val shouldAnimate = props.value == null && isAttachedToWindow && canRunViewAnimators()
        if (!shouldAnimate) {
            stopAnimation()
            return
        }
        if (indeterminateAnimator?.isRunning == true) return
        stopAnimation()
        indeterminateAnimator = ValueAnimator.ofFloat(0f, 1f).apply {
            duration = 1350L
            repeatCount = ValueAnimator.INFINITE
            repeatMode = ValueAnimator.RESTART
            interpolator = LinearInterpolator()
            addUpdateListener { animator ->
                indeterminatePhase = animator.animatedValue as Float
                invalidate()
            }
            start()
        }
    }

    private fun stopAnimation() {
        indeterminateAnimator?.cancel()
        indeterminateAnimator = null
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        syncIndeterminateAnimation()
    }

    override fun onDetachedFromWindow() {
        stopAnimation()
        shown.finish()
        super.onDetachedFromWindow()
    }

    override fun onDraw(canvas: Canvas) {
        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0f || h <= 0f) return

        val (activeColor, trackColor) = resolveIndicatorColors()
        when (props.variant) {
            ProgressVariant.Linear -> drawLinear(canvas, w, h, activeColor, trackColor)
            ProgressVariant.Circular -> drawCircular(canvas, w, h, activeColor, trackColor)
        }
    }

    protected open fun drawLinear(canvas: Canvas, w: Float, h: Float, activeColor: Int, trackColor: Int) {
        val trackH = resolvedLinearStrokePx(4f, h)
        val top = (h - trackH) / 2f
        val bottom = top + trackH
        val r = trackH / 2f

        fillPaint.color = trackColor
        rectF.set(0f, top, w, bottom)
        canvas.drawRoundRect(rectF, r, r, fillPaint)

        fillPaint.color = activeColor
        val value = props.value
        if (value != null) {
            val fraction = shownFraction
            val fillW = w * fraction
            if (fillW > 0f) {
                if (rtlMirror) {
                    rectF.set(w - fillW, top, w, bottom)
                } else {
                    rectF.set(0f, top, fillW, bottom)
                }
                canvas.drawRoundRect(rectF, r, r, fillPaint)
            }
        } else {
            val pillW = w * 0.36f
            val travel = w + pillW
            val head = indeterminatePhase * travel - pillW
            val left = head.coerceIn(0f, w)
            val right = (head + pillW).coerceIn(0f, w)
            if (right > left) {
                if (rtlMirror) {
                    rectF.set(w - right, top, w - left, bottom)
                } else {
                    rectF.set(left, top, right, bottom)
                }
                canvas.drawRoundRect(rectF, r, r, fillPaint)
            }
        }
        drawLinearThresholdMarker(canvas, w, h, top, bottom)
    }

    protected fun drawLinearThresholdMarker(canvas: Canvas, w: Float, h: Float, barTop: Float, barBottom: Float) {
        val threshold = props.threshold ?: return
        if (!threshold.isFinite()) return
        val frac = threshold.toFloat().coerceIn(0f, 1f)
        val x = if (rtlMirror) w * (1f - frac) else w * frac
        val markerW = (2f * hostDensity).coerceAtLeast(1.5f)
        val extend = 2f * hostDensity
        val mTop = (barTop - extend).coerceAtLeast(0f)
        val mBottom = (barBottom + extend).coerceAtMost(h)
        fillPaint.color = argbWithAlpha(themeScope.resolve(ColorRole.Surface, ColorPart.Ink), 0.7f)
        rectF.set(x - markerW * 0.5f, mTop, x + markerW * 0.5f, mBottom)
        canvas.drawRoundRect(rectF, markerW * 0.5f, markerW * 0.5f, fillPaint)
    }

    protected open fun drawCircular(canvas: Canvas, w: Float, h: Float, activeColor: Int, trackColor: Int) {
        val minDim = min(w, h)
        val strokeW = resolvedCircularStrokePx(4f, minDim)
        val shapeKind = progressShapeToShapeKind(props.shape)
        if (shapeKind != null && drawShapedCircularProgress(
                canvas = canvas,
                w = w,
                h = h,
                strokeW = strokeW,
                shapeKind = shapeKind,
                activeColor = activeColor,
                trackColor = trackColor,
                value = props.value,
                shownFraction = shownFraction,
                indeterminatePhase = indeterminatePhase,
                paint = strokePaint,
                shapePath = progressShapePath,
                segmentPath = progressSegmentPath,
            )
        ) {
            return
        }
        val diameter = (minDim - strokeW).coerceAtLeast(1f)
        val left = (w - diameter) / 2f
        val top = (h - diameter) / 2f
        rectF.set(left, top, left + diameter, top + diameter)

        strokePaint.strokeWidth = strokeW
        strokePaint.color = trackColor
        canvas.drawOval(rectF, strokePaint)

        strokePaint.color = activeColor
        val value = props.value
        if (value != null) {
            val sweep = 360f * shownFraction
            if (sweep > 0f) {
                canvas.drawArc(rectF, -90f, sweep, false, strokePaint)
            }
        } else {
            val startAngle = indeterminatePhase * 360f - 90f
            val sweepAngle = 64f + 180f * sin(indeterminatePhase * PI).toFloat()
            canvas.drawArc(rectF, startAngle, sweepAngle, false, strokePaint)
        }
    }
}

internal fun progressShapeToShapeKind(shape: ProgressShape): dev.perigee.api.ShapeKind? = when (shape) {
    ProgressShape.Circle -> null
    ProgressShape.Pill -> dev.perigee.api.ShapeKind.Pill
    ProgressShape.Cookie12 -> dev.perigee.api.ShapeKind.Cookie12
    ProgressShape.Cookie9 -> dev.perigee.api.ShapeKind.Cookie9
    ProgressShape.Cookie7 -> dev.perigee.api.ShapeKind.Cookie7
    ProgressShape.Cookie6 -> dev.perigee.api.ShapeKind.Cookie6
    ProgressShape.Cookie4 -> dev.perigee.api.ShapeKind.Cookie4
    ProgressShape.Sunny -> dev.perigee.api.ShapeKind.Sunny
    ProgressShape.Clover4 -> dev.perigee.api.ShapeKind.Clover4
    ProgressShape.Clover8 -> dev.perigee.api.ShapeKind.Clover8
    ProgressShape.SoftBurst -> dev.perigee.api.ShapeKind.SoftBurst
    ProgressShape.Oval -> dev.perigee.api.ShapeKind.Oval
    ProgressShape.Diamond -> dev.perigee.api.ShapeKind.Diamond
    ProgressShape.Pentagon -> dev.perigee.api.ShapeKind.Pentagon
    ProgressShape.Gem -> dev.perigee.api.ShapeKind.Gem
    ProgressShape.Flower -> dev.perigee.api.ShapeKind.Flower
    ProgressShape.Burst -> dev.perigee.api.ShapeKind.Burst
    ProgressShape.Heart -> dev.perigee.api.ShapeKind.Heart
}

/**
 * Draws a circular progress indicator following an organic M3 shape outline via [PathMeasure].
 * Returns `false` if the shape path could not be built (caller falls back to a circle).
 */
internal fun drawShapedCircularProgress(
    canvas: Canvas,
    w: Float,
    h: Float,
    strokeW: Float,
    shapeKind: dev.perigee.api.ShapeKind,
    activeColor: Int,
    trackColor: Int,
    value: Double?,
    shownFraction: Float,
    indeterminatePhase: Float,
    paint: Paint,
    shapePath: Path,
    segmentPath: Path,
): Boolean {
    val minDim = min(w, h)
    val box = (minDim - strokeW).coerceAtLeast(1f)
    val left = (w - box) * 0.5f
    val top = (h - box) * 0.5f
    if (!Material3ExpressiveShapes.buildOrganicShapePath(shapeKind, left, top, box, box, shapePath)) {
        return false
    }
    val measure = PathMeasure(shapePath, false)
    val totalLen = measure.length
    if (totalLen <= 0.5f) return false

    paint.strokeWidth = strokeW
    paint.color = trackColor
    canvas.drawPath(shapePath, paint)

    val startDist: Float
    val segLen: Float
    if (value != null) {
        startDist = 0f
        segLen = totalLen * shownFraction.coerceIn(0f, 1f)
    } else {
        startDist = (indeterminatePhase % 1f).let { if (it < 0f) it + 1f else it } * totalLen
        segLen = totalLen * (0.18f + 0.45f * sin(indeterminatePhase * PI).toFloat()).coerceIn(0.08f, 0.85f)
    }
    if (segLen <= 0.5f) return true

    paint.color = activeColor
    segmentPath.reset()
    val endDist = startDist + segLen
    if (endDist <= totalLen) {
        measure.getSegment(startDist, endDist, segmentPath, true)
    } else {
        measure.getSegment(startDist, totalLen, segmentPath, true)
        measure.getSegment(0f, endDist - totalLen, segmentPath, true)
    }
    canvas.drawPath(segmentPath, paint)
    return true
}

internal object ViewProgressBinding : ViewComponentBinding<ProgressProps> {
    override val codec = ProgressCodec
    override val id = ViewBuiltinsPlugin.PROGRESS
    override val design = ViewBuiltinsPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "progress")
    override val variants = ProgressVariant.entries.map { it.name.lowercase() }
    override val metrics = mapOf("progress" to VIEW_PROGRESS_METRICS)

    override fun createView(context: Context): View = PerigeeProgressView(context)

    override fun updateView(view: View, node: ViewNodeScope<ProgressProps>) {
        (view as PerigeeProgressView).bindProgress(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<ProgressProps>) {
        (view as PerigeeProgressView).refreshPalette(node.theme)
    }
}

// --- Shared Geometric Icon Painter (Zero Vector Asset Dependencies) ---

internal fun drawExpressiveIcon(
    canvas: Canvas,
    icon: String,
    cx: Float,
    cy: Float,
    sizePx: Float,
    color: Int,
    strokePaint: Paint,
    textPaint: TextPaint,
    path: Path,
) {
    ViewVectorIcons.draw(
        canvas = canvas,
        name = icon,
        cx = cx,
        cy = cy,
        sizePx = sizePx,
        color = color,
        filled = false,
        paint = strokePaint,
        textPaint = textPaint,
        path = path,
    )
}

// --- LoadingIndicator (`@perigee/loading-indicator`) ---

/** Pure Android View loading indicator with optional circular container and smooth morphing shape. */
open class PerigeeLoadingIndicatorView(context: Context) : View(context) {
    protected var props: LoadingIndicatorProps = LoadingIndicatorCodec.initial
    protected var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Light }
    protected var hostDensity: Float = 1f
    protected var morphStep: Int = 0
    protected var morphProgress: Float = 0f
    /** `morphRotationTargetAngle`: a quarter turn per finished morph, kept within one turn. */
    protected var morphRotationDeg: Float = 90f
    protected var globalRotationDeg: Float = 0f

    private var morphAnimator: ValueAnimator? = null
    private var rotationAnimator: ValueAnimator? = null
    protected val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    protected val shapePath = Path()

    open fun bindLoadingIndicator(node: ViewNodeScope<LoadingIndicatorProps>) {
        props = node.props
        themeScope = node.theme
        hostDensity = node.density
        val targetAlpha = node.shared.opacity.toFloat().coerceIn(0f, 1f)
        if (alpha != targetAlpha) alpha = targetAlpha

        applyViewAccessibility(
            this,
            resolveAccessibilityMetadata(
                shared = node.shared,
                defaultLabel = props.label ?: "Loading",
                defaultRoleClassName = "android.widget.ProgressBar",
                interactive = false,
                enabled = true,
                density = node.density,
            ),
        )
        syncAnimations()
        invalidate()
    }

    open fun refreshPalette(theme: ViewTheme) {
        themeScope = theme
        invalidate()
    }

    private fun syncAnimations() {
        val shouldAnimate = isAttachedToWindow && canRunViewAnimators()
        if (!shouldAnimate) {
            stopAnimations()
            return
        }
        if (morphAnimator == null) {
            morphAnimator = ValueAnimator.ofFloat(0f, 1f).apply {
                duration = Material3ExpressiveShapes.MORPH_INTERVAL_MS
                repeatCount = ValueAnimator.INFINITE
                repeatMode = ValueAnimator.RESTART
                interpolator = Material3ExpressiveShapes.MorphInterpolator
                addListener(object : android.animation.AnimatorListenerAdapter() {
                    override fun onAnimationRepeat(animation: android.animation.Animator) {
                        morphStep = (morphStep + 1) % Material3ExpressiveShapes.IndeterminateSequence.size
                        morphRotationDeg = (morphRotationDeg + 90f) % 360f
                    }
                })
                addUpdateListener { anim ->
                    morphProgress = anim.animatedValue as Float
                    invalidate()
                }
                start()
            }
        }
        if (rotationAnimator == null) {
            rotationAnimator = ValueAnimator.ofFloat(0f, 360f).apply {
                duration = Material3ExpressiveShapes.GLOBAL_ROTATION_DURATION_MS
                repeatCount = ValueAnimator.INFINITE
                repeatMode = ValueAnimator.RESTART
                interpolator = LinearInterpolator()
                addUpdateListener { anim ->
                    globalRotationDeg = anim.animatedValue as Float
                }
                start()
            }
        }
    }

    private fun stopAnimations() {
        morphAnimator?.cancel()
        morphAnimator = null
        rotationAnimator?.cancel()
        rotationAnimator = null
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        syncAnimations()
    }

    override fun onDetachedFromWindow() {
        stopAnimations()
        super.onDetachedFromWindow()
    }

    protected open fun resolveContainerAndIndicatorColors(): Pair<Int, Int> {
        val custom = props.color?.let(themeScope::resolve)
        val container = themeScope.palette.tonal
        val indicator = custom ?: if (props.contained) {
            themeScope.palette.tonalInk
        } else {
            themeScope.resolve(ColorRole.Accent, ColorPart.Fill)
        }
        return container to indicator
    }

    override fun onDraw(canvas: Canvas) {
        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0f || h <= 0f) return

        val (containerColor, indicatorColor) = resolveContainerAndIndicatorColors()
        val cx = w / 2f
        val cy = h / 2f
        val containerDiameter = min(w, h)

        if (props.contained) {
            fillPaint.color = containerColor
            canvas.drawCircle(cx, cy, containerDiameter / 2f, fillPaint)
        }

        val activeDiameter = containerDiameter * Material3ExpressiveShapes.ACTIVE_INDICATOR_SCALE
        val rotation = morphProgress * 90f + morphRotationDeg + globalRotationDeg
        Material3ExpressiveShapes.buildMorphedPath(
            fromIndex = morphStep,
            progress = morphProgress,
            centerX = cx,
            centerY = cy,
            diameter = activeDiameter,
            rotationDeg = rotation,
            outPath = shapePath,
        )
        fillPaint.color = indicatorColor
        canvas.drawPath(shapePath, fillPaint)
    }
}

internal object ViewLoadingIndicatorBinding : ViewComponentBinding<LoadingIndicatorProps> {
    override val codec = LoadingIndicatorCodec
    override val id = ViewBuiltinsPlugin.LOADING_INDICATOR
    override val design = ViewBuiltinsPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "progress")
    override val metrics = mapOf("loading_indicator" to VIEW_LOADING_INDICATOR_METRICS)

    override fun createView(context: Context): View = PerigeeLoadingIndicatorView(context)

    override fun updateView(view: View, node: ViewNodeScope<LoadingIndicatorProps>) {
        (view as PerigeeLoadingIndicatorView).bindLoadingIndicator(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<LoadingIndicatorProps>) {
        (view as PerigeeLoadingIndicatorView).refreshPalette(node.theme)
    }
}

// --- FloatingToolbar (`@perigee/floating-toolbar`) ---

/** Pure Android View floating pill toolbar container for contextual action buttons. */
open class PerigeeFloatingToolbarView(context: Context) : PerigeeCanvasGroup(context) {
    protected var props: FloatingToolbarProps = FloatingToolbarCodec.initial
    protected val pillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    protected val rimPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE }
    protected val pillRect = RectF()

    override val alwaysDrawsSelf: Boolean get() = true

    init {
        setWillNotDraw(false)
        clipChildren = true
    }

    open fun bindToolbar(node: ViewNodeScope<FloatingToolbarProps>) {
        props = node.props
        applySharedStyle(node.shared, node.theme, node.density)
        elevation = if (props.docked) 0f else 4f * node.density
        applyViewAccessibility(
            this,
            resolveAccessibilityMetadata(node.shared, defaultRoleClassName = "android.widget.Toolbar", density = node.density),
        )
    }

    protected open fun resolveToolbarColors(theme: ViewTheme): Pair<Int, Int> =
        if (props.vibrant) {
            theme.palette.tonal to argbWithAlpha(theme.resolve(ColorRole.Accent, ColorPart.Fill), 0.24f)
        } else {
            theme.resolve(ColorRole.Surface, ColorPart.Fill) to argbWithAlpha(theme.palette.outline, 0.25f)
        }

    override fun onDraw(canvas: Canvas) {
        val w = width.toFloat()
        val h = height.toFloat()
        val theme = themeScope
        if (theme != null && w > 0f && h > 0f) {
            // A docked toolbar is a flat bar with square corners.
            val radius = if (props.docked) 0f else (min(w, h) / 2f).coerceAtLeast(0f)
            val (fill, rim) = resolveToolbarColors(theme)
            pillPaint.color = fill
            pillRect.set(0f, 0f, w, h)
            canvas.drawRoundRect(pillRect, radius, radius, pillPaint)
            if (rim != 0) computeBorderGeometry(w, h, 1f * hostDensity, radius)?.let { g ->
                rimPaint.color = rim
                rimPaint.strokeWidth = g.strokeWidth
                pillRect.set(g.left, g.top, g.right, g.bottom)
                canvas.drawRoundRect(pillRect, g.cornerRadius, g.cornerRadius, rimPaint)
            }
        }
        super.onDraw(canvas)
    }
}

internal object ViewFloatingToolbarBinding : ViewComponentBinding<FloatingToolbarProps> {
    override val codec = FloatingToolbarCodec
    override val id = ViewBuiltinsPlugin.FLOATING_TOOLBAR
    override val design = ViewBuiltinsPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "toolbar")

    override fun createView(context: Context): View = PerigeeFloatingToolbarView(context)

    override fun updateView(view: View, node: ViewNodeScope<FloatingToolbarProps>) {
        (view as PerigeeFloatingToolbarView).bindToolbar(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<FloatingToolbarProps>) {
        (view as PerigeeFloatingToolbarView).refreshSharedPalette()
    }
}

// --- SplitButton (`@perigee/split-button`) ---

internal fun resolveSplitButtonColors(variant: SplitButtonVariant, theme: ViewTheme): ViewButtonColors {
    val fill = theme.resolve(ColorRole.Accent, ColorPart.Fill)
    val ink = theme.resolve(ColorRole.Accent, ColorPart.Ink)
    val palette = theme.palette
    return when (variant) {
        SplitButtonVariant.Filled -> ViewButtonColors(fill, ink, null)
        SplitButtonVariant.Tonal -> if (theme.overrides(ColorRole.Accent)) {
            ViewButtonColors(fill, ink, null)
        } else {
            ViewButtonColors(palette.tonal, palette.tonalInk, null)
        }
        SplitButtonVariant.Outlined -> ViewButtonColors(0x00000000, fill, palette.outline)
    }
}

/** Pure Android View split button with connected leading primary action and trailing chevron toggle. */
open class PerigeeSplitButtonView(context: Context) : View(context) {
    protected var props: SplitButtonProps = SplitButtonCodec.initial
    protected var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Light }
    protected var textEnv: ViewTextEnvironment? = null
    protected var hostDensity: Float = 1f
    protected var rtlMirror: Boolean = false
    protected var onPressCallback: (() -> Unit)? = null
    protected var onToggleCallback: ((Boolean) -> Unit)? = null
    protected var pressedHalf: Int = 0 // 0 = none, 1 = leading, 2 = trailing

    protected val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    protected val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE }
    protected val chevronPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeCap = Paint.Cap.ROUND
        strokeJoin = Paint.Join.ROUND
    }
    protected val labelPaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
        textAlign = Paint.Align.CENTER
        typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
    }
    protected val shapePath = Path()
    protected val chevronPath = Path()
    protected val rectF = RectF()

    init {
        isClickable = true
        isFocusable = true
    }

    open fun bindSplitButton(node: ViewNodeScope<SplitButtonProps>) {
        props = node.props
        themeScope = node.theme
        textEnv = node.textEnvironment
        hostDensity = node.density
        rtlMirror = node.rtl
        onPressCallback = { node.emit(SplitButtonCodec.onPress()) }
        onToggleCallback = { next -> node.emit(SplitButtonCodec.onToggle(next)) }

        isEnabled = !props.disabled
        isClickable = !props.disabled
        val targetAlpha = node.shared.opacity.toFloat().coerceIn(0f, 1f)
        if (alpha != targetAlpha) alpha = targetAlpha

        applyViewAccessibility(
            this,
            resolveAccessibilityMetadata(
                shared = node.shared,
                defaultLabel = props.label,
                defaultRoleClassName = "android.widget.Button",
                interactive = true,
                enabled = !props.disabled,
                density = node.density,
            ),
        )
        invalidate()
    }

    open fun refreshPalette(theme: ViewTheme) {
        themeScope = theme
        invalidate()
    }

    protected open fun trailingWidthPx(): Float = (44f * hostDensity).coerceAtMost(width * 0.42f)

    protected fun hitHalf(x: Float): Int {
        val trailingW = trailingWidthPx()
        val isTrailing = if (rtlMirror) x <= trailingW else x >= width - trailingW
        return if (isTrailing) 2 else 1
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (props.disabled || width <= 0) return super.onTouchEvent(event)
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                pressedHalf = hitHalf(event.x)
                onHalfPressStateChanged(pressedHalf)
                invalidate()
                return true
            }
            MotionEvent.ACTION_UP -> {
                val target = hitHalf(event.x)
                val matched = target == pressedHalf
                pressedHalf = 0
                onHalfPressStateChanged(0)
                invalidate()
                if (matched) {
                    if (target == 2) onToggleCallback?.invoke(!props.expanded)
                    else onPressCallback?.invoke()
                }
                return true
            }
            MotionEvent.ACTION_CANCEL -> {
                pressedHalf = 0
                onHalfPressStateChanged(0)
                invalidate()
                return true
            }
        }
        return super.onTouchEvent(event)
    }

    protected open fun onHalfPressStateChanged(half: Int) {}

    override fun onKeyUp(keyCode: Int, event: KeyEvent?): Boolean {
        if (!props.disabled && (keyCode == KeyEvent.KEYCODE_ENTER || keyCode == KeyEvent.KEYCODE_SPACE)) {
            onPressCallback?.invoke()
            return true
        }
        return super.onKeyUp(keyCode, event)
    }

    protected fun drawChevron(canvas: Canvas, cx: Float, cy: Float, color: Int, rotationDeg: Float, scale: Float = 1f) {
        val s = 4.5f * hostDensity * scale
        canvas.save()
        canvas.rotate(rotationDeg, cx, cy)
        chevronPath.reset()
        chevronPath.moveTo(cx - s, cy - s * 0.45f)
        chevronPath.lineTo(cx, cy + s * 0.55f)
        chevronPath.lineTo(cx + s, cy - s * 0.45f)
        chevronPaint.color = color
        chevronPaint.strokeWidth = (2f * hostDensity).coerceAtLeast(1.6f)
        canvas.drawPath(chevronPath, chevronPaint)
        canvas.restore()
    }

    override fun onDraw(canvas: Canvas) {
        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0f || h <= 0f) return

        val colors = resolveSplitButtonColors(props.variant, themeScope)
        val fade = if (props.disabled) 0.38f else 1f
        val visualH = (40f * hostDensity).coerceAtMost(h)
        val top = (h - visualH) / 2f
        val bottom = top + visualH
        val gap = 2f * hostDensity
        val trailingW = trailingWidthPx()
        val leadingW = (w - trailingW - gap).coerceAtLeast(1f)
        val outerR = visualH / 2f
        val innerR = 4f * hostDensity

        val leadLeft = if (rtlMirror) trailingW + gap else 0f
        val leadRight = leadLeft + leadingW
        val trailLeft = if (rtlMirror) 0f else leadingW + gap
        val trailRight = trailLeft + trailingW

        val leadRadii = if (rtlMirror) {
            floatArrayOf(innerR, innerR, outerR, outerR, outerR, outerR, innerR, innerR)
        } else {
            floatArrayOf(outerR, outerR, innerR, innerR, innerR, innerR, outerR, outerR)
        }
        val trailInner = if (props.expanded) outerR else innerR
        val trailRadii = if (rtlMirror) {
            floatArrayOf(outerR, outerR, trailInner, trailInner, trailInner, trailInner, outerR, outerR)
        } else {
            floatArrayOf(trailInner, trailInner, outerR, outerR, outerR, outerR, trailInner, trailInner)
        }

        drawSplitHalf(canvas, leadLeft, top, leadRight, bottom, leadRadii, colors, fade, pressedHalf == 1)
        drawSplitHalf(canvas, trailLeft, top, trailRight, bottom, trailRadii, colors, fade, pressedHalf == 2 || props.expanded)

        val env = textEnv
        val style = resolveTextStyle(TextRecipe(TypeRole.Label), env?.styles ?: ViewTextStyles.Default)
        labelPaint.textSize = spToPx(style.fontSizeSp, hostDensity, env?.fontScale ?: 1f, env?.displayMetrics)
        labelPaint.color = argbWithAlpha(colors.ink, fade)
        val fm = labelPaint.fontMetrics
        val baseline = top + visualH / 2f - (fm.ascent + fm.descent) / 2f
        val drawn = TextUtils.ellipsize(props.label, labelPaint, (leadingW - 16f * hostDensity).coerceAtLeast(0f), TextUtils.TruncateAt.END).toString()
        canvas.drawText(drawn, (leadLeft + leadRight) / 2f, baseline, labelPaint)

        drawChevron(
            canvas = canvas,
            cx = (trailLeft + trailRight) / 2f,
            cy = top + visualH / 2f,
            color = argbWithAlpha(colors.ink, fade),
            rotationDeg = if (props.expanded) 180f else 0f,
        )
    }

    internal fun drawSplitHalf(
        canvas: Canvas,
        left: Float,
        top: Float,
        right: Float,
        bottom: Float,
        radii: FloatArray,
        colors: ViewButtonColors,
        fade: Float,
        highlighted: Boolean,
    ) {
        rectF.set(left, top, right, bottom)
        shapePath.reset()
        shapePath.addRoundRect(rectF, radii, Path.Direction.CW)
        if (colors.fill != 0) {
            fillPaint.color = argbWithAlpha(colors.fill, if (props.disabled) 0.12f else 1f)
            canvas.drawPath(shapePath, fillPaint)
        }
        if (highlighted && !props.disabled) {
            fillPaint.color = argbWithAlpha(colors.ink, 0.12f)
            canvas.drawPath(shapePath, fillPaint)
        }
        if (colors.border != null) {
            strokePaint.color = argbWithAlpha(colors.border, fade)
            strokePaint.strokeWidth = 1f * hostDensity
            canvas.drawPath(shapePath, strokePaint)
        }
    }
}

internal object ViewSplitButtonBinding : ViewComponentBinding<SplitButtonProps> {
    override val codec = SplitButtonCodec
    override val id = ViewBuiltinsPlugin.SPLIT_BUTTON
    override val design = ViewBuiltinsPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "focus", "keyboard", "press", "toggle")
    override val variants = SplitButtonVariant.entries.map { it.name.lowercase() }
    override val metrics = VIEW_SPLIT_BUTTON_METRICS

    override fun createView(context: Context): View = PerigeeSplitButtonView(context)

    override fun updateView(view: View, node: ViewNodeScope<SplitButtonProps>) {
        (view as PerigeeSplitButtonView).bindSplitButton(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<SplitButtonProps>) {
        (view as PerigeeSplitButtonView).refreshPalette(node.theme)
    }
}

// --- FloatingActionButton (`@perigee/fab`) ---

internal fun fabCornerRadiusDp(size: FabSize): Float = when (size) {
    FabSize.Small -> Material3ShapeScale.MEDIUM_DP       // 12dp
    FabSize.Baseline -> Material3ShapeScale.LARGE_DP     // 16dp
    FabSize.Medium -> Material3ShapeScale.LARGE_INCREASED_DP // 20dp
    FabSize.Large -> Material3ShapeScale.EXTRA_LARGE_DP  // 28dp
}

/** `FabSmallTokens`, `FabBaselineTokens`, `FabMediumTokens` and `FabLargeTokens` icon sizes. */
internal fun fabIconSizeDp(size: FabSize): Float = when (size) {
    FabSize.Small -> 24f
    FabSize.Baseline -> 24f
    FabSize.Medium -> 28f
    FabSize.Large -> 32f
}

/** Pure Android View floating action button supporting Small, Medium, Large, and Extended forms. */
open class PerigeeFabView(context: Context) : View(context) {
    protected var props: FabProps = FabCodec.initial
    protected var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Light }
    protected var textEnv: ViewTextEnvironment? = null
    protected var hostDensity: Float = 1f
    protected var rtlMirror: Boolean = false
    protected var pressedVisual: Boolean = false
    protected var onPressCallback: (() -> Unit)? = null

    protected val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    protected val iconPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    protected val labelPaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
        typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
    }
    protected val iconPath = Path()
    protected val rectF = RectF()

    init {
        isClickable = true
        isFocusable = true
    }

    open fun bindFab(node: ViewNodeScope<FabProps>) {
        props = node.props
        themeScope = node.theme
        textEnv = node.textEnvironment
        hostDensity = node.density
        rtlMirror = node.rtl
        onPressCallback = { node.emit(FabCodec.onPress()) }

        isEnabled = !props.disabled
        bindClickAction(!props.disabled) {
            if (!props.disabled) onPressCallback?.invoke()
        }
        elevation = (if (props.disabled) 0f else 6f) * node.density
        val targetAlpha = node.shared.opacity.toFloat().coerceIn(0f, 1f)
        if (alpha != targetAlpha) alpha = targetAlpha

        applyViewAccessibility(
            this,
            resolveAccessibilityMetadata(
                shared = node.shared,
                defaultLabel = props.label.ifBlank { props.icon },
                defaultRoleClassName = "android.widget.Button",
                interactive = true,
                enabled = !props.disabled,
                density = node.density,
            ),
        )
        invalidate()
    }

    open fun refreshPalette(theme: ViewTheme) {
        themeScope = theme
        invalidate()
    }

    protected open fun resolveFabColors(): Pair<Int, Int> {
        val tokens = Material3ColorTokens.resolve(themeScope)
        return when (props.variant) {
            FabVariant.Primary -> tokens.primaryContainer to tokens.onPrimaryContainer
            FabVariant.Secondary -> tokens.secondaryContainer to tokens.onSecondaryContainer
            FabVariant.Tertiary -> tokens.tertiaryContainer to tokens.onTertiaryContainer
            FabVariant.Surface -> tokens.surfaceContainerHigh to tokens.primary
        }
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (!props.disabled) {
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    pressedVisual = true
                    onFabPressChanged(true)
                    invalidate()
                }
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                    if (pressedVisual) {
                        pressedVisual = false
                        onFabPressChanged(false)
                        invalidate()
                    }
                }
            }
        }
        return super.onTouchEvent(event)
    }

    protected open fun onFabPressChanged(pressed: Boolean) {}

    protected open fun currentCornerRadiusPx(w: Float, h: Float): Float =
        (fabCornerRadiusDp(props.size) * hostDensity).coerceAtMost(min(w, h) / 2f)

    override fun onDraw(canvas: Canvas) {
        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0f || h <= 0f) return

        val (bg, fg) = resolveFabColors()
        val fade = if (props.disabled) 0.38f else 1f
        val radius = currentCornerRadiusPx(w, h)

        fillPaint.color = argbWithAlpha(bg, if (props.disabled) 0.16f else 1f)
        rectF.set(0f, 0f, w, h)
        canvas.drawRoundRect(rectF, radius, radius, fillPaint)

        if (pressedVisual && !props.disabled) {
            fillPaint.color = argbWithAlpha(fg, 0.12f)
            canvas.drawRoundRect(rectF, radius, radius, fillPaint)
        }

        val iconSize = (fabIconSizeDp(props.size) * hostDensity).coerceAtMost(min(w, h) * 0.65f)
        val tintedFg = argbWithAlpha(fg, fade)
        val hasLabel = props.label.isNotBlank()
        if (!hasLabel) {
            drawExpressiveIcon(canvas, props.icon, w / 2f, h / 2f, iconSize, tintedFg, iconPaint, labelPaint, iconPath)
            return
        }

        val env = textEnv
        val style = resolveTextStyle(TextRecipe(TypeRole.Label), env?.styles ?: ViewTextStyles.Default)
        labelPaint.textSize = spToPx(style.fontSizeSp, hostDensity, env?.fontScale ?: 1f, env?.displayMetrics)
        labelPaint.typeface = resolvedLabelTypeface(env, style.fontWeight)
        labelPaint.color = tintedFg
        labelPaint.textAlign = Paint.Align.CENTER
        val gap = 8f * hostDensity
        val maxTextW = (w - iconSize - gap - 24f * hostDensity).coerceAtLeast(0f)
        val drawn = TextUtils.ellipsize(props.label, labelPaint, maxTextW, TextUtils.TruncateAt.END).toString()
        val textW = labelPaint.measureText(drawn)
        val totalW = iconSize + gap + textW
        val startX = (w - totalW) / 2f
        val iconCx = if (rtlMirror) startX + textW + gap + iconSize / 2f else startX + iconSize / 2f
        val textCx = if (rtlMirror) startX + textW / 2f else startX + iconSize + gap + textW / 2f

        drawExpressiveIcon(canvas, props.icon, iconCx, h / 2f, iconSize, tintedFg, iconPaint, labelPaint, iconPath)
        labelPaint.textSize = spToPx(style.fontSizeSp, hostDensity, env?.fontScale ?: 1f, env?.displayMetrics)
        labelPaint.color = tintedFg
        val fm = labelPaint.fontMetrics
        canvas.drawText(drawn, textCx, h / 2f - (fm.ascent + fm.descent) / 2f, labelPaint)
    }
}

internal object ViewFabBinding : ViewComponentBinding<FabProps> {
    override val codec = FabCodec
    override val id = ViewBuiltinsPlugin.FAB
    override val design = ViewBuiltinsPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "focus", "keyboard", "press")
    override val variants = FabSize.entries.map { it.name.lowercase() }
    override val metrics = VIEW_FAB_METRICS

    override fun createView(context: Context): View = PerigeeFabView(context)

    override fun updateView(view: View, node: ViewNodeScope<FabProps>) {
        (view as PerigeeFabView).bindFab(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<FabProps>) {
        (view as PerigeeFabView).refreshPalette(node.theme)
    }
}
