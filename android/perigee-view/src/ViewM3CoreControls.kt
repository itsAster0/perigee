package dev.perigee.view

import android.animation.ValueAnimator
import android.content.Context
import android.content.res.ColorStateList
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RectF
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.RippleDrawable
import android.text.TextPaint
import android.text.TextUtils
import android.view.MotionEvent
import android.view.View
import dev.perigee.api.ColorPart
import dev.perigee.api.ColorRole
import dev.perigee.api.ControlMetrics
import dev.perigee.api.Edges
import dev.perigee.api.TextRecipe
import dev.perigee.api.TypeRole
import dev.perigee.builtins.generated.CheckboxChecked
import dev.perigee.builtins.generated.CheckboxCodec
import dev.perigee.builtins.generated.CheckboxOnChangeChecked
import dev.perigee.builtins.generated.CheckboxProps
import dev.perigee.builtins.generated.ChipCodec
import dev.perigee.builtins.generated.ChipProps
import dev.perigee.builtins.generated.ChipVariant
import dev.perigee.builtins.generated.IconButtonCodec
import dev.perigee.builtins.generated.IconButtonProps
import dev.perigee.builtins.generated.IconButtonVariant
import dev.perigee.builtins.generated.IconCodec
import dev.perigee.builtins.generated.IconProps
import dev.perigee.builtins.generated.RadioCodec
import dev.perigee.builtins.generated.RadioProps
import kotlin.math.min

internal val VIEW_ICON_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 24f, 24f)
internal val VIEW_ICON_BUTTON_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 48f, 48f)
internal val VIEW_CHECKBOX_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 48f, 48f)
internal val VIEW_RADIO_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 48f, 48f)

internal fun ChipVariant.metricKey(): String = "chip.${name.lowercase()}"

internal val VIEW_CHIP_METRICS: Map<String, ControlMetrics> = ChipVariant.entries.associate { variant ->
    val extraEnd = if (variant == ChipVariant.Input) 30f else 16f
    val extraStart = if (variant == ChipVariant.Filter) 28f else 16f
    variant.metricKey() to ControlMetrics(
        inset = Edges(extraStart, 8f, extraEnd, 8f),
        minWidth = 56f,
        minHeight = 40f,
    )
}

internal fun resolvedLabelTypeface(env: ViewTextEnvironment?, weight: Int): Typeface {
    val base = env?.styles?.label?.typeface ?: Typeface.DEFAULT
    return Typeface.create(base, weight.coerceIn(1, 1000), false)
}

internal fun resolvedTitleTypeface(env: ViewTextEnvironment?, weight: Int): Typeface {
    val base = env?.styles?.title?.typeface ?: env?.styles?.label?.typeface ?: Typeface.DEFAULT
    return Typeface.create(base, weight.coerceIn(1, 1000), false)
}

internal fun parseDelimitedListPreserveEmpty(raw: String): List<String> {
    if (raw.isEmpty()) return emptyList()
    val delimiter = if ('|' in raw) '|' else ','
    return raw.split(delimiter).map(String::trim)
}

// --- Icon (`@perigee/icon`) ---

open class PerigeeIconView(context: Context) : View(context) {
    protected var props: IconProps = IconCodec.initial
    protected var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Light }
    protected var hostDensity: Float = 1f
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val textPaint = TextPaint(Paint.ANTI_ALIAS_FLAG)
    private val path = Path()
    private val rectF = RectF()

    fun bindIcon(node: ViewNodeScope<IconProps>) {
        props = node.props
        themeScope = node.theme
        hostDensity = node.density
        val targetAlpha = node.shared.opacity.toFloat().coerceIn(0f, 1f)
        if (alpha != targetAlpha) alpha = targetAlpha
        applyViewAccessibility(
            this,
            resolveAccessibilityMetadata(
                shared = node.shared,
                defaultLabel = props.label,
                defaultRoleClassName = "android.widget.ImageView",
                density = node.density,
            ),
        )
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
        val color = props.color?.let(themeScope::resolve) ?: themeScope.resolve(ColorRole.Surface, ColorPart.Ink)
        val requestedPx = (props.size.toFloat() * hostDensity).coerceAtLeast(8f)
        val drawSize = min(requestedPx, min(w, h))
        val fillOpacity = props.fillOpacity.toFloat().coerceIn(0f, 1f)
        if (props.path.isNotBlank()) {
            ViewVectorIcons.drawSvgPath(
                canvas = canvas,
                svgPathData = props.path,
                cx = w * 0.5f,
                cy = h * 0.5f,
                sizePx = drawSize,
                color = color,
                filled = props.filled,
                paint = paint,
                path = path,
                fillOpacity = fillOpacity,
            )
            return
        }
        ViewVectorIcons.draw(
            canvas = canvas,
            name = props.name,
            cx = w * 0.5f,
            cy = h * 0.5f,
            sizePx = drawSize,
            color = color,
            filled = props.filled,
            paint = paint,
            textPaint = textPaint,
            path = path,
            fillOpacity = fillOpacity,
        )
    }
}

internal object ViewIconBinding : ViewComponentBinding<IconProps> {
    override val codec = IconCodec
    override val id = ViewBuiltinsPlugin.ICON
    override val design = ViewBuiltinsPlugin.DESIGN
    override val behaviors = listOf("accessible_name")
    override val metrics = mapOf("icon" to VIEW_ICON_METRICS)

    override fun createView(context: Context): View = PerigeeIconView(context)
    override fun updateView(view: View, node: ViewNodeScope<IconProps>) = (view as PerigeeIconView).bindIcon(node)
    override fun updatePalette(view: View, node: ViewNodeScope<IconProps>) = (view as PerigeeIconView).refreshPalette(node.theme)
}

// --- IconButton (`@perigee/icon-button`) ---

open class PerigeeIconButtonView(context: Context) : View(context) {
    protected var props: IconButtonProps = IconButtonCodec.initial
    protected var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Light }
    protected var hostDensity: Float = 1f
    protected var pressedVisual: Boolean = false
    protected var onPressCallback: (() -> Unit)? = null

    protected val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    protected val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE }
    protected val iconPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    protected val textPaint = TextPaint(Paint.ANTI_ALIAS_FLAG)
    protected val iconPath = Path()
    protected val rectF = RectF()

    init {
        isClickable = true
        isFocusable = true
    }

    open fun bindIconButton(node: ViewNodeScope<IconButtonProps>) {
        props = node.props
        themeScope = node.theme
        hostDensity = node.density
        onPressCallback = { node.emit(IconButtonCodec.onPress()) }
        isEnabled = !props.disabled
        bindClickAction(!props.disabled) { if (!props.disabled) onPressCallback?.invoke() }
        val targetAlpha = node.shared.opacity.toFloat().coerceIn(0f, 1f)
        if (alpha != targetAlpha) alpha = targetAlpha
        applyViewAccessibility(
            this,
            resolveAccessibilityMetadata(
                shared = node.shared,
                defaultLabel = props.label ?: props.icon,
                defaultRoleClassName = "android.widget.ImageButton",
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

    internal open fun resolveColors(): ViewButtonColors {
        val tokens = Material3ColorTokens.resolve(themeScope)
        return when (props.variant) {
            IconButtonVariant.Standard -> ViewButtonColors(
                fill = if (props.selected) tokens.secondaryContainer else 0,
                ink = if (props.selected) tokens.onSecondaryContainer else tokens.onSurfaceVariant,
                border = null,
            )
            IconButtonVariant.Filled -> ViewButtonColors(
                fill = if (props.selected) tokens.primary else tokens.surfaceContainerHighest,
                ink = if (props.selected) tokens.onPrimary else tokens.primary,
                border = null,
            )
            IconButtonVariant.Tonal -> ViewButtonColors(
                fill = if (props.selected) tokens.secondaryContainer else tokens.surfaceContainerHigh,
                ink = if (props.selected) tokens.onSecondaryContainer else tokens.onSurfaceVariant,
                border = null,
            )
            IconButtonVariant.Outlined -> ViewButtonColors(
                fill = if (props.selected) tokens.onSurface else 0,
                ink = if (props.selected) tokens.surface else tokens.onSurfaceVariant,
                border = if (props.selected) null else tokens.outline,
            )
        }
    }

    protected open fun visualCornerRadiusPx(visualSize: Float): Float = visualSize * 0.5f

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (!props.disabled) {
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    pressedVisual = true
                    onPressStateChanged(true)
                    invalidate()
                }
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                    if (pressedVisual) {
                        pressedVisual = false
                        onPressStateChanged(false)
                        invalidate()
                    }
                }
            }
        }
        return super.onTouchEvent(event)
    }

    protected open fun onPressStateChanged(pressed: Boolean) {}

    override fun onDraw(canvas: Canvas) {
        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0f || h <= 0f) return
        val colors = resolveColors()
        val fade = if (props.disabled) 0.38f else 1f
        val visualSize = (40f * hostDensity).coerceAtMost(min(w, h))
        val left = (w - visualSize) * 0.5f
        val top = (h - visualSize) * 0.5f
        val radius = visualCornerRadiusPx(visualSize)

        rectF.set(left, top, left + visualSize, top + visualSize)
        if (colors.fill != 0) {
            fillPaint.color = argbWithAlpha(colors.fill, if (props.disabled) 0.12f else 1f)
            canvas.drawRoundRect(rectF, radius, radius, fillPaint)
        }
        if (pressedVisual && !props.disabled) {
            fillPaint.color = argbWithAlpha(colors.ink, 0.12f)
            canvas.drawRoundRect(rectF, radius, radius, fillPaint)
        }
        if (colors.border != null) {
            strokePaint.color = argbWithAlpha(colors.border, fade)
            strokePaint.strokeWidth = 1f * hostDensity
            val inset = strokePaint.strokeWidth * 0.5f
            rectF.set(left + inset, top + inset, left + visualSize - inset, top + visualSize - inset)
            canvas.drawRoundRect(rectF, (radius - inset).coerceAtLeast(0f), (radius - inset).coerceAtLeast(0f), strokePaint)
        }
        val iconSize = (22f * hostDensity).coerceAtMost(visualSize * 0.62f)
        ViewVectorIcons.draw(
            canvas = canvas,
            name = props.icon,
            cx = w * 0.5f,
            cy = h * 0.5f,
            sizePx = iconSize,
            color = argbWithAlpha(colors.ink, fade),
            filled = props.selected,
            paint = iconPaint,
            textPaint = textPaint,
            path = iconPath,
        )
    }
}

/** Material 3 Expressive IconButton: circle at rest, 12dp square when selected, 8dp while pressed. */
class Material3IconButtonView(context: Context) : PerigeeIconButtonView(context) {
    private var morphProgress: Float = 0f
    private var morphAnimator: ValueAnimator? = null
    private var lastRippleColor: Int = 0

    override fun bindIconButton(node: ViewNodeScope<IconButtonProps>) {
        super.bindIconButton(node)
        syncRipple()
    }

    override fun refreshPalette(theme: ViewTheme) {
        super.refreshPalette(theme)
        syncRipple()
    }

    private fun syncRipple() {
        if (props.disabled) {
            foreground = null
            lastRippleColor = 0
            return
        }
        val color = argbWithAlpha(resolveColors().ink, 0.14f)
        val ripple = foreground as? RippleDrawable
        if (ripple != null) {
            if (color != lastRippleColor) ripple.setColor(ColorStateList.valueOf(color))
            lastRippleColor = color
        } else {
            val mask = GradientDrawable().apply {
                shape = GradientDrawable.OVAL
                setColor(0xFFFFFFFF.toInt())
            }
            foreground = RippleDrawable(ColorStateList.valueOf(color), null, mask)
            lastRippleColor = color
        }
    }

    override fun onPressStateChanged(pressed: Boolean) {
        val target = if (pressed) 1f else 0f
        morphAnimator?.cancel()
        morphAnimator = null
        if (!isAttachedToWindow || !canRunViewAnimators()) {
            morphProgress = target
            return
        }
        val spring = Material3MotionScheme.ExpressiveFastSpatial
        morphAnimator = ValueAnimator.ofFloat(morphProgress, target).apply {
            duration = spring.settledDurationMs()
            interpolator = spring.toInterpolator()
            addUpdateListener { anim ->
                morphProgress = (anim.animatedValue as Float).coerceIn(0f, 1f)
                invalidate()
            }
            start()
        }
    }

    override fun onDetachedFromWindow() {
        morphAnimator?.cancel()
        morphAnimator = null
        super.onDetachedFromWindow()
    }

    override fun visualCornerRadiusPx(visualSize: Float): Float {
        val circle = visualSize * 0.5f
        val square = (Material3ShapeScale.MEDIUM_DP * hostDensity).coerceAtMost(circle)
        val base = if (props.selected) square else circle
        // `SmallIconButtonTokens.PressedContainerShape` is `CornerSmall` (8dp) in both states.
        val pressedTarget = (Material3ShapeScale.SMALL_DP * hostDensity).coerceAtMost(circle)
        return base + (pressedTarget - base) * morphProgress
    }
}

internal object ViewIconButtonBinding : ViewComponentBinding<IconButtonProps> {
    override val codec = IconButtonCodec
    override val id = ViewBuiltinsPlugin.ICON_BUTTON
    override val design = ViewBuiltinsPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "focus", "keyboard", "press")
    override val variants = IconButtonVariant.entries.map { it.name.lowercase() }
    override val metrics = mapOf("icon_button" to VIEW_ICON_BUTTON_METRICS)

    override fun createView(context: Context): View = PerigeeIconButtonView(context)
    override fun updateView(view: View, node: ViewNodeScope<IconButtonProps>) = (view as PerigeeIconButtonView).bindIconButton(node)
    override fun updatePalette(view: View, node: ViewNodeScope<IconButtonProps>) = (view as PerigeeIconButtonView).refreshPalette(node.theme)
}

internal object Material3IconButtonBinding : ViewComponentBinding<IconButtonProps> {
    override val codec = IconButtonCodec
    override val id = Material3ViewPlugin.ICON_BUTTON
    override val design = Material3ViewPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "focus", "keyboard", "press")
    override val variants = IconButtonVariant.entries.map { it.name.lowercase() }
    override val metrics = mapOf("icon_button" to VIEW_ICON_BUTTON_METRICS)

    override fun createView(context: Context): View = Material3IconButtonView(context)
    override fun updateView(view: View, node: ViewNodeScope<IconButtonProps>) = (view as Material3IconButtonView).bindIconButton(node)
    override fun updatePalette(view: View, node: ViewNodeScope<IconButtonProps>) = (view as Material3IconButtonView).refreshPalette(node.theme)
}

// --- Checkbox (`@perigee/checkbox`) ---

internal fun nextCheckboxState(current: CheckboxChecked): CheckboxOnChangeChecked = when (current) {
    CheckboxChecked.Off -> CheckboxOnChangeChecked.On
    CheckboxChecked.On -> CheckboxOnChangeChecked.Off
    CheckboxChecked.Mixed -> CheckboxOnChangeChecked.On
}

open class PerigeeCheckboxView(context: Context) : View(context) {
    protected var props: CheckboxProps = CheckboxCodec.initial
    protected var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Light }
    protected var hostDensity: Float = 1f
    protected var animProgress: Float = 0f
    private var hasBound: Boolean = false
    private var animator: ValueAnimator? = null
    private var onChangeCallback: ((CheckboxOnChangeChecked) -> Unit)? = null

    private val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeCap = Paint.Cap.ROUND
        strokeJoin = Paint.Join.ROUND
    }
    private val rectF = RectF()
    private val markPath = Path()

    init {
        isClickable = true
        isFocusable = true
    }

    fun bindCheckbox(node: ViewNodeScope<CheckboxProps>) {
        val prev = props.checked
        props = node.props
        themeScope = node.theme
        hostDensity = node.density
        onChangeCallback = { next -> node.emit(CheckboxCodec.onChange(next)) }
        isEnabled = !props.disabled
        bindClickAction(!props.disabled) {
            if (!props.disabled) onChangeCallback?.invoke(nextCheckboxState(props.checked))
        }
        val target = if (props.checked == CheckboxChecked.Off) 0f else 1f
        if (!hasBound || prev == props.checked || !isAttachedToWindow || !canRunViewAnimators()) {
            animator?.cancel()
            animator = null
            animProgress = target
        } else {
            animator?.cancel()
            val spring = Material3MotionScheme.ExpressiveFastSpatial
            animator = ValueAnimator.ofFloat(animProgress, target).apply {
                duration = spring.settledDurationMs()
                interpolator = spring.toInterpolator()
                addUpdateListener { a ->
                    animProgress = (a.animatedValue as Float).coerceIn(0f, 1.15f)
                    invalidate()
                }
                start()
            }
        }
        hasBound = true
        applyViewAccessibility(
            this,
            resolveAccessibilityMetadata(
                shared = node.shared,
                defaultLabel = props.label,
                defaultRoleClassName = "android.widget.CheckBox",
                interactive = true,
                enabled = !props.disabled,
                checkedOverride = props.checked == CheckboxChecked.On,
                checkable = true,
                density = node.density,
            ),
        )
        invalidate()
    }

    fun refreshPalette(theme: ViewTheme) {
        themeScope = theme
        invalidate()
    }

    override fun onDetachedFromWindow() {
        animator?.cancel()
        animator = null
        super.onDetachedFromWindow()
    }

    override fun onDraw(canvas: Canvas) {
        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0f || h <= 0f) return
        val tokens = Material3ColorTokens.resolve(themeScope)
        val fade = if (props.disabled) 0.38f else 1f
        val boxSize = (18f * hostDensity).coerceAtMost(min(w, h))
        val cx = w * 0.5f
        val cy = h * 0.5f
        val half = boxSize * 0.5f
        val corner = 2.5f * hostDensity
        rectF.set(cx - half, cy - half, cx + half, cy + half)

        if (props.checked != CheckboxChecked.Off) {
            fillPaint.color = argbWithAlpha(tokens.primary, fade)
            canvas.drawRoundRect(rectF, corner, corner, fillPaint)
            strokePaint.color = argbWithAlpha(tokens.onPrimary, fade)
            strokePaint.strokeWidth = (2f * hostDensity).coerceAtLeast(1.6f)
            markPath.reset()
            val s = half * 0.65f * animProgress.coerceIn(0.4f, 1.1f)
            if (props.checked == CheckboxChecked.Mixed) {
                markPath.moveTo(cx - s, cy)
                markPath.lineTo(cx + s, cy)
            } else {
                markPath.moveTo(cx - s * 0.9f, cy + s * 0.05f)
                markPath.lineTo(cx - s * 0.2f, cy + s * 0.72f)
                markPath.lineTo(cx + s * 0.95f, cy - s * 0.65f)
            }
            canvas.drawPath(markPath, strokePaint)
        } else {
            strokePaint.color = argbWithAlpha(tokens.onSurfaceVariant, fade)
            strokePaint.strokeWidth = 2f * hostDensity
            val inset = strokePaint.strokeWidth * 0.5f
            rectF.set(cx - half + inset, cy - half + inset, cx + half - inset, cy + half - inset)
            canvas.drawRoundRect(rectF, corner, corner, strokePaint)
        }
    }
}

internal object ViewCheckboxBinding : ViewComponentBinding<CheckboxProps> {
    override val codec = CheckboxCodec
    override val id = ViewBuiltinsPlugin.CHECKBOX
    override val design = ViewBuiltinsPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "checked", "disabled", "focus", "keyboard", "toggle")
    override val metrics = mapOf("checkbox" to VIEW_CHECKBOX_METRICS)

    override fun createView(context: Context): View = PerigeeCheckboxView(context)
    override fun updateView(view: View, node: ViewNodeScope<CheckboxProps>) = (view as PerigeeCheckboxView).bindCheckbox(node)
    override fun updatePalette(view: View, node: ViewNodeScope<CheckboxProps>) = (view as PerigeeCheckboxView).refreshPalette(node.theme)
}

internal object Material3CheckboxBinding : ViewComponentBinding<CheckboxProps> {
    override val codec = CheckboxCodec
    override val id = Material3ViewPlugin.CHECKBOX
    override val design = Material3ViewPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "checked", "disabled", "focus", "keyboard", "toggle")
    override val metrics = mapOf("checkbox" to VIEW_CHECKBOX_METRICS)

    override fun createView(context: Context): View = PerigeeCheckboxView(context)
    override fun updateView(view: View, node: ViewNodeScope<CheckboxProps>) = (view as PerigeeCheckboxView).bindCheckbox(node)
    override fun updatePalette(view: View, node: ViewNodeScope<CheckboxProps>) = (view as PerigeeCheckboxView).refreshPalette(node.theme)
}

// --- Radio (`@perigee/radio`) ---

open class PerigeeRadioView(context: Context) : View(context) {
    protected var props: RadioProps = RadioCodec.initial
    protected var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Light }
    protected var hostDensity: Float = 1f
    private var dotProgress: Float = 0f
    private var hasBound: Boolean = false
    private var animator: ValueAnimator? = null
    private var onSelectCallback: (() -> Unit)? = null

    private val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE }

    init {
        isClickable = true
        isFocusable = true
    }

    fun bindRadio(node: ViewNodeScope<RadioProps>) {
        val prev = props.selected
        props = node.props
        themeScope = node.theme
        hostDensity = node.density
        onSelectCallback = { node.emit(RadioCodec.onSelect()) }
        isEnabled = !props.disabled
        bindClickAction(!props.disabled) { if (!props.disabled) onSelectCallback?.invoke() }

        val target = if (props.selected) 1f else 0f
        if (!hasBound || prev == props.selected || !isAttachedToWindow || !canRunViewAnimators()) {
            animator?.cancel()
            animator = null
            dotProgress = target
        } else {
            animator?.cancel()
            val spring = Material3MotionScheme.ExpressiveFastSpatial
            animator = ValueAnimator.ofFloat(dotProgress, target).apply {
                duration = spring.settledDurationMs()
                interpolator = spring.toInterpolator()
                addUpdateListener { a ->
                    dotProgress = (a.animatedValue as Float).coerceIn(0f, 1.2f)
                    invalidate()
                }
                start()
            }
        }
        hasBound = true
        applyViewAccessibility(
            this,
            resolveAccessibilityMetadata(
                shared = node.shared,
                defaultLabel = props.label,
                defaultRoleClassName = "android.widget.RadioButton",
                interactive = true,
                enabled = !props.disabled,
                checkedOverride = props.selected,
                checkable = true,
                density = node.density,
            ),
        )
        invalidate()
    }

    fun refreshPalette(theme: ViewTheme) {
        themeScope = theme
        invalidate()
    }

    override fun onDetachedFromWindow() {
        animator?.cancel()
        animator = null
        super.onDetachedFromWindow()
    }

    override fun onDraw(canvas: Canvas) {
        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0f || h <= 0f) return
        val tokens = Material3ColorTokens.resolve(themeScope)
        val fade = if (props.disabled) 0.38f else 1f
        val cx = w * 0.5f
        val cy = h * 0.5f
        val outerR = (10f * hostDensity).coerceAtMost(min(w, h) * 0.45f)
        strokePaint.strokeWidth = 2f * hostDensity
        strokePaint.color = argbWithAlpha(if (props.selected) tokens.primary else tokens.onSurfaceVariant, fade)
        canvas.drawCircle(cx, cy, outerR - strokePaint.strokeWidth * 0.5f, strokePaint)

        if (dotProgress > 0.02f) {
            fillPaint.color = argbWithAlpha(tokens.primary, fade)
            canvas.drawCircle(cx, cy, (5f * hostDensity) * dotProgress.coerceAtMost(1.15f), fillPaint)
        }
    }
}

internal object ViewRadioBinding : ViewComponentBinding<RadioProps> {
    override val codec = RadioCodec
    override val id = ViewBuiltinsPlugin.RADIO
    override val design = ViewBuiltinsPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "focus", "keyboard", "selection")
    override val metrics = mapOf("radio" to VIEW_RADIO_METRICS)

    override fun createView(context: Context): View = PerigeeRadioView(context)
    override fun updateView(view: View, node: ViewNodeScope<RadioProps>) = (view as PerigeeRadioView).bindRadio(node)
    override fun updatePalette(view: View, node: ViewNodeScope<RadioProps>) = (view as PerigeeRadioView).refreshPalette(node.theme)
}

internal object Material3RadioBinding : ViewComponentBinding<RadioProps> {
    override val codec = RadioCodec
    override val id = Material3ViewPlugin.RADIO
    override val design = Material3ViewPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "focus", "keyboard", "selection")
    override val metrics = mapOf("radio" to VIEW_RADIO_METRICS)

    override fun createView(context: Context): View = PerigeeRadioView(context)
    override fun updateView(view: View, node: ViewNodeScope<RadioProps>) = (view as PerigeeRadioView).bindRadio(node)
    override fun updatePalette(view: View, node: ViewNodeScope<RadioProps>) = (view as PerigeeRadioView).refreshPalette(node.theme)
}

// --- Chip (`@perigee/chip`) ---

open class PerigeeChipView(context: Context) : View(context) {
    protected var props: ChipProps = ChipCodec.initial
    protected var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Light }
    protected var textEnv: ViewTextEnvironment? = null
    protected var hostDensity: Float = 1f
    protected var rtlMirror: Boolean = false
    protected var pressedVisual: Boolean = false
    private var onPressCallback: (() -> Unit)? = null
    private var onDismissCallback: (() -> Unit)? = null

    private val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE }
    private val iconPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val labelPaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply { textAlign = Paint.Align.CENTER }
    private val iconPath = Path()
    private val rectF = RectF()

    init {
        isClickable = true
        isFocusable = true
    }

    fun bindChip(node: ViewNodeScope<ChipProps>) {
        props = node.props
        themeScope = node.theme
        textEnv = node.textEnvironment
        hostDensity = node.density
        rtlMirror = node.rtl
        onPressCallback = { node.emit(ChipCodec.onPress()) }
        onDismissCallback = { node.emit(ChipCodec.onDismiss()) }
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
                checkedOverride = if (props.variant == ChipVariant.Filter) props.selected else null,
                checkable = props.variant == ChipVariant.Filter,
                density = node.density,
            ),
        )
        invalidate()
    }

    fun refreshPalette(theme: ViewTheme) {
        themeScope = theme
        invalidate()
    }

    private fun hitsDismiss(x: Float): Boolean {
        if (!props.dismissible || width <= 0) return false
        val zone = 30f * hostDensity
        return if (rtlMirror) x <= zone else x >= width - zone
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (props.disabled) return super.onTouchEvent(event)
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                pressedVisual = true
                invalidate()
                return true
            }
            MotionEvent.ACTION_UP -> {
                pressedVisual = false
                invalidate()
                if (hitsDismiss(event.x)) onDismissCallback?.invoke()
                else onPressCallback?.invoke()
                return true
            }
            MotionEvent.ACTION_CANCEL -> {
                pressedVisual = false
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

        val tokens = Material3ColorTokens.resolve(themeScope)
        val fade = if (props.disabled) 0.38f else 1f
        val visualH = (32f * hostDensity).coerceAtMost(h)
        val top = (h - visualH) * 0.5f
        val bottom = top + visualH
        val radius = if (props.selected) visualH * 0.5f else Material3ShapeScale.SMALL_DP * hostDensity

        val bg = if (props.selected) {
            if (themeScope.overrides(ColorRole.Accent)) tokens.primary else tokens.secondaryContainer
        } else {
            tokens.surfaceContainerLow
        }
        val fg = if (props.selected) {
            if (themeScope.overrides(ColorRole.Accent)) tokens.onPrimary else tokens.onSecondaryContainer
        } else {
            tokens.onSurface
        }

        rectF.set(0f, top, w, bottom)
        fillPaint.color = argbWithAlpha(bg, if (props.disabled) 0.2f else 1f)
        canvas.drawRoundRect(rectF, radius, radius, fillPaint)
        if (pressedVisual && !props.disabled) {
            fillPaint.color = argbWithAlpha(fg, 0.10f)
            canvas.drawRoundRect(rectF, radius, radius, fillPaint)
        }
        if (!props.selected) {
            computeBorderGeometry(w, visualH, 1f * hostDensity, radius)?.let { g ->
                strokePaint.color = argbWithAlpha(tokens.outlineVariant, fade)
                strokePaint.strokeWidth = g.strokeWidth
                rectF.set(g.left, top + g.top, g.right, top + g.bottom)
                canvas.drawRoundRect(rectF, g.cornerRadius, g.cornerRadius, strokePaint)
            }
        }

        val leadingIcon = when {
            props.variant == ChipVariant.Filter && props.selected -> "check"
            !props.icon.isNullOrBlank() -> props.icon
            else -> null
        }
        val iconSize = 16f * hostDensity
        val padH = 10f * hostDensity
        val hasLead = leadingIcon != null
        val hasTrail = props.dismissible
        val leadSpace = if (hasLead) iconSize + 6f * hostDensity else 0f
        val trailSpace = if (hasTrail) iconSize + 6f * hostDensity else 0f

        val tintedFg = argbWithAlpha(fg, fade)
        val centerY = top + visualH * 0.5f
        if (hasLead) {
            val iconCx = if (rtlMirror) w - padH - iconSize * 0.5f else padH + iconSize * 0.5f
            ViewVectorIcons.draw(canvas, leadingIcon, iconCx, centerY, iconSize, tintedFg, props.selected, iconPaint, labelPaint, iconPath)
        }
        if (hasTrail) {
            val trailCx = if (rtlMirror) padH + iconSize * 0.5f else w - padH - iconSize * 0.5f
            ViewVectorIcons.draw(canvas, "x", trailCx, centerY, 14f * hostDensity, tintedFg, false, iconPaint, labelPaint, iconPath)
        }

        val env = textEnv
        val style = resolveTextStyle(TextRecipe(TypeRole.Label), env?.styles ?: ViewTextStyles.Default)
        labelPaint.textSize = spToPx(style.fontSizeSp, hostDensity, env?.fontScale ?: 1f, env?.displayMetrics)
        labelPaint.color = tintedFg
        labelPaint.typeface = resolvedLabelTypeface(env, if (props.selected) 600 else 500)
        labelPaint.textAlign = Paint.Align.CENTER
        val textLeft = padH + (if (rtlMirror) trailSpace else leadSpace)
        val textRight = w - padH - (if (rtlMirror) leadSpace else trailSpace)
        val maxW = (textRight - textLeft).coerceAtLeast(0f)
        val drawn = TextUtils.ellipsize(props.label, labelPaint, maxW, TextUtils.TruncateAt.END).toString()
        val fm = labelPaint.fontMetrics
        canvas.drawText(drawn, (textLeft + textRight) * 0.5f, centerY - (fm.ascent + fm.descent) * 0.5f, labelPaint)
    }
}

internal object ViewChipBinding : ViewComponentBinding<ChipProps> {
    override val codec = ChipCodec
    override val id = ViewBuiltinsPlugin.CHIP
    override val design = ViewBuiltinsPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "focus", "keyboard", "press")
    override val variants = ChipVariant.entries.map { it.name.lowercase() }
    override val metrics = VIEW_CHIP_METRICS

    override fun createView(context: Context): View = PerigeeChipView(context)
    override fun updateView(view: View, node: ViewNodeScope<ChipProps>) = (view as PerigeeChipView).bindChip(node)
    override fun updatePalette(view: View, node: ViewNodeScope<ChipProps>) = (view as PerigeeChipView).refreshPalette(node.theme)
}

internal object Material3ChipBinding : ViewComponentBinding<ChipProps> {
    override val codec = ChipCodec
    override val id = Material3ViewPlugin.CHIP
    override val design = Material3ViewPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "focus", "keyboard", "press")
    override val variants = ChipVariant.entries.map { it.name.lowercase() }
    override val metrics = VIEW_CHIP_METRICS

    override fun createView(context: Context): View = PerigeeChipView(context)
    override fun updateView(view: View, node: ViewNodeScope<ChipProps>) = (view as PerigeeChipView).bindChip(node)
    override fun updatePalette(view: View, node: ViewNodeScope<ChipProps>) = (view as PerigeeChipView).refreshPalette(node.theme)
}
