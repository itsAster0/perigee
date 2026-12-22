package dev.perigee.view

import android.animation.TimeInterpolator
import android.graphics.Path
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.atan2
import kotlin.math.cos
import kotlin.math.hypot
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt
import kotlin.math.sin
import kotlin.math.sqrt
import kotlin.math.tan

/**
 * The Material 3 Expressive shapes (`MaterialShapes`), drawn from the same vertices and corner
 * roundings as the official rounded polygons and normalized the same way.
 *
 * Corners are circular arcs tangent to both sides, eased into them where `CornerRounding` asks for
 * smoothing. When two corners ask for more of a side than it has, both cuts shrink in proportion.
 * `RoundedPolygon.normalized()` fits the box around the corner cubics' control points to the unit
 * square, so the drawn outline sits up to 6% inside it. Fitting the outline itself would draw every
 * shape too large.
 *
 * Outlines are resampled by arc length into [SAMPLE_COUNT] points. A morph pairs the two outlines
 * at the cyclic offset with the least total distance, then blends point by point.
 *
 * No Compose, `androidx.*` or graphics-shapes dependency.
 */
object Material3ExpressiveShapes {
    const val SAMPLE_COUNT: Int = 240
    const val MORPH_INTERVAL_MS: Long = 650L
    const val GLOBAL_ROTATION_DURATION_MS: Long = 4666L
    const val ACTIVE_INDICATOR_SCALE: Float = 38f / 48f

    /** One shape: [points] as `(x, y)` pairs in the unit square, and the polygon centre. */
    class Outline internal constructor(val points: FloatArray, val centerX: Float, val centerY: Float)

    val Circle: Outline by lazy { outline(circle(numVertices = 10)) }
    val SoftBurst: Outline by lazy { outline(softBurst()) }
    val Cookie12Sided: Outline by lazy { outline(star(12, 0.80, 0.5).rotated(-90.0)) }
    val Cookie9Sided: Outline by lazy { outline(star(9, 0.8, 0.5).rotated(-90.0)) }
    val Cookie7Sided: Outline by lazy { outline(star(7, 0.75, 0.5).rotated(-90.0)) }
    val Cookie6Sided: Outline by lazy { outline(cookie6()) }
    val Cookie4Sided: Outline by lazy { outline(cookie4()) }
    val Pentagon: Outline by lazy { outline(pentagon()) }
    val Pill: Outline by lazy { outline(pill()) }
    val Sunny: Outline by lazy { outline(star(8, 0.8, 0.15)) }
    val Oval: Outline by lazy { outline(circle(numVertices = 8).scaled(1.0, 0.64).rotated(-45.0)) }
    val Clover4Leaf: Outline by lazy { outline(clover4()) }
    val Clover8Leaf: Outline by lazy { outline(clover8()) }
    val Diamond: Outline by lazy { outline(diamond()) }
    val Gem: Outline by lazy { outline(gem()) }
    val Flower: Outline by lazy { outline(flower()) }
    val Burst: Outline by lazy { outline(burst()) }
    val Heart: Outline by lazy { outline(heart()) }

    private val alignedPairs = java.util.concurrent.ConcurrentHashMap<Pair<dev.perigee.api.ShapeKind, dev.perigee.api.ShapeKind>, FloatArray>()

    /** `LoadingIndicatorDefaults.IndeterminateIndicatorPolygons`, in order. */
    val IndeterminateSequence: List<Outline> by lazy {
        listOf(SoftBurst, Cookie9Sided, Pentagon, Pill, Sunny, Cookie4Sided, Oval)
    }

    /**
     * `calculateScaleFactor`: shrinks the sequence so every shape stays inside the indicator
     * while it rotates. A normalized shape's box has a longer side of 1.
     */
    val IndeterminateScale: Float by lazy {
        IndeterminateSequence.minOf { shape -> min(1f, 1f / (shape.maxRadius() * 2f)) }
    }

    /** Each step's `to` outline, shifted to line up with its `from` outline. */
    private val alignedNext: List<FloatArray> by lazy {
        IndeterminateSequence.indices.map { i ->
            val from = IndeterminateSequence[i].points
            val to = IndeterminateSequence[(i + 1) % IndeterminateSequence.size].points
            align(from, to)
        }
    }

    /**
     * The morph's own spring (`dampingRatio 0.6`, `stiffness 200`) sampled in real time across one
     * [MORPH_INTERVAL_MS] step, so it may overshoot past `1` before the step ends.
     */
    val MorphInterpolator: TimeInterpolator = TimeInterpolator { input ->
        when {
            input <= 0f -> 0f
            input >= 1f -> Material3MotionScheme.LoadingMorph.evaluate(MORPH_INTERVAL_MS / 1000f)
            else -> Material3MotionScheme.LoadingMorph.evaluate(input * MORPH_INTERVAL_MS / 1000f)
        }
    }

    fun outlineForShape(shape: dev.perigee.api.ShapeKind, allowPillAsCircle: Boolean = false): Outline? = when (shape) {
        dev.perigee.api.ShapeKind.Cookie12 -> Cookie12Sided
        dev.perigee.api.ShapeKind.Cookie9 -> Cookie9Sided
        dev.perigee.api.ShapeKind.Cookie7 -> Cookie7Sided
        dev.perigee.api.ShapeKind.Cookie6 -> Cookie6Sided
        dev.perigee.api.ShapeKind.Cookie4 -> Cookie4Sided
        dev.perigee.api.ShapeKind.Sunny -> Sunny
        dev.perigee.api.ShapeKind.Clover4 -> Clover4Leaf
        dev.perigee.api.ShapeKind.Clover8 -> Clover8Leaf
        dev.perigee.api.ShapeKind.SoftBurst -> SoftBurst
        dev.perigee.api.ShapeKind.Oval -> Oval
        dev.perigee.api.ShapeKind.Diamond -> Diamond
        dev.perigee.api.ShapeKind.Pentagon -> Pentagon
        dev.perigee.api.ShapeKind.Gem -> Gem
        dev.perigee.api.ShapeKind.Flower -> Flower
        dev.perigee.api.ShapeKind.Burst -> Burst
        dev.perigee.api.ShapeKind.Heart -> Heart
        dev.perigee.api.ShapeKind.Pill -> if (allowPillAsCircle) Circle else null
        dev.perigee.api.ShapeKind.Rect -> null
    }

    /** True when [from] and [to] can morph smoothly (at least one is an organic shape, and both resolve to outlines). */
    fun canMorph(from: dev.perigee.api.ShapeKind, to: dev.perigee.api.ShapeKind): Boolean {
        if (from == to) return false
        val hasOrganic = (from != dev.perigee.api.ShapeKind.Rect && from != dev.perigee.api.ShapeKind.Pill) ||
            (to != dev.perigee.api.ShapeKind.Rect && to != dev.perigee.api.ShapeKind.Pill)
        return hasOrganic && outlineForShape(from, allowPillAsCircle = true) != null &&
            outlineForShape(to, allowPillAsCircle = true) != null
    }

    /**
     * Fills [outPath] with the interpolated outline between [from] and [to] at [progress] (`0..1`,
     * spring overshoot supported). Returns `false` if either shape has no polygon outline.
     */
    fun buildMorphBetween(
        from: dev.perigee.api.ShapeKind,
        to: dev.perigee.api.ShapeKind,
        progress: Float,
        left: Float,
        top: Float,
        width: Float,
        height: Float,
        outPath: Path,
    ): Boolean {
        val aOutline = outlineForShape(from, allowPillAsCircle = true) ?: return false
        val bOutline = outlineForShape(to, allowPillAsCircle = true) ?: return false
        val a = aOutline.points
        val b = alignedPairs.computeIfAbsent(from to to) { align(a, bOutline.points) }
        outPath.reset()
        for (i in 0 until SAMPLE_COUNT) {
            val u = a[i * 2] + (b[i * 2] - a[i * 2]) * progress
            val v = a[i * 2 + 1] + (b[i * 2 + 1] - a[i * 2 + 1]) * progress
            val x = left + u * width
            val y = top + v * height
            if (i == 0) outPath.moveTo(x, y) else outPath.lineTo(x, y)
        }
        outPath.close()
        return true
    }

    /**
     * Fills [outPath] with the Expressive [shape] stretched over `[left, top, width, height]`, as
     * `MaterialShapes.*.toShape()` does. Returns `false` for shapes that are not polygons.
     */
    fun buildOrganicShapePath(
        shape: dev.perigee.api.ShapeKind,
        left: Float,
        top: Float,
        width: Float,
        height: Float,
        outPath: Path,
    ): Boolean {
        val outline = outlineForShape(shape, allowPillAsCircle = false) ?: return false
        val pts = outline.points
        outPath.reset()
        for (i in 0 until SAMPLE_COUNT) {
            val x = left + pts[i * 2] * width
            val y = top + pts[i * 2 + 1] * height
            if (i == 0) outPath.moveTo(x, y) else outPath.lineTo(x, y)
        }
        outPath.close()
        return true
    }

    /**
     * Fills [outPath] with step [fromIndex] of the indeterminate morph at [progress] (which may
     * pass `1` while the spring overshoots), scaled to [diameter] times [IndeterminateScale],
     * centred on its bounds at `(centerX, centerY)` and turned by [rotationDeg].
     */
    fun buildMorphedPath(
        fromIndex: Int,
        progress: Float,
        centerX: Float,
        centerY: Float,
        diameter: Float,
        rotationDeg: Float,
        outPath: Path,
    ) {
        val count = IndeterminateSequence.size
        val step = ((fromIndex % count) + count) % count
        val a = IndeterminateSequence[step].points
        val b = alignedNext[step]
        val t = progress
        val size = diameter * IndeterminateScale
        var minX = Float.MAX_VALUE
        var minY = Float.MAX_VALUE
        var maxX = -Float.MAX_VALUE
        var maxY = -Float.MAX_VALUE
        for (i in 0 until SAMPLE_COUNT) {
            val x = a[i * 2] + (b[i * 2] - a[i * 2]) * t
            val y = a[i * 2 + 1] + (b[i * 2 + 1] - a[i * 2 + 1]) * t
            if (x < minX) minX = x
            if (x > maxX) maxX = x
            if (y < minY) minY = y
            if (y > maxY) maxY = y
        }
        val midX = (minX + maxX) * 0.5f
        val midY = (minY + maxY) * 0.5f
        val rad = rotationDeg * (PI / 180.0)
        val cosR = cos(rad).toFloat()
        val sinR = sin(rad).toFloat()
        outPath.reset()
        for (i in 0 until SAMPLE_COUNT) {
            val x = (a[i * 2] + (b[i * 2] - a[i * 2]) * t - midX) * size
            val y = (a[i * 2 + 1] + (b[i * 2 + 1] - a[i * 2 + 1]) * t - midY) * size
            val rx = x * cosR - y * sinR + centerX
            val ry = x * sinR + y * cosR + centerY
            if (i == 0) outPath.moveTo(rx, ry) else outPath.lineTo(rx, ry)
        }
        outPath.close()
    }

    // --- Polygons, as in `MaterialShapes` ---

    /** A vertex with its corner radius and smoothing, in the polygon's own units. */
    private class Vertex(val x: Double, val y: Double, val radius: Double, val smoothing: Double = 0.0)

    /**
     * A rounded polygon: the cubics of its corners as `[x0, y0, cx0, cy0, cx1, cy1, x1, y1]`,
     * joined by straight sides, and its centre.
     */
    private class Polygon(val cubics: List<DoubleArray>, val centerX: Double, val centerY: Double) {
        fun rotated(degrees: Double): Polygon {
            val r = degrees * PI / 180.0
            val c = cos(r)
            val s = sin(r)
            return mapped { x, y -> (x * c - y * s) to (x * s + y * c) }
        }

        fun scaled(sx: Double, sy: Double): Polygon = mapped { x, y -> (x * sx) to (y * sy) }

        fun mapped(transform: (Double, Double) -> Pair<Double, Double>): Polygon {
            val (cx, cy) = transform(centerX, centerY)
            return Polygon(
                cubics.map { cubic ->
                    val out = DoubleArray(cubic.size)
                    for (i in cubic.indices step 2) {
                        val (x, y) = transform(cubic[i], cubic[i + 1])
                        out[i] = x
                        out[i + 1] = y
                    }
                    out
                },
                cx,
                cy,
            )
        }
    }

    /** `RoundedPolygon.circle`: a regular polygon around the unit circle, fully rounded. */
    private fun circle(numVertices: Int): Polygon {
        val radius = 1.0 / cos(PI / numVertices)
        val vertices = (0 until numVertices).map {
            val a = 2.0 * PI * it / numVertices
            Vertex(radius * cos(a), radius * sin(a), 1.0)
        }
        return rounded(vertices, 0.0, 0.0)
    }

    /** `RoundedPolygon.star`: outer and inner vertices alternate, all with the same rounding. */
    private fun star(points: Int, innerRadius: Double, rounding: Double): Polygon {
        val vertices = ArrayList<Vertex>(points * 2)
        for (i in 0 until points) {
            val outer = PI / points * (2 * i)
            val inner = PI / points * (2 * i + 1)
            vertices += Vertex(cos(outer), sin(outer), rounding)
            vertices += Vertex(innerRadius * cos(inner), innerRadius * sin(inner), rounding)
        }
        return rounded(vertices, 0.0, 0.0)
    }

    private fun softBurst() = custom(listOf(Vertex(0.193, 0.277, 0.053), Vertex(0.176, 0.055, 0.053)), reps = 10)

    private fun cookie4() = custom(listOf(Vertex(1.237, 1.236, 0.258), Vertex(0.500, 0.918, 0.233)), reps = 4)

    private fun cookie6() = custom(listOf(Vertex(0.723, 0.884, 0.394), Vertex(0.500, 1.099, 0.398)), reps = 6)

    private fun burst() = custom(listOf(Vertex(0.500, -0.006, 0.006), Vertex(0.592, 0.158, 0.006)), reps = 12)

    private fun flower() = custom(
        listOf(Vertex(0.370, 0.187, 0.0), Vertex(0.416, 0.049, 0.381), Vertex(0.479, 0.001, 0.095)),
        reps = 8,
        mirroring = true,
    )

    private fun pentagon() = custom(
        listOf(Vertex(0.500, -0.009, 0.172), Vertex(1.030, 0.365, 0.164), Vertex(0.828, 0.970, 0.169)),
        reps = 1,
        mirroring = true,
    )

    private fun pill() = custom(
        listOf(Vertex(0.961, 0.039, 0.426), Vertex(1.001, 0.428, 0.0), Vertex(1.000, 0.609, 1.000)),
        reps = 2,
        mirroring = true,
    )

    private fun clover4() = custom(
        listOf(Vertex(0.500, 0.074, 0.0), Vertex(0.725, -0.099, 0.476)),
        reps = 4,
        mirroring = true,
    )

    private fun clover8() = custom(listOf(Vertex(0.500, 0.036, 0.0), Vertex(0.758, -0.101, 0.209)), reps = 8)

    private fun diamond() = custom(
        listOf(Vertex(0.500, 1.096, 0.151, smoothing = 0.524), Vertex(0.040, 0.500, 0.159)),
        reps = 2,
    )

    private fun gem() = custom(
        listOf(Vertex(0.499, 1.023, 0.241, smoothing = 0.778), Vertex(-0.005, 0.792, 0.208), Vertex(0.073, 0.258, 0.228), Vertex(0.433, -0.000, 0.491)),
        reps = 1,
        mirroring = true,
    )

    private fun heart() = custom(
        listOf(
            Vertex(0.500, 0.268, 0.016),
            Vertex(0.792, -0.066, 0.958),
            Vertex(1.064, 0.276, 1.000),
            Vertex(0.501, 0.946, 0.129),
        ),
        reps = 1,
        mirroring = true,
    )

    /** `MaterialShapes.customPolygon` with `doRepeat`, around `(0.5, 0.5)`. */
    private fun custom(points: List<Vertex>, reps: Int, mirroring: Boolean = false): Polygon {
        val cx = 0.5
        val cy = 0.5
        val out = ArrayList<Vertex>()
        if (mirroring) {
            val angles = points.map { atan2(it.y - cy, it.x - cx) * 180.0 / PI }
            val distances = points.map { hypot(it.x - cx, it.y - cy) }
            val actualReps = reps * 2
            val section = 360.0 / actualReps
            for (rep in 0 until actualReps) {
                for (index in points.indices) {
                    val i = if (rep % 2 == 0) index else points.lastIndex - index
                    if (i > 0 || rep % 2 == 0) {
                        val deg = section * rep + if (rep % 2 == 0) angles[i] else section - angles[i] + 2 * angles[0]
                        val a = deg * PI / 180.0
                        out += Vertex(cos(a) * distances[i] + cx, sin(a) * distances[i] + cy, points[i].radius, points[i].smoothing)
                    }
                }
            }
        } else {
            for (k in 0 until points.size * reps) {
                val p = points[k % points.size]
                val a = (k / points.size) * 2.0 * PI / reps
                val dx = p.x - cx
                val dy = p.y - cy
                out += Vertex(dx * cos(a) - dy * sin(a) + cx, dx * sin(a) + dy * cos(a) + cy, p.radius, p.smoothing)
            }
        }
        return rounded(out, cx, cy)
    }

    // --- Outlines ---

    /** Points sampled along each corner cubic, before resampling the whole outline. */
    private const val CUBIC_STEPS = 48

    /** Rounds every corner of the polygon through [v], as the `RoundedPolygon` factory does. */
    private fun rounded(v: List<Vertex>, centerX: Double, centerY: Double): Polygon {
        val n = v.size
        fun before(i: Int) = v[(i - 1 + n) % n]
        fun after(i: Int) = v[(i + 1) % n]
        // How far along its sides each corner reaches: for its arc alone, and with its smoothing.
        val arcCut = DoubleArray(n) { i ->
            val p = v[i]
            val (d1x, d1y) = unit(before(i).x - p.x, before(i).y - p.y)
            val (d2x, d2y) = unit(after(i).x - p.x, after(i).y - p.y)
            val c = d1x * d2x + d1y * d2y
            val s = sqrt((1.0 - c * c).coerceAtLeast(0.0))
            if (s > 1e-3) p.radius * (c + 1.0) / s else 0.0
        }
        val fullCut = DoubleArray(n) { i -> arcCut[i] * (1.0 + v[i].smoothing) }
        // Each side holds at most its own length of cuts. Smoothing gives way before the arcs do.
        val arcRatio = DoubleArray(n) { 1.0 }
        val smoothRatio = DoubleArray(n) { 1.0 }
        for (i in 0 until n) {
            val next = (i + 1) % n
            val side = hypot(v[next].x - v[i].x, v[next].y - v[i].y)
            val arcs = arcCut[i] + arcCut[next]
            val full = fullCut[i] + fullCut[next]
            if (arcs > side) {
                arcRatio[i] = side / arcs
                smoothRatio[i] = 0.0
            } else if (full > side) {
                smoothRatio[i] = (side - arcs) / (full - arcs)
            }
        }
        val cubics = ArrayList<DoubleArray>(n + 1)
        for (i in 0 until n) {
            val side = (i - 1 + n) % n
            val cut = arcCut[i] * min(arcRatio[side], arcRatio[i])
            val corner = corner(
                p = v[i],
                before = before(i),
                after = after(i),
                cut = cut,
                smoothingBefore = v[i].smoothing * smoothRatio[side],
                smoothingAfter = v[i].smoothing * smoothRatio[i],
            )
            // `RoundedPolygon` starts its outline halfway along the first arc. Two cubics keep their
            // control points closer to the arc than one, which moves the box of a symmetric shape.
            if (i == 0 && corner.size == 3) {
                cubics += corner[0]
                cubics += halves(corner[1])
                cubics += corner[2]
            } else {
                cubics += corner
            }
        }
        return Polygon(cubics, centerX, centerY)
    }

    /**
     * The cubics of the corner at [p]: a curve easing out of the side to [before], the arc, and a
     * curve easing into the side to [after]. The outer two are single points without smoothing.
     */
    private fun corner(
        p: Vertex,
        before: Vertex,
        after: Vertex,
        cut: Double,
        smoothingBefore: Double,
        smoothingAfter: Double,
    ): List<DoubleArray> {
        if (cut <= 1e-9) return listOf(doubleArrayOf(p.x, p.y, p.x, p.y, p.x, p.y, p.x, p.y))
        val (d1x, d1y) = unit(before.x - p.x, before.y - p.y)
        val (d2x, d2y) = unit(after.x - p.x, after.y - p.y)
        val cosAngle = (d1x * d2x + d1y * d2y).coerceIn(-1.0, 1.0)
        val radius = cut * sqrt(1.0 - cosAngle * cosAngle) / (1.0 + cosAngle)
        val (bx, by) = unit(d1x + d2x, d1y + d2y)
        val distance = hypot(radius, cut)
        val cx = p.x + bx * distance
        val cy = p.y + by * distance
        // Where the arc touches each side when nothing is smoothed.
        val t1x = p.x + d1x * cut
        val t1y = p.y + d1y * cut
        val t2x = p.x + d2x * cut
        val t2y = p.y + d2y * cut
        val lead = easing(p, d1x, d1y, cut, smoothingBefore, t1x, t1y, t2x, t2y, cx, cy, radius)
        val tail = easing(p, d2x, d2y, cut, smoothingAfter, t2x, t2y, t1x, t1y, cx, cy, radius)
        return listOf(
            lead,
            arc(cx, cy, lead[6], lead[7], tail[6], tail[7]),
            doubleArrayOf(tail[6], tail[7], tail[4], tail[5], tail[2], tail[3], tail[0], tail[1]),
        )
    }

    /**
     * The curve from a side, in direction `(dx, dy)` from [p], onto the corner's circle. The arc
     * would touch this side at `(tx, ty)` and the other at `(ox, oy)`.
     */
    private fun easing(
        p: Vertex,
        dx: Double,
        dy: Double,
        cut: Double,
        smoothing: Double,
        tx: Double,
        ty: Double,
        ox: Double,
        oy: Double,
        cx: Double,
        cy: Double,
        radius: Double,
    ): DoubleArray {
        val startX = p.x + dx * cut * (1.0 + smoothing)
        val startY = p.y + dy * cut * (1.0 + smoothing)
        val (rx, ry) = unit(
            tx + (ox - tx) * 0.5 * smoothing - cx,
            ty + (oy - ty) * 0.5 * smoothing - cy,
        )
        val endX = cx + rx * radius
        val endY = cy + ry * radius
        // The last handle is where the circle's tangent at the end crosses the side.
        val cross = dx * rx + dy * ry
        val along = if (abs(cross) < 1e-9) 0.0 else ((endX - p.x) * rx + (endY - p.y) * ry) / cross
        val handleX = if (abs(cross) < 1e-9) tx else p.x + dx * along
        val handleY = if (abs(cross) < 1e-9) ty else p.y + dy * along
        return doubleArrayOf(
            startX, startY,
            (startX + 2.0 * handleX) / 3.0, (startY + 2.0 * handleY) / 3.0,
            handleX, handleY,
            endX, endY,
        )
    }

    /** The shorter arc around `(cx, cy)` between two points on its circle, as one cubic. */
    private fun arc(cx: Double, cy: Double, x0: Double, y0: Double, x1: Double, y1: Double): DoubleArray {
        val ax = x0 - cx
        val ay = y0 - cy
        val bx = x1 - cx
        val by = y1 - cy
        val turn = atan2(ax * by - ay * bx, ax * bx + ay * by)
        val k = 4.0 / 3.0 * tan(turn / 4.0)
        return doubleArrayOf(x0, y0, x0 - ay * k, y0 + ax * k, x1 + by * k, y1 - bx * k, x1, y1)
    }

    /** Cubic [c] split at its midpoint. */
    private fun halves(c: DoubleArray): List<DoubleArray> {
        val first = DoubleArray(8)
        val second = DoubleArray(8)
        for (axis in 0..1) {
            val p0 = c[axis]
            val p1 = c[axis + 2]
            val p2 = c[axis + 4]
            val p3 = c[axis + 6]
            val a = (p0 + p1) / 2.0
            val b = (p1 + p2) / 2.0
            val d = (p2 + p3) / 2.0
            val mid = (a + 2.0 * b + d) / 4.0
            first[axis] = p0
            first[axis + 2] = a
            first[axis + 4] = (a + b) / 2.0
            first[axis + 6] = mid
            second[axis] = mid
            second[axis + 2] = (b + d) / 2.0
            second[axis + 4] = d
            second[axis + 6] = p3
        }
        return listOf(first, second)
    }

    private fun unit(x: Double, y: Double): Pair<Double, Double> {
        val len = hypot(x, y)
        return if (len < 1e-12) 0.0 to 0.0 else (x / len) to (y / len)
    }

    /**
     * Normalizes [polygon] as `RoundedPolygon.normalized()`, by the box around its control points,
     * and resamples it by arc length.
     */
    private fun outline(polygon: Polygon): Outline {
        var minX = Double.MAX_VALUE
        var minY = Double.MAX_VALUE
        var maxX = -Double.MAX_VALUE
        var maxY = -Double.MAX_VALUE
        for (cubic in polygon.cubics) {
            for (i in cubic.indices step 2) {
                minX = min(minX, cubic[i]); maxX = max(maxX, cubic[i])
                minY = min(minY, cubic[i + 1]); maxY = max(maxY, cubic[i + 1])
            }
        }
        val w = maxX - minX
        val h = maxY - minY
        val side = max(w, h)
        val ox = (side - w) / 2.0 - minX
        val oy = (side - h) / 2.0 - minY
        val cx = (polygon.centerX + ox) / side
        val cy = (polygon.centerY + oy) / side

        val count = polygon.cubics.size * (CUBIC_STEPS + 1)
        val nx = DoubleArray(count)
        val ny = DoubleArray(count)
        polygon.cubics.forEachIndexed { index, c ->
            for (step in 0..CUBIC_STEPS) {
                val t = step.toDouble() / CUBIC_STEPS
                val u = 1.0 - t
                val at = index * (CUBIC_STEPS + 1) + step
                nx[at] = (u * u * u * c[0] + 3 * u * u * t * c[2] + 3 * u * t * t * c[4] + t * t * t * c[6] + ox) / side
                ny[at] = (u * u * u * c[1] + 3 * u * u * t * c[3] + 3 * u * t * t * c[5] + t * t * t * c[7] + oy) / side
            }
        }

        // Clockwise on screen (positive signed area in y-down coordinates) for every shape.
        var area = 0.0
        for (i in 0 until count) {
            val j = (i + 1) % count
            area += nx[i] * ny[j] - nx[j] * ny[i]
        }
        if (area < 0) {
            nx.reverse()
            ny.reverse()
        }

        // Arc-length resampling, starting where the outline crosses angle 0 from the centre.
        val cum = DoubleArray(count + 1)
        for (i in 0 until count) {
            val j = (i + 1) % count
            cum[i + 1] = cum[i] + hypot(nx[j] - nx[i], ny[j] - ny[i])
        }
        val total = cum[count]
        var startIndex = 0
        var best = Double.MAX_VALUE
        for (i in 0 until count) {
            val angle = abs(atan2(ny[i] - cy, nx[i] - cx))
            if (nx[i] > cx && angle < best) {
                best = angle
                startIndex = i
            }
        }
        val startS = cum[startIndex]
        val points = FloatArray(SAMPLE_COUNT * 2)
        var seg = startIndex
        for (k in 0 until SAMPLE_COUNT) {
            var target = startS + total * k / SAMPLE_COUNT
            if (target >= total) target -= total
            // Walk forward to the segment holding the target arc length.
            var guard = 0
            while (guard++ <= count) {
                val lo = cum[seg]
                val hi = cum[seg + 1]
                if (target >= lo && target <= hi) break
                seg = (seg + 1) % count
            }
            val lo = cum[seg]
            val len = cum[seg + 1] - lo
            val f = if (len > 0) (target - lo) / len else 0.0
            val j = (seg + 1) % count
            points[k * 2] = (nx[seg] + (nx[j] - nx[seg]) * f).toFloat()
            points[k * 2 + 1] = (ny[seg] + (ny[j] - ny[seg]) * f).toFloat()
        }
        // Even spacing steps over sharp corners, so each sample moves to the point of the outline
        // nearest to it that sticks out most from the line between its neighbours.
        val even = points.copyOf()
        val reach = DoubleArray(SAMPLE_COUNT)
        for (i in 0 until count) {
            val along = (cum[i] - startS + total) % total
            val k = (along / total * SAMPLE_COUNT).roundToInt() % SAMPLE_COUNT
            val before = (k - 1 + SAMPLE_COUNT) % SAMPLE_COUNT * 2
            val after = (k + 1) % SAMPLE_COUNT * 2
            val chordX = even[after] - even[before]
            val chordY = even[after + 1] - even[before + 1]
            val height = abs(chordX * (ny[i] - even[before + 1]) - chordY * (nx[i] - even[before]))
            if (height > reach[k]) {
                reach[k] = height
                points[k * 2] = nx[i].toFloat()
                points[k * 2 + 1] = ny[i].toFloat()
            }
        }
        return Outline(points, cx.toFloat(), cy.toFloat())
    }

    /** [to] shifted cyclically to the offset with the least squared distance from [from]. */
    private fun align(from: FloatArray, to: FloatArray): FloatArray {
        val n = SAMPLE_COUNT
        var bestShift = 0
        var bestCost = Double.MAX_VALUE
        for (shift in 0 until n) {
            var cost = 0.0
            for (i in 0 until n) {
                val j = (i + shift) % n
                val dx = (from[i * 2] - to[j * 2]).toDouble()
                val dy = (from[i * 2 + 1] - to[j * 2 + 1]).toDouble()
                cost += dx * dx + dy * dy
                if (cost >= bestCost) break
            }
            if (cost < bestCost) {
                bestCost = cost
                bestShift = shift
            }
        }
        return FloatArray(n * 2) { k ->
            val i = k / 2
            to[((i + bestShift) % n) * 2 + (k % 2)]
        }
    }

    private fun Outline.maxRadius(): Float {
        var r = 0f
        for (i in 0 until SAMPLE_COUNT) {
            r = max(r, hypot(points[i * 2] - centerX, points[i * 2 + 1] - centerY))
        }
        return r
    }
}
