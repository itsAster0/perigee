package dev.perigee.view

import android.animation.ValueAnimator
import android.content.Context
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RectF
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.os.Build
import android.text.TextPaint
import android.text.TextUtils
import android.view.MotionEvent
import android.view.View
import android.view.WindowInsets
import android.view.animation.OvershootInterpolator
import dev.perigee.api.ColorPart
import dev.perigee.api.ColorRole
import dev.perigee.api.ControlMetrics
import dev.perigee.api.Edges
import dev.perigee.api.TextRecipe
import dev.perigee.api.TypeRole
import dev.perigee.builtins.generated.ProgressCodec
import dev.perigee.builtins.generated.ProgressProps
import dev.perigee.builtins.generated.ProgressVariant
import dev.perigee.builtins.generated.ScreenCodec
import dev.perigee.builtins.generated.ScreenProps
import dev.perigee.builtins.generated.SegmentedCodec
import dev.perigee.builtins.generated.SegmentedProps
import dev.perigee.builtins.generated.SheetCodec
import dev.perigee.builtins.generated.SheetProps
import dev.perigee.builtins.generated.TabsCodec
import dev.perigee.builtins.generated.TabsProps
import dev.perigee.builtins.generated.TextInputCodec
import dev.perigee.builtins.generated.TextInputProps
import kotlin.math.PI
import kotlin.math.min
import kotlin.math.roundToInt
import kotlin.math.sin

internal fun blendArgb(base: Int, overlay: Int, amount: Float): Int {
    val t = amount.coerceIn(0f, 1f)
    val inv = 1f - t
    val a = (Color.alpha(base) * inv + Color.alpha(overlay) * t).roundToInt().coerceIn(0, 255)
    val r = (Color.red(base) * inv + Color.red(overlay) * t).roundToInt().coerceIn(0, 255)
    val g = (Color.green(base) * inv + Color.green(overlay) * t).roundToInt().coerceIn(0, 255)
    val b = (Color.blue(base) * inv + Color.blue(overlay) * t).roundToInt().coerceIn(0, 255)
    return Color.argb(a, r, g, b)
}

internal fun tonalSurfaceContainer(theme: ViewTheme, level: Float = 0.06f): Int {
    val surface = theme.resolve(ColorRole.Surface, ColorPart.Fill)
    val accent = theme.resolve(ColorRole.Accent, ColorPart.Fill)
    val factor = if (theme.palette.dark) level * 1.5f else level
    return blendArgb(surface, accent, factor)
}

internal fun computeExpressiveButtonCornerRadiusPx(
    visualHeightPx: Float,
    density: Float,
    pressProgress: Float,
): Float {
    val pill = (visualHeightPx / 2f).coerceAtLeast(0f)
    val pressed = (Material3ViewPlugin.CORNER_MEDIUM_DP * density).coerceAtMost(pill)
    val t = pressProgress.coerceIn(0f, 1f)
    return pill + (pressed - pill) * t
}

internal fun computeConnectedSegmentRadii(
    index: Int,
    count: Int,
    isSelected: Boolean,
    outerRadiusPx: Float,
    innerRadiusPx: Float,
    rtl: Boolean,
): FloatArray {
    if (isSelected || count <= 1) {
        return FloatArray(8) { outerRadiusPx }
    }
    val visualIndex = if (rtl) count - 1 - index else index
    val left = if (visualIndex == 0) outerRadiusPx else innerRadiusPx
    val right = if (visualIndex == count - 1) outerRadiusPx else innerRadiusPx
    return floatArrayOf(left, left, right, right, right, right, left, left)
}

// --- Material 3 Expressive Tabs (`@perigee/tabs`) ---

/**
 * Material 3 Expressive navigation bar with animated sliding active indicator capsule,
 * tonal surface container elevation, touch highlight, and safe-area bottom inset handling.
 */
class Material3TabsView(context: Context) : PerigeeCanvasGroup(context) {
    private var props: TabsProps = TabsCodec.initial
    private var tabs: List<String> = emptyList()
    private var onSelectCallback: ((String) -> Unit)? = null

    private var animatedTabIndex: Float = -1f
    private var tabSlideAnimator: ValueAnimator? = null
    private var pressedTabIndex: Int = -1

    private val barPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val dividerPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val indicatorPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val pressPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val labelPaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply { textAlign = Paint.Align.CENTER }
    private val indicatorRect = RectF()

    init {
        clipChildren = true
    }

    fun bindMaterial3Tabs(node: ViewNodeScope<TabsProps>) {
        val nextProps = node.props
        val nextTabs = parseViewTabLabels(nextProps.labels)
        val prevIndex = tabs.indexOf(props.selected)
        val nextIndex = nextTabs.indexOf(nextProps.selected)

        props = nextProps
        tabs = nextTabs
        onSelectCallback = { tab -> node.emit(TabsCodec.onSelect(tab)) }
        applySharedStyle(node.shared, node.theme, node.density)
        applyViewAccessibility(this, resolveAccessibilityMetadata(node.shared, density = node.density))

        animateIndicator(prevIndex, nextIndex)
        invalidate()
    }

    private fun animateIndicator(prevIndex: Int, nextIndex: Int) {
        tabSlideAnimator?.cancel()
        tabSlideAnimator = null
        if (nextIndex < 0 || prevIndex < 0 || prevIndex == nextIndex || !isAttachedToWindow || !canRunViewAnimators()) {
            animatedTabIndex = nextIndex.toFloat()
            return
        }
        val start = if (animatedTabIndex >= 0f) animatedTabIndex else prevIndex.toFloat()
        tabSlideAnimator = ValueAnimator.ofFloat(start, nextIndex.toFloat()).apply {
            duration = 260L
            interpolator = OvershootInterpolator(0.75f)
            addUpdateListener { animator ->
                animatedTabIndex = animator.animatedValue as Float
                invalidate()
            }
            start()
        }
    }

    override fun onDetachedFromWindow() {
        tabSlideAnimator?.cancel()
        tabSlideAnimator = null
        super.onDetachedFromWindow()
    }

    private fun bottomSafeAreaPx(): Float {
        val insets = runCatching { rootWindowInsets }.getOrNull() ?: return 0f
        val rawBottom = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            insets.getInsets(WindowInsets.Type.navigationBars()).bottom
        } else {
            @Suppress("DEPRECATION")
            insets.systemWindowInsetBottom
        }
        val maxReserve = (height - VIEW_TAB_BAR_HEIGHT_DP * hostDensity).coerceAtLeast(0f)
        return rawBottom.toFloat().coerceIn(0f, maxReserve)
    }

    private fun tabIndexAt(x: Float): Int {
        if (tabs.isEmpty() || width <= 0) return -1
        val cellWidth = width.toFloat() / tabs.size.toFloat()
        val rawIndex = (x / cellWidth).toInt().coerceIn(0, tabs.lastIndex)
        return if (rtlMirror) tabs.lastIndex - rawIndex else rawIndex
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (tabs.isEmpty() || width <= 0 || height <= 0) return super.onTouchEvent(event)
        val totalBarPx = VIEW_TAB_BAR_HEIGHT_DP * hostDensity + bottomSafeAreaPx()
        val barTop = height - totalBarPx
        if (event.y >= barTop || pressedTabIndex >= 0) {
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    if (event.y >= barTop) {
                        pressedTabIndex = tabIndexAt(event.x)
                        invalidate()
                        return true
                    }
                }
                MotionEvent.ACTION_UP -> {
                    val idx = if (event.y >= barTop) tabIndexAt(event.x) else -1
                    pressedTabIndex = -1
                    invalidate()
                    if (idx in tabs.indices) {
                        onSelectCallback?.invoke(tabs[idx])
                    }
                    return true
                }
                MotionEvent.ACTION_CANCEL -> {
                    pressedTabIndex = -1
                    invalidate()
                    return true
                }
            }
        }
        return super.onTouchEvent(event)
    }

    override fun dispatchDraw(canvas: Canvas) {
        val safeBottom = bottomSafeAreaPx()
        val barPx = VIEW_TAB_BAR_HEIGHT_DP * hostDensity
        val barTop = tabsContentClipBottomPx(height, barPx + safeBottom, tabs.isNotEmpty())
        val save = if (tabs.isNotEmpty() && width > 0 && height > 0) {
            canvas.save().also { canvas.clipRect(0f, 0f, width.toFloat(), barTop) }
        } else {
            -1
        }
        super.dispatchDraw(canvas)
        if (save >= 0) {
            canvas.restoreToCount(save)
        }
        val theme = themeScope
        if (tabs.isEmpty() || theme == null || width <= 0 || height <= 0) return

        val contentCenterY = barTop + barPx / 2f

        // Elevated tonal container bar extending behind gesture navigation insets.
        barPaint.color = tonalSurfaceContainer(theme, level = 0.06f)
        canvas.drawRect(0f, barTop, width.toFloat(), height.toFloat(), barPaint)

        dividerPaint.color = argbWithAlpha(theme.palette.outline, 0.2f)
        canvas.drawRect(0f, barTop, width.toFloat(), barTop + hostDensity, dividerPaint)

        val tonal = theme.palette.tonal
        val tonalInk = theme.palette.tonalInk
        val surfaceInk = theme.resolve(ColorRole.Surface, ColorPart.Ink)
        val cellW = width.toFloat() / tabs.size.toFloat()
        val selectedIndex = tabs.indexOf(props.selected)

        // Sliding expressive active indicator capsule.
        if (selectedIndex in tabs.indices) {
            val logicalPos = if (animatedTabIndex >= 0f) {
                animatedTabIndex.coerceIn(0f, (tabs.size - 1).toFloat())
            } else {
                selectedIndex.toFloat()
            }
            val visualPos = if (rtlMirror) (tabs.size - 1).toFloat() - logicalPos else logicalPos
            val cx = cellW * (visualPos + 0.5f)
            val pillW = (cellW * 0.78f).coerceIn(56f * hostDensity, 92f * hostDensity)
            val pillH = 36f * hostDensity
            indicatorRect.set(cx - pillW / 2f, contentCenterY - pillH / 2f, cx + pillW / 2f, contentCenterY + pillH / 2f)
            indicatorPaint.color = tonal
            canvas.drawRoundRect(indicatorRect, pillH / 2f, pillH / 2f, indicatorPaint)
        }

        // Touch press state layer.
        if (pressedTabIndex in tabs.indices) {
            val visualPressed = if (rtlMirror) tabs.lastIndex - pressedTabIndex else pressedTabIndex
            val cx = cellW * (visualPressed + 0.5f)
            val pillW = (cellW * 0.82f).coerceIn(56f * hostDensity, 96f * hostDensity)
            val pillH = 40f * hostDensity
            indicatorRect.set(cx - pillW / 2f, contentCenterY - pillH / 2f, cx + pillW / 2f, contentCenterY + pillH / 2f)
            pressPaint.color = argbWithAlpha(surfaceInk, 0.1f)
            canvas.drawRoundRect(indicatorRect, pillH / 2f, pillH / 2f, pressPaint)
        }

        labelPaint.textSize = 13f * hostDensity
        val fm = labelPaint.fontMetrics
        val baseline = contentCenterY - (fm.ascent + fm.descent) / 2f
        val maxTextW = (cellW - 12f * hostDensity).coerceAtLeast(0f)

        for (i in tabs.indices) {
            val tab = tabs[i]
            val selected = i == selectedIndex
            val visualIndex = if (rtlMirror) tabs.lastIndex - i else i
            val cx = cellW * (visualIndex + 0.5f)
            labelPaint.color = if (selected) tonalInk else argbWithAlpha(surfaceInk, 0.78f)
            labelPaint.typeface = Typeface.create(Typeface.DEFAULT, if (selected) 700 else 500, false)
            val drawn = TextUtils.ellipsize(tab, labelPaint, maxTextW, TextUtils.TruncateAt.END).toString()
            canvas.drawText(drawn, cx, baseline, labelPaint)
        }
    }
}

internal object Material3TabsBinding : ViewComponentBinding<TabsProps> {
    override val codec = TabsCodec
    override val id = Material3ViewPlugin.TABS
    override val design = Material3ViewPlugin.DESIGN
    override val behaviors = listOf("navigation", "tabs")
    override val metrics = mapOf("tabs.bar" to VIEW_TABS_BAR_METRICS)

    override fun createView(context: Context): View = Material3TabsView(context)

    override fun updateView(view: View, node: ViewNodeScope<TabsProps>) {
        (view as Material3TabsView).bindMaterial3Tabs(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<TabsProps>) {
        (view as Material3TabsView).refreshSharedPalette()
    }
}

// --- Material 3 Expressive Screen (`@perigee/screen`) ---

/** Material 3 Expressive top app bar with small & large emphasized typography and tonal header surface. */
class Material3ScreenView(context: Context) : PerigeeCanvasGroup(context) {
    private var props: ScreenProps = ScreenCodec.initial
    private val barBgPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val dividerPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val titlePaint = TextPaint(Paint.ANTI_ALIAS_FLAG)

    fun bindMaterial3Screen(node: ViewNodeScope<ScreenProps>) {
        props = node.props
        applySharedStyle(node.shared, node.theme, node.density)
        applyViewAccessibility(
            this,
            resolveAccessibilityMetadata(
                node.shared,
                defaultLabel = props.title.takeIf { it.isNotBlank() },
                density = node.density,
            ),
        )
    }

    override fun dispatchDraw(canvas: Canvas) {
        super.dispatchDraw(canvas)
        val barDp = viewScreenBarHeightDp(props)
        val theme = themeScope
        if (barDp <= 0f || theme == null || width <= 0) return

        val barPx = barDp * hostDensity
        barBgPaint.color = tonalSurfaceContainer(theme, level = if (props.largeTitle) 0.03f else 0.05f)
        canvas.drawRect(0f, 0f, width.toFloat(), barPx, barBgPaint)

        dividerPaint.color = argbWithAlpha(theme.palette.outline, 0.18f)
        canvas.drawRect(0f, barPx - hostDensity, width.toFloat(), barPx, dividerPaint)

        titlePaint.color = theme.resolve(ColorRole.Surface, ColorPart.Ink)
        titlePaint.textSize = (if (props.largeTitle) 32f else 22f) * hostDensity
        titlePaint.typeface = Typeface.create(Typeface.DEFAULT, if (props.largeTitle) 700 else 600, false)
        val padStart = 20f * hostDensity
        val maxW = (width - padStart * 2f).coerceAtLeast(0f)
        val drawn = TextUtils.ellipsize(props.title, titlePaint, maxW, TextUtils.TruncateAt.END).toString()
        val fm = titlePaint.fontMetrics
        val baseline = if (props.largeTitle) {
            barPx - 24f * hostDensity
        } else {
            barPx / 2f - (fm.ascent + fm.descent) / 2f
        }
        val x = if (rtlMirror) width - padStart - titlePaint.measureText(drawn) else padStart
        canvas.drawText(drawn, x, baseline, titlePaint)
    }
}

internal object Material3ScreenBinding : ViewComponentBinding<ScreenProps> {
    override val codec = ScreenCodec
    override val id = Material3ViewPlugin.SCREEN
    override val design = Material3ViewPlugin.DESIGN
    override val behaviors = listOf("navigation", "top_bar")
    override val metrics = mapOf(
        "screen.bar" to VIEW_SCREEN_TOP_BAR_METRICS,
        "screen.bar.large_title" to VIEW_SCREEN_LARGE_TOP_BAR_METRICS,
    )

    override fun createView(context: Context): View = Material3ScreenView(context)

    override fun updateView(view: View, node: ViewNodeScope<ScreenProps>) {
        (view as Material3ScreenView).bindMaterial3Screen(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<ScreenProps>) {
        (view as Material3ScreenView).refreshSharedPalette()
    }
}

// --- Material 3 Expressive TextInput (`@perigee/text-input`) ---

/**
 * Material 3 Expressive outlined text field inheriting [PerigeeTextInputView]'s full IME
 * composing-span guard, `editSeq` monotonicity, UTF-16 clamping, and island size reporting.
 */
class Material3TextInputView(context: Context) : PerigeeTextInputView(context) {
    private val containerDrawable = GradientDrawable().apply {
        shape = GradientDrawable.RECTANGLE
    }
    private var fieldFocused: Boolean = false
    private var initializedStyle: Boolean = false

    init {
        background = containerDrawable
    }

    override fun bindTextInput(node: ViewNodeScope<TextInputProps>) {
        super.bindTextInput(node)
        val padH = (16f * hostDensity).roundToInt()
        val padV = (12f * hostDensity).roundToInt()
        if (!initializedStyle || paddingLeft != padH || paddingTop != padV) {
            setPadding(padH, padV, padH, padV)
            initializedStyle = true
        }
        applyPaletteColors()
    }

    override fun onFocusChanged(focused: Boolean, direction: Int, previouslyFocusedRect: android.graphics.Rect?) {
        super.onFocusChanged(focused, direction, previouslyFocusedRect)
        if (fieldFocused != focused) {
            fieldFocused = focused
            applyPaletteColors()
            invalidate()
        }
    }

    override fun applyPaletteColors() {
        val fade = if (props.disabled) 0.38f else 1f
        val ink = themeScope.resolve(ColorRole.Surface, ColorPart.Ink)
        val accent = themeScope.resolve(ColorRole.Accent, ColorPart.Fill)
        val outline = themeScope.palette.outline
        setTextColor(argbWithAlpha(ink, fade))
        setHintTextColor(argbWithAlpha(ink, if (props.disabled) 0.3f else 0.62f))

        val cornerPx = Material3ViewPlugin.CORNER_MEDIUM_DP * hostDensity
        containerDrawable.cornerRadius = cornerPx
        val fillColor = tonalSurfaceContainer(themeScope, level = if (fieldFocused) 0.06f else 0.03f)
        containerDrawable.setColor(argbWithAlpha(fillColor, if (props.disabled) 0.5f else 1f))
        val strokePx = ((if (fieldFocused && !props.disabled) 2f else 1f) * hostDensity).roundToInt().coerceAtLeast(1)
        val strokeColor = if (fieldFocused && !props.disabled) accent else argbWithAlpha(outline, fade * 0.85f)
        containerDrawable.setStroke(strokePx, strokeColor)
    }
}

internal object Material3TextInputBinding : ViewComponentBinding<TextInputProps> {
    override val codec = TextInputCodec
    override val id = Material3ViewPlugin.TEXT_INPUT
    override val design = Material3ViewPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "editable", "focus", "ime", "keyboard")

    override fun createView(context: Context): View = Material3TextInputView(context)

    override fun updateView(view: View, node: ViewNodeScope<TextInputProps>) {
        (view as Material3TextInputView).bindTextInput(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<TextInputProps>) {
        (view as Material3TextInputView).refreshPalette(node.theme)
    }
}

// --- Material 3 Expressive Sheet (`@perigee/sheet`) ---

/**
 * Material 3 Expressive modal bottom sheet with `28dp` top corners, `32×4dp` drag handle,
 * elevated tonal surface container, and full predictive-back support from [PerigeeSheetView].
 */
class Material3SheetView(context: Context) : PerigeeSheetView(context) {
    init {
        scrimPaint.color = 0x8A000000.toInt()
    }

    override fun contentHandleReserveDp(): Float = 36f

    override fun onDraw(canvas: Canvas) {
        if (!props.open) return
        val w = width.toFloat()
        val h = height.toFloat()
        val theme = themeScope ?: return
        val top = sheetTopPx()

        canvas.drawRect(0f, 0f, w, h, scrimPaint)

        val corner = Material3ViewPlugin.CORNER_EXTRA_LARGE_DP * hostDensity
        sheetPaint.color = tonalSurfaceContainer(theme, level = 0.05f)
        sheetRect.set(0f, top, w, h + corner)
        canvas.drawRoundRect(sheetRect, corner, corner, sheetPaint)

        // M3 Expressive drag handle: 32×4dp centered with 16dp top margin.
        val handleW = 32f * hostDensity
        val handleH = 4f * hostDensity
        val handleTop = top + 16f * hostDensity
        handlePaint.color = argbWithAlpha(theme.palette.outline, 0.55f)
        handleRect.set((w - handleW) / 2f, handleTop, (w + handleW) / 2f, handleTop + handleH)
        canvas.drawRoundRect(handleRect, handleH / 2f, handleH / 2f, handlePaint)
    }
}

internal object Material3SheetBinding : ViewComponentBinding<SheetProps> {
    override val codec = SheetCodec
    override val id = Material3ViewPlugin.SHEET
    override val design = Material3ViewPlugin.DESIGN
    override val behaviors = listOf("modal", "sheet")

    override fun createView(context: Context): View = Material3SheetView(context)

    override fun updateView(view: View, node: ViewNodeScope<SheetProps>) {
        (view as Material3SheetView).bindSheet(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<SheetProps>) {
        (view as Material3SheetView).refreshSharedPalette()
    }

    override fun destroyView(view: View, node: ViewNodeScope<SheetProps>) {
        (view as Material3SheetView).unbindBack()
    }
}

// --- Material 3 Expressive Connected Segmented Button Group (`@perigee/segmented`) ---

private val M3_SEGMENTED_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 148f, 48f)

/**
 * Material 3 Expressive connected button group: outer ends use full pill corners (`20dp`),
 * inner connected edges use `6dp` corners with a `2dp` gap, and the active segment morphs
 * into a full pill with an animated sliding selection indicator and leading checkmark.
 */
class Material3SegmentedView(context: Context) : PerigeeSegmentedView(context) {
    private val segmentPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val pillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val checkPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeCap = Paint.Cap.ROUND
        strokeJoin = Paint.Join.ROUND
    }
    private val labelPaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply { textAlign = Paint.Align.CENTER }
    private val segmentPath = Path()
    private val checkPath = Path()
    private val rectF = RectF()

    override fun onDraw(canvas: Canvas) {
        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0f || h <= 0f || options.isEmpty()) return

        val fade = if (props.disabled) 0.38f else 1f
        val visualH = (40f * hostDensity).coerceAtMost(h)
        val top = (h - visualH) / 2f
        val bottom = top + visualH
        val outerR = visualH / 2f
        val innerR = 6f * hostDensity
        val gap = 2f * hostDensity

        val count = options.size
        val totalGap = gap * (count - 1).coerceAtLeast(0)
        val segW = ((w - totalGap) / count.toFloat()).coerceAtLeast(1f)
        val selectedIndex = resolvedSegmentedIndex(options, props.selected)

        val inactiveBg = tonalSurfaceContainer(themeScope, level = 0.08f)
        val activeBg = themeScope.resolve(ColorRole.Accent, ColorPart.Fill)
        val activeInk = themeScope.resolve(ColorRole.Accent, ColorPart.Ink)
        val surfaceInk = themeScope.resolve(ColorRole.Surface, ColorPart.Ink)

        // Draw connected segment surfaces.
        for (i in 0 until count) {
            val visualIdx = if (rtlMirror) count - 1 - i else i
            val left = visualIdx * (segW + gap)
            val right = left + segW
            val radii = computeConnectedSegmentRadii(
                index = i,
                count = count,
                isSelected = i == selectedIndex,
                outerRadiusPx = outerR,
                innerRadiusPx = innerR,
                rtl = rtlMirror,
            )
            rectF.set(left, top, right, bottom)
            segmentPath.reset()
            segmentPath.addRoundRect(rectF, radii, Path.Direction.CW)
            segmentPaint.color = argbWithAlpha(inactiveBg, fade)
            canvas.drawPath(segmentPath, segmentPaint)
        }

        // Animated sliding full-pill active selection capsule.
        if (selectedIndex in 0 until count) {
            val logicalPos = if (animatedIndex >= 0f) {
                animatedIndex.coerceIn(0f, (count - 1).toFloat())
            } else {
                selectedIndex.toFloat()
            }
            val visualPos = if (rtlMirror) (count - 1).toFloat() - logicalPos else logicalPos
            val left = visualPos * (segW + gap)
            val right = left + segW
            rectF.set(left, top, right, bottom)
            pillPaint.color = argbWithAlpha(activeBg, fade)
            canvas.drawRoundRect(rectF, outerR, outerR, pillPaint)
        }

        // Labels (with compact leading checkmark on the active segment when width permits).
        val env = textEnv
        val style = resolveTextStyle(TextRecipe(TypeRole.Label), env?.styles ?: Material3ViewPlugin.TEXT_STYLES)
        labelPaint.textSize = spToPx(style.fontSizeSp, hostDensity, env?.fontScale ?: 1f, env?.displayMetrics)
        val fm = labelPaint.fontMetrics
        val baseline = top + visualH / 2f - (fm.ascent + fm.descent) / 2f

        for (i in 0 until count) {
            val isSelected = i == selectedIndex
            val visualIdx = if (rtlMirror) count - 1 - i else i
            val left = visualIdx * (segW + gap)
            val cx = left + segW / 2f

            labelPaint.color = argbWithAlpha(if (isSelected) activeInk else surfaceInk, fade)
            labelPaint.typeface = Typeface.create(Typeface.DEFAULT, if (isSelected) 700 else 500, false)

            val showCheck = isSelected && segW >= 68f * hostDensity
            val iconSize = 12f * hostDensity
            val iconGap = 5f * hostDensity
            val maxTextW = (segW - (if (showCheck) iconSize + iconGap + 14f * hostDensity else 12f * hostDensity))
                .coerceAtLeast(0f)
            val drawn = TextUtils.ellipsize(options[i], labelPaint, maxTextW, TextUtils.TruncateAt.END).toString()

            if (showCheck) {
                val textW = labelPaint.measureText(drawn)
                val groupW = iconSize + iconGap + textW
                val groupLeft = cx - groupW / 2f
                val iconCx = groupLeft + iconSize / 2f
                val iconCy = top + visualH / 2f
                val s = iconSize * 0.42f
                checkPath.reset()
                checkPath.moveTo(iconCx - s * 0.85f, iconCy + s * 0.05f)
                checkPath.lineTo(iconCx - s * 0.15f, iconCy + s * 0.75f)
                checkPath.lineTo(iconCx + s * 0.9f, iconCy - s * 0.65f)
                checkPaint.color = argbWithAlpha(activeInk, fade)
                checkPaint.strokeWidth = (1.8f * hostDensity).coerceAtLeast(1.4f)
                canvas.drawPath(checkPath, checkPaint)
                canvas.drawText(drawn, groupLeft + iconSize + iconGap + textW / 2f, baseline, labelPaint)
            } else {
                canvas.drawText(drawn, cx, baseline, labelPaint)
            }
        }
    }
}

internal object Material3SegmentedBinding : ViewComponentBinding<SegmentedProps> {
    override val codec = SegmentedCodec
    override val id = Material3ViewPlugin.SEGMENTED
    override val design = Material3ViewPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "focus", "keyboard", "selection")
    override val metrics = mapOf("segmented" to M3_SEGMENTED_METRICS)

    override fun createView(context: Context): View = Material3SegmentedView(context)

    override fun updateView(view: View, node: ViewNodeScope<SegmentedProps>) {
        (view as Material3SegmentedView).bindSegmented(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<SegmentedProps>) {
        (view as Material3SegmentedView).refreshPalette(node.theme)
    }
}

// --- Material 3 Expressive Progress Indicator (`@perigee/progress`) ---

/**
 * Material 3 Expressive linear and circular progress indicator with track-indicator gap,
 * stop indicator dot (linear determinate), and thick rounded-cap ring.
 */
class Material3ProgressView(context: Context) : PerigeeProgressView(context) {
    private val m3FillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val m3StrokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeCap = Paint.Cap.ROUND
    }
    private val m3Rect = RectF()

    override fun drawLinear(canvas: Canvas, w: Float, h: Float, activeColor: Int, trackColor: Int) {
        val trackH = (6f * hostDensity).coerceAtMost(h).coerceAtLeast(2f)
        val top = (h - trackH) / 2f
        val bottom = top + trackH
        val r = trackH / 2f
        val gap = 4f * hostDensity

        val value = props.value
        if (value != null) {
            val fraction = clampProgressFraction(value)
            val activeW = w * fraction
            // Active bar.
            if (activeW > 0f) {
                m3FillPaint.color = activeColor
                if (rtlMirror) {
                    m3Rect.set(w - activeW, top, w, bottom)
                } else {
                    m3Rect.set(0f, top, activeW, bottom)
                }
                canvas.drawRoundRect(m3Rect, r, r, m3FillPaint)
            }
            // Inactive track after gap.
            val trackStart = if (activeW > 0f) (activeW + gap).coerceAtMost(w) else 0f
            if (w - trackStart > 0.5f) {
                m3FillPaint.color = trackColor
                if (rtlMirror) {
                    m3Rect.set(0f, top, w - trackStart, bottom)
                } else {
                    m3Rect.set(trackStart, top, w, bottom)
                }
                canvas.drawRoundRect(m3Rect, r, r, m3FillPaint)
            }
            // M3 Expressive stop indicator dot at end of track.
            if (fraction < 0.98f && w > trackH * 2f) {
                val dotR = (2f * hostDensity).coerceAtMost(r * 0.7f)
                val dotCx = if (rtlMirror) r else w - r
                m3FillPaint.color = activeColor
                canvas.drawCircle(dotCx, h / 2f, dotR, m3FillPaint)
            }
        } else {
            // Indeterminate traveling pill with subtle secondary pulse.
            m3FillPaint.color = trackColor
            m3Rect.set(0f, top, w, bottom)
            canvas.drawRoundRect(m3Rect, r, r, m3FillPaint)

            m3FillPaint.color = activeColor
            val pillW = w * (0.28f + 0.14f * sin(indeterminatePhase * PI).toFloat())
            val travel = w + pillW
            val head = indeterminatePhase * travel - pillW
            val left = head.coerceIn(0f, w)
            val right = (head + pillW).coerceIn(0f, w)
            if (right > left) {
                if (rtlMirror) {
                    m3Rect.set(w - right, top, w - left, bottom)
                } else {
                    m3Rect.set(left, top, right, bottom)
                }
                canvas.drawRoundRect(m3Rect, r, r, m3FillPaint)
            }
        }
    }

    override fun drawCircular(canvas: Canvas, w: Float, h: Float, activeColor: Int, trackColor: Int) {
        val minDim = min(w, h)
        val strokeW = (4.5f * hostDensity).coerceAtMost(minDim / 4f).coerceAtLeast(2f)
        val diameter = (minDim - strokeW).coerceAtLeast(1f)
        val left = (w - diameter) / 2f
        val top = (h - diameter) / 2f
        m3Rect.set(left, top, left + diameter, top + diameter)
        m3StrokePaint.strokeWidth = strokeW

        val value = props.value
        if (value != null) {
            val fraction = clampProgressFraction(value)
            val activeSweep = 360f * fraction
            val gapDeg = if (fraction > 0.02f && fraction < 0.98f) 14f else 0f
            val trackStart = -90f + activeSweep + gapDeg
            val trackSweep = (360f - activeSweep - gapDeg * 2f).coerceAtLeast(0f)
            if (trackSweep > 0f) {
                m3StrokePaint.color = trackColor
                canvas.drawArc(m3Rect, trackStart, trackSweep, false, m3StrokePaint)
            }
            if (activeSweep > 0f) {
                m3StrokePaint.color = activeColor
                canvas.drawArc(m3Rect, -90f, activeSweep, false, m3StrokePaint)
            }
        } else {
            val startAngle = indeterminatePhase * 360f - 90f
            val sweepAngle = 60f + 190f * sin(indeterminatePhase * PI).toFloat()
            val gapDeg = 16f
            val trackSweep = (360f - sweepAngle - gapDeg * 2f).coerceAtLeast(0f)
            if (trackSweep > 0f) {
                m3StrokePaint.color = trackColor
                canvas.drawArc(m3Rect, startAngle + sweepAngle + gapDeg, trackSweep, false, m3StrokePaint)
            }
            m3StrokePaint.color = activeColor
            canvas.drawArc(m3Rect, startAngle, sweepAngle, false, m3StrokePaint)
        }
    }
}

internal object Material3ProgressBinding : ViewComponentBinding<ProgressProps> {
    override val codec = ProgressCodec
    override val id = Material3ViewPlugin.PROGRESS
    override val design = Material3ViewPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "progress")
    override val variants = ProgressVariant.entries.map { it.name.lowercase() }
    override val metrics = mapOf("progress" to VIEW_PROGRESS_METRICS)

    override fun createView(context: Context): View = Material3ProgressView(context)

    override fun updateView(view: View, node: ViewNodeScope<ProgressProps>) {
        (view as Material3ProgressView).bindProgress(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<ProgressProps>) {
        (view as Material3ProgressView).refreshPalette(node.theme)
    }
}
