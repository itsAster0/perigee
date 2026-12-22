#if canImport(UIKit)
import CoreGraphics
import Foundation
import PerigeeAPI
import UIKit

/// Standard icon name -> SF Symbol mapper (outlined + filled variants) shared across
/// `PerigeeIconView`, `PerigeeIconButtonView`, `PerigeeChipView`, `PerigeeFabView`, and `PerigeeTabsView`.
public enum PerigeeIcons {
    private struct CustomSvgIcon: Sendable {
        let pathData: String
        let filledPathData: String?
        let viewBoxSize: CGFloat
        let fillOnly: Bool
    }

    private nonisolated(unsafe) static var customIcons: [String: CustomSvgIcon] = [:]
    private static let customLock = NSLock()

    /// Registers a custom SVG path icon (supporting M/L/H/V/C/S/Q/T/A/Z) under `name`.
    public static func registerSvgPath(
        name: String,
        pathData: String,
        viewBoxSize: CGFloat = 24,
        filledPathData: String? = nil,
        fillOnly: Bool = false
    ) {
        let key = normalize(name)
        customLock.lock()
        customIcons[key] = CustomSvgIcon(
            pathData: pathData,
            filledPathData: filledPathData,
            viewBoxSize: max(1, viewBoxSize),
            fillOnly: fillOnly
        )
        customLock.unlock()
    }

    public static func unregisterSvgPath(name: String) {
        let key = normalize(name)
        customLock.lock()
        customIcons.removeValue(forKey: key)
        customLock.unlock()
    }

    public static func clearCustomIcons() {
        customLock.lock()
        customIcons.removeAll()
        customLock.unlock()
    }

    private static func normalize(_ raw: String) -> String {
        raw.trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
            .replacingOccurrences(of: "_", with: "-")
    }

    public static func sfSymbolName(for raw: String, filled: Bool) -> String? {
        let norm = normalize(raw)
        let pair: (outline: String, fill: String)? = switch norm {
        case "home": ("house", "house.fill")
        case "calendar": ("calendar", "calendar")
        case "calendar-days": ("calendar.day.timeline.left", "calendar")
        case "calendar-clock": ("calendar.badge.clock", "calendar.badge.clock")
        case "calendar-minus": ("calendar.badge.minus", "calendar.badge.minus")
        case "calendar-off": ("calendar.badge.exclamationmark", "calendar.badge.exclamationmark")
        case "clock": ("clock", "clock.fill")
        case "book-open": ("book", "book.fill")
        case "book-open-text": ("book.pages", "book.pages.fill")
        case "bar-chart", "chart-column": ("chart.bar", "chart.bar.fill")
        case "columns-3": ("rectangle.split.3x1", "rectangle.split.3x1.fill")
        case "graduation-cap": ("graduationcap", "graduationcap.fill")
        case "users": ("person.2", "person.2.fill")
        case "user", "person": ("person", "person.fill")
        case "user-check": ("person.badge.checkmark", "person.badge.checkmark")
        case "layout-grid": ("square.grid.2x2", "square.grid.2x2.fill")
        case "bell", "notifications": ("bell", "bell.fill")
        case "settings": ("gearshape", "gearshape.fill")
        case "search": ("magnifyingglass", "magnifyingglass")
        case "filter": ("line.3.horizontal.decrease.circle", "line.3.horizontal.decrease.circle.fill")
        case "sparkles": ("sparkles", "sparkles")
        case "file-text": ("doc.text", "doc.text.fill")
        case "files": ("doc.on.doc", "doc.on.doc.fill")
        case "folder": ("folder", "folder.fill")
        case "globe": ("globe", "globe")
        case "mail": ("envelope", "envelope.fill")
        case "phone": ("phone", "phone.fill")
        case "lock": ("lock", "lock.fill")
        case "eye", "visibility": ("eye", "eye.fill")
        case "eye-off", "visibility-off": ("eye.slash", "eye.slash.fill")
        case "check", "done": ("checkmark", "checkmark")
        case "x", "close": ("xmark", "xmark")
        case "+", "add", "plus": ("plus", "plus")
        case "minus": ("minus", "minus")
        case "chevron-right": ("chevron.right", "chevron.right")
        case "chevron-down": ("chevron.down", "chevron.down")
        case "chevron-left": ("chevron.left", "chevron.left")
        case "chevron-up": ("chevron.up", "chevron.up")
        case "arrow-left", "back": ("arrow.left", "arrow.left")
        case "arrow-right", "forward": ("arrow.right", "arrow.right")
        case "undo-2": ("arrow.uturn.backward", "arrow.uturn.backward")
        case "refresh": ("arrow.clockwise", "arrow.clockwise")
        case "rotate-ccw": ("arrow.counterclockwise", "arrow.counterclockwise")
        case "sun": ("sun.max", "sun.max.fill")
        case "sun-medium": ("sun.min", "sun.min.fill")
        case "moon": ("moon", "moon.fill")
        case "coffee": ("cup.and.saucer", "cup.and.saucer.fill")
        case "door-open": ("door.left.hand.open", "door.left.hand.open")
        case "fingerprint", "fingerprint-pattern": ("touchid", "touchid")
        case "utensils": ("fork.knife", "fork.knife")
        case "calculator": ("plus.forwardslash.minus", "plus.forwardslash.minus")
        case "history": ("clock.arrow.circlepath", "clock.arrow.circlepath")
        case "info": ("info.circle", "info.circle.fill")
        case "alert-circle", "warning": ("exclamationmark.circle", "exclamationmark.circle.fill")
        case "triangle-alert": ("exclamationmark.triangle", "exclamationmark.triangle.fill")
        case "shield": ("shield", "shield.fill")
        case "palette": ("paintpalette", "paintpalette.fill")
        case "sliders": ("slider.horizontal.3", "slider.horizontal.3")
        case "log-out": ("rectangle.portrait.and.arrow.right", "rectangle.portrait.and.arrow.right")
        case "external-link": ("arrow.up.right.square", "arrow.up.right.square.fill")
        case "download": ("arrow.down.circle", "arrow.down.circle.fill")
        case "upload": ("arrow.up.circle", "arrow.up.circle.fill")
        case "share": ("square.and.arrow.up", "square.and.arrow.up.fill")
        case "star": ("star", "star.fill")
        case "heart": ("heart", "heart.fill")
        case "message-square": ("message", "message.fill")
        case "plug": ("powerplug", "powerplug.fill")
        case "unplug": ("bolt.slash", "bolt.slash.fill")
        case "square-activity": ("waveform.path.ecg.rectangle", "waveform.path.ecg.rectangle.fill")
        case "edit", "compose", "pencil": ("pencil", "pencil")
        case "pen-line": ("pencil.line", "pencil.line")
        case "menu": ("line.3.horizontal", "line.3.horizontal")
        case "more", "more-vertical", "more-horizontal", "ellipsis": ("ellipsis", "ellipsis")
        case "trash", "delete": ("trash", "trash.fill")
        case "copy": ("doc.on.doc", "doc.on.doc.fill")
        case "send": ("paperplane", "paperplane.fill")
        case "bookmark": ("bookmark", "bookmark.fill")
        case "map-pin": ("mappin.and.ellipse", "mappin.and.ellipse")
        case "briefcase": ("briefcase", "briefcase.fill")
        case "flask", "flask-conical": ("flask", "flask.fill")
        case "flame": ("flame", "flame.fill")
        case "camera": ("camera", "camera.fill")
        case "list": ("list.bullet", "list.bullet")
        case "list-todo": ("checklist", "checklist")
        case "bed": ("bed.double", "bed.double.fill")
        case "party-popper": ("party.popper", "party.popper.fill")
        case "flag": ("flag", "flag.fill")
        case "cloud-off": ("icloud.slash", "icloud.slash.fill")
        case "circle-user": ("person.crop.circle", "person.crop.circle.fill")
        case "calendar-range": ("calendar", "calendar")
        case "calendar-check": ("calendar.badge.checkmark", "calendar.badge.checkmark")
        case "calendar-sync": ("calendar.badge.clock", "calendar.badge.clock")
        case "bell-ring": ("bell.and.waves.left.and.right", "bell.and.waves.left.and.right.fill")
        case "bell-off": ("bell.slash", "bell.slash.fill")
        case "wrench": ("wrench.and.screwdriver", "wrench.and.screwdriver.fill")
        case "refresh-ccw": ("arrow.counterclockwise", "arrow.counterclockwise")
        case "refresh-cw": ("arrow.clockwise", "arrow.clockwise")
        case "bug": ("ladybug", "ladybug.fill")
        case "sun-moon": ("sun.max.trianglebadge.exclamationmark", "sun.max.trianglebadge.exclamationmark")
        case "vibrate": ("iphone.radiowaves.left.and.right", "iphone.radiowaves.left.and.right")
        case "zoom-in": ("plus.magnifyingglass", "plus.magnifyingglass")
        case "sliders-horizontal": ("slider.horizontal.3", "slider.horizontal.3")
        case "radio": ("dot.radiowaves.left.and.right", "dot.radiowaves.left.and.right")
        case "hash": ("number", "number")
        case "award": ("rosette", "rosette")
        case "at-sign": ("at", "at")
        case "inbox": ("tray", "tray.fill")
        case "rotate-cw": ("arrow.clockwise", "arrow.clockwise")
        default: nil
        }
        guard let pair else { return nil }
        return filled ? pair.fill : pair.outline
    }

    private static let builtinLucideSvgPaths: [String: String] = [
        "circle-user": "M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0Z M15 10a3 3 0 1 1-6 0 3 3 0 0 1 6 0Z M7 20.662V19a2 2 0 0 1 2-2h6a2 2 0 0 1 2 2v1.662",
        "calendar-range": "M8 2v4 M16 2v4 M5 4h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2Z M3 10h18 M17 14h-6 M13 18H7 M7 14h.01 M17 18h.01",
        "bell-ring": "M10.268 21a2 2 0 0 0 3.464 0 M22 8c0-2.3-.8-4.3-2-6 M3.262 15.326A1 1 0 0 0 4 17h16a1 1 0 0 0 .74-1.673C19.41 13.956 18 12.499 18 8A6 6 0 0 0 6 8c0 4.499-1.411 5.956-2.738 7.326 M4 2C2.8 3.7 2 5.7 2 8",
        "calendar-check": "M8 2v4 M16 2v4 M5 4h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2Z M3 10h18 M9 16l2 2 4-4",
        "wrench": "M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.77-3.77a6 6 0 0 1-7.94 7.94l-6.91 6.91a2.12 2.12 0 0 1-3-3l6.91-6.91a6 6 0 0 1 7.94-7.94l-3.76 3.76z",
        "refresh-ccw": "M21 12a9 9 0 0 0-9-9 9.75 9.75 0 0 0-6.74 2.74L3 8 M3 3v5h5 M3 12a9 9 0 0 0 9 9 9.75 9.75 0 0 0 6.74-2.74L21 16 M16 16h5v5",
        "refresh-cw": "M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8 M21 3v5h-5 M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16 M8 16H3v5",
        "bug": "M8 2l1.88 1.88 M14.12 3.88L16 2 M9 7.13v-1a3.003 3.003 0 1 1 6 0v1 M12 20c-3.3 0-6-2.7-6-6v-3a4 4 0 0 1 4-4h4a4 4 0 0 1 4 4v3c0 3.3-2.7 6-6 6 M12 20v-9 M6.53 9C4.6 8.8 3 7.1 3 5 M6 13H2 M3 21c0-2.1 1.7-3.9 3.8-4 M20.97 5c0 2.1-1.6 3.8-3.5 4 M22 13h-4 M17.2 17c2.1.1 3.8 1.9 3.8 4",
        "sun-moon": "M12 8a2.83 2.83 0 0 0 4 4 4 4 0 1 1-4-4 M12 2v2 M12 20v2 M4.9 4.9l1.4 1.4 M17.7 17.7l1.4 1.4 M2 12h2 M20 12h2 M6.3 17.7l-1.4 1.4 M19.1 4.9l-1.4 1.4",
        "vibrate": "M2 8l2 2-2 2 2 2-2 2 M22 8l-2 2 2 2-2 2 2 2 M9 5h6a1 1 0 0 1 1 1v12a1 1 0 0 1-1 1H9a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1Z",
        "zoom-in": "M19 11a8 8 0 1 1-16 0 8 8 0 0 1 16 0Z M21 21l-4.35-4.35 M11 8v6 M8 11h6",
        "sliders-horizontal": "M21 4h-7 M10 4H3 M21 12h-9 M8 12H3 M21 20h-5 M12 20H3 M14 2v4 M8 10v4 M16 18v4",
        "github": "M15 22v-4a4.8 4.8 0 0 0-1-3.5c3 0 6-2 6-5.5.08-1.25-.27-2.48-1-3.5.28-1.15.28-2.35 0-3.5 0 0-1 0-3 1.5-2.64-.5-5.36-.5-8 0C6 2 5 2 5 2c-.3 1.15-.3 2.35 0 3.5A5.403 5.403 0 0 0 4 9c0 3.5 3 5.5 6 5.5-.39.49-.68 1.05-.85 1.65-.17.6-.22 1.23-.15 1.85v4 M9 18c-4.51 2-5-2-7-2",
        "instagram": "M7 2h10a5 5 0 0 1 5 5v10a5 5 0 0 1-5 5H7a5 5 0 0 1-5-5V7a5 5 0 0 1 5-5Z M16 11.37A4 4 0 1 1 12.63 8 4 4 0 0 1 16 11.37Z M17.5 6.5h.01",
        "radio": "M4.9 19.1C1 15.2 1 8.8 4.9 4.9 M7.8 16.2c-2.3-2.3-2.3-6.1 0-8.5 M14 12a2 2 0 1 1-4 0 2 2 0 0 1 4 0Z M16.2 7.8c2.3 2.3 2.3 6.1 0 8.5 M19.1 4.9C23 8.8 23 15.1 19.1 19",
        "bell-off": "M10.268 21a2 2 0 0 0 3.464 0 M17 17H4a1 1 0 0 1-.74-1.673C4.59 13.956 6 12.499 6 8a6 6 0 0 1 .258-1.742 M2 2l20 20 M8.668 3.01A6 6 0 0 1 18 8c0 2.687.77 4.653 1.707 6.05",
        "calendar-sync": "M11 10v4h4 M11 14l1.535-1.605a5 5 0 0 1 8 1.5 M16 2v4 M21 18l-1.535 1.605a5 5 0 0 1-8-1.5 M21 22v-4h-4 M21 8.5V6a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h4.3 M3 10h4 M8 2v4",
        "hash": "M4 9h16 M4 15h16 M10 3L8 21 M16 3l-2 18",
        "award": "M15.477 12.89l1.515 8.526a.5.5 0 0 1-.81.47l-3.58-2.687a1 1 0 0 0-1.197 0l-3.586 2.686a.5.5 0 0 1-.81-.469l1.514-8.526 M18 8a6 6 0 1 1-12 0 6 6 0 0 1 12 0Z",
        "at-sign": "M16 12a4 4 0 1 1-8 0 4 4 0 0 1 8 0Z M16 8v5a3 3 0 0 0 6 0v-1a10 10 0 1 0-4 8",
        "inbox": "M22 12h-6l-2 3h-4l-2-3H2 M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z",
        "rotate-cw": "M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8 M21 3v5h-5",
    ]

    public static func hasInlineFilledVariant(_ svgPathData: String) -> Bool {
        svgPathData.contains("::")
    }

    @MainActor
    public static func uiImage(
        svgPathData: String,
        filled: Bool = false,
        pointSize: CGFloat = 20,
        viewBoxSize: CGFloat = 24
    ) -> UIImage? {
        let trimmed = svgPathData.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        let outlinePath: String
        let filledPath: String?
        let fillOnly: Bool
        if let range = trimmed.range(of: "::fill::") {
            outlinePath = String(trimmed[..<range.lowerBound]).trimmingCharacters(in: .whitespacesAndNewlines)
            let rhs = String(trimmed[range.upperBound...]).trimmingCharacters(in: .whitespacesAndNewlines)
            filledPath = rhs.isEmpty ? nil : rhs
            fillOnly = filled && filledPath != nil
        } else if let range = trimmed.range(of: "::") {
            outlinePath = String(trimmed[..<range.lowerBound]).trimmingCharacters(in: .whitespacesAndNewlines)
            let rhs = String(trimmed[range.upperBound...]).trimmingCharacters(in: .whitespacesAndNewlines)
            filledPath = rhs.isEmpty ? nil : rhs
            fillOnly = false
        } else {
            outlinePath = trimmed
            filledPath = nil
            fillOnly = false
        }
        let chosen = (filled ? filledPath : nil) ?? outlinePath
        guard !chosen.isEmpty else { return nil }
        return renderSvgIcon(
            pathData: chosen,
            viewBoxSize: viewBoxSize,
            pointSize: pointSize,
            filled: filled && !fillOnly,
            fillOnly: fillOnly
        )
    }

    @MainActor
    public static func uiImage(named raw: String, filled: Bool = false, pointSize: CGFloat = 20) -> UIImage? {
        let key = normalize(raw)
        customLock.lock()
        let custom = customIcons[key]
        customLock.unlock()
        if let custom {
            let d = (filled ? custom.filledPathData : nil) ?? custom.pathData
            if let img = renderSvgIcon(pathData: d, viewBoxSize: custom.viewBoxSize, pointSize: pointSize, filled: filled, fillOnly: custom.fillOnly) {
                return img
            }
        }
        let config = UIImage.SymbolConfiguration(pointSize: pointSize, weight: filled ? .semibold : .regular)
        if let mapped = sfSymbolName(for: raw, filled: filled),
           let img = UIImage(systemName: mapped, withConfiguration: config)
        {
            return img
        }
        if let lucidePath = builtinLucideSvgPaths[key],
           let img = renderSvgIcon(pathData: lucidePath, viewBoxSize: 24, pointSize: pointSize, filled: false, fillOnly: false)
        {
            return img
        }
        return UIImage(systemName: raw, withConfiguration: config)
    }

    @MainActor
    private static func renderSvgIcon(
        pathData: String,
        viewBoxSize: CGFloat,
        pointSize: CGFloat,
        filled: Bool,
        fillOnly: Bool
    ) -> UIImage? {
        let side = max(8, pointSize)
        let scale = side / max(1, viewBoxSize)
        let cgPath = parseSvgCGPath(pathData, scale: scale)
        if cgPath.isEmpty { return nil }
        let renderer = UIGraphicsImageRenderer(size: CGSize(width: side, height: side))
        let img = renderer.image { ctx in
            let cg = ctx.cgContext
            cg.setStrokeColor(UIColor.black.cgColor)
            cg.setFillColor(UIColor.black.cgColor)
            cg.setLineCap(.round)
            cg.setLineJoin(.round)
            cg.setLineWidth(max(1.4, 2.0 * scale))
            cg.addPath(cgPath)
            if fillOnly {
                cg.fillPath()
            } else if filled {
                cg.drawPath(using: .fillStroke)
            } else {
                cg.strokePath()
            }
        }
        return img.withRenderingMode(.alwaysTemplate)
    }

    internal static func parseSvgCGPath(_ data: String, scale: CGFloat) -> CGPath {
        let path = CGMutablePath()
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
                break
            }
            switch cmd {
            case "M", "m":
                guard let x = nextFloat(), let y = nextFloat() else { return path }
                cx = (cmd == "m") ? cx + x : x
                cy = (cmd == "m") ? cy + y : y
                startX = cx; startY = cy
                path.move(to: CGPoint(x: cx * scale, y: cy * scale))
                lastCmd = cmd
                cmd = (cmd == "m") ? "l" : "L"
            case "L", "l":
                guard let x = nextFloat(), let y = nextFloat() else { return path }
                cx = (cmd == "l") ? cx + x : x
                cy = (cmd == "l") ? cy + y : y
                path.addLine(to: CGPoint(x: cx * scale, y: cy * scale))
                lastCmd = cmd
            case "H", "h":
                guard let x = nextFloat() else { return path }
                cx = (cmd == "h") ? cx + x : x
                path.addLine(to: CGPoint(x: cx * scale, y: cy * scale))
                lastCmd = cmd
            case "V", "v":
                guard let y = nextFloat() else { return path }
                cy = (cmd == "v") ? cy + y : y
                path.addLine(to: CGPoint(x: cx * scale, y: cy * scale))
                lastCmd = cmd
            case "C", "c":
                guard let x1 = nextFloat(), let y1 = nextFloat(),
                      let x2 = nextFloat(), let y2 = nextFloat(),
                      let x = nextFloat(), let y = nextFloat() else { return path }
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
                      let x = nextFloat(), let y = nextFloat() else { return path }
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
                      let x = nextFloat(), let y = nextFloat() else { return path }
                let rel = cmd == "q"
                let ax1 = rel ? cx + x1 : x1, ay1 = rel ? cy + y1 : y1
                cx = rel ? cx + x : x; cy = rel ? cy + y : y
                path.addQuadCurve(
                    to: CGPoint(x: cx * scale, y: cy * scale),
                    control: CGPoint(x: ax1 * scale, y: ay1 * scale)
                )
                lastCtrlX = ax1; lastCtrlY = ay1; lastCmd = cmd
            case "T", "t":
                guard let x = nextFloat(), let y = nextFloat() else { return path }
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
                      let x = nextFloat(), let y = nextFloat() else { return path }
                let rel = cmd == "a"
                let tx = rel ? cx + x : x
                let ty = rel ? cy + y : y
                Self.appendSvgArcCubics(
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
            default:
                return path
            }
        }
        return path
    }

    /// Returns the bounding box of an SVG `d` path string in its own coordinate space (`scale = 1`).
    public static func svgPathBoundingBox(_ data: String) -> CGRect {
        parseSvgCGPath(data, scale: 1.0).boundingBoxOfPath
    }

    /// Converts an SVG elliptical arc (W3C SVG 1.1 Appendix F.6.5 & F.6.6 endpoint-to-center
    /// parameterization) into `<= 90°` cubic Bézier segments (`alpha = 4/3 * tan(dTheta / 4)`).
    private static func appendSvgArcCubics(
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

// MARK: - 20. Icon

public final class PerigeeIconView: UIView {
    public let imageView = UIImageView()
    private let fallbackLabel = UILabel()
    private var currentProps: IconProps = IconCodec.shared.initial
    private var displayScale: CGFloat = 1.0

    public override init(frame: CGRect) {
        super.init(frame: frame)
        imageView.contentMode = .scaleAspectFit
        addSubview(imageView)
        fallbackLabel.textAlignment = .center
        fallbackLabel.isHidden = true
        addSubview(fallbackLabel)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        let side = min(CGFloat(currentProps.size) * displayScale, min(bounds.width, bounds.height))
        let f = CGRect(
            x: (bounds.width - side) * 0.5,
            y: (bounds.height - side) * 0.5,
            width: side,
            height: side
        )
        imageView.frame = f
        fallbackLabel.frame = bounds
    }

    func configure(props: IconProps, theme: UIKitTheme, shared: SharedProps, node: UIKitNode) {
        currentProps = props
        displayScale = node.surroundings?.displayScale ?? 1.0
        alpha = CGFloat(max(0, min(1, shared.opacity)))
        let size = CGFloat(max(8, min(256, props.size))) * displayScale
        let inlineImage = !props.path.isEmpty
            ? PerigeeIcons.uiImage(svgPathData: props.path, filled: props.filled, pointSize: size * 0.85)
            : nil
        if let img = inlineImage ?? PerigeeIcons.uiImage(named: props.name, filled: props.filled, pointSize: size * 0.85) {
            imageView.image = img
            imageView.isHidden = false
            fallbackLabel.isHidden = true
        } else {
            imageView.image = nil
            imageView.isHidden = true
            fallbackLabel.isHidden = false
            fallbackLabel.text = String(props.name.trimmingCharacters(in: .whitespacesAndNewlines).prefix(2))
            fallbackLabel.font = UIFont.systemFont(ofSize: size * 0.7, weight: props.filled ? .bold : .medium)
        }
        applyTheme(theme)
        SharedViewStyle.applyAccessibility(
            to: self,
            shared: shared,
            node: node,
            defaultLabel: props.label,
            defaultTraits: [.image]
        )
        setNeedsLayout()
    }

    func updateAppearanceOnly(theme: UIKitTheme) {
        applyTheme(theme)
        setNeedsDisplay()
    }

    private func applyTheme(_ theme: UIKitTheme) {
        let color = currentProps.color.map(theme.resolve) ?? theme.resolve(.surface, .ink)
        imageView.tintColor = color
        fallbackLabel.textColor = color
    }
}

public final class IconUIKitBinding: UIKitComponentBinding {
    public let codec = IconCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["accessible_name"]
    public let metrics: [String: ControlMetrics] = [
        "icon": ControlMetrics(inset: Edges(start: 0, top: 0, end: 0, bottom: 0), minWidth: 24, minHeight: 24),
    ]

    public init(id: String = "@perigee/uikit-icon", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<IconProps>) -> UIView { PerigeeIconView() }
    public func updateView(_ view: UIView, scope: UIKitNodeScope<IconProps>) {
        (view as? PerigeeIconView)?.configure(props: scope.props, theme: scope.theme, shared: scope.shared, node: scope.node)
    }
    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<IconProps>) {
        (view as? PerigeeIconView)?.updateAppearanceOnly(theme: scope.theme)
    }
}

// MARK: - 21. IconButton

public final class PerigeeIconButtonView: UIButton {
    private var currentProps: IconButtonProps = IconButtonCodec.shared.initial
    private var pressHandler: (() -> Void)?

    public override init(frame: CGRect) {
        super.init(frame: frame)
        addAction(UIAction { [weak self] _ in self?.pressHandler?() }, for: .touchUpInside)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    public override var isHighlighted: Bool {
        didSet {
            if isHighlighted != oldValue, !UIAccessibility.isReduceMotionEnabled, window != nil {
                let target = (isEnabled && isHighlighted) ? CGAffineTransform(scaleX: 0.94, y: 0.94) : .identity
                UIView.animate(
                    withDuration: 0.16,
                    delay: 0,
                    usingSpringWithDamping: 0.8,
                    initialSpringVelocity: 0.4,
                    options: [.allowUserInteraction, .beginFromCurrentState]
                ) {
                    self.transform = target
                }
            }
        }
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        let side = min(bounds.width, bounds.height)
        layer.cornerRadius = currentProps.selected ? min(12, side * 0.5) : side * 0.5
    }

    func configure(props: IconButtonProps, theme: UIKitTheme, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        currentProps = props
        isEnabled = !props.disabled
        alpha = props.disabled ? 0.45 : CGFloat(max(0, min(1, shared.opacity)))
        pressHandler = { emitter.emit(IconButtonCodec.onPress()) }
        if let img = PerigeeIcons.uiImage(named: props.icon, filled: props.selected, pointSize: 20) {
            setImage(img, for: .normal)
            setTitle(nil, for: .normal)
        } else {
            setImage(nil, for: .normal)
            setTitle(String(props.icon.prefix(2)), for: .normal)
        }
        applyTheme(theme)
        var traits: UIAccessibilityTraits = [.button]
        if props.disabled { traits.insert(.notEnabled) }
        if props.selected { traits.insert(.selected) }
        SharedViewStyle.applyAccessibility(
            to: self,
            shared: shared,
            node: node,
            defaultLabel: props.label ?? props.icon,
            defaultTraits: traits
        )
        setNeedsLayout()
    }

    func updateAppearanceOnly(theme: UIKitTheme) {
        applyTheme(theme)
        setNeedsDisplay()
    }

    private func applyTheme(_ theme: UIKitTheme) {
        let accent = theme.resolve(.accent, .fill)
        let accentInk = theme.resolve(.accent, .ink)
        let surfaceInk = theme.resolve(.surface, .ink)
        let tonalFill = theme.overrides(.accent) ? accent.withAlphaComponent(0.16) : theme.palette.tonal
        let tonalInk = theme.overrides(.accent) ? accent : theme.palette.tonalInk
        let bg: UIColor
        let fg: UIColor
        let border: UIColor?
        switch currentProps.variant {
        case .standard:
            bg = currentProps.selected ? tonalFill : .clear
            fg = currentProps.selected ? tonalInk : surfaceInk
            border = nil
        case .filled:
            bg = currentProps.selected ? accent : tonalFill
            fg = currentProps.selected ? accentInk : accent
            border = nil
        case .tonal:
            bg = currentProps.selected ? accent : tonalFill
            fg = currentProps.selected ? accentInk : tonalInk
            border = nil
        case .outlined:
            bg = currentProps.selected ? surfaceInk : .clear
            fg = currentProps.selected ? theme.resolve(.surface, .fill) : surfaceInk
            border = currentProps.selected ? nil : theme.palette.outline
        }
        backgroundColor = bg
        tintColor = fg
        setTitleColor(fg, for: .normal)
        layer.borderWidth = border == nil ? 0 : 1
        layer.borderColor = border?.cgColor
    }
}

public final class IconButtonUIKitBinding: UIKitComponentBinding {
    public let codec = IconButtonCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["accessible_name", "disabled", "focus", "keyboard", "press"]
    public let variants = ["standard", "filled", "tonal", "outlined"]
    public let metrics: [String: ControlMetrics] = [
        "icon_button": ControlMetrics(inset: Edges(start: 0, top: 0, end: 0, bottom: 0), minWidth: 44, minHeight: 44),
    ]

    public init(id: String = "@perigee/uikit-icon-button", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<IconButtonProps>) -> UIView { PerigeeIconButtonView() }
    public func updateView(_ view: UIView, scope: UIKitNodeScope<IconButtonProps>) {
        (view as? PerigeeIconButtonView)?.configure(props: scope.props, theme: scope.theme, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }
    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<IconButtonProps>) {
        (view as? PerigeeIconButtonView)?.updateAppearanceOnly(theme: scope.theme)
    }
}

// MARK: - 22. Checkbox

public final class PerigeeCheckboxView: UIButton {
    private var currentProps: CheckboxProps = CheckboxCodec.shared.initial
    private var changeHandler: ((CheckboxOnChangeChecked) -> Void)?

    public override init(frame: CGRect) {
        super.init(frame: frame)
        addAction(
            UIAction { [weak self] _ in
                guard let self else { return }
                let next: CheckboxOnChangeChecked = self.currentProps.checked == .on ? .off : .on
                self.changeHandler?(next)
            },
            for: .touchUpInside
        )
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    func configure(props: CheckboxProps, theme: UIKitTheme, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        currentProps = props
        isEnabled = !props.disabled
        alpha = props.disabled ? 0.45 : CGFloat(max(0, min(1, shared.opacity)))
        changeHandler = { next in emitter.emit(CheckboxCodec.onChange(checked: next)) }

        let symbolName: String = switch props.checked {
        case .off: "square"
        case .on: "checkmark.square.fill"
        case .mixed: "minus.square.fill"
        }
        let config = UIImage.SymbolConfiguration(pointSize: 22, weight: .medium)
        setImage(UIImage(systemName: symbolName, withConfiguration: config), for: .normal)
        applyTheme(theme)

        var traits: UIAccessibilityTraits = [.button]
        if props.disabled { traits.insert(.notEnabled) }
        if props.checked == .on { traits.insert(.selected) }
        SharedViewStyle.applyAccessibility(
            to: self,
            shared: shared,
            node: node,
            defaultLabel: props.label,
            defaultTraits: traits
        )
        accessibilityValue = switch props.checked {
        case .off: "0"
        case .on: "1"
        case .mixed: "mixed"
        }
    }

    func updateAppearanceOnly(theme: UIKitTheme) {
        applyTheme(theme)
        setNeedsDisplay()
    }

    private func applyTheme(_ theme: UIKitTheme) {
        tintColor = currentProps.checked == .off ? theme.palette.outline : theme.resolve(.accent, .fill)
    }
}

public final class CheckboxUIKitBinding: UIKitComponentBinding {
    public let codec = CheckboxCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["accessible_name", "checked", "disabled", "focus", "keyboard", "toggle"]
    public let metrics: [String: ControlMetrics] = [
        "checkbox": ControlMetrics(inset: Edges(start: 0, top: 0, end: 0, bottom: 0), minWidth: 44, minHeight: 44),
    ]

    public init(id: String = "@perigee/uikit-checkbox", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<CheckboxProps>) -> UIView { PerigeeCheckboxView() }
    public func updateView(_ view: UIView, scope: UIKitNodeScope<CheckboxProps>) {
        (view as? PerigeeCheckboxView)?.configure(props: scope.props, theme: scope.theme, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }
    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<CheckboxProps>) {
        (view as? PerigeeCheckboxView)?.updateAppearanceOnly(theme: scope.theme)
    }
}

// MARK: - 23. Radio

public final class PerigeeRadioView: UIButton {
    private var currentProps: RadioProps = RadioCodec.shared.initial
    private var selectHandler: (() -> Void)?

    public override init(frame: CGRect) {
        super.init(frame: frame)
        addAction(UIAction { [weak self] _ in self?.selectHandler?() }, for: .touchUpInside)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    func configure(props: RadioProps, theme: UIKitTheme, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        currentProps = props
        isEnabled = !props.disabled
        alpha = props.disabled ? 0.45 : CGFloat(max(0, min(1, shared.opacity)))
        selectHandler = { emitter.emit(RadioCodec.onSelect()) }
        let symbolName = props.selected ? "largecircle.fill.circle" : "circle"
        let config = UIImage.SymbolConfiguration(pointSize: 22, weight: .medium)
        setImage(UIImage(systemName: symbolName, withConfiguration: config), for: .normal)
        applyTheme(theme)

        var traits: UIAccessibilityTraits = [.button]
        if props.disabled { traits.insert(.notEnabled) }
        if props.selected { traits.insert(.selected) }
        SharedViewStyle.applyAccessibility(
            to: self,
            shared: shared,
            node: node,
            defaultLabel: props.label,
            defaultTraits: traits
        )
    }

    func updateAppearanceOnly(theme: UIKitTheme) {
        applyTheme(theme)
        setNeedsDisplay()
    }

    private func applyTheme(_ theme: UIKitTheme) {
        tintColor = currentProps.selected ? theme.resolve(.accent, .fill) : theme.palette.outline
    }
}

public final class RadioUIKitBinding: UIKitComponentBinding {
    public let codec = RadioCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["accessible_name", "disabled", "focus", "keyboard", "selection"]
    public let metrics: [String: ControlMetrics] = [
        "radio": ControlMetrics(inset: Edges(start: 0, top: 0, end: 0, bottom: 0), minWidth: 44, minHeight: 44),
    ]

    public init(id: String = "@perigee/uikit-radio", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<RadioProps>) -> UIView { PerigeeRadioView() }
    public func updateView(_ view: UIView, scope: UIKitNodeScope<RadioProps>) {
        (view as? PerigeeRadioView)?.configure(props: scope.props, theme: scope.theme, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }
    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<RadioProps>) {
        (view as? PerigeeRadioView)?.updateAppearanceOnly(theme: scope.theme)
    }
}

// MARK: - 24. Chip

public final class PerigeeChipView: UIView {
    public let mainButton = UIButton(type: .system)
    public let dismissButton = UIButton(type: .system)
    private var currentProps: ChipProps = ChipCodec.shared.initial
    private var pressHandler: (() -> Void)?
    private var dismissHandler: (() -> Void)?

    public override init(frame: CGRect) {
        super.init(frame: frame)
        mainButton.titleLabel?.font = UIFont.systemFont(ofSize: 14, weight: .medium)
        mainButton.titleLabel?.lineBreakMode = .byTruncatingTail
        mainButton.addAction(UIAction { [weak self] _ in self?.pressHandler?() }, for: .touchUpInside)
        dismissButton.setImage(PerigeeIcons.uiImage(named: "x", filled: false, pointSize: 12), for: .normal)
        dismissButton.addAction(UIAction { [weak self] _ in self?.dismissHandler?() }, for: .touchUpInside)
        addSubview(mainButton)
        addSubview(dismissButton)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        let visualH = min(bounds.height, 34)
        let top = (bounds.height - visualH) * 0.5
        let dismissW: CGFloat = currentProps.dismissible ? 26 : 0
        mainButton.frame = CGRect(x: 0, y: top, width: max(1, bounds.width - dismissW), height: visualH)
        dismissButton.frame = CGRect(x: max(0, bounds.width - dismissW), y: top, width: dismissW, height: visualH)
        layer.cornerRadius = currentProps.selected ? visualH * 0.5 : min(8, visualH * 0.5)
    }

    func configure(props: ChipProps, theme: UIKitTheme, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        currentProps = props
        mainButton.setTitle(props.label, for: .normal)
        let leadIcon: String?
        if props.variant == .filter && props.selected {
            leadIcon = "check"
        } else {
            leadIcon = props.icon
        }
        if let icon = leadIcon, let img = PerigeeIcons.uiImage(named: icon, filled: props.selected, pointSize: 14) {
            mainButton.setImage(img, for: .normal)
        } else {
            mainButton.setImage(nil, for: .normal)
        }
        dismissButton.isHidden = !props.dismissible
        mainButton.isEnabled = !props.disabled
        dismissButton.isEnabled = !props.disabled
        alpha = props.disabled ? 0.45 : CGFloat(max(0, min(1, shared.opacity)))
        pressHandler = { emitter.emit(ChipCodec.onPress()) }
        dismissHandler = { emitter.emit(ChipCodec.onDismiss()) }
        applyTheme(theme)

        var traits: UIAccessibilityTraits = [.button]
        if props.disabled { traits.insert(.notEnabled) }
        if props.selected { traits.insert(.selected) }
        SharedViewStyle.applyAccessibility(
            to: mainButton,
            shared: shared,
            node: node,
            defaultLabel: props.label,
            defaultTraits: traits
        )
        setNeedsLayout()
    }

    func updateAppearanceOnly(theme: UIKitTheme) {
        applyTheme(theme)
        setNeedsDisplay()
    }

    private func applyTheme(_ theme: UIKitTheme) {
        let useAccent = theme.overrides(.accent)
        let selectedBg = useAccent ? theme.resolve(.accent, .fill) : theme.palette.tonal
        let selectedFg = useAccent ? theme.resolve(.accent, .ink) : theme.palette.tonalInk
        let bg = currentProps.selected ? selectedBg : theme.resolve(.surface, .fill)
        let fg = currentProps.selected ? selectedFg : theme.resolve(.surface, .ink)
        backgroundColor = bg
        mainButton.setTitleColor(fg, for: .normal)
        mainButton.tintColor = fg
        dismissButton.tintColor = fg
        layer.borderWidth = currentProps.selected ? 0 : 1
        layer.borderColor = currentProps.selected ? nil : theme.palette.outline.withAlphaComponent(0.5).cgColor
        clipsToBounds = true
    }
}

public final class ChipUIKitBinding: UIKitComponentBinding {
    public let codec = ChipCodec.shared
    public let id: String
    public let design: String
    public let behaviors = ["accessible_name", "disabled", "focus", "keyboard", "press"]
    public let variants = ["assist", "filter", "input", "suggestion"]
    public let metrics: [String: ControlMetrics] = [
        "chip.assist": ControlMetrics(inset: Edges(start: 16, top: 8, end: 16, bottom: 8), minWidth: 56, minHeight: 38),
        "chip.filter": ControlMetrics(inset: Edges(start: 28, top: 8, end: 16, bottom: 8), minWidth: 56, minHeight: 38),
        "chip.input": ControlMetrics(inset: Edges(start: 16, top: 8, end: 30, bottom: 8), minWidth: 56, minHeight: 38),
        "chip.suggestion": ControlMetrics(inset: Edges(start: 16, top: 8, end: 16, bottom: 8), minWidth: 56, minHeight: 38),
    ]

    public init(id: String = "@perigee/uikit-chip", design: String = BuiltinsUIKitPlugin.design) {
        self.id = id
        self.design = design
    }

    public func makeView(scope: UIKitNodeScope<ChipProps>) -> UIView { PerigeeChipView() }
    public func updateView(_ view: UIView, scope: UIKitNodeScope<ChipProps>) {
        (view as? PerigeeChipView)?.configure(props: scope.props, theme: scope.theme, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }
    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<ChipProps>) {
        (view as? PerigeeChipView)?.updateAppearanceOnly(theme: scope.theme)
    }
}
#endif
