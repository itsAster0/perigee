package dev.perigee.view

import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RectF
import android.graphics.Typeface
import android.text.TextPaint
import java.util.concurrent.ConcurrentHashMap
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.sin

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

/** Pure-Kotlin SVG `d` path data tokenizer and converter into absolute path commands. */
internal fun parseSvgPathCommands(data: String): List<SvgPathCommand> {
    val out = ArrayList<SvgPathCommand>()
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

    while (i < n) {
        skipSep()
        if (i >= n) break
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
            }
            else -> break
        }
    }
    return out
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

/**
 * Pure Android `Canvas` / `Path` 24×24 vector icon renderer with zero external icon font or
 * drawable asset dependencies. Supports stroked outlines and `filled = true` variants for 60+
 * standard UI icons (normalizing `_` and `-` aliases automatically).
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
            "compose", "pencil" -> "edit"
            "delete" -> "trash"
            "visibility" -> "eye"
            "visibility-off" -> "eye-off"
            "warning" -> "alert-circle"
            "more-vertical", "more-horizontal" -> "more"
            else -> norm
        }

    private val customIcons = ConcurrentHashMap<String, CustomSvgIcon>()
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
        return customIcons.containsKey(key) || key in KNOWN_NAMES
    }

    /**
     * Returns `true` only when [name] has an explicit dedicated filled variant (either a custom
     * icon registered with `filledSvgPathData` or a built-in glyph designed with a filled state).
     * Icons without a distinct filled design keep their crisp outline glyph when selected.
     */
    fun hasFilledVariant(name: String): Boolean {
        val key = canonicalName(name)
        customIcons[key]?.let { return it.filledCommands != null }
        return key in FILLED_VARIANT_NAMES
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
    ) {
        if (sizePx <= 0f || svgPathData.isBlank()) return
        val (chosenData, fillOnly) = splitInlineSvgPath(svgPathData, filled)
        if (chosenData.isBlank()) return
        if (inlinePathCache.size > 256) inlinePathCache.clear()
        val cmds = inlinePathCache.getOrPut(chosenData) { parseSvgPathCommands(chosenData) }
        if (cmds.isEmpty()) return
        val s = sizePx / viewBoxSize.coerceAtLeast(1f)
        val ox = cx - sizePx * 0.5f
        val oy = cy - sizePx * 0.5f
        val strokeW = (2.0f * (sizePx / 24f)).coerceAtLeast(1.4f)
        paint.color = color
        paint.strokeWidth = strokeW
        paint.strokeCap = Paint.Cap.ROUND
        paint.strokeJoin = Paint.Join.ROUND
        path.reset()
        for (cmd in cmds) {
            when (cmd) {
                is SvgPathCommand.MoveTo -> path.moveTo(ox + cmd.x * s, oy + cmd.y * s)
                is SvgPathCommand.LineTo -> path.lineTo(ox + cmd.x * s, oy + cmd.y * s)
                is SvgPathCommand.QuadTo -> path.quadTo(
                    ox + cmd.cx * s, oy + cmd.cy * s, ox + cmd.x * s, oy + cmd.y * s,
                )
                is SvgPathCommand.CubicTo -> path.cubicTo(
                    ox + cmd.cx1 * s, oy + cmd.cy1 * s,
                    ox + cmd.cx2 * s, oy + cmd.cy2 * s,
                    ox + cmd.x * s, oy + cmd.y * s,
                )
                SvgPathCommand.Close -> path.close()
            }
        }
        paint.style = when {
            fillOnly -> Paint.Style.FILL
            filled -> Paint.Style.FILL_AND_STROKE
            else -> Paint.Style.STROKE
        }
        canvas.drawPath(path, paint)
        paint.style = Paint.Style.STROKE
    }

    private val FILLED_VARIANT_NAMES: Set<String> = setOf(
        "home", "calendar", "calendar-days", "calendar-clock", "clock", "book-open",
        "book-open-text", "bar-chart", "chart-column", "columns-3", "graduation-cap", "users",
        "user", "user-check", "layout-grid", "bell", "settings", "filter", "sparkles",
        "file-text", "files", "folder", "mail", "phone", "lock", "eye", "sun", "sun-medium",
        "moon", "coffee", "shield", "star", "heart", "message-square", "bookmark", "briefcase",
        "flame", "camera", "flag",
    )

    private val BUILTIN_LUCIDE_SVG_PATHS: Map<String, String> = mapOf(
        "home" to "M15 21v-8a1 1 0 0 0-1-1h-4a1 1 0 0 0-1 1v8 M3 10a2 2 0 0 1 .709-1.528l7-5.999a2 2 0 0 1 2.582 0l7 5.999A2 2 0 0 1 21 10v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z",
        "calendar" to "M8 2v4 M16 2v4 M5 4h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2Z M3 10h18",
        "calendar-days" to "M8 2v4 M16 2v4 M5 4h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2Z M3 10h18 M8 14h.01 M12 14h.01 M16 14h.01 M8 18h.01 M12 18h.01 M16 18h.01",
        "calendar-clock" to "M21 7.5V6a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h3.5 M16 2v4 M8 2v4 M3 10h5 M17.5 17.5 16 16.3V14 M22 16a6 6 0 1 1-12 0 6 6 0 0 1 12 0Z",
        "calendar-minus" to "M16 19h6 M16 2v4 M21 15V6a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h8.5 M3 10h18 M8 2v4",
        "calendar-off" to "M4.2 4.2A2 2 0 0 0 3 6v14a2 2 0 0 0 2 2h14a2 2 0 0 0 1.82-1.18 M21 15.5V6a2 2 0 0 0-2-2H9.5 M16 2v4 M3 10h7 M21 10h-5.5 M2 2l20 20",
        "clock" to "M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0Z M12 6v6l4 2",
        "book-open" to "M12 7v14 M3 18a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1h5a4 4 0 0 1 4 4 4 4 0 0 1 4-4h5a1 1 0 0 1 1 1v13a1 1 0 0 1-1 1h-6a3 3 0 0 0-3 3 3 3 0 0 0-3-3z",
        "book-open-text" to "M12 7v14 M16 12h2 M16 8h2 M3 18a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1h5a4 4 0 0 1 4 4 4 4 0 0 1 4-4h5a1 1 0 0 1 1 1v13a1 1 0 0 1-1 1h-6a3 3 0 0 0-3 3 3 3 0 0 0-3-3z M6 12h2 M6 8h2",
        "bar-chart" to "M12 20V10 M18 20V4 M6 20v-4",
        "chart-column" to "M3 3v16a2 2 0 0 0 2 2h16 M18 17V9 M13 17V5 M8 17v-3",
        "columns-3" to "M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2Z M9 3v18 M15 3v18",
        "graduation-cap" to "M21.42 10.922a1 1 0 0 0-.019-1.838L12.83 5.18a2 2 0 0 0-1.66 0L2.6 9.08a1 1 0 0 0 0 1.832l8.57 3.908a2 2 0 0 0 1.66 0z M22 10v6 M6 12.5V16a6 3 0 0 0 12 0v-3.5",
        "user" to "M19 21v-2a4 4 0 0 0-4-4H9a4 4 0 0 0-4 4v2 M16 7a4 4 0 1 1-8 0 4 4 0 0 1 8 0Z",
        "user-check" to "M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2 M13 7a4 4 0 1 1-8 0 4 4 0 0 1 8 0Z M16 11l2 2 4-4",
        "users" to "M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2 M13 7a4 4 0 1 1-8 0 4 4 0 0 1 8 0Z M22 21v-2a4 4 0 0 0-3-3.87 M16 3.13a4 4 0 0 1 0 7.75",
        "layout-grid" to "M4 3h5a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1Z M15 3h5a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1h-5a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1Z M15 14h5a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1h-5a1 1 0 0 1-1-1v-5a1 1 0 0 1 1-1Z M4 14h5a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1v-5a1 1 0 0 1 1-1Z",
        "bell" to "M10.268 21a2 2 0 0 0 3.464 0 M3.262 15.326A1 1 0 0 0 4 17h16a1 1 0 0 0 .74-1.673C19.41 13.956 18 12.499 18 8A6 6 0 0 0 6 8c0 4.499-1.411 5.956-2.738 7.326",
        "settings" to "M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z M15 12a3 3 0 1 1-6 0 3 3 0 0 1 6 0Z",
        "search" to "M19 11a8 8 0 1 1-16 0 8 8 0 0 1 16 0Z M21 21l-4.3-4.3",
        "filter" to "M22 3H2l8 9.46V19l4 2v-8.54L22 3z",
        "sparkles" to "M9.937 15.5A2 2 0 0 0 8.5 14.063l-6.135-1.582a.5.5 0 0 1 0-.962L8.5 9.936A2 2 0 0 0 9.937 8.5l1.582-6.135a.5.5 0 0 1 .963 0L14.063 8.5A2 2 0 0 0 15.5 9.937l6.135 1.581a.5.5 0 0 1 0 .964L15.5 14.063a2 2 0 0 0-1.437 1.437l-1.582 6.135a.5.5 0 0 1-.963 0z M20 3v4 M22 5h-4 M4 17v2 M5 18H3",
        "file-text" to "M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7Z M14 2v4a2 2 0 0 0 2 2h4 M10 9H8 M16 13H8 M16 17H8",
        "files" to "M20 7h-3a2 2 0 0 1-2-2V2 M9 18a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h7l4 4v10a2 2 0 0 1-2 2Z M3 7.6v12.8A1.6 1.6 0 0 0 4.6 22h9.8",
        "folder" to "M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z",
        "globe" to "M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0Z M12 2a14.5 14.5 0 0 0 0 20 14.5 14.5 0 0 0 0-20 M2 12h20",
        "mail" to "M4 4h16a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2Z M22 7l-8.97 5.7a1.94 1.94 0 0 1-2.06 0L2 7",
        "phone" to "M22 16.92v3a2 2 0 0 1-2.18 2 19.79 19.79 0 0 1-8.63-3.07 19.5 19.5 0 0 1-6-6 19.79 19.79 0 0 1-3.07-8.67A2 2 0 0 1 4.11 2h3a2 2 0 0 1 2 1.72 12.84 12.84 0 0 0 .7 2.81 2 2 0 0 1-.45 2.11L8.09 9.91a16 16 0 0 0 6 6l1.27-1.27a2 2 0 0 1 2.11-.45 12.84 12.84 0 0 0 2.81.7A2 2 0 0 1 22 16.92z",
        "lock" to "M5 11h14a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-7a2 2 0 0 1 2-2Z M7 11V7a5 5 0 0 1 10 0v4",
        "eye" to "M2.062 12.348a1 1 0 0 1 0-.696 10.75 10.75 0 0 1 19.876 0 1 1 0 0 1 0 .696 10.75 10.75 0 0 1-19.876 0 M15 12a3 3 0 1 1-6 0 3 3 0 0 1 6 0Z",
        "eye-off" to "M10.733 5.076a10.744 10.744 0 0 1 11.205 6.575 1 1 0 0 1 0 .696 10.747 10.747 0 0 1-1.444 2.49 M14.084 14.158a3 3 0 0 1-4.242-4.242 M17.479 17.499a10.75 10.75 0 0 1-15.417-5.151 1 1 0 0 1 0-.696 10.75 10.75 0 0 1 4.446-5.143 M2 2l20 20",
        "check" to "M20 6 9 17l-5-5",
        "x" to "M18 6 6 18 M6 6l12 12",
        "plus" to "M5 12h14 M12 5v14",
        "minus" to "M5 12h14",
        "chevron-left" to "M15 18l-6-6 6-6",
        "chevron-right" to "M9 18l6-6-6-6",
        "chevron-down" to "M6 9l6 6 6-6",
        "chevron-up" to "M18 15l-6-6-6 6",
        "arrow-left" to "M12 19l-7-7 7-7 M19 12H5",
        "arrow-right" to "M5 12h14 M12 5l7 7-7 7",
        "undo-2" to "M9 14 4 9l5-5 M4 9h10.5a5.5 5.5 0 0 1 5.5 5.5a5.5 5.5 0 0 1-5.5 5.5H11",
        "refresh" to "M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8 M3 3v5h5",
        "rotate-ccw" to "M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8 M3 3v5h5",
        "history" to "M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8 M3 3v5h5 M12 7v5l4 2",
        "sun" to "M16 12a4 4 0 1 1-8 0 4 4 0 0 1 8 0Z M12 2v2 M12 20v2 M4.93 4.93l1.41 1.41 M17.66 17.66l1.41 1.41 M2 12h2 M20 12h2 M6.34 17.66l-1.41 1.41 M19.07 4.93l-1.41 1.41",
        "sun-medium" to "M16 12a4 4 0 1 1-8 0 4 4 0 0 1 8 0Z M12 3v1 M12 20v1 M3 12h1 M20 12h1 M18.364 5.636l-.707.707 M6.343 17.657l-.707.707 M5.636 5.636l.707.707 M17.657 17.657l.707.707",
        "moon" to "M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9Z",
        "coffee" to "M10 2v2 M14 2v2 M16 8a1 1 0 0 1 1 1v8a4 4 0 0 1-4 4H7a4 4 0 0 1-4-4V9a1 1 0 0 1 1-1h14a4 4 0 1 1 0 8h-1 M6 2v2",
        "door-open" to "M13 4h3a2 2 0 0 1 2 2v14 M2 20h3 M13 20h9 M10 12v.01 M13 4.562v16.157a1 1 0 0 1-1.242.97L5 20V5.562a2 2 0 0 1 1.515-1.94l4-1A2 2 0 0 1 13 4.561Z",
        "fingerprint" to "M12 10a2 2 0 0 0-2 2c0 1.02-.1 2.51-.26 4 M14 13.12c0 2.38 0 6.38-1 8.88 M17.29 21.02c.12-.6.43-2.3.5-3.02 M2 12a10 10 0 0 1 18-6 M2 16h.01 M21.8 16c.2-2 .131-5.354 0-6 M5 19.5C5.5 18 6 15 6 12a6 6 0 0 1 .34-2 M8.65 22c.21-.66.45-1.32.57-2 M9 6.8a6 6 0 0 1 9 5.2v2",
        "fingerprint-pattern" to "M12 10a2 2 0 0 0-2 2c0 1.02-.1 2.51-.26 4 M14 13.12c0 2.38 0 6.38-1 8.88 M17.29 21.02c.12-.6.43-2.3.5-3.02 M2 12a10 10 0 0 1 18-6 M2 16h.01 M21.8 16c.2-2 .131-5.354 0-6 M5 19.5C5.5 18 6 15 6 12a6 6 0 0 1 .34-2 M8.65 22c.21-.66.45-1.32.57-2 M9 6.8a6 6 0 0 1 9 5.2v2",
        "utensils" to "M3 2v7c0 1.1.9 2 2 2h4a2 2 0 0 0 2-2V2 M7 2v20 M21 15V2a5 5 0 0 0-5 5v6c0 1.1.9 2 2 2h3Zm0 0v7",
        "calculator" to "M6 2h12a2 2 0 0 1 2 2v16a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2Z M8 6h8 M16 14v4 M16 10h.01 M12 10h.01 M8 10h.01 M12 14h.01 M8 14h.01 M12 18h.01 M8 18h.01",
        "info" to "M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0Z M12 16v-4 M12 8h.01",
        "alert-circle" to "M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0Z M12 8v4 M12 16h.01",
        "triangle-alert" to "M21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3 M12 9v4 M12 17h.01",
        "shield" to "M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z",
        "palette" to "M14 6.5a.5.5 0 1 1-1 0 .5.5 0 0 1 1 0Z M18 10.5a.5.5 0 1 1-1 0 .5.5 0 0 1 1 0Z M9 7.5a.5.5 0 1 1-1 0 .5.5 0 0 1 1 0Z M7 12.5a.5.5 0 1 1-1 0 .5.5 0 0 1 1 0Z M12 2C6.5 2 2 6.5 2 12s4.5 10 10 10c.926 0 1.648-.746 1.648-1.688 0-.437-.18-.835-.437-1.125-.29-.289-.438-.652-.438-1.125a1.64 1.64 0 0 1 1.668-1.668h1.996c3.051 0 5.555-2.503 5.555-5.554C21.965 6.012 17.461 2 12 2z",
        "sliders" to "M4 21v-7 M4 10V3 M12 21v-9 M12 8V3 M20 21v-5 M20 12V3 M2 14h4 M10 8h4 M18 16h4",
        "log-out" to "M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4 M16 17l5-5-5-5 M21 12H9",
        "external-link" to "M15 3h6v6 M10 14 21 3 M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6",
        "download" to "M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4 M7 10l5 5 5-5 M12 15V3",
        "upload" to "M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4 M17 8l-5-5-5 5 M12 3v12",
        "share" to "M4 12v8a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-8 M16 6l-4-4-4 4 M12 2v13",
        "star" to "M11.525 2.295a.53.53 0 0 1 .95 0l2.31 4.679a2.123 2.123 0 0 0 1.595 1.16l5.166.756a.53.53 0 0 1 .294.904l-3.736 3.638a2.123 2.123 0 0 0-.611 1.878l.882 5.14a.53.53 0 0 1-.771.56l-4.618-2.428a2.122 2.122 0 0 0-1.973 0L6.396 21.01a.53.53 0 0 1-.77-.56l.881-5.139a2.122 2.122 0 0 0-.611-1.879L2.16 9.795a.53.53 0 0 1 .294-.906l5.165-.755a2.122 2.122 0 0 0 1.597-1.16z",
        "heart" to "M19 14c1.49-1.46 3-3.21 3-5.5A5.5 5.5 0 0 0 16.5 3c-1.76 0-3 .5-4.5 2-1.5-1.5-2.74-2-4.5-2A5.5 5.5 0 0 0 2 8.5c0 2.3 1.5 4.05 3 5.5l7 7Z",
        "message-square" to "M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z",
        "plug" to "M12 22v-5 M9 8V2 M15 8V2 M18 8v5a4 4 0 0 1-4 4h-4a4 4 0 0 1-4-4V8Z",
        "unplug" to "M19 5l3-3 M2 22l3-3 M6.3 20.3a2.4 2.4 0 0 0 3.4 0L12 18l-6-6-2.3 2.3a2.4 2.4 0 0 0 0 3.4Z M7.5 13.5 10 11 M10.5 16.5 13 14 M12 6l6 6 2.3-2.3a2.4 2.4 0 0 0 0-3.4l-2.6-2.6a2.4 2.4 0 0 0-3.4 0Z",
        "square-activity" to "M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2Z M17 12h-2l-2 5-2-10-2 5H7",
        "edit" to "M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z",
        "pen-line" to "M12 20h9 M16.376 3.622a1 1 0 0 1 3.002 3.002L7.368 18.635a2 2 0 0 1-.855.506l-2.872.838a.5.5 0 0 1-.62-.62l.838-2.872a2 2 0 0 1 .506-.854z",
        "menu" to "M4 12h16 M4 6h16 M4 18h16",
        "more" to "M13 12a1 1 0 1 1-2 0 1 1 0 0 1 2 0Z M20 12a1 1 0 1 1-2 0 1 1 0 0 1 2 0Z M6 12a1 1 0 1 1-2 0 1 1 0 0 1 2 0Z",
        "ellipsis" to "M13 12a1 1 0 1 1-2 0 1 1 0 0 1 2 0Z M20 12a1 1 0 1 1-2 0 1 1 0 0 1 2 0Z M6 12a1 1 0 1 1-2 0 1 1 0 0 1 2 0Z",
        "trash" to "M3 6h18 M19 6v14c0 1-1 2-2 2H7c-1 0-2-1-2-2V6 M8 6V4c0-1 1-2 2-2h4c1 0 2 1 2 2v2 M10 11v6 M14 11v6",
        "copy" to "M10 8h10a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H10a2 2 0 0 1-2-2V10a2 2 0 0 1 2-2Z M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2",
        "send" to "M14.536 21.686a.5.5 0 0 0 .937-.024l6.5-19a.496.496 0 0 0-.635-.635l-19 6.5a.5.5 0 0 0-.024.937l7.93 3.18a2 2 0 0 1 1.112 1.11z M21.854 2.147l-10.94 10.939",
        "bookmark" to "M19 21l-7-4-7 4V5a2 2 0 0 1 2-2h10a2 2 0 0 1 2 2v16z",
        "map-pin" to "M20 10c0 4.993-5.539 10.193-7.399 11.799a1 1 0 0 1-1.202 0C9.539 20.193 4 14.993 4 10a8 8 0 0 1 16 0 M15 10a3 3 0 1 1-6 0 3 3 0 0 1 6 0Z",
        "briefcase" to "M16 20V4a2 2 0 0 0-2-2h-4a2 2 0 0 0-2 2v16 M4 6h16a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2Z",
        "flask" to "M14 2v6a2 2 0 0 0 .245.96l5.51 10.08A2 2 0 0 1 18 22H6a2 2 0 0 1-1.755-2.96l5.51-10.08A2 2 0 0 0 10 8V2 M6.453 15h11.094 M8.5 2h7",
        "flask-conical" to "M14 2v6a2 2 0 0 0 .245.96l5.51 10.08A2 2 0 0 1 18 22H6a2 2 0 0 1-1.755-2.96l5.51-10.08A2 2 0 0 0 10 8V2 M6.453 15h11.094 M8.5 2h7",
        "flame" to "M8.5 14.5A2.5 2.5 0 0 0 11 12c0-1.38-.5-2-1-3-1.072-2.143-.224-4.054 2-6 .5 2.5 2 4.9 4 6.5 2 1.6 3 3.5 3 5.5a7 7 0 1 1-14 0c0-1.153.433-2.294 1-3a2.5 2.5 0 0 0 2.5 2.5z",
        "camera" to "M14.5 4h-5L7 7H4a2 2 0 0 0-2 2v9a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2V9a2 2 0 0 0-2-2h-3l-2.5-3z M15 13a3 3 0 1 1-6 0 3 3 0 0 1 6 0Z",
        "list" to "M3 12h.01 M3 18h.01 M3 6h.01 M8 12h13 M8 18h13 M8 6h13",
        "list-todo" to "M5 5h4a1 1 0 0 1 1 1v4a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1Z M3 17l2 2 4-4 M13 6h8 M13 12h8 M13 18h8",
        "bed" to "M2 4v16 M2 8h18a2 2 0 0 1 2 2v10 M2 17h20 M6 8v9",
        "party-popper" to "M5.8 11.3 2 22l10.7-3.79 M4 3h.01 M22 8h.01 M15 2h.01 M22 20h.01 M22 2l-2.24.75a2.9 2.9 0 0 0-1.96 3.12c.1.86-.57 1.63-1.45 1.63h-.38c-.86 0-1.6.6-1.76 1.44L14 10 M22 13l-.82-.33c-.86-.34-1.82.2-1.98 1.11c-.11.7-.72 1.22-1.43 1.22H17 M11 2l.33.82c.34.86-.2 1.82-1.11 1.98-.7.11-1.22.72-1.22 1.43V7 M11 13c1.93 1.93 2.83 4.17 2 5-.83.83-3.07-.07-5-2-1.93-1.93-2.83-4.17-2-5 .83-.83 3.07.07 5 2Z",
        "flag" to "M4 15s1-1 4-1 5 2 8 2 4-1 4-1V3s-1 1-4 1-5-2-8-2-4 1-4 1z M4 22v-7",
        "cloud-off" to "M22 2 2 22 M20.39 18.39A5 5 0 0 0 18 9h-1.26A8 8 0 1 0 3 16.3 M16 16h2a5 5 0 0 0 2.39-.61",
        "circle-user" to "M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0Z M15 10a3 3 0 1 1-6 0 3 3 0 0 1 6 0Z M7 20.662V19a2 2 0 0 1 2-2h6a2 2 0 0 1 2 2v1.662",
        "calendar-range" to "M8 2v4 M16 2v4 M5 4h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2Z M3 10h18 M17 14h-6 M13 18H7 M7 14h.01 M17 18h.01",
        "bell-ring" to "M10.268 21a2 2 0 0 0 3.464 0 M22 8c0-2.3-.8-4.3-2-6 M3.262 15.326A1 1 0 0 0 4 17h16a1 1 0 0 0 .74-1.673C19.41 13.956 18 12.499 18 8A6 6 0 0 0 6 8c0 4.499-1.411 5.956-2.738 7.326 M4 2C2.8 3.7 2 5.7 2 8",
        "calendar-check" to "M8 2v4 M16 2v4 M5 4h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2Z M3 10h18 M9 16l2 2 4-4",
        "wrench" to "M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.77-3.77a6 6 0 0 1-7.94 7.94l-6.91 6.91a2.12 2.12 0 0 1-3-3l6.91-6.91a6 6 0 0 1 7.94-7.94l-3.76 3.76z",
        "refresh-ccw" to "M21 12a9 9 0 0 0-9-9 9.75 9.75 0 0 0-6.74 2.74L3 8 M3 3v5h5 M3 12a9 9 0 0 0 9 9 9.75 9.75 0 0 0 6.74-2.74L21 16 M16 16h5v5",
        "refresh-cw" to "M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8 M21 3v5h-5 M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16 M8 16H3v5",
        "bug" to "M8 2l1.88 1.88 M14.12 3.88L16 2 M9 7.13v-1a3.003 3.003 0 1 1 6 0v1 M12 20c-3.3 0-6-2.7-6-6v-3a4 4 0 0 1 4-4h4a4 4 0 0 1 4 4v3c0 3.3-2.7 6-6 6 M12 20v-9 M6.53 9C4.6 8.8 3 7.1 3 5 M6 13H2 M3 21c0-2.1 1.7-3.9 3.8-4 M20.97 5c0 2.1-1.6 3.8-3.5 4 M22 13h-4 M17.2 17c2.1.1 3.8 1.9 3.8 4",
        "sun-moon" to "M12 8a2.83 2.83 0 0 0 4 4 4 4 0 1 1-4-4 M12 2v2 M12 20v2 M4.9 4.9l1.4 1.4 M17.7 17.7l1.4 1.4 M2 12h2 M20 12h2 M6.3 17.7l-1.4 1.4 M19.1 4.9l-1.4 1.4",
        "vibrate" to "M2 8l2 2-2 2 2 2-2 2 M22 8l-2 2 2 2-2 2 2 2 M9 5h6a1 1 0 0 1 1 1v12a1 1 0 0 1-1 1H9a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1Z",
        "zoom-in" to "M19 11a8 8 0 1 1-16 0 8 8 0 0 1 16 0Z M21 21l-4.35-4.35 M11 8v6 M8 11h6",
        "sliders-horizontal" to "M21 4h-7 M10 4H3 M21 12h-9 M8 12H3 M21 20h-5 M12 20H3 M14 2v4 M8 10v4 M16 18v4",
        "github" to "M15 22v-4a4.8 4.8 0 0 0-1-3.5c3 0 6-2 6-5.5.08-1.25-.27-2.48-1-3.5.28-1.15.28-2.35 0-3.5 0 0-1 0-3 1.5-2.64-.5-5.36-.5-8 0C6 2 5 2 5 2c-.3 1.15-.3 2.35 0 3.5A5.403 5.403 0 0 0 4 9c0 3.5 3 5.5 6 5.5-.39.49-.68 1.05-.85 1.65-.17.6-.22 1.23-.15 1.85v4 M9 18c-4.51 2-5-2-7-2",
        "instagram" to "M7 2h10a5 5 0 0 1 5 5v10a5 5 0 0 1-5 5H7a5 5 0 0 1-5-5V7a5 5 0 0 1 5-5Z M16 11.37A4 4 0 1 1 12.63 8 4 4 0 0 1 16 11.37Z M17.5 6.5h.01",
        "radio" to "M4.9 19.1C1 15.2 1 8.8 4.9 4.9 M7.8 16.2c-2.3-2.3-2.3-6.1 0-8.5 M14 12a2 2 0 1 1-4 0 2 2 0 0 1 4 0Z M16.2 7.8c2.3 2.3 2.3 6.1 0 8.5 M19.1 4.9C23 8.8 23 15.1 19.1 19",
        "bell-off" to "M10.268 21a2 2 0 0 0 3.464 0 M17 17H4a1 1 0 0 1-.74-1.673C4.59 13.956 6 12.499 6 8a6 6 0 0 1 .258-1.742 M2 2l20 20 M8.668 3.01A6 6 0 0 1 18 8c0 2.687.77 4.653 1.707 6.05",
        "calendar-sync" to "M11 10v4h4 M11 14l1.535-1.605a5 5 0 0 1 8 1.5 M16 2v4 M21 18l-1.535 1.605a5 5 0 0 1-8-1.5 M21 22v-4h-4 M21 8.5V6a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h4.3 M3 10h4 M8 2v4",
        "hash" to "M4 9h16 M4 15h16 M10 3L8 21 M16 3l-2 18",
        "award" to "M15.477 12.89l1.515 8.526a.5.5 0 0 1-.81.47l-3.58-2.687a1 1 0 0 0-1.197 0l-3.586 2.686a.5.5 0 0 1-.81-.469l1.514-8.526 M18 8a6 6 0 1 1-12 0 6 6 0 0 1 12 0Z",
        "at-sign" to "M16 12a4 4 0 1 1-8 0 4 4 0 0 1 8 0Z M16 8v5a3 3 0 0 0 6 0v-1a10 10 0 1 0-4 8",
        "inbox" to "M22 12h-6l-2 3h-4l-2-3H2 M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z",
        "rotate-cw" to "M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8 M21 3v5h-5",
    )

    internal val builtinLucideSvgPathsForTest: Map<String, String> get() = BUILTIN_LUCIDE_SVG_PATHS

    private val BUILTIN_LUCIDE_COMMANDS: Map<String, List<SvgPathCommand>> by lazy {
        BUILTIN_LUCIDE_SVG_PATHS.mapValues { (_, d) -> parseSvgPathCommands(d) }
    }

    private val KNOWN_NAMES: Set<String> = setOf(
        "home", "calendar", "calendar-days", "calendar-clock", "calendar-minus", "calendar-off",
        "calendar-range", "calendar-check", "calendar-sync",
        "clock", "book-open", "book-open-text", "bar-chart", "chart-column", "columns-3",
        "graduation-cap", "users", "user", "user-check", "circle-user", "layout-grid",
        "bell", "bell-ring", "bell-off", "settings", "wrench",
        "search", "zoom-in", "filter", "sparkles", "file-text", "files", "folder", "globe",
        "mail", "phone", "lock", "eye", "eye-off", "check", "x", "plus", "minus",
        "chevron-left", "chevron-right", "chevron-down", "chevron-up", "arrow-left", "arrow-right",
        "undo-2", "refresh", "refresh-ccw", "refresh-cw", "rotate-ccw",
        "sun", "sun-medium", "sun-moon", "moon", "coffee", "door-open", "fingerprint",
        "fingerprint-pattern", "utensils", "calculator", "history", "info", "alert-circle",
        "triangle-alert", "bug", "shield", "palette", "sliders", "sliders-horizontal", "vibrate",
        "log-out", "external-link", "download", "upload", "share", "star", "heart",
        "message-square", "plug", "unplug", "square-activity", "radio", "github", "instagram",
        "edit", "pen-line", "menu", "more", "ellipsis", "trash", "copy", "send", "bookmark",
        "map-pin", "briefcase", "flask", "flask-conical", "flame", "camera", "list", "list-todo",
        "bed", "party-popper", "flag", "cloud-off", "hash", "award", "at-sign", "inbox", "rotate-cw",
    )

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
        rect: RectF = RectF(),
    ) {
        if (sizePx <= 0f) return
        val key = canonicalName(name)
        val scale = sizePx / 24f
        val ox = cx - sizePx * 0.5f
        val oy = cy - sizePx * 0.5f
        fun px(v: Float) = ox + v * scale
        fun py(v: Float) = oy + v * scale

        val strokeW = (2.0f * scale).coerceAtLeast(1.4f)
        paint.color = color
        paint.strokeWidth = strokeW
        paint.strokeCap = Paint.Cap.ROUND
        paint.strokeJoin = Paint.Join.ROUND
        paint.style = Paint.Style.STROKE
        path.reset()

        fun strokePath() {
            paint.style = Paint.Style.STROKE
            canvas.drawPath(path, paint)
        }

        fun fillOrStroke(fillAlpha: Float = 0.22f) {
            if (filled) {
                paint.style = Paint.Style.FILL
                paint.color = argbWithAlpha(color, fillAlpha)
                canvas.drawPath(path, paint)
                paint.color = color
            }
            paint.style = Paint.Style.STROKE
            canvas.drawPath(path, paint)
        }

        fun solidIfFilled() {
            paint.style = if (filled) Paint.Style.FILL_AND_STROKE else Paint.Style.STROKE
            canvas.drawPath(path, paint)
            paint.style = Paint.Style.STROKE
        }

        // Custom app-registered SVG vector icons take precedence over built-ins.
        customIcons[key]?.let { custom ->
            val cmds = if (filled && custom.filledCommands != null) custom.filledCommands else custom.commands
            val s = sizePx / custom.viewBoxSize
            path.reset()
            for (cmd in cmds) {
                when (cmd) {
                    is SvgPathCommand.MoveTo -> path.moveTo(ox + cmd.x * s, oy + cmd.y * s)
                    is SvgPathCommand.LineTo -> path.lineTo(ox + cmd.x * s, oy + cmd.y * s)
                    is SvgPathCommand.QuadTo -> path.quadTo(
                        ox + cmd.cx * s, oy + cmd.cy * s, ox + cmd.x * s, oy + cmd.y * s,
                    )
                    is SvgPathCommand.CubicTo -> path.cubicTo(
                        ox + cmd.cx1 * s, oy + cmd.cy1 * s,
                        ox + cmd.cx2 * s, oy + cmd.cy2 * s,
                        ox + cmd.x * s, oy + cmd.y * s,
                    )
                    SvgPathCommand.Close -> path.close()
                }
            }
            if (custom.fillOnly) {
                paint.style = Paint.Style.FILL
                canvas.drawPath(path, paint)
                paint.style = Paint.Style.STROKE
            } else {
                solidIfFilled()
            }
            return
        }

        // Exact Lucide 24x24 SVG-backed built-in icons (used verbatim for all outline icons;
        // compound filled tab silhouettes fall through only when `filled == true` and key is in
        // `FILLED_VARIANT_NAMES`).
        val useVerbatimLucide = !filled || key !in FILLED_VARIANT_NAMES
        if (useVerbatimLucide) {
            BUILTIN_LUCIDE_COMMANDS[key]?.let { cmds ->
                val s = sizePx / 24f
                path.reset()
                for (cmd in cmds) {
                    when (cmd) {
                        is SvgPathCommand.MoveTo -> path.moveTo(ox + cmd.x * s, oy + cmd.y * s)
                        is SvgPathCommand.LineTo -> path.lineTo(ox + cmd.x * s, oy + cmd.y * s)
                        is SvgPathCommand.QuadTo -> path.quadTo(
                            ox + cmd.cx * s, oy + cmd.cy * s, ox + cmd.x * s, oy + cmd.y * s,
                        )
                        is SvgPathCommand.CubicTo -> path.cubicTo(
                            ox + cmd.cx1 * s, oy + cmd.cy1 * s,
                            ox + cmd.cx2 * s, oy + cmd.cy2 * s,
                            ox + cmd.x * s, oy + cmd.y * s,
                        )
                        SvgPathCommand.Close -> path.close()
                    }
                }
                paint.style = Paint.Style.STROKE
                canvas.drawPath(path, paint)
                return
            }
        }

        when (key) {
            "home" -> {
                path.moveTo(px(3f), py(10.5f))
                path.lineTo(px(12f), py(3f))
                path.lineTo(px(21f), py(10.5f))
                path.lineTo(px(21f), py(20f))
                path.lineTo(px(15f), py(20f))
                path.lineTo(px(15f), py(14f))
                path.lineTo(px(9f), py(14f))
                path.lineTo(px(9f), py(20f))
                path.lineTo(px(3f), py(20f))
                path.close()
                solidIfFilled()
            }
            "calendar", "calendar-days" -> {
                if (filled) {
                    // Solid filled top header bar + sturdy outer frame + bold day tiles for crisp active tabs.
                    rect.set(px(3f), py(5f), px(21f), py(10.2f))
                    paint.style = Paint.Style.FILL
                    canvas.drawRoundRect(rect, 2.2f * scale, 2.2f * scale, paint)
                    rect.set(px(3f), py(5f), px(21f), py(21f))
                    paint.style = Paint.Style.FILL
                    paint.color = argbWithAlpha(color, 0.24f)
                    canvas.drawRoundRect(rect, 2.5f * scale, 2.5f * scale, paint)
                    paint.color = color
                    paint.style = Paint.Style.STROKE
                    paint.strokeWidth = strokeW * 1.15f
                    canvas.drawRoundRect(rect, 2.5f * scale, 2.5f * scale, paint)
                    path.moveTo(px(8f), py(2.8f)); path.lineTo(px(8f), py(6.5f))
                    path.moveTo(px(16f), py(2.8f)); path.lineTo(px(16f), py(6.5f))
                    strokePath()
                    paint.strokeWidth = strokeW
                    if (key == "calendar-days") {
                        paint.style = Paint.Style.FILL
                        val half = 1.4f * scale
                        val rr = 0.65f * scale
                        for (row in floatArrayOf(13.4f, 17.4f)) {
                            for (col in floatArrayOf(7.4f, 12f, 16.6f)) {
                                rect.set(px(col) - half, py(row) - half, px(col) + half, py(row) + half)
                                canvas.drawRoundRect(rect, rr, rr, paint)
                            }
                        }
                    }
                } else {
                    rect.set(px(3f), py(5f), px(21f), py(21f))
                    paint.style = Paint.Style.STROKE
                    canvas.drawRoundRect(rect, 2.5f * scale, 2.5f * scale, paint)
                    path.moveTo(px(3f), py(10f)); path.lineTo(px(21f), py(10f))
                    path.moveTo(px(8f), py(3f)); path.lineTo(px(8f), py(6.5f))
                    path.moveTo(px(16f), py(3f)); path.lineTo(px(16f), py(6.5f))
                    strokePath()
                    if (key == "calendar-days") {
                        paint.style = Paint.Style.FILL
                        val r = 1.15f * scale
                        for (row in floatArrayOf(13.5f, 17.5f)) {
                            for (col in floatArrayOf(7.5f, 12f, 16.5f)) {
                                canvas.drawCircle(px(col), py(row), r, paint)
                            }
                        }
                    }
                }
            }
            "calendar-clock" -> {
                if (filled) {
                    // Solid filled top header bar + subtle tinted calendar frame + crisp clock badge.
                    rect.set(px(3f), py(4.5f), px(19.5f), py(9.5f))
                    paint.style = Paint.Style.FILL
                    canvas.drawRoundRect(rect, 2f * scale, 2f * scale, paint)
                    path.moveTo(px(10.5f), py(19.5f))
                    path.lineTo(px(5f), py(19.5f))
                    path.quadTo(px(3f), py(19.5f), px(3f), py(17.5f))
                    path.lineTo(px(3f), py(6.5f))
                    path.quadTo(px(3f), py(4.5f), px(5f), py(4.5f))
                    path.lineTo(px(17.5f), py(4.5f))
                    path.quadTo(px(19.5f), py(4.5f), px(19.5f), py(6.5f))
                    path.lineTo(px(19.5f), py(10.5f))
                    paint.strokeWidth = strokeW * 1.15f
                    strokePath()
                    path.reset()
                    path.moveTo(px(7.5f), py(2.6f)); path.lineTo(px(7.5f), py(6f))
                    path.moveTo(px(15f), py(2.6f)); path.lineTo(px(15f), py(6f))
                    strokePath()
                    paint.style = Paint.Style.FILL
                    paint.color = argbWithAlpha(color, 0.28f)
                    canvas.drawCircle(px(16.5f), py(16.5f), 4.6f * scale, paint)
                    paint.color = color
                    paint.style = Paint.Style.STROKE
                    canvas.drawCircle(px(16.5f), py(16.5f), 4.6f * scale, paint)
                    path.reset()
                    path.moveTo(px(16.5f), py(14.1f))
                    path.lineTo(px(16.5f), py(16.5f))
                    path.lineTo(px(18.3f), py(17.5f))
                    strokePath()
                    paint.strokeWidth = strokeW
                } else {
                    path.moveTo(px(10.5f), py(19.5f))
                    path.lineTo(px(5f), py(19.5f))
                    path.quadTo(px(3f), py(19.5f), px(3f), py(17.5f))
                    path.lineTo(px(3f), py(6.5f))
                    path.quadTo(px(3f), py(4.5f), px(5f), py(4.5f))
                    path.lineTo(px(17.5f), py(4.5f))
                    path.quadTo(px(19.5f), py(4.5f), px(19.5f), py(6.5f))
                    path.lineTo(px(19.5f), py(10.5f))
                    path.moveTo(px(3f), py(9.5f)); path.lineTo(px(19.5f), py(9.5f))
                    path.moveTo(px(7.5f), py(2.8f)); path.lineTo(px(7.5f), py(6f))
                    path.moveTo(px(15f), py(2.8f)); path.lineTo(px(15f), py(6f))
                    strokePath()
                    paint.style = Paint.Style.STROKE
                    canvas.drawCircle(px(16.5f), py(16.5f), 4.5f * scale, paint)
                    path.reset()
                    path.moveTo(px(16.5f), py(14.3f))
                    path.lineTo(px(16.5f), py(16.5f))
                    path.lineTo(px(18.2f), py(17.5f))
                    strokePath()
                }
            }
            "clock" -> {
                if (filled) {
                    paint.style = Paint.Style.FILL
                    paint.color = argbWithAlpha(color, 0.22f)
                    canvas.drawCircle(px(12f), py(12f), 9f * scale, paint)
                    paint.color = color
                }
                paint.style = Paint.Style.STROKE
                canvas.drawCircle(px(12f), py(12f), 9f * scale, paint)
                path.moveTo(px(12f), py(7f))
                path.lineTo(px(12f), py(12f))
                path.lineTo(px(15.5f), py(14f))
                strokePath()
            }
            "book-open" -> {
                if (filled) {
                    // Solid two-page silhouette with a clean spine gap down the center.
                    path.moveTo(px(2.2f), py(5.2f))
                    path.lineTo(px(8.5f), py(5.2f))
                    path.quadTo(px(11.1f), py(5.2f), px(11.1f), py(8.2f))
                    path.lineTo(px(11.1f), py(19.2f))
                    path.quadTo(px(10.6f), py(17.6f), px(8.4f), py(17.6f))
                    path.lineTo(px(2.2f), py(17.6f))
                    path.close()
                    paint.style = Paint.Style.FILL
                    canvas.drawPath(path, paint)
                    path.reset()
                    path.moveTo(px(21.8f), py(5.2f))
                    path.lineTo(px(15.5f), py(5.2f))
                    path.quadTo(px(12.9f), py(5.2f), px(12.9f), py(8.2f))
                    path.lineTo(px(12.9f), py(19.2f))
                    path.quadTo(px(13.4f), py(17.6f), px(15.6f), py(17.6f))
                    path.lineTo(px(21.8f), py(17.6f))
                    path.close()
                    canvas.drawPath(path, paint)
                    paint.style = Paint.Style.STROKE
                } else {
                    path.moveTo(px(2f), py(5.5f))
                    path.lineTo(px(9f), py(5.5f))
                    path.quadTo(px(12f), py(5.5f), px(12f), py(8.5f))
                    path.lineTo(px(12f), py(19.5f))
                    path.quadTo(px(12f), py(17.5f), px(9f), py(17.5f))
                    path.lineTo(px(2f), py(17.5f))
                    path.close()
                    strokePath()
                    path.reset()
                    path.moveTo(px(22f), py(5.5f))
                    path.lineTo(px(15f), py(5.5f))
                    path.quadTo(px(12f), py(5.5f), px(12f), py(8.5f))
                    path.lineTo(px(12f), py(19.5f))
                    path.quadTo(px(12f), py(17.5f), px(15f), py(17.5f))
                    path.lineTo(px(22f), py(17.5f))
                    path.close()
                    strokePath()
                }
            }
            "chart-column" -> {
                path.moveTo(px(3.5f), py(4f))
                path.lineTo(px(3.5f), py(19.5f))
                path.lineTo(px(20.5f), py(19.5f))
                strokePath()
                if (filled) {
                    paint.style = Paint.Style.FILL
                    val r = 0.9f * scale
                    val bars = arrayOf(
                        floatArrayOf(6.8f, 12.2f, 9.8f, 17.2f),
                        floatArrayOf(11.6f, 6.2f, 14.6f, 17.2f),
                        floatArrayOf(16.4f, 9.6f, 19.4f, 17.2f),
                    )
                    for (b in bars) {
                        rect.set(px(b[0]), py(b[1]), px(b[2]), py(b[3]))
                        canvas.drawRoundRect(rect, r, r, paint)
                    }
                    paint.style = Paint.Style.STROKE
                } else {
                    path.reset()
                    path.moveTo(px(8.5f), py(16.5f)); path.lineTo(px(8.5f), py(12.5f))
                    path.moveTo(px(13.5f), py(16.5f)); path.lineTo(px(13.5f), py(6.5f))
                    path.moveTo(px(18.5f), py(16.5f)); path.lineTo(px(18.5f), py(10f))
                    strokePath()
                }
            }
            "columns-3" -> {
                if (filled) {
                    paint.style = Paint.Style.FILL
                    val r = 1.4f * scale
                    val cols = arrayOf(
                        floatArrayOf(3.2f, 4f, 8f, 20f),
                        floatArrayOf(9.6f, 4f, 14.4f, 20f),
                        floatArrayOf(16f, 4f, 20.8f, 20f),
                    )
                    for (c in cols) {
                        rect.set(px(c[0]), py(c[1]), px(c[2]), py(c[3]))
                        canvas.drawRoundRect(rect, r, r, paint)
                    }
                    paint.style = Paint.Style.STROKE
                } else {
                    rect.set(px(3.5f), py(4f), px(20.5f), py(20f))
                    paint.style = Paint.Style.STROKE
                    canvas.drawRoundRect(rect, 2.2f * scale, 2.2f * scale, paint)
                    path.moveTo(px(9.17f), py(4f)); path.lineTo(px(9.17f), py(20f))
                    path.moveTo(px(14.83f), py(4f)); path.lineTo(px(14.83f), py(20f))
                    strokePath()
                }
            }
            "bar-chart" -> {
                val r = 1f * scale
                val bars = arrayOf(
                    floatArrayOf(4f, 13f, 8f, 20f),
                    floatArrayOf(10f, 5f, 14f, 20f),
                    floatArrayOf(16f, 9f, 20f, 20f),
                )
                for (b in bars) {
                    rect.set(px(b[0]), py(b[1]), px(b[2]), py(b[3]))
                    if (filled) {
                        paint.style = Paint.Style.FILL
                        canvas.drawRoundRect(rect, r, r, paint)
                    } else {
                        paint.style = Paint.Style.STROKE
                        canvas.drawRoundRect(rect, r, r, paint)
                    }
                }
            }
            "graduation-cap" -> {
                path.moveTo(px(2f), py(10f))
                path.lineTo(px(12f), py(5f))
                path.lineTo(px(22f), py(10f))
                path.lineTo(px(12f), py(15f))
                path.close()
                solidIfFilled()
                path.reset()
                path.moveTo(px(6f), py(12.2f))
                path.lineTo(px(6f), py(17f))
                path.quadTo(px(12f), py(20.5f), px(18f), py(17f))
                path.lineTo(px(18f), py(12.2f))
                path.moveTo(px(21f), py(10.5f))
                path.lineTo(px(21f), py(16.5f))
                strokePath()
            }
            "user", "user-check", "users" -> {
                val headX = if (key == "user") 12f else 9.5f
                if (filled) {
                    paint.style = Paint.Style.FILL
                    canvas.drawCircle(px(headX), py(7.5f), 3.7f * scale, paint)
                } else {
                    paint.style = Paint.Style.STROKE
                    canvas.drawCircle(px(headX), py(7.5f), 3.6f * scale, paint)
                }
                path.moveTo(px(headX - 6.2f), py(20f))
                path.quadTo(px(headX - 6.2f), py(13.8f), px(headX), py(13.8f))
                path.quadTo(px(headX + 6.2f), py(13.8f), px(headX + 6.2f), py(20f))
                if (filled) {
                    path.close()
                    paint.style = Paint.Style.FILL
                    canvas.drawPath(path, paint)
                } else {
                    strokePath()
                }
                if (key == "users") {
                    path.reset()
                    paint.style = Paint.Style.STROKE
                    canvas.drawCircle(px(16.5f), py(8.5f), 2.6f * scale, paint)
                    path.moveTo(px(16.5f), py(14.5f))
                    path.quadTo(px(21f), py(14.8f), px(21f), py(20f))
                    strokePath()
                } else if (key == "user-check") {
                    path.reset()
                    paint.strokeWidth = if (filled) strokeW * 1.25f else strokeW
                    path.moveTo(px(15.6f), py(11.5f))
                    path.lineTo(px(17.8f), py(13.7f))
                    path.lineTo(px(21.6f), py(9.2f))
                    strokePath()
                    paint.strokeWidth = strokeW
                }
            }
            "layout-grid" -> {
                val r = (if (filled) 2.0f else 1.5f) * scale
                val cells = if (filled) {
                    arrayOf(
                        floatArrayOf(3f, 3f, 10.7f, 10.7f),
                        floatArrayOf(13.3f, 3f, 21f, 10.7f),
                        floatArrayOf(3f, 13.3f, 10.7f, 21f),
                        floatArrayOf(13.3f, 13.3f, 21f, 21f),
                    )
                } else {
                    arrayOf(
                        floatArrayOf(3.5f, 3.5f, 10.5f, 10.5f),
                        floatArrayOf(13.5f, 3.5f, 20.5f, 10.5f),
                        floatArrayOf(3.5f, 13.5f, 10.5f, 20.5f),
                        floatArrayOf(13.5f, 13.5f, 20.5f, 20.5f),
                    )
                }
                paint.style = if (filled) Paint.Style.FILL else Paint.Style.STROKE
                for (c in cells) {
                    rect.set(px(c[0]), py(c[1]), px(c[2]), py(c[3]))
                    canvas.drawRoundRect(rect, r, r, paint)
                }
            }
            "bell" -> {
                path.moveTo(px(6f), py(10f))
                path.quadTo(px(6f), py(4f), px(12f), py(4f))
                path.quadTo(px(18f), py(4f), px(18f), py(10f))
                path.lineTo(px(19.5f), py(16.5f))
                path.lineTo(px(4.5f), py(16.5f))
                path.close()
                solidIfFilled()
                path.reset()
                path.moveTo(px(9.5f), py(19.5f))
                path.quadTo(px(12f), py(21.5f), px(14.5f), py(19.5f))
                strokePath()
            }
            "settings" -> {
                canvas.drawCircle(px(12f), py(12f), 3.2f * scale, paint)
                for (i in 0 until 8) {
                    val a = i * PI / 4.0
                    val x1 = 12f + 6.4f * cos(a).toFloat()
                    val y1 = 12f + 6.4f * sin(a).toFloat()
                    val x2 = 12f + 9.2f * cos(a).toFloat()
                    val y2 = 12f + 9.2f * sin(a).toFloat()
                    path.moveTo(px(x1), py(y1))
                    path.lineTo(px(x2), py(y2))
                }
                strokePath()
                paint.style = Paint.Style.STROKE
                canvas.drawCircle(px(12f), py(12f), 6.5f * scale, paint)
            }
            "search" -> {
                canvas.drawCircle(px(10.5f), py(10.5f), 6.5f * scale, paint)
                path.moveTo(px(15.5f), py(15.5f))
                path.lineTo(px(20.5f), py(20.5f))
                strokePath()
            }
            "filter" -> {
                path.moveTo(px(3f), py(5f))
                path.lineTo(px(21f), py(5f))
                path.lineTo(px(14f), py(13f))
                path.lineTo(px(14f), py(19f))
                path.lineTo(px(10f), py(21f))
                path.lineTo(px(10f), py(13f))
                path.close()
                solidIfFilled()
            }
            "sparkles" -> {
                path.moveTo(px(12f), py(3f))
                path.quadTo(px(12.5f), py(11.5f), px(21f), py(12f))
                path.quadTo(px(12.5f), py(12.5f), px(12f), py(21f))
                path.quadTo(px(11.5f), py(12.5f), px(3f), py(12f))
                path.quadTo(px(11.5f), py(11.5f), px(12f), py(3f))
                path.close()
                solidIfFilled()
            }
            "file-text" -> {
                path.moveTo(px(6f), py(3f))
                path.lineTo(px(14.5f), py(3f))
                path.lineTo(px(19f), py(7.5f))
                path.lineTo(px(19f), py(21f))
                path.lineTo(px(6f), py(21f))
                path.close()
                fillOrStroke(0.2f)
                path.reset()
                path.moveTo(px(9f), py(11.5f)); path.lineTo(px(16f), py(11.5f))
                path.moveTo(px(9f), py(15.5f)); path.lineTo(px(16f), py(15.5f))
                strokePath()
            }
            "files" -> {
                // Back overlapping sheet (top-left).
                path.moveTo(px(8.5f), py(18f))
                path.lineTo(px(5.5f), py(18f))
                path.quadTo(px(4f), py(18f), px(4f), py(16.5f))
                path.lineTo(px(4f), py(4.5f))
                path.quadTo(px(4f), py(3f), px(5.5f), py(3f))
                path.lineTo(px(12.5f), py(3f))
                path.lineTo(px(15.5f), py(6f))
                strokePath()
                // Front overlapping sheet (bottom-right).
                path.reset()
                path.moveTo(px(9f), py(6.5f))
                path.lineTo(px(15.5f), py(6.5f))
                path.lineTo(px(19.5f), py(10.5f))
                path.lineTo(px(19.5f), py(19.5f))
                path.quadTo(px(19.5f), py(21f), px(18f), py(21f))
                path.lineTo(px(10.5f), py(21f))
                path.quadTo(px(9f), py(21f), px(9f), py(19.5f))
                path.close()
                if (filled) {
                    solidIfFilled()
                } else {
                    strokePath()
                    path.reset()
                    path.moveTo(px(15f), py(6.5f)); path.lineTo(px(15f), py(10.5f)); path.lineTo(px(19.5f), py(10.5f))
                    strokePath()
                }
            }
            "folder" -> {
                path.moveTo(px(3f), py(6f))
                path.lineTo(px(9.5f), py(6f))
                path.lineTo(px(11.5f), py(8.5f))
                path.lineTo(px(21f), py(8.5f))
                path.lineTo(px(21f), py(19f))
                path.lineTo(px(3f), py(19f))
                path.close()
                solidIfFilled()
            }
            "globe" -> {
                canvas.drawCircle(px(12f), py(12f), 9f * scale, paint)
                rect.set(px(8f), py(3f), px(16f), py(21f))
                canvas.drawOval(rect, paint)
                path.moveTo(px(3.5f), py(12f)); path.lineTo(px(20.5f), py(12f))
                strokePath()
            }
            "mail" -> {
                rect.set(px(3f), py(5.5f), px(21f), py(18.5f))
                if (filled) {
                    paint.style = Paint.Style.FILL
                    paint.color = argbWithAlpha(color, 0.22f)
                    canvas.drawRoundRect(rect, 2f * scale, 2f * scale, paint)
                    paint.color = color
                }
                paint.style = Paint.Style.STROKE
                canvas.drawRoundRect(rect, 2f * scale, 2f * scale, paint)
                path.moveTo(px(3.5f), py(6.5f))
                path.lineTo(px(12f), py(13f))
                path.lineTo(px(20.5f), py(6.5f))
                strokePath()
            }
            "phone" -> {
                path.moveTo(px(6.5f), py(4f))
                path.lineTo(px(9.5f), py(4f))
                path.lineTo(px(11f), py(8.5f))
                path.lineTo(px(8.5f), py(10.5f))
                path.quadTo(px(10.5f), py(14f), px(13.5f), py(15.5f))
                path.lineTo(px(15.5f), py(13f))
                path.lineTo(px(20f), py(14.5f))
                path.lineTo(px(20f), py(17.5f))
                path.quadTo(px(20f), py(20f), px(17.5f), py(20f))
                path.quadTo(px(7f), py(19f), px(4f), py(6.5f))
                path.quadTo(px(4f), py(4f), px(6.5f), py(4f))
                path.close()
                solidIfFilled()
            }
            "lock" -> {
                rect.set(px(5f), py(11f), px(19f), py(20.5f))
                if (filled) {
                    paint.style = Paint.Style.FILL
                    canvas.drawRoundRect(rect, 2.2f * scale, 2.2f * scale, paint)
                } else {
                    canvas.drawRoundRect(rect, 2.2f * scale, 2.2f * scale, paint)
                }
                path.moveTo(px(8f), py(11f))
                path.lineTo(px(8f), py(8f))
                path.quadTo(px(8f), py(4f), px(12f), py(4f))
                path.quadTo(px(16f), py(4f), px(16f), py(8f))
                path.lineTo(px(16f), py(11f))
                strokePath()
            }
            "eye", "eye-off" -> {
                path.moveTo(px(2.5f), py(12f))
                path.quadTo(px(12f), py(4.5f), px(21.5f), py(12f))
                path.quadTo(px(12f), py(19.5f), px(2.5f), py(12f))
                strokePath()
                paint.style = if (filled) Paint.Style.FILL else Paint.Style.STROKE
                canvas.drawCircle(px(12f), py(12f), 2.8f * scale, paint)
                if (key == "eye-off") {
                    path.reset()
                    path.moveTo(px(3.5f), py(3.5f)); path.lineTo(px(20.5f), py(20.5f))
                    strokePath()
                }
            }
            "check" -> {
                path.moveTo(px(4.5f), py(12.5f))
                path.lineTo(px(9.5f), py(17.5f))
                path.lineTo(px(19.5f), py(6.5f))
                strokePath()
            }
            "x" -> {
                path.moveTo(px(6f), py(6f)); path.lineTo(px(18f), py(18f))
                path.moveTo(px(18f), py(6f)); path.lineTo(px(6f), py(18f))
                strokePath()
            }
            "plus" -> {
                path.moveTo(px(5f), py(12f)); path.lineTo(px(19f), py(12f))
                path.moveTo(px(12f), py(5f)); path.lineTo(px(12f), py(19f))
                strokePath()
            }
            "minus" -> {
                path.moveTo(px(5f), py(12f)); path.lineTo(px(19f), py(12f))
                strokePath()
            }
            "chevron-right" -> {
                path.moveTo(px(9f), py(5.5f))
                path.lineTo(px(15.5f), py(12f))
                path.lineTo(px(9f), py(18.5f))
                strokePath()
            }
            "chevron-down" -> {
                path.moveTo(px(5.5f), py(9f))
                path.lineTo(px(12f), py(15.5f))
                path.lineTo(px(18.5f), py(9f))
                strokePath()
            }
            "chevron-up" -> {
                path.moveTo(px(5.5f), py(15f))
                path.lineTo(px(12f), py(8.5f))
                path.lineTo(px(18.5f), py(15f))
                strokePath()
            }
            "arrow-left" -> {
                path.moveTo(px(19f), py(12f)); path.lineTo(px(5f), py(12f))
                path.moveTo(px(11f), py(6f)); path.lineTo(px(5f), py(12f)); path.lineTo(px(11f), py(18f))
                strokePath()
            }
            "arrow-right" -> {
                path.moveTo(px(5f), py(12f)); path.lineTo(px(19f), py(12f))
                path.moveTo(px(13f), py(6f)); path.lineTo(px(19f), py(12f)); path.lineTo(px(13f), py(18f))
                strokePath()
            }
            "undo-2" -> {
                path.moveTo(px(9f), py(14f))
                path.lineTo(px(4f), py(9f))
                path.lineTo(px(9f), py(4f))
                path.moveTo(px(4f), py(9f))
                path.lineTo(px(14.5f), py(9f))
                rect.set(px(9f), py(9f), px(20f), py(20f))
                path.arcTo(rect, -90f, 180f, false)
                path.lineTo(px(11f), py(20f))
                strokePath()
            }
            "refresh", "rotate-ccw", "history" -> {
                rect.set(px(4f), py(4f), px(20f), py(20f))
                if (key == "refresh") {
                    canvas.drawArc(rect, -60f, 290f, false, paint)
                    path.moveTo(px(16f), py(4f)); path.lineTo(px(20f), py(5f)); path.lineTo(px(19f), py(9f))
                } else {
                    canvas.drawArc(rect, -140f, 300f, false, paint)
                    path.moveTo(px(4f), py(9f)); path.lineTo(px(5f), py(4.5f)); path.lineTo(px(9.5f), py(5.5f))
                    if (key == "history") {
                        path.moveTo(px(12f), py(8f)); path.lineTo(px(12f), py(12f)); path.lineTo(px(15f), py(14f))
                    }
                }
                strokePath()
            }
            "sun" -> {
                paint.style = if (filled) Paint.Style.FILL else Paint.Style.STROKE
                canvas.drawCircle(px(12f), py(12f), 4.2f * scale, paint)
                for (i in 0 until 8) {
                    val a = i * PI / 4.0
                    path.moveTo(px(12f + 7.2f * cos(a).toFloat()), py(12f + 7.2f * sin(a).toFloat()))
                    path.lineTo(px(12f + 9.5f * cos(a).toFloat()), py(12f + 9.5f * sin(a).toFloat()))
                }
                strokePath()
            }
            "moon" -> {
                path.moveTo(px(19.5f), py(14.5f))
                path.quadTo(px(11f), py(16f), px(9.5f), py(4.5f))
                path.quadTo(px(4f), py(6.5f), px(4.5f), py(13.5f))
                path.quadTo(px(5.5f), py(20.5f), px(13f), py(20f))
                path.quadTo(px(17.5f), py(19.5f), px(19.5f), py(14.5f))
                path.close()
                solidIfFilled()
            }
            "coffee" -> {
                rect.set(px(4f), py(9f), px(16.5f), py(19f))
                if (filled) {
                    paint.style = Paint.Style.FILL
                    paint.color = argbWithAlpha(color, 0.24f)
                    canvas.drawRoundRect(rect, 3f * scale, 3f * scale, paint)
                    paint.color = color
                }
                paint.style = Paint.Style.STROKE
                canvas.drawRoundRect(rect, 3f * scale, 3f * scale, paint)
                path.moveTo(px(16.5f), py(10.5f))
                path.quadTo(px(21f), py(10.5f), px(21f), py(13.5f))
                path.quadTo(px(21f), py(16f), px(16.5f), py(16f))
                path.moveTo(px(8f), py(5f)); path.lineTo(px(8f), py(7f))
                path.moveTo(px(12.5f), py(5f)); path.lineTo(px(12.5f), py(7f))
                strokePath()
            }
            "door-open" -> {
                path.moveTo(px(5f), py(20f)); path.lineTo(px(5f), py(4f)); path.lineTo(px(14f), py(4f)); path.lineTo(px(14f), py(20f))
                path.moveTo(px(14f), py(6f)); path.lineTo(px(19f), py(6f)); path.lineTo(px(19f), py(20f))
                path.moveTo(px(3f), py(20f)); path.lineTo(px(21f), py(20f))
                strokePath()
                paint.style = Paint.Style.FILL
                canvas.drawCircle(px(11f), py(12.5f), 1.1f * scale, paint)
            }
            "fingerprint", "fingerprint-pattern" -> {
                // 5 concentric fingerprint ridges matching Lucide's biometric silhouette.
                paint.style = Paint.Style.STROKE
                // Ridge 1: outermost top-left to right arch.
                rect.set(px(3.2f), py(3.2f), px(20.8f), py(20.8f))
                canvas.drawArc(rect, -162f, 152f, false, paint)
                // Ridge 2: outer-mid arch wrapping down the right.
                rect.set(px(5.4f), py(5.4f), px(18.6f), py(18.6f))
                canvas.drawArc(rect, -172f, 212f, false, paint)
                // Ridge 3: middle ridge arching over the core and trailing down.
                rect.set(px(7.6f), py(7.6f), px(16.4f), py(16.4f))
                canvas.drawArc(rect, -168f, 250f, false, paint)
                // Ridge 4: inner ridge.
                rect.set(px(9.8f), py(9.8f), px(14.2f), py(14.2f))
                canvas.drawArc(rect, -155f, 240f, false, paint)
                // Ridge 5: lower-left & center whorl tails.
                path.moveTo(px(12f), py(12f))
                path.quadTo(px(12f), py(16.2f), px(10.6f), py(19.5f))
                path.moveTo(px(6.8f), py(14.2f))
                path.quadTo(px(7.4f), py(17.4f), px(6f), py(19.8f))
                path.moveTo(px(15.8f), py(15.4f))
                path.quadTo(px(15.2f), py(18.2f), px(14f), py(20.4f))
                strokePath()
            }
            "utensils" -> {
                path.moveTo(px(7f), py(3.5f)); path.lineTo(px(7f), py(20.5f))
                path.moveTo(px(5f), py(3.5f)); path.lineTo(px(5f), py(9.5f)); path.lineTo(px(9f), py(9.5f)); path.lineTo(px(9f), py(3.5f))
                path.moveTo(px(16.5f), py(3.5f)); path.lineTo(px(16.5f), py(20.5f))
                path.moveTo(px(16.5f), py(3.5f)); path.quadTo(px(19.5f), py(6f), px(19.5f), py(12f)); path.lineTo(px(16.5f), py(12f))
                strokePath()
            }
            "calculator" -> {
                rect.set(px(5f), py(3f), px(19f), py(21f))
                canvas.drawRoundRect(rect, 2f * scale, 2f * scale, paint)
                path.moveTo(px(8f), py(7f)); path.lineTo(px(16f), py(7f))
                strokePath()
                paint.style = Paint.Style.FILL
                val r = 1.1f * scale
                for (row in floatArrayOf(11.5f, 15f, 18f)) {
                    for (col in floatArrayOf(8.5f, 12f, 15.5f)) {
                        canvas.drawCircle(px(col), py(row), r, paint)
                    }
                }
            }
            "info", "alert-circle" -> {
                canvas.drawCircle(px(12f), py(12f), 9f * scale, paint)
                if (key == "info") {
                    path.moveTo(px(12f), py(11f)); path.lineTo(px(12f), py(16.5f))
                    strokePath()
                    paint.style = Paint.Style.FILL
                    canvas.drawCircle(px(12f), py(7.8f), 1.15f * scale, paint)
                } else {
                    path.moveTo(px(12f), py(7.5f)); path.lineTo(px(12f), py(13f))
                    strokePath()
                    paint.style = Paint.Style.FILL
                    canvas.drawCircle(px(12f), py(16.2f), 1.15f * scale, paint)
                }
            }
            "shield" -> {
                path.moveTo(px(12f), py(3f))
                path.lineTo(px(19.5f), py(6f))
                path.lineTo(px(19.5f), py(12f))
                path.quadTo(px(19.5f), py(17.5f), px(12f), py(21f))
                path.quadTo(px(4.5f), py(17.5f), px(4.5f), py(12f))
                path.lineTo(px(4.5f), py(6f))
                path.close()
                solidIfFilled()
            }
            "palette" -> {
                canvas.drawCircle(px(12f), py(12f), 8.5f * scale, paint)
                paint.style = Paint.Style.FILL
                canvas.drawCircle(px(8.5f), py(10f), 1.3f * scale, paint)
                canvas.drawCircle(px(12f), py(7.5f), 1.3f * scale, paint)
                canvas.drawCircle(px(15.5f), py(10f), 1.3f * scale, paint)
                canvas.drawCircle(px(15f), py(15f), 1.6f * scale, paint)
            }
            "sliders" -> {
                path.moveTo(px(4f), py(7f)); path.lineTo(px(20f), py(7f))
                path.moveTo(px(4f), py(12f)); path.lineTo(px(20f), py(12f))
                path.moveTo(px(4f), py(17f)); path.lineTo(px(20f), py(17f))
                strokePath()
                paint.style = Paint.Style.FILL
                canvas.drawCircle(px(9f), py(7f), 2f * scale, paint)
                canvas.drawCircle(px(15f), py(12f), 2f * scale, paint)
                canvas.drawCircle(px(10f), py(17f), 2f * scale, paint)
            }
            "log-out" -> {
                path.moveTo(px(9f), py(20f)); path.lineTo(px(5f), py(20f)); path.lineTo(px(5f), py(4f)); path.lineTo(px(9f), py(4f))
                path.moveTo(px(15f), py(8f)); path.lineTo(px(20f), py(12f)); path.lineTo(px(15f), py(16f))
                path.moveTo(px(20f), py(12f)); path.lineTo(px(9.5f), py(12f))
                strokePath()
            }
            "external-link" -> {
                path.moveTo(px(14f), py(4f)); path.lineTo(px(20f), py(4f)); path.lineTo(px(20f), py(10f))
                path.moveTo(px(10f), py(14f)); path.lineTo(px(20f), py(4f))
                path.moveTo(px(18f), py(14f)); path.lineTo(px(18f), py(19.5f)); path.lineTo(px(4.5f), py(19.5f)); path.lineTo(px(4.5f), py(6f)); path.lineTo(px(10f), py(6f))
                strokePath()
            }
            "download", "upload" -> {
                path.moveTo(px(4.5f), py(19.5f)); path.lineTo(px(19.5f), py(19.5f))
                path.moveTo(px(12f), py(4f)); path.lineTo(px(12f), py(15.5f))
                if (key == "download") {
                    path.moveTo(px(7.5f), py(11f)); path.lineTo(px(12f), py(15.5f)); path.lineTo(px(16.5f), py(11f))
                } else {
                    path.moveTo(px(7.5f), py(8.5f)); path.lineTo(px(12f), py(4f)); path.lineTo(px(16.5f), py(8.5f))
                }
                strokePath()
            }
            "share" -> {
                path.moveTo(px(16.5f), py(6.5f)); path.lineTo(px(7.5f), py(12f)); path.lineTo(px(16.5f), py(17.5f))
                strokePath()
                paint.style = Paint.Style.FILL
                canvas.drawCircle(px(7.5f), py(12f), 2.2f * scale, paint)
                canvas.drawCircle(px(16.5f), py(6.5f), 2.2f * scale, paint)
                canvas.drawCircle(px(16.5f), py(17.5f), 2.2f * scale, paint)
            }
            "star" -> {
                for (i in 0 until 10) {
                    val r = if (i % 2 == 0) 9f else 4.1f
                    val a = -PI / 2.0 + i * PI / 5.0
                    val x = px(12f + r * cos(a).toFloat())
                    val y = py(12f + r * sin(a).toFloat())
                    if (i == 0) path.moveTo(x, y) else path.lineTo(x, y)
                }
                path.close()
                solidIfFilled()
            }
            "heart" -> {
                path.moveTo(px(12f), py(19.5f))
                path.cubicTo(px(4f), py(14.5f), px(3f), py(7f), px(7.8f), py(5.5f))
                path.cubicTo(px(10.2f), py(4.8f), px(11.6f), py(6.5f), px(12f), py(8f))
                path.cubicTo(px(12.4f), py(6.5f), px(13.8f), py(4.8f), px(16.2f), py(5.5f))
                path.cubicTo(px(21f), py(7f), px(20f), py(14.5f), px(12f), py(19.5f))
                path.close()
                solidIfFilled()
            }
            "message-square" -> {
                path.moveTo(px(4f), py(5f))
                path.lineTo(px(20f), py(5f))
                path.lineTo(px(20f), py(16.5f))
                path.lineTo(px(9.5f), py(16.5f))
                path.lineTo(px(4f), py(20.5f))
                path.close()
                solidIfFilled()
            }
            "plug" -> {
                path.moveTo(px(9f), py(3.5f)); path.lineTo(px(9f), py(8.5f))
                path.moveTo(px(15f), py(3.5f)); path.lineTo(px(15f), py(8.5f))
                path.moveTo(px(6f), py(8.5f)); path.lineTo(px(18f), py(8.5f))
                path.lineTo(px(18f), py(11.5f))
                path.quadTo(px(18f), py(16.5f), px(12f), py(16.5f))
                path.quadTo(px(6f), py(16.5f), px(6f), py(11.5f))
                path.close()
                fillOrStroke(0.24f)
                path.reset()
                path.moveTo(px(12f), py(16.5f)); path.lineTo(px(12f), py(21f))
                strokePath()
            }
            "edit" -> {
                path.moveTo(px(4.5f), py(19.5f))
                path.lineTo(px(9f), py(18.5f))
                path.lineTo(px(19.5f), py(8f))
                path.lineTo(px(16f), py(4.5f))
                path.lineTo(px(5.5f), py(15f))
                path.close()
                solidIfFilled()
            }
            "menu" -> {
                path.moveTo(px(4f), py(6.5f)); path.lineTo(px(20f), py(6.5f))
                path.moveTo(px(4f), py(12f)); path.lineTo(px(20f), py(12f))
                path.moveTo(px(4f), py(17.5f)); path.lineTo(px(20f), py(17.5f))
                strokePath()
            }
            "more", "ellipsis" -> {
                paint.style = Paint.Style.FILL
                canvas.drawCircle(px(6f), py(12f), 1.7f * scale, paint)
                canvas.drawCircle(px(12f), py(12f), 1.7f * scale, paint)
                canvas.drawCircle(px(18f), py(12f), 1.7f * scale, paint)
            }
            "trash" -> {
                path.moveTo(px(4.5f), py(6.5f)); path.lineTo(px(19.5f), py(6.5f))
                path.moveTo(px(9f), py(6.5f)); path.lineTo(px(9.5f), py(4f)); path.lineTo(px(14.5f), py(4f)); path.lineTo(px(15f), py(6.5f))
                path.moveTo(px(6.5f), py(6.5f)); path.lineTo(px(7.5f), py(20f)); path.lineTo(px(16.5f), py(20f)); path.lineTo(px(17.5f), py(6.5f))
                strokePath()
            }
            "copy" -> {
                rect.set(px(9f), py(9f), px(20f), py(20f))
                canvas.drawRoundRect(rect, 2f * scale, 2f * scale, paint)
                path.moveTo(px(6f), py(15f)); path.lineTo(px(4.5f), py(15f)); path.lineTo(px(4.5f), py(4.5f)); path.lineTo(px(15f), py(4.5f)); path.lineTo(px(15f), py(6f))
                strokePath()
            }
            "send" -> {
                path.moveTo(px(20.5f), py(3.5f))
                path.lineTo(px(13.5f), py(20.5f))
                path.lineTo(px(10.5f), py(13.5f))
                path.lineTo(px(3.5f), py(10.5f))
                path.close()
                solidIfFilled()
            }
            "bookmark" -> {
                path.moveTo(px(6f), py(4f))
                path.lineTo(px(18f), py(4f))
                path.lineTo(px(18f), py(20.5f))
                path.lineTo(px(12f), py(16f))
                path.lineTo(px(6f), py(20.5f))
                path.close()
                solidIfFilled()
            }
            "chevron-left" -> {
                path.moveTo(px(15f), py(6f))
                path.lineTo(px(9f), py(12f))
                path.lineTo(px(15f), py(18f))
                strokePath()
            }
            "map-pin" -> {
                path.moveTo(px(12f), py(21f))
                path.cubicTo(px(12f), py(21f), px(5.5f), py(14.5f), px(5.5f), py(9.5f))
                path.cubicTo(px(5.5f), py(5.9f), px(8.4f), py(3f), px(12f), py(3f))
                path.cubicTo(px(15.6f), py(3f), px(18.5f), py(5.9f), px(18.5f), py(9.5f))
                path.cubicTo(px(18.5f), py(14.5f), px(12f), py(21f), px(12f), py(21f))
                path.close()
                fillOrStroke(0.24f)
                paint.style = Paint.Style.STROKE
                canvas.drawCircle(px(12f), py(9.5f), 2.4f * scale, paint)
            }
            "briefcase" -> {
                rect.set(px(3.5f), py(7.5f), px(20.5f), py(19.5f))
                if (filled) {
                    paint.style = Paint.Style.FILL
                    paint.color = argbWithAlpha(color, 0.24f)
                    canvas.drawRoundRect(rect, 2f * scale, 2f * scale, paint)
                    paint.color = color
                }
                paint.style = Paint.Style.STROKE
                canvas.drawRoundRect(rect, 2f * scale, 2f * scale, paint)
                path.moveTo(px(8.5f), py(7.5f))
                path.lineTo(px(8.5f), py(5.5f))
                path.quadTo(px(8.5f), py(4f), px(10f), py(4f))
                path.lineTo(px(14f), py(4f))
                path.quadTo(px(15.5f), py(4f), px(15.5f), py(5.5f))
                path.lineTo(px(15.5f), py(7.5f))
                path.moveTo(px(3.5f), py(12.5f))
                path.lineTo(px(20.5f), py(12.5f))
                strokePath()
            }
            "flask", "flask-conical" -> {
                path.moveTo(px(9f), py(3.5f))
                path.lineTo(px(15f), py(3.5f))
                path.moveTo(px(10f), py(3.5f))
                path.lineTo(px(10f), py(9.5f))
                path.lineTo(px(5f), py(18.5f))
                path.quadTo(px(4.3f), py(20f), px(6f), py(20f))
                path.lineTo(px(18f), py(20f))
                path.quadTo(px(19.7f), py(20f), px(19f), py(18.5f))
                path.lineTo(px(14f), py(9.5f))
                path.lineTo(px(14f), py(3.5f))
                fillOrStroke(0.24f)
                path.reset()
                path.moveTo(px(7.2f), py(15f))
                path.lineTo(px(16.8f), py(15f))
                strokePath()
            }
            "flame" -> {
                path.moveTo(px(12f), py(3f))
                path.cubicTo(px(16.5f), py(7.5f), px(18.5f), py(10.5f), px(18.5f), py(14.5f))
                path.cubicTo(px(18.5f), py(18.1f), px(15.6f), py(21f), px(12f), py(21f))
                path.cubicTo(px(8.4f), py(21f), px(5.5f), py(18.1f), px(5.5f), py(14.5f))
                path.cubicTo(px(5.5f), py(12f), px(6.8f), py(9.5f), px(8.8f), py(7.5f))
                path.cubicTo(px(8.8f), py(9.5f), px(9.8f), py(10.8f), px(11f), py(10.8f))
                path.cubicTo(px(10.2f), py(7.8f), px(11f), py(5.2f), px(12f), py(3f))
                path.close()
                solidIfFilled()
            }
            "camera" -> {
                path.moveTo(px(4f), py(8f))
                path.lineTo(px(7.5f), py(8f))
                path.lineTo(px(9f), py(5.5f))
                path.lineTo(px(15f), py(5.5f))
                path.lineTo(px(16.5f), py(8f))
                path.lineTo(px(20f), py(8f))
                path.quadTo(px(21f), py(8f), px(21f), py(9.5f))
                path.lineTo(px(21f), py(18f))
                path.quadTo(px(21f), py(19.5f), px(19.5f), py(19.5f))
                path.lineTo(px(4.5f), py(19.5f))
                path.quadTo(px(3f), py(19.5f), px(3f), py(18f))
                path.lineTo(px(3f), py(9.5f))
                path.quadTo(px(3f), py(8f), px(4f), py(8f))
                path.close()
                fillOrStroke(0.24f)
                paint.style = Paint.Style.STROKE
                canvas.drawCircle(px(12f), py(13.5f), 3.2f * scale, paint)
            }
            "list" -> {
                paint.style = Paint.Style.FILL
                canvas.drawCircle(px(4.8f), py(7f), 1.2f * scale, paint)
                canvas.drawCircle(px(4.8f), py(12f), 1.2f * scale, paint)
                canvas.drawCircle(px(4.8f), py(17f), 1.2f * scale, paint)
                path.moveTo(px(8.5f), py(7f)); path.lineTo(px(20f), py(7f))
                path.moveTo(px(8.5f), py(12f)); path.lineTo(px(20f), py(12f))
                path.moveTo(px(8.5f), py(17f)); path.lineTo(px(20f), py(17f))
                strokePath()
            }
            "bed" -> {
                path.moveTo(px(3.5f), py(7.5f)); path.lineTo(px(3.5f), py(19f))
                path.moveTo(px(3.5f), py(15.5f)); path.lineTo(px(20.5f), py(15.5f))
                path.moveTo(px(20.5f), py(12f)); path.lineTo(px(20.5f), py(19f))
                path.moveTo(px(3.5f), py(12f)); path.lineTo(px(18.5f), py(12f))
                path.quadTo(px(20.5f), py(12f), px(20.5f), py(14f))
                strokePath()
                rect.set(px(6f), py(9f), px(10.5f), py(12f))
                paint.style = if (filled) Paint.Style.FILL else Paint.Style.STROKE
                canvas.drawRoundRect(rect, 1.2f * scale, 1.2f * scale, paint)
            }
            "list-todo" -> {
                rect.set(px(3.5f), py(4.5f), px(9f), py(10f))
                paint.style = Paint.Style.STROKE
                canvas.drawRoundRect(rect, 1.2f * scale, 1.2f * scale, paint)
                path.moveTo(px(4.8f), py(7.2f)); path.lineTo(px(6.1f), py(8.5f)); path.lineTo(px(8.2f), py(5.8f))
                path.moveTo(px(12.5f), py(7.2f)); path.lineTo(px(20.5f), py(7.2f))
                path.moveTo(px(12.5f), py(12.5f)); path.lineTo(px(20.5f), py(12.5f))
                path.moveTo(px(12.5f), py(17.8f)); path.lineTo(px(20.5f), py(17.8f))
                strokePath()
                rect.set(px(3.5f), py(14f), px(9f), py(19.5f))
                paint.style = if (filled) Paint.Style.FILL else Paint.Style.STROKE
                canvas.drawRoundRect(rect, 1.2f * scale, 1.2f * scale, paint)
                paint.style = Paint.Style.STROKE
            }
            "party-popper" -> {
                path.moveTo(px(4f), py(20f))
                path.lineTo(px(8.5f), py(9.5f))
                path.lineTo(px(14.5f), py(15.5f))
                path.close()
                solidIfFilled()
                path.reset()
                path.moveTo(px(11f), py(5f)); path.lineTo(px(12.5f), py(3.5f))
                path.moveTo(px(16.5f), py(7.5f)); path.lineTo(px(19.5f), py(5f))
                path.moveTo(px(18.5f), py(12f)); path.lineTo(px(21f), py(11.5f))
                path.moveTo(px(14f), py(9.5f)); path.quadTo(px(15.5f), py(8f), px(17f), py(9.5f))
                strokePath()
            }
            "pen-line" -> {
                path.moveTo(px(12f), py(20f)); path.lineTo(px(20.5f), py(20f))
                strokePath()
                path.reset()
                path.moveTo(px(4f), py(20f))
                path.lineTo(px(8.2f), py(19f))
                path.lineTo(px(18.5f), py(8.7f))
                path.lineTo(px(15.3f), py(5.5f))
                path.lineTo(px(5f), py(15.8f))
                path.close()
                solidIfFilled()
            }
            "calendar-off" -> {
                path.moveTo(px(9.5f), py(5f)); path.lineTo(px(19f), py(5f))
                path.quadTo(px(21f), py(5f), px(21f), py(7f))
                path.lineTo(px(21f), py(16.5f))
                path.moveTo(px(17.5f), py(21f)); path.lineTo(px(5f), py(21f))
                path.quadTo(px(3f), py(21f), px(3f), py(19f))
                path.lineTo(px(3f), py(7f))
                path.quadTo(px(3f), py(5.6f), px(4.2f), py(5.1f))
                path.moveTo(px(3f), py(10f)); path.lineTo(px(10f), py(10f))
                path.moveTo(px(14f), py(10f)); path.lineTo(px(21f), py(10f))
                path.moveTo(px(16f), py(3f)); path.lineTo(px(16f), py(6.5f))
                path.moveTo(px(3f), py(3f)); path.lineTo(px(21f), py(21f))
                strokePath()
            }
            "flag" -> {
                path.moveTo(px(5f), py(21f)); path.lineTo(px(5f), py(4f))
                strokePath()
                path.reset()
                path.moveTo(px(5f), py(4.5f))
                path.quadTo(px(9f), py(2.8f), px(12.5f), py(4.5f))
                path.quadTo(px(16f), py(6.2f), px(19.5f), py(4.5f))
                path.lineTo(px(19.5f), py(14f))
                path.quadTo(px(16f), py(15.7f), px(12.5f), py(14f))
                path.quadTo(px(9f), py(12.3f), px(5f), py(14f))
                path.close()
                solidIfFilled()
            }
            "triangle-alert" -> {
                path.moveTo(px(12f), py(3.5f))
                path.lineTo(px(21f), py(19.5f))
                path.lineTo(px(3f), py(19.5f))
                path.close()
                fillOrStroke(0.22f)
                path.reset()
                path.moveTo(px(12f), py(9.5f)); path.lineTo(px(12f), py(14f))
                strokePath()
                paint.style = Paint.Style.FILL
                canvas.drawCircle(px(12f), py(16.8f), 1.15f * scale, paint)
                paint.style = Paint.Style.STROKE
            }
            "cloud-off" -> {
                path.moveTo(px(8.5f), py(18f)); path.lineTo(px(6.5f), py(18f))
                path.quadTo(px(3f), py(18f), px(3f), py(14.5f))
                path.quadTo(px(3f), py(11.4f), px(6f), py(11f))
                path.moveTo(px(10f), py(7f))
                path.quadTo(px(12f), py(5.5f), px(14.5f), py(6.5f))
                path.quadTo(px(17.5f), py(7.5f), px(17.8f), py(11f))
                path.quadTo(px(21f), py(11.5f), px(21f), py(14.5f))
                path.quadTo(px(21f), py(16.3f), px(19.7f), py(17.3f))
                path.moveTo(px(3f), py(3f)); path.lineTo(px(21f), py(21f))
                strokePath()
            }
            "sun-medium" -> {
                paint.style = if (filled) Paint.Style.FILL else Paint.Style.STROKE
                canvas.drawCircle(px(12f), py(12f), 4f * scale, paint)
                for (i in 0 until 8) {
                    val a = i * PI / 4.0
                    path.moveTo(px(12f + 7f * cos(a).toFloat()), py(12f + 7f * sin(a).toFloat()))
                    path.lineTo(px(12f + 8.6f * cos(a).toFloat()), py(12f + 8.6f * sin(a).toFloat()))
                }
                strokePath()
            }
            "book-open-text" -> {
                path.moveTo(px(12f), py(7f)); path.lineTo(px(12f), py(21f))
                path.moveTo(px(3f), py(18f))
                path.quadTo(px(3f), py(17f), px(4f), py(17f))
                path.lineTo(px(9f), py(17f))
                path.quadTo(px(12f), py(17f), px(12f), py(20f))
                path.quadTo(px(12f), py(17f), px(15f), py(17f))
                path.lineTo(px(20f), py(17f))
                path.quadTo(px(21f), py(17f), px(21f), py(18f))
                path.lineTo(px(21f), py(5f))
                path.quadTo(px(21f), py(4f), px(20f), py(4f))
                path.lineTo(px(15f), py(4f))
                path.quadTo(px(12f), py(4f), px(12f), py(7f))
                path.quadTo(px(12f), py(4f), px(9f), py(4f))
                path.lineTo(px(4f), py(4f))
                path.quadTo(px(3f), py(4f), px(3f), py(5f))
                path.close()
                fillOrStroke(0.22f)
                path.reset()
                path.moveTo(px(6f), py(8.5f)); path.lineTo(px(9f), py(8.5f))
                path.moveTo(px(6f), py(12f)); path.lineTo(px(9f), py(12f))
                path.moveTo(px(15f), py(8.5f)); path.lineTo(px(18f), py(8.5f))
                path.moveTo(px(15f), py(12f)); path.lineTo(px(18f), py(12f))
                strokePath()
            }
            "unplug" -> {
                path.moveTo(px(19f), py(5f)); path.lineTo(px(16f), py(8f))
                path.moveTo(px(5f), py(19f)); path.lineTo(px(8f), py(16f))
                path.moveTo(px(12.5f), py(6.5f)); path.lineTo(px(17.5f), py(11.5f))
                path.moveTo(px(6.5f), py(12.5f)); path.lineTo(px(11.5f), py(17.5f))
                path.moveTo(px(10.5f), py(8.5f)); path.lineTo(px(13f), py(11f))
                path.moveTo(px(13f), py(13.5f)); path.lineTo(px(15.5f), py(16f))
                path.moveTo(px(7.5f), py(13.5f)); path.lineTo(px(10.5f), py(10.5f))
                path.moveTo(px(10.5f), py(16.5f)); path.lineTo(px(13.5f), py(13.5f))
                strokePath()
            }
            "square-activity" -> {
                rect.set(px(3f), py(3f), px(21f), py(21f))
                canvas.drawRoundRect(rect, 3f * scale, 3f * scale, paint)
                path.moveTo(px(6.5f), py(12f))
                path.lineTo(px(9.2f), py(12f))
                path.lineTo(px(10.8f), py(7.8f))
                path.lineTo(px(13.2f), py(16.2f))
                path.lineTo(px(14.8f), py(12f))
                path.lineTo(px(17.5f), py(12f))
                strokePath()
            }
            "calendar-minus" -> {
                rect.set(px(3.5f), py(5f), px(20.5f), py(20.5f))
                canvas.drawRoundRect(rect, 2.5f * scale, 2.5f * scale, paint)
                path.moveTo(px(8f), py(3f)); path.lineTo(px(8f), py(6.5f))
                path.moveTo(px(16f), py(3f)); path.lineTo(px(16f), py(6.5f))
                path.moveTo(px(3.5f), py(10f)); path.lineTo(px(20.5f), py(10f))
                path.moveTo(px(9f), py(15.2f)); path.lineTo(px(15f), py(15.2f))
                strokePath()
            }
            else -> {
                val glyph = name.trim().take(2).ifEmpty { "•" }
                textPaint.color = color
                textPaint.textAlign = Paint.Align.CENTER
                textPaint.textSize = sizePx * 0.72f
                textPaint.typeface = Typeface.create(Typeface.DEFAULT, 600, false)
                val fm = textPaint.fontMetrics
                canvas.drawText(glyph, cx, cy - (fm.ascent + fm.descent) / 2f, textPaint)
            }
        }
    }
}
