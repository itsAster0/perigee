package dev.perigee.view

import android.animation.ValueAnimator
import android.content.Context
import android.content.res.ColorStateList
import android.graphics.Canvas
import android.graphics.DashPathEffect
import android.graphics.Outline
import android.graphics.Paint
import android.graphics.Path
import android.graphics.Rect
import android.graphics.RectF
import android.graphics.RenderEffect
import android.graphics.Shader
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.RippleDrawable
import android.os.Build
import android.view.View
import android.view.ViewGroup
import android.view.MotionEvent
import android.view.ViewOutlineProvider
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityNodeInfo
import android.view.accessibility.AccessibilityNodeProvider
import dev.perigee.api.BorderStyle
import dev.perigee.api.Checked
import dev.perigee.api.ColorPart
import dev.perigee.api.ColorRole
import dev.perigee.api.ColorValue
import dev.perigee.api.Live
import dev.perigee.api.PxRect
import dev.perigee.api.RoleOverride
import dev.perigee.api.ShapeKind
import dev.perigee.api.SharedProps
import kotlin.math.ceil
import kotlin.math.min
import kotlin.math.roundToInt

/** Concrete physical-pixel bounds passed directly to `View.layout(left, top, right, bottom)`. */
data class PixelBounds(
    val left: Int,
    val top: Int,
    val right: Int,
    val bottom: Int,
) {
    val width: Int get() = (right - left).coerceAtLeast(0)
    val height: Int get() = (bottom - top).coerceAtLeast(0)
}

/**
 * Converts a start-relative Taffy [PxRect] into physical Android `View.layout` bounds.
 * Right-to-left mirroring happens exactly once here.
 */
fun resolveChildBounds(rect: PxRect, parentWidth: Int, rtl: Boolean): PixelBounds {
    val w = rect.width.coerceAtLeast(0)
    val h = rect.height.coerceAtLeast(0)
    val left = if (rtl) parentWidth - rect.x - w else rect.x
    return PixelBounds(left = left, top = rect.y, right = left + w, bottom = rect.y + h)
}

/** Inset stroke geometry so borders stay inside the laid-out box without clipping half their width. */
data class ViewBorderGeometry(
    val left: Float,
    val top: Float,
    val right: Float,
    val bottom: Float,
    val cornerRadius: Float,
    val strokeWidth: Float,
)

fun computeBorderGeometry(
    width: Float,
    height: Float,
    borderPx: Float,
    radiusPx: Float,
): ViewBorderGeometry? {
    if (borderPx <= 0f || width <= 0f || height <= 0f) return null
    val minDim = min(width, height)
    val inset = borderPx / 2f
    val clampedRadius = radiusPx.coerceAtMost(minDim / 2f).coerceAtLeast(0f)
    val left = inset.coerceAtMost(width / 2f)
    val top = inset.coerceAtMost(height / 2f)
    val right = (width - inset).coerceAtLeast(left)
    val bottom = (height - inset).coerceAtLeast(top)
    return ViewBorderGeometry(
        left = left,
        top = top,
        right = right,
        bottom = bottom,
        cornerRadius = (clampedRadius - inset).coerceAtLeast(0f),
        strokeWidth = borderPx.coerceAtMost(minDim),
    )
}

internal const val MIN_TOUCH_TARGET_DP: Float = 48f

fun minTouchTargetPx(density: Float): Int = ceil(MIN_TOUCH_TARGET_DP * density.coerceAtLeast(0.5f)).toInt()

internal const val LIVE_REGION_NONE: Int = 0
internal const val LIVE_REGION_POLITE: Int = 1
internal const val LIVE_REGION_ASSERTIVE: Int = 2

/** Pure TalkBack accessibility metadata derived from [SharedProps] and control semantics. */
data class ViewAccessibilityMetadata(
    val contentDescription: String? = null,
    val stateDescription: String? = null,
    val className: String? = null,
    val isHeading: Boolean = false,
    val isSelected: Boolean = false,
    val isCheckable: Boolean = false,
    val isChecked: Boolean = false,
    val isEnabled: Boolean = true,
    val isClickable: Boolean = false,
    val isFocusable: Boolean = false,
    val isHidden: Boolean = false,
    val isGroup: Boolean = false,
    val liveRegion: Int = LIVE_REGION_NONE,
    val minTouchTargetPx: Int = 0,
)

/** Resolves TalkBack metadata cleanly without touching Android SDK classes so JVM tests can assert it. */
fun resolveAccessibilityMetadata(
    shared: SharedProps,
    defaultLabel: String? = null,
    defaultRoleClassName: String? = null,
    interactive: Boolean = false,
    enabled: Boolean = true,
    checkedOverride: Boolean? = null,
    checkable: Boolean = false,
    density: Float = 1f,
): ViewAccessibilityMetadata {
    if (shared.hidden) {
        return ViewAccessibilityMetadata(isHidden = true, isEnabled = enabled)
    }
    val className = when (shared.role) {
        RoleOverride.Button, RoleOverride.Link -> "android.widget.Button"
        RoleOverride.Image -> "android.widget.ImageView"
        RoleOverride.Tab -> "android.app.ActionBar\$Tab"
        RoleOverride.Tablist -> "android.widget.TabWidget"
        RoleOverride.Radio -> "android.widget.RadioButton"
        RoleOverride.Heading -> defaultRoleClassName
        RoleOverride.None -> null
        RoleOverride.Auto -> defaultRoleClassName
    }
    val resolvedCheckable = checkable || shared.checked != Checked.None
    val resolvedChecked = when (shared.checked) {
        Checked.On -> true
        Checked.Off -> false
        Checked.Mixed -> false
        Checked.None -> checkedOverride ?: false
    }
    val resolvedState = shared.value ?: when (shared.checked) {
        Checked.Mixed -> "Partially checked"
        else -> null
    }
    val live = when (shared.live) {
        Live.Off -> LIVE_REGION_NONE
        Live.Polite -> LIVE_REGION_POLITE
        Live.Assertive -> LIVE_REGION_ASSERTIVE
    }
    return ViewAccessibilityMetadata(
        contentDescription = shared.label ?: defaultLabel,
        stateDescription = resolvedState,
        className = className,
        isHeading = shared.role == RoleOverride.Heading,
        isSelected = shared.selected,
        isCheckable = resolvedCheckable,
        isChecked = resolvedChecked,
        isEnabled = enabled,
        isClickable = interactive && enabled,
        isFocusable = interactive || shared.group || shared.label != null || shared.role == RoleOverride.Heading || shared.role == RoleOverride.Tab || shared.role == RoleOverride.Radio,
        isHidden = false,
        isGroup = shared.group,
        liveRegion = live,
        minTouchTargetPx = if (interactive) minTouchTargetPx(density) else 0,
    )
}

/** TalkBack [View.AccessibilityDelegate] applying [ViewAccessibilityMetadata] onto [AccessibilityNodeInfo]. */
class PerigeeAccessibilityDelegate(
    var metadata: ViewAccessibilityMetadata,
) : View.AccessibilityDelegate() {
    override fun onInitializeAccessibilityNodeInfo(host: View, info: AccessibilityNodeInfo) {
        super.onInitializeAccessibilityNodeInfo(host, info)
        applyAccessibilityMetadata(info, metadata)
    }
}

/** Writes [m] onto [info]; shared by real Views and the virtual nodes of inline children. */
internal fun applyAccessibilityMetadata(info: AccessibilityNodeInfo, m: ViewAccessibilityMetadata) {
    if (m.isHidden) {
        info.isVisibleToUser = false
        return
    }
    m.className?.let { info.className = it }
    m.contentDescription?.let { info.contentDescription = it }
    if (Build.VERSION.SDK_INT >= 30 && m.stateDescription != null) {
        info.stateDescription = m.stateDescription
    }
    info.isHeading = m.isHeading
    info.isSelected = m.isSelected
    if (m.isCheckable) {
        info.isCheckable = true
        @Suppress("DEPRECATION")
        info.isChecked = m.isChecked
    }
    info.isEnabled = m.isEnabled
    info.isClickable = m.isClickable
}

private const val TAG_ACCESSIBILITY_DELEGATE = 0x50455201

/** Applies [ViewAccessibilityMetadata] to an Android [View] without triggering unnecessary relayouts. */
internal fun applyViewAccessibility(view: View, metadata: ViewAccessibilityMetadata) {
    val existing = view.getTag(TAG_ACCESSIBILITY_DELEGATE) as? PerigeeAccessibilityDelegate
    if (existing != null) {
        existing.metadata = metadata
    } else {
        val delegate = PerigeeAccessibilityDelegate(metadata)
        view.setTag(TAG_ACCESSIBILITY_DELEGATE, delegate)
        view.accessibilityDelegate = delegate
    }
    val importance = when {
        metadata.isHidden -> View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
        metadata.isGroup || metadata.isHeading || metadata.contentDescription != null || metadata.isClickable ->
            View.IMPORTANT_FOR_ACCESSIBILITY_YES
        else -> View.IMPORTANT_FOR_ACCESSIBILITY_AUTO
    }
    if (view.importantForAccessibility != importance) {
        view.importantForAccessibility = importance
    }
    val region = when (metadata.liveRegion) {
        LIVE_REGION_POLITE -> View.ACCESSIBILITY_LIVE_REGION_POLITE
        LIVE_REGION_ASSERTIVE -> View.ACCESSIBILITY_LIVE_REGION_ASSERTIVE
        else -> View.ACCESSIBILITY_LIVE_REGION_NONE
    }
    if (view.accessibilityLiveRegion != region) {
        view.accessibilityLiveRegion = region
    }
    if (view.contentDescription != metadata.contentDescription) {
        view.contentDescription = metadata.contentDescription
    }
    if (view.isFocusable != metadata.isFocusable) {
        view.isFocusable = metadata.isFocusable
    }
    if (view.isSelected != metadata.isSelected) {
        view.isSelected = metadata.isSelected
    }
    if (view.isEnabled != metadata.isEnabled) {
        view.isEnabled = metadata.isEnabled
    }
}

internal fun hasPerCornerRadius(shared: SharedProps): Boolean =
    shared.radiusTopStart != null ||
        shared.radiusTopEnd != null ||
        shared.radiusBottomStart != null ||
        shared.radiusBottomEnd != null

internal fun resolveCornerRadiiPx(
    width: Float,
    height: Float,
    shared: SharedProps,
    density: Float,
    rtl: Boolean = false,
): FloatArray {
    val half = (min(width, height) / 2f).coerceAtLeast(0f)
    if (shared.shape == ShapeKind.Pill) {
        return FloatArray(8) { half }
    }
    fun corner(specific: Double?): Float =
        ((specific ?: shared.radius).toFloat() * density).coerceIn(0f, half)
    val ts = corner(shared.radiusTopStart)
    val te = corner(shared.radiusTopEnd)
    val bs = corner(shared.radiusBottomStart)
    val be = corner(shared.radiusBottomEnd)
    val tl = if (rtl) te else ts
    val tr = if (rtl) ts else te
    val br = if (rtl) bs else be
    val bl = if (rtl) be else bs
    return floatArrayOf(tl, tl, tr, tr, br, br, bl, bl)
}

/** Shared box decoration helper drawn onto Canvas in [PerigeeCanvasGroup] / leaf views. */
internal class BoxDecorationPainter {
    private val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE }
    private val rectF = RectF()
    private val clipPath = Path()
    private var cachedDashKey: Long = 0L

    companion object {
        /** Reused across all UI-thread views so 600+ nodes don't allocate 2,400 Skia Paint/Path objects. */
        val shared: BoxDecorationPainter by lazy(LazyThreadSafetyMode.NONE) { BoxDecorationPainter() }
    }

    internal fun resolvedRadiusPx(
        width: Float,
        height: Float,
        shared: SharedProps,
        density: Float,
        radiusOverridePx: Float? = null,
    ): Float {
        val half = min(width, height) / 2f
        if (radiusOverridePx != null) return radiusOverridePx.coerceIn(0f, half)
        if (shared.shape == ShapeKind.Pill) return half
        return (shared.radius.toFloat() * density).coerceAtMost(half).coerceAtLeast(0f)
    }

    private fun syncStrokeEffect(shared: SharedProps, density: Float) {
        if (shared.borderStyle == BorderStyle.Dashed) {
            val dashPx = (shared.borderDash.toFloat() * density).coerceAtLeast(1f)
            val gapPx = (shared.borderGap.toFloat() * density).coerceAtLeast(1f)
            val key = (dashPx.toBits().toLong() shl 32) or (gapPx.toBits().toLong() and 0xFFFFFFFFL)
            if (cachedDashKey != key || strokePaint.pathEffect == null) {
                cachedDashKey = key
                strokePaint.pathEffect = DashPathEffect(floatArrayOf(dashPx, gapPx), 0f)
            }
        } else if (strokePaint.pathEffect != null) {
            cachedDashKey = 0L
            strokePaint.pathEffect = null
        }
    }

    fun drawBackground(
        canvas: Canvas,
        width: Float,
        height: Float,
        shared: SharedProps,
        theme: ViewTheme,
        density: Float,
        rtl: Boolean = false,
        radiusOverridePx: Float? = null,
        shapeMorphFrom: ShapeKind? = null,
        shapeMorphProgress: Float = 1f,
    ) {
        val bg = shared.background ?: return
        if (width <= 0f || height <= 0f) return
        fillPaint.color = theme.resolve(bg)
        if (shapeMorphFrom != null &&
            Material3ExpressiveShapes.buildMorphBetween(
                shapeMorphFrom,
                shared.shape,
                shapeMorphProgress,
                0f,
                0f,
                width,
                height,
                clipPath,
            )
        ) {
            canvas.drawPath(clipPath, fillPaint)
            return
        }
        if (Material3ExpressiveShapes.buildOrganicShapePath(shared.shape, 0f, 0f, width, height, clipPath)) {
            canvas.drawPath(clipPath, fillPaint)
            return
        }
        rectF.set(0f, 0f, width, height)
        if (radiusOverridePx == null && shared.shape == ShapeKind.Rect && hasPerCornerRadius(shared)) {
            val radii = resolveCornerRadiiPx(width, height, shared, density, rtl)
            clipPath.reset()
            clipPath.addRoundRect(rectF, radii, Path.Direction.CW)
            canvas.drawPath(clipPath, fillPaint)
            return
        }
        val radiusPx = resolvedRadiusPx(width, height, shared, density, radiusOverridePx)
        if (radiusPx > 0f) {
            canvas.drawRoundRect(rectF, radiusPx, radiusPx, fillPaint)
        } else {
            canvas.drawRect(rectF, fillPaint)
        }
    }

    fun drawBorder(
        canvas: Canvas,
        width: Float,
        height: Float,
        shared: SharedProps,
        theme: ViewTheme,
        density: Float,
        rtl: Boolean = false,
        radiusOverridePx: Float? = null,
        shapeMorphFrom: ShapeKind? = null,
        shapeMorphProgress: Float = 1f,
    ) {
        if (shared.borderWidth <= 0.0 || width <= 0f || height <= 0f) return
        val borderPx = (shared.borderWidth.toFloat() * density).roundToInt().toFloat()
        val color = shared.borderColor ?: ColorValue.Role(ColorRole.Surface, ColorPart.Ink)
        strokePaint.color = theme.resolve(color)
        syncStrokeEffect(shared, density)
        val inset = borderPx * 0.5f
        if (shapeMorphFrom != null &&
            Material3ExpressiveShapes.buildMorphBetween(
                shapeMorphFrom,
                shared.shape,
                shapeMorphProgress,
                inset,
                inset,
                (width - borderPx).coerceAtLeast(1f),
                (height - borderPx).coerceAtLeast(1f),
                clipPath,
            )
        ) {
            strokePaint.strokeWidth = borderPx.coerceAtMost(min(width, height))
            canvas.drawPath(clipPath, strokePaint)
            return
        }
        if (Material3ExpressiveShapes.buildOrganicShapePath(
                shared.shape,
                inset,
                inset,
                (width - borderPx).coerceAtLeast(1f),
                (height - borderPx).coerceAtLeast(1f),
                clipPath,
            )
        ) {
            strokePaint.strokeWidth = borderPx.coerceAtMost(min(width, height))
            canvas.drawPath(clipPath, strokePaint)
            return
        }
        if (radiusOverridePx == null && shared.shape == ShapeKind.Rect && hasPerCornerRadius(shared)) {
            val geometry = computeBorderGeometry(width, height, borderPx, 0f) ?: return
            strokePaint.strokeWidth = geometry.strokeWidth
            rectF.set(geometry.left, geometry.top, geometry.right, geometry.bottom)
            val radii = resolveCornerRadiiPx(width, height, shared, density, rtl)
            for (i in radii.indices) {
                radii[i] = (radii[i] - inset).coerceAtLeast(0f)
            }
            clipPath.reset()
            clipPath.addRoundRect(rectF, radii, Path.Direction.CW)
            canvas.drawPath(clipPath, strokePaint)
            return
        }
        val radiusPx = resolvedRadiusPx(width, height, shared, density, radiusOverridePx)
        val geometry = computeBorderGeometry(width, height, borderPx, radiusPx) ?: return
        strokePaint.strokeWidth = geometry.strokeWidth
        rectF.set(geometry.left, geometry.top, geometry.right, geometry.bottom)
        if (geometry.cornerRadius > 0f) {
            canvas.drawRoundRect(rectF, geometry.cornerRadius, geometry.cornerRadius, strokePaint)
        } else {
            canvas.drawRect(rectF, strokePaint)
        }
    }

    fun applyClip(
        canvas: Canvas,
        width: Float,
        height: Float,
        shared: SharedProps,
        density: Float,
        rtl: Boolean = false,
        radiusOverridePx: Float? = null,
        shapeMorphFrom: ShapeKind? = null,
        shapeMorphProgress: Float = 1f,
    ): Boolean {
        val needsOrganicClip = shapeMorphFrom != null || (shared.shape != ShapeKind.Rect && shared.shape != ShapeKind.Pill)
        if ((!shared.clip && !needsOrganicClip) || width <= 0f || height <= 0f) return false
        if (shapeMorphFrom != null &&
            Material3ExpressiveShapes.buildMorphBetween(
                shapeMorphFrom,
                shared.shape,
                shapeMorphProgress,
                0f,
                0f,
                width,
                height,
                clipPath,
            )
        ) {
            canvas.clipPath(clipPath)
            return true
        }
        if (Material3ExpressiveShapes.buildOrganicShapePath(shared.shape, 0f, 0f, width, height, clipPath)) {
            canvas.clipPath(clipPath)
            return true
        }
        if (radiusOverridePx == null && shared.shape == ShapeKind.Rect && hasPerCornerRadius(shared)) {
            val radii = resolveCornerRadiiPx(width, height, shared, density, rtl)
            clipPath.reset()
            rectF.set(0f, 0f, width, height)
            clipPath.addRoundRect(rectF, radii, Path.Direction.CW)
            canvas.clipPath(clipPath)
            return true
        }
        val radiusPx = resolvedRadiusPx(width, height, shared, density, radiusOverridePx)
        if (radiusPx <= 0f) {
            canvas.clipRect(0f, 0f, width, height)
        } else {
            clipPath.reset()
            rectF.set(0f, 0f, width, height)
            clipPath.addRoundRect(rectF, radiusPx, radiusPx, Path.Direction.CW)
            canvas.clipPath(clipPath)
        }
        return true
    }
}

internal fun canUseHardwareOutlineClip(shared: SharedProps): Boolean =
    shared.clip && ((shared.shape == ShapeKind.Rect && !hasPerCornerRadius(shared)) || shared.shape == ShapeKind.Pill)

internal fun computeWillNotDraw(
    alwaysDrawsSelf: Boolean,
    shared: SharedProps,
    hasInlineChildren: Boolean,
): Boolean = !(alwaysDrawsSelf || shared.background != null || hasInlineChildren)

internal fun shouldMeasureChild(
    needsNativeMeasure: Boolean,
    layoutRequested: Boolean,
    measuredWidth: Int,
    measuredHeight: Int,
    targetWidth: Int,
    targetHeight: Int,
): Boolean = needsNativeMeasure || layoutRequested || measuredWidth != targetWidth || measuredHeight != targetHeight

/**
 * Resets cached [PerigeeCanvasGroup.LayoutParams] in place for a recycled view without ever
 * calling `View.setLayoutParams(null)` (which throws `NullPointerException` on real Android).
 */
internal fun resetRecycledLayoutParams(params: ViewGroup.LayoutParams?) {
    if (params is PerigeeCanvasGroup.LayoutParams) {
        params.rect = PxRect.Zero
        params.width = 0
        params.height = 0
        params.placed = false
    }
}

/**
 * High-performance retained [ViewGroup] that places every child directly at its Taffy-resolved
 * pixel [PxRect] (`child.layout(left, top, right, bottom)`), skipping measure passes whenever
 * exact dimensions already match.
 */
open class PerigeeCanvasGroup(context: Context) : ViewGroup(context) {
    class LayoutParams(
        var rect: PxRect = PxRect.Zero,
        var needsNativeMeasure: Boolean = false,
        /** Whether layout has put the child somewhere it can move from. */
        internal var placed: Boolean = false,
    ) : ViewGroup.LayoutParams(rect.width.coerceAtLeast(0), rect.height.coerceAtLeast(0))

    var rtlMirror: Boolean = false
        internal set

    var layoutRevision: Long = 0L
        internal set

    /** Diagnostic counter incremented on every `requestLayout()`. */
    var relayoutCount: Long = 0L
        private set

    /** Diagnostic counter incremented on every `invalidate()`. */
    var invalidateCount: Long = 0L
        private set

    internal var sharedProps: SharedProps = SharedProps()
    internal var themeScope: ViewTheme? = null
    internal var hostDensity: Float = 1f
    internal var pressedRadiusOverridePx: Float? = null
    internal var pressedScaleMultiplier: Float = 1f
    internal var pressedOpacityMultiplier: Float = 1f
    private var visualExtraWidth: Float = 0f
    private var visualExtraHeight: Float = 0f
    private var glideSpec: Material3SpringSpec? = null
    private var shapeMorphFrom: ShapeKind? = null
    private var shapeMorphProgress: Float = 1f
    private var shapeMorphAnimator: ValueAnimator? = null
    private var activeRippleDrawable: RippleDrawable? = null
    private var activeRippleKey: Long = 0L
    private var outlineClipActive: Boolean = false
    private var childrenLayoutDirty: Boolean = true
    private var lastLayoutWidth: Int = -1
    internal var needsDeferredInvalidate: Boolean = false

    /**
     * Whether this container may draw leaf children itself through [ViewInlineDrawing]. Only
     * containers that place children at their engine rects without their own layout logic opt in.
     */
    open val acceptsInlineChildren: Boolean get() = false

    /**
     * Subclasses that paint their own chrome in [onDraw] regardless of `sharedProps.background`
     * (sheets, dialogs, overlays, cards, floating toolbars, drawers) return `true` so
     * [applySharedStyle] and [clearInlineChildren] never re-enable `WILL_NOT_DRAW`.
     */
    protected open val alwaysDrawsSelf: Boolean get() = false

    /** Children drawn on this canvas instead of as Views, in paint order; null when there are none. */
    internal var inlineChildren: List<ViewNode>? = null
        private set
    private var inlineAccessibility: InlineAccessibilityProvider? = null

    internal val hasInlineChildren: Boolean get() = inlineChildren != null

    internal fun setInlineChildren(nodes: List<ViewNode>, rtl: Boolean, revision: Long) {
        if (childCount > 0) {
            removeAllViews()
        }
        rtlMirror = rtl
        layoutRevision = revision
        inlineChildren = nodes
        if (willNotDraw()) {
            setWillNotDraw(false)
        }
        inlineAccessibility?.childrenChanged()
        notifyInlineAccessibilityChanged()
        invalidateInlineOrDefer()
    }

    internal fun clearInlineChildren() {
        if (inlineChildren == null) return
        inlineChildren = null
        inlineAccessibility?.childrenChanged()
        val nextWillNotDraw = computeWillNotDraw(alwaysDrawsSelf, sharedProps, hasInlineChildren = false)
        if (willNotDraw() != nextWillNotDraw) {
            setWillNotDraw(nextWillNotDraw)
        }
        notifyInlineAccessibilityChanged()
        invalidate()
    }

    /** An inline child changed: redraw now, or later if it is far outside the scroll viewport. */
    internal fun invalidateInlineOrDefer() {
        notifyInlineAccessibilityChanged()
        val sv = enclosingScrollView()
        if (sv != null && isAttachedToWindow && !isNearViewport(sv)) {
            needsDeferredInvalidate = true
            invalidateCount += 1L
            sv.noteDeferredTextView()
            return
        }
        invalidate()
    }

    private fun enclosingScrollView(): PerigeeScrollView? {
        var cur = parent
        while (cur is View) {
            if (cur is PerigeeScrollView) return cur
            cur = cur.parent
        }
        return null
    }

    private fun isNearViewport(sv: PerigeeScrollView): Boolean {
        val vw = sv.width
        val vh = sv.height
        if (vw <= 0 || vh <= 0) return true
        var x = left
        var y = top
        var p = parent
        while (p is View && p !== sv) {
            x += p.left - p.scrollX
            y += p.top - p.scrollY
            p = p.parent
        }
        val minX = sv.scrollX - vw / 2
        val maxX = sv.scrollX + vw + vw / 2
        val minY = sv.scrollY - (vh * 3) / 4
        val maxY = sv.scrollY + vh + (vh * 3) / 4
        return (x + width) > minX && x < maxX && (y + height) > minY && y < maxY
    }

    internal fun flushDeferredInvalidateIfNeeded() {
        if (!needsDeferredInvalidate) return
        needsDeferredInvalidate = false
        super.invalidate()
    }

    /** Where [node] sits in this container, mirrored for RTL like real child Views. */
    internal fun inlineBounds(node: ViewNode, out: Rect) {
        val r = node.place.rect
        val left = if (rtlMirror) width - r.x - r.width else r.x
        out.set(left, r.y, left + r.width, r.y + r.height)
    }

    /** Draws inline children; containers call it after their own background. */
    protected fun drawInlineChildren(canvas: Canvas) {
        val list = inlineChildren ?: return
        val w = width
        for (i in list.indices) {
            val child = list[i]
            val drawing = child.inline ?: continue
            val r = child.place.rect
            if (r.width <= 0 || r.height <= 0) continue
            val left = (if (rtlMirror) w - r.x - r.width else r.x).toFloat()
            val top = r.y.toFloat()
            canvas.translate(left, top)
            drawing.draw(canvas, r.width, r.height)
            canvas.translate(-left, -top)
        }
    }

    // Inline children have no Views, so accessibility services reach them through virtual nodes,
    // with the same text and bounds their own Views would report.
    override fun getAccessibilityNodeProvider(): AccessibilityNodeProvider? {
        if (inlineChildren == null) return super.getAccessibilityNodeProvider()
        return inlineAccessibility ?: InlineAccessibilityProvider(this).also { inlineAccessibility = it }
    }

    override fun dispatchHoverEvent(event: MotionEvent): Boolean {
        val provider = inlineAccessibility
        if (inlineChildren != null && provider != null && provider.onHover(event)) return true
        return super.dispatchHoverEvent(event)
    }

    private fun notifyInlineAccessibilityChanged() {
        if (inlineAccessibility == null) return
        val group = parent as? ViewGroup ?: return
        group.notifySubtreeAccessibilityStateChanged(
            this,
            this,
            AccessibilityEvent.CONTENT_CHANGE_TYPE_SUBTREE,
        )
    }

    internal open fun resetForRecycle() {
        glideSpec = null
        if (childCount > 0) removeAllViews()
        inlineChildren = null
        inlineAccessibility = null
        needsDeferredInvalidate = false
        sharedProps = SharedProps()
        themeScope = null
        hostDensity = 1f
        pressedRadiusOverridePx = null
        pressedScaleMultiplier = 1f
        pressedOpacityMultiplier = 1f
        if (activeRippleDrawable != null) {
            activeRippleDrawable = null
            activeRippleKey = 0L
            if (Build.VERSION.SDK_INT >= 23) {
                foreground = null
            }
        }
        if (Build.VERSION.SDK_INT >= 31) {
            setRenderEffect(null)
        }
        rtlMirror = false
        layoutRevision = 0L
        childrenLayoutDirty = true
        lastLayoutWidth = -1
        if (outlineClipActive) {
            outlineClipActive = false
            clipToOutline = false
            outlineProvider = ViewOutlineProvider.BACKGROUND
        }
        if (alpha != 1f) alpha = 1f
        if (elevation != 0f) elevation = 0f
        if (translationX != 0f) translationX = 0f
        if (translationY != 0f) translationY = 0f
        if (scaleX != 1f) scaleX = 1f
        if (scaleY != 1f) scaleY = 1f
        if (rotation != 0f) rotation = 0f
        if (!willNotDraw()) setWillNotDraw(true)
        resetRecycledLayoutParams(layoutParams)
    }

    companion object {
        private val sharedDrawClipRect = Rect()
        private val sharedRoundedOutlineProvider = object : ViewOutlineProvider() {
            override fun getOutline(view: View, outline: Outline) {
                val group = view as PerigeeCanvasGroup
                val w = group.visualWidth
                val h = group.visualHeight
                if (w <= 0 || h <= 0) {
                    outline.setEmpty()
                    return
                }
                val r = BoxDecorationPainter.shared.resolvedRadiusPx(
                    w.toFloat(),
                    h.toFloat(),
                    group.sharedProps,
                    group.hostDensity,
                    group.pressedRadiusOverridePx,
                )
                outline.setRoundRect(0, 0, w, h, r)
            }
        }
    }

    init {
        setWillNotDraw(true)
        clipChildren = false
        clipToPadding = false
    }

    override fun requestLayout() {
        relayoutCount += 1L
        childrenLayoutDirty = true
        super.requestLayout()
    }

    override fun invalidate() {
        needsDeferredInvalidate = false
        invalidateCount += 1L
        super.invalidate()
    }

    override fun generateDefaultLayoutParams(): ViewGroup.LayoutParams = LayoutParams()

    override fun checkLayoutParams(p: ViewGroup.LayoutParams?): Boolean = p is LayoutParams

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val w = MeasureSpec.getSize(widthMeasureSpec)
        val h = MeasureSpec.getSize(heightMeasureSpec)
        setMeasuredDimension(w, h)
        for (i in 0 until childCount) {
            val child = getChildAt(i)
            val lp = child.layoutParams as? LayoutParams ?: continue
            val cw = lp.rect.width.coerceAtLeast(0)
            val ch = lp.rect.height.coerceAtLeast(0)
            // Skip redundant child.measure() only when exact Taffy dimensions match and the child
            // has not requested layout (otherwise PFLAG_LAYOUT_REQUIRED stays unset and
            // child.layout() short-circuits, leaving newly inserted descendants at 0,0-0,0).
            if (shouldMeasureChild(
                    needsNativeMeasure = lp.needsNativeMeasure,
                    layoutRequested = child.isLayoutRequested,
                    measuredWidth = child.measuredWidth,
                    measuredHeight = child.measuredHeight,
                    targetWidth = cw,
                    targetHeight = ch,
                )
            ) {
                child.measure(
                    MeasureSpec.makeMeasureSpec(cw, MeasureSpec.EXACTLY),
                    MeasureSpec.makeMeasureSpec(ch, MeasureSpec.EXACTLY),
                )
            }
        }
    }

    override fun onViewAdded(child: View?) {
        super.onViewAdded(child)
        // It may come from another parent, where its old place meant something else.
        (child?.layoutParams as? LayoutParams)?.placed = false
        childrenLayoutDirty = true
    }

    override fun onViewRemoved(child: View?) {
        super.onViewRemoved(child)
        childrenLayoutDirty = true
    }

    override fun onLayout(changed: Boolean, l: Int, t: Int, r: Int, b: Int) {
        val parentWidth = (r - l).coerceAtLeast(0)
        if (!childrenLayoutDirty && parentWidth == lastLayoutWidth) {
            return
        }
        viewTraceSection({ "perigee.view.layout:$layoutRevision" }) {
            // A new width is a rotation or a resize, which moves everything at once.
            val resized = parentWidth != lastLayoutWidth
            lastLayoutWidth = parentWidth
            childrenLayoutDirty = false
            if (resized) glideSpec = null
            animatesPlacement = !resized
            layoutManagedChildren(parentWidth)
            glideSpec = null
        }
    }

    /** Hook allowing subclasses (e.g. virtualized list content) to offset child rects cleanly. */
    protected open fun layoutManagedChildren(parentWidth: Int) {
        for (i in 0 until childCount) {
            val child = getChildAt(i)
            val lp = child.layoutParams as? LayoutParams ?: continue
            val rect = lp.rect
            val cw = rect.width.coerceAtLeast(0)
            val ch = rect.height.coerceAtLeast(0)
            val left = if (rtlMirror) parentWidth - rect.x - cw else rect.x
            val top = rect.y
            placeChild(child, lp, left, top, cw, ch)
        }
    }

    private var animatesPlacement: Boolean = false

    /** Puts [child] at its final place. One that moves with motion is drawn on its way there. */
    protected fun placeChild(child: View, lp: LayoutParams, left: Int, top: Int, width: Int, height: Int) {
        val oldLeft = child.left
        val oldTop = child.top
        val oldWidth = child.width
        val oldHeight = child.height
        val right = left + width
        val bottom = top + height
        if (child.isLayoutRequested || oldWidth != width || oldHeight != height) {
            if (child.isLayoutRequested ||
                oldLeft != left ||
                oldTop != top ||
                child.right != right ||
                child.bottom != bottom
            ) {
                child.layout(left, top, right, bottom)
            }
        } else {
            val dx = left - oldLeft
            val dy = top - oldTop
            if (dx != 0) child.offsetLeftAndRight(dx)
            if (dy != 0) child.offsetTopAndBottom(dy)
        }
        if (lp.placed && animatesPlacement) {
            ViewMotion.layoutChanged(
                view = child,
                dx = left - oldLeft,
                dy = top - oldTop,
                dw = width - oldWidth,
                dh = height - oldHeight,
                glide = glideSpec,
            )
        }
        lp.placed = true
    }

    /** Children that move in the next layout glide there: a sibling expands or collapses. */
    internal fun glideNextLayout(spec: Material3SpringSpec) {
        glideSpec = spec
        childrenLayoutDirty = true
        requestLayout()
    }

    /** The size the box is drawn at, while a layout transition changes it. */
    internal val visualWidth: Int get() = (width + visualExtraWidth).roundToInt().coerceAtLeast(0)
    internal val visualHeight: Int get() = (height + visualExtraHeight).roundToInt().coerceAtLeast(0)

    internal fun setVisualExtra(width: Float, height: Float) {
        if (visualExtraWidth == width && visualExtraHeight == height) return
        visualExtraWidth = width
        visualExtraHeight = height
        if (outlineClipActive) invalidateOutline()
        invalidate()
    }

    /**
     * Translates a contiguous range of unchanged-size children directly via `offsetLeftAndRight` /
     * `offsetTopAndBottom` without triggering `requestLayout()` or `ViewGroup.onLayout()`.
     * Returns `true` when applied in place, or `false` if a full layout sync is needed.
     */
    internal fun shiftChildRangeInPlace(
        start: Int,
        count: Int,
        dx: Int,
        dy: Int,
        rtl: Boolean,
        revision: Long,
    ): Boolean {
        if (rtl || rtlMirror || childrenLayoutDirty || isLayoutRequested) return false
        val end = start + count
        if (start < 0 || count < 0 || end > childCount) return false
        layoutRevision = revision
        for (i in start until end) {
            val child = getChildAt(i)
            val lp = child.layoutParams as? LayoutParams ?: return false
            val r = lp.rect
            lp.rect = PxRect(r.x + dx, r.y + dy, r.width, r.height)
            if (dx != 0) child.offsetLeftAndRight(dx)
            if (dy != 0) child.offsetTopAndBottom(dy)
            if (lp.placed) ViewMotion.layoutChanged(child, dx, dy, 0, 0, glideSpec)
        }
        // Moved children may now be near the viewport with a redraw still deferred.
        enclosingScrollView()?.flushDeferredTextViewsIfNeeded()
        return true
    }

    /** Zero-allocation child sync directly from [ViewNode] children and view map. */
    internal fun syncChildNodes(
        children: List<ViewNode>,
        views: Map<Long, View>,
        rtl: Boolean,
        revision: Long,
        needsMeasurePredicate: (View) -> Boolean = { it !is PerigeeCanvasGroup && it !is PerigeeTextView },
    ) {
        var layoutDirty = rtlMirror != rtl
        rtlMirror = rtl
        layoutRevision = revision
        val desiredCount = children.size

        // Fast path 1: fresh empty container (initial mount of 200+ children) — use `addViewInLayout`
        // to avoid 200 intermediate `requestLayout()` + `invalidate()` storms.
        if (childCount == 0 && desiredCount > 0) {
            for (index in 0 until desiredCount) {
                val node = children[index]
                val view = views[node.id] ?: continue
                val rect = node.place.rect
                val lp = (view.layoutParams as? LayoutParams)?.also {
                    it.rect = rect
                    it.width = rect.width.coerceAtLeast(0)
                    it.height = rect.height.coerceAtLeast(0)
                } ?: LayoutParams(rect, needsMeasurePredicate(view))
                if (view.parent != null) {
                    (view.parent as? ViewGroup)?.removeView(view)
                }
                addViewInLayout(view, index, lp, true)
            }
            onChildrenSynced()
            childrenLayoutDirty = true
            requestLayout()
            return
        }

        // Fast path 2: identical child list in exact order (100% of edit, bulk, font updates) — zero allocs!
        if (childCount == desiredCount) {
            var sameOrder = true
            var allAlreadyAttached = true
            for (i in 0 until desiredCount) {
                val expected = views[children[i].id]
                if (expected == null) {
                    sameOrder = false
                    allAlreadyAttached = false
                    break
                }
                if (getChildAt(i) !== expected) {
                    sameOrder = false
                }
                if (expected.parent !== this) {
                    allAlreadyAttached = false
                }
            }
            if (sameOrder) {
                for (i in 0 until desiredCount) {
                    val child = getChildAt(i)
                    val rect = children[i].place.rect
                    val lp = child.layoutParams as? LayoutParams
                    if (lp == null) {
                        child.layoutParams = LayoutParams(rect, needsMeasurePredicate(child))
                        layoutDirty = true
                    } else if (lp.rect != rect) {
                        lp.rect = rect
                        lp.width = rect.width.coerceAtLeast(0)
                        lp.height = rect.height.coerceAtLeast(0)
                        layoutDirty = true
                    }
                }
                if (layoutDirty) {
                    childrenLayoutDirty = true
                    requestLayout()
                }
                return
            }
            // Fast path 3: pure reorder (same count, every desired view already belongs to this parent).
            // By pigeonhole principle, zero views need removing — skip HashSet allocation completely!
            if (allAlreadyAttached) {
                for (index in 0 until desiredCount) {
                    val node = children[index]
                    val view = views[node.id]!!
                    val rect = node.place.rect
                    val lp = (view.layoutParams as? LayoutParams) ?: LayoutParams(rect, needsMeasurePredicate(view)).also {
                        view.layoutParams = it
                    }
                    if (lp.rect != rect) {
                        lp.rect = rect
                        lp.width = rect.width.coerceAtLeast(0)
                        lp.height = rect.height.coerceAtLeast(0)
                        layoutDirty = true
                    }
                    if (getChildAt(index) !== view) {
                        val oldIdx = indexOfChild(view)
                        if (oldIdx >= 0) {
                            detachViewFromParent(oldIdx)
                            attachViewToParent(view, index, lp)
                            layoutDirty = true
                        }
                    }
                }
                onChildrenSynced()
                if (layoutDirty) {
                    childrenLayoutDirty = true
                    requestLayout()
                }
                return
            }
        }

        // Remove any child no longer in desired set (only when children were actually removed).
        if (childCount > 0) {
            val desiredSet = HashSet<View>(desiredCount * 2 + 1)
            for (i in 0 until desiredCount) {
                views[children[i].id]?.let { desiredSet.add(it) }
            }
            for (i in childCount - 1 downTo 0) {
                val existing = getChildAt(i)
                if (existing !in desiredSet) {
                    removeViewAt(i)
                    layoutDirty = true
                }
            }
        }

        // Insert or reorder views to match engine order in place.
        // Reordering an already-attached child of this group uses `detachViewFromParent` +
        // `attachViewToParent` to avoid tearing down hardware RenderNodes or dispatching attach/detach storms.
        for (index in 0 until desiredCount) {
            val node = children[index]
            val view = views[node.id] ?: continue
            val rect = node.place.rect
            val lp = (view.layoutParams as? LayoutParams) ?: LayoutParams(rect, needsMeasurePredicate(view)).also {
                view.layoutParams = it
            }
            if (lp.rect != rect) {
                lp.rect = rect
                lp.width = rect.width.coerceAtLeast(0)
                lp.height = rect.height.coerceAtLeast(0)
                layoutDirty = true
            }
            val currentAtIndex = if (index < childCount) getChildAt(index) else null
            if (currentAtIndex !== view) {
                if (view.parent === this) {
                    val oldIdx = indexOfChild(view)
                    if (oldIdx >= 0) {
                        detachViewFromParent(oldIdx)
                        attachViewToParent(view, index, lp)
                    } else {
                        addView(view, index, lp)
                    }
                } else {
                    (view.parent as? ViewGroup)?.removeView(view)
                    addView(view, index, lp)
                }
                layoutDirty = true
            }
        }

        onChildrenSynced()
        if (layoutDirty) {
            childrenLayoutDirty = true
            requestLayout()
        }
    }

    /** Hook invoked outside `onLayout` whenever child views are added, removed, or reordered. */
    protected open fun onChildrenSynced() = Unit

    /** Updates child order and direct pixel rects in place, avoiding `requestLayout()` if unchanged. */
    internal fun syncChildren(
        orderedViews: List<View>,
        rects: List<PxRect>,
        rtl: Boolean,
        revision: Long,
        needsMeasurePredicate: (View) -> Boolean = { it !is PerigeeCanvasGroup && it !is PerigeeTextView },
    ) {
        var layoutDirty = rtlMirror != rtl
        rtlMirror = rtl
        layoutRevision = revision

        // Fast path: identical views in exact order — zero HashSet allocations.
        if (childCount == orderedViews.size) {
            var sameOrder = true
            for (i in orderedViews.indices) {
                if (getChildAt(i) !== orderedViews[i]) {
                    sameOrder = false
                    break
                }
            }
            if (sameOrder) {
                for (i in orderedViews.indices) {
                    val view = orderedViews[i]
                    val rect = rects[i]
                    val lp = (view.layoutParams as? LayoutParams) ?: LayoutParams(rect, needsMeasurePredicate(view)).also {
                        view.layoutParams = it
                    }
                    if (lp.rect != rect) {
                        lp.rect = rect
                        lp.width = rect.width.coerceAtLeast(0)
                        lp.height = rect.height.coerceAtLeast(0)
                        layoutDirty = true
                    }
                }
                onChildrenSynced()
                if (layoutDirty) {
                    childrenLayoutDirty = true
                    requestLayout()
                }
                return
            }
        }

        // Remove any child no longer in orderedViews.
        val desiredSet = HashSet<View>(orderedViews.size * 2 + 1).apply { addAll(orderedViews) }
        for (i in childCount - 1 downTo 0) {
            val existing = getChildAt(i)
            if (existing !in desiredSet) {
                removeViewAt(i)
                layoutDirty = true
            }
        }

        // Insert or reorder views to match engine order in place.
        for (index in orderedViews.indices) {
            val view = orderedViews[index]
            val rect = rects[index]
            val lp = (view.layoutParams as? LayoutParams) ?: LayoutParams(rect, needsMeasurePredicate(view)).also {
                view.layoutParams = it
            }
            if (lp.rect != rect) {
                lp.rect = rect
                lp.width = rect.width.coerceAtLeast(0)
                lp.height = rect.height.coerceAtLeast(0)
                layoutDirty = true
            }
            val currentAtIndex = if (index < childCount) getChildAt(index) else null
            if (currentAtIndex !== view) {
                if (view.parent === this) {
                    val oldIdx = indexOfChild(view)
                    if (oldIdx >= 0) {
                        detachViewFromParent(oldIdx)
                        attachViewToParent(view, index, lp)
                    } else {
                        addView(view, index, lp)
                    }
                } else {
                    (view.parent as? ViewGroup)?.removeView(view)
                    addView(view, index, lp)
                }
                layoutDirty = true
            }
        }

        onChildrenSynced()
        if (layoutDirty) {
            childrenLayoutDirty = true
            requestLayout()
        }
    }

    internal fun applySharedStyle(shared: SharedProps, theme: ViewTheme, density: Float) {
        val prevShared = sharedProps
        val prevTheme = themeScope
        val prevDensity = hostDensity
        sharedProps = shared
        themeScope = theme
        hostDensity = density

        val targetElevation = (shared.elevation.toFloat() * density).coerceAtLeast(0f)
        val spring = theme.motion.spec(shared.transition)
        ViewMotion.applyStyle(this, shared, theme, density, pressedScaleMultiplier, pressedOpacityMultiplier)
        if (elevation != targetElevation) elevation = targetElevation

        if (prevShared.shape != shared.shape) {
            shapeMorphAnimator?.cancel()
            shapeMorphAnimator = null
            if (spring != null &&
                prevTheme != null &&
                isAttachedToWindow &&
                canRunViewAnimators() &&
                Material3ExpressiveShapes.canMorph(prevShared.shape, shared.shape)
            ) {
                shapeMorphFrom = prevShared.shape
                shapeMorphProgress = 0f
                shapeMorphAnimator = ValueAnimator.ofFloat(0f, 1f).apply {
                    duration = spring.settledDurationMs().coerceIn(100L, 600L)
                    interpolator = spring.toInterpolator()
                    addUpdateListener { anim ->
                        shapeMorphProgress = anim.animatedValue as Float
                        invalidate()
                    }
                    addListener(object : android.animation.AnimatorListenerAdapter() {
                        override fun onAnimationEnd(animation: android.animation.Animator) {
                            shapeMorphFrom = null
                            shapeMorphProgress = 1f
                            invalidate()
                        }
                    })
                    start()
                }
            } else {
                shapeMorphFrom = null
                shapeMorphProgress = 1f
            }
        }

        if (Build.VERSION.SDK_INT >= 31 && (prevShared.backdropBlur != shared.backdropBlur || prevDensity != density)) {
            val blurPx = (shared.backdropBlur.toFloat() * density).coerceAtLeast(0f)
            setRenderEffect(
                if (blurPx > 0.5f) {
                    RenderEffect.createBlurEffect(blurPx, blurPx, Shader.TileMode.CLAMP)
                } else {
                    null
                },
            )
        }
        syncRippleForeground(shared, theme, density)

        val nextWillNotDraw = computeWillNotDraw(alwaysDrawsSelf, shared, hasInlineChildren = inlineChildren != null)
        if (willNotDraw() != nextWillNotDraw) {
            setWillNotDraw(nextWillNotDraw)
        }

        // Use hardware-accelerated ViewOutlineProvider for uniform rectangular/rounded/pill clip;
        // per-corner radii and organic shapes fall back to per-corner/organic `canvas.clipPath` in
        // `dispatchDraw` because `Outline.setRoundRect` only supports a single uniform radius.
        val wantOutlineClip = canUseHardwareOutlineClip(shared)
        val outlineShapeChanged = prevShared.radius != shared.radius ||
            prevShared.shape != shared.shape ||
            prevShared.radiusTopStart != shared.radiusTopStart ||
            prevShared.radiusTopEnd != shared.radiusTopEnd ||
            prevShared.radiusBottomStart != shared.radiusBottomStart ||
            prevShared.radiusBottomEnd != shared.radiusBottomEnd ||
            prevDensity != density
        if (wantOutlineClip != outlineClipActive) {
            outlineClipActive = wantOutlineClip
            if (wantOutlineClip) {
                outlineProvider = sharedRoundedOutlineProvider
                clipToOutline = true
            } else {
                clipToOutline = false
                outlineProvider = ViewOutlineProvider.BACKGROUND
            }
        } else if (wantOutlineClip && outlineShapeChanged) {
            invalidateOutline()
        }

        val visualChanged = prevShared.background != shared.background ||
            prevShared.borderWidth != shared.borderWidth ||
            prevShared.borderColor != shared.borderColor ||
            prevShared.borderStyle != shared.borderStyle ||
            prevShared.borderDash != shared.borderDash ||
            prevShared.borderGap != shared.borderGap ||
            prevShared.radius != shared.radius ||
            prevShared.radiusTopStart != shared.radiusTopStart ||
            prevShared.radiusTopEnd != shared.radiusTopEnd ||
            prevShared.radiusBottomStart != shared.radiusBottomStart ||
            prevShared.radiusBottomEnd != shared.radiusBottomEnd ||
            prevShared.shape != shared.shape ||
            prevShared.clip != shared.clip ||
            prevTheme !== theme ||
            prevDensity != density
        if (visualChanged) {
            invalidate()
        }
    }

    private fun syncRippleForeground(shared: SharedProps, theme: ViewTheme, density: Float) {
        if (Build.VERSION.SDK_INT < 23) return
        if (!shared.ripple) {
            if (activeRippleDrawable != null) {
                activeRippleDrawable = null
                activeRippleKey = 0L
                foreground = null
            }
            return
        }
        val baseColor = shared.rippleColor?.let { theme.resolve(it) }
            ?: argbWithAlpha(theme.resolve(ColorRole.Surface, ColorPart.Ink), 0.14f)
        val radiusPx = if (shared.shape == ShapeKind.Pill) 9999f else (shared.radius.toFloat() * density).coerceAtLeast(0f)
        val key = (baseColor.toLong() shl 32) xor radiusPx.toBits().toLong()
        if (activeRippleDrawable != null && activeRippleKey == key) return
        val mask = GradientDrawable().apply {
            shape = GradientDrawable.RECTANGLE
            setColor(0xFFFFFFFF.toInt())
            cornerRadius = radiusPx
        }
        val drawable = RippleDrawable(ColorStateList.valueOf(baseColor), null, mask)
        activeRippleDrawable = drawable
        activeRippleKey = key
        foreground = drawable
    }

    internal fun refreshSharedPalette() {
        val inline = inlineChildren
        if (inline != null) {
            for (i in inline.indices) {
                inline[i].inline?.refreshPalette()
            }
        }
        themeScope?.let { syncRippleForeground(sharedProps, it, hostDensity) }
        if (sharedProps.background != null || sharedProps.borderWidth > 0.0 || inline != null) {
            invalidate()
        }
    }

    override fun onDetachedFromWindow() {
        shapeMorphAnimator?.cancel()
        shapeMorphAnimator = null
        shapeMorphFrom = null
        shapeMorphProgress = 1f
        super.onDetachedFromWindow()
    }

    override fun onDraw(canvas: Canvas) {
        val w = visualWidth
        val h = visualHeight
        if (w <= 0 || h <= 0) return
        val theme = themeScope
        if (theme != null && sharedProps.background != null) {
            BoxDecorationPainter.shared.drawBackground(
                canvas,
                w.toFloat(),
                h.toFloat(),
                sharedProps,
                theme,
                hostDensity,
                rtlMirror,
                pressedRadiusOverridePx,
                shapeMorphFrom,
                shapeMorphProgress,
            )
        }
        drawInlineChildren(canvas)
    }

    override fun dispatchDraw(canvas: Canvas) {
        val count = childCount
        val useCanvasClip = needsCanvasChildClip(
            childCount = count,
            sharedProps = sharedProps,
            outlineClipActive = outlineClipActive,
            shapeMorphActive = shapeMorphFrom != null,
        )
        val save = if (useCanvasClip) {
            canvas.save().also {
                BoxDecorationPainter.shared.applyClip(
                    canvas,
                    visualWidth.toFloat(),
                    visualHeight.toFloat(),
                    sharedProps,
                    hostDensity,
                    rtlMirror,
                    pressedRadiusOverridePx,
                    shapeMorphFrom,
                    shapeMorphProgress,
                )
            }
        } else {
            -1
        }

        // Viewport frustum culling for large containers (e.g. 200+ eager cards inside a ScrollView):
        // skip calling `drawChild` on completely offscreen children so scroll/palette/bulk updates
        // only record and draw the visible viewport slice instead of all 200+ offscreen subtrees.
        if (count > 16 && canvas.getClipBounds(sharedDrawClipRect)) {
            val margin = (48f * hostDensity).toInt()
            val clipLeft = sharedDrawClipRect.left - margin
            val clipTop = sharedDrawClipRect.top - margin
            val clipRight = sharedDrawClipRect.right + margin
            val clipBottom = sharedDrawClipRect.bottom + margin
            val drawingTime = drawingTime
            for (i in 0 until count) {
                val child = getChildAt(i)
                if (child.visibility != VISIBLE && child.animation == null) continue
                if (child.bottom < clipTop || child.top > clipBottom ||
                    child.right < clipLeft || child.left > clipRight
                ) {
                    continue
                }
                drawChild(canvas, child, drawingTime)
            }
        } else {
            super.dispatchDraw(canvas)
        }

        if (save >= 0) {
            canvas.restoreToCount(save)
        }
        val theme = themeScope
        if (theme != null && sharedProps.borderWidth > 0.0) {
            BoxDecorationPainter.shared.drawBorder(
                canvas,
                visualWidth.toFloat(),
                visualHeight.toFloat(),
                sharedProps,
                theme,
                hostDensity,
                rtlMirror,
                pressedRadiusOverridePx,
                shapeMorphFrom,
                shapeMorphProgress,
            )
        }
    }
}

internal fun needsCanvasChildClip(
    childCount: Int,
    sharedProps: SharedProps,
    outlineClipActive: Boolean,
    shapeMorphActive: Boolean,
): Boolean {
    if (childCount <= 0) return false
    val needsOrganicClip = shapeMorphActive ||
        (sharedProps.shape != ShapeKind.Rect && sharedProps.shape != ShapeKind.Pill)
    return needsOrganicClip || (sharedProps.clip && !outlineClipActive)
}
