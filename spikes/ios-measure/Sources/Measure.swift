import CoreText
import UIKit

struct Sample: Decodable {
    let id: String
    let script: String
    let text: String
}

struct Spec {
    let id: String
    let text: String
    let font: UIFont
    /// Physical pixels. Points are derived at the edge.
    let widthPx: Int
    let scale: CGFloat
    var rtl = false
    var maxLines = 0
    /// Negative control for the base direction rule.
    var forceLayoutDirection = false
    var strategy: NSParagraphStyle.LineBreakStrategy = .standard
    var width: CGFloat { CGFloat(widthPx) / scale }
}

/// What must agree between the measured layout and the drawn one, in points.
struct Lines: Equatable {
    /// UTF-16 offset of each line's first character within its paragraph, the only index `Text.Layout` exposes.
    var starts: [Int]
    var baselines: [CGFloat]
    var lefts: [CGFloat]
    var rights: [CGFloat]
    var height: CGFloat
}

func attributed(_ s: Spec) -> NSAttributedString {
    let p = NSMutableParagraphStyle()
    // SwiftUI takes the base direction from the content and the alignment from the layout.
    p.baseWritingDirection = s.forceLayoutDirection ? (s.rtl ? .rightToLeft : .leftToRight) : .natural
    p.alignment = s.rtl ? .right : .left
    p.lineBreakStrategy = s.strategy
    return NSAttributedString(string: s.text, attributes: [.font: s.font, .paragraphStyle: p])
}

/// TextKit 2 layout. Every object is created and used on the calling thread.
final class TextKitLayout {
    let storage = NSTextContentStorage()
    let manager = NSTextLayoutManager()
    let container: NSTextContainer
    let font: UIFont

    init(_ s: Spec) {
        font = s.font
        container = NSTextContainer(size: CGSize(width: s.width, height: 0))
        container.lineFragmentPadding = 0
        container.maximumNumberOfLines = s.maxLines
        container.lineBreakMode = s.maxLines > 0 ? .byTruncatingTail : .byWordWrapping
        manager.textContainer = container
        storage.addTextLayoutManager(manager)
        storage.attributedString = attributed(s)
        manager.ensureLayout(for: manager.documentRange)
    }

    var lines: Lines {
        var out = Lines(starts: [], baselines: [], lefts: [], rights: [], height: 0)
        manager.enumerateTextLayoutFragments(from: nil, options: [.ensuresLayout, .ensuresExtraLineFragment]) { f in
            for l in f.textLineFragments {
                let origin = f.layoutFragmentFrame.origin
                let b = l.typographicBounds
                out.starts.append(l.characterRange.lowerBound)
                out.baselines.append(origin.y + b.minY + l.glyphOrigin.y)
                out.lefts.append(origin.x + b.minX)
                out.rights.append(origin.x + b.maxX)
            }
            return true
        }
        // SwiftUI leaves out the leading below the last line.
        out.height = manager.usageBoundsForTextContainer.maxY - max(0, font.leading)
        return out
    }

    func draw(in cx: CGContext) {
        manager.enumerateTextLayoutFragments(from: nil, options: [.ensuresLayout]) { f in
            f.draw(at: f.layoutFragmentFrame.origin, in: cx)
            return true
        }
    }
}

func coreTextLines(_ s: Spec) -> Lines {
    let setter = CTFramesetterCreateWithAttributedString(attributed(s))
    let size = CTFramesetterSuggestFrameSizeWithConstraints(
        setter, CFRange(), nil, CGSize(width: s.width, height: .greatestFiniteMagnitude), nil)
    let box = CGRect(x: 0, y: 0, width: s.width, height: 100_000)
    let frame = CTFramesetterCreateFrame(setter, CFRange(), CGPath(rect: box, transform: nil), nil)
    let lines = CTFrameGetLines(frame) as! [CTLine]
    var origins = [CGPoint](repeating: .zero, count: lines.count)
    CTFrameGetLineOrigins(frame, CFRange(), &origins)
    return Lines(
        starts: lines.map { line in
            let at = CTLineGetStringRange(line).location
            return at - (s.text as NSString).paragraphRange(for: NSRange(location: at, length: 0)).location
        },
        baselines: origins.map { box.height - $0.y },
        lefts: origins.map(\.x),
        rights: zip(lines, origins).map { $1.x + CGFloat(CTLineGetTypographicBounds($0, nil, nil, nil)) },
        height: size.height)
}

func millis(_ body: () -> Void) -> Double {
    let t = DispatchTime.now().uptimeNanoseconds
    body()
    return Double(DispatchTime.now().uptimeNanoseconds - t) / 1e6
}

func report(_ name: String, _ ok: Bool?, _ detail: String = "") {
    print("SPIKE \(name) \(ok.map { $0 ? "PASS" : "FAIL" } ?? "INFO") \(detail)")
    fflush(stdout)
}
