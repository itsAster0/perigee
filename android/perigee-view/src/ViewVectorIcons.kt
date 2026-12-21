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
        if (inlinePathCache.size > 256) inlinePathCache.clear()
        val cmds = inlinePathCache.getOrPut(svgPathData) { parseSvgPathCommands(svgPathData) }
        if (cmds.isEmpty()) return
        val s = sizePx / viewBoxSize.coerceAtLeast(1f)
        val ox = cx - sizePx * 0.5f
        val oy = cy - sizePx * 0.5f
        val strokeW = (1.9f * (sizePx / 24f)).coerceAtLeast(1.4f)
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
        paint.style = if (filled) Paint.Style.FILL_AND_STROKE else Paint.Style.STROKE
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

        val strokeW = (1.9f * scale).coerceAtLeast(1.4f)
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

        // Exact Lucide 24x24 SVG-backed built-in icons.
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
