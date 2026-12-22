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
import android.graphics.drawable.ShapeDrawable
import android.graphics.drawable.shapes.PathShape
import android.text.TextPaint
import android.view.MotionEvent
import android.view.View
import dev.perigee.api.ColorPart
import dev.perigee.api.ColorRole
import dev.perigee.api.ControlLabel
import dev.perigee.api.ControlMetrics
import dev.perigee.api.Edges
import dev.perigee.api.ShapeKind
import dev.perigee.builtins.generated.ButtonCodec
import dev.perigee.builtins.generated.ButtonLoadingIndicator
import dev.perigee.builtins.generated.ButtonProps
import dev.perigee.builtins.generated.ButtonShape
import dev.perigee.builtins.generated.ButtonSize
import dev.perigee.builtins.generated.ButtonVariant
import dev.perigee.builtins.generated.SliderCodec
import dev.perigee.builtins.generated.SliderProps
import dev.perigee.builtins.generated.SliderSize
import dev.perigee.builtins.generated.SwitchCodec
import dev.perigee.builtins.generated.SwitchProps
import dev.perigee.builtins.generated.ViewCodec
import dev.perigee.builtins.generated.ViewProps
import kotlin.math.abs
import kotlin.math.min
import kotlin.math.roundToInt

/**
 * Optional Material 3 Expressive View design (`design = "material3"`) built strictly on Android
 * platform primitives (`View`, `RippleDrawable`, `GradientDrawable`, `ValueAnimator`, `Canvas`,
 * `Path`) and the public [PerigeeViewPlugin] SDK with zero Compose, zero `androidx.*`, and zero
 * Material dependencies.
 *
 * Coexists cleanly alongside [ViewBuiltinsPlugin] (`"android-view"`) and [RetroViewPlugin]
 * (`"retro"`) in the same [ViewPlatformRegistry] for live `selectDesign` switching.
 */
class Material3ViewPlugin : PerigeeViewPlugin {
    override val id: String = "@perigee/material3-view"

    override fun register(registrar: ViewPlatformRegistrar) {
        registrar.component(Material3SurfaceBinding)
        registrar.component(Material3ButtonBinding)
        registrar.component(Material3SwitchBinding)
        registrar.component(Material3SliderBinding)
        registrar.component(Material3TabsBinding)
        registrar.component(Material3ScreenBinding)
        registrar.component(Material3TextInputBinding)
        registrar.component(Material3SheetBinding)
        registrar.component(Material3SegmentedBinding)
        registrar.component(Material3ProgressBinding)
        registrar.component(Material3LoadingIndicatorBinding)
        registrar.component(Material3FloatingToolbarBinding)
        registrar.component(Material3SplitButtonBinding)
        registrar.component(Material3FabBinding)
        registrar.component(Material3IconButtonBinding)
        registrar.component(Material3CheckboxBinding)
        registrar.component(Material3RadioBinding)
        registrar.component(Material3ChipBinding)
        registrar.component(ViewDialogBinding(DIALOG, DESIGN) { Material3DialogView(it) })
        registrar.component(ViewSnackbarBinding(SNACKBAR, DESIGN) { Material3SnackbarView(it) })
        registrar.component(ViewSearchBarBinding(SEARCH_BAR, DESIGN) { Material3SearchBarView(it) })
        registrar.component(ViewMenuBinding(MENU, DESIGN) { Material3MenuView(it) })
        registrar.component(ViewPickerBinding(PICKER, DESIGN) { Material3PickerView(it) })
        registrar.component(ViewNavRailBinding(NAV_RAIL, DESIGN, { Material3NavRailView(it) }, M3_NAV_RAIL_COLLAPSED_METRICS))
        registrar.component(ViewAppBarBinding(APP_BAR, DESIGN))
        registrar.component(ViewButtonGroupBinding(BUTTON_GROUP, DESIGN))
        registrar.component(ViewFabMenuBinding(FAB_MENU, DESIGN))
        registrar.component(ViewCardBinding(CARD, DESIGN))
        registrar.component(ViewBadgeBinding(BADGE, DESIGN))
        registrar.component(ViewDividerBinding(DIVIDER, DESIGN))
        registrar.component(ViewListItemBinding(LIST_ITEM, DESIGN))
        registrar.component(ViewTooltipBinding(TOOLTIP, DESIGN))
        registrar.component(ViewNavigationDrawerBinding(NAVIGATION_DRAWER, DESIGN))
        registrar.component(ViewBottomAppBarBinding(BOTTOM_APP_BAR, DESIGN))
        registrar.component(ViewCarouselBinding(CAROUSEL, DESIGN))
    }

    companion object {
        const val DESIGN: String = "material3"
        const val VIEW: String = "@perigee/m3-view"
        const val BUTTON: String = "@perigee/m3-button"
        const val SWITCH: String = "@perigee/m3-switch"
        const val SLIDER: String = "@perigee/m3-slider"
        const val TABS: String = "@perigee/m3-tabs"
        const val SCREEN: String = "@perigee/m3-screen"
        const val TEXT_INPUT: String = "@perigee/m3-text-input"
        const val SHEET: String = "@perigee/m3-sheet"
        const val SEGMENTED: String = "@perigee/m3-segmented"
        const val PROGRESS: String = "@perigee/m3-progress"
        const val LOADING_INDICATOR: String = "@perigee/m3-loading-indicator"
        const val FLOATING_TOOLBAR: String = "@perigee/m3-floating-toolbar"
        const val SPLIT_BUTTON: String = "@perigee/m3-split-button"
        const val FAB: String = "@perigee/m3-fab"
        const val ICON_BUTTON: String = "@perigee/m3-icon-button"
        const val CHECKBOX: String = "@perigee/m3-checkbox"
        const val RADIO: String = "@perigee/m3-radio"
        const val CHIP: String = "@perigee/m3-chip"
        const val DIALOG: String = "@perigee/m3-dialog"
        const val SNACKBAR: String = "@perigee/m3-snackbar"
        const val SEARCH_BAR: String = "@perigee/m3-search-bar"
        const val MENU: String = "@perigee/m3-menu"
        const val PICKER: String = "@perigee/m3-picker"
        const val NAV_RAIL: String = "@perigee/m3-nav-rail"
        const val APP_BAR: String = "@perigee/m3-app-bar"
        const val BUTTON_GROUP: String = "@perigee/m3-button-group"
        const val FAB_MENU: String = "@perigee/m3-fab-menu"
        const val CARD: String = "@perigee/m3-card"
        const val BADGE: String = "@perigee/m3-badge"
        const val DIVIDER: String = "@perigee/m3-divider"
        const val LIST_ITEM: String = "@perigee/m3-list-item"
        const val TOOLTIP: String = "@perigee/m3-tooltip"
        const val NAVIGATION_DRAWER: String = "@perigee/m3-navigation-drawer"
        const val BOTTOM_APP_BAR: String = "@perigee/m3-bottom-app-bar"
        const val CAROUSEL: String = "@perigee/m3-carousel"

        /** Material 3 Expressive shape corner scale in dp (`ShapeTokens.kt`). */
        const val CORNER_EXTRA_SMALL_DP: Float = Material3ShapeScale.EXTRA_SMALL_DP
        const val CORNER_SMALL_DP: Float = Material3ShapeScale.SMALL_DP
        const val CORNER_MEDIUM_DP: Float = Material3ShapeScale.MEDIUM_DP
        const val CORNER_LARGE_DP: Float = Material3ShapeScale.LARGE_DP
        const val CORNER_LARGE_INCREASED_DP: Float = Material3ShapeScale.LARGE_INCREASED_DP
        const val CORNER_EXTRA_LARGE_DP: Float = Material3ShapeScale.EXTRA_LARGE_DP
        const val CORNER_EXTRA_LARGE_INCREASED_DP: Float = Material3ShapeScale.EXTRA_LARGE_INCREASED_DP
        const val CORNER_EXTRA_EXTRA_LARGE_DP: Float = Material3ShapeScale.EXTRA_EXTRA_LARGE_DP

        /** Material 3 baseline typography scale (BodyMedium / TitleLarge / LabelLarge). */
        val TEXT_STYLES: ViewTextStyles = ViewTextStyles(
            body = ViewTextRoleStyle(14f, 20f, 0.25f, 400),
            title = ViewTextRoleStyle(22f, 28f, 0f, 400),
            label = ViewTextRoleStyle(14f, 20f, 0.1f, 500),
        )

        /** Material 3 Expressive emphasized typography scale (`TypographyTokens.kt`). */
        val EXPRESSIVE_TEXT_STYLES: ViewTextStyles = ViewTextStyles(
            body = Material3TypographyScale.BodyMediumEmphasized,
            title = Material3TypographyScale.TitleLargeEmphasized,
            label = Material3TypographyScale.LabelLargeEmphasized,
        )

        /** Material 3 Expressive typography scale with OpenType tabular numerals (`tnum`) enabled. */
        val TABULAR_EXPRESSIVE_TEXT_STYLES: ViewTextStyles = EXPRESSIVE_TEXT_STYLES.withTabularNumerals()
    }
}

private fun makeRipple(rippleColor: Int, cornerRadiusPx: Float): RippleDrawable {
    val mask = GradientDrawable().apply {
        shape = GradientDrawable.RECTANGLE
        cornerRadius = cornerRadiusPx
        setColor(0xFFFFFFFF.toInt())
    }
    return RippleDrawable(ColorStateList.valueOf(rippleColor), null, mask)
}

// --- Material 3 Surface (`@perigee/view`) ---

/** M3 tonal surface tint alpha for elevation levels; strictly 0 for flat `elevation <= 0`. */
internal fun material3ElevationTintAlpha(elevationDp: Double, dark: Boolean): Float {
    if (elevationDp <= 0.0) return 0f
    val base = when {
        elevationDp < 2.0 -> 0.05f
        elevationDp < 5.0 -> 0.08f
        elevationDp < 7.0 -> 0.11f
        elevationDp < 10.0 -> 0.12f
        else -> 0.14f
    }
    return if (dark) base else base * 0.7f
}

/** Material 3 tonal surface container with platform `RippleDrawable` state layer when clickable. */
class Material3SurfaceView(context: Context) : PerigeeBoxView(context) {
    private val tintPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val tintRect = RectF()
    private val tintPath = Path()
    private val rippleMaskPath = Path()
    private var rippleInteractive: Boolean = false
    private var rippleRadiusPx: Float = -1f
    private var rippleShape: ShapeKind = ShapeKind.Rect
    private var rippleW: Int = -1
    private var rippleH: Int = -1
    private var rippleInk: Int = 0

    fun bindMaterial3Surface(node: ViewNodeScope<ViewProps>) {
        bindBox(node)
        syncRipple()
    }

    fun refreshMaterial3Palette() {
        syncRipple()
        refreshSharedPalette()
    }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        if (rippleInteractive && (sharedProps.shape != ShapeKind.Rect || sharedProps.radius > 0.0)) {
            syncRipple()
        }
    }

    private fun syncRipple() {
        val interactive = isClickable && isEnabled
        val theme = themeScope
        if (!interactive || theme == null) {
            if (rippleInteractive) {
                foreground = null
                rippleInteractive = false
            }
            return
        }
        val shape = sharedProps.shape
        val w = width
        val h = height
        val radiusPx = when (shape) {
            ShapeKind.Pill -> if (w > 0 && h > 0) min(w, h) * 0.5f else 9999f
            ShapeKind.Rect -> {
                val raw = (sharedProps.radius.toFloat() * hostDensity).coerceAtLeast(0f)
                if (w > 0 && h > 0) raw.coerceAtMost(min(w, h) * 0.5f) else raw
            }
            else -> 0f
        }
        val ink = argbWithAlpha(theme.resolve(ColorRole.Surface, ColorPart.Ink), 0.12f)
        val sizeMatters = shape != ShapeKind.Rect
        val sizeChanged = sizeMatters && (rippleW != w || rippleH != h)
        // Replacing a foreground requests layout. A palette change only needs new ink.
        val ripple = foreground as? RippleDrawable
        if (ripple != null && rippleInteractive && rippleShape == shape && rippleRadiusPx == radiusPx && !sizeChanged) {
            if (rippleInk != ink) ripple.setColor(ColorStateList.valueOf(ink))
            rippleInk = ink
        } else {
            foreground = makeShapeRipple(ink, shape, radiusPx, w, h)
            rippleInteractive = true
            rippleShape = shape
            rippleRadiusPx = radiusPx
            rippleW = w
            rippleH = h
            rippleInk = ink
        }
    }

    private fun makeShapeRipple(ink: Int, shape: ShapeKind, radiusPx: Float, w: Int, h: Int): RippleDrawable {
        if (shape != ShapeKind.Rect && shape != ShapeKind.Pill && w > 0 && h > 0 &&
            Material3ExpressiveShapes.buildOrganicShapePath(shape, 0f, 0f, w.toFloat(), h.toFloat(), rippleMaskPath)
        ) {
            val mask = ShapeDrawable(PathShape(Path(rippleMaskPath), w.toFloat(), h.toFloat())).apply {
                paint.color = 0xFFFFFFFF.toInt()
            }
            return RippleDrawable(ColorStateList.valueOf(ink), null, mask)
        }
        return makeRipple(ink, radiusPx)
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        val theme = themeScope ?: return
        if (sharedProps.background == null || width <= 0 || height <= 0) return
        val tintAlpha = material3ElevationTintAlpha(sharedProps.elevation, theme.isEffectiveDark())
        if (tintAlpha <= 0f) return
        val w = width.toFloat()
        val h = height.toFloat()
        tintPaint.color = argbWithAlpha(theme.resolve(ColorRole.Accent, ColorPart.Fill), tintAlpha)
        if (Material3ExpressiveShapes.buildOrganicShapePath(sharedProps.shape, 0f, 0f, w, h, tintPath)) {
            canvas.drawPath(tintPath, tintPaint)
            return
        }
        tintRect.set(0f, 0f, w, h)
        if (sharedProps.shape == ShapeKind.Rect && hasPerCornerRadius(sharedProps)) {
            val radii = resolveCornerRadiiPx(w, h, sharedProps, hostDensity, rtlMirror)
            tintPath.reset()
            tintPath.addRoundRect(tintRect, radii, Path.Direction.CW)
            canvas.drawPath(tintPath, tintPaint)
            return
        }
        val radiusPx = if (sharedProps.shape == ShapeKind.Pill) {
            min(w, h) * 0.5f
        } else {
            (sharedProps.radius.toFloat() * hostDensity).coerceAtMost(min(w, h) * 0.5f).coerceAtLeast(0f)
        }
        if (radiusPx > 0f) canvas.drawRoundRect(tintRect, radiusPx, radiusPx, tintPaint)
        else canvas.drawRect(tintRect, tintPaint)
    }
}

internal object Material3SurfaceBinding : ViewComponentBinding<ViewProps> {
    override val codec = ViewCodec
    override val id = Material3ViewPlugin.VIEW
    override val design = Material3ViewPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "focus", "keyboard", "press")

    override fun createView(context: Context): View = Material3SurfaceView(context)

    override fun updateView(view: View, node: ViewNodeScope<ViewProps>) {
        (view as Material3SurfaceView).bindMaterial3Surface(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<ViewProps>) {
        (view as Material3SurfaceView).refreshMaterial3Palette()
    }
}

// --- Material 3 Button (`@perigee/button`) ---

/**
 * One Material 3 Expressive button size (`ButtonXSmallTokens` … `ButtonXLargeTokens` and
 * `ButtonDefaults` content padding and type). Heights are the visual container; the frame keeps the
 * 48dp touch target for the smaller sizes.
 */
internal data class Material3ButtonSizeSpec(
    val heightDp: Float,
    val horizontalDp: Float,
    val squareCornerDp: Float,
    val pressedCornerDp: Float,
    val iconDp: Float,
    val iconGapDp: Float,
    val outlineDp: Float,
    val label: ControlLabel?,
) {
    fun metrics(): ControlMetrics {
        val minHeight = heightDp.coerceAtLeast(48f)
        val labelLine = label?.lineHeightSp ?: 20f
        val vertical = ((heightDp - labelLine) / 2f).coerceAtLeast(6f)
        return ControlMetrics(
            inset = Edges(horizontalDp, vertical, horizontalDp, vertical),
            minWidth = heightDp.coerceAtLeast(48f),
            minHeight = minHeight,
            label = label,
        )
    }

    companion object {
        private val XSmall = Material3ButtonSizeSpec(32f, 12f, Material3ShapeScale.MEDIUM_DP, Material3ShapeScale.SMALL_DP, 20f, 4f, 1f, null)
        private val Small = Material3ButtonSizeSpec(40f, 16f, Material3ShapeScale.MEDIUM_DP, Material3ShapeScale.SMALL_DP, 20f, 8f, 1f, null)
        private val Medium = Material3ButtonSizeSpec(
            56f, 24f, Material3ShapeScale.LARGE_DP, Material3ShapeScale.MEDIUM_DP, 24f, 8f, 1f,
            ControlLabel(sizeSp = 16f, lineHeightSp = 24f, trackingSp = 0.15f, weight = 500),
        )
        private val Large = Material3ButtonSizeSpec(
            96f, 48f, Material3ShapeScale.EXTRA_LARGE_DP, Material3ShapeScale.LARGE_DP, 32f, 12f, 2f,
            ControlLabel(sizeSp = 24f, lineHeightSp = 32f, trackingSp = 0f, weight = 400),
        )
        private val XLarge = Material3ButtonSizeSpec(
            136f, 64f, Material3ShapeScale.EXTRA_LARGE_DP, Material3ShapeScale.LARGE_DP, 40f, 16f, 3f,
            ControlLabel(sizeSp = 32f, lineHeightSp = 40f, trackingSp = 0f, weight = 400),
        )

        fun of(size: ButtonSize): Material3ButtonSizeSpec = when (size) {
            ButtonSize.Xsmall -> XSmall
            ButtonSize.Small -> Small
            ButtonSize.Medium -> Medium
            ButtonSize.Large -> Large
            ButtonSize.Xlarge -> XLarge
        }
    }
}

/** `button.<variant>` for the default size, `button.<variant>.<size>` for the others. */
internal fun material3ButtonMetricKey(variant: ButtonVariant, size: ButtonSize): String =
    if (size == ButtonSize.Small) variant.metricKey() else "${variant.metricKey()}.${size.name.lowercase()}"

/**
 * Material 3 Expressive button and toggle button colors (`FilledButtonTokens`,
 * `TonalButtonTokens`, `OutlinedButtonTokens`): an unchecked toggle sits on the neutral container,
 * and a checked one takes the variant's selected roles.
 */
internal fun resolveMaterial3ButtonColors(props: ButtonProps, theme: ViewTheme): ViewButtonColors {
    val tokens = Material3ColorTokens.resolve(theme)
    val base = when {
        props.destructive -> resolveButtonColors(props, theme)
        props.variant == ButtonVariant.Tonal && !theme.overrides(ColorRole.Accent) ->
            ViewButtonColors(tokens.secondaryContainer, tokens.onSecondaryContainer, null)
        props.variant == ButtonVariant.Outlined -> ViewButtonColors(
            0x00000000,
            tokens.primary,
            if (!theme.overrides(ColorRole.Accent)) tokens.outlineVariant else tokens.outline,
        )
        else -> resolveButtonColors(props, theme)
    }
    val resolved = if (props.destructive || !(props.toggle || props.checked)) {
        base
    } else if (props.checked) {
        when (props.variant) {
            ButtonVariant.Filled -> ViewButtonColors(tokens.primary, tokens.onPrimary, null)
            ButtonVariant.Tonal -> ViewButtonColors(tokens.secondary, tokens.onSecondary, null)
            ButtonVariant.Outlined -> ViewButtonColors(tokens.inverseSurface, tokens.inverseOnSurface, null)
            ButtonVariant.Plain -> ViewButtonColors(tokens.primary, tokens.onPrimary, null)
        }
    } else {
        when (props.variant) {
            ButtonVariant.Filled -> ViewButtonColors(tokens.surfaceContainer, tokens.onSurfaceVariant, null)
            ButtonVariant.Tonal -> ViewButtonColors(tokens.secondaryContainer, tokens.onSecondaryContainer, null)
            ButtonVariant.Outlined -> ViewButtonColors(0x00000000, tokens.onSurfaceVariant, tokens.outlineVariant)
            ButtonVariant.Plain -> base
        }
    }
    return ViewButtonColors(
        fill = props.containerColor?.let { theme.resolve(it) } ?: resolved.fill,
        ink = props.contentColor?.let { theme.resolve(it) } ?: resolved.ink,
        border = resolved.border,
    )
}

/** Material 3 Expressive full-pill button with shape-morphing press corner radius and native ripple. */
class Material3ButtonView(context: Context) : View(context) {
    private var props: ButtonProps = ButtonCodec.initial
    private var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Material3Light }
    private var textEnv: ViewTextEnvironment? = null
    private var hostDensity: Float = 1f
    private var pressedVisual: Boolean = false
    private var pressMorphProgress: Float = 0f
    private var morphAnimator: ValueAnimator? = null
    private var loadingAngle: Float = 0f
    private var loadingMorphStep: Int = 0
    private var loadingMorphProgress: Float = 0f
    private var loadingMorphRotationDeg: Float = 90f
    private var loadingGlobalRotationDeg: Float = 0f
    private var loadingAnimator: ValueAnimator? = null
    private var loadingRotationAnimator: ValueAnimator? = null
    private var onPressCallback: (() -> Unit)? = null

    private val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE }
    private val labelPaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
        textAlign = Paint.Align.CENTER
        typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
    }
    private val iconPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val iconPath = Path()
    private val shapePath = Path()
    private val rectF = RectF()
    private var rtlMirror: Boolean = false
    private var lastRippleColor: Int = 0
    private var lastRippleRadius: Float = -1f

    init {
        isClickable = true
        isFocusable = true
    }

    fun bindMaterial3Button(node: ViewNodeScope<ButtonProps>) {
        props = node.props
        themeScope = node.theme
        textEnv = node.textEnvironment
        hostDensity = node.density
        rtlMirror = node.rtl
        onPressCallback = { node.emit(ButtonCodec.onPress()) }

        val interactive = !props.disabled && !props.loading
        isEnabled = interactive
        bindClickAction(interactive) {
            if (!props.disabled && !props.loading) onPressCallback?.invoke()
        }
        syncLoadingAnimator()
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
        syncRipple()
        invalidate()
    }

    fun refreshPalette(theme: ViewTheme) {
        themeScope = theme
        syncRipple()
        invalidate()
    }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        syncRipple()
    }

    private fun syncRipple() {
        if (props.disabled) {
            foreground = null
            lastRippleColor = 0
            return
        }
        val colors = resolveMaterial3ButtonColors(props, themeScope)
        val rippleColor = argbWithAlpha(colors.ink, 0.14f)
        val radius = (height / 2f).coerceAtLeast(20f * hostDensity)
        val ripple = foreground as? RippleDrawable
        if (ripple != null && radius == lastRippleRadius) {
            if (rippleColor != lastRippleColor) ripple.setColor(ColorStateList.valueOf(rippleColor))
            lastRippleColor = rippleColor
        } else {
            foreground = makeRipple(rippleColor, radius)
            lastRippleColor = rippleColor
            lastRippleRadius = radius
        }
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (!props.disabled) {
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    pressedVisual = true
                    animatePressMorph(1f)
                    invalidate()
                }
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                    if (pressedVisual) {
                        pressedVisual = false
                        animatePressMorph(0f)
                        invalidate()
                    }
                }
            }
        }
        return super.onTouchEvent(event)
    }

    private fun animatePressMorph(target: Float) {
        morphAnimator?.cancel()
        morphAnimator = null
        if (!isAttachedToWindow || !canRunViewAnimators()) {
            pressMorphProgress = target
            return
        }
        val spring = if (target > 0.5f) {
            Material3MotionScheme.ExpressiveDefaultEffects
        } else {
            Material3MotionScheme.ExpressiveFastSpatial
        }
        morphAnimator = ValueAnimator.ofFloat(pressMorphProgress, target).apply {
            duration = spring.settledDurationMs()
            interpolator = spring.toInterpolator()
            addUpdateListener { animator ->
                pressMorphProgress = (animator.animatedValue as Float).coerceIn(0f, 1f)
                invalidate()
            }
            start()
        }
    }

    private fun syncLoadingAnimator() {
        val shouldAnimate = props.loading && isAttachedToWindow && canRunViewAnimators()
        if (!shouldAnimate) {
            loadingAnimator?.cancel()
            loadingAnimator = null
            loadingRotationAnimator?.cancel()
            loadingRotationAnimator = null
            return
        }
        val expressive = props.loadingIndicator == ButtonLoadingIndicator.Expressive
        if (expressive) {
            if (loadingAnimator == null || loadingRotationAnimator == null) {
                loadingAnimator?.cancel()
                loadingRotationAnimator?.cancel()
                loadingAnimator = ValueAnimator.ofFloat(0f, 1f).apply {
                    duration = Material3ExpressiveShapes.MORPH_INTERVAL_MS
                    repeatCount = ValueAnimator.INFINITE
                    repeatMode = ValueAnimator.RESTART
                    interpolator = Material3ExpressiveShapes.MorphInterpolator
                    addListener(object : android.animation.AnimatorListenerAdapter() {
                        override fun onAnimationRepeat(animation: android.animation.Animator) {
                            loadingMorphStep =
                                (loadingMorphStep + 1) % Material3ExpressiveShapes.IndeterminateSequence.size
                            loadingMorphRotationDeg = (loadingMorphRotationDeg + 90f) % 360f
                        }
                    })
                    addUpdateListener { anim ->
                        loadingMorphProgress = anim.animatedValue as Float
                        invalidate()
                    }
                    start()
                }
                loadingRotationAnimator = ValueAnimator.ofFloat(0f, 360f).apply {
                    duration = Material3ExpressiveShapes.GLOBAL_ROTATION_DURATION_MS
                    repeatCount = ValueAnimator.INFINITE
                    repeatMode = ValueAnimator.RESTART
                    interpolator = android.view.animation.LinearInterpolator()
                    addUpdateListener { anim ->
                        loadingGlobalRotationDeg = anim.animatedValue as Float
                    }
                    start()
                }
            }
        } else {
            loadingRotationAnimator?.cancel()
            loadingRotationAnimator = null
            if (loadingAnimator == null) {
                loadingAnimator = ValueAnimator.ofFloat(0f, 360f).apply {
                    duration = 900L
                    repeatCount = ValueAnimator.INFINITE
                    interpolator = android.view.animation.LinearInterpolator()
                    addUpdateListener { anim ->
                        loadingAngle = anim.animatedValue as Float
                        invalidate()
                    }
                    start()
                }
            }
        }
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        syncLoadingAnimator()
    }

    override fun onDetachedFromWindow() {
        morphAnimator?.cancel()
        morphAnimator = null
        loadingAnimator?.cancel()
        loadingAnimator = null
        loadingRotationAnimator?.cancel()
        loadingRotationAnimator = null
        super.onDetachedFromWindow()
    }

    override fun onDraw(canvas: Canvas) {
        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0f || h <= 0f) return

        val colors = resolveMaterial3ButtonColors(props, themeScope)
        val disabledAlpha = if (props.disabled) 0.38f else 1f
        val spec = Material3ButtonSizeSpec.of(props.size)
        val visualH = (spec.heightDp * hostDensity).coerceAtMost(h)
        val top = (h - visualH) / 2f
        val bottom = top + visualH
        // Expressive shape: Round (pill) <-> Square (corner scale) morph on `checked` toggle + press morph.
        val isSquareResting = (props.shape == ButtonShape.Square) xor props.checked
        val restRadius = if (isSquareResting) (spec.squareCornerDp * hostDensity).coerceAtMost(visualH * 0.5f) else visualH * 0.5f
        val pressedRadius = props.pressedRadius?.let { (it.toFloat() * hostDensity).coerceIn(0f, visualH * 0.5f) }
            ?: (spec.pressedCornerDp * hostDensity).coerceAtMost(restRadius)
        val radius = restRadius + (pressedRadius - restRadius) * pressMorphProgress.coerceIn(0f, 1f)
        // In a connected group only the outer corners stay round.
        val connected = (parent as? PerigeeButtonGroupView)?.connectedPosition(this)?.let { position ->
            connectedButtonRadii(position, visualH, hostDensity, pressMorphProgress, props.checked, rtlMirror)
        }
        fun drawShape(paint: Paint) {
            if (connected == null) {
                canvas.drawRoundRect(rectF, radius, radius, paint)
            } else {
                shapePath.reset()
                shapePath.addRoundRect(rectF, connected, Path.Direction.CW)
                canvas.drawPath(shapePath, paint)
            }
        }

        if (colors.fill != 0) {
            fillPaint.color = argbWithAlpha(colors.fill, if (props.disabled) 0.12f else 1f)
            rectF.set(0f, top, w, bottom)
            drawShape(fillPaint)
        }
        if (pressedVisual && !props.disabled) {
            fillPaint.color = argbWithAlpha(colors.ink, 0.12f)
            rectF.set(0f, top, w, bottom)
            drawShape(fillPaint)
        }

        val border = when {
            isFocused -> (2f * hostDensity) to themeScope.resolve(ColorRole.Accent, ColorPart.Fill)
            colors.border != null -> (spec.outlineDp * hostDensity) to argbWithAlpha(colors.border, disabledAlpha)
            else -> null
        }
        if (border != null) {
            val (bw, bc) = border
            if (connected != null) {
                strokePaint.color = bc
                strokePaint.strokeWidth = bw
                rectF.set(bw / 2f, top + bw / 2f, w - bw / 2f, bottom - bw / 2f)
                drawShape(strokePaint)
            } else {
                computeBorderGeometry(w, visualH, bw, radius)?.let { g ->
                    strokePaint.color = bc
                    strokePaint.strokeWidth = g.strokeWidth
                    rectF.set(g.left, top + g.top, g.right, top + g.bottom)
                    canvas.drawRoundRect(rectF, g.cornerRadius, g.cornerRadius, strokePaint)
                }
            }
        }

        val env = textEnv
        val style = resolveTextStyle(
            props.variant.textRecipe().copy(control = material3ButtonMetricKey(props.variant, props.size)),
            env?.styles ?: Material3ViewPlugin.TEXT_STYLES,
            env?.metrics?.controls ?: Material3ButtonBinding.metrics,
        )
        labelPaint.textSize = spToPx(style.fontSizeSp, hostDensity, env?.fontScale ?: 1f, env?.displayMetrics)
        labelPaint.typeface = resolvedLabelTypeface(env, style.fontWeight)
        labelPaint.letterSpacing = if (style.fontSizeSp > 0f) style.letterSpacingSp / style.fontSizeSp else 0f
        labelPaint.color = argbWithAlpha(colors.ink, disabledAlpha)
        val fm = labelPaint.fontMetrics
        val baseline = h / 2f - (fm.ascent + fm.descent) / 2f
        if (props.loading) {
            if (props.loadingIndicator == ButtonLoadingIndicator.Expressive) {
                val activeDiameter = (min(spec.iconDp + 4f, 22f) * hostDensity).coerceAtMost(visualH * 0.62f)
                val rotation = loadingMorphProgress * 90f + loadingMorphRotationDeg + loadingGlobalRotationDeg
                Material3ExpressiveShapes.buildMorphedPath(
                    fromIndex = loadingMorphStep,
                    progress = loadingMorphProgress,
                    centerX = w * 0.5f,
                    centerY = h * 0.5f,
                    diameter = activeDiameter,
                    rotationDeg = rotation,
                    outPath = iconPath,
                )
                fillPaint.color = colors.ink
                canvas.drawPath(iconPath, fillPaint)
            } else {
                val spinnerR = (min(spec.iconDp, 18f) * 0.5f * hostDensity).coerceAtMost(visualH * 0.34f)
                strokePaint.color = colors.ink
                strokePaint.strokeWidth = 2.4f * hostDensity
                strokePaint.strokeCap = Paint.Cap.ROUND
                rectF.set(w * 0.5f - spinnerR, h * 0.5f - spinnerR, w * 0.5f + spinnerR, h * 0.5f + spinnerR)
                canvas.drawArc(rectF, loadingAngle, 260f, false, strokePaint)
            }
        } else if (props.icon.isNotEmpty()) {
            val iconPx = (spec.iconDp * hostDensity).coerceAtMost(visualH * 0.58f)
            val gap = spec.iconGapDp * hostDensity
            val textW = labelPaint.measureText(props.label)
            val totalW = iconPx + gap + textW
            val startX = (w - totalW) * 0.5f
            ViewVectorIcons.draw(
                canvas, props.icon, startX + iconPx * 0.5f, h * 0.5f, iconPx,
                argbWithAlpha(colors.ink, disabledAlpha), props.checked, iconPaint, labelPaint, iconPath,
            )
            labelPaint.textAlign = Paint.Align.LEFT
            canvas.drawText(props.label, startX + iconPx + gap, baseline, labelPaint)
            labelPaint.textAlign = Paint.Align.CENTER
        } else {
            canvas.drawText(props.label, w / 2f, baseline, labelPaint)
        }
    }
}

internal object Material3ButtonBinding : ViewComponentBinding<ButtonProps> {
    override val codec = ButtonCodec
    override val id = Material3ViewPlugin.BUTTON
    override val design = Material3ViewPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "disabled", "focus", "keyboard", "press")
    override val variants = ButtonVariant.entries.map { it.name.lowercase() }

    /**
     * Material 3 pill button proportions (distinct from android-view and retro for live swap
     * verification), plus `button.<variant>.<size>` frames and label type for the Expressive sizes.
     */
    override val metrics: Map<String, ControlMetrics> = buildMap {
        for (variant in ButtonVariant.entries) {
            val horizontal = if (variant == ButtonVariant.Plain) 12f else 24f
            val small = Material3ButtonSizeSpec.of(ButtonSize.Small)
            val base = ControlMetrics(inset = Edges(horizontal, 10f, horizontal, 10f), minWidth = 64f, minHeight = 48f)
            put(variant.metricKey(), base)
            put("${variant.metricKey()}.icon", base.withLeadingIcon(small.iconDp + small.iconGapDp))
            for (size in ButtonSize.entries) {
                val spec = Material3ButtonSizeSpec.of(size)
                val key = material3ButtonMetricKey(variant, size)
                if (key == variant.metricKey()) continue
                val sized = spec.metrics()
                put(key, sized)
                put("$key.icon", sized.withLeadingIcon(spec.iconDp + spec.iconGapDp))
            }
        }
    }

    override fun createView(context: Context): View = Material3ButtonView(context)

    override fun updateView(view: View, node: ViewNodeScope<ButtonProps>) {
        (view as Material3ButtonView).bindMaterial3Button(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<ButtonProps>) {
        (view as Material3ButtonView).refreshPalette(node.theme)
    }
}

// --- Material 3 Switch (`@perigee/switch`) ---

private val M3_SWITCH_METRICS = ControlMetrics(Edges(0f, 0f, 0f, 0f), 52f, 32f)

/** Material 3 switch with 52×32dp pill track, 16dp/24dp/28dp thumb sizing, and checkmark icon. */
class Material3SwitchView(context: Context) : View(context) {
    private var props: SwitchProps = SwitchCodec.initial
    private var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Material3Light }
    private var hostDensity: Float = 1f
    private var pressedVisual: Boolean = false
    private var thumbProgress: Float = 0f
    private var hasBoundOnce: Boolean = false
    private var thumbAnimator: ValueAnimator? = null
    private var toggleCallback: (() -> Unit)? = null

    private val trackPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val borderPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE }
    private val thumbPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val iconPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeCap = Paint.Cap.ROUND
        strokeJoin = Paint.Join.ROUND
    }
    private val iconTextPaint = TextPaint(Paint.ANTI_ALIAS_FLAG)
    private val trackRect = RectF()
    private val checkPath = Path()

    init {
        isClickable = true
        isFocusable = true
    }

    fun bindMaterial3Switch(node: ViewNodeScope<SwitchProps>) {
        val prevChecked = props.checked
        props = node.props
        themeScope = node.theme
        hostDensity = node.density
        toggleCallback = { node.emit(SwitchCodec.onChange(!props.checked)) }
        isEnabled = !props.disabled
        bindClickAction(!props.disabled) {
            if (!props.disabled) toggleCallback?.invoke()
        }
        val target = if (props.checked) 1f else 0f
        if (!hasBoundOnce || prevChecked == props.checked || !isAttachedToWindow || !canRunViewAnimators()) {
            thumbAnimator?.cancel()
            thumbAnimator = null
            thumbProgress = target
        } else {
            thumbAnimator?.cancel()
            val spring = Material3MotionScheme.ExpressiveFastSpatial
            thumbAnimator = ValueAnimator.ofFloat(thumbProgress, target).apply {
                duration = spring.settledDurationMs()
                interpolator = spring.toInterpolator()
                addUpdateListener { animator ->
                    thumbProgress = (animator.animatedValue as Float).coerceIn(0f, 1f)
                    invalidate()
                }
                start()
            }
        }
        hasBoundOnce = true
        applyViewAccessibility(
            this,
            resolveAccessibilityMetadata(
                shared = node.shared,
                defaultLabel = props.label,
                defaultRoleClassName = "android.widget.Switch",
                interactive = true,
                enabled = !props.disabled,
                checkedOverride = props.checked,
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

    override fun onDetachedFromWindow() {
        thumbAnimator?.cancel()
        thumbAnimator = null
        super.onDetachedFromWindow()
    }

    override fun onDraw(canvas: Canvas) {
        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0f || h <= 0f) return

        val fade = if (props.disabled) 0.38f else 1f
        val colors = resolveMaterial3SwitchColors(props.checked, themeScope)

        val trackW = (52f * hostDensity).coerceAtMost(w)
        val trackH = (32f * hostDensity).coerceAtMost(h)
        val left = (w - trackW) / 2f
        val top = (h - trackH) / 2f
        val radius = trackH / 2f

        trackRect.set(left, top, left + trackW, top + trackH)
        trackPaint.color = argbWithAlpha(colors.track, fade)
        canvas.drawRoundRect(trackRect, radius, radius, trackPaint)

        if (colors.border != null) {
            borderPaint.color = argbWithAlpha(colors.border, fade)
            borderPaint.strokeWidth = 2f * hostDensity
            val inset = borderPaint.strokeWidth / 2f
            trackRect.set(left + inset, top + inset, left + trackW - inset, top + trackH - inset)
            canvas.drawRoundRect(
                trackRect,
                (radius - inset).coerceAtLeast(0f),
                (radius - inset).coerceAtLeast(0f),
                borderPaint,
            )
        }

        // Material 3 thumb diameters: 28dp pressed, 24dp checked (or unchecked with icon), 16dp unchecked without icon.
        val restDiameter = resolveMaterial3SwitchThumbRestDiameterDp(
            thumbProgress = thumbProgress,
            hasUncheckedIcon = props.uncheckedIcon.isNotBlank(),
        ) * hostDensity
        val thumbDiameter = (if (pressedVisual && !props.disabled) 28f * hostDensity else restDiameter)
            .coerceAtMost(trackH - 2f * hostDensity)
        val thumbRadius = thumbDiameter / 2f
        val thumbCx = left + radius + thumbProgress * (trackW - trackH).coerceAtLeast(0f)
        val thumbCy = top + radius

        thumbPaint.color = argbWithAlpha(colors.thumb, fade)
        canvas.drawCircle(thumbCx, thumbCy, thumbRadius, thumbPaint)

        val iconColor = argbWithAlpha(colors.icon, fade)
        when (val thumbIcon = resolveMaterial3SwitchThumbIcon(props)) {
            Material3SwitchThumbIcon.None -> Unit
            Material3SwitchThumbIcon.DefaultCheck -> {
                val s = thumbRadius * 0.55f
                checkPath.reset()
                checkPath.moveTo(thumbCx - s * 0.75f, thumbCy + s * 0.05f)
                checkPath.lineTo(thumbCx - s * 0.15f, thumbCy + s * 0.65f)
                checkPath.lineTo(thumbCx + s * 0.8f, thumbCy - s * 0.55f)
                iconPaint.style = Paint.Style.STROKE
                iconPaint.strokeCap = Paint.Cap.ROUND
                iconPaint.strokeJoin = Paint.Join.ROUND
                iconPaint.color = iconColor
                iconPaint.strokeWidth = (2f * hostDensity).coerceAtLeast(1.5f)
                canvas.drawPath(checkPath, iconPaint)
            }
            is Material3SwitchThumbIcon.Vector -> {
                val iconSizePx = (thumbIcon.sizeDp * hostDensity).coerceAtMost(thumbDiameter * 0.85f)
                ViewVectorIcons.draw(
                    canvas = canvas,
                    name = thumbIcon.name,
                    cx = thumbCx,
                    cy = thumbCy,
                    sizePx = iconSizePx,
                    color = iconColor,
                    filled = false,
                    paint = iconPaint,
                    textPaint = iconTextPaint,
                    path = checkPath,
                )
            }
        }
    }
}

internal const val M3_SWITCH_ICON_DP: Float = 16f

internal sealed interface Material3SwitchThumbIcon {
    data object None : Material3SwitchThumbIcon
    data object DefaultCheck : Material3SwitchThumbIcon
    data class Vector(val name: String, val sizeDp: Float) : Material3SwitchThumbIcon
}

internal fun resolveMaterial3SwitchThumbIcon(props: SwitchProps): Material3SwitchThumbIcon =
    if (props.checked) {
        val icon = props.checkedIcon.trim()
        if (icon.isNotEmpty()) Material3SwitchThumbIcon.Vector(icon, M3_SWITCH_ICON_DP)
        else Material3SwitchThumbIcon.DefaultCheck
    } else {
        val icon = props.uncheckedIcon.trim()
        if (icon.isNotEmpty()) Material3SwitchThumbIcon.Vector(icon, M3_SWITCH_ICON_DP)
        else Material3SwitchThumbIcon.None
    }

internal fun resolveMaterial3SwitchThumbRestDiameterDp(
    thumbProgress: Float,
    hasUncheckedIcon: Boolean,
): Float {
    val uncheckedDiameter = if (hasUncheckedIcon) 24f else 16f
    return uncheckedDiameter + (24f - uncheckedDiameter) * thumbProgress.coerceIn(0f, 1f)
}

internal data class Material3SwitchColors(
    val track: Int,
    val border: Int?,
    val thumb: Int,
    val icon: Int,
)

/**
 * Material 3 Expressive switch colors (`SwitchTokens`): checked track uses `primary` with
 * `onPrimary` thumb and `onPrimaryContainer` icon; unchecked track uses `surfaceContainerHighest`
 * with `outline` border & thumb and `surfaceContainerHighest` icon.
 */
internal fun resolveMaterial3SwitchColors(checked: Boolean, theme: ViewTheme): Material3SwitchColors {
    val tokens = Material3ColorTokens.resolve(theme)
    return if (checked) {
        Material3SwitchColors(
            track = tokens.primary,
            border = null,
            thumb = tokens.onPrimary,
            icon = tokens.onPrimaryContainer,
        )
    } else {
        Material3SwitchColors(
            track = tokens.surfaceContainerHighest,
            border = tokens.outline,
            thumb = tokens.outline,
            icon = tokens.surfaceContainerHighest,
        )
    }
}

internal object Material3SwitchBinding : ViewComponentBinding<SwitchProps> {
    override val codec = SwitchCodec
    override val id = Material3ViewPlugin.SWITCH
    override val design = Material3ViewPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "checked", "disabled", "focus", "keyboard", "toggle")
    override val metrics = mapOf("switch" to M3_SWITCH_METRICS)

    override fun createView(context: Context): View = Material3SwitchView(context)

    override fun updateView(view: View, node: ViewNodeScope<SwitchProps>) {
        (view as Material3SwitchView).bindMaterial3Switch(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<SwitchProps>) {
        (view as Material3SwitchView).refreshPalette(node.theme)
    }
}

// --- Material 3 Slider (`@perigee/slider`) ---

/**
 * One Material 3 Expressive slider size: track height, handle height and the track's outer corner.
 * XSmall is the `SliderTokens` default; the larger sizes follow the Expressive slider scale.
 */
internal data class Material3SliderSizeSpec(val trackDp: Float, val handleDp: Float, val cornerDp: Float) {
    fun metrics(): ControlMetrics = ControlMetrics(Edges(0f, 0f, 0f, 0f), 128f, handleDp.coerceAtLeast(48f))

    companion object {
        private val XSmall = Material3SliderSizeSpec(16f, 44f, 8f)
        private val Small = Material3SliderSizeSpec(24f, 44f, 8f)
        private val Medium = Material3SliderSizeSpec(40f, 52f, 12f)
        private val Large = Material3SliderSizeSpec(56f, 68f, 16f)
        private val XLarge = Material3SliderSizeSpec(96f, 108f, 28f)

        fun of(size: SliderSize): Material3SliderSizeSpec = when (size) {
            SliderSize.Xsmall -> XSmall
            SliderSize.Small -> Small
            SliderSize.Medium -> Medium
            SliderSize.Large -> Large
            SliderSize.Xlarge -> XLarge
        }
    }
}

private val M3_SLIDER_METRICS: Map<String, ControlMetrics> = buildMap {
    put("slider", Material3SliderSizeSpec.of(SliderSize.Xsmall).metrics())
    for (size in SliderSize.entries) {
        if (size != SliderSize.Xsmall) put("slider.${size.name.lowercase()}", Material3SliderSizeSpec.of(size).metrics())
    }
}

/**
 * Material 3 slider with rounded active/inactive tracks, discrete stop dots and vertical pill
 * handles. Sizes, a centered active track and a two-handle range follow the Expressive slider.
 */
class Material3SliderView(context: Context) : View(context) {
    private var props: SliderProps = SliderCodec.initial
    private var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Material3Light }
    private var hostDensity: Float = 1f
    private var draggingValue: Double? = null
    private var draggingStart: Double? = null

    /** 0 while idle, 1 when dragging the start handle of a range, 2 for the value handle. */
    private var dragHandle: Int = 0
    private var onChangeCallback: ((Double) -> Unit)? = null
    private var onCommitCallback: ((Double) -> Unit)? = null
    private var onRangeCallback: ((Double, Double) -> Unit)? = null
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val rectF = RectF()

    init {
        isFocusable = true
    }

    fun bindMaterial3Slider(node: ViewNodeScope<SliderProps>) {
        props = node.props
        themeScope = node.theme
        hostDensity = node.density
        onChangeCallback = { v -> node.emit(SliderCodec.onChange(v)) }
        onCommitCallback = { v -> node.emit(SliderCodec.onCommit(v)) }
        onRangeCallback = { start, value -> node.emit(SliderCodec.onRangeChange(start, value)) }
        isEnabled = !props.disabled
        applyViewAccessibility(
            this,
            resolveAccessibilityMetadata(
                shared = node.shared,
                defaultRoleClassName = "android.widget.SeekBar",
                interactive = true,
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

    private val isRange: Boolean get() = props.start?.isFinite() == true

    private fun valueForX(x: Float): Double {
        val pad = 2f * hostDensity // half the 4dp handle, matching the drawn track
        val usable = (width - pad * 2f).coerceAtLeast(1f)
        val fraction = ((x - pad) / usable).coerceIn(0f, 1f).toDouble()
        val (lo, hi) = viewSliderRange(props.min, props.max)
        val intervals = viewSliderIntervals(props.min, props.max, props.step)
        val snapped = (fraction * intervals).roundToInt().coerceIn(0, intervals)
        return lo + (snapped.toDouble() / intervals.toDouble()) * (hi - lo)
    }

    private fun xForValue(value: Double): Float {
        val (lo, hi) = viewSliderRange(props.min, props.max)
        val fraction = ((value.coerceIn(lo, hi) - lo) / (hi - lo)).toFloat().coerceIn(0f, 1f)
        val pad = 2f * hostDensity
        return pad + fraction * (width - pad * 2f).coerceAtLeast(0f)
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (props.disabled) return false
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN, MotionEvent.ACTION_MOVE -> {
                val next = valueForX(event.x)
                if (isRange) {
                    val start = draggingStart ?: props.start ?: props.min
                    val end = draggingValue ?: props.value
                    if (event.actionMasked == MotionEvent.ACTION_DOWN) {
                        // Take the nearer handle; on a tie, the side the touch is on.
                        val toStart = abs(event.x - xForValue(start))
                        val toEnd = abs(event.x - xForValue(end))
                        dragHandle = when {
                            toStart < toEnd -> 1
                            toEnd < toStart -> 2
                            event.x < xForValue(end) -> 1
                            else -> 2
                        }
                    }
                    if (dragHandle == 1) {
                        draggingStart = next.coerceAtMost(end)
                        draggingValue = end
                    } else {
                        draggingValue = next.coerceAtLeast(start)
                        draggingStart = start
                    }
                    onRangeCallback?.invoke(draggingStart ?: start, draggingValue ?: end)
                } else {
                    dragHandle = 2
                    draggingValue = next
                    onChangeCallback?.invoke(next)
                }
                invalidate()
                return true
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                val committed = if (dragHandle == 1) {
                    draggingStart ?: props.start ?: props.min
                } else {
                    draggingValue ?: valueForX(event.x)
                }
                draggingValue = null
                draggingStart = null
                dragHandle = 0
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

        val fade = if (props.disabled) 0.38f else 1f
        val (lo, hi) = viewSliderRange(props.min, props.max)
        fun fractionOf(value: Double): Float = ((value.coerceIn(lo, hi) - lo) / (hi - lo)).toFloat().coerceIn(0f, 1f)
        val endFraction = fractionOf(draggingValue ?: props.value)
        val startFraction = when {
            isRange -> fractionOf(draggingStart ?: props.start ?: lo).coerceAtMost(endFraction)
            props.centered -> 0.5f
            else -> 0f
        }

        // `SliderTokens`: 4dp handle (2dp while dragged), 6dp handle gap, 2dp inside corners next
        // to a handle and a 4dp stop indicator; the size sets the track, handle and outer corner.
        val spec = Material3SliderSizeSpec.of(props.size)
        val handleWRest = 4f * hostDensity
        val trackStart = handleWRest / 2f
        val trackEnd = (w - handleWRest / 2f).coerceAtLeast(trackStart)
        val trackCenterY = h / 2f
        val trackH = (spec.trackDp * hostDensity).coerceAtMost(h)
        val half = trackH / 2f
        val outerR = (spec.cornerDp * hostDensity).coerceAtMost(half)
        val insideR = 2f * hostDensity
        val handleH = (spec.handleDp * hostDensity).coerceAtMost(h)
        val gap = 6f * hostDensity
        fun xOf(fraction: Float): Float = trackStart + fraction * (trackEnd - trackStart)
        fun handleW(handle: Int): Float = if (dragHandle == handle) 2f * hostDensity else handleWRest

        val tokens = Material3ColorTokens.resolve(themeScope)
        val accent = tokens.primary
        val tonal = tokens.secondaryContainer
        val tickR = 2f * hostDensity

        // Handles: the value handle always, and the start handle of a range. A centered slider
        // has one handle, with the active track between it and the middle.
        val endX = xOf(endFraction)
        val startX = if (isRange) xOf(startFraction) else Float.NaN
        val activeFrom = if (isRange) startX else xOf(startFraction)
        val activeLo = min(activeFrom, endX)
        val activeHi = maxOf(activeFrom, endX)
        val endGap = handleW(2) / 2f + gap
        val startGap = handleW(1) / 2f + gap

        // Segments of the track: inactive before, active between and inactive after.
        data class Segment(val left: Float, val right: Float, val active: Boolean, val startR: Float, val endR: Float)
        val segments = ArrayList<Segment>(3)
        if (isRange) {
            segments += Segment(trackStart, startX - startGap, false, outerR, insideR)
            segments += Segment(startX + startGap, endX - endGap, true, insideR, insideR)
            segments += Segment(endX + endGap, trackEnd, false, insideR, outerR)
        } else if (props.centered) {
            val mid = xOf(0.5f)
            if (endX >= mid) {
                segments += Segment(trackStart, mid, false, outerR, 0f)
                segments += Segment(mid, endX - endGap, true, 0f, insideR)
                segments += Segment(endX + endGap, trackEnd, false, insideR, outerR)
            } else {
                segments += Segment(trackStart, endX - endGap, false, outerR, insideR)
                segments += Segment(endX + endGap, mid, true, insideR, 0f)
                segments += Segment(mid, trackEnd, false, 0f, outerR)
            }
        } else {
            segments += Segment(trackStart, endX - endGap, true, outerR, insideR)
            segments += Segment(endX + endGap, trackEnd, false, insideR, outerR)
        }
        for (segment in segments) {
            if (segment.right - segment.left <= 0.5f) continue
            paint.color = argbWithAlpha(if (segment.active) accent else tonal, fade)
            drawTrackSegment(canvas, segment.left, segment.right, trackCenterY, half, segment.startR, segment.endR)
        }

        // Ticks: `secondaryContainer` on the active track and `primary` on the inactive one,
        // hidden next to a handle.
        fun nearHandle(x: Float): Boolean =
            abs(x - endX) < endGap + tickR || (isRange && abs(x - startX) < startGap + tickR)
        val step = props.step
        if (step != null && step.isFinite() && step > 0.0) {
            val intervals = viewSliderIntervals(props.min, props.max, step).coerceAtMost(24)
            val inset = half
            for (i in 0..intervals) {
                val x = trackStart + inset + (i.toFloat() / intervals.toFloat()) * (trackEnd - trackStart - inset * 2f)
                if (nearHandle(x)) continue
                val onActive = x in activeLo..activeHi
                paint.color = argbWithAlpha(if (onActive) tonal else accent, fade)
                canvas.drawCircle(x, trackCenterY, tickR, paint)
            }
        } else {
            // Continuous sliders keep a stop indicator at each inactive end of the track.
            val stops = buildList {
                add(trackEnd - half)
                if (isRange || props.centered) add(trackStart + half)
            }
            for (x in stops) {
                if (nearHandle(x) || x in activeLo..activeHi) continue
                paint.color = argbWithAlpha(accent, fade)
                canvas.drawCircle(x, trackCenterY, tickR, paint)
            }
        }

        // Material 3 vertical pill handles.
        paint.color = argbWithAlpha(accent, fade)
        fun drawHandle(cx: Float, handleWidth: Float) {
            rectF.set(cx - handleWidth / 2f, trackCenterY - handleH / 2f, cx + handleWidth / 2f, trackCenterY + handleH / 2f)
            canvas.drawRoundRect(rectF, handleWidth / 2f, handleWidth / 2f, paint)
        }
        if (isRange) drawHandle(startX, handleW(1))
        drawHandle(endX, handleW(2))
    }

    private val trackPath = Path()
    private val trackRadii = FloatArray(8)

    private fun drawTrackSegment(
        canvas: Canvas,
        left: Float,
        right: Float,
        centerY: Float,
        halfHeight: Float,
        startRadius: Float,
        endRadius: Float,
    ) {
        val width = right - left
        val start = startRadius.coerceAtMost(width / 2f)
        val end = endRadius.coerceAtMost(width / 2f)
        trackRadii[0] = start; trackRadii[1] = start
        trackRadii[2] = end; trackRadii[3] = end
        trackRadii[4] = end; trackRadii[5] = end
        trackRadii[6] = start; trackRadii[7] = start
        trackPath.reset()
        rectF.set(left, centerY - halfHeight, right, centerY + halfHeight)
        trackPath.addRoundRect(rectF, trackRadii, Path.Direction.CW)
        canvas.drawPath(trackPath, paint)
    }
}

internal object Material3SliderBinding : ViewComponentBinding<SliderProps> {
    override val codec = SliderCodec
    override val id = Material3ViewPlugin.SLIDER
    override val design = Material3ViewPlugin.DESIGN
    override val behaviors = listOf("accessible_name", "adjustable", "disabled", "focus", "keyboard")
    override val metrics = M3_SLIDER_METRICS

    override fun createView(context: Context): View = Material3SliderView(context)

    override fun updateView(view: View, node: ViewNodeScope<SliderProps>) {
        (view as Material3SliderView).bindMaterial3Slider(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<SliderProps>) {
        (view as Material3SliderView).refreshPalette(node.theme)
    }
}
