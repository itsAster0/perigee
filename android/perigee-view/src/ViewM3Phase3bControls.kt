package dev.perigee.view

import android.animation.ValueAnimator
import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RectF
import android.graphics.Typeface
import android.text.TextPaint
import android.text.TextUtils
import android.view.MotionEvent
import android.view.View
import dev.perigee.api.ColorPart
import dev.perigee.api.ColorRole
import dev.perigee.api.ControlMetrics
import dev.perigee.api.Edges
import dev.perigee.api.PxRect
import dev.perigee.builtins.generated.BadgeCodec
import dev.perigee.builtins.generated.BadgeProps
import dev.perigee.builtins.generated.BottomAppBarCodec
import dev.perigee.builtins.generated.BottomAppBarProps
import dev.perigee.builtins.generated.CardCodec
import dev.perigee.builtins.generated.CardProps
import dev.perigee.builtins.generated.CardVariant
import dev.perigee.builtins.generated.CarouselCodec
import dev.perigee.builtins.generated.CarouselProps
import dev.perigee.builtins.generated.DividerCodec
import dev.perigee.builtins.generated.DividerOrientation
import dev.perigee.builtins.generated.DividerProps
import dev.perigee.builtins.generated.ListItemCodec
import dev.perigee.builtins.generated.ListItemProps
import dev.perigee.builtins.generated.NavigationDrawerCodec
import dev.perigee.builtins.generated.NavigationDrawerProps
import dev.perigee.builtins.generated.TooltipCodec
import dev.perigee.builtins.generated.TooltipProps
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

// --- Shared Phase 3b Control Metrics ---

internal val VIEW_BADGE_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 16f, 16f)
internal val VIEW_DIVIDER_HORIZONTAL_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 0f, 1f)
internal val VIEW_DIVIDER_VERTICAL_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 1f, 0f)
internal val VIEW_LIST_ITEM_METRICS = ControlMetrics(Edges(16f, 16f, 16f, 16f), 0f, 56f)
internal val VIEW_LIST_ITEM_SUPPORTING_METRICS = ControlMetrics(Edges(16f, 12f, 16f, 28f), 0f, 72f)
internal val VIEW_BOTTOM_APP_BAR_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 0f, 80f)

internal fun formatBadgeText(text: String, count: Int?, maxCount: Int): String? {
    if (text.isNotEmpty()) return text
    if (count == null) return null
    return if (count > maxCount) "$maxCount+" else count.toString()
}

private fun splitPipes(raw: String): List<String> =
    if (raw.isBlank()) emptyList() else raw.split('|').map(String::trim)

// --- 39. Card (`@perigee/card`) ---

class PerigeeCardView(context: Context) : PerigeeCanvasGroup(context) {
    private var props: CardProps = CardCodec.initial
    private var boundEmitter: ViewEmitter? = null
    private val cardFillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val cardStrokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE }
    private val cardRect = RectF()

    override val alwaysDrawsSelf: Boolean get() = true

    init {
        setWillNotDraw(false)
    }

    fun bindCard(node: ViewNodeScope<CardProps>) {
        props = node.props
        boundEmitter = node.emitter
        applySharedStyle(node.shared, node.theme, node.density)
        if (willNotDraw()) setWillNotDraw(false)
        val interactive = node.emitter.handles(CardCodec.ON_PRESS) && !props.disabled
        isEnabled = !props.disabled
        bindClickAction(interactive) {
            if (!props.disabled) boundEmitter?.emit(CardCodec.onPress())
        }
        val elevDp = when {
            node.shared.elevation > 0.0 -> node.shared.elevation.toFloat()
            props.variant == CardVariant.Elevated -> 2f
            else -> 0f
        }
        val elevPx = elevDp * node.density
        if (elevation != elevPx) elevation = elevPx
        applyViewAccessibility(
            this,
            resolveAccessibilityMetadata(
                shared = node.shared,
                interactive = interactive,
                enabled = !props.disabled,
                density = node.density,
            ),
        )
        invalidate()
    }

    override fun onDraw(canvas: Canvas) {
        val w = width.toFloat()
        val h = height.toFloat()
        val theme = themeScope
        if (w > 0f && h > 0f && theme != null && sharedProps.background == null) {
            val tokens = Material3ColorTokens.resolve(theme)
            val fill = props.containerColor?.let { theme.resolve(it) } ?: when (props.variant) {
                CardVariant.Elevated -> tokens.surfaceContainerLow
                CardVariant.Filled -> tokens.surfaceContainerHighest
                CardVariant.Outlined -> tokens.surface
            }
            val radiusPx = if (sharedProps.radius > 0.0) {
                (sharedProps.radius.toFloat() * hostDensity).coerceAtMost(min(w, h) * 0.5f)
            } else {
                (Material3ShapeScale.MEDIUM_DP * hostDensity).coerceAtMost(min(w, h) * 0.5f)
            }
            cardFillPaint.color = if (props.disabled) argbWithAlpha(fill, 0.5f) else fill
            cardRect.set(0f, 0f, w, h)
            canvas.drawRoundRect(cardRect, radiusPx, radiusPx, cardFillPaint)
            if (props.variant == CardVariant.Outlined && sharedProps.borderWidth <= 0.0) {
                val bw = 1f * hostDensity
                cardStrokePaint.color = tokens.outlineVariant
                cardStrokePaint.strokeWidth = bw
                cardRect.set(bw * 0.5f, bw * 0.5f, w - bw * 0.5f, h - bw * 0.5f)
                canvas.drawRoundRect(cardRect, (radiusPx - bw * 0.5f).coerceAtLeast(0f), (radiusPx - bw * 0.5f).coerceAtLeast(0f), cardStrokePaint)
            }
        }
        super.onDraw(canvas)
    }
}

internal class ViewCardBinding(
    override val id: String = ViewBuiltinsPlugin.CARD,
    override val design: String = ViewBuiltinsPlugin.DESIGN,
) : ViewComponentBinding<CardProps> {
    override val codec = CardCodec
    override val behaviors = listOf("accessible_name", "disabled", "press")
    override val variants = CardVariant.entries.map { it.name.lowercase() }

    override fun createView(context: Context): View = PerigeeCardView(context)
    override fun updateView(view: View, node: ViewNodeScope<CardProps>) = (view as PerigeeCardView).bindCard(node)
    override fun updatePalette(view: View, node: ViewNodeScope<CardProps>) = (view as PerigeeCardView).refreshSharedPalette()
}

// --- 40. Badge (`@perigee/badge`) ---

class PerigeeBadgeView(context: Context) : View(context) {
    private var props: BadgeProps = BadgeCodec.initial
    private var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Light }
    private var hostDensity: Float = 1f
    private val bgPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val textPaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
        textAlign = Paint.Align.CENTER
        typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
    }
    private val rectF = RectF()

    fun bindBadge(node: ViewNodeScope<BadgeProps>) {
        props = node.props
        themeScope = node.theme
        hostDensity = node.density
        val label = formatBadgeText(props.text, props.count, props.maxCount)
        applyViewAccessibility(
            this,
            resolveAccessibilityMetadata(node.shared, defaultLabel = label ?: "notification", density = node.density),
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
        val bg = props.containerColor?.let { themeScope.resolve(it) }
            ?: themeScope.resolve(ColorRole.Critical, ColorPart.Fill)
        val fg = props.contentColor?.let { themeScope.resolve(it) }
            ?: themeScope.resolve(ColorRole.Critical, ColorPart.Ink)
        bgPaint.color = bg
        val label = formatBadgeText(props.text, props.count, props.maxCount)
        if (label == null) {
            val r = min(3f * hostDensity, min(w, h) * 0.5f)
            canvas.drawCircle(w * 0.5f, h * 0.5f, r, bgPaint)
            return
        }
        val pillH = min(h, 16f * hostDensity).coerceAtLeast(12f * hostDensity)
        textPaint.color = fg
        textPaint.textSize = 11f * hostDensity
        val textW = textPaint.measureText(label)
        val pillW = max(pillH, min(w, textW + 8f * hostDensity))
        val left = (w - pillW) * 0.5f
        val top = (h - pillH) * 0.5f
        rectF.set(left, top, left + pillW, top + pillH)
        canvas.drawRoundRect(rectF, pillH * 0.5f, pillH * 0.5f, bgPaint)
        val fm = textPaint.fontMetrics
        val baseline = top + pillH * 0.5f - (fm.ascent + fm.descent) * 0.5f
        canvas.drawText(label, w * 0.5f, baseline, textPaint)
    }
}

internal class ViewBadgeBinding(
    override val id: String = ViewBuiltinsPlugin.BADGE,
    override val design: String = ViewBuiltinsPlugin.DESIGN,
) : ViewComponentBinding<BadgeProps> {
    override val codec = BadgeCodec
    override val behaviors = listOf("accessible_name")
    override val metrics = mapOf("badge" to VIEW_BADGE_METRICS)

    override fun createView(context: Context): View = PerigeeBadgeView(context)
    override fun updateView(view: View, node: ViewNodeScope<BadgeProps>) = (view as PerigeeBadgeView).bindBadge(node)
    override fun updatePalette(view: View, node: ViewNodeScope<BadgeProps>) = (view as PerigeeBadgeView).refreshPalette(node.theme)
}

// --- 41. Divider (`@perigee/divider`) ---

class PerigeeDividerView(context: Context) : View(context) {
    private var props: DividerProps = DividerCodec.initial
    private var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Light }
    private var hostDensity: Float = 1f
    private var rtlMirror: Boolean = false
    private val linePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }

    fun bindDivider(node: ViewNodeScope<DividerProps>) {
        props = node.props
        themeScope = node.theme
        hostDensity = node.density
        rtlMirror = node.rtl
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
        val tokens = Material3ColorTokens.resolve(themeScope)
        linePaint.color = props.color?.let { themeScope.resolve(it) } ?: tokens.outlineVariant
        val thick = (props.thickness.toFloat() * hostDensity).coerceAtLeast(1f)
        val startPx = props.insetStart.toFloat() * hostDensity
        val endPx = props.insetEnd.toFloat() * hostDensity
        if (props.orientation == DividerOrientation.Vertical) {
            val cx = w * 0.5f
            canvas.drawRect(cx - thick * 0.5f, startPx, cx + thick * 0.5f, (h - endPx).coerceAtLeast(startPx), linePaint)
        } else {
            val left = if (rtlMirror) endPx else startPx
            val right = (w - if (rtlMirror) startPx else endPx).coerceAtLeast(left)
            val cy = h * 0.5f
            canvas.drawRect(left, cy - thick * 0.5f, right, cy + thick * 0.5f, linePaint)
        }
    }
}

internal class ViewDividerBinding(
    override val id: String = ViewBuiltinsPlugin.DIVIDER,
    override val design: String = ViewBuiltinsPlugin.DESIGN,
) : ViewComponentBinding<DividerProps> {
    override val codec = DividerCodec
    override val behaviors = listOf("divider")
    override val metrics = mapOf(
        "divider.horizontal" to VIEW_DIVIDER_HORIZONTAL_METRICS,
        "divider.vertical" to VIEW_DIVIDER_VERTICAL_METRICS,
    )

    override fun createView(context: Context): View = PerigeeDividerView(context)
    override fun updateView(view: View, node: ViewNodeScope<DividerProps>) = (view as PerigeeDividerView).bindDivider(node)
    override fun updatePalette(view: View, node: ViewNodeScope<DividerProps>) = (view as PerigeeDividerView).refreshPalette(node.theme)
}

// --- 42. ListItem (`@perigee/list-item`) ---

class PerigeeListItemView(context: Context) : View(context) {
    private var props: ListItemProps = ListItemCodec.initial
    private var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Light }
    private var hostDensity: Float = 1f
    private var rtlMirror: Boolean = false
    private var onPressCallback: (() -> Unit)? = null

    private val bgPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val headlinePaint = TextPaint(Paint.ANTI_ALIAS_FLAG)
    private val supportingPaint = TextPaint(Paint.ANTI_ALIAS_FLAG)
    private val overlinePaint = TextPaint(Paint.ANTI_ALIAS_FLAG)
    private val trailingPaint = TextPaint(Paint.ANTI_ALIAS_FLAG)
    private val iconPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val iconPath = Path()
    private val rectF = RectF()

    fun bindListItem(node: ViewNodeScope<ListItemProps>) {
        props = node.props
        themeScope = node.theme
        hostDensity = node.density
        rtlMirror = node.rtl
        val interactive = node.emitter.handles(ListItemCodec.ON_PRESS) && !props.disabled
        onPressCallback = if (interactive) {
            { node.emit(ListItemCodec.onPress()) }
        } else {
            null
        }
        isEnabled = !props.disabled
        bindClickAction(interactive) {
            if (!props.disabled) onPressCallback?.invoke()
        }
        applyViewAccessibility(
            this,
            resolveAccessibilityMetadata(
                shared = node.shared,
                defaultLabel = props.headline,
                defaultRoleClassName = if (interactive) "android.widget.Button" else null,
                interactive = interactive,
                enabled = !props.disabled,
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
        val tokens = Material3ColorTokens.resolve(themeScope)
        val fade = if (props.disabled) 0.38f else 1f
        if (props.selected) {
            bgPaint.color = tokens.secondaryContainer
            rectF.set(0f, 0f, w, h)
            canvas.drawRoundRect(rectF, 12f * hostDensity, 12f * hostDensity, bgPaint)
        }

        val padX = 16f * hostDensity
        val iconSize = 24f * hostDensity
        var textStart = padX
        var textEnd = w - padX

        if (props.leadingIcon.isNotEmpty()) {
            val ix = if (rtlMirror) w - padX - iconSize * 0.5f else padX + iconSize * 0.5f
            ViewVectorIcons.draw(
                canvas,
                props.leadingIcon,
                ix,
                h * 0.5f,
                iconSize,
                argbWithAlpha(if (props.selected) tokens.onSecondaryContainer else tokens.onSurfaceVariant, fade),
                props.selected,
                iconPaint,
                headlinePaint,
                iconPath,
                rectF,
            )
            textStart += iconSize + 16f * hostDensity
        }
        if (props.trailingIcon.isNotEmpty()) {
            val ix = if (rtlMirror) padX + iconSize * 0.5f else w - padX - iconSize * 0.5f
            ViewVectorIcons.draw(
                canvas,
                props.trailingIcon,
                ix,
                h * 0.5f,
                iconSize,
                argbWithAlpha(tokens.onSurfaceVariant, fade),
                false,
                iconPaint,
                headlinePaint,
                iconPath,
                rectF,
            )
            textEnd -= iconSize + 12f * hostDensity
        }
        if (props.trailingText.isNotEmpty()) {
            trailingPaint.color = argbWithAlpha(tokens.onSurfaceVariant, fade)
            trailingPaint.textSize = 12f * hostDensity
            val tw = trailingPaint.measureText(props.trailingText)
            val tx = if (rtlMirror) padX else textEnd - tw
            val fm = trailingPaint.fontMetrics
            val ty = h * 0.5f - (fm.ascent + fm.descent) * 0.5f
            canvas.drawText(props.trailingText, tx, ty, trailingPaint)
            textEnd -= tw + 12f * hostDensity
        }

        val availW = (textEnd - textStart).coerceAtLeast(1f)
        val hasOverline = props.overline.isNotEmpty()
        val hasSupporting = props.supporting.isNotEmpty()
        headlinePaint.color = argbWithAlpha(if (props.selected) tokens.onSecondaryContainer else tokens.onSurface, fade)
        headlinePaint.textSize = 16f * hostDensity
        supportingPaint.color = argbWithAlpha(tokens.onSurfaceVariant, fade)
        supportingPaint.textSize = 14f * hostDensity
        overlinePaint.color = argbWithAlpha(tokens.onSurfaceVariant, fade)
        overlinePaint.textSize = 12f * hostDensity

        val headlineStr = TextUtils.ellipsize(props.headline, headlinePaint, availW, TextUtils.TruncateAt.END).toString()
        val drawX = if (rtlMirror) w - textStart - headlinePaint.measureText(headlineStr) else textStart
        val hFm = headlinePaint.fontMetrics
        val headlineBaseline = when {
            hasOverline && hasSupporting -> h * 0.5f - (hFm.ascent + hFm.descent) * 0.5f
            hasSupporting -> h * 0.5f - 8f * hostDensity - (hFm.ascent + hFm.descent) * 0.5f
            hasOverline -> h * 0.5f + 7f * hostDensity - (hFm.ascent + hFm.descent) * 0.5f
            else -> h * 0.5f - (hFm.ascent + hFm.descent) * 0.5f
        }
        if (hasOverline) {
            val overStr = TextUtils.ellipsize(props.overline, overlinePaint, availW, TextUtils.TruncateAt.END).toString()
            val ox = if (rtlMirror) w - textStart - overlinePaint.measureText(overStr) else textStart
            canvas.drawText(overStr, ox, headlineBaseline - 18f * hostDensity, overlinePaint)
        }
        canvas.drawText(headlineStr, drawX, headlineBaseline, headlinePaint)
        if (hasSupporting) {
            val supStr = TextUtils.ellipsize(props.supporting, supportingPaint, availW, TextUtils.TruncateAt.END).toString()
            val sx = if (rtlMirror) w - textStart - supportingPaint.measureText(supStr) else textStart
            canvas.drawText(supStr, sx, headlineBaseline + 20f * hostDensity, supportingPaint)
        }
    }
}

internal class ViewListItemBinding(
    override val id: String = ViewBuiltinsPlugin.LIST_ITEM,
    override val design: String = ViewBuiltinsPlugin.DESIGN,
) : ViewComponentBinding<ListItemProps> {
    override val codec = ListItemCodec
    override val behaviors = listOf("accessible_name", "disabled", "press")
    override val metrics = mapOf(
        "list_item" to VIEW_LIST_ITEM_METRICS,
        "list_item.supporting" to VIEW_LIST_ITEM_SUPPORTING_METRICS,
    )

    override fun createView(context: Context): View = PerigeeListItemView(context)
    override fun updateView(view: View, node: ViewNodeScope<ListItemProps>) = (view as PerigeeListItemView).bindListItem(node)
    override fun updatePalette(view: View, node: ViewNodeScope<ListItemProps>) = (view as PerigeeListItemView).refreshPalette(node.theme)
}

// --- 43. Tooltip (`@perigee/tooltip`) ---

class PerigeeTooltipView(context: Context) : View(context) {
    private var props: TooltipProps = TooltipCodec.initial
    private var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Light }
    private var hostDensity: Float = 1f
    private var emitter: ViewEmitter? = null

    private val bgPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val titlePaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
        typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
    }
    private val bodyPaint = TextPaint(Paint.ANTI_ALIAS_FLAG)
    private val actionPaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
        typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
    }
    private val cardRect = RectF()
    private val actionRect = RectF()

    fun bindTooltip(node: ViewNodeScope<TooltipProps>) {
        props = node.props
        themeScope = node.theme
        hostDensity = node.density
        emitter = node.emitter
        visibility = if (props.open) VISIBLE else GONE
        isClickable = props.open
        applyViewAccessibility(
            this,
            resolveAccessibilityMetadata(node.shared, defaultLabel = props.text.ifEmpty { props.richTitle }, density = node.density),
        )
        invalidate()
    }

    fun refreshPalette(theme: ViewTheme) {
        themeScope = theme
        invalidate()
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (!props.open) return false
        if (event.actionMasked == MotionEvent.ACTION_UP) {
            if (props.actionLabel.isNotEmpty() && actionRect.contains(event.x, event.y)) {
                emitter?.emit(TooltipCodec.onAction())
                return true
            }
            if (!cardRect.contains(event.x, event.y)) {
                emitter?.emit(TooltipCodec.onDismiss())
                return true
            }
        }
        return true
    }

    override fun onDraw(canvas: Canvas) {
        if (!props.open || width <= 0 || height <= 0) return
        val tokens = Material3ColorTokens.resolve(themeScope)
        val isRich = props.richTitle.isNotEmpty() || props.actionLabel.isNotEmpty()
        val padH = (if (isRich) 16f else 12f) * hostDensity
        val padV = (if (isRich) 12f else 6f) * hostDensity
        bodyPaint.textSize = (if (isRich) 14f else 12f) * hostDensity
        titlePaint.textSize = 14f * hostDensity
        actionPaint.textSize = 14f * hostDensity
        val maxW = min(width - 32f * hostDensity, (if (isRich) 312f else 220f) * hostDensity).coerceAtLeast(80f * hostDensity)
        val contentW = max(
            bodyPaint.measureText(props.text),
            max(titlePaint.measureText(props.richTitle), actionPaint.measureText(props.actionLabel)),
        ).coerceAtMost(maxW - padH * 2f)
        val boxW = (contentW + padH * 2f).coerceAtMost(maxW)
        var boxH = padV * 2f + 18f * hostDensity
        if (props.richTitle.isNotEmpty()) boxH += 22f * hostDensity
        if (props.actionLabel.isNotEmpty()) boxH += 32f * hostDensity

        val ax = if (props.anchorX > 0.0) props.anchorX.toFloat() * hostDensity else width * 0.5f
        val ay = if (props.anchorY > 0.0) props.anchorY.toFloat() * hostDensity else height * 0.35f
        val left = (ax - boxW * 0.5f).coerceIn(12f * hostDensity, (width - boxW - 12f * hostDensity).coerceAtLeast(12f * hostDensity))
        val top = (ay - boxH - 8f * hostDensity).coerceIn(12f * hostDensity, (height - boxH - 12f * hostDensity).coerceAtLeast(12f * hostDensity))
        cardRect.set(left, top, left + boxW, top + boxH)

        bgPaint.color = if (isRich) tokens.surfaceContainer else tokens.inverseSurface
        val corner = (if (isRich) 12f else 6f) * hostDensity
        canvas.drawRoundRect(cardRect, corner, corner, bgPaint)

        var y = top + padV + 14f * hostDensity
        if (props.richTitle.isNotEmpty()) {
            titlePaint.color = tokens.onSurfaceVariant
            canvas.drawText(props.richTitle, left + padH, y, titlePaint)
            y += 22f * hostDensity
        }
        bodyPaint.color = if (isRich) tokens.onSurfaceVariant else tokens.inverseOnSurface
        val bodyStr = TextUtils.ellipsize(props.text, bodyPaint, boxW - padH * 2f, TextUtils.TruncateAt.END).toString()
        canvas.drawText(bodyStr, left + padH, y, bodyPaint)
        if (props.actionLabel.isNotEmpty()) {
            y += 26f * hostDensity
            actionPaint.color = tokens.primary
            canvas.drawText(props.actionLabel, left + padH, y, actionPaint)
            actionRect.set(left + padH - 8f * hostDensity, y - 18f * hostDensity, left + padH + actionPaint.measureText(props.actionLabel) + 8f * hostDensity, y + 10f * hostDensity)
        } else {
            actionRect.setEmpty()
        }
    }
}

internal class ViewTooltipBinding(
    override val id: String = ViewBuiltinsPlugin.TOOLTIP,
    override val design: String = ViewBuiltinsPlugin.DESIGN,
) : ViewComponentBinding<TooltipProps> {
    override val codec = TooltipCodec
    override val behaviors = listOf("overlay", "tooltip")

    override fun createView(context: Context): View = PerigeeTooltipView(context)
    override fun updateView(view: View, node: ViewNodeScope<TooltipProps>) = (view as PerigeeTooltipView).bindTooltip(node)
    override fun updatePalette(view: View, node: ViewNodeScope<TooltipProps>) = (view as PerigeeTooltipView).refreshPalette(node.theme)
}

// --- 44. NavigationDrawer (`@perigee/navigation-drawer`) ---

class PerigeeNavigationDrawerView(context: Context) : PerigeeCanvasGroup(context) {
    private var props: NavigationDrawerProps = NavigationDrawerCodec.initial
    private var emitter: ViewEmitter? = null
    private var items: List<String> = emptyList()
    private var icons: List<String> = emptyList()
    private var openProgress: Float = 0f
    private var openAnimator: ValueAnimator? = null

    private val scrimPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val sheetPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val pillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val headerPaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
        typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
    }
    private val itemPaint = TextPaint(Paint.ANTI_ALIAS_FLAG)
    private val iconPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val iconPath = Path()
    private val rectF = RectF()

    override val alwaysDrawsSelf: Boolean get() = true

    init {
        setWillNotDraw(false)
    }

    fun bindDrawer(node: ViewNodeScope<NavigationDrawerProps>) {
        val wasOpen = props.open
        props = node.props
        emitter = node.emitter
        items = splitPipes(props.items).filter(String::isNotEmpty)
        icons = splitPipes(props.icons)
        applySharedStyle(node.shared, node.theme, node.density)
        if (willNotDraw()) setWillNotDraw(false)
        if (props.open && !wasOpen) {
            visibility = VISIBLE
            animateDrawer(1f)
        } else if (!props.open) {
            openAnimator?.cancel()
            openAnimator = null
            openProgress = 0f
            visibility = GONE
        } else {
            visibility = VISIBLE
            if (openAnimator == null) openProgress = 1f
        }
        invalidate()
    }

    private fun animateDrawer(target: Float) {
        openAnimator?.cancel()
        if (!isAttachedToWindow || !canRunViewAnimators()) {
            openProgress = target
            invalidate()
            return
        }
        val spring = Material3MotionScheme.ExpressiveDefaultSpatial
        openAnimator = ValueAnimator.ofFloat(openProgress, target).apply {
            duration = spring.settledDurationMs().coerceIn(200L, 380L)
            interpolator = spring.toInterpolator()
            addUpdateListener { anim ->
                openProgress = (anim.animatedValue as Float).coerceIn(0f, 1f)
                invalidate()
            }
            start()
        }
    }

    private fun drawerWidthPx(): Float = min(width * 0.82f, 320f * hostDensity)

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (!props.open) return false
        val dw = drawerWidthPx()
        val inSheet = if (rtlMirror) event.x >= width - dw else event.x <= dw
        if (event.actionMasked == MotionEvent.ACTION_UP) {
            if (!inSheet) {
                emitter?.emit(NavigationDrawerCodec.onDismiss())
                return true
            }
            val startY = (if (props.header.isNotEmpty()) 72f else 24f) * hostDensity
            val rowH = 56f * hostDensity
            val idx = ((event.y - startY) / rowH).toInt()
            if (idx in items.indices) {
                emitter?.emit(NavigationDrawerCodec.onSelect(items[idx]))
            }
        }
        return true
    }

    override fun onDraw(canvas: Canvas) {
        if (!props.open || width <= 0 || height <= 0) return
        val theme = themeScope ?: return
        val tokens = Material3ColorTokens.resolve(theme)
        val w = width.toFloat()
        val h = height.toFloat()
        if (props.scrim) {
            scrimPaint.color = argbWithAlpha(0xFF000000.toInt(), 0.40f * openProgress)
            canvas.drawRect(0f, 0f, w, h, scrimPaint)
        }
        val dw = drawerWidthPx()
        val shift = dw * (1f - openProgress)
        val sheetLeft = if (rtlMirror) w - dw + shift else -shift
        val sheetRight = sheetLeft + dw
        sheetPaint.color = tokens.surfaceContainerLow
        val r = 16f * hostDensity
        rectF.set(sheetLeft, 0f, sheetRight, h)
        canvas.drawRoundRect(rectF, r, r, sheetPaint)

        var y = 24f * hostDensity
        if (props.header.isNotEmpty()) {
            headerPaint.color = tokens.onSurfaceVariant
            headerPaint.textSize = 14f * hostDensity
            canvas.drawText(props.header, sheetLeft + 28f * hostDensity, y + 24f * hostDensity, headerPaint)
            y += 48f * hostDensity
        }
        val rowH = 56f * hostDensity
        itemPaint.textSize = 14f * hostDensity
        val fm = itemPaint.fontMetrics
        for (i in items.indices) {
            val label = items[i]
            val selected = label == props.selected
            val rowTop = y + i * rowH
            if (selected) {
                pillPaint.color = tokens.secondaryContainer
                rectF.set(sheetLeft + 12f * hostDensity, rowTop + 4f * hostDensity, sheetRight - 12f * hostDensity, rowTop + rowH - 4f * hostDensity)
                canvas.drawRoundRect(rectF, 24f * hostDensity, 24f * hostDensity, pillPaint)
            }
            val ink = if (selected) tokens.onSecondaryContainer else tokens.onSurfaceVariant
            val iconName = icons.getOrNull(i).orEmpty()
            var tx = sheetLeft + 28f * hostDensity
            if (iconName.isNotEmpty()) {
                val iconSz = 22f * hostDensity
                ViewVectorIcons.draw(canvas, iconName, tx + iconSz * 0.5f, rowTop + rowH * 0.5f, iconSz, ink, selected, iconPaint, itemPaint, iconPath, rectF)
                tx += iconSz + 12f * hostDensity
            }
            itemPaint.color = ink
            itemPaint.typeface = Typeface.create(Typeface.DEFAULT, if (selected) 600 else 500, false)
            canvas.drawText(label, tx, rowTop + rowH * 0.5f - (fm.ascent + fm.descent) * 0.5f, itemPaint)
        }
        super.onDraw(canvas)
    }
}

internal class ViewNavigationDrawerBinding(
    override val id: String = ViewBuiltinsPlugin.NAVIGATION_DRAWER,
    override val design: String = ViewBuiltinsPlugin.DESIGN,
) : ViewComponentBinding<NavigationDrawerProps> {
    override val codec = NavigationDrawerCodec
    override val behaviors = listOf("modal", "navigation")

    override fun createView(context: Context): View = PerigeeNavigationDrawerView(context)
    override fun updateView(view: View, node: ViewNodeScope<NavigationDrawerProps>) = (view as PerigeeNavigationDrawerView).bindDrawer(node)
    override fun updatePalette(view: View, node: ViewNodeScope<NavigationDrawerProps>) = (view as PerigeeNavigationDrawerView).refreshSharedPalette()
}

// --- 45. BottomAppBar (`@perigee/bottom-app-bar`) ---

class PerigeeBottomAppBarView(context: Context) : View(context) {
    private var props: BottomAppBarProps = BottomAppBarCodec.initial
    private var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Light }
    private var hostDensity: Float = 1f
    private var rtlMirror: Boolean = false
    private var emitter: ViewEmitter? = null
    private var actionIcons: List<String> = emptyList()

    private val bgPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val fabPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val iconPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val iconFillPaint = TextPaint(Paint.ANTI_ALIAS_FLAG)
    private val iconPath = Path()
    private val fabRect = RectF()

    fun bindBottomAppBar(node: ViewNodeScope<BottomAppBarProps>) {
        props = node.props
        themeScope = node.theme
        hostDensity = node.density
        rtlMirror = node.rtl
        emitter = node.emitter
        actionIcons = splitPipes(props.actionIcons).filter(String::isNotEmpty)
        isClickable = true
        invalidate()
    }

    fun refreshPalette(theme: ViewTheme) {
        themeScope = theme
        invalidate()
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (event.actionMasked == MotionEvent.ACTION_UP) {
            if (props.fabIcon.isNotEmpty() && fabRect.contains(event.x, event.y)) {
                emitter?.emit(BottomAppBarCodec.onFabPress())
                return true
            }
            val slotW = 48f * hostDensity
            val startX = 12f * hostDensity
            val localX = if (rtlMirror) width - event.x - startX else event.x - startX
            val idx = (localX / slotW).toInt()
            if (idx in actionIcons.indices) {
                emitter?.emit(BottomAppBarCodec.onAction(idx))
                return true
            }
        }
        return true
    }

    override fun onDraw(canvas: Canvas) {
        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0f || h <= 0f) return
        val tokens = Material3ColorTokens.resolve(themeScope)
        bgPaint.color = props.containerColor?.let { themeScope.resolve(it) } ?: tokens.surfaceContainer
        canvas.drawRect(0f, 0f, w, h, bgPaint)

        val slotW = 48f * hostDensity
        val iconSz = 24f * hostDensity
        val startX = 12f * hostDensity
        for (i in actionIcons.indices) {
            val cx = if (rtlMirror) w - startX - (i + 0.5f) * slotW else startX + (i + 0.5f) * slotW
            ViewVectorIcons.draw(
                canvas,
                actionIcons[i],
                cx,
                h * 0.5f,
                iconSz,
                tokens.onSurfaceVariant,
                false,
                iconPaint,
                iconFillPaint,
                iconPath,
                fabRect,
            )
        }
        if (props.fabIcon.isNotEmpty()) {
            val fabSize = 56f * hostDensity
            val fabX = if (rtlMirror) 16f * hostDensity else w - 16f * hostDensity - fabSize
            val fabY = (h - fabSize) * 0.5f
            fabRect.set(fabX, fabY, fabX + fabSize, fabY + fabSize)
            fabPaint.color = tokens.primaryContainer
            val r = 16f * hostDensity
            canvas.drawRoundRect(fabRect, r, r, fabPaint)
            ViewVectorIcons.draw(
                canvas,
                props.fabIcon,
                fabX + fabSize * 0.5f,
                fabY + fabSize * 0.5f,
                iconSz,
                tokens.onPrimaryContainer,
                false,
                iconPaint,
                iconFillPaint,
                iconPath,
                RectF(),
            )
        } else {
            fabRect.setEmpty()
        }
    }
}

internal class ViewBottomAppBarBinding(
    override val id: String = ViewBuiltinsPlugin.BOTTOM_APP_BAR,
    override val design: String = ViewBuiltinsPlugin.DESIGN,
) : ViewComponentBinding<BottomAppBarProps> {
    override val codec = BottomAppBarCodec
    override val behaviors = listOf("toolbar")
    override val metrics = mapOf("bottom_app_bar" to VIEW_BOTTOM_APP_BAR_METRICS)

    override fun createView(context: Context): View = PerigeeBottomAppBarView(context)
    override fun updateView(view: View, node: ViewNodeScope<BottomAppBarProps>) = (view as PerigeeBottomAppBarView).bindBottomAppBar(node)
    override fun updatePalette(view: View, node: ViewNodeScope<BottomAppBarProps>) = (view as PerigeeBottomAppBarView).refreshPalette(node.theme)
}

// --- 46. Carousel (`@perigee/carousel`) ---

class PerigeeCarouselView(context: Context) : PerigeeCanvasGroup(context) {
    private var props: CarouselProps = CarouselCodec.initial
    private var emitter: ViewEmitter? = null
    private var downX: Float = 0f
    private var startScrollX: Int = 0
    private var dragging: Boolean = false

    init {
        clipChildren = true
    }

    fun bindCarousel(node: ViewNodeScope<CarouselProps>) {
        val prevSel = props.selectedIndex
        props = node.props
        emitter = node.emitter
        applySharedStyle(node.shared, node.theme, node.density)
        if (prevSel != props.selectedIndex && childCount > 0) {
            val stride = ((props.itemWidth + props.itemSpacing) * hostDensity).roundToInt().coerceAtLeast(1)
            scrollTo((props.selectedIndex.coerceIn(0, childCount - 1) * stride).coerceAtLeast(0), 0)
        }
    }

    override fun layoutManagedChildren(parentWidth: Int) {
        val itemW = (props.itemWidth.toFloat() * hostDensity).roundToInt().coerceAtLeast(1)
        val spacing = (props.itemSpacing.toFloat() * hostDensity).roundToInt().coerceAtLeast(0)
        val h = height.coerceAtLeast(0)
        var x = 0
        for (i in 0 until childCount) {
            val child = getChildAt(i)
            val lp = child.layoutParams as? LayoutParams
            val cw = lp?.rect?.width?.takeIf { it > 0 } ?: itemW
            val ch = lp?.rect?.height?.takeIf { it > 0 } ?: h
            child.measure(
                MeasureSpec.makeMeasureSpec(cw, MeasureSpec.EXACTLY),
                MeasureSpec.makeMeasureSpec(ch, MeasureSpec.EXACTLY),
            )
            child.layout(x, 0, x + cw, ch)
            x += cw + spacing
        }
    }

    override fun onInterceptTouchEvent(ev: MotionEvent): Boolean {
        when (ev.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                downX = ev.x
                startScrollX = scrollX
                dragging = false
            }
            MotionEvent.ACTION_MOVE -> {
                if (abs(ev.x - downX) > 8f * hostDensity) {
                    dragging = true
                    return true
                }
            }
        }
        return false
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        val stride = ((props.itemWidth + props.itemSpacing) * hostDensity).roundToInt().coerceAtLeast(1)
        val maxScroll = ((childCount - 1).coerceAtLeast(0) * stride)
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                downX = event.x
                startScrollX = scrollX
                return true
            }
            MotionEvent.ACTION_MOVE -> {
                val target = (startScrollX + (downX - event.x).roundToInt()).coerceIn(0, maxScroll)
                scrollTo(target, 0)
                return true
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                val nearest = if (stride > 0) ((scrollX.toFloat() / stride).roundToInt()).coerceIn(0, (childCount - 1).coerceAtLeast(0)) else 0
                scrollTo(nearest * stride, 0)
                emitter?.emit(CarouselCodec.onSelect(nearest))
                dragging = false
                return true
            }
        }
        return super.onTouchEvent(event)
    }
}

internal class ViewCarouselBinding(
    override val id: String = ViewBuiltinsPlugin.CAROUSEL,
    override val design: String = ViewBuiltinsPlugin.DESIGN,
) : ViewComponentBinding<CarouselProps> {
    override val codec = CarouselCodec
    override val behaviors = listOf("carousel", "scroll")

    override fun createView(context: Context): View = PerigeeCarouselView(context)
    override fun updateView(view: View, node: ViewNodeScope<CarouselProps>) = (view as PerigeeCarouselView).bindCarousel(node)
    override fun updatePalette(view: View, node: ViewNodeScope<CarouselProps>) = (view as PerigeeCarouselView).refreshSharedPalette()
}
