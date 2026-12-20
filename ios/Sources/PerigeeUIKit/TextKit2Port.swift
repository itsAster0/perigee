#if canImport(UIKit)
import CoreGraphics
import Foundation
import os.signpost
import PerigeeAPI
import UIKit

/// Cache key covering every measurement input and excluding paint color so palette switches reuse layouts.
public struct TextLayoutKey: Hashable, Sendable {
    public let spans: [MetricSpan]
    public let style: TextStyle
    public let ellipsis: Bool
    public let maxLines: Int32?
    public let densityBits: UInt64
    public let fontScaleBits: UInt64
    public let fontRevision: Int32
    public let locale: String
    public let rtl: Bool
    public let width: TextWidth
    public let align: TextAlign

    public init(
        spans: [MetricSpan],
        style: TextStyle,
        ellipsis: Bool,
        maxLines: Int32?,
        density: Double,
        fontScale: Double,
        fontRevision: Int32,
        locale: String,
        rtl: Bool,
        width: TextWidth,
        align: TextAlign = .start
    ) {
        self.spans = spans
        self.style = style
        self.ellipsis = ellipsis
        self.maxLines = maxLines
        self.densityBits = density.bitPattern
        self.fontScaleBits = fontScale.bitPattern
        self.fontRevision = fontRevision
        self.locale = locale
        self.rtl = rtl
        self.width = width
        self.align = align
    }

    public init(request: TextRequest, align: TextAlign = .start) {
        self.init(
            spans: request.spans,
            style: request.style,
            ellipsis: request.ellipsis,
            maxLines: request.maxLines,
            density: request.density,
            fontScale: request.fontScale,
            fontRevision: request.fontRevision,
            locale: request.locale,
            rtl: request.rtl,
            width: request.width,
            align: align
        )
    }
}

/// Pre-laid-out TextKit 2 object graph retained for drawing without re-measuring.
public final class CachedTextLayout: @unchecked Sendable {
    public let key: TextLayoutKey
    public let metrics: TextMetrics
    public let storage: NSTextContentStorage
    public let layoutManager: NSTextLayoutManager
    public let textContainer: NSTextContainer
    public let baseFont: UIFont
    public let scale: CGFloat
    public let spanRanges: [NSRange]

    init(
        key: TextLayoutKey,
        metrics: TextMetrics,
        storage: NSTextContentStorage,
        layoutManager: NSTextLayoutManager,
        textContainer: NSTextContainer,
        baseFont: UIFont,
        scale: CGFloat,
        spanRanges: [NSRange]
    ) {
        self.key = key
        self.metrics = metrics
        self.storage = storage
        self.layoutManager = layoutManager
        self.textContainer = textContainer
        self.baseFont = baseFont
        self.scale = scale
        self.spanRanges = spanRanges
    }

    /// Applies paint colors via TextKit 2 rendering attributes without invalidating layout, then draws.
    public func draw(in context: CGContext, defaultColor: UIColor, spanColors: [UIColor?]) {
        if let docRange = layoutManager.documentRange as NSTextRange? {
            layoutManager.setRenderingAttributes([.foregroundColor: defaultColor], for: docRange)
            for (index, range) in spanRanges.enumerated() where index < spanColors.count {
                guard let color = spanColors[index], range.length > 0 else { continue }
                if let start = storage.location(docRange.location, offsetBy: range.location),
                   let end = storage.location(start, offsetBy: range.length),
                   let textRange = NSTextRange(location: start, end: end) {
                    layoutManager.setRenderingAttributes([.foregroundColor: color], for: textRange)
                }
            }
        }
        layoutManager.enumerateTextLayoutFragments(from: nil, options: [.ensuresLayout]) { fragment in
            fragment.draw(at: fragment.layoutFragmentFrame.origin, in: context)
            return true
        }
    }
}

/// Thread-safe bounded LRU cache of TextKit 2 layouts keyed strictly by non-paint inputs.
public final class TextLayoutCache: @unchecked Sendable {
    private final class Entry {
        let key: TextLayoutKey
        var value: CachedTextLayout
        var prev: Entry?
        var next: Entry?

        init(key: TextLayoutKey, value: CachedTextLayout) {
            self.key = key
            self.value = value
        }
    }

    private let lock = NSLock()
    private let capacity: Int
    private var map: [TextLayoutKey: Entry] = [:]
    private var head: Entry?
    private var tail: Entry?

    public init(capacity: Int = 512) {
        self.capacity = max(1, capacity)
    }

    public var count: Int {
        lock.lock(); defer { lock.unlock() }
        return map.count
    }

    public func get(_ key: TextLayoutKey) -> CachedTextLayout? {
        lock.lock()
        defer { lock.unlock() }
        guard let entry = map[key] else { return nil }
        moveToFront(entry)
        return entry.value
    }

    public func put(_ key: TextLayoutKey, _ layout: CachedTextLayout) {
        lock.lock()
        defer { lock.unlock() }
        if let existing = map[key] {
            existing.value = layout
            moveToFront(existing)
            return
        }
        let entry = Entry(key: key, value: layout)
        map[key] = entry
        insertAtFront(entry)
        if map.count > capacity, let evicted = tail {
            remove(evicted)
            map.removeValue(forKey: evicted.key)
        }
    }

    public func clear() {
        lock.lock()
        defer { lock.unlock() }
        map.removeAll()
        head = nil
        tail = nil
    }

    private func moveToFront(_ entry: Entry) {
        guard head !== entry else { return }
        remove(entry)
        insertAtFront(entry)
    }

    private func insertAtFront(_ entry: Entry) {
        entry.prev = nil
        entry.next = head
        head?.prev = entry
        head = entry
        if tail == nil {
            tail = entry
        }
    }

    private func remove(_ entry: Entry) {
        let prev = entry.prev
        let next = entry.next
        prev?.next = next
        next?.prev = prev
        if head === entry { head = next }
        if tail === entry { tail = prev }
        entry.prev = nil
        entry.next = nil
    }
}

/// Off-thread TextKit 2 implementation of `TextPort` following every rule in `docs/spikes/ios-measure.md`.
///
/// - Uses `NSTextLayoutManager`, `NSTextContentStorage`, and `NSTextContainer` with `lineFragmentPadding = 0`.
/// - Sets `lineBreakStrategy = .standard`.
/// - Resolves fonts with `UIFont.preferredFont(forTextStyle:compatibleWith:)` from a captured `UITraitCollection`.
/// - Subtracts `max(0, font.leading)` from TextKit's height.
/// - Uses `.natural` base writing direction for `.content` with explicit left/right alignment.
/// - Measures at `widthPx / scale` points and caches the layout so `PerigeeTextView` draws without re-measuring.
public final class TextKit2Port: TextPort, @unchecked Sendable {
    private static let signposter = OSSignposter(subsystem: "dev.perigee.uikit", category: "measure")

    private let lock = NSLock()
    private var traitCollection: UITraitCollection
    private var validGenerations: Set<Int32>
    private let cache: TextLayoutCache

    private var _measureCalls: Int = 0
    private var _cacheHits: Int = 0
    private var _drawReuses: Int = 0

    public var measureCalls: Int {
        lock.lock(); defer { lock.unlock() }
        return _measureCalls
    }

    public var cacheHits: Int {
        lock.lock(); defer { lock.unlock() }
        return _cacheHits
    }

    public var drawReuses: Int {
        lock.lock(); defer { lock.unlock() }
        return _drawReuses
    }

    public init(
        traitCollection: UITraitCollection = UITraitCollection(preferredContentSizeCategory: .large),
        cacheCapacity: Int = 512
    ) {
        self.traitCollection = traitCollection
        self.validGenerations = []
        self.cache = TextLayoutCache(capacity: cacheCapacity)
    }

    /// Captures the latest main-thread `UITraitCollection` and registers an active metrics generation.
    public func update(traitCollection: UITraitCollection, generation: Int32? = nil) {
        lock.lock()
        self.traitCollection = traitCollection
        if let generation {
            validGenerations.insert(generation)
        }
        lock.unlock()
    }

    public func invalidateGeneration(_ generation: Int32) {
        lock.lock()
        validGenerations.remove(generation)
        lock.unlock()
    }

    public func trimCache() {
        cache.clear()
    }

    public func resetDiagnostics() {
        lock.lock()
        _measureCalls = 0
        _cacheHits = 0
        _drawReuses = 0
        lock.unlock()
    }

    public func measure(_ request: TextRequest) throws -> TextMetrics {
        let signpostID = Self.signposter.makeSignpostID()
        let state = Self.signposter.beginInterval("perigee.measure", id: signpostID, "gen=\(request.generation)")
        defer { Self.signposter.endInterval("perigee.measure", state) }

        lock.lock()
        let traits = traitCollection
        let hasGenFilter = !validGenerations.isEmpty
        let genValid = !hasGenFilter || validGenerations.contains(request.generation)
        lock.unlock()

        if !genValid {
            throw TextUnavailableError("generation \(request.generation) is no longer available")
        }

        let key = TextLayoutKey(request: request, align: .start)
        if let cached = cache.get(key) {
            lock.lock()
            _cacheHits += 1
            lock.unlock()
            return cached.metrics
        }

        let built = buildLayout(key: key, request: request, traits: traits, align: .start)
        cache.put(key, built)
        lock.lock()
        _measureCalls += 1
        lock.unlock()
        return built.metrics
    }

    /// Looks up a previously measured layout for drawing without re-measuring, or builds and caches it on miss.
    public func layoutForDrawing(
        spans: [MetricSpan],
        style: TextStyle,
        ellipsis: Bool,
        maxLines: Int32?,
        density: Double,
        fontScale: Double,
        fontRevision: Int32,
        locale: String,
        rtl: Bool,
        widthPx: Int32,
        align: TextAlign
    ) -> CachedTextLayout {
        let key = TextLayoutKey(
            spans: spans,
            style: style,
            ellipsis: ellipsis,
            maxLines: maxLines,
            density: density,
            fontScale: fontScale,
            fontRevision: fontRevision,
            locale: locale,
            rtl: rtl,
            width: .definite(widthPx),
            align: align
        )
        if let cached = cache.get(key) {
            lock.lock()
            _drawReuses += 1
            lock.unlock()
            return cached
        }
        // If measured with default `.start` alignment and drawing uses `.start`, share the exact entry.
        lock.lock()
        let traits = traitCollection
        lock.unlock()
        let request = TextRequest(
            spans: spans,
            style: style,
            ellipsis: ellipsis,
            maxLines: maxLines,
            density: density,
            fontScale: fontScale,
            fontRevision: fontRevision,
            generation: 0,
            locale: locale,
            rtl: rtl,
            width: .definite(widthPx)
        )
        let built = buildLayout(key: key, request: request, traits: traits, align: align)
        cache.put(key, built)
        lock.lock()
        _measureCalls += 1
        lock.unlock()
        return built
    }

    private func buildLayout(
        key: TextLayoutKey,
        request: TextRequest,
        traits: UITraitCollection,
        align: TextAlign
    ) -> CachedTextLayout {
        let scale = max(1.0, CGFloat(request.density))
        let baseFont = resolveFont(
            role: request.style.role,
            size: request.style.size,
            weight: request.style.weight,
            italic: false,
            fontScale: request.fontScale,
            traits: traits
        )

        let (attributed, spanRanges) = buildAttributedString(
            spans: request.spans,
            style: request.style,
            baseFont: baseFont,
            fontScale: request.fontScale,
            rtl: request.rtl,
            align: align,
            traits: traits
        )

        let containerWidthPt: CGFloat
        switch request.width {
        case let .definite(px):
            containerWidthPt = max(0, CGFloat(px) / scale)
        case .min:
            containerWidthPt = 1.0 / scale
        case .max:
            containerWidthPt = 0
        }

        let maxLinesCount: Int
        if let maxLines = request.maxLines, maxLines > 0 {
            maxLinesCount = Int(maxLines)
        } else {
            maxLinesCount = 0
        }

        let storage = NSTextContentStorage()
        let layoutManager = NSTextLayoutManager()
        let container = NSTextContainer(size: CGSize(width: containerWidthPt, height: 0))
        container.lineFragmentPadding = 0
        container.maximumNumberOfLines = maxLinesCount
        container.lineBreakMode = (maxLinesCount > 0 && request.ellipsis) ? .byTruncatingTail : .byWordWrapping
        layoutManager.textContainer = container
        storage.addTextLayoutManager(layoutManager)
        storage.attributedString = attributed
        layoutManager.ensureLayout(for: layoutManager.documentRange)

        var baselines: [Float] = []
        var lineEnds: [Int32] = []
        var maxLineWidthPt: CGFloat = 0
        var totalLines: Int32 = 0
        let totalUTF16 = attributed.length

        layoutManager.enumerateTextLayoutFragments(
            from: nil,
            options: [.ensuresLayout, .ensuresExtraLineFragment]
        ) { fragment in
            let fragmentOrigin = fragment.layoutFragmentFrame.origin
            let fragmentStartUTF16: Int
            if let docRange = layoutManager.documentRange as NSTextRange? {
                fragmentStartUTF16 = storage.offset(from: docRange.location, to: fragment.rangeInElement.location)
            } else {
                fragmentStartUTF16 = 0
            }
            for line in fragment.textLineFragments {
                let bounds = line.typographicBounds
                let baselinePt = fragmentOrigin.y + bounds.minY + line.glyphOrigin.y
                baselines.append(Float(baselinePt * scale))
                let endUTF16 = min(totalUTF16, max(0, fragmentStartUTF16 + line.characterRange.upperBound))
                lineEnds.append(Int32(endUTF16))
                let lineExtent = bounds.maxX
                if lineExtent > maxLineWidthPt {
                    maxLineWidthPt = lineExtent
                }
                totalLines += 1
            }
            return true
        }

        let rawHeightPt = layoutManager.usageBoundsForTextContainer.maxY
        // Per `docs/spikes/ios-measure.md`: subtract `max(0, font.leading)` below the last line.
        let adjustedHeightPt = max(0, rawHeightPt - max(0, baseFont.leading))

        let measuredWidthPt: CGFloat
        switch request.width {
        case let .definite(px):
            let limitPt = max(0, CGFloat(px) / scale)
            measuredWidthPt = min(maxLineWidthPt, limitPt)
        case .min, .max:
            measuredWidthPt = maxLineWidthPt
        }

        var overflow = false
        if maxLinesCount > 0 {
            if let lastEnd = lineEnds.last, Int(lastEnd) < totalUTF16 {
                overflow = true
            }
            if totalLines > Int32(maxLinesCount) {
                overflow = true
            }
        }

        let metrics = TextMetrics(
            width: Int32(ceil(measuredWidthPt * scale)),
            height: Int32(ceil(adjustedHeightPt * scale)),
            baselines: baselines,
            lineEnds: lineEnds,
            lines: totalLines,
            overflow: overflow
        )

        return CachedTextLayout(
            key: key,
            metrics: metrics,
            storage: storage,
            layoutManager: layoutManager,
            textContainer: container,
            baseFont: baseFont,
            scale: scale,
            spanRanges: spanRanges
        )
    }

    private func buildAttributedString(
        spans: [MetricSpan],
        style: TextStyle,
        baseFont: UIFont,
        fontScale: Double,
        rtl: Bool,
        align: TextAlign,
        traits: UITraitCollection
    ) -> (NSAttributedString, [NSRange]) {
        let paragraph = NSMutableParagraphStyle()
        switch style.direction {
        case .content:
            paragraph.baseWritingDirection = .natural
        case .ltr:
            paragraph.baseWritingDirection = .leftToRight
        case .rtl:
            paragraph.baseWritingDirection = .rightToLeft
        }
        switch align {
        case .start:
            paragraph.alignment = rtl ? .right : .left
        case .center:
            paragraph.alignment = .center
        case .end:
            paragraph.alignment = rtl ? .left : .right
        case .justify:
            paragraph.alignment = .justified
        }
        paragraph.lineBreakStrategy = .standard
        if let leading = style.leading, leading > 0 {
            let scaledLeading = CGFloat(leading * max(0.1, fontScale))
            paragraph.minimumLineHeight = scaledLeading
            paragraph.maximumLineHeight = scaledLeading
        }

        let result = NSMutableAttributedString()
        var ranges: [NSRange] = []
        ranges.reserveCapacity(spans.count)

        for span in spans {
            let start = result.length
            let font: UIFont
            if span.size != nil || span.weight != nil || span.italic {
                font = resolveFont(
                    role: style.role,
                    size: span.size ?? style.size,
                    weight: span.weight ?? style.weight,
                    italic: span.italic,
                    fontScale: fontScale,
                    traits: traits
                )
            } else {
                font = baseFont
            }
            var attrs: [NSAttributedString.Key: Any] = [
                .font: font,
                .paragraphStyle: paragraph,
            ]
            if let tracking = style.tracking {
                attrs[.kern] = CGFloat(tracking)
            }
            let part = NSAttributedString(string: span.text, attributes: attrs)
            result.append(part)
            ranges.append(NSRange(location: start, length: part.length))
        }

        return (result, ranges)
    }

    private func resolveFont(
        role: PerigeeAPI.TextRole,
        size: Double?,
        weight: UInt16?,
        italic: Bool,
        fontScale: Double,
        traits: UITraitCollection
    ) -> UIFont {
        let textStyle: UIFont.TextStyle
        switch role {
        case .body: textStyle = .body
        case .title: textStyle = .title2
        case .label: textStyle = .callout
        }

        let preferred = UIFont.preferredFont(forTextStyle: textStyle, compatibleWith: traits)
        let pointSize: CGFloat
        if let size {
            pointSize = max(1, CGFloat(size * max(0.1, fontScale)))
        } else {
            pointSize = preferred.pointSize
        }

        var font: UIFont
        if let weight {
            font = UIFont.systemFont(ofSize: pointSize, weight: uiFontWeight(from: weight))
        } else if size != nil {
            font = UIFont.systemFont(ofSize: pointSize, weight: role == .title ? .semibold : .regular)
        } else {
            font = preferred
        }

        if italic {
            var traitsMask = font.fontDescriptor.symbolicTraits
            traitsMask.insert(.traitItalic)
            if let descriptor = font.fontDescriptor.withSymbolicTraits(traitsMask) {
                font = UIFont(descriptor: descriptor, size: pointSize)
            }
        }
        return font
    }

    private func uiFontWeight(from cssWeight: UInt16) -> UIFont.Weight {
        switch cssWeight {
        case ..<150: return .ultraLight
        case 150..<250: return .thin
        case 250..<350: return .light
        case 350..<450: return .regular
        case 450..<550: return .medium
        case 550..<650: return .semibold
        case 650..<750: return .bold
        case 750..<850: return .heavy
        default: return .black
        }
    }
}
#endif
