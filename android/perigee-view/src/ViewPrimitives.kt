package dev.perigee.view

import android.animation.ValueAnimator
import android.content.Context
import android.graphics.Canvas
import android.graphics.DashPathEffect
import android.graphics.LinearGradient
import android.graphics.Paint
import android.graphics.Path
import android.graphics.PathMeasure
import android.graphics.Shader
import android.view.MotionEvent
import android.view.View
import dev.perigee.api.ColorPart
import dev.perigee.api.ColorRole
import dev.perigee.api.PxRect
import dev.perigee.builtins.generated.CanvasCodec
import dev.perigee.builtins.generated.CanvasProps
import dev.perigee.builtins.generated.CanvasStrokeCap
import dev.perigee.builtins.generated.OverlayCodec
import dev.perigee.builtins.generated.OverlayPlacement
import dev.perigee.builtins.generated.OverlayProps
import kotlin.math.cos
import kotlin.math.roundToInt
import kotlin.math.sin

// --- `@perigee/canvas` (SVG path + fill/gradient + dashed/trimmed stroke primitive) ---

class PerigeeCanvasView(context: Context) : View(context) {
    private var props: CanvasProps = CanvasCodec.initial
    private var themeScope: ViewTheme = ViewTheme.root { ViewPalette.Light }
    private var hostDensity: Float = 1f

    private var cachedPathSource: String = ""
    private var cachedCommands: List<SvgPathCommand> = emptyList()
    private val rawPath = Path()
    private val trimmedPath = Path()
    private val pathMeasure = PathMeasure()

    private val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE }

    fun bindCanvas(node: ViewNodeScope<CanvasProps>) {
        props = node.props
        themeScope = node.theme
        hostDensity = node.density
        if (props.path != cachedPathSource) {
            cachedPathSource = props.path
            cachedCommands = if (props.path.isBlank()) emptyList() else parseSvgPathCommands(props.path)
        }
        alpha = node.shared.opacity.toFloat().coerceIn(0f, 1f)
        translationX = node.shared.translateX.toFloat() * node.density
        translationY = node.shared.translateY.toFloat() * node.density
        scaleX = node.shared.scaleX.toFloat()
        scaleY = node.shared.scaleY.toFloat()
        rotation = node.shared.rotation.toFloat()
        applyViewAccessibility(
            this,
            resolveAccessibilityMetadata(
                node.shared,
                defaultLabel = props.label.takeIf { it.isNotBlank() },
                density = node.density,
            ),
        )
        invalidate()
    }

    fun refreshPalette() {
        invalidate()
    }

    override fun onDraw(canvas: Canvas) {
        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0f || h <= 0f || cachedCommands.isEmpty()) return

        val sx = w / props.viewBoxW.toFloat().coerceAtLeast(1f)
        val sy = h / props.viewBoxH.toFloat().coerceAtLeast(1f)
        rawPath.reset()
        for (cmd in cachedCommands) {
            when (cmd) {
                is SvgPathCommand.MoveTo -> rawPath.moveTo(cmd.x * sx, cmd.y * sy)
                is SvgPathCommand.LineTo -> rawPath.lineTo(cmd.x * sx, cmd.y * sy)
                is SvgPathCommand.QuadTo -> rawPath.quadTo(cmd.cx * sx, cmd.cy * sy, cmd.x * sx, cmd.y * sy)
                is SvgPathCommand.CubicTo -> rawPath.cubicTo(
                    cmd.cx1 * sx,
                    cmd.cy1 * sy,
                    cmd.cx2 * sx,
                    cmd.cy2 * sy,
                    cmd.x * sx,
                    cmd.y * sy,
                )
                SvgPathCommand.Close -> rawPath.close()
            }
        }

        val gradStart = props.gradientStart
        val gradEnd = props.gradientEnd
        if (gradStart != null && gradEnd != null) {
            val rad = Math.toRadians(props.gradientAngle)
            val dx = (cos(rad) * w * 0.5).toFloat()
            val dy = (sin(rad) * h * 0.5).toFloat()
            val cx = w * 0.5f
            val cy = h * 0.5f
            fillPaint.shader = LinearGradient(
                cx - dx,
                cy - dy,
                cx + dx,
                cy + dy,
                themeScope.resolve(gradStart),
                themeScope.resolve(gradEnd),
                Shader.TileMode.CLAMP,
            )
            canvas.drawPath(rawPath, fillPaint)
            fillPaint.shader = null
        } else if (props.fill != null) {
            fillPaint.shader = null
            fillPaint.color = themeScope.resolve(props.fill!!)
            canvas.drawPath(rawPath, fillPaint)
        }

        val strokeWidthPx = (props.strokeWidth.toFloat() * hostDensity).coerceAtLeast(0f)
        if (strokeWidthPx > 0f && props.stroke != null) {
            strokePaint.color = themeScope.resolve(props.stroke!!)
            strokePaint.strokeWidth = strokeWidthPx
            strokePaint.strokeJoin = Paint.Join.ROUND
            strokePaint.strokeCap = when (props.strokeCap) {
                CanvasStrokeCap.Round -> Paint.Cap.ROUND
                CanvasStrokeCap.Butt -> Paint.Cap.BUTT
                CanvasStrokeCap.Square -> Paint.Cap.SQUARE
            }
            if (props.dash > 0.0) {
                val dashPx = (props.dash.toFloat() * hostDensity).coerceAtLeast(1f)
                val gapPx = (props.gap.toFloat().takeIf { it > 0f } ?: props.dash.toFloat()) * hostDensity
                strokePaint.pathEffect = DashPathEffect(floatArrayOf(dashPx, gapPx.coerceAtLeast(1f)), 0f)
            } else {
                strokePaint.pathEffect = null
            }

            val frac = props.progress.toFloat().coerceIn(0f, 1f)
            if (frac >= 0.999f) {
                canvas.drawPath(rawPath, strokePaint)
            } else if (frac > 0.001f) {
                trimmedPath.reset()
                pathMeasure.setPath(rawPath, false)
                var totalLen = 0f
                do {
                    totalLen += pathMeasure.length
                } while (pathMeasure.nextContour())
                var remaining = totalLen * frac
                pathMeasure.setPath(rawPath, false)
                do {
                    val segLen = pathMeasure.length
                    if (remaining <= 0f) break
                    val take = remaining.coerceAtMost(segLen)
                    pathMeasure.getSegment(0f, take, trimmedPath, true)
                    remaining -= take
                } while (pathMeasure.nextContour())
                canvas.drawPath(trimmedPath, strokePaint)
            }
        }
    }
}

internal object ViewCanvasBinding : ViewComponentBinding<CanvasProps> {
    override val codec = CanvasCodec
    override val id = ViewBuiltinsPlugin.CANVAS
    override val design = ViewBuiltinsPlugin.DESIGN
    override val behaviors = listOf("canvas")

    override fun createView(context: Context): View = PerigeeCanvasView(context)

    override fun updateView(view: View, node: ViewNodeScope<CanvasProps>) {
        (view as PerigeeCanvasView).bindCanvas(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<CanvasProps>) {
        (view as PerigeeCanvasView).refreshPalette()
    }
}

// --- `@perigee/overlay` (anchored portal/popover/scrim primitive) ---

internal fun resolveOverlayChildOffset(
    placement: OverlayPlacement,
    parentW: Int,
    parentH: Int,
    childW: Int,
    childH: Int,
    anchorXPx: Int,
    anchorYPx: Int,
): Pair<Int, Int> = when (placement) {
    OverlayPlacement.Center -> ((parentW - childW) / 2).coerceAtLeast(0) to ((parentH - childH) / 2).coerceAtLeast(0)
    OverlayPlacement.Top -> ((parentW - childW) / 2).coerceAtLeast(0) to 0
    OverlayPlacement.Bottom -> ((parentW - childW) / 2).coerceAtLeast(0) to (parentH - childH).coerceAtLeast(0)
    OverlayPlacement.Anchor -> anchorXPx.coerceIn(0, (parentW - childW).coerceAtLeast(0)) to
        anchorYPx.coerceIn(0, (parentH - childH).coerceAtLeast(0))
}

class PerigeeOverlayView(context: Context) : PerigeeCanvasGroup(context) {
    private var props: OverlayProps = OverlayCodec.initial
    private var onDismiss: (() -> Unit)? = null
    private val scrimPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    private var entranceAnimator: ValueAnimator? = null

    override val alwaysDrawsSelf: Boolean get() = true

    init {
        setWillNotDraw(false)
    }

    fun bindOverlay(node: ViewNodeScope<OverlayProps>) {
        val wasOpen = props.open
        props = node.props
        onDismiss = if (node.emitter.handles(OverlayCodec.ON_DISMISS)) {
            { node.emit(OverlayCodec.onDismiss()) }
        } else {
            null
        }
        applySharedStyle(node.shared, node.theme, node.density)
        applyViewAccessibility(this, resolveAccessibilityMetadata(node.shared, density = node.density))
        visibility = if (props.open) View.VISIBLE else View.GONE
        if (props.open && !wasOpen && isAttachedToWindow && canRunViewAnimators()) {
            entranceAnimator?.cancel()
            alpha = 0f
            entranceAnimator = ValueAnimator.ofFloat(0f, 1f).apply {
                duration = 180L
                addUpdateListener { anim -> alpha = anim.animatedValue as Float }
                start()
            }
        }
        requestLayout()
        invalidate()
    }

    override fun onDetachedFromWindow() {
        entranceAnimator?.cancel()
        entranceAnimator = null
        super.onDetachedFromWindow()
    }

    override fun layoutManagedChildren(parentWidth: Int) {
        val parentH = height.coerceAtLeast(0)
        val anchorXPx = (props.anchorX * hostDensity).roundToInt()
        val anchorYPx = (props.anchorY * hostDensity).roundToInt()
        for (i in 0 until childCount) {
            val child = getChildAt(i)
            val lp = child.layoutParams as? LayoutParams ?: continue
            val cw = lp.rect.width.coerceAtLeast(0)
            val ch = lp.rect.height.coerceAtLeast(0)
            val (ox, oy) = resolveOverlayChildOffset(props.placement, parentWidth, parentH, cw, ch, anchorXPx, anchorYPx)
            val shifted = PxRect(ox + lp.rect.x, oy + lp.rect.y, cw, ch)
            val bounds = resolveChildBounds(shifted, parentWidth, rtlMirror)
            child.layout(bounds.left, bounds.top, bounds.right, bounds.bottom)
        }
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (!props.open) return false
        if (event.actionMasked == MotionEvent.ACTION_UP && props.dismissible) {
            val x = event.x
            val y = event.y
            var hitChild = false
            for (i in 0 until childCount) {
                val c = getChildAt(i)
                if (c.visibility == View.VISIBLE && x >= c.left && x <= c.right && y >= c.top && y <= c.bottom) {
                    hitChild = true
                    break
                }
            }
            if (!hitChild) {
                onDismiss?.invoke()
                return true
            }
        }
        return true
    }

    override fun onDraw(canvas: Canvas) {
        if (!props.open) return
        val theme = themeScope
        val scrim = props.scrim
        if (scrim != null && theme != null) {
            scrimPaint.color = theme.resolve(scrim)
            canvas.drawRect(0f, 0f, width.toFloat(), height.toFloat(), scrimPaint)
        }
        super.onDraw(canvas)
    }
}

internal object ViewOverlayBinding : ViewComponentBinding<OverlayProps> {
    override val codec = OverlayCodec
    override val id = ViewBuiltinsPlugin.OVERLAY
    override val design = ViewBuiltinsPlugin.DESIGN
    override val behaviors = listOf("overlay")

    override fun createView(context: Context): View = PerigeeOverlayView(context)

    override fun updateView(view: View, node: ViewNodeScope<OverlayProps>) {
        (view as PerigeeOverlayView).bindOverlay(node)
    }

    override fun updatePalette(view: View, node: ViewNodeScope<OverlayProps>) {
        (view as PerigeeOverlayView).refreshSharedPalette()
    }
}
