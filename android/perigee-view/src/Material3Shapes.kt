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
import kotlin.math.sin
import kotlin.math.sqrt
import kotlin.math.tan

/**
 * The Material 3 Expressive shapes (`MaterialShapes`), drawn from the same vertices and corner
 * roundings as the official rounded polygons and normalized the same way: each shape fits a unit
 * square, centred along its shorter side.
 *
 * Corners are circular arcs tangent to both sides, as `CornerRounding(radius)` with no smoothing.
 * When two corners ask for more of a side than it has, both cuts shrink in proportion. Outlines
 * are resampled by arc length into [SAMPLE_COUNT] points. A morph pairs the two outlines at the
 * cyclic offset with the least total distance, then blends point by point.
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
    val Cookie6Sided: Outline by lazy { outline(star(6, 0.75, 0.5).rotated(-90.0)) }
    val Cookie4Sided: Outline by lazy { outline(cookie4()) }
    val Pentagon: Outline by lazy { outline(pentagon()) }
    val Pill: Outline by lazy { outline(pill()) }
    val Sunny: Outline by lazy { outline(star(8, 0.8, 0.15)) }
    val Oval: Outline by lazy { outline(circle(numVertices = 10).scaled(1.0, 0.64).rotated(-45.0)) }
    val Clover4Leaf: Outline by lazy { outline(clover4()) }
    val Clover8Leaf: Outline by lazy { outline(clover8()) }
    val Diamond: Outline by lazy { outline(diamond()) }
    val Gem: Outline by lazy { outline(gem()) }
    val Flower: Outline by lazy { outline(star(8, 0.74, 0.68)) }
    val Burst: Outline by lazy { outline(star(12, 0.72, 0.14)) }
    val Heart: Outline by lazy { outline(heart()) }

    private val alignedPairs = java.util.concurrent.ConcurrentHashMap<Pair<dev.perigee.api.ShapeKind, dev.perigee.api.ShapeKind>, FloatArray>()

    /** `LoadingIndicatorDefaults.IndeterminateIndicatorPolygons`, in order. */
    val IndeterminateSequence: List<Outline> by lazy {
        listOf(SoftBurst, Cookie9Sided, Pentagon, Pill, Sunny, Cookie4Sided, Oval)
    }

    /**
     * `calculateScaleFactor`: shrinks the sequence so every shape stays inside the indicator
     * while it rotates.
     */
    val IndeterminateScale: Float by lazy {
        var scale = 1f
        for (shape in IndeterminateSequence) {
            val (w, h) = shape.boundsSize()
            val side = shape.maxRadius() * 2f
            if (side > 0f) scale = min(scale, max(w / side, h / side))
        }
        scale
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

    /** A vertex and its corner radius, in the polygon's own units. */
    internal class Vertex(val x: Double, val y: Double, val radius: Double)

    internal class Polygon(val vertices: List<Vertex>, val centerX: Double, val centerY: Double, val circle: Boolean = false) {
        fun rotated(degrees: Double): Polygon {
            val r = degrees * PI / 180.0
            val c = cos(r)
            val s = sin(r)
            return Polygon(
                vertices.map { Vertex(it.x * c - it.y * s, it.x * s + it.y * c, it.radius) },
                centerX * c - centerY * s,
                centerX * s + centerY * c,
                circle,
            )
        }

        fun scaled(sx: Double, sy: Double): Polygon =
            Polygon(vertices.map { Vertex(it.x * sx, it.y * sy, it.radius) }, centerX * sx, centerY * sy, circle)
    }

    /** `RoundedPolygon.circle`: drawn as an exact circle (or, once scaled, an ellipse). */
    private fun circle(numVertices: Int): Polygon {
        val pts = (0 until numVertices).map {
            val a = 2.0 * PI * it / numVertices
            Vertex(cos(a), sin(a), 0.0)
        }
        return Polygon(pts, 0.0, 0.0, circle = true)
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
        return Polygon(vertices, 0.0, 0.0)
    }

    private class Pnr(val x: Double, val y: Double, val r: Double = 0.0)

    private fun softBurst() = custom(listOf(Pnr(0.193, 0.277, 0.053), Pnr(0.176, 0.055, 0.053)), reps = 10)

    private fun cookie4() = custom(listOf(Pnr(1.237, 1.236, 0.258), Pnr(0.500, 0.918, 0.233)), reps = 4)

    private fun pentagon() = custom(
        listOf(Pnr(0.500, -0.009, 0.172), Pnr(1.030, 0.365, 0.164), Pnr(0.828, 0.970, 0.169)),
        reps = 1,
        mirroring = true,
    )

    private fun pill() = custom(
        listOf(Pnr(0.961, 0.039, 0.426), Pnr(1.001, 0.428), Pnr(1.000, 0.609, 1.000)),
        reps = 2,
        mirroring = true,
    )

    private fun clover4() = custom(
        listOf(Pnr(0.500, 0.074), Pnr(0.725, -0.099, 0.476)),
        reps = 4,
        mirroring = true,
    )

    private fun clover8() = custom(
        listOf(Pnr(0.500, 0.036), Pnr(0.758, -0.101, 0.209)),
        reps = 8,
        mirroring = true,
    )

    private fun diamond() = custom(
        listOf(Pnr(0.500, 1.096, 0.151), Pnr(0.040, 0.500, 0.159)),
        reps = 2,
        mirroring = true,
    )

    private fun gem() = custom(
        listOf(Pnr(0.499, 1.023, 0.241), Pnr(-0.005, 0.792, 0.208), Pnr(0.073, 0.258, 0.228), Pnr(0.433, -0.000, 0.491)),
        reps = 1,
        mirroring = true,
    )

    private fun heart() = custom(
        listOf(
            Pnr(0.500, 0.268, 0.016),
            Pnr(0.792, -0.066, 0.958),
            Pnr(1.064, 0.276, 1.000),
            Pnr(0.501, 0.946, 0.129),
        ),
        reps = 1,
        mirroring = true,
    )

    /** `MaterialShapes.customPolygon` with `doRepeat`, around `(0.5, 0.5)`. */
    private fun custom(points: List<Pnr>, reps: Int, mirroring: Boolean = false): Polygon {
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
                        out += Vertex(cos(a) * distances[i] + cx, sin(a) * distances[i] + cy, points[i].r)
                    }
                }
            }
        } else {
            for (k in 0 until points.size * reps) {
                val p = points[k % points.size]
                val a = (k / points.size) * 2.0 * PI / reps
                val dx = p.x - cx
                val dy = p.y - cy
                out += Vertex(dx * cos(a) - dy * sin(a) + cx, dx * sin(a) + dy * cos(a) + cy, p.r)
            }
        }
        return Polygon(out, cx, cy)
    }

    // --- Outlines ---

    private const val ARC_STEP_RAD = PI / 72.0

    private class DenseWithBounds(
        val dense: DoubleArray,
        val minX: Double,
        val minY: Double,
        val maxX: Double,
        val maxY: Double,
    )

    /** The dense outline of [polygon] as `(x, y)` pairs, with rounded corners. */
    internal fun denseOutline(polygon: Polygon): DoubleArray = denseOutlineWithControlBounds(polygon).dense

    /**
     * Evaluates both the dense sampled curve and the cubic Bézier anchor+control-point bounding
     * box matching `androidx.graphics.shapes.RoundedPolygon.calculateBounds(approximate = true)`.
     */
    private fun denseOutlineWithControlBounds(polygon: Polygon): DenseWithBounds {
        val v = polygon.vertices
        val n = v.size
        val out = ArrayList<Double>(n * 24)
        var minX = Double.MAX_VALUE
        var minY = Double.MAX_VALUE
        var maxX = -Double.MAX_VALUE
        var maxY = -Double.MAX_VALUE
        fun include(x: Double, y: Double) {
            if (x < minX) minX = x
            if (x > maxX) maxX = x
            if (y < minY) minY = y
            if (y > maxY) maxY = y
        }
        if (polygon.circle) {
            // `RoundedPolygon.circle` is fully rounded: an exact circle, carried through the same
            // scale and rotation as its vertices, with `n`-arc cubic control-point bounds.
            val m = circleTransform(polygon)
            for (p in circle(360).vertices) {
                val x = m[0] * p.x + m[1] * p.y + polygon.centerX
                val y = m[2] * p.x + m[3] * p.y + polygon.centerY
                out += x
                out += y
                include(x, y)
            }
            val sweep = 2.0 * PI / n.coerceAtLeast(3)
            val k = (4.0 / 3.0) * tan(sweep / 4.0)
            for (i in 0 until n) {
                val a0 = (i - 0.5) * sweep
                val a1 = (i + 0.5) * sweep
                val c0ux = cos(a0) - sin(a0) * k
                val c0uy = sin(a0) + cos(a0) * k
                val c1ux = cos(a1) + sin(a1) * k
                val c1uy = sin(a1) - cos(a1) * k
                include(m[0] * c0ux + m[1] * c0uy + polygon.centerX, m[2] * c0ux + m[3] * c0uy + polygon.centerY)
                include(m[0] * c1ux + m[1] * c1uy + polygon.centerX, m[2] * c1ux + m[3] * c1uy + polygon.centerY)
            }
            return DenseWithBounds(out.toDoubleArray(), minX, minY, maxX, maxY)
        }
        val cut = DoubleArray(n)
        val cosA = DoubleArray(n)
        val sinA = DoubleArray(n)
        for (i in 0 until n) {
            val p = v[i]
            val prev = v[(i - 1 + n) % n]
            val next = v[(i + 1) % n]
            val (d1x, d1y) = unit(prev.x - p.x, prev.y - p.y)
            val (d2x, d2y) = unit(next.x - p.x, next.y - p.y)
            val c = (d1x * d2x + d1y * d2y).coerceIn(-1.0, 1.0)
            val s = sqrt(1.0 - c * c)
            cosA[i] = c
            sinA[i] = s
            cut[i] = if (s > 1e-3) p.radius * (c + 1.0) / s else 0.0
        }
        // Each side holds at most its own length of cuts.
        val ratio = DoubleArray(n) { i ->
            val a = v[i]
            val b = v[(i + 1) % n]
            val side = hypot(b.x - a.x, b.y - a.y)
            val want = cut[i] + cut[(i + 1) % n]
            if (want > side && want > 0.0) side / want else 1.0
        }
        for (i in 0 until n) {
            val p = v[i]
            val prev = v[(i - 1 + n) % n]
            val next = v[(i + 1) % n]
            val actual = cut[i] * min(ratio[(i - 1 + n) % n], ratio[i])
            val (d1x, d1y) = unit(prev.x - p.x, prev.y - p.y)
            val (d2x, d2y) = unit(next.x - p.x, next.y - p.y)
            if (actual <= 1e-9) {
                out += p.x
                out += p.y
                include(p.x, p.y)
                continue
            }
            val t1x = p.x + d1x * actual
            val t1y = p.y + d1y * actual
            val t2x = p.x + d2x * actual
            val t2y = p.y + d2y * actual
            val halfSin = sqrt(((1.0 - cosA[i]) / 2.0).coerceAtLeast(1e-12))
            val radius = actual * sinA[i] / (1.0 + cosA[i])
            val (bx, by) = unit(d1x + d2x, d1y + d2y)
            val ccx = p.x + bx * radius / halfSin
            val ccy = p.y + by * radius / halfSin
            val start = atan2(t1y - ccy, t1x - ccx)
            var sweep = atan2(t2y - ccy, t2x - ccx) - start
            while (sweep > PI) sweep -= 2 * PI
            while (sweep < -PI) sweep += 2 * PI
            // Circular-arc cubic Bézier anchors & control points (matches Cubic.circularArc).
            val k = radius * (4.0 / 3.0) * tan(abs(sweep) / 4.0)
            include(t1x, t1y)
            include(t2x, t2y)
            include(t1x - d1x * k, t1y - d1y * k)
            include(t2x - d2x * k, t2y - d2y * k)
            val steps = max(2, (abs(sweep) / ARC_STEP_RAD).toInt() + 1)
            for (kStep in 0..steps) {
                val a = start + sweep * kStep / steps
                val x = ccx + radius * cos(a)
                val y = ccy + radius * sin(a)
                out += x
                out += y
                include(x, y)
            }
        }
        return DenseWithBounds(out.toDoubleArray(), minX, minY, maxX, maxY)
    }

    /** The linear map that took the unit circle's first two vertices to the polygon's. */
    private fun circleTransform(polygon: Polygon): DoubleArray {
        val v = polygon.vertices
        val a1 = 2.0 * PI / v.size
        val ux1 = cos(a1)
        val uy1 = sin(a1)
        val px0 = v[0].x - polygon.centerX
        val py0 = v[0].y - polygon.centerY
        val px1 = v[1].x - polygon.centerX
        val py1 = v[1].y - polygon.centerY
        // Columns: the image of (1, 0) is p0; the image of (ux1, uy1) is p1.
        val m1 = (px1 - px0 * ux1) / uy1
        val m3 = (py1 - py0 * ux1) / uy1
        return doubleArrayOf(px0, m1, py0, m3)
    }

    private fun unit(x: Double, y: Double): Pair<Double, Double> {
        val len = hypot(x, y)
        return if (len < 1e-12) 0.0 to 0.0 else (x / len) to (y / len)
    }

    /** Normalizes [polygon] as `RoundedPolygon.normalized()` (control-point bounds) and resamples it by arc length. */
    internal fun outline(polygon: Polygon): Outline {
        val result = denseOutlineWithControlBounds(polygon)
        val dense = result.dense
        val count = dense.size / 2
        val minX = result.minX
        val minY = result.minY
        val maxX = result.maxX
        val maxY = result.maxY
        val w = maxX - minX
        val h = maxY - minY
        val side = max(w, h)
        val ox = (side - w) / 2.0 - minX
        val oy = (side - h) / 2.0 - minY
        val nx = DoubleArray(count) { (dense[it * 2] + ox) / side }
        val ny = DoubleArray(count) { (dense[it * 2 + 1] + oy) / side }
        val cx = (polygon.centerX + ox) / side
        val cy = (polygon.centerY + oy) / side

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

    private fun Outline.boundsSize(): Pair<Float, Float> {
        var minX = Float.MAX_VALUE
        var minY = Float.MAX_VALUE
        var maxX = -Float.MAX_VALUE
        var maxY = -Float.MAX_VALUE
        for (i in 0 until SAMPLE_COUNT) {
            minX = min(minX, points[i * 2]); maxX = max(maxX, points[i * 2])
            minY = min(minY, points[i * 2 + 1]); maxY = max(maxY, points[i * 2 + 1])
        }
        return (maxX - minX) to (maxY - minY)
    }

    private fun Outline.maxRadius(): Float {
        var r = 0f
        for (i in 0 until SAMPLE_COUNT) {
            r = max(r, hypot(points[i * 2] - centerX, points[i * 2 + 1] - centerY))
        }
        return r
    }
}
