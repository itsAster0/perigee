package dev.perigee.view

import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Path
import android.graphics.Typeface
import android.text.TextPaint
import java.util.concurrent.ConcurrentHashMap

/** Public registry allowing apps to register custom SVG path icons under any icon name. */
object PerigeeVectorIcons {
    /**
     * Registers a custom vector icon parsed from SVG path `d` syntax (`M/m`, `L/l`, `H/h`, `V/v`,
     * `C/c`, `S/s`, `Q/q`, `T/t`, `A/a`, `Z/z`) normalized to [viewBoxSize] (default `24f`).
     */
    @JvmStatic
    fun register(
        name: String,
        svgPathData: String,
        viewBoxSize: Float = 24f,
        filledSvgPathData: String? = null,
        fillOnly: Boolean = false,
    ) {
        val key = ViewVectorIcons.canonicalName(name)
        val parsed = parseSvgPathCommands(svgPathData)
        val parsedFilled = filledSvgPathData?.let(::parseSvgPathCommands)
        ViewVectorIcons.registerParsed(
            key = key,
            icon = CustomSvgIcon(
                commands = parsed,
                filledCommands = parsedFilled,
                viewBoxSize = viewBoxSize.coerceAtLeast(1f),
                fillOnly = fillOnly,
            ),
        )
    }

    @JvmStatic
    fun unregister(name: String) {
        ViewVectorIcons.unregister(ViewVectorIcons.canonicalName(name))
    }

    @JvmStatic
    fun clearCustom() {
        ViewVectorIcons.clearCustom()
    }

    @JvmStatic
    fun isKnown(name: String): Boolean = ViewVectorIcons.isKnown(name)
}

internal data class CustomSvgIcon(
    val commands: List<SvgPathCommand>,
    val filledCommands: List<SvgPathCommand>?,
    val viewBoxSize: Float,
    val fillOnly: Boolean,
)

internal sealed interface SvgPathCommand {
    data class MoveTo(val x: Float, val y: Float) : SvgPathCommand
    data class LineTo(val x: Float, val y: Float) : SvgPathCommand
    data class QuadTo(val cx: Float, val cy: Float, val x: Float, val y: Float) : SvgPathCommand
    data class CubicTo(
        val cx1: Float,
        val cy1: Float,
        val cx2: Float,
        val cy2: Float,
        val x: Float,
        val y: Float,
    ) : SvgPathCommand
    data object Close : SvgPathCommand
}

/**
 * What [parseSvgPath] read. [complete] is false when malformed data stopped the parser early.
 * [degenerateArcs] counts arcs that end where they start, which SVG draws as nothing.
 */
internal class ParsedSvgPath(
    val commands: List<SvgPathCommand>,
    val complete: Boolean,
    val degenerateArcs: Int,
)

internal fun parseSvgPathCommands(data: String): List<SvgPathCommand> = parseSvgPath(data).commands

/** Pure-Kotlin SVG `d` path data tokenizer and converter into absolute path commands. */
internal fun parseSvgPath(data: String): ParsedSvgPath {
    val out = ArrayList<SvgPathCommand>()
    var complete = false
    var degenerateArcs = 0
    var i = 0
    val n = data.length
    var cmd = '\u0000'
    var cx = 0f
    var cy = 0f
    var startX = 0f
    var startY = 0f
    var lastCtrlX = 0f
    var lastCtrlY = 0f
    var lastCmd = '\u0000'

    fun skipSep() {
        while (i < n && (data[i].isWhitespace() || data[i] == ',')) i++
    }

    fun nextFlag(): Boolean? {
        skipSep()
        if (i >= n) return null
        return when (data[i]) {
            '0' -> {
                i++
                false
            }
            '1' -> {
                i++
                true
            }
            else -> null
        }
    }

    fun nextFloat(): Float? {
        skipSep()
        if (i >= n) return null
        val start = i
        if (data[i] == '+' || data[i] == '-') i++
        var hasDigits = false
        while (i < n && data[i].isDigit()) {
            hasDigits = true
            i++
        }
        if (i < n && data[i] == '.') {
            i++
            while (i < n && data[i].isDigit()) {
                hasDigits = true
                i++
            }
        }
        if (!hasDigits) {
            i = start
            return null
        }
        if (i < n && (data[i] == 'e' || data[i] == 'E')) {
            val expStart = i
            i++
            if (i < n && (data[i] == '+' || data[i] == '-')) i++
            var expDigits = false
            while (i < n && data[i].isDigit()) {
                expDigits = true
                i++
            }
            if (!expDigits) i = expStart
        }
        return data.substring(start, i).toFloatOrNull()
    }

    while (true) {
        skipSep()
        if (i >= n) {
            complete = true
            break
        }
        val ch = data[i]
        if (ch.isLetter()) {
            cmd = ch
            i++
        } else if (cmd == '\u0000') {
            break
        }
        when (cmd) {
            'M', 'm' -> {
                val x = nextFloat() ?: break
                val y = nextFloat() ?: break
                if (cmd == 'm') {
                    cx += x
                    cy += y
                } else {
                    cx = x
                    cy = y
                }
                startX = cx
                startY = cy
                out += SvgPathCommand.MoveTo(cx, cy)
                lastCmd = cmd
                cmd = if (cmd == 'm') 'l' else 'L'
            }
            'L', 'l' -> {
                val x = nextFloat() ?: break
                val y = nextFloat() ?: break
                if (cmd == 'l') {
                    cx += x
                    cy += y
                } else {
                    cx = x
                    cy = y
                }
                out += SvgPathCommand.LineTo(cx, cy)
                lastCmd = cmd
            }
            'H', 'h' -> {
                val x = nextFloat() ?: break
                cx = if (cmd == 'h') cx + x else x
                out += SvgPathCommand.LineTo(cx, cy)
                lastCmd = cmd
            }
            'V', 'v' -> {
                val y = nextFloat() ?: break
                cy = if (cmd == 'v') cy + y else y
                out += SvgPathCommand.LineTo(cx, cy)
                lastCmd = cmd
            }
            'C', 'c' -> {
                val x1 = nextFloat() ?: break
                val y1 = nextFloat() ?: break
                val x2 = nextFloat() ?: break
                val y2 = nextFloat() ?: break
                val x = nextFloat() ?: break
                val y = nextFloat() ?: break
                val rel = cmd == 'c'
                val ax1 = if (rel) cx + x1 else x1
                val ay1 = if (rel) cy + y1 else y1
                val ax2 = if (rel) cx + x2 else x2
                val ay2 = if (rel) cy + y2 else y2
                cx = if (rel) cx + x else x
                cy = if (rel) cy + y else y
                out += SvgPathCommand.CubicTo(ax1, ay1, ax2, ay2, cx, cy)
                lastCtrlX = ax2
                lastCtrlY = ay2
                lastCmd = cmd
            }
            'S', 's' -> {
                val x2 = nextFloat() ?: break
                val y2 = nextFloat() ?: break
                val x = nextFloat() ?: break
                val y = nextFloat() ?: break
                val rel = cmd == 's'
                val ax1 = if (lastCmd in "CcSs") 2f * cx - lastCtrlX else cx
                val ay1 = if (lastCmd in "CcSs") 2f * cy - lastCtrlY else cy
                val ax2 = if (rel) cx + x2 else x2
                val ay2 = if (rel) cy + y2 else y2
                cx = if (rel) cx + x else x
                cy = if (rel) cy + y else y
                out += SvgPathCommand.CubicTo(ax1, ay1, ax2, ay2, cx, cy)
                lastCtrlX = ax2
                lastCtrlY = ay2
                lastCmd = cmd
            }
            'Q', 'q' -> {
                val x1 = nextFloat() ?: break
                val y1 = nextFloat() ?: break
                val x = nextFloat() ?: break
                val y = nextFloat() ?: break
                val rel = cmd == 'q'
                val ax1 = if (rel) cx + x1 else x1
                val ay1 = if (rel) cy + y1 else y1
                cx = if (rel) cx + x else x
                cy = if (rel) cy + y else y
                out += SvgPathCommand.QuadTo(ax1, ay1, cx, cy)
                lastCtrlX = ax1
                lastCtrlY = ay1
                lastCmd = cmd
            }
            'T', 't' -> {
                val x = nextFloat() ?: break
                val y = nextFloat() ?: break
                val rel = cmd == 't'
                val ax1 = if (lastCmd in "QqTt") 2f * cx - lastCtrlX else cx
                val ay1 = if (lastCmd in "QqTt") 2f * cy - lastCtrlY else cy
                cx = if (rel) cx + x else x
                cy = if (rel) cy + y else y
                out += SvgPathCommand.QuadTo(ax1, ay1, cx, cy)
                lastCtrlX = ax1
                lastCtrlY = ay1
                lastCmd = cmd
            }
            'A', 'a' -> {
                val rx = nextFloat() ?: break
                val ry = nextFloat() ?: break
                val rotationDeg = nextFloat() ?: break
                val largeArc = nextFlag() ?: break
                val sweep = nextFlag() ?: break
                val x = nextFloat() ?: break
                val y = nextFloat() ?: break
                val rel = cmd == 'a'
                val tx = if (rel) cx + x else x
                val ty = if (rel) cy + y else y
                if (tx == cx && ty == cy) degenerateArcs++
                appendSvgArcCubics(
                    out = out,
                    x1 = cx.toDouble(),
                    y1 = cy.toDouble(),
                    rxIn = rx.toDouble(),
                    ryIn = ry.toDouble(),
                    xAxisRotationDeg = rotationDeg.toDouble(),
                    largeArcFlag = largeArc,
                    sweepFlag = sweep,
                    x2 = tx.toDouble(),
                    y2 = ty.toDouble(),
                )
                cx = tx
                cy = ty
                lastCtrlX = cx
                lastCtrlY = cy
                lastCmd = cmd
            }
            'Z', 'z' -> {
                out += SvgPathCommand.Close
                cx = startX
                cy = startY
                lastCmd = cmd
                // Close takes no numbers, so it cannot repeat without its letter.
                cmd = '\u0000'
            }
            else -> break
        }
    }
    return ParsedSvgPath(out, complete, degenerateArcs)
}

/**
 * Converts an SVG elliptical arc (W3C SVG 1.1 Appendix F.6.5 & F.6.6 endpoint-to-center
 * parameterization) into `<= 90°` cubic Bézier segments (`alpha = 4/3 * tan(dTheta / 4)`).
 */
private fun appendSvgArcCubics(
    out: MutableList<SvgPathCommand>,
    x1: Double,
    y1: Double,
    rxIn: Double,
    ryIn: Double,
    xAxisRotationDeg: Double,
    largeArcFlag: Boolean,
    sweepFlag: Boolean,
    x2: Double,
    y2: Double,
) {
    if (kotlin.math.abs(x1 - x2) < 1e-9 && kotlin.math.abs(y1 - y2) < 1e-9) return
    var rx = kotlin.math.abs(rxIn)
    var ry = kotlin.math.abs(ryIn)
    if (rx < 1e-9 || ry < 1e-9) {
        out += SvgPathCommand.LineTo(x2.toFloat(), y2.toFloat())
        return
    }
    val phi = Math.toRadians(xAxisRotationDeg % 360.0)
    val cosPhi = kotlin.math.cos(phi)
    val sinPhi = kotlin.math.sin(phi)

    val dx2 = (x1 - x2) * 0.5
    val dy2 = (y1 - y2) * 0.5
    val x1p = cosPhi * dx2 + sinPhi * dy2
    val y1p = -sinPhi * dx2 + cosPhi * dy2

    // F.6.6.3: scale radii up when lambda > 1 so the ellipse reaches both endpoints.
    val lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry)
    if (lambda > 1.0) {
        val scale = kotlin.math.sqrt(lambda)
        rx *= scale
        ry *= scale
    }

    val rx2 = rx * rx
    val ry2 = ry * ry
    val x1p2 = x1p * x1p
    val y1p2 = y1p * y1p
    val denom = rx2 * y1p2 + ry2 * x1p2
    val numer = (rx2 * ry2 - denom).coerceAtLeast(0.0)
    val coeff = (if (largeArcFlag == sweepFlag) -1.0 else 1.0) *
        if (denom > 1e-18) kotlin.math.sqrt(numer / denom) else 0.0
    val cxp = coeff * (rx * y1p / ry)
    val cyp = coeff * (-ry * x1p / rx)

    val cx = cosPhi * cxp - sinPhi * cyp + (x1 + x2) * 0.5
    val cy = sinPhi * cxp + cosPhi * cyp + (y1 + y2) * 0.5

    fun vectorAngle(ux: Double, uy: Double, vx: Double, vy: Double): Double {
        val dot = ux * vx + uy * vy
        val len = kotlin.math.sqrt((ux * ux + uy * uy) * (vx * vx + vy * vy))
        val cosA = if (len > 1e-18) (dot / len).coerceIn(-1.0, 1.0) else 1.0
        val angle = kotlin.math.acos(cosA)
        return if (ux * vy - uy * vx < 0.0) -angle else angle
    }

    val ux = (x1p - cxp) / rx
    val uy = (y1p - cyp) / ry
    val vx = (-x1p - cxp) / rx
    val vy = (-y1p - cyp) / ry

    val theta1 = vectorAngle(1.0, 0.0, ux, uy)
    var dTheta = vectorAngle(ux, uy, vx, vy)
    if (!sweepFlag && dTheta > 0.0) {
        dTheta -= 2.0 * kotlin.math.PI
    } else if (sweepFlag && dTheta < 0.0) {
        dTheta += 2.0 * kotlin.math.PI
    }

    val segments = kotlin.math.max(1, kotlin.math.ceil(kotlin.math.abs(dTheta) / (kotlin.math.PI * 0.5)).toInt())
    val segDelta = dTheta / segments.toDouble()
    val alpha = (4.0 / 3.0) * kotlin.math.tan(segDelta * 0.25)

    fun mapPoint(ex: Double, ey: Double): Pair<Float, Float> {
        val px = cx + cosPhi * (rx * ex) - sinPhi * (ry * ey)
        val py = cy + sinPhi * (rx * ex) + cosPhi * (ry * ey)
        return px.toFloat() to py.toFloat()
    }

    var angle = theta1
    for (seg in 0 until segments) {
        val nextAngle = angle + segDelta
        val cos1 = kotlin.math.cos(angle)
        val sin1 = kotlin.math.sin(angle)
        val cos2 = kotlin.math.cos(nextAngle)
        val sin2 = kotlin.math.sin(nextAngle)

        val (c1x, c1y) = mapPoint(cos1 - alpha * sin1, sin1 + alpha * cos1)
        val (c2x, c2y) = mapPoint(cos2 + alpha * sin2, sin2 - alpha * cos2)
        val (ex, ey) = if (seg == segments - 1) {
            x2.toFloat() to y2.toFloat()
        } else {
            mapPoint(cos2, sin2)
        }
        out += SvgPathCommand.CubicTo(c1x, c1y, c2x, c2y, ex, ey)
        angle = nextAngle
    }
}

/** Computes tight `[minX, minY, maxX, maxY]` bounds of parsed [SvgPathCommand]s (sampling curves). */
internal fun svgCommandsBounds(cmds: List<SvgPathCommand>): FloatArray {
    var minX = Float.POSITIVE_INFINITY
    var minY = Float.POSITIVE_INFINITY
    var maxX = Float.NEGATIVE_INFINITY
    var maxY = Float.NEGATIVE_INFINITY
    var cx = 0f
    var cy = 0f
    var startX = 0f
    var startY = 0f
    fun include(x: Float, y: Float) {
        if (x < minX) minX = x
        if (y < minY) minY = y
        if (x > maxX) maxX = x
        if (y > maxY) maxY = y
    }
    for (cmd in cmds) {
        when (cmd) {
            is SvgPathCommand.MoveTo -> {
                cx = cmd.x; cy = cmd.y; startX = cx; startY = cy
                include(cx, cy)
            }
            is SvgPathCommand.LineTo -> {
                cx = cmd.x; cy = cmd.y
                include(cx, cy)
            }
            is SvgPathCommand.QuadTo -> {
                for (step in 1..16) {
                    val t = step / 16f
                    val u = 1f - t
                    include(u * u * cx + 2f * u * t * cmd.cx + t * t * cmd.x, u * u * cy + 2f * u * t * cmd.cy + t * t * cmd.y)
                }
                cx = cmd.x; cy = cmd.y
            }
            is SvgPathCommand.CubicTo -> {
                for (step in 1..16) {
                    val t = step / 16f
                    val u = 1f - t
                    val bx = u * u * u * cx + 3f * u * u * t * cmd.cx1 + 3f * u * t * t * cmd.cx2 + t * t * t * cmd.x
                    val by = u * u * u * cy + 3f * u * u * t * cmd.cy1 + 3f * u * t * t * cmd.cy2 + t * t * t * cmd.y
                    include(bx, by)
                }
                cx = cmd.x; cy = cmd.y
            }
            SvgPathCommand.Close -> {
                cx = startX; cy = startY
            }
        }
    }
    if (!minX.isFinite()) return floatArrayOf(0f, 0f, 0f, 0f)
    return floatArrayOf(minX, minY, maxX, maxY)
}

/** Lucide's stroke width in its 24x24 box. */
private const val ICON_STROKE: Float = 2f

/**
 * Draws icons as SVG paths on a `Canvas`, with no icon font or drawable. The requested size is the
 * whole viewBox, as in Lucide and Compose, so a glyph is never inset further than its own margin.
 *
 * Built-ins are Lucide's own paths ([LucideIcons]). A name that Lucide has draws Lucide's glyph. The
 * other names are aliases, resolved by [canonicalName].
 */
internal object ViewVectorIcons {
    fun canonicalName(raw: String): String =
        when (val norm = raw.trim().lowercase().replace('_', '-')) {
            "+", "add" -> "plus"
            "close" -> "x"
            "done" -> "check"
            "person" -> "user"
            "notifications" -> "bell"
            "back" -> "arrow-left"
            "forward" -> "arrow-right"
            "compose", "square-pen" -> "edit"
            "delete" -> "trash"
            "visibility" -> "eye"
            "visibility-off" -> "eye-off"
            "warning", "circle-alert" -> "alert-circle"
            "more", "more-horizontal" -> "ellipsis"
            "more-vertical" -> "ellipsis-vertical"
            "refresh" -> "refresh-cw"
            "flask" -> "flask-conical"
            "house" -> "home"
            "funnel" -> "filter"
            else -> norm
        }

    private class BuiltinFill(val alpha: Float, val commands: List<SvgPathCommand>)

    private class BuiltinIcon(val outline: List<SvgPathCommand>, val fills: List<BuiltinFill>)

    private val customIcons = ConcurrentHashMap<String, CustomSvgIcon>()
    private val builtinIcons = ConcurrentHashMap<String, BuiltinIcon>()
    private val inlinePathCache = ConcurrentHashMap<String, List<SvgPathCommand>>()

    fun registerParsed(key: String, icon: CustomSvgIcon) {
        if (key.isNotEmpty()) customIcons[key] = icon
    }

    fun unregister(key: String) {
        customIcons.remove(key)
    }

    fun clearCustom() {
        customIcons.clear()
        inlinePathCache.clear()
    }

    fun isKnown(raw: String): Boolean {
        val key = canonicalName(raw)
        return customIcons.containsKey(key) || key in LucideIcons.paths
    }

    internal val builtinLucideSvgPathsForTest: Map<String, String>
        get() = LucideIcons.paths.mapValues { (_, list) -> list.joinToString(" ") }

    /**
     * Returns `true` only when [name] has a filled variant: a custom icon registered with
     * `filledSvgPathData`, or a built-in listed in [LucideIcons.fills]. Other icons keep their
     * outline when selected.
     */
    fun hasFilledVariant(name: String): Boolean {
        val key = canonicalName(name)
        customIcons[key]?.let { return it.filledCommands != null }
        return key in LucideIcons.fills
    }

    fun hasInlineFilledVariant(svgPathData: String): Boolean =
        svgPathData.contains("::")

    internal fun splitInlineSvgPath(svgPathData: String, filled: Boolean): Pair<String, Boolean> {
        val fillMarker = svgPathData.indexOf("::fill::")
        if (fillMarker >= 0) {
            val outline = svgPathData.substring(0, fillMarker).trim()
            val solid = svgPathData.substring(fillMarker + 8).trim()
            return if (filled && solid.isNotEmpty()) solid to true else outline to false
        }
        val sep = svgPathData.indexOf("::")
        if (sep >= 0) {
            val outline = svgPathData.substring(0, sep).trim()
            val variant = svgPathData.substring(sep + 2).trim()
            return (if (filled && variant.isNotEmpty()) variant else outline) to false
        }
        return svgPathData.trim() to false
    }

    /** A built-in parsed on first use. Every SVG element starts from its own origin. */
    private fun builtin(key: String): BuiltinIcon? {
        builtinIcons[key]?.let { return it }
        val paths = LucideIcons.paths[key] ?: return null
        val icon = BuiltinIcon(
            outline = paths.flatMap(::parseSvgPathCommands),
            fills = LucideIcons.fills[key].orEmpty().map { fill ->
                BuiltinFill(fill.alpha, fill.paths.flatMap(::parseSvgPathCommands))
            },
        )
        return builtinIcons.putIfAbsent(key, icon) ?: icon
    }

    /** Replaces [path] with [commands], scaled by [scale] and moved to `(ox, oy)`. */
    private fun buildPath(path: Path, commands: List<SvgPathCommand>, ox: Float, oy: Float, scale: Float) {
        path.reset()
        for (cmd in commands) {
            when (cmd) {
                is SvgPathCommand.MoveTo -> path.moveTo(ox + cmd.x * scale, oy + cmd.y * scale)
                is SvgPathCommand.LineTo -> path.lineTo(ox + cmd.x * scale, oy + cmd.y * scale)
                is SvgPathCommand.QuadTo -> path.quadTo(
                    ox + cmd.cx * scale, oy + cmd.cy * scale,
                    ox + cmd.x * scale, oy + cmd.y * scale,
                )
                is SvgPathCommand.CubicTo -> path.cubicTo(
                    ox + cmd.cx1 * scale, oy + cmd.cy1 * scale,
                    ox + cmd.cx2 * scale, oy + cmd.cy2 * scale,
                    ox + cmd.x * scale, oy + cmd.y * scale,
                )
                SvgPathCommand.Close -> path.close()
            }
        }
    }

    private fun prepareStroke(paint: Paint, color: Int, sizePx: Float) {
        paint.color = color
        paint.strokeWidth = ICON_STROKE * sizePx / 24f
        paint.strokeCap = Paint.Cap.ROUND
        paint.strokeJoin = Paint.Join.ROUND
        paint.style = Paint.Style.STROKE
    }

    fun drawSvgPath(
        canvas: Canvas,
        svgPathData: String,
        cx: Float,
        cy: Float,
        sizePx: Float,
        color: Int,
        filled: Boolean,
        paint: Paint,
        path: Path,
        viewBoxSize: Float = 24f,
        fillOpacity: Float = 0f,
    ) {
        if (sizePx <= 0f || svgPathData.isBlank()) return
        val (chosenData, fillOnly) = splitInlineSvgPath(svgPathData, filled)
        if (chosenData.isBlank()) return
        if (inlinePathCache.size > 256) inlinePathCache.clear()
        val cmds = inlinePathCache.getOrPut(chosenData) { parseSvgPathCommands(chosenData) }
        if (cmds.isEmpty()) return
        val ox = cx - sizePx * 0.5f
        val oy = cy - sizePx * 0.5f
        prepareStroke(paint, color, sizePx)
        buildPath(path, cmds, ox, oy, sizePx / viewBoxSize.coerceAtLeast(1f))
        val clampedFillOpacity = fillOpacity.coerceIn(0f, 1f)
        if (clampedFillOpacity > 0f && !filled && !fillOnly) {
            val opaque = color or (0xFF shl 24)
            val layer = if (color != opaque) {
                canvas.saveLayerAlpha(ox, oy, ox + sizePx, oy + sizePx, color ushr 24)
            } else {
                null
            }
            val ink = if (layer != null) opaque else color
            paint.style = Paint.Style.FILL
            paint.color = argbWithAlpha(ink, clampedFillOpacity)
            canvas.drawPath(path, paint)
            paint.style = Paint.Style.STROKE
            paint.color = ink
            canvas.drawPath(path, paint)
            layer?.let(canvas::restoreToCount)
            return
        }
        paint.style = when {
            fillOnly -> Paint.Style.FILL
            filled -> Paint.Style.FILL_AND_STROKE
            else -> Paint.Style.STROKE
        }
        canvas.drawPath(path, paint)
        paint.style = Paint.Style.STROKE
    }

    fun draw(
        canvas: Canvas,
        name: String,
        cx: Float,
        cy: Float,
        sizePx: Float,
        color: Int,
        filled: Boolean,
        paint: Paint,
        textPaint: TextPaint,
        path: Path,
        fillOpacity: Float = 0f,
    ) {
        if (sizePx <= 0f) return
        val key = canonicalName(name)
        val ox = cx - sizePx * 0.5f
        val oy = cy - sizePx * 0.5f
        val clampedFillOpacity = fillOpacity.coerceIn(0f, 1f)
        prepareStroke(paint, color, sizePx)

        // App icons take precedence over built-ins.
        customIcons[key]?.let { custom ->
            val cmds = if (filled && custom.filledCommands != null) custom.filledCommands else custom.commands
            buildPath(path, cmds, ox, oy, sizePx / custom.viewBoxSize)
            if (clampedFillOpacity > 0f && !filled && !custom.fillOnly) {
                val opaque = color or (0xFF shl 24)
                val layer = if (color != opaque) {
                    canvas.saveLayerAlpha(ox, oy, ox + sizePx, oy + sizePx, color ushr 24)
                } else {
                    null
                }
                val ink = if (layer != null) opaque else color
                paint.style = Paint.Style.FILL
                paint.color = argbWithAlpha(ink, clampedFillOpacity)
                canvas.drawPath(path, paint)
                paint.style = Paint.Style.STROKE
                paint.color = ink
                canvas.drawPath(path, paint)
                layer?.let(canvas::restoreToCount)
                return
            }
            paint.style = when {
                custom.fillOnly -> Paint.Style.FILL
                filled -> Paint.Style.FILL_AND_STROKE
                else -> Paint.Style.STROKE
            }
            canvas.drawPath(path, paint)
            paint.style = Paint.Style.STROKE
            return
        }

        builtin(key)?.let { icon ->
            val scale = sizePx / 24f
            val fills = if (filled) icon.fills else emptyList()
            val twoTone = clampedFillOpacity > 0f && !filled
            // The stroke overlaps the fill, so a translucent colour is blended once, as a layer.
            val opaque = color or (0xFF shl 24)
            val layer = if ((fills.isNotEmpty() || twoTone) && color != opaque) {
                canvas.saveLayerAlpha(ox, oy, ox + sizePx, oy + sizePx, color ushr 24)
            } else {
                null
            }
            val ink = if (layer != null) opaque else color
            if (fills.isNotEmpty()) {
                paint.style = Paint.Style.FILL
                path.fillType = Path.FillType.EVEN_ODD
                for (fill in fills) {
                    buildPath(path, fill.commands, ox, oy, scale)
                    paint.color = argbWithAlpha(ink, fill.alpha)
                    canvas.drawPath(path, paint)
                }
                path.fillType = Path.FillType.WINDING
                paint.style = Paint.Style.STROKE
            }
            buildPath(path, icon.outline, ox, oy, scale)
            if (twoTone) {
                paint.style = Paint.Style.FILL
                paint.color = argbWithAlpha(ink, clampedFillOpacity)
                canvas.drawPath(path, paint)
                paint.style = Paint.Style.STROKE
            }
            paint.color = ink
            canvas.drawPath(path, paint)
            layer?.let(canvas::restoreToCount)
            return
        }

        val glyph = name.trim().take(2).ifEmpty { "•" }
        textPaint.color = color
        textPaint.textAlign = Paint.Align.CENTER
        textPaint.textSize = sizePx * 0.72f
        textPaint.typeface = Typeface.create(Typeface.DEFAULT, 600, false)
        val fm = textPaint.fontMetrics
        canvas.drawText(glyph, cx, cy - (fm.ascent + fm.descent) / 2f, textPaint)
    }
}
