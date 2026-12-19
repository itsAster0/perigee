import SwiftUI
import UIKit

@main
struct MeasureApp: App {
    var body: some Scene { WindowGroup { Color.white.task { await Harness().run() } } }
}

final class Recorder {
    var sizes: [Int: CGSize] = [:]
    var lines: [Int: Lines] = [:]
    var sizeCalls = 0
}

/// Proposes one exact width, the way the renderer will.
struct Exact: Layout {
    let index: Int
    let width: CGFloat
    let recorder: Recorder
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let size = subviews[0].sizeThatFits(ProposedViewSize(width: width, height: nil))
        recorder.sizeCalls += 1
        recorder.sizes[index] = size
        return CGSize(width: width, height: size.height)
    }
    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        subviews[0].place(at: bounds.origin, proposal: ProposedViewSize(width: width, height: bounds.height))
    }
}

struct Drawn: View {
    let index: Int
    let spec: Spec
    let font: Font
    let recorder: Recorder
    var body: some View {
        Exact(index: index, width: spec.width, recorder: recorder) {
            Text(verbatim: spec.text)
                .font(font)
                .lineLimit(spec.maxLines == 0 ? nil : spec.maxLines)
                .multilineTextAlignment(.leading)
                .frame(maxWidth: .infinity, alignment: .leading)
                .overlayPreferenceValue(Text.LayoutKey.self) { value in
                    GeometryReader { geo in record(value, geo) }
                }
        }
        .environment(\.layoutDirection, spec.rtl ? .rightToLeft : .leftToRight)
    }
    private func record(_ value: Text.LayoutKey.Value, _ geo: GeometryProxy) -> Color {
        var out = Lines(starts: [], baselines: [], lefts: [], rights: [], height: geo.size.height)
        for anchored in value {
            let o = geo[anchored.origin]
            let first = anchored.layout.flatMap { $0 }.flatMap(\.characterIndices).min()
            for line in anchored.layout {
                let b = line.typographicBounds
                let start = line.flatMap(\.characterIndices).min()
                out.starts.append(first.flatMap { f in start.map { f.distance(to: $0) } } ?? 0)
                out.baselines.append(o.y + b.origin.y)
                out.lefts.append(o.x + b.rect.minX)
                out.rights.append(o.x + b.rect.maxX)
            }
        }
        recorder.lines[index] = out
        return .clear
    }
}

/// The alternative renderer: TextKit 2 inside a representable.
final class TextKitView: UIView {
    var spec: Spec! { didSet { kit = TextKitLayout(spec); setNeedsDisplay() } }
    private(set) var kit: TextKitLayout!
    override init(frame: CGRect) { super.init(frame: frame); isOpaque = false }
    required init?(coder: NSCoder) { fatalError() }
    override func draw(_ rect: CGRect) { kit.draw(in: UIGraphicsGetCurrentContext()!) }
}

struct TextKitText: UIViewRepresentable {
    let index: Int
    let spec: Spec
    let recorder: Recorder
    func makeUIView(context: Context) -> TextKitView { TextKitView() }
    func updateUIView(_ v: TextKitView, context: Context) { v.spec = spec; recorder.lines[index] = v.kit.lines }
    func sizeThatFits(_ p: ProposedViewSize, uiView: TextKitView, context: Context) -> CGSize? {
        CGSize(width: p.width ?? spec.width, height: uiView.kit.lines.height)
    }
}

@MainActor
final class Harness {
    private let worker = DispatchQueue(label: "engine")
    private var window: UIWindow!
    private var scale: CGFloat = 3

    private func onWorker<T>(_ body: @escaping () -> T) async -> T {
        await withCheckedContinuation { c in worker.async { c.resume(returning: body()) } }
    }

    private func show(_ view: some View) async {
        window.rootViewController = UIHostingController(rootView: ScrollView { view }.background(.white))
        window.layoutIfNeeded()
        try? await Task.sleep(for: .milliseconds(120))
    }

    func run() async {
        let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first!
        window = UIWindow(windowScene: scene)
        window.makeKeyAndVisible()
        scale = window.traitCollection.displayScale
        let url = Bundle.main.url(forResource: "text-strings", withExtension: "json")!
        let samples = try! JSONDecoder().decode([Sample].self, from: Data(contentsOf: url))
            + [Sample(id: "neutral", script: "None", text: "(12:30 – 14:00) 9 + 3 = 12, 45% / 100")]
        report("env", nil, "scale=\(scale) os=\(UIDevice.current.systemVersion) category=\(window.traitCollection.preferredContentSizeCategory.rawValue)")
        await perf(samples)
        for category in [UIContentSizeCategory.large, .accessibilityExtraExtraExtraLarge] {
            await parity(samples, category)
        }
        await truncation(samples)
        await roles(samples)
        await stall(samples)
        await palette(samples)
        await images(samples)
        report("finished", true)
        exit(0)
    }

    private func traits(_ c: UIContentSizeCategory) -> UITraitCollection {
        window.traitCollection.modifyingTraits { $0.preferredContentSizeCategory = c }
    }

    /// Strings at their own wrap points, ±1 physical pixel.
    private func specs(_ samples: [Sample], _ t: UITraitCollection, maxLines: Int = 0) async -> [Spec] {
        let scale = scale
        return await onWorker {
            // The fonts are resolved here, off main, from the captured traits.
            let fonts = [("body", UIFont.preferredFont(forTextStyle: .body, compatibleWith: t)),
                         ("title", UIFont.preferredFont(forTextStyle: .title2, compatibleWith: t))]
            var out: [Spec] = []
            for s in samples {
                for (role, font) in fonts {
                    for rtl in [false, true] {
                        let probe = TextKitLayout(Spec(id: "", text: s.text, font: font, widthPx: Int(230 * scale), scale: scale, rtl: rtl)).lines
                        let w = zip(probe.lefts, probe.rights).map { $1 - $0 }.max()!
                        for d in -1...1 {
                            out.append(Spec(id: "\(s.id)/\(role)/\(rtl ? "rtl" : "ltr")/w\(d)", text: s.text, font: font,
                                            widthPx: Int((w * scale).rounded(.up)) + d, scale: scale, rtl: rtl, maxLines: maxLines))
                        }
                    }
                }
            }
            return out
        }
    }

    private func drawSwiftUI(_ specs: [Spec], font: ((Spec) -> Font)? = nil) async -> Recorder {
        let all = Recorder()
        for start in stride(from: 0, to: specs.count, by: 60) {
            let r = Recorder()
            let part = Array(specs[start..<min(start + 60, specs.count)].enumerated())
            await show(VStack(alignment: .leading, spacing: 0) {
                ForEach(part, id: \.offset) { i, s in
                    Drawn(index: i, spec: s, font: font?(s) ?? Font(s.font as CTFont), recorder: r)
                }
            })
            for (i, _) in part { all.lines[start + i] = r.lines[i]; all.sizes[start + i] = r.sizes[i] }
        }
        return all
    }

    private struct Tally {
        var breaks = 0, baselines = 0, height = 0, x = 0, count = 0
        var first: [String] = []
        mutating func add(_ id: String, _ a: Lines, _ b: Lines?, _ px: CGFloat, height h: CGFloat?) {
            count += 1
            guard let b else { breaks += 1; return }
            // The empty line after a trailing newline has no characters for SwiftUI to index.
            var a = a
            if a.starts.count == b.starts.count, b.starts.last == 0, b.lefts.last == b.rights.last { a.starts[a.starts.count - 1] = 0 }
            if a.starts.count != b.starts.count {
                breaks += 1
                if first.count < 6 { first.append("\(id) lines \(a.starts) vs \(b.starts)") }
            } else if zip(a.starts, b.starts).contains(where: { $0 != $1 }) {
                breaks += 1
                if first.count < 6 { first.append("\(id) starts \(a.starts) vs \(b.starts)") }
            }
            if zip(a.baselines, b.baselines).contains(where: { abs($0 - $1) > px / 2 }) {
                baselines += 1
                if first.count < 6 { first.append("\(id) baselines \(a.baselines) vs \(b.baselines)") }
            }
            if zip(a.lefts, b.lefts).contains(where: { abs($0 - $1) > px }) {
                x += 1
                if first.count < 6 { first.append("\(id) x \(a.lefts) vs \(b.lefts)") }
            }
            if let h, abs(a.height - h) > px { height += 1; if first.count < 6 { first.append("\(id) height \(a.height) vs \(h)") } }
        }
        var ok: Bool { breaks == 0 && baselines == 0 && height == 0 && x == 0 }
        var text: String { "cases=\(count) lineMismatch=\(breaks) baselineMismatch=\(baselines) heightMismatch=\(height) xMismatch=\(x) e.g. \(first)" }
    }

    private func parity(_ samples: [Sample], _ c: UIContentSizeCategory) async {
        let name = c == .large ? "default" : "ax5"
        let list = await specs(samples, traits(c))
        let kit = await onWorker { list.map { TextKitLayout($0).lines } }
        let core = await onWorker { list.map(coreTextLines) }
        let plain = await onWorker { list.map { s -> Lines in var s = s; s.strategy = []; return TextKitLayout(s).lines } }
        let rewraps = stride(from: 0, to: list.count, by: 3).filter { kit[$0].starts != kit[$0 + 1].starts }.count
        report("\(name).probe", nil, "cases=\(list.count) rewrapsAtWMinus1=\(rewraps)/\(list.count / 3) body=\(list[0].font.pointSize) title=\(list[6].font.pointSize)")
        let drawn = await drawSwiftUI(list)
        for (engine, measured) in [("textkit_standard", kit), ("textkit_no_strategy", plain), ("coretext", core)] {
            var t = Tally()
            for i in list.indices { t.add(list[i].id, measured[i], drawn.lines[i], 1 / scale, height: drawn.sizes[i]?.height) }
            report("\(name).\(engine)_vs_swiftui_text", t.ok, t.text)
        }
        // The TextKit view must draw what the worker measured.
        var t = Tally()
        for start in stride(from: 0, to: list.count, by: 60) {
            let r = Recorder()
            let part = Array(list[start..<min(start + 60, list.count)].enumerated())
            await show(VStack(alignment: .leading, spacing: 0) {
                ForEach(part, id: \.offset) { i, s in
                    Exact(index: i, width: s.width, recorder: r) { TextKitText(index: i, spec: s, recorder: r) }
                }
            })
            for (i, s) in part { t.add(s.id, kit[start + i], r.lines[i], 1 / scale, height: r.sizes[i]?.height) }
        }
        report("\(name).textkit_vs_textkit_view", t.ok, t.text)
    }

    private func truncation(_ samples: [Sample]) async {
        let list = await specs(samples, traits(.large), maxLines: 2)
        let kit = await onWorker { list.map { TextKitLayout($0).lines } }
        let drawn = await drawSwiftUI(list)
        var t = Tally()
        for i in list.indices {
            t.add(list[i].id, kit[i], drawn.lines[i], 1 / scale, height: drawn.sizes[i]?.height)
        }
        report("two_lines.textkit_vs_swiftui_text", t.ok, t.text)
    }

    /// `.font(.body)` at a Dynamic Type size, against the UIFont the worker resolved.
    private func roles(_ samples: [Sample]) async {
        for (c, size) in [(UIContentSizeCategory.large, DynamicTypeSize.large), (.accessibilityExtraExtraExtraLarge, .accessibility5)] {
            let t = traits(c)
            let scale = scale
            let list = await onWorker { () -> [Spec] in
                let f = UIFont.preferredFont(forTextStyle: .body, compatibleWith: t)
                return samples.map { Spec(id: $0.id, text: $0.text, font: f, widthPx: Int(300 * scale), scale: scale) }
            }
            let kit = await onWorker { list.map { TextKitLayout($0).lines } }
            let r = Recorder()
            await show(VStack(alignment: .leading, spacing: 0) {
                ForEach(Array(list.enumerated()), id: \.offset) { i, s in Drawn(index: i, spec: s, font: .body, recorder: r) }
            }.dynamicTypeSize(size))
            var tally = Tally()
            for i in list.indices { tally.add(list[i].id, kit[i], r.lines[i], 1 / scale, height: r.sizes[i]?.height) }
            report("role_body.\(size)", tally.ok, tally.text)
        }
        let a = UIFont.preferredFont(forTextStyle: .body, compatibleWith: traits(.accessibilityExtraExtraExtraLarge)).pointSize
        let b = UIFont.preferredFont(forTextStyle: .title2, compatibleWith: traits(.accessibilityExtraExtraExtraLarge)).pointSize
        report("per_role_scaling", nil, "body 17->\(a) (\(a / 17)) title2 22->\(b) (\(b / 22))")
    }

    private func cards(_ samples: [Sample], _ salt: String) -> [(String, String)] {
        (0..<200).map { i in
            let a = samples[i % samples.count].text, b = samples[(i * 7 + 3) % samples.count].text
            return ("\(salt)\(i) " + a.split(separator: " ").prefix(4).joined(separator: " "), "\(b) \(salt)\(i * 31)")
        }
    }

    private func perf(_ samples: [Sample]) async {
        let t = traits(.large), scale = scale
        let sets = (0..<12).map { cards(samples, "p\($0)-") }
        let out = await onWorker { () -> String in
            let body = UIFont.preferredFont(forTextStyle: .body, compatibleWith: t)
            let title = UIFont.preferredFont(forTextStyle: .title2, compatibleWith: t)
            func batch(_ c: [(String, String)], _ engine: (Spec) -> Void) -> Double {
                millis {
                    for (a, b) in c {
                        engine(Spec(id: "", text: a, font: title, widthPx: Int(340 * scale), scale: scale))
                        engine(Spec(id: "", text: b, font: body, widthPx: Int(340 * scale), scale: scale))
                    }
                }
            }
            let cold = batch(sets[0]) { _ = TextKitLayout($0).lines }
            let warm = sets[1...5].map { s in batch(s) { _ = TextKitLayout($0).lines } }.sorted()
            let ct = sets[6...10].map { s in batch(s) { _ = coreTextLines($0) } }.sorted()
            return String(format: "400 labels: textkit cold=%.1f warm median=%.1f max=%.1f | coretext median=%.1f max=%.1f ms", cold, warm[2], warm[4], ct[2], ct[4])
        }
        report("worker_time", nil, out)
    }

    private func stall(_ samples: [Sample]) async {
        let t = traits(.large), scale = scale, set = cards(samples, "stall")
        let done = DispatchSemaphore(value: 0)
        var finished = DispatchTime.now(), wasMain = true, ms = 0.0
        worker.async {
            Thread.sleep(forTimeInterval: 0.2)
            ms = millis {
                let f = UIFont.preferredFont(forTextStyle: .callout, compatibleWith: t)
                for (a, b) in set { for s in [a, b] { _ = TextKitLayout(Spec(id: "", text: s, font: f, widthPx: 900, scale: scale)).lines } }
            }
            wasMain = Thread.isMainThread
            finished = .now()
            done.signal()
        }
        Thread.sleep(forTimeInterval: 2)
        let unblocked = DispatchTime.now()
        done.wait()
        report("main_stall", !wasMain && finished < unblocked,
               String(format: "worker=%.1fms finished %.0fms before main resumed", ms, Double(unblocked.uptimeNanoseconds) / 1e6 - Double(finished.uptimeNanoseconds) / 1e6))
    }

    @Observable final class Look { var color = Color.black; var font = Font.body }

    /// Observes the look itself, like one renderer node.
    private struct Label: View {
        let text: String
        let look: Look
        var body: some View { Text(verbatim: text).font(look.font).foregroundStyle(look.color) }
    }

    private struct Rows: View {
        let texts: [String]
        let look: Look
        let recorder: Recorder
        var body: some View {
            VStack(alignment: .leading, spacing: 0) {
                ForEach(Array(texts.enumerated()), id: \.offset) { i, s in
                    Exact(index: i, width: 340, recorder: recorder) { Label(text: s, look: look) }
                }
            }
        }
    }

    private func palette(_ samples: [Sample]) async {
        let look = Look(), r = Recorder()
        await show(Rows(texts: cards(samples, "c").flatMap { [$0.0, $0.1] }, look: look, recorder: r))
        let before = r.sizes
        r.sizeCalls = 0
        look.color = .red
        try? await Task.sleep(for: .milliseconds(400))
        report("palette_only", nil, "sizeThatFits calls=\(r.sizeCalls) for 400 rows, sizes unchanged=\(r.sizes == before)")
        r.sizeCalls = 0
        look.font = .title
        try? await Task.sleep(for: .milliseconds(600))
        report("font_change_reflows", r.sizeCalls > 0 && r.sizes != before, "sizeThatFits calls=\(r.sizeCalls)")
    }

    /// Ink extents per line in rendered images, SwiftUI `Text` against the worker's TextKit layout.
    private func images(_ samples: [Sample]) async {
        let t = traits(.large), scale = scale
        for (forced, rtl, snap) in [(false, false, true), (false, true, true), (false, false, false), (true, false, true)] {
        var bad: [String] = [], identical = 0
        for s in samples {
            let spec = Spec(id: s.id, text: s.text, font: UIFont.preferredFont(forTextStyle: .body, compatibleWith: t), widthPx: Int(230 * scale), scale: scale, rtl: rtl, forceLayoutDirection: forced)
            let lines = await onWorker { TextKitLayout(spec).lines }
            let size = CGSize(width: spec.width, height: lines.height.rounded(.up))
            let format = UIGraphicsImageRendererFormat()
            format.scale = scale
            format.opaque = true
            let kit = UIGraphicsImageRenderer(size: size, format: format).image { c in
                UIColor.white.setFill(); c.fill(CGRect(origin: .zero, size: size))
                // Put the first baseline on a whole pixel, as SwiftUI does.
                let base = lines.baselines[0]
                if snap { c.cgContext.translateBy(x: 0, y: (base * scale).rounded() / scale - base) }
                TextKitLayout(spec).draw(in: c.cgContext)
            }
            let r = ImageRenderer(content: Text(verbatim: s.text).font(Font(spec.font as CTFont)).foregroundStyle(.black)
                .frame(width: size.width, height: size.height, alignment: .topLeading).background(.white)
                .environment(\.layoutDirection, rtl ? .rightToLeft : .leftToRight))
            r.scale = scale
            guard let ui = r.uiImage else { bad.append("\(s.id) no image"); continue }
            let a = ink(kit, lines), b = ink(ui, lines)
            if a.pixels == b.pixels { identical += 1 }
            let off = zip(a.boxes, b.boxes).map { max(abs($0.0 - $1.0), abs($0.1 - $1.1)) }.max() ?? 0
            if off > 1 { bad.append("\(s.id) off by \(off)px \(a.boxes) vs \(b.boxes)") }
        }
        report(forced ? "image_control_forced_direction" : "image_line_boxes.\(rtl ? "rtl" : "ltr").\(snap ? "snapped" : "unsnapped")", forced ? !bad.isEmpty : bad.isEmpty,
               "strings=\(samples.count) identicalPixels=\(identical) bad=\(bad)")
        }
    }

    private func ink(_ image: UIImage, _ lines: Lines) -> (boxes: [(Int, Int)], pixels: [UInt8]) {
        let cg = image.cgImage!, w = cg.width, h = cg.height
        var px = [UInt8](repeating: 255, count: w * h)
        let cx = CGContext(data: &px, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w,
                           space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGImageAlphaInfo.none.rawValue)!
        cx.draw(cg, in: CGRect(x: 0, y: 0, width: w, height: h))
        let boxes = lines.baselines.map { base -> (Int, Int) in
            // A band through the x-height avoids neighbours' accents and descenders.
            let y = Int(base * scale)
            var lo = w, hi = -1
            for row in max(0, y - Int(8 * scale))..<max(0, min(h, y)) {
                for col in 0..<w where px[row * w + col] < 128 { lo = min(lo, col); hi = max(hi, col) }
            }
            return (lo, hi)
        }
        return (boxes, px)
    }
}
