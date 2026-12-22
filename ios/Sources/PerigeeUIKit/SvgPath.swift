import CoreGraphics
import Foundation

/// SVG path data converted to a `CGPath`, and how well it read.
struct SvgPath {
    let path: CGPath
    /// False when malformed data stopped the parser early. `path` then holds what came before it.
    private(set) var complete = false
    /// Arcs that end where they start, which SVG draws as nothing.
    private(set) var degenerateArcs = 0

    /// Tokenizes SVG `d` path data (`M/L/H/V/C/S/Q/T/A/Z`, absolute and relative) scaled by `scale`.
    init(_ data: String, scale: CGFloat = 1) {
        let path = CGMutablePath()
        self.path = path
        let chars = Array(data.unicodeScalars)
        let n = chars.count
        var i = 0
        var cmd: UnicodeScalar = "\0"
        var cx: CGFloat = 0
        var cy: CGFloat = 0
        var startX: CGFloat = 0
        var startY: CGFloat = 0
        var lastCtrlX: CGFloat = 0
        var lastCtrlY: CGFloat = 0
        var lastCmd: UnicodeScalar = "\0"

        func skipSep() {
            while i < n && (CharacterSet.whitespacesAndNewlines.contains(chars[i]) || chars[i] == ",") {
                i += 1
            }
        }

        func nextFlag() -> Bool? {
            skipSep()
            guard i < n else { return nil }
            let ch = chars[i]
            if ch == "0" {
                i += 1
                return false
            }
            if ch == "1" {
                i += 1
                return true
            }
            return nil
        }

        func nextFloat() -> CGFloat? {
            skipSep()
            guard i < n else { return nil }
            let start = i
            if chars[i] == "+" || chars[i] == "-" { i += 1 }
            var digits = false
            while i < n && chars[i] >= "0" && chars[i] <= "9" {
                digits = true; i += 1
            }
            if i < n && chars[i] == "." {
                i += 1
                while i < n && chars[i] >= "0" && chars[i] <= "9" {
                    digits = true; i += 1
                }
            }
            guard digits else { i = start; return nil }
            if i < n && (chars[i] == "e" || chars[i] == "E") {
                let exponent = i
                i += 1
                if i < n && (chars[i] == "+" || chars[i] == "-") { i += 1 }
                let first = i
                while i < n && chars[i] >= "0" && chars[i] <= "9" { i += 1 }
                if i == first { i = exponent }
            }
            let s = String(String.UnicodeScalarView(chars[start..<i]))
            return Double(s).map { CGFloat($0) }
        }

        while i < n {
            skipSep()
            if i >= n { break }
            let ch = chars[i]
            if CharacterSet.letters.contains(ch) {
                cmd = ch
                i += 1
            } else if cmd == "\0" {
                return
            }
            switch cmd {
            case "M", "m":
                guard let x = nextFloat(), let y = nextFloat() else { return }
                cx = (cmd == "m") ? cx + x : x
                cy = (cmd == "m") ? cy + y : y
                startX = cx; startY = cy
                path.move(to: CGPoint(x: cx * scale, y: cy * scale))
                lastCmd = cmd
                cmd = (cmd == "m") ? "l" : "L"
            case "L", "l":
                guard let x = nextFloat(), let y = nextFloat() else { return }
                cx = (cmd == "l") ? cx + x : x
                cy = (cmd == "l") ? cy + y : y
                path.addLine(to: CGPoint(x: cx * scale, y: cy * scale))
                lastCmd = cmd
            case "H", "h":
                guard let x = nextFloat() else { return }
                cx = (cmd == "h") ? cx + x : x
                path.addLine(to: CGPoint(x: cx * scale, y: cy * scale))
                lastCmd = cmd
            case "V", "v":
                guard let y = nextFloat() else { return }
                cy = (cmd == "v") ? cy + y : y
                path.addLine(to: CGPoint(x: cx * scale, y: cy * scale))
                lastCmd = cmd
            case "C", "c":
                guard let x1 = nextFloat(), let y1 = nextFloat(),
                      let x2 = nextFloat(), let y2 = nextFloat(),
                      let x = nextFloat(), let y = nextFloat() else { return }
                let rel = cmd == "c"
                let ax1 = rel ? cx + x1 : x1, ay1 = rel ? cy + y1 : y1
                let ax2 = rel ? cx + x2 : x2, ay2 = rel ? cy + y2 : y2
                cx = rel ? cx + x : x; cy = rel ? cy + y : y
                path.addCurve(
                    to: CGPoint(x: cx * scale, y: cy * scale),
                    control1: CGPoint(x: ax1 * scale, y: ay1 * scale),
                    control2: CGPoint(x: ax2 * scale, y: ay2 * scale)
                )
                lastCtrlX = ax2; lastCtrlY = ay2; lastCmd = cmd
            case "S", "s":
                guard let x2 = nextFloat(), let y2 = nextFloat(),
                      let x = nextFloat(), let y = nextFloat() else { return }
                let rel = cmd == "s"
                let reflect = lastCmd == "C" || lastCmd == "c" || lastCmd == "S" || lastCmd == "s"
                let ax1 = reflect ? 2 * cx - lastCtrlX : cx
                let ay1 = reflect ? 2 * cy - lastCtrlY : cy
                let ax2 = rel ? cx + x2 : x2, ay2 = rel ? cy + y2 : y2
                cx = rel ? cx + x : x; cy = rel ? cy + y : y
                path.addCurve(
                    to: CGPoint(x: cx * scale, y: cy * scale),
                    control1: CGPoint(x: ax1 * scale, y: ay1 * scale),
                    control2: CGPoint(x: ax2 * scale, y: ay2 * scale)
                )
                lastCtrlX = ax2; lastCtrlY = ay2; lastCmd = cmd
            case "Q", "q":
                guard let x1 = nextFloat(), let y1 = nextFloat(),
                      let x = nextFloat(), let y = nextFloat() else { return }
                let rel = cmd == "q"
                let ax1 = rel ? cx + x1 : x1, ay1 = rel ? cy + y1 : y1
                cx = rel ? cx + x : x; cy = rel ? cy + y : y
                path.addQuadCurve(
                    to: CGPoint(x: cx * scale, y: cy * scale),
                    control: CGPoint(x: ax1 * scale, y: ay1 * scale)
                )
                lastCtrlX = ax1; lastCtrlY = ay1; lastCmd = cmd
            case "T", "t":
                guard let x = nextFloat(), let y = nextFloat() else { return }
                let rel = cmd == "t"
                let reflect = lastCmd == "Q" || lastCmd == "q" || lastCmd == "T" || lastCmd == "t"
                let ax1 = reflect ? 2 * cx - lastCtrlX : cx
                let ay1 = reflect ? 2 * cy - lastCtrlY : cy
                cx = rel ? cx + x : x; cy = rel ? cy + y : y
                path.addQuadCurve(
                    to: CGPoint(x: cx * scale, y: cy * scale),
                    control: CGPoint(x: ax1 * scale, y: ay1 * scale)
                )
                lastCtrlX = ax1; lastCtrlY = ay1; lastCmd = cmd
            case "A", "a":
                guard let rx = nextFloat(), let ry = nextFloat(), let rot = nextFloat(),
                      let largeArc = nextFlag(), let sweep = nextFlag(),
                      let x = nextFloat(), let y = nextFloat() else { return }
                let rel = cmd == "a"
                let tx = rel ? cx + x : x
                let ty = rel ? cy + y : y
                if tx == cx && ty == cy { degenerateArcs += 1 }
                Self.appendArcCubics(
                    to: path,
                    scale: scale,
                    x1: Double(cx),
                    y1: Double(cy),
                    rxIn: Double(rx),
                    ryIn: Double(ry),
                    xAxisRotationDeg: Double(rot),
                    largeArcFlag: largeArc,
                    sweepFlag: sweep,
                    x2: Double(tx),
                    y2: Double(ty)
                )
                cx = tx; cy = ty
                lastCtrlX = cx; lastCtrlY = cy; lastCmd = cmd
            case "Z", "z":
                path.closeSubpath()
                cx = startX; cy = startY
                lastCmd = cmd
                // Close takes no numbers, so it cannot repeat without its letter.
                cmd = "\0"
            default:
                return
            }
        }
        complete = true
    }

    /// Converts an SVG elliptical arc (W3C SVG 1.1 Appendix F.6.5 & F.6.6 endpoint-to-center
    /// parameterization) into `<= 90°` cubic Bézier segments (`alpha = 4/3 * tan(dTheta / 4)`).
    private static func appendArcCubics(
        to path: CGMutablePath,
        scale: CGFloat,
        x1: Double,
        y1: Double,
        rxIn: Double,
        ryIn: Double,
        xAxisRotationDeg: Double,
        largeArcFlag: Bool,
        sweepFlag: Bool,
        x2: Double,
        y2: Double
    ) {
        if abs(x1 - x2) < 1e-9 && abs(y1 - y2) < 1e-9 { return }
        var rx = abs(rxIn)
        var ry = abs(ryIn)
        if rx < 1e-9 || ry < 1e-9 {
            path.addLine(to: CGPoint(x: CGFloat(x2) * scale, y: CGFloat(y2) * scale))
            return
        }
        let phi = xAxisRotationDeg.truncatingRemainder(dividingBy: 360.0) * .pi / 180.0
        let cosPhi = cos(phi)
        let sinPhi = sin(phi)

        let dx2 = (x1 - x2) * 0.5
        let dy2 = (y1 - y2) * 0.5
        let x1p = cosPhi * dx2 + sinPhi * dy2
        let y1p = -sinPhi * dx2 + cosPhi * dy2

        let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry)
        if lambda > 1.0 {
            let s = sqrt(lambda)
            rx *= s
            ry *= s
        }

        let rx2 = rx * rx
        let ry2 = ry * ry
        let x1p2 = x1p * x1p
        let y1p2 = y1p * y1p
        let denom = rx2 * y1p2 + ry2 * x1p2
        let numer = max(0.0, rx2 * ry2 - denom)
        let coeff = (largeArcFlag == sweepFlag ? -1.0 : 1.0) * (denom > 1e-18 ? sqrt(numer / denom) : 0.0)
        let cxp = coeff * (rx * y1p / ry)
        let cyp = coeff * (-ry * x1p / rx)

        let cx = cosPhi * cxp - sinPhi * cyp + (x1 + x2) * 0.5
        let cy = sinPhi * cxp + cosPhi * cyp + (y1 + y2) * 0.5

        func vectorAngle(_ ux: Double, _ uy: Double, _ vx: Double, _ vy: Double) -> Double {
            let dot = ux * vx + uy * vy
            let len = sqrt((ux * ux + uy * uy) * (vx * vx + vy * vy))
            let cosA = len > 1e-18 ? max(-1.0, min(1.0, dot / len)) : 1.0
            let angle = acos(cosA)
            return (ux * vy - uy * vx < 0.0) ? -angle : angle
        }

        let ux = (x1p - cxp) / rx
        let uy = (y1p - cyp) / ry
        let vx = (-x1p - cxp) / rx
        let vy = (-y1p - cyp) / ry

        let theta1 = vectorAngle(1.0, 0.0, ux, uy)
        var dTheta = vectorAngle(ux, uy, vx, vy)
        if !sweepFlag && dTheta > 0.0 {
            dTheta -= 2.0 * .pi
        } else if sweepFlag && dTheta < 0.0 {
            dTheta += 2.0 * .pi
        }

        let segments = max(1, Int(ceil(abs(dTheta) / (.pi * 0.5))))
        let segDelta = dTheta / Double(segments)
        let alpha = (4.0 / 3.0) * tan(segDelta * 0.25)

        func mapPoint(_ ex: Double, _ ey: Double) -> CGPoint {
            let px = cx + cosPhi * (rx * ex) - sinPhi * (ry * ey)
            let py = cy + sinPhi * (rx * ex) + cosPhi * (ry * ey)
            return CGPoint(x: CGFloat(px) * scale, y: CGFloat(py) * scale)
        }

        var angle = theta1
        for seg in 0..<segments {
            let nextAngle = angle + segDelta
            let cos1 = cos(angle)
            let sin1 = sin(angle)
            let cos2 = cos(nextAngle)
            let sin2 = sin(nextAngle)
            let c1 = mapPoint(cos1 - alpha * sin1, sin1 + alpha * cos1)
            let c2 = mapPoint(cos2 + alpha * sin2, sin2 - alpha * cos2)
            let end = (seg == segments - 1)
                ? CGPoint(x: CGFloat(x2) * scale, y: CGFloat(y2) * scale)
                : mapPoint(cos2, sin2)
            path.addCurve(to: end, control1: c1, control2: c2)
            angle = nextAngle
        }
    }
}
