#if canImport(UIKit)
import CoreGraphics
import CoreText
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
    public let contentSizeCategory: String
    public let tabularNums: Bool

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
        align: TextAlign = .start,
        contentSizeCategory: String = UIContentSizeCategory.large.rawValue,
        tabularNums: Bool = false
    ) {
        self.spans = spans
        self.style = style
        self.ellipsis = ellipsis
        self.maxLines = maxLines
        self.densityBits = Double(Float(density)).bitPattern
        self.fontScaleBits = Double(Float(fontScale)).bitPattern
        self.fontRevision = fontRevision
        self.locale = locale
        self.rtl = rtl
        self.width = width
        self.align = align
        self.contentSizeCategory = contentSizeCategory
        self.tabularNums = tabularNums
    }

    public init(
        request: TextRequest,
        align: TextAlign = .start,
        contentSizeCategory: String = UIContentSizeCategory.large.rawValue,
        tabularNums: Bool? = nil
    ) {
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
            align: align,
            contentSizeCategory: contentSizeCategory,
            tabularNums: tabularNums ?? request.style.tabularNums
        )
    }

    internal var naturalKey: NaturalTextLayoutKey {
        NaturalTextLayoutKey(
            spans: spans,
            style: style,
            ellipsis: ellipsis,
            maxLines: maxLines,
            densityBits: densityBits,
            fontScaleBits: fontScaleBits,
            fontRevision: fontRevision,
            locale: locale,
            rtl: rtl,
            align: align,
            contentSizeCategory: contentSizeCategory,
            tabularNums: tabularNums
        )
    }
}

/// Cache key for unconstrained single-line (`.max`) natural-width layouts.
internal struct NaturalTextLayoutKey: Hashable, Sendable {
    let spans: [MetricSpan]
    let style: TextStyle
    let ellipsis: Bool
    let maxLines: Int32?
    let densityBits: UInt64
    let fontScaleBits: UInt64
    let fontRevision: Int32
    let locale: String
    let rtl: Bool
    let align: TextAlign
    let contentSizeCategory: String
    let tabularNums: Bool
}

/// Pre-laid-out text object graph retained for drawing without re-measuring.
/// Uses CoreText (`CTLine`) directly for plain LTR ASCII runs and TextKit 2 (`NSTextLayoutManager`)
/// for rich spans, RTL, complex scripts, and ellipsized truncation.
public final class CachedTextLayout: @unchecked Sendable {
    internal enum Backend {
        case coreText(lines: [CTLine], baselinePts: [CGFloat])
        case textKit2(storage: NSTextContentStorage, layoutManager: NSTextLayoutManager, textContainer: NSTextContainer)
    }

    public let key: TextLayoutKey
    public let metrics: TextMetrics
    public let baseFont: UIFont
    public let scale: CGFloat
    public let spanRanges: [NSRange]
    public let isLtrOrEmpty: Bool

    internal let backend: Backend
    private let drawLock = NSLock()
    private var lastDefaultColor: UIColor?
    private var lastSpanColors: [UIColor?] = []

    init(
        key: TextLayoutKey,
        metrics: TextMetrics,
        storage: NSTextContentStorage,
        layoutManager: NSTextLayoutManager,
        textContainer: NSTextContainer,
        baseFont: UIFont,
        scale: CGFloat,
        spanRanges: [NSRange],
        isLtrOrEmpty: Bool = true
    ) {
        self.key = key
        self.metrics = metrics
        self.backend = .textKit2(storage: storage, layoutManager: layoutManager, textContainer: textContainer)
        self.baseFont = baseFont
        self.scale = scale
        self.spanRanges = spanRanges
        self.isLtrOrEmpty = isLtrOrEmpty
    }

    init(
        key: TextLayoutKey,
        metrics: TextMetrics,
        ctLines: [CTLine],
        baselinePts: [CGFloat],
        baseFont: UIFont,
        scale: CGFloat,
        spanRanges: [NSRange],
        isLtrOrEmpty: Bool = true
    ) {
        self.key = key
        self.metrics = metrics
        self.backend = .coreText(lines: ctLines, baselinePts: baselinePts)
        self.baseFont = baseFont
        self.scale = scale
        self.spanRanges = spanRanges
        self.isLtrOrEmpty = isLtrOrEmpty
    }

    /// Returns `true` when this single-line natural (`.max`) layout is valid at `widthPx`.
    /// Wider containers only reuse natural layouts when alignment stays pinned to the left edge
    /// (LTR layout and LTR/empty content); RTL or auto-RTL content requires definite layout when wider.
    internal func fitsNatural(widthPx: Int32, rtl: Bool) -> Bool {
        guard metrics.lines == 1 && !metrics.overflow else { return false }
        guard metrics.width <= widthPx else { return false }
        if widthPx > metrics.width {
            return !rtl && isLtrOrEmpty
        }
        return true
    }

    /// Where the characters of a single line are, for text that rolls. Nil for anything longer.
    struct LineCells {
        /// The left edge of each UTF-16 unit, and the right end of the line.
        let edges: [CGFloat]
        let top: CGFloat
        let bottom: CGFloat
        let baseline: CGFloat
    }

    func lineCells(count: Int) -> LineCells? {
        guard metrics.lines == 1, !metrics.overflow, count > 0 else { return nil }
        switch backend {
        case let .coreText(lines, baselinePts):
            guard lines.count == 1, let line = lines.first, let baseline = baselinePts.first,
                  CTLineGetStringRange(line).length == count
            else { return nil }
            var ascent: CGFloat = 0
            var descent: CGFloat = 0
            CTLineGetTypographicBounds(line, &ascent, &descent, nil)
            return LineCells(
                edges: (0...count).map { CTLineGetOffsetForStringIndex(line, $0, nil) },
                top: baseline - ascent,
                bottom: baseline + descent,
                baseline: baseline
            )
        case let .textKit2(_, layoutManager, _):
            drawLock.lock()
            defer { drawLock.unlock() }
            var fragments: [NSTextLayoutFragment] = []
            layoutManager.enumerateTextLayoutFragments(from: nil, options: [.ensuresLayout]) {
                fragments.append($0)
                return fragments.count < 2
            }
            guard fragments.count == 1, let fragment = fragments.first,
                  fragment.textLineFragments.count == 1, let line = fragment.textLineFragments.first,
                  line.characterRange.length >= count
            else { return nil }
            let bounds = line.typographicBounds
            let origin = CGPoint(
                x: fragment.layoutFragmentFrame.minX + bounds.minX,
                y: fragment.layoutFragmentFrame.minY + bounds.minY
            )
            let start = line.characterRange.location
            var edges = (0..<count).map { origin.x + line.locationForCharacter(at: start + $0).x }
            edges.append(origin.x + bounds.width)
            return LineCells(
                edges: edges,
                top: origin.y,
                bottom: origin.y + bounds.height,
                baseline: origin.y + line.glyphOrigin.y
            )
        }
    }

    /// Applies paint colors without invalidating layout, then draws into `context`.
    public func draw(in context: CGContext, defaultColor: UIColor, spanColors: [UIColor?]) {
        switch backend {
        case let .coreText(lines, baselinePts):
            let effectiveColor = (spanColors.count == 1 ? spanColors[0] : nil) ?? defaultColor
            context.saveGState()
            context.setFillColor(effectiveColor.cgColor)
            context.textMatrix = CGAffineTransform(scaleX: 1.0, y: -1.0)
            for i in 0..<lines.count {
                context.textPosition = CGPoint(x: 0, y: baselinePts[i])
                CTLineDraw(lines[i], context)
            }
            context.restoreGState()
        case let .textKit2(storage, layoutManager, _):
            drawLock.lock()
            defer { drawLock.unlock() }
            let colorsChanged = lastDefaultColor != defaultColor || lastSpanColors != spanColors
            if colorsChanged, let docRange = layoutManager.documentRange as NSTextRange? {
                layoutManager.setRenderingAttributes([.foregroundColor: defaultColor], for: docRange)
                for (index, range) in spanRanges.enumerated() where index < spanColors.count {
                    guard let color = spanColors[index], range.length > 0 else { continue }
                    if let start = storage.location(docRange.location, offsetBy: range.location),
                       let end = storage.location(start, offsetBy: range.length),
                       let textRange = NSTextRange(location: start, end: end) {
                        layoutManager.setRenderingAttributes([.foregroundColor: color], for: textRange)
                    }
                }
                lastDefaultColor = defaultColor
                lastSpanColors = spanColors
            }
            layoutManager.enumerateTextLayoutFragments(from: nil, options: [.ensuresLayout]) { fragment in
                fragment.draw(at: fragment.layoutFragmentFrame.origin, in: context)
                return true
            }
        }
    }
}

/// Thread-safe bounded LRU cache of TextKit 2 layouts keyed strictly by non-paint inputs.
/// Keeps both definite-width and natural single-line (`.max`) entries so unconstrained measurements
/// can be reused at wider definite draw widths without re-shaping.
public final class TextLayoutCache: @unchecked Sendable {
    private final class LRUStore<K: Hashable> {
        final class Entry {
            let key: K
            var value: CachedTextLayout
            var prev: Entry?
            var next: Entry?

            init(key: K, value: CachedTextLayout) {
                self.key = key
                self.value = value
            }
        }

        private let capacity: Int
        private var map: [K: Entry] = [:]
        private var head: Entry?
        private var tail: Entry?

        init(capacity: Int) {
            self.capacity = max(1, capacity)
        }

        var count: Int { map.count }

        func get(_ key: K) -> CachedTextLayout? {
            guard let entry = map[key] else { return nil }
            moveToFront(entry)
            return entry.value
        }

        func put(_ key: K, _ layout: CachedTextLayout) {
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

        func clear() {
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

    private let lock = NSLock()
    private let definite: LRUStore<TextLayoutKey>
    private let natural: LRUStore<NaturalTextLayoutKey>

    public init(capacity: Int = 1024) {
        self.definite = LRUStore<TextLayoutKey>(capacity: capacity)
        self.natural = LRUStore<NaturalTextLayoutKey>(capacity: capacity)
    }

    public var count: Int {
        lock.lock(); defer { lock.unlock() }
        return definite.count
    }

    public var naturalCount: Int {
        lock.lock(); defer { lock.unlock() }
        return natural.count
    }

    internal func withLock<R>(_ body: () -> R) -> R {
        lock.lock()
        defer { lock.unlock() }
        return body()
    }

    internal func getUnlocked(_ key: TextLayoutKey) -> CachedTextLayout? {
        if let hit = definite.get(key) {
            return hit
        }
        if case let .definite(widthPx) = key.width {
            if let nat = natural.get(key.naturalKey), nat.fitsNatural(widthPx: widthPx, rtl: key.rtl) {
                return nat
            }
        }
        return nil
    }

    internal func putUnlocked(_ key: TextLayoutKey, _ layout: CachedTextLayout) {
        definite.put(key, layout)
        if key.width == .max && layout.metrics.lines == 1 && !layout.metrics.overflow {
            natural.put(key.naturalKey, layout)
        }
    }

    public func get(_ key: TextLayoutKey) -> CachedTextLayout? {
        lock.lock()
        defer { lock.unlock() }
        return getUnlocked(key)
    }

    public func put(_ key: TextLayoutKey, _ layout: CachedTextLayout) {
        lock.lock()
        defer { lock.unlock() }
        putUnlocked(key, layout)
    }

    public func clear() {
        lock.lock()
        defer { lock.unlock() }
        definite.clear()
        natural.clear()
    }
}

/// Off-thread TextKit 2 implementation of `TextPort` following every rule in `docs/spikes/ios-measure.md`.
///
/// - Uses `NSTextLayoutManager`, `NSTextContentStorage`, and `NSTextContainer` with `lineFragmentPadding = 0`.
/// - Sets `lineBreakStrategy = .standard`.
/// - Resolves fonts with `UIFont.preferredFont(forTextStyle:compatibleWith:)` from a captured `UITraitCollection`.
/// - Subtracts `max(0, font.leading)` from TextKit's height.
/// - Uses `.natural` base writing direction for `.content` with explicit left/right alignment.
/// - Measures at `widthPx / scale` points and caches both definite and natural single-line layouts so
///   `PerigeeTextView` draws without re-measuring.
public final class TextKit2Port: TextPort, @unchecked Sendable {
    public static let maxRetainedGenerations: Int = 64
    private static let signposter = OSSignposter(subsystem: "dev.perigee.uikit", category: "measure")

    private struct FontCacheKey: Hashable {
        let role: PerigeeAPI.TextRole
        let sizeBits: UInt64?
        let weight: UInt16?
        let italic: Bool
        let fontScaleBits: UInt64
        let category: String
        let tabularNums: Bool
    }

    private struct ParagraphCacheKey: Hashable {
        let direction: PerigeeAPI.TextDirection
        let rtl: Bool
        let align: TextAlign
        let leadingBits: UInt64?
        let fontScaleBits: UInt64
    }

    private struct LineMetricsKey: Hashable {
        let fontKey: FontCacheKey
        let leadingBits: UInt64?
        let fontScaleBits: UInt64
    }

    internal struct CoreTextLineMetrics {
        let oneLineHeightPt: CGFloat
        let lineStepPt: CGFloat
        let baseline0Pt: CGFloat
    }

    private let lock = NSLock()
    private var traitCollection: UITraitCollection
    /// Optional custom bundled font family name applied to all text roles and native text inputs.
    public let fontFamily: String?
    private var baseDensity: Double? = nil
    private var hasRegisteredGeneration: Bool = false
    private var generationOrder: [Int32] = []
    private var generationTraits: [Int32: UITraitCollection] = [:]
    private var fontCache: [FontCacheKey: UIFont] = [:]
    private var paragraphCache: [ParagraphCacheKey: NSParagraphStyle] = [:]
    private var lineMetricsCache: [LineMetricsKey: CoreTextLineMetrics] = [:]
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
        cacheCapacity: Int = 512,
        fontFamily: String? = nil
    ) {
        self.traitCollection = traitCollection
        self.fontFamily = fontFamily
        self.cache = TextLayoutCache(capacity: cacheCapacity)
    }

    /// Resolves a UIKit `UIFont` for native controls (e.g. `TextInput`) matching the active theme
    /// font family, role, weight, and font scale.
    public func resolvedControlFont(
        role: PerigeeAPI.TextRole = .body,
        size: Double? = 16,
        weight: UInt16? = 400,
        fontScale: Double = 1.0
    ) -> UIFont {
        lock.lock()
        let traits = traitCollection
        lock.unlock()
        return resolveFont(
            role: role,
            size: size,
            weight: weight,
            italic: false,
            fontScale: fontScale,
            traits: traits,
            tabularNums: false
        )
    }

    /// Number of currently retained metrics generations (bounded by `maxRetainedGenerations`).
    public var retainedGenerationCount: Int {
        lock.lock(); defer { lock.unlock() }
        return generationTraits.count
    }

    /// Captures the latest main-thread `UITraitCollection` and registers an active metrics generation
    /// within the bounded retention window (`maxRetainedGenerations`).
    public func update(traitCollection: UITraitCollection, generation: Int32? = nil) {
        lock.lock()
        self.traitCollection = traitCollection
        if let generation {
            hasRegisteredGeneration = true
            if generationTraits[generation] != nil {
                generationOrder.removeAll { $0 == generation }
            }
            generationOrder.append(generation)
            generationTraits[generation] = traitCollection
            while generationOrder.count > Self.maxRetainedGenerations {
                let evicted = generationOrder.removeFirst()
                generationTraits.removeValue(forKey: evicted)
            }
        }
        lock.unlock()
    }

    public func setBaseDensity(_ density: Double) {
        guard density.isFinite, density > 0 else { return }
        lock.lock()
        baseDensity = density
        lock.unlock()
    }

    public func invalidateGeneration(_ generation: Int32) {
        lock.lock()
        hasRegisteredGeneration = true
        generationTraits.removeValue(forKey: generation)
        generationOrder.removeAll { $0 == generation }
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
        lock.lock()
        let resolvedTraits: UITraitCollection? = hasRegisteredGeneration
            ? generationTraits[request.generation]
            : traitCollection
        lock.unlock()

        guard let traits = resolvedTraits else {
            throw TextUnavailableError("generation \(request.generation) is no longer available")
        }

        let category = traits.preferredContentSizeCategory.rawValue
        let key = TextLayoutKey(request: request, align: .start, contentSizeCategory: category)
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

    /// Batch text measurement: resolves generations and checks the cache under a single lock,
    /// then shapes larger miss sets in parallel across CPU cores using isolated TextKit 2 graphs.
    public func measureBatch(_ requests: [TextRequest]) throws -> [TextMetrics] {
        let count = requests.count
        if count == 0 { return [] }
        if count == 1 { return [try measure(requests[0])] }

        var traitsList = [UITraitCollection]()
        traitsList.reserveCapacity(count)
        var categories = [String]()
        categories.reserveCapacity(count)

        lock.lock()
        if hasRegisteredGeneration {
            var lastGen: Int32 = requests[0].generation
            guard var lastTraits = generationTraits[lastGen] else {
                lock.unlock()
                throw TextUnavailableError("generation \(lastGen) is no longer available")
            }
            var lastCat = lastTraits.preferredContentSizeCategory.rawValue
            for req in requests {
                if req.generation != lastGen {
                    lastGen = req.generation
                    guard let found = generationTraits[lastGen] else {
                        lock.unlock()
                        throw TextUnavailableError("generation \(lastGen) is no longer available")
                    }
                    lastTraits = found
                    lastCat = found.preferredContentSizeCategory.rawValue
                }
                traitsList.append(lastTraits)
                categories.append(lastCat)
            }
        } else {
            let sharedTraits = traitCollection
            let sharedCat = sharedTraits.preferredContentSizeCategory.rawValue
            for _ in 0..<count {
                traitsList.append(sharedTraits)
                categories.append(sharedCat)
            }
        }
        lock.unlock()

        var keys = [TextLayoutKey]()
        keys.reserveCapacity(count)
        for i in 0..<count {
            keys.append(TextLayoutKey(request: requests[i], align: .start, contentSizeCategory: categories[i]))
        }

        var results = [TextMetrics?](repeating: nil, count: count)
        var missIndices = [Int]()
        var hits = 0

        cache.withLock {
            for i in 0..<count {
                if let cached = cache.getUnlocked(keys[i]) {
                    results[i] = cached.metrics
                    hits += 1
                } else {
                    missIndices.append(i)
                }
            }
        }

        if missIndices.isEmpty {
            if hits > 0 {
                lock.lock()
                _cacheHits += hits
                lock.unlock()
            }
            return results.map { $0! }
        }

        // Pre-resolve shared fonts & paragraph styles serially before any parallel shaping so
        // worker threads never contend on `fontCache`, `paragraphCache`, or UIFont trait lookup.
        let missCount = missIndices.count
        lock.lock()
        let hostBase = baseDensity
        lock.unlock()
        var baseFonts = [UIFont]()
        baseFonts.reserveCapacity(missCount)
        var paragraphs = [NSParagraphStyle]()
        paragraphs.reserveCapacity(missCount)
        var lineMetricsList = [CoreTextLineMetrics]()
        lineMetricsList.reserveCapacity(missCount)
        var spanFontOverrides = [[UIFont?]]()
        spanFontOverrides.reserveCapacity(missCount)
        var scales = [CGFloat]()
        scales.reserveCapacity(missCount)
        var displayScales = [CGFloat]()
        displayScales.reserveCapacity(missCount)
        var effectiveLeadings = [CGFloat?]()
        effectiveLeadings.reserveCapacity(missCount)

        for idx in missIndices {
            let req = requests[idx]
            let traits = traitsList[idx]
            let cat = categories[idx]
            let scale = max(1.0, CGFloat(hostBase ?? req.density))
            let displayScale = max(0.5, min(3.0, CGFloat(req.density) / scale))
            let effectiveFontScale = max(0.1, req.fontScale) * Double(displayScale)
            scales.append(scale)
            displayScales.append(displayScale)
            let baseWeight = req.style.weight ?? (req.style.emphasized ? 600 : nil)
            let baseFont = cachedFont(
                role: req.style.role,
                size: req.style.size,
                weight: baseWeight,
                italic: false,
                fontScale: effectiveFontScale,
                traits: traits,
                category: cat,
                tabularNums: req.style.tabularNums
            )
            baseFonts.append(baseFont)
            let effectiveLeading: CGFloat? = if let leading = req.style.leading, leading > 0 {
                max(CGFloat(leading * effectiveFontScale), baseFont.lineHeight)
            } else {
                nil
            }
            effectiveLeadings.append(effectiveLeading)
            let para = cachedParagraphStyle(
                direction: req.style.direction,
                rtl: req.rtl,
                align: .start,
                leading: effectiveLeading.map(Double.init),
                fontScale: 1.0
            )
            paragraphs.append(para)
            let fk = FontCacheKey(
                role: req.style.role,
                sizeBits: req.style.size?.bitPattern,
                weight: baseWeight,
                italic: false,
                fontScaleBits: effectiveFontScale.bitPattern,
                category: cat,
                tabularNums: req.style.tabularNums
            )
            lineMetricsList.append(cachedCoreTextLineMetrics(
                fontKey: fk,
                baseFont: baseFont,
                paragraph: para,
                leading: effectiveLeading.map(Double.init),
                fontScale: 1.0
            ))
            var overrides: [UIFont?] = []
            var anyOverride = false
            for span in req.spans {
                if span.size != nil || span.weight != nil || span.italic {
                    anyOverride = true
                    break
                }
            }
            if anyOverride {
                overrides.reserveCapacity(req.spans.count)
                for span in req.spans {
                    if span.size != nil || span.weight != nil || span.italic {
                        overrides.append(cachedFont(
                            role: req.style.role,
                            size: span.size ?? req.style.size,
                            weight: span.weight ?? baseWeight,
                            italic: span.italic,
                            fontScale: effectiveFontScale,
                            traits: traits,
                            category: cat,
                            tabularNums: req.style.tabularNums
                        ))
                    } else {
                        overrides.append(nil)
                    }
                }
            }
            spanFontOverrides.append(overrides)
        }

        let builtLayouts = UnsafeMutablePointer<CachedTextLayout?>.allocate(capacity: missCount)
        builtLayouts.initialize(repeating: nil, count: missCount)
        defer {
            builtLayouts.deinitialize(count: missCount)
            builtLayouts.deallocate()
        }

        if missCount < 8 {
            for slot in 0..<missCount {
                let idx = missIndices[slot]
                builtLayouts[slot] = buildLayoutPrepared(
                    key: keys[idx],
                    request: requests[idx],
                    baseFont: baseFonts[slot],
                    paragraph: paragraphs[slot],
                    lineMetrics: lineMetricsList[slot],
                    spanFonts: spanFontOverrides[slot],
                    scale: scales[slot],
                    displayScale: displayScales[slot],
                    effectiveLeading: effectiveLeadings[slot]
                )
            }
        } else {
            let workers = min(missCount, max(2, min(8, ProcessInfo.processInfo.activeProcessorCount)))
            let chunk = (missCount + workers - 1) / workers
            DispatchQueue.concurrentPerform(iterations: workers) { worker in
                let start = worker * chunk
                let end = min(missCount, start + chunk)
                guard start < end else { return }
                for slot in start..<end {
                    let idx = missIndices[slot]
                    builtLayouts[slot] = buildLayoutPrepared(
                        key: keys[idx],
                        request: requests[idx],
                        baseFont: baseFonts[slot],
                        paragraph: paragraphs[slot],
                        lineMetrics: lineMetricsList[slot],
                        spanFonts: spanFontOverrides[slot],
                        scale: scales[slot],
                        displayScale: displayScales[slot],
                        effectiveLeading: effectiveLeadings[slot]
                    )
                }
            }
        }

        cache.withLock {
            for slot in 0..<missCount {
                let idx = missIndices[slot]
                let layout = builtLayouts[slot]!
                cache.putUnlocked(keys[idx], layout)
                results[idx] = layout.metrics
            }
        }

        lock.lock()
        _cacheHits += hits
        _measureCalls += missCount
        lock.unlock()

        return results.map { $0! }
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
        align: TextAlign,
        generation: Int32? = nil,
        traitCollection overrideTraits: UITraitCollection? = nil,
        tabularNums: Bool? = nil
    ) -> CachedTextLayout {
        let resolvedTabularNums = tabularNums ?? style.tabularNums
        let traits: UITraitCollection
        if let overrideTraits, overrideTraits.preferredContentSizeCategory != .unspecified {
            traits = overrideTraits
        } else {
            lock.lock()
            if let generation, let genTraits = generationTraits[generation] {
                traits = genTraits
            } else {
                traits = self.traitCollection
            }
            lock.unlock()
        }
        let category = traits.preferredContentSizeCategory.rawValue
        let clampedWidth = max(0, widthPx)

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
            width: .definite(clampedWidth),
            align: align,
            contentSizeCategory: category,
            tabularNums: resolvedTabularNums
        )
        if let cached = cache.get(key) {
            lock.lock()
            _drawReuses += 1
            lock.unlock()
            return cached
        }
        // Single-line justified text aligns identically to `.start`, so it can reuse a `.start` entry.
        if align == .justify {
            let startKey = TextLayoutKey(
                spans: spans,
                style: style,
                ellipsis: ellipsis,
                maxLines: maxLines,
                density: density,
                fontScale: fontScale,
                fontRevision: fontRevision,
                locale: locale,
                rtl: rtl,
                width: .definite(clampedWidth),
                align: .start,
                contentSizeCategory: category,
                tabularNums: resolvedTabularNums
            )
            if let cached = cache.get(startKey), cached.fitsNatural(widthPx: clampedWidth, rtl: rtl) {
                lock.lock()
                _drawReuses += 1
                lock.unlock()
                return cached
            }
        }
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
            width: .definite(clampedWidth)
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
        lock.lock()
        let hostBase = baseDensity
        lock.unlock()
        let scale = max(1.0, CGFloat(hostBase ?? request.density))
        let displayScale = max(0.5, min(3.0, CGFloat(request.density) / scale))
        let effectiveFontScale = max(0.1, request.fontScale) * Double(displayScale)
        let cat = key.contentSizeCategory
        let baseWeight = request.style.weight ?? (request.style.emphasized ? 600 : nil)
        let baseFont = cachedFont(
            role: request.style.role,
            size: request.style.size,
            weight: baseWeight,
            italic: false,
            fontScale: effectiveFontScale,
            traits: traits,
            category: cat,
            tabularNums: key.tabularNums
        )
        let effectiveLeading: CGFloat? = if let leading = request.style.leading, leading > 0 {
            max(CGFloat(leading * effectiveFontScale), baseFont.lineHeight)
        } else {
            nil
        }
        let paragraph = cachedParagraphStyle(
            direction: request.style.direction,
            rtl: request.rtl,
            align: align,
            leading: effectiveLeading.map(Double.init),
            fontScale: 1.0
        )
        var spanFonts: [UIFont?] = []
        var anyOverride = false
        for span in request.spans {
            if span.size != nil || span.weight != nil || span.italic {
                anyOverride = true
                break
            }
        }
        if anyOverride {
            spanFonts.reserveCapacity(request.spans.count)
            for span in request.spans {
                if span.size != nil || span.weight != nil || span.italic {
                    spanFonts.append(cachedFont(
                        role: request.style.role,
                        size: span.size ?? request.style.size,
                        weight: span.weight ?? baseWeight,
                        italic: span.italic,
                        fontScale: effectiveFontScale,
                        traits: traits,
                        category: cat,
                        tabularNums: key.tabularNums
                    ))
                } else {
                    spanFonts.append(nil)
                }
            }
        }
        let fk = FontCacheKey(
            role: request.style.role,
            sizeBits: request.style.size?.bitPattern,
            weight: baseWeight,
            italic: false,
            fontScaleBits: request.fontScale.bitPattern,
            category: cat,
            tabularNums: key.tabularNums
        )
        let lineMetrics = cachedCoreTextLineMetrics(
            fontKey: fk,
            baseFont: baseFont,
            paragraph: paragraph,
            leading: effectiveLeading.map(Double.init),
            fontScale: 1.0
        )
        return buildLayoutPrepared(
            key: key,
            request: request,
            baseFont: baseFont,
            paragraph: paragraph,
            lineMetrics: lineMetrics,
            spanFonts: spanFonts,
            scale: scale,
            displayScale: displayScale,
            effectiveLeading: effectiveLeading
        )
    }

    private func buildLayoutPrepared(
        key: TextLayoutKey,
        request: TextRequest,
        baseFont: UIFont,
        paragraph: NSParagraphStyle,
        lineMetrics: CoreTextLineMetrics,
        spanFonts: [UIFont?],
        scale: CGFloat,
        displayScale: CGFloat,
        effectiveLeading: CGFloat?
    ) -> CachedTextLayout {
        // Fast path: plain printable single-span LTR ASCII runs use CoreText CTTypesetter/CTLine
        // directly with TextKit 2-calibrated line height & baseline metrics.
        if abs(displayScale - 1.0) < 1e-5,
           let fast = Self.tryBuildCoreTextLayout(
               key: key,
               request: request,
               baseFont: baseFont,
               scale: scale,
               lineMetrics: lineMetrics,
               spanFonts: spanFonts
           )
        {
            return fast
        }
        let (attributed, spanRanges) = Self.buildAttributedStringPrepared(
            spans: request.spans,
            style: request.style,
            baseFont: baseFont,
            paragraph: paragraph,
            spanFonts: spanFonts,
            displayScale: displayScale,
            effectiveLeading: effectiveLeading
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

        let isLtrOrEmpty = Self.isLtrOrEmptyText(attributed.string, direction: request.style.direction)

        return CachedTextLayout(
            key: key,
            metrics: metrics,
            storage: storage,
            layoutManager: layoutManager,
            textContainer: container,
            baseFont: baseFont,
            scale: scale,
            spanRanges: spanRanges,
            isLtrOrEmpty: isLtrOrEmpty
        )
    }

    private func cachedCoreTextLineMetrics(
        fontKey: FontCacheKey,
        baseFont: UIFont,
        paragraph: NSParagraphStyle,
        leading: Double?,
        fontScale: Double
    ) -> CoreTextLineMetrics {
        let key = LineMetricsKey(fontKey: fontKey, leadingBits: leading?.bitPattern, fontScaleBits: fontScale.bitPattern)
        lock.lock()
        if let hit = lineMetricsCache[key] {
            lock.unlock()
            return hit
        }
        lock.unlock()

        // Measure 1-line and 2-line samples with TextKit 2 once per font+leading so CoreText
        // matches TextKit 2's exact line fragment heights and baseline offsets to the sub-pixel.
        func probe(_ sample: String) -> (height: CGFloat, baselines: [CGFloat]) {
            let storage = NSTextContentStorage()
            let lm = NSTextLayoutManager()
            let container = NSTextContainer(size: CGSize(width: 0, height: 0))
            container.lineFragmentPadding = 0
            lm.textContainer = container
            storage.addTextLayoutManager(lm)
            storage.attributedString = NSAttributedString(
                string: sample,
                attributes: [.font: baseFont, .paragraphStyle: paragraph]
            )
            lm.ensureLayout(for: lm.documentRange)
            var bases: [CGFloat] = []
            lm.enumerateTextLayoutFragments(from: nil, options: [.ensuresLayout]) { fragment in
                let originY = fragment.layoutFragmentFrame.origin.y
                for line in fragment.textLineFragments {
                    bases.append(originY + line.typographicBounds.minY + line.glyphOrigin.y)
                }
                return true
            }
            return (lm.usageBoundsForTextContainer.maxY, bases)
        }

        let one = probe("Ag")
        let two = probe("Ag\nAg")
        let oneLineHeightPt = one.height > 0 ? one.height : baseFont.lineHeight
        let baseline0Pt = one.baselines.first ?? baseFont.ascender
        let lineStepPt: CGFloat
        if two.baselines.count >= 2 {
            lineStepPt = two.baselines[1] - two.baselines[0]
        } else {
            lineStepPt = oneLineHeightPt
        }
        let metrics = CoreTextLineMetrics(
            oneLineHeightPt: oneLineHeightPt,
            lineStepPt: lineStepPt,
            baseline0Pt: baseline0Pt
        )
        lock.lock()
        if lineMetricsCache.count > 128 { lineMetricsCache.removeAll(keepingCapacity: true) }
        lineMetricsCache[key] = metrics
        lock.unlock()
        return metrics
    }

    private static func tryBuildCoreTextLayout(
        key: TextLayoutKey,
        request: TextRequest,
        baseFont: UIFont,
        scale: CGFloat,
        lineMetrics: CoreTextLineMetrics,
        spanFonts: [UIFont?]
    ) -> CachedTextLayout? {
        guard request.spans.count == 1,
              spanFonts.isEmpty,
              !request.rtl,
              request.style.direction != .rtl,
              key.align == .start,
              request.width != .min
        else {
            return nil
        }
        let text = request.spans[0].text
        if text.isEmpty { return nil }
        for b in text.utf8 {
            if b < 0x20 || b >= 0x7F {
                return nil
            }
        }
        let utf16Len = text.utf8.count
        var attrs: [NSAttributedString.Key: Any] = [
            .font: baseFont,
            NSAttributedString.Key(kCTForegroundColorFromContextAttributeName as String): true,
        ]
        if let tracking = request.style.tracking {
            attrs[.kern] = CGFloat(tracking)
        }
        let attr = NSAttributedString(string: text, attributes: attrs)

        let lineStep = lineMetrics.lineStepPt
        let baseline0 = lineMetrics.baseline0Pt
        let maxLinesCount: Int = (request.maxLines ?? 0) > 0 ? Int(request.maxLines!) : 0

        var ctLines: [CTLine] = []
        var baselinePts: [CGFloat] = []
        var baselines: [Float] = []
        var lineEnds: [Int32] = []
        var maxLineWidthPt: CGFloat = 0
        var overflow = false

        switch request.width {
        case .max:
            let line = CTLineCreateWithAttributedString(attr)
            let w = CGFloat(CTLineGetTypographicBounds(line, nil, nil, nil))
            ctLines.append(line)
            baselinePts.append(baseline0)
            baselines.append(Float(baseline0 * scale))
            lineEnds.append(Int32(utf16Len))
            maxLineWidthPt = max(0, w)
        case let .definite(px):
            let limitPt = max(0, CGFloat(px) / scale)
            if limitPt <= 0 { return nil }
            let typesetter = CTTypesetterCreateWithAttributedString(attr)
            var start = 0
            while start < utf16Len {
                let count = CTTypesetterSuggestLineBreak(typesetter, start, Double(limitPt))
                if count <= 0 { return nil }
                let nextStart = start + count
                if maxLinesCount > 0 && ctLines.count + 1 == maxLinesCount && nextStart < utf16Len {
                    if request.ellipsis {
                        // Fall back to TextKit 2 for exact tail-ellipsis truncation.
                        return nil
                    }
                    overflow = true
                }
                let line = CTTypesetterCreateLine(typesetter, CFRange(location: start, length: count))
                let typW = CGFloat(CTLineGetTypographicBounds(line, nil, nil, nil))
                let trailingWS = CGFloat(CTLineGetTrailingWhitespaceWidth(line))
                let visibleW = max(0, typW - trailingWS)
                let baseY = baseline0 + CGFloat(ctLines.count) * lineStep
                ctLines.append(line)
                baselinePts.append(baseY)
                baselines.append(Float(baseY * scale))
                lineEnds.append(Int32(nextStart))
                if visibleW > maxLineWidthPt {
                    maxLineWidthPt = visibleW
                }
                start = nextStart
                if overflow { break }
            }
        case .min:
            return nil
        }

        let rawHeightPt = lineMetrics.oneLineHeightPt + CGFloat(max(0, ctLines.count - 1)) * lineStep
        let adjustedHeightPt = max(0, rawHeightPt - max(0, baseFont.leading))
        let measuredWidthPt: CGFloat
        switch request.width {
        case let .definite(px):
            measuredWidthPt = min(maxLineWidthPt, max(0, CGFloat(px) / scale))
        case .max, .min:
            measuredWidthPt = maxLineWidthPt
        }

        let metrics = TextMetrics(
            width: Int32(ceil(measuredWidthPt * scale)),
            height: Int32(ceil(adjustedHeightPt * scale)),
            baselines: baselines,
            lineEnds: lineEnds,
            lines: Int32(ctLines.count),
            overflow: overflow
        )

        return CachedTextLayout(
            key: key,
            metrics: metrics,
            ctLines: ctLines,
            baselinePts: baselinePts,
            baseFont: baseFont,
            scale: scale,
            spanRanges: [NSRange(location: 0, length: utf16Len)],
            isLtrOrEmpty: true
        )
    }

    private static func isLtrOrEmptyText(_ text: String, direction: PerigeeAPI.TextDirection) -> Bool {
        switch direction {
        case .ltr:
            return true
        case .rtl:
            return false
        case .content:
            for scalar in text.unicodeScalars {
                if isStrongRTL(scalar) {
                    return false
                }
                if isStrongLTR(scalar) {
                    return true
                }
            }
            return true
        }
    }

    private static func isStrongRTL(_ scalar: UnicodeScalar) -> Bool {
        let v = scalar.value
        switch v {
        case 0x0590...0x05FF:
            // Hebrew (skip combining marks)
            return !(0x0591...0x05C7).contains(v)
        case 0x0600...0x08FF:
            // Arabic / Syriac / Thaana / NKo / Samaritan / Mandaic (skip marks & Arabic-Indic digits)
            if (0x0610...0x061A).contains(v) || (0x064B...0x065F).contains(v) || (0x0660...0x0669).contains(v) || (0x06F0...0x06F9).contains(v) {
                return false
            }
            return true
        case 0x200F, 0x202B, 0x202E, 0x2067:
            return true
        case 0xFB1D...0xFDFF, 0xFE70...0xFEFC, 0x10800...0x10FFF, 0x1E800...0x1EFFF:
            return true
        default:
            return false
        }
    }

    private static func isStrongLTR(_ scalar: UnicodeScalar) -> Bool {
        let v = scalar.value
        if v == 0x200E || v == 0x202A || v == 0x202D || v == 0x2066 {
            return true
        }
        return scalar.properties.isAlphabetic && !isStrongRTL(scalar)
    }

    private func cachedParagraphStyle(
        direction: PerigeeAPI.TextDirection,
        rtl: Bool,
        align: TextAlign,
        leading: Double?,
        fontScale: Double
    ) -> NSParagraphStyle {
        let key = ParagraphCacheKey(
            direction: direction,
            rtl: rtl,
            align: align,
            leadingBits: leading?.bitPattern,
            fontScaleBits: fontScale.bitPattern
        )
        lock.lock()
        if let hit = paragraphCache[key] {
            lock.unlock()
            return hit
        }
        lock.unlock()

        let paragraph = NSMutableParagraphStyle()
        switch direction {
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
        if let leading, leading > 0 {
            let scaledLeading = CGFloat(leading * max(0.1, fontScale))
            paragraph.minimumLineHeight = scaledLeading
            paragraph.maximumLineHeight = scaledLeading
        }
        let immutable = paragraph.copy() as! NSParagraphStyle
        lock.lock()
        if paragraphCache.count > 128 { paragraphCache.removeAll(keepingCapacity: true) }
        paragraphCache[key] = immutable
        lock.unlock()
        return immutable
    }

    private func cachedFont(
        role: PerigeeAPI.TextRole,
        size: Double?,
        weight: UInt16?,
        italic: Bool,
        fontScale: Double,
        traits: UITraitCollection,
        category: String,
        tabularNums: Bool
    ) -> UIFont {
        let key = FontCacheKey(
            role: role,
            sizeBits: size?.bitPattern,
            weight: weight,
            italic: italic,
            fontScaleBits: fontScale.bitPattern,
            category: category,
            tabularNums: tabularNums
        )
        lock.lock()
        if let hit = fontCache[key] {
            lock.unlock()
            return hit
        }
        lock.unlock()

        let resolved = resolveFont(
            role: role,
            size: size,
            weight: weight,
            italic: italic,
            fontScale: fontScale,
            traits: traits,
            tabularNums: tabularNums
        )
        lock.lock()
        if fontCache.count > 128 { fontCache.removeAll(keepingCapacity: true) }
        fontCache[key] = resolved
        lock.unlock()
        return resolved
    }

    private static func buildAttributedStringPrepared(
        spans: [MetricSpan],
        style: TextStyle,
        baseFont: UIFont,
        paragraph: NSParagraphStyle,
        spanFonts: [UIFont?],
        displayScale: CGFloat,
        effectiveLeading: CGFloat?
    ) -> (NSAttributedString, [NSRange]) {
        if spans.count == 1 {
            let font = (!spanFonts.isEmpty ? spanFonts[0] : nil) ?? baseFont
            var attrs: [NSAttributedString.Key: Any] = [
                .font: font,
                .paragraphStyle: paragraph,
            ]
            if let effectiveLeading, effectiveLeading > font.lineHeight {
                attrs[.baselineOffset] = (effectiveLeading - font.lineHeight) * 0.5
            }
            if let tracking = style.tracking {
                attrs[.kern] = CGFloat(tracking) * displayScale
            }
            let attr = NSAttributedString(string: spans[0].text, attributes: attrs)
            return (attr, [NSRange(location: 0, length: attr.length)])
        }

        let result = NSMutableAttributedString()
        var ranges: [NSRange] = []
        ranges.reserveCapacity(spans.count)

        for (index, span) in spans.enumerated() {
            let start = result.length
            let font = (index < spanFonts.count ? spanFonts[index] : nil) ?? baseFont
            var attrs: [NSAttributedString.Key: Any] = [
                .font: font,
                .paragraphStyle: paragraph,
            ]
            if let effectiveLeading, effectiveLeading > font.lineHeight {
                attrs[.baselineOffset] = (effectiveLeading - font.lineHeight) * 0.5
            }
            if let tracking = style.tracking {
                attrs[.kern] = CGFloat(tracking) * displayScale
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
        traits: UITraitCollection,
        tabularNums: Bool = false
    ) -> UIFont {
        let textStyle: UIFont.TextStyle
        switch role {
        case .body: textStyle = .body
        case .title: textStyle = .title2
        case .label: textStyle = .callout
        case .display: textStyle = .largeTitle
        case .headline: textStyle = .title1
        }

        let preferred = UIFont.preferredFont(forTextStyle: textStyle, compatibleWith: traits)
        let pointSize: CGFloat
        if let size {
            pointSize = max(1, CGFloat(size * max(0.1, fontScale)))
        } else {
            pointSize = max(1, preferred.pointSize * CGFloat(max(0.1, fontScale)))
        }

        var font: UIFont
        if let family = fontFamily, !family.isEmpty {
            let resolvedWeight = weight.map(uiFontWeight(from:))
                ?? ((role == .title || role == .headline || role == .display) ? .semibold : .regular)
            var attrs: [UIFontDescriptor.AttributeName: Any] = [.family: family]
            attrs[.traits] = [UIFontDescriptor.TraitKey.weight: resolvedWeight]
            let desc = UIFontDescriptor(fontAttributes: attrs)
            let custom = UIFont(descriptor: desc, size: pointSize)
            if custom.familyName.caseInsensitiveCompare(family) == .orderedSame
                || UIFont.fontNames(forFamilyName: family).contains(custom.fontName)
            {
                font = custom
            } else if let firstName = UIFont.fontNames(forFamilyName: family).first,
                      let named = UIFont(name: firstName, size: pointSize)
            {
                font = named
            } else {
                font = UIFont.systemFont(ofSize: pointSize, weight: resolvedWeight)
            }
        } else if let weight {
            font = UIFont.systemFont(ofSize: pointSize, weight: uiFontWeight(from: weight))
        } else if size != nil {
            let defaultWeight: UIFont.Weight = (role == .title || role == .headline || role == .display) ? .semibold : .regular
            font = UIFont.systemFont(ofSize: pointSize, weight: defaultWeight)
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
        if tabularNums {
            let featureSettings: [[UIFontDescriptor.FeatureKey: Any]] = [[
                .type: kNumberSpacingType,
                .selector: kMonospacedNumbersSelector,
            ]]
            let descriptor = font.fontDescriptor.addingAttributes([
                .featureSettings: featureSettings,
            ])
            font = UIFont(descriptor: descriptor, size: pointSize)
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
