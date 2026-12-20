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
import android.view.animation.DecelerateInterpolator
import android.view.animation.LinearInterpolator
import dev.perigee.api.ColorPart
import dev.perigee.api.ColorRole
import dev.perigee.api.ControlMetrics
import dev.perigee.api.Edges
import dev.perigee.api.TextRecipe
import dev.perigee.api.TypeRole
import dev.perigee.builtins.generated.ProgressCodec
import dev.perigee.builtins.generated.ProgressProps
import dev.perigee.builtins.generated.ProgressVariant
import dev.perigee.builtins.generated.SegmentedCodec
import dev.perigee.builtins.generated.SegmentedProps
import kotlin.math.PI
import kotlin.math.min
import kotlin.math.roundToInt
import kotlin.math.sin

internal val VIEW_SEGMENTED_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 140f, 48f)
internal val VIEW_PROGRESS_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 40f, 40f)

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

internal fun canRunViewAnimators(): Boolean =
    runCatching { Looper.myLooper() != null }.getOrDefault(false)

// --- Segmented Control (`@perigee/segmented`) ---

/** Pure Android View segmented single-choice control with smooth sliding selection pill. */
open class PerigeeSegmentedView(context: Context) : View(context) {
    protected var props: SegmentedProps = SegmentedCodec.initial
    protected var options: List<String> = emptyList()
    protected var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Light }
    protected var textEnv: ViewTextEnvironment? = null
    protected var hostDensity: Float = 1f
    protected var rtlMirror: Boolean = false
    protected var onChangeCallback: ((String, Int) -> Unit)? = null

    protected var animatedIndex: Float = -1f
    private var slideAnimator: ValueAnimator? = null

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
        slideAnimator?.cancel()
        slideAnimator = null
        if (targetIndex < 0 || prevIndex < 0 || prevIndex == targetIndex || !isAttachedToWindow || !canRunViewAnimators()) {
            animatedIndex = targetIndex.toFloat()
            return
        }
        val start = if (animatedIndex >= 0f) animatedIndex else prevIndex.toFloat()
        slideAnimator = ValueAnimator.ofFloat(start, targetIndex.toFloat()).apply {
            duration = 220L
            interpolator = DecelerateInterpolator(1.6f)
            addUpdateListener { animator ->
                animatedIndex = animator.animatedValue as Float
                invalidate()
            }
            start()
        }
    }

    override fun onDetachedFromWindow() {
        slideAnimator?.cancel()
        slideAnimator = null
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
            val logicalPos = if (animatedIndex >= 0f) animatedIndex.coerceIn(0f, (count - 1).toFloat()) else selectedIndex.toFloat()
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
            labelPaint.typeface = Typeface.create(Typeface.DEFAULT, if (isSelected) 600 else 400, false)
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

    private val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeCap = Paint.Cap.ROUND
    }
    private val rectF = RectF()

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
        invalidate()
    }

    open fun refreshPalette(theme: ViewTheme) {
        themeScope = theme
        invalidate()
    }

    protected fun resolveIndicatorColors(): Pair<Int, Int> {
        val custom = props.color?.let(themeScope::resolve)
        val active = custom ?: themeScope.resolve(ColorRole.Accent, ColorPart.Fill)
        val track = if (custom != null) argbWithAlpha(custom, 0.22f) else themeScope.palette.tonal
        return active to track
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
        val trackH = (4f * hostDensity).coerceAtMost(h).coerceAtLeast(1f)
        val top = (h - trackH) / 2f
        val bottom = top + trackH
        val r = trackH / 2f

        fillPaint.color = trackColor
        rectF.set(0f, top, w, bottom)
        canvas.drawRoundRect(rectF, r, r, fillPaint)

        fillPaint.color = activeColor
        val value = props.value
        if (value != null) {
            val fraction = clampProgressFraction(value)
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
    }

    protected open fun drawCircular(canvas: Canvas, w: Float, h: Float, activeColor: Int, trackColor: Int) {
        val minDim = min(w, h)
        val strokeW = (4f * hostDensity).coerceAtMost(minDim / 4f).coerceAtLeast(1.5f)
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
            val sweep = 360f * clampProgressFraction(value)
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
