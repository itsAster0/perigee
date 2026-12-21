package dev.perigee.view

import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Typeface
import android.text.TextPaint
import android.view.MotionEvent
import android.view.View
import dev.perigee.api.ColorPart
import dev.perigee.api.ColorRole
import dev.perigee.api.ControlMetrics
import dev.perigee.api.Edges
import dev.perigee.builtins.generated.ButtonCodec
import dev.perigee.builtins.generated.ButtonProps
import dev.perigee.builtins.generated.ButtonVariant
import dev.perigee.builtins.generated.SliderCodec
import dev.perigee.builtins.generated.SliderProps
import dev.perigee.builtins.generated.SwitchCodec
import dev.perigee.builtins.generated.SwitchProps
import dev.perigee.builtins.generated.ViewCodec
import dev.perigee.builtins.generated.ViewProps
import kotlin.math.roundToInt

/**
 * Second pluggable design (`design = "retro"`) built exclusively on the public [PerigeeViewPlugin]
 * / [ViewComponentBinding] / [ViewNodeScope] SDK with zero Compose and zero Material dependencies.
 *
 * Provides crisp beveled retro `Canvas`-drawn buttons, switches, sliders and panels with distinct
 * control metrics while preserving identical descriptor fingerprints, behaviors and variants so
 * apps can live-switch via `selectDesign("retro")` or per-control overrides on the same mount.
 */
class RetroViewPlugin : PerigeeViewPlugin {
    override val id: String = "@perigee/retro-view"

    override fun register(registrar: ViewPlatformRegistrar) {
        registrar.component(RetroPanelBinding)
        registrar.component(RetroButtonBinding)
        registrar.component(RetroSwitchBinding)
        registrar.component(RetroSliderBinding)
    }

    companion object {
        const val DESIGN: String = "retro"
        const val PANEL: String = "@perigee/retro-panel"
        const val BUTTON: String = "@perigee/retro-button"
        const val SWITCH: String = "@perigee/retro-switch"
        const val SLIDER: String = "@perigee/retro-slider"
    }
}

private fun drawBevelFrame(
    canvas: Canvas,
    left: Float,
    top: Float,
    right: Float,
    bottom: Float,
    bevelPx: Float,
    sunken: Boolean,
    lightColor: Int,
    darkColor: Int,
    paint: Paint,
) {
    val topLeft = if (sunken) darkColor else lightColor
    val bottomRight = if (sunken) lightColor else darkColor
    paint.style = Paint.Style.FILL
    paint.color = topLeft
    canvas.drawRect(left, top, right, top + bevelPx, paint)
    canvas.drawRect(left, top, left + bevelPx, bottom, paint)
    paint.color = bottomRight
    canvas.drawRect(left, bottom - bevelPx, right, bottom, paint)
    canvas.drawRect(right - bevelPx, top, right, bottom, paint)
}

// --- Retro Panel (`@perigee/view`) ---

class RetroPanelView(context: Context) : PerigeeBoxView(context) {
    private val bevelPaint = Paint(Paint.ANTI_ALIAS_FLAG)

    override fun dispatchDraw(canvas: Canvas) {
        super.dispatchDraw(canvas)
        val theme = themeScope ?: return
        if (sharedProps.background == null && sharedProps.borderWidth <= 0.0) return
        val bevel = (2f * hostDensity).coerceAtLeast(1f)
        val light = argbWithAlpha(0xFFFFFFFF.toInt(), if (theme.palette.dark) 0.28f else 0.85f)
        val dark = argbWithAlpha(0xFF000000.toInt(), if (theme.palette.dark) 0.65f else 0.35f)
        drawBevelFrame(canvas, 0f, 0f, width.toFloat(), height.toFloat(), bevel, sunken = false, light, dark, bevelPaint)
    }
}

internal object RetroPanelBinding : ViewComponentBinding<ViewProps> {
    override val codec = ViewCodec
    override val id = RetroViewPlugin.PANEL
    override val design = RetroViewPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "focus", "keyboard", "press")

    override fun createView(context: Context): View = RetroPanelView(context)

    override fun updateView(view: View, node: ViewNodeScope<ViewProps>) {
        (view as RetroPanelView).bindBox(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<ViewProps>) {
        (view as RetroPanelView).refreshSharedPalette()
    }
}

// --- Retro Button (`@perigee/button`) ---

class RetroButtonView(context: Context) : View(context) {
    private var props: ButtonProps = ButtonCodec.initial
    private var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Light }
    private var textEnv: ViewTextEnvironment? = null
    private var hostDensity: Float = 1f
    private var pressedVisual: Boolean = false
    private var onPressCallback: (() -> Unit)? = null

    private val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val bevelPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val labelPaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
        textAlign = Paint.Align.CENTER
        typeface = Typeface.create(Typeface.MONOSPACE, 700, false)
    }

    init {
        isClickable = true
        isFocusable = true
    }

    fun bindRetroButton(node: ViewNodeScope<ButtonProps>) {
        props = node.props
        themeScope = node.theme
        textEnv = node.textEnvironment
        hostDensity = node.density
        onPressCallback = { node.emit(ButtonCodec.onPress()) }
        isEnabled = !props.disabled
        bindClickAction(!props.disabled) {
            if (!props.disabled) onPressCallback?.invoke()
        }
        val a11y = resolveAccessibilityMetadata(
            shared = node.shared,
            defaultLabel = props.label,
            defaultRoleClassName = "android.widget.Button",
            interactive = true,
            enabled = !props.disabled,
            density = node.density,
        )
        applyViewAccessibility(this, a11y)
        invalidate()
    }

    fun refreshPalette(theme: ViewTheme) {
        themeScope = theme
        invalidate()
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (!props.disabled) {
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    pressedVisual = true
                    invalidate()
                }
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                    if (pressedVisual) {
                        pressedVisual = false
                        invalidate()
                    }
                }
            }
        }
        return super.onTouchEvent(event)
    }

    override fun onDraw(canvas: Canvas) {
        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0f || h <= 0f) return

        val colors = resolveButtonColors(props, themeScope)
        val fade = if (props.disabled) 0.45f else 1f
        val bevel = (2f * hostDensity).coerceAtLeast(1f)

        val bgColor = when (props.variant) {
            ButtonVariant.Filled, ButtonVariant.Tonal -> colors.fill
            ButtonVariant.Outlined -> themeScope.resolve(ColorRole.Surface, ColorPart.Fill)
            ButtonVariant.Plain -> 0x00000000
        }
        if (bgColor != 0) {
            fillPaint.color = argbWithAlpha(bgColor, fade)
            canvas.drawRect(0f, 0f, w, h, fillPaint)
        }
        if (props.variant != ButtonVariant.Plain) {
            val light = argbWithAlpha(0xFFFFFFFF.toInt(), if (themeScope.palette.dark) 0.35f else 0.9f)
            val dark = argbWithAlpha(0xFF000000.toInt(), if (themeScope.palette.dark) 0.7f else 0.45f)
            drawBevelFrame(canvas, 0f, 0f, w, h, bevel, sunken = pressedVisual, light, dark, bevelPaint)
        }

        val env = textEnv
        val style = resolveTextStyle(props.variant.textRecipe(), env?.styles ?: ViewTextStyles.Default)
        labelPaint.textSize = spToPx(style.fontSizeSp, hostDensity, env?.fontScale ?: 1f, env?.displayMetrics)
        labelPaint.color = argbWithAlpha(colors.ink, fade)
        val fm = labelPaint.fontMetrics
        val pressOffset = if (pressedVisual) hostDensity else 0f
        val baseline = h / 2f - (fm.ascent + fm.descent) / 2f + pressOffset
        canvas.drawText(props.label, w / 2f + pressOffset, baseline, labelPaint)
    }
}

internal object RetroButtonBinding : ViewComponentBinding<ButtonProps> {
    override val codec = ButtonCodec
    override val id = RetroViewPlugin.BUTTON
    override val design = RetroViewPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "focus", "keyboard", "press")
    override val variants = ButtonVariant.entries.map { it.name.lowercase() }

    /**
     * Distinct retro button proportions so live `selectDesign("retro")` triggers fresh engine
     * metrics. Retro buttons draw no icon, so a button with one keeps the same frame.
     */
    override val metrics: Map<String, ControlMetrics> = buildMap {
        for (variant in ButtonVariant.entries) {
            val frame = ControlMetrics(
                inset = Edges(18f, 10f, 18f, 10f),
                minWidth = 72f,
                minHeight = 52f,
            )
            put(variant.metricKey(), frame)
            put("${variant.metricKey()}.icon", frame)
        }
    }

    override fun createView(context: Context): View = RetroButtonView(context)

    override fun updateView(view: View, node: ViewNodeScope<ButtonProps>) {
        (view as RetroButtonView).bindRetroButton(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<ButtonProps>) {
        (view as RetroButtonView).refreshPalette(node.theme)
    }
}

// --- Retro Switch (`@perigee/switch`) ---

private val RETRO_SWITCH_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 60f, 32f)

class RetroSwitchView(context: Context) : View(context) {
    private var props: SwitchProps = SwitchCodec.initial
    private var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Light }
    private var hostDensity: Float = 1f
    private var toggleCallback: (() -> Unit)? = null
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG)

    init {
        isClickable = true
        isFocusable = true
    }

    fun bindRetroSwitch(node: ViewNodeScope<SwitchProps>) {
        props = node.props
        themeScope = node.theme
        hostDensity = node.density
        toggleCallback = { node.emit(SwitchCodec.onChange(!props.checked)) }
        isEnabled = !props.disabled
        bindClickAction(!props.disabled) {
            if (!props.disabled) toggleCallback?.invoke()
        }
        val a11y = resolveAccessibilityMetadata(
            shared = node.shared,
            defaultLabel = props.label,
            defaultRoleClassName = "android.widget.Switch",
            interactive = true,
            enabled = !props.disabled,
            checkedOverride = props.checked,
            checkable = true,
            density = node.density,
        )
        applyViewAccessibility(this, a11y)
        invalidate()
    }

    fun refreshPalette(theme: ViewTheme) {
        themeScope = theme
        invalidate()
    }

    override fun onDraw(canvas: Canvas) {
        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0f || h <= 0f) return
        val fade = if (props.disabled) 0.45f else 1f
        val bevel = (2f * hostDensity).coerceAtLeast(1f)
        val light = argbWithAlpha(0xFFFFFFFF.toInt(), if (themeScope.palette.dark) 0.35f else 0.9f)
        val dark = argbWithAlpha(0xFF000000.toInt(), if (themeScope.palette.dark) 0.7f else 0.45f)

        val accent = themeScope.resolve(ColorRole.Accent, ColorPart.Fill)
        val surface = themeScope.resolve(ColorRole.Surface, ColorPart.Fill)
        val ink = themeScope.resolve(ColorRole.Surface, ColorPart.Ink)

        paint.style = Paint.Style.FILL
        paint.color = argbWithAlpha(if (props.checked) accent else surface, fade)
        canvas.drawRect(0f, 0f, w, h, paint)
        drawBevelFrame(canvas, 0f, 0f, w, h, bevel, sunken = true, light, dark, paint)

        val knobW = (w - bevel * 2f) * 0.45f
        val knobLeft = if (props.checked) w - bevel - knobW else bevel
        paint.color = argbWithAlpha(themeScope.palette.tonal, fade)
        canvas.drawRect(knobLeft, bevel, knobLeft + knobW, h - bevel, paint)
        drawBevelFrame(canvas, knobLeft, bevel, knobLeft + knobW, h - bevel, bevel, sunken = false, light, dark, paint)

        // Small indicator stripe on the knob.
        paint.color = argbWithAlpha(ink, fade * 0.6f)
        val cx = knobLeft + knobW / 2f
        canvas.drawRect(cx - hostDensity, bevel * 2f, cx + hostDensity, h - bevel * 2f, paint)
    }
}

internal object RetroSwitchBinding : ViewComponentBinding<SwitchProps> {
    override val codec = SwitchCodec
    override val id = RetroViewPlugin.SWITCH
    override val design = RetroViewPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "checked", "disabled", "focus", "keyboard", "toggle")
    override val metrics = mapOf("switch" to RETRO_SWITCH_METRICS)

    override fun createView(context: Context): View = RetroSwitchView(context)

    override fun updateView(view: View, node: ViewNodeScope<SwitchProps>) {
        (view as RetroSwitchView).bindRetroSwitch(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<SwitchProps>) {
        (view as RetroSwitchView).refreshPalette(node.theme)
    }
}

// --- Retro Slider (`@perigee/slider`) ---

private val RETRO_SLIDER_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 136f, 48f)

class RetroSliderView(context: Context) : View(context) {
    private var props: SliderProps = SliderCodec.initial
    private var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Light }
    private var hostDensity: Float = 1f
    private var draggingValue: Double? = null
    private var onChangeCallback: ((Double) -> Unit)? = null
    private var onCommitCallback: ((Double) -> Unit)? = null
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG)

    init {
        isFocusable = true
    }

    fun bindRetroSlider(node: ViewNodeScope<SliderProps>) {
        props = node.props
        themeScope = node.theme
        hostDensity = node.density
        onChangeCallback = { v -> node.emit(SliderCodec.onChange(v)) }
        onCommitCallback = { v -> node.emit(SliderCodec.onCommit(v)) }
        isEnabled = !props.disabled
        val a11y = resolveAccessibilityMetadata(
            shared = node.shared,
            defaultRoleClassName = "android.widget.SeekBar",
            interactive = true,
            enabled = !props.disabled,
            density = node.density,
        )
        applyViewAccessibility(this, a11y)
        invalidate()
    }

    fun refreshPalette(theme: ViewTheme) {
        themeScope = theme
        invalidate()
    }

    private fun valueForX(x: Float): Double {
        val knobW = 18f * hostDensity
        val usable = (width - knobW).coerceAtLeast(1f)
        val fraction = ((x - knobW / 2f) / usable).coerceIn(0f, 1f).toDouble()
        val (lo, hi) = viewSliderRange(props.min, props.max)
        val intervals = viewSliderIntervals(props.min, props.max, props.step)
        val snappedProgress = (fraction * intervals).roundToInt().coerceIn(0, intervals)
        return lo + (snappedProgress.toDouble() / intervals.toDouble()) * (hi - lo)
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (props.disabled) return false
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN, MotionEvent.ACTION_MOVE -> {
                val next = valueForX(event.x)
                draggingValue = next
                onChangeCallback?.invoke(next)
                invalidate()
                return true
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                val committed = draggingValue ?: valueForX(event.x)
                draggingValue = null
                onCommitCallback?.invoke(committed)
                invalidate()
                return true
            }
        }
        return super.onTouchEvent(event)
    }

    override fun onDraw(canvas: Canvas) {
        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0f || h <= 0f) return
        val fade = if (props.disabled) 0.45f else 1f
        val bevel = (2f * hostDensity).coerceAtLeast(1f)
        val light = argbWithAlpha(0xFFFFFFFF.toInt(), if (themeScope.palette.dark) 0.35f else 0.9f)
        val dark = argbWithAlpha(0xFF000000.toInt(), if (themeScope.palette.dark) 0.7f else 0.45f)

        val (lo, hi) = viewSliderRange(props.min, props.max)
        val current = (draggingValue ?: props.value).coerceIn(lo, hi)
        val fraction = ((current - lo) / (hi - lo)).toFloat().coerceIn(0f, 1f)

        val grooveH = 8f * hostDensity
        val grooveTop = (h - grooveH) / 2f
        val knobW = 18f * hostDensity
        val knobH = (28f * hostDensity).coerceAtMost(h)
        val knobLeft = fraction * (w - knobW).coerceAtLeast(0f)

        // Recessed groove.
        paint.style = Paint.Style.FILL
        paint.color = argbWithAlpha(themeScope.resolve(ColorRole.Surface, ColorPart.Fill), fade)
        canvas.drawRect(0f, grooveTop, w, grooveTop + grooveH, paint)
        paint.color = argbWithAlpha(themeScope.resolve(ColorRole.Accent, ColorPart.Fill), fade)
        canvas.drawRect(0f, grooveTop, knobLeft + knobW / 2f, grooveTop + grooveH, paint)
        drawBevelFrame(canvas, 0f, grooveTop, w, grooveTop + grooveH, bevel * 0.75f, sunken = true, light, dark, paint)

        // Beveled rectangular knob.
        val knobTop = (h - knobH) / 2f
        paint.color = argbWithAlpha(themeScope.palette.tonal, fade)
        canvas.drawRect(knobLeft, knobTop, knobLeft + knobW, knobTop + knobH, paint)
        drawBevelFrame(canvas, knobLeft, knobTop, knobLeft + knobW, knobTop + knobH, bevel, sunken = false, light, dark, paint)
    }
}

internal object RetroSliderBinding : ViewComponentBinding<SliderProps> {
    override val codec = SliderCodec
    override val id = RetroViewPlugin.SLIDER
    override val design = RetroViewPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "adjustable", "disabled", "focus", "keyboard")
    override val metrics = mapOf("slider" to RETRO_SLIDER_METRICS)

    override fun createView(context: Context): View = RetroSliderView(context)

    override fun updateView(view: View, node: ViewNodeScope<SliderProps>) {
        (view as RetroSliderView).bindRetroSlider(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<SliderProps>) {
        (view as RetroSliderView).refreshPalette(node.theme)
    }
}
