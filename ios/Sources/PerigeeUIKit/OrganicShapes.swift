import CoreGraphics
import Foundation
import PerigeeAPI

/// The Material 3 Expressive shapes (`MaterialShapes`), built from the same vertices and corner
/// roundings as the official rounded polygons and normalized the same way. The Android renderer
/// draws the same outlines from `Material3Shapes.kt`.
///
/// Corners are circular arcs tangent to both sides, eased into them where the rounding asks for
/// smoothing. `RoundedPolygon.normalized()` fits the box around the corner cubics' control points to
/// the unit square, so the drawn outline sits up to 6% inside it.
///
/// Every outline has `sampleCount` points, starts to the right of its centre and runs clockwise, so
/// a `CAShapeLayer` can morph between any two of them.
struct OrganicShape: Sendable {
    static let sampleCount = 240

    /// Points in the unit square.
    let points: [CGPoint]
    let center: CGPoint

    static let circle = outline(circle(vertices: 10))
    private static let all: [ShapeKind: OrganicShape] = [
        .softBurst: outline(custom([(0.193, 0.277, 0.053, 0), (0.176, 0.055, 0.053, 0)], reps: 10)),
        .cookie12: outline(star(12, inner: 0.8, rounding: 0.5).rotated(-90)),
        .cookie9: outline(star(9, inner: 0.8, rounding: 0.5).rotated(-90)),
        .cookie7: outline(star(7, inner: 0.75, rounding: 0.5).rotated(-90)),
        .cookie6: outline(custom([(0.723, 0.884, 0.394, 0), (0.500, 1.099, 0.398, 0)], reps: 6)),
        .cookie4: outline(custom([(1.237, 1.236, 0.258, 0), (0.500, 0.918, 0.233, 0)], reps: 4)),
        .pentagon: outline(custom(
            [(0.500, -0.009, 0.172, 0), (1.030, 0.365, 0.164, 0), (0.828, 0.970, 0.169, 0)],
            reps: 1, mirroring: true
        )),
        .sunny: outline(star(8, inner: 0.8, rounding: 0.15)),
        .oval: outline(circle(vertices: 8).scaled(1, 0.64).rotated(-45)),
        .clover4: outline(custom([(0.500, 0.074, 0, 0), (0.725, -0.099, 0.476, 0)], reps: 4, mirroring: true)),
        .clover8: outline(custom([(0.500, 0.036, 0, 0), (0.758, -0.101, 0.209, 0)], reps: 8)),
        .diamond: outline(custom([(0.500, 1.096, 0.151, 0.524), (0.040, 0.500, 0.159, 0)], reps: 2)),
        .gem: outline(custom(
            [(0.499, 1.023, 0.241, 0.778), (-0.005, 0.792, 0.208, 0), (0.073, 0.258, 0.228, 0), (0.433, 0, 0.491, 0)],
            reps: 1, mirroring: true
        )),
        .flower: outline(custom(
            [(0.370, 0.187, 0, 0), (0.416, 0.049, 0.381, 0), (0.479, 0.001, 0.095, 0)],
            reps: 8, mirroring: true
        )),
        .burst: outline(custom([(0.500, -0.006, 0.006, 0), (0.592, 0.158, 0.006, 0)], reps: 12)),
        .heart: outline(custom(
            [(0.500, 0.268, 0.016, 0), (0.792, -0.066, 0.958, 0), (1.064, 0.276, 1, 0), (0.501, 0.946, 0.129, 0)],
            reps: 1, mirroring: true
        )),
    ]

    /// `nil` for the shapes that are plain rounded rectangles.
    static func named(_ shape: ShapeKind) -> OrganicShape? { all[shape] }

    /// The outline stretched over `bounds`, as `MaterialShapes.*.toShape()` does.
    func path(in bounds: CGRect) -> CGPath {
        let path = CGMutablePath()
        path.addLines(between: points.map {
            CGPoint(x: bounds.minX + $0.x * bounds.width, y: bounds.minY + $0.y * bounds.height)
        })
        path.closeSubpath()
        return path
    }

    // MARK: - Polygons

    private struct Vertex {
        let at: SIMD2<Double>
        let radius: Double
        let smoothing: Double
    }

    /// Two anchors and the two control points between them.
    private typealias Cubic = [SIMD2<Double>]

    /// The cubics of a rounded polygon's corners, joined by straight sides, and its centre.
    private struct Polygon {
        let cubics: [Cubic]
        let center: SIMD2<Double>

        func rotated(_ degrees: Double) -> Polygon {
            let c = cos(degrees * .pi / 180)
            let s = sin(degrees * .pi / 180)
            return mapped { SIMD2($0.x * c - $0.y * s, $0.x * s + $0.y * c) }
        }

        func scaled(_ x: Double, _ y: Double) -> Polygon { mapped { $0 * SIMD2(x, y) } }

        private func mapped(_ transform: (SIMD2<Double>) -> SIMD2<Double>) -> Polygon {
            Polygon(cubics: cubics.map { $0.map(transform) }, center: transform(center))
        }
    }

    /// `RoundedPolygon.circle`: a regular polygon around the unit circle, fully rounded.
    private static func circle(vertices count: Int) -> Polygon {
        let radius = 1 / cos(.pi / Double(count))
        let vertices = (0..<count).map { i -> Vertex in
            let a = 2 * Double.pi * Double(i) / Double(count)
            return Vertex(at: SIMD2(cos(a), sin(a)) * radius, radius: 1, smoothing: 0)
        }
        return rounded(vertices, center: .zero)
    }

    /// `RoundedPolygon.star`: outer and inner vertices alternate, all with the same rounding.
    private static func star(_ count: Int, inner: Double, rounding: Double) -> Polygon {
        let vertices = (0..<count * 2).map { i -> Vertex in
            let a = Double.pi / Double(count) * Double(i)
            return Vertex(at: SIMD2(cos(a), sin(a)) * (i % 2 == 0 ? 1 : inner), radius: rounding, smoothing: 0)
        }
        return rounded(vertices, center: .zero)
    }

    /// `MaterialShapes.customPolygon`: `(x, y, radius, smoothing)` repeated around `(0.5, 0.5)`.
    private static func custom(
        _ points: [(Double, Double, Double, Double)],
        reps: Int,
        mirroring: Bool = false
    ) -> Polygon {
        let center = SIMD2(0.5, 0.5)
        let offsets = points.map { SIMD2($0.0, $0.1) - center }
        var out: [Vertex] = []
        if mirroring {
            let angles = offsets.map { atan2($0.y, $0.x) }
            let section = Double.pi / Double(reps)
            for rep in 0..<reps * 2 {
                let forward = rep % 2 == 0
                for index in points.indices {
                    let i = forward ? index : points.count - 1 - index
                    guard i > 0 || forward else { continue }
                    let a = section * Double(rep) + (forward ? angles[i] : section - angles[i] + 2 * angles[0])
                    let at = SIMD2(cos(a), sin(a)) * length(offsets[i]) + center
                    out.append(Vertex(at: at, radius: points[i].2, smoothing: points[i].3))
                }
            }
        } else {
            for rep in 0..<reps {
                let a = 2 * Double.pi * Double(rep) / Double(reps)
                for (i, o) in offsets.enumerated() {
                    let at = SIMD2(o.x * cos(a) - o.y * sin(a), o.x * sin(a) + o.y * cos(a)) + center
                    out.append(Vertex(at: at, radius: points[i].2, smoothing: points[i].3))
                }
            }
        }
        return rounded(out, center: center)
    }

    // MARK: - Corners

    private static func length(_ v: SIMD2<Double>) -> Double { (v * v).sum().squareRoot() }

    private static func dot(_ a: SIMD2<Double>, _ b: SIMD2<Double>) -> Double { (a * b).sum() }

    private static func unit(_ v: SIMD2<Double>) -> SIMD2<Double> {
        let len = length(v)
        return len < 1e-12 ? .zero : v / len
    }

    /// Rounds every corner of the polygon through `v`, as the `RoundedPolygon` factory does.
    private static func rounded(_ v: [Vertex], center: SIMD2<Double>) -> Polygon {
        let n = v.count
        // How far along its sides each corner reaches: for its arc alone, and with its smoothing.
        let arcCut = (0..<n).map { i -> Double in
            let d1 = unit(v[(i + n - 1) % n].at - v[i].at)
            let d2 = unit(v[(i + 1) % n].at - v[i].at)
            let c = dot(d1, d2)
            let s = max(0, 1 - c * c).squareRoot()
            return s > 1e-3 ? v[i].radius * (c + 1) / s : 0
        }
        let fullCut = (0..<n).map { arcCut[$0] * (1 + v[$0].smoothing) }
        // Each side holds at most its own length of cuts. Smoothing gives way before the arcs do.
        var arcRatio = [Double](repeating: 1, count: n)
        var smoothRatio = [Double](repeating: 1, count: n)
        for i in 0..<n {
            let next = (i + 1) % n
            let side = length(v[next].at - v[i].at)
            let arcs = arcCut[i] + arcCut[next]
            let full = fullCut[i] + fullCut[next]
            if arcs > side {
                arcRatio[i] = side / arcs
                smoothRatio[i] = 0
            } else if full > side {
                smoothRatio[i] = (side - arcs) / (full - arcs)
            }
        }
        var cubics: [Cubic] = []
        for i in 0..<n {
            let side = (i + n - 1) % n
            let corner = corner(
                v[i].at,
                before: v[side].at,
                after: v[(i + 1) % n].at,
                cut: arcCut[i] * min(arcRatio[side], arcRatio[i]),
                smoothingBefore: v[i].smoothing * smoothRatio[side],
                smoothingAfter: v[i].smoothing * smoothRatio[i]
            )
            // `RoundedPolygon` starts its outline halfway along the first arc. Two cubics keep their
            // control points closer to the arc than one, which moves the box of a symmetric shape.
            if i == 0, corner.count == 3 {
                cubics += [corner[0]] + halves(corner[1]) + [corner[2]]
            } else {
                cubics += corner
            }
        }
        return Polygon(cubics: cubics, center: center)
    }

    /// The cubics of the corner at `p`: a curve easing out of one side, the arc, and a curve easing
    /// into the other. The outer two are single points without smoothing.
    private static func corner(
        _ p: SIMD2<Double>,
        before: SIMD2<Double>,
        after: SIMD2<Double>,
        cut: Double,
        smoothingBefore: Double,
        smoothingAfter: Double
    ) -> [Cubic] {
        guard cut > 1e-9 else { return [[p, p, p, p]] }
        let d1 = unit(before - p)
        let d2 = unit(after - p)
        let c = min(1, max(-1, dot(d1, d2)))
        let radius = cut * (1 - c * c).squareRoot() / (1 + c)
        let center = p + unit(d1 + d2) * (radius * radius + cut * cut).squareRoot()
        // Where the arc touches each side when nothing is smoothed.
        let t1 = p + d1 * cut
        let t2 = p + d2 * cut

        /// The curve from the side in direction `d` onto the corner's circle.
        func easing(_ d: SIMD2<Double>, _ smoothing: Double, _ touch: SIMD2<Double>, _ other: SIMD2<Double>) -> Cubic {
            let start = p + d * cut * (1 + smoothing)
            let r = unit(touch + (other - touch) * 0.5 * smoothing - center)
            let end = center + r * radius
            // The last handle is where the circle's tangent at the end crosses the side.
            let cross = dot(d, r)
            let handle = abs(cross) < 1e-9 ? touch : p + d * (dot(end - p, r) / cross)
            return [start, (start + handle * 2) / 3, handle, end]
        }

        let lead = easing(d1, smoothingBefore, t1, t2)
        let tail = easing(d2, smoothingAfter, t2, t1)
        let a = lead[3] - center
        let b = tail[3] - center
        let k = 4.0 / 3.0 * tan(atan2(a.x * b.y - a.y * b.x, dot(a, b)) / 4)
        let arc = [
            lead[3],
            lead[3] + SIMD2(-a.y, a.x) * k,
            tail[3] - SIMD2(-b.y, b.x) * k,
            tail[3],
        ]
        return [lead, arc, tail.reversed()]
    }

    /// Cubic `c` split at its midpoint.
    private static func halves(_ c: Cubic) -> [Cubic] {
        let a = (c[0] + c[1]) / 2
        let b = (c[1] + c[2]) / 2
        let d = (c[2] + c[3]) / 2
        let mid = (a + b * 2 + d) / 4
        return [[c[0], a, (a + b) / 2, mid], [mid, (b + d) / 2, d, c[3]]]
    }

    // MARK: - Outlines

    private static let cubicSteps = 48

    /// Normalizes `polygon` by the box around its control points and resamples it by arc length.
    private static func outline(_ polygon: Polygon) -> OrganicShape {
        var low = polygon.cubics[0][0]
        var high = low
        for point in polygon.cubics.joined() {
            low = pointwiseMin(low, point)
            high = pointwiseMax(high, point)
        }
        let size = high - low
        let side = max(size.x, size.y)
        let offset = (SIMD2(side, side) - size) / 2 - low
        let center = (polygon.center + offset) / side

        var dense: [SIMD2<Double>] = []
        for c in polygon.cubics {
            for step in 0...cubicSteps {
                let t = Double(step) / Double(cubicSteps)
                let u = 1 - t
                let ends = c[0] * (u * u * u) + c[3] * (t * t * t)
                let handles = c[1] * (3 * u * u * t) + c[2] * (3 * u * t * t)
                dense.append((ends + handles + offset) / side)
            }
        }
        let count = dense.count

        // Clockwise on screen (positive signed area in y-down coordinates) for every shape.
        var area = 0.0
        for i in 0..<count {
            let a = dense[i], b = dense[(i + 1) % count]
            area += a.x * b.y - b.x * a.y
        }
        if area < 0 { dense.reverse() }

        // Arc-length resampling, starting where the outline crosses angle 0 from the centre.
        var along = [0.0]
        for i in 0..<count { along.append(along[i] + length(dense[(i + 1) % count] - dense[i])) }
        let total = along[count]
        var start = 0
        var best = Double.greatestFiniteMagnitude
        for i in 0..<count where dense[i].x > center.x {
            let angle = abs(atan2(dense[i].y - center.y, dense[i].x - center.x))
            if angle < best {
                best = angle
                start = i
            }
        }
        var even: [SIMD2<Double>] = []
        var segment = start
        for k in 0..<sampleCount {
            var target = along[start] + total * Double(k) / Double(sampleCount)
            if target >= total {
                target -= total
                if segment >= start, k > 0, along[segment] > target { segment = 0 }
            }
            while segment < count - 1, along[segment + 1] < target { segment += 1 }
            let span = along[segment + 1] - along[segment]
            let f = span > 0 ? (target - along[segment]) / span : 0
            even.append(dense[segment] + (dense[(segment + 1) % count] - dense[segment]) * f)
        }

        // Even spacing steps over sharp corners, so each sample moves to the point of the outline
        // nearest to it that sticks out most from the line between its neighbours.
        var points = even
        var reach = [Double](repeating: 0, count: sampleCount)
        for i in 0..<count {
            let distance = (along[i] - along[start] + total).truncatingRemainder(dividingBy: total)
            let k = Int((distance / total * Double(sampleCount)).rounded()) % sampleCount
            let before = even[(k + sampleCount - 1) % sampleCount]
            let chord = even[(k + 1) % sampleCount] - before
            let height = abs(chord.x * (dense[i].y - before.y) - chord.y * (dense[i].x - before.x))
            if height > reach[k] {
                reach[k] = height
                points[k] = dense[i]
            }
        }
        return OrganicShape(
            points: points.map { CGPoint(x: $0.x, y: $0.y) },
            center: CGPoint(x: center.x, y: center.y)
        )
    }
}
