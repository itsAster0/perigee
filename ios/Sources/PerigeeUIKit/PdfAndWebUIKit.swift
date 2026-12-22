import Foundation
import PerigeeAPI

// --- Pure cross-platform testable Web script, origin, command, and cookie helpers ---

public enum PerigeeWebScriptAt: Equatable, Sendable {
    case start
    case end
}

public struct PerigeeWebScript: Equatable, Sendable {
    public let source: String
    public let at: PerigeeWebScriptAt

    public init(source: String, at: PerigeeWebScriptAt) {
        self.source = source
        self.at = at
    }
}

public enum PerigeeWebScriptParser {
    public static let maxMessageNameBytes = 256
    public static let maxMessageBodyBytes = 65_536
    public static let maxEvalResultBytes = 65_536

    /// Normalizes any HTTP/HTTPS URL into an exact `scheme://host[:port]` origin (omitting default ports 80/443).
    public static func normalizeOrigin(_ raw: String?) -> String? {
        guard let raw else { return nil }
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, !trimmed.contains("*") else { return nil }
        guard let comps = URLComponents(string: trimmed) else { return nil }
        guard let scheme = comps.scheme?.lowercased(), scheme == "http" || scheme == "https" else { return nil }
        guard comps.user == nil, comps.password == nil else { return nil }
        guard let host = comps.host?.lowercased(), !host.isEmpty else { return nil }
        if let port = comps.port {
            guard port >= 1 && port <= 65_535 else { return nil }
            let isDefault = (scheme == "http" && port == 80) || (scheme == "https" && port == 443)
            let formattedHost = host.contains(":") && !host.hasPrefix("[") ? "[\(host)]" : host
            return isDefault ? "\(scheme)://\(formattedHost)" : "\(scheme)://\(formattedHost):\(port)"
        }
        let formattedHost = host.contains(":") && !host.hasPrefix("[") ? "[\(host)]" : host
        return "\(scheme)://\(formattedHost)"
    }

    /// Validates an exact allowlist origin entry (no wildcards, path, query, fragment, or userinfo).
    public static func parseExactOrigin(_ raw: String) -> String? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, !trimmed.contains("*"),
              trimmed.rangeOfCharacter(from: .whitespacesAndNewlines) == nil
        else { return nil }
        guard let comps = URLComponents(string: trimmed) else { return nil }
        guard comps.user == nil, comps.password == nil,
              comps.percentEncodedPath.isEmpty,
              comps.query == nil,
              comps.fragment == nil
        else { return nil }
        return normalizeOrigin(trimmed)
    }

    /// Parses newline-delimited origins or a JSON string array into normalized exact origins.
    public static func parseOrigins(_ raw: String) -> Set<String> {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return [] }
        var result = Set<String>()
        if trimmed.hasPrefix("["), let data = trimmed.data(using: .utf8),
           let arr = (try? JSONSerialization.jsonObject(with: data)) as? [String]
        {
            for entry in arr {
                if let origin = parseExactOrigin(entry) {
                    result.insert(origin)
                }
            }
            return result
        }
        for line in trimmed.split(whereSeparator: \.isNewline) {
            if let origin = parseExactOrigin(String(line)) {
                result.insert(origin)
            }
        }
        return result
    }

    public static func isOriginAllowed(_ urlString: String?, allowedOrigins: Set<String>) -> Bool {
        guard !allowedOrigins.isEmpty, let origin = normalizeOrigin(urlString) else { return false }
        return allowedOrigins.contains(origin)
    }

    public static func parseScripts(_ raw: String) -> [PerigeeWebScript] {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, let data = trimmed.data(using: .utf8),
              let arr = (try? JSONSerialization.jsonObject(with: data)) as? [[String: Any]]
        else { return [] }
        var out: [PerigeeWebScript] = []
        for item in arr {
            guard let source = item["source"] as? String, !source.isEmpty else { continue }
            let atStr = (item["at"] as? String)?.lowercased()
            let at: PerigeeWebScriptAt = (atStr == "start") ? .start : .end
            out.append(PerigeeWebScript(source: source, at: at))
        }
        return out
    }

    public static func validateMessagePayload(name: String, body: String) -> Bool {
        name.utf8.count <= maxMessageNameBytes && body.utf8.count <= maxMessageBodyBytes
    }

    public static func classifyError(_ error: Error) -> WebOnErrorKind {
        let ns = error as NSError
        if ns.domain == NSURLErrorDomain && ns.code == NSURLErrorTimedOut {
            return .timeout
        }
        return .network
    }

    public static func encodeEvalResult(_ value: Any?) -> String {
        guard let value, !(value is NSNull) else { return "null" }
        if let str = value as? String {
            return jsonQuote(str)
        }
        if let num = value as? NSNumber {
            if CFGetTypeID(num) == CFBooleanGetTypeID() {
                return num.boolValue ? "true" : "false"
            }
            let d = num.doubleValue
            if d.isNaN || d.isInfinite { return "null" }
            return num.stringValue
        }
        if JSONSerialization.isValidJSONObject(value),
           let data = try? JSONSerialization.data(withJSONObject: value, options: []),
           let json = String(data: data, encoding: .utf8)
        {
            return json
        }
        return jsonQuote(String(describing: value))
    }

    public static func jsonQuote(_ raw: String) -> String {
        if let data = try? JSONSerialization.data(withJSONObject: [raw], options: []),
           let arr = String(data: data, encoding: .utf8),
           arr.count >= 2
        {
            return String(arr.dropFirst().dropLast())
        }
        return "\"\""
    }

    public static func originsJsArray(_ allowedOrigins: Set<String>) -> String {
        let items = allowedOrigins.sorted().map { jsonQuote($0) }
        return "[\(items.joined(separator: ","))]"
    }

    public static func buildBridgeScript(allowedOrigins: Set<String>, handlerName: String = "perigee") -> String {
        let originsJs = originsJsArray(allowedOrigins)
        return """
        (function(){
          if (window.top !== window) return;
          var __allowed = \(originsJs);
          if (__allowed.indexOf(window.location.origin) === -1) return;
          if (window.perigee && typeof window.perigee.postMessage === 'function') return;
          Object.defineProperty(window, 'perigee', {
            configurable: false,
            enumerable: true,
            value: Object.freeze({
              postMessage: function(name, value) {
                var n = String(name == null ? '' : name);
                var b = JSON.stringify(value);
                if (b === undefined) b = 'null';
                if (b.length > \(maxMessageBodyBytes)) { throw new Error('perigee message body exceeds size limit'); }
                if (window.webkit && window.webkit.messageHandlers && window.webkit.messageHandlers.\(handlerName)) {
                  window.webkit.messageHandlers.\(handlerName).postMessage({ name: n, body: b });
                }
              }
            })
          });
        })();
        """
    }

    public static func buildWrappedUserScript(allowedOrigins: Set<String>, source: String) -> String {
        let originsJs = originsJsArray(allowedOrigins)
        return """
        (function(){
          if (window.top !== window) return;
          var __allowed = \(originsJs);
          if (__allowed.indexOf(window.location.origin) === -1) return;
          \(source)
        })();
        """
    }
}

/// Reports a main-frame load whose progress stands still for `timeoutMs`, once per load.
/// Use it on the main thread.
final class PerigeeWebLoadWatchdog {
    typealias Schedule = (_ delayMs: Int32, _ item: DispatchWorkItem) -> Void

    private let schedule: Schedule
    private var timer: DispatchWorkItem?
    private var progress: Int32 = -1
    var onStall: (() -> Void)?

    var timeoutMs: Int32 = 15_000 {
        didSet {
            if timeoutMs != oldValue, timer != nil { watch() }
        }
    }

    init(schedule: @escaping Schedule = { delayMs, item in
        DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(Int(delayMs)), execute: item)
    }) {
        self.schedule = schedule
    }

    deinit {
        timer?.cancel()
    }

    func start() {
        progress = -1
        watch()
    }

    /// Only progress that advances restarts the timer. At 100 there is nothing left to wait for.
    func advance(to value: Int32) {
        guard timer != nil else { return }
        if value >= 100 {
            stop()
        } else if value > progress {
            progress = value
            watch()
        }
    }

    func stop() {
        timer?.cancel()
        timer = nil
    }

    private func watch() {
        stop()
        guard timeoutMs > 0 else { return }
        let item = DispatchWorkItem { [weak self] in
            guard let self else { return }
            self.timer = nil
            self.onStall?()
        }
        timer = item
        schedule(timeoutMs, item)
    }
}

#if canImport(UIKit)
import PDFKit
import UIKit
import WebKit

// --- Pluggable host file-ID resolver for `@perigee/pdf` ---

/// Host registry allowing iOS apps to resolve opaque `@perigee/files` IDs passed to `ui.Pdf`
/// (`source = file_id`) into local read-only file URLs without exposing raw paths to Luau.
public enum PerigeePdfSources {
    private static let lock = NSLock()
    private static var resolver: ((String) -> URL?)?

    public static func registerResolver(_ resolve: @escaping (String) -> URL?) {
        lock.lock()
        resolver = resolve
        lock.unlock()
    }

    public static func clearResolver() {
        lock.lock()
        resolver = nil
        lock.unlock()
    }

    internal static func resolve(_ source: String) -> URL? {
        let trimmed = source.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        lock.lock()
        let fn = resolver
        lock.unlock()
        if let resolved = fn?(trimmed), FileManager.default.fileExists(atPath: resolved.path) {
            return resolved
        }
        if trimmed.hasPrefix("file://"), let url = URL(string: trimmed), FileManager.default.fileExists(atPath: url.path) {
            return url
        }
        return nil
    }
}

// --- Pure testable Web cookie & command parsers ---

public enum PerigeeWebCommand: Equatable, Sendable {
    case back
    case forward
    case reload
    case stop
    case load(String)

    public static func parse(_ raw: String) -> PerigeeWebCommand? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        switch trimmed.lowercased() {
        case "back": return .back
        case "forward": return .forward
        case "reload": return .reload
        case "stop": return .stop
        default:
            if trimmed.lowercased().hasPrefix("load:") {
                let target = String(trimmed.dropFirst(5)).trimmingCharacters(in: .whitespacesAndNewlines)
                return target.isEmpty ? nil : .load(target)
            }
            return nil
        }
    }
}

public enum PerigeeWebCookieParser {
    /// Parses newline-delimited `Set-Cookie` lines or a JSON cookie array into `[HTTPCookie]`.
    public static func parse(_ raw: String, defaultURL: URL?) -> [HTTPCookie] {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return [] }
        let fallbackDomain = defaultURL?.host ?? ""

        if trimmed.hasPrefix("["), let data = trimmed.data(using: .utf8),
           let arr = (try? JSONSerialization.jsonObject(with: data)) as? [[String: Any]]
        {
            var result: [HTTPCookie] = []
            for item in arr {
                guard let name = (item["name"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines),
                      !name.isEmpty else { continue }
                let value = (item["value"] as? String) ?? ""
                let domain = ((item["domain"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines))
                    .flatMap { $0.isEmpty ? nil : $0 } ?? fallbackDomain
                let path = ((item["path"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines))
                    .flatMap { $0.isEmpty ? nil : $0 } ?? "/"
                let secure = (item["secure"] as? Bool) ?? false
                guard !domain.isEmpty else { continue }
                var props: [HTTPCookiePropertyKey: Any] = [
                    .name: name,
                    .value: value,
                    .domain: domain,
                    .path: path,
                ]
                if secure { props[.secure] = "TRUE" }
                if let cookie = HTTPCookie(properties: props) {
                    result.append(cookie)
                }
            }
            return result
        }

        var result: [HTTPCookie] = []
        for rawLine in trimmed.split(whereSeparator: \.isNewline) {
            let line = rawLine.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !line.isEmpty else { continue }
            let parts = line.split(separator: ";").map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            guard let first = parts.first, let eq = first.firstIndex(of: "=") else { continue }
            let name = String(first[..<eq]).trimmingCharacters(in: .whitespacesAndNewlines)
            let value = String(first[first.index(after: eq)...]).trimmingCharacters(in: .whitespacesAndNewlines)
            guard !name.isEmpty else { continue }
            var domain = fallbackDomain
            var path = "/"
            var secure = false
            for attr in parts.dropFirst() {
                if let aEq = attr.firstIndex(of: "=") {
                    let k = String(attr[..<aEq]).trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                    let v = String(attr[attr.index(after: aEq)...]).trimmingCharacters(in: .whitespacesAndNewlines)
                    if k == "domain", !v.isEmpty { domain = v }
                    else if k == "path", !v.isEmpty { path = v }
                } else if attr.lowercased() == "secure" {
                    secure = true
                }
            }
            guard !domain.isEmpty else { continue }
            var props: [HTTPCookiePropertyKey: Any] = [
                .name: name,
                .value: value,
                .domain: domain,
                .path: path,
            ]
            if secure { props[.secure] = "TRUE" }
            if let cookie = HTTPCookie(properties: props) {
                result.append(cookie)
            }
        }
        return result
    }
}

// --- Native iOS PDFKit View (`@perigee/pdf`) ---

public final class PerigeePdfView: UIView {
    public let pdfView = PDFView()
    private var emitter: UIKitEmitter?
    private var activeSource: String = ""
    private var lastAppliedPage: Int32 = 0
    private var lastAppliedZoom: Double = 1.0
    private var suppressNotifications = false
    private var observers: [NSObjectProtocol] = []

    public override init(frame: CGRect) {
        super.init(frame: frame)
        pdfView.autoScales = true
        pdfView.displayMode = .singlePageContinuous
        pdfView.displayDirection = .vertical
        pdfView.minScaleFactor = 0.5
        pdfView.maxScaleFactor = 8.0
        addSubview(pdfView)

        let center = NotificationCenter.default
        observers.append(
            center.addObserver(forName: .PDFViewPageChanged, object: pdfView, queue: .main) { [weak self] _ in
                self?.handlePageChanged()
            }
        )
        observers.append(
            center.addObserver(forName: .PDFViewScaleChanged, object: pdfView, queue: .main) { [weak self] _ in
                self?.handleScaleChanged()
            }
        )
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    deinit {
        for obs in observers {
            NotificationCenter.default.removeObserver(obs)
        }
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        pdfView.frame = bounds
    }

    func configure(props: PdfProps, theme: UIKitTheme, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        self.emitter = emitter
        pdfView.backgroundColor = theme.resolve(.surfaceContainer, .fill)
        SharedViewStyle.applyAccessibility(
            to: self,
            shared: shared,
            node: node,
            defaultLabel: props.label.isEmpty ? nil : props.label
        )
        if props.source != activeSource {
            activeSource = props.source
            loadDocument(source: props.source, initialPage: props.page, initialZoom: props.zoom)
        } else {
            if abs(props.zoom - lastAppliedZoom) > 0.005 {
                lastAppliedZoom = props.zoom
                suppressNotifications = true
                pdfView.scaleFactor = max(pdfView.minScaleFactor, min(pdfView.maxScaleFactor, CGFloat(props.zoom)))
                suppressNotifications = false
            }
            if props.page != lastAppliedPage {
                lastAppliedPage = props.page
                jumpToPage(props.page)
            }
        }
    }

    func updateAppearance(theme: UIKitTheme) {
        pdfView.backgroundColor = theme.resolve(.surfaceContainer, .fill)
    }

    private func loadDocument(source: String, initialPage: Int32, initialZoom: Double) {
        lastAppliedPage = initialPage
        lastAppliedZoom = initialZoom
        guard !source.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            pdfView.document = nil
            return
        }
        guard let url = PerigeePdfSources.resolve(source), let doc = PDFDocument(url: url) else {
            pdfView.document = nil
            emitter?.emit(PdfCodec.onError(message: "Unable to open PDF source"))
            return
        }
        suppressNotifications = true
        pdfView.document = doc
        let count = Int32(doc.pageCount)
        let clampedPage = max(0, min(initialPage, max(0, count - 1)))
        if let target = doc.page(at: Int(clampedPage)) {
            pdfView.go(to: target)
        }
        if initialZoom != 1.0 {
            pdfView.scaleFactor = max(pdfView.minScaleFactor, min(pdfView.maxScaleFactor, CGFloat(initialZoom)))
        }
        suppressNotifications = false
        emitter?.emit(PdfCodec.onPage(page: clampedPage, pageCount: count))
    }

    private func jumpToPage(_ page: Int32) {
        guard let doc = pdfView.document, doc.pageCount > 0 else { return }
        let idx = max(0, min(Int(page), doc.pageCount - 1))
        if let target = doc.page(at: idx) {
            suppressNotifications = true
            pdfView.go(to: target)
            suppressNotifications = false
        }
    }

    private func handlePageChanged() {
        guard !suppressNotifications, let doc = pdfView.document, let current = pdfView.currentPage else { return }
        let idx = Int32(doc.index(for: current))
        if idx >= 0 {
            lastAppliedPage = idx
            emitter?.emit(PdfCodec.onPage(page: idx, pageCount: Int32(doc.pageCount)))
        }
    }

    private func handleScaleChanged() {
        guard !suppressNotifications else { return }
        let z = max(0.5, min(8.0, Double(pdfView.scaleFactor)))
        lastAppliedZoom = z
        emitter?.emit(PdfCodec.onZoom(zoom: z))
    }
}

public final class PdfUIKitBinding: UIKitComponentBinding {
    public let codec = PdfCodec.shared
    public let id: String = "@perigee/uikit-pdf"
    public let design: String = BuiltinsUIKitPlugin.design
    public let behaviors: [String] = ["pdf"]

    public init() {}

    public func makeView(scope: UIKitNodeScope<PdfProps>) -> UIView {
        PerigeePdfView()
    }

    public func updateView(_ view: UIView, scope: UIKitNodeScope<PdfProps>) {
        guard let pdf = view as? PerigeePdfView else { return }
        pdf.configure(props: scope.props, theme: scope.theme, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }

    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<PdfProps>) {
        (view as? PerigeePdfView)?.updateAppearance(theme: scope.theme)
    }
}

// --- Native iOS WKWebView (`@perigee/web`) ---

private final class WeakPerigeeWebMessageHandler: NSObject, WKScriptMessageHandler {
    weak var target: PerigeeWebView?

    init(target: PerigeeWebView) {
        self.target = target
    }

    func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage) {
        target?.handleScriptMessage(message)
    }
}

public final class PerigeeWebView: UIView, WKNavigationDelegate {
    public private(set) var webView: WKWebView
    private var emitter: UIKitEmitter?
    private var lastLoadedURL: String = ""
    private var lastCookies: String = ""
    private var lastCommandSeq: Int32 = 0
    private var lastUserAgent: String = ""
    private var lastDesktopMode: Bool = false
    private var lastJsEnabled: Bool = true
    private var lastRawScripts: String = ""
    private var lastRawScriptOrigins: String = ""
    private var parsedScripts: [PerigeeWebScript] = []
    private var allowedOrigins: Set<String> = []
    private var messageHandlerInstalled: Bool = false
    private var lastEvalId: Int32 = 0
    private var lastProgress: Int32 = -1
    private var progressObservation: NSKeyValueObservation?
    private let loadWatchdog = PerigeeWebLoadWatchdog()
    private var watchedNavigation: WKNavigation?
    private var refreshControl: UIRefreshControl?
    private var refreshEnabled: Bool = false
    private var isRefreshing: Bool = false
    private var refreshTintColor: UIColor?
    private var onRefreshHandler: (() -> Void)?

    private static let messageHandlerName = "perigee"
    private static let desktopUserAgent =
        "Mozilla/5.0 (Macintosh; Intel Mac OS X 14_5) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Safari/605.1.15"

    public override init(frame: CGRect) {
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .default()
        self.webView = WKWebView(frame: .zero, configuration: config)
        super.init(frame: frame)
        attachWebView(webView)
        loadWatchdog.onStall = { [weak self] in
            guard let self else { return }
            self.emitter?.emit(
                WebCodec.onError(
                    url: self.webView.url?.absoluteString ?? self.lastLoadedURL,
                    message: "Web page load timed out",
                    status: nil,
                    kind: .timeout
                )
            )
        }
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    deinit {
        loadWatchdog.stop()
        detachWebView(webView)
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        webView.frame = bounds
    }

    private func attachWebView(_ target: WKWebView) {
        target.navigationDelegate = self
        addSubview(target)
        target.frame = bounds
        progressObservation = target.observe(\.estimatedProgress, options: [.new]) { [weak self] view, _ in
            guard let self, view === self.webView else { return }
            let pct = Int32(max(0, min(100, Int((view.estimatedProgress * 100.0).rounded()))))
            self.loadWatchdog.advance(to: pct)
            if pct != self.lastProgress {
                self.lastProgress = pct
                self.emitter?.emit(WebCodec.onProgress(progress: pct))
            }
        }
    }

    private func detachWebView(_ target: WKWebView) {
        progressObservation?.invalidate()
        progressObservation = nil
        if messageHandlerInstalled {
            target.configuration.userContentController.removeScriptMessageHandler(forName: Self.messageHandlerName)
            messageHandlerInstalled = false
        }
        target.configuration.userContentController.removeAllUserScripts()
        target.scrollView.refreshControl = nil
        target.navigationDelegate = nil
        target.removeFromSuperview()
    }

    private func recreateWebView() {
        let old = webView
        detachWebView(old)
        lastProgress = -1

        let config = WKWebViewConfiguration()
        config.websiteDataStore = .default()
        config.defaultWebpagePreferences.allowsContentJavaScript = lastJsEnabled
        config.defaultWebpagePreferences.preferredContentMode = lastDesktopMode ? .desktop : .recommended
        let replacement = WKWebView(frame: bounds, configuration: config)
        if !lastUserAgent.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            replacement.customUserAgent = lastUserAgent
        } else if lastDesktopMode {
            replacement.customUserAgent = Self.desktopUserAgent
        }
        webView = replacement
        attachWebView(replacement)
        syncScriptsAndBridge()
        syncRefreshControl()
    }

    private func syncScriptsAndBridge() {
        let ucc = webView.configuration.userContentController
        ucc.removeAllUserScripts()
        if messageHandlerInstalled {
            ucc.removeScriptMessageHandler(forName: Self.messageHandlerName)
            messageHandlerInstalled = false
        }
        guard !allowedOrigins.isEmpty else { return }
        ucc.add(WeakPerigeeWebMessageHandler(target: self), name: Self.messageHandlerName)
        messageHandlerInstalled = true
        let bridge = WKUserScript(
            source: PerigeeWebScriptParser.buildBridgeScript(
                allowedOrigins: allowedOrigins,
                handlerName: Self.messageHandlerName
            ),
            injectionTime: .atDocumentStart,
            forMainFrameOnly: true
        )
        ucc.addUserScript(bridge)
        for script in parsedScripts {
            let wrapped = PerigeeWebScriptParser.buildWrappedUserScript(
                allowedOrigins: allowedOrigins,
                source: script.source
            )
            let userScript = WKUserScript(
                source: wrapped,
                injectionTime: script.at == .start ? .atDocumentStart : .atDocumentEnd,
                forMainFrameOnly: true
            )
            ucc.addUserScript(userScript)
        }
    }

    fileprivate func handleScriptMessage(_ message: WKScriptMessage) {
        guard message.name == Self.messageHandlerName else { return }
        guard message.frameInfo.isMainFrame else { return }
        let frameURL = message.frameInfo.request.url?.absoluteString
        let securityOrigin: String? = {
            let so = message.frameInfo.securityOrigin
            guard !so.protocol.isEmpty, !so.host.isEmpty else { return nil }
            return so.port > 0 ? "\(so.protocol)://\(so.host):\(so.port)" : "\(so.protocol)://\(so.host)"
        }()
        let originCandidate = securityOrigin ?? frameURL ?? webView.url?.absoluteString
        guard PerigeeWebScriptParser.isOriginAllowed(originCandidate, allowedOrigins: allowedOrigins) else { return }
        guard let dict = message.body as? [String: Any],
              let name = dict["name"] as? String
        else { return }
        let body = (dict["body"] as? String) ?? "null"
        guard PerigeeWebScriptParser.validateMessagePayload(name: name, body: body) else { return }
        emitter?.emit(WebCodec.onMessage(name: name, body: body))
    }

    private func executeEval(id: Int32, source: String) {
        guard lastJsEnabled else {
            emitter?.emit(WebCodec.onEvalResult(id: id, ok: false, result: "denied: javascript disabled"))
            return
        }
        let activeURL = webView.url?.absoluteString ?? lastLoadedURL
        guard PerigeeWebScriptParser.isOriginAllowed(activeURL, allowedOrigins: allowedOrigins) else {
            emitter?.emit(WebCodec.onEvalResult(id: id, ok: false, result: "denied: origin not allowed"))
            return
        }
        webView.evaluateJavaScript(source) { [weak self] value, error in
            guard let self else { return }
            if let error {
                self.emitter?.emit(WebCodec.onEvalResult(id: id, ok: false, result: error.localizedDescription))
                return
            }
            let encoded = PerigeeWebScriptParser.encodeEvalResult(value)
            if encoded.utf8.count > PerigeeWebScriptParser.maxEvalResultBytes {
                self.emitter?.emit(
                    WebCodec.onEvalResult(
                        id: id,
                        ok: false,
                        result: "limit: eval result exceeds \(PerigeeWebScriptParser.maxEvalResultBytes) bytes"
                    )
                )
            } else {
                self.emitter?.emit(WebCodec.onEvalResult(id: id, ok: true, result: encoded))
            }
        }
    }

    private func syncRefreshControl() {
        let shouldAttach = (refreshEnabled && onRefreshHandler != nil) || isRefreshing
        if shouldAttach {
            let control: UIRefreshControl
            if let existing = refreshControl {
                control = existing
            } else {
                let created = UIRefreshControl()
                created.addAction(UIAction { [weak self] _ in
                    self?.onRefreshHandler?()
                }, for: .valueChanged)
                refreshControl = created
                control = created
            }
            if let refreshTintColor {
                control.tintColor = refreshTintColor
            }
            if webView.scrollView.refreshControl !== control {
                webView.scrollView.refreshControl = control
            }
            if isRefreshing {
                if !control.isRefreshing { control.beginRefreshing() }
            } else if control.isRefreshing {
                control.endRefreshing()
            }
        } else if let control = refreshControl {
            if control.isRefreshing { control.endRefreshing() }
            if webView.scrollView.refreshControl === control {
                webView.scrollView.refreshControl = nil
            }
        }
    }

    func configure(props: WebProps, theme: UIKitTheme, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        self.emitter = emitter
        self.refreshTintColor = theme.resolve(.accent, .fill)
        SharedViewStyle.applyAccessibility(to: self, shared: shared, node: node)

        if props.javascriptEnabled != lastJsEnabled {
            lastJsEnabled = props.javascriptEnabled
            webView.configuration.defaultWebpagePreferences.allowsContentJavaScript = props.javascriptEnabled
        }
        if props.userAgent != lastUserAgent || props.desktopMode != lastDesktopMode {
            lastUserAgent = props.userAgent
            lastDesktopMode = props.desktopMode
            if !props.userAgent.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                webView.customUserAgent = props.userAgent
            } else if props.desktopMode {
                webView.customUserAgent = Self.desktopUserAgent
            } else {
                webView.customUserAgent = nil
            }
            webView.configuration.defaultWebpagePreferences.preferredContentMode = props.desktopMode ? .desktop : .recommended
        }

        if props.scripts != lastRawScripts || props.scriptOrigins != lastRawScriptOrigins {
            lastRawScripts = props.scripts
            lastRawScriptOrigins = props.scriptOrigins
            allowedOrigins = PerigeeWebScriptParser.parseOrigins(props.scriptOrigins)
            parsedScripts = allowedOrigins.isEmpty ? [] : PerigeeWebScriptParser.parseScripts(props.scripts)
            syncScriptsAndBridge()
        }

        // `asset_cache` has no effect here: WKWebView cannot intercept http and https requests.
        loadWatchdog.timeoutMs = props.loadTimeoutMs

        let targetURLString = props.url.trimmingCharacters(in: .whitespacesAndNewlines)
        let targetURL = URL(string: targetURLString).flatMap { isAllowedURL($0) ? $0 : nil }
        let cookiesChanged = props.cookies != lastCookies
        let urlChanged = !targetURLString.isEmpty && targetURLString != lastLoadedURL && targetURL != nil

        if cookiesChanged {
            lastCookies = props.cookies
            let parsed = PerigeeWebCookieParser.parse(props.cookies, defaultURL: targetURL)
            if urlChanged, let url = targetURL {
                lastLoadedURL = targetURLString
                injectCookies(parsed) { [weak self] in
                    self?.webView.load(URLRequest(url: url))
                }
            } else {
                injectCookies(parsed, completion: {})
            }
        } else if urlChanged, let url = targetURL {
            lastLoadedURL = targetURLString
            webView.load(URLRequest(url: url))
        }

        if props.commandSeq > lastCommandSeq {
            lastCommandSeq = props.commandSeq
            executeCommand(props.command)
        }

        if props.evalId > lastEvalId {
            lastEvalId = props.evalId
            executeEval(id: props.evalId, source: props.evalSource)
        }

        isRefreshing = props.refreshing
        refreshEnabled = props.pullRefreshEnabled
        onRefreshHandler = emitter.handles(WebEvents.onRefresh) ? { [weak emitter] in
            emitter?.emit(WebCodec.onRefresh())
        } : nil
        syncRefreshControl()
    }

    func updateAppearance(theme: UIKitTheme) {
        refreshTintColor = theme.resolve(.accent, .fill)
        refreshControl?.tintColor = refreshTintColor
    }

    private func injectCookies(_ cookies: [HTTPCookie], completion: @escaping () -> Void) {
        guard !cookies.isEmpty else {
            completion()
            return
        }
        let store = webView.configuration.websiteDataStore.httpCookieStore
        let group = DispatchGroup()
        for cookie in cookies {
            group.enter()
            store.setCookie(cookie) {
                group.leave()
            }
        }
        group.notify(queue: .main) {
            completion()
        }
    }

    private func executeCommand(_ raw: String) {
        guard let cmd = PerigeeWebCommand.parse(raw) else { return }
        switch cmd {
        case .back:
            if webView.canGoBack { webView.goBack() }
        case .forward:
            if webView.canGoForward { webView.goForward() }
        case .reload:
            webView.reload()
        case .stop:
            loadWatchdog.stop()
            webView.stopLoading()
        case let .load(urlString):
            if let url = URL(string: urlString), isAllowedURL(url) {
                lastLoadedURL = urlString
                webView.load(URLRequest(url: url))
            }
        }
    }

    private func isAllowedURL(_ url: URL) -> Bool {
        let scheme = url.scheme?.lowercased()
        return scheme == "http" || scheme == "https"
    }

    private func emitNavigate(loading: Bool) {
        emitter?.emit(
            WebCodec.onNavigate(
                url: webView.url?.absoluteString ?? lastLoadedURL,
                title: webView.title ?? "",
                loading: loading,
                canGoBack: webView.canGoBack,
                canGoForward: webView.canGoForward
            )
        )
    }

    /// A new load also ends the one it replaces, which must not stop the new load's timer.
    private func stopWatching(_ navigation: WKNavigation?) {
        guard navigation === watchedNavigation else { return }
        watchedNavigation = nil
        loadWatchdog.stop()
    }

    // MARK: - WKNavigationDelegate

    public func webView(_ webView: WKWebView, didStartProvisionalNavigation navigation: WKNavigation!) {
        lastProgress = -1
        watchedNavigation = navigation
        loadWatchdog.start()
        emitNavigate(loading: true)
    }

    public func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        stopWatching(navigation)
        emitNavigate(loading: false)
    }

    public func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        stopWatching(navigation)
        let ns = error as NSError
        if ns.domain == NSURLErrorDomain && ns.code == NSURLErrorCancelled { return }
        emitter?.emit(
            WebCodec.onError(
                url: webView.url?.absoluteString ?? lastLoadedURL,
                message: error.localizedDescription,
                status: nil,
                kind: PerigeeWebScriptParser.classifyError(error)
            )
        )
    }

    public func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        stopWatching(navigation)
        let ns = error as NSError
        if ns.domain == NSURLErrorDomain && ns.code == NSURLErrorCancelled { return }
        emitter?.emit(
            WebCodec.onError(
                url: webView.url?.absoluteString ?? lastLoadedURL,
                message: error.localizedDescription,
                status: nil,
                kind: PerigeeWebScriptParser.classifyError(error)
            )
        )
    }

    public func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        guard webView === self.webView else { return }
        stopWatching(watchedNavigation)
        emitter?.emit(
            WebCodec.onError(
                url: webView.url?.absoluteString ?? lastLoadedURL,
                message: "Web content process terminated",
                status: nil,
                kind: .processLost
            )
        )
        recreateWebView()
    }

    public func webView(
        _ webView: WKWebView,
        decidePolicyFor navigationResponse: WKNavigationResponse,
        decisionHandler: @escaping (WKNavigationResponsePolicy) -> Void
    ) {
        let http = navigationResponse.response as? HTTPURLResponse
        if navigationResponse.isForMainFrame, let http, http.statusCode >= 400 {
            let url = http.url?.absoluteString ?? webView.url?.absoluteString ?? lastLoadedURL
            let msg = HTTPURLResponse.localizedString(forStatusCode: http.statusCode)
            emitter?.emit(
                WebCodec.onError(
                    url: url,
                    message: msg.isEmpty ? "HTTP \(http.statusCode)" : msg,
                    status: Int32(http.statusCode),
                    kind: .http
                )
            )
        }
        let disposition = (http?.value(forHTTPHeaderField: "Content-Disposition") ?? "").lowercased()
        let isAttachment = disposition.contains("attachment")
        if isAttachment || !navigationResponse.canShowMIMEType {
            let url = navigationResponse.response.url?.absoluteString ?? ""
            let mime = navigationResponse.response.mimeType ?? "application/octet-stream"
            let filename = navigationResponse.response.suggestedFilename ?? ""
            emitter?.emit(WebCodec.onDownload(url: url, mime: mime, filename: filename))
            decisionHandler(.cancel)
            return
        }
        decisionHandler(.allow)
    }
}

public final class WebUIKitBinding: UIKitComponentBinding {
    public let codec = WebCodec.shared
    public let id: String = "@perigee/uikit-web"
    public let design: String = BuiltinsUIKitPlugin.design
    public let behaviors: [String] = ["web"]

    public init() {}

    public func makeView(scope: UIKitNodeScope<WebProps>) -> UIView {
        PerigeeWebView()
    }

    public func updateView(_ view: UIView, scope: UIKitNodeScope<WebProps>) {
        guard let web = view as? PerigeeWebView else { return }
        web.configure(props: scope.props, theme: scope.theme, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }

    public func updateAppearance(_ view: UIView, scope: UIKitNodeScope<WebProps>) {
        (view as? PerigeeWebView)?.updateAppearance(theme: scope.theme)
    }
}
#endif
