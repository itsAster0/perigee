#if canImport(UIKit)
import Foundation
import PDFKit
import PerigeeAPI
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

public final class PerigeeWebView: UIView, WKNavigationDelegate {
    public let webView: WKWebView
    private var emitter: UIKitEmitter?
    private var lastLoadedURL: String = ""
    private var lastCookies: String = ""
    private var lastCommandSeq: Int32 = 0
    private var lastUserAgent: String = ""
    private var lastDesktopMode: Bool = false
    private var lastJsEnabled: Bool = true

    private static let desktopUserAgent =
        "Mozilla/5.0 (Macintosh; Intel Mac OS X 14_5) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Safari/605.1.15"

    public override init(frame: CGRect) {
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .default()
        self.webView = WKWebView(frame: .zero, configuration: config)
        super.init(frame: frame)
        webView.navigationDelegate = self
        addSubview(webView)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        webView.frame = bounds
    }

    func configure(props: WebProps, emitter: UIKitEmitter, shared: SharedProps, node: UIKitNode) {
        self.emitter = emitter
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

    // MARK: - WKNavigationDelegate

    public func webView(_ webView: WKWebView, didStartProvisionalNavigation navigation: WKNavigation!) {
        emitNavigate(loading: true)
    }

    public func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        emitNavigate(loading: false)
    }

    public func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        emitter?.emit(WebCodec.onError(url: webView.url?.absoluteString ?? lastLoadedURL, message: error.localizedDescription))
    }

    public func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        emitter?.emit(WebCodec.onError(url: webView.url?.absoluteString ?? lastLoadedURL, message: error.localizedDescription))
    }

    public func webView(
        _ webView: WKWebView,
        decidePolicyFor navigationResponse: WKNavigationResponse,
        decisionHandler: @escaping (WKNavigationResponsePolicy) -> Void
    ) {
        let http = navigationResponse.response as? HTTPURLResponse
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
        web.configure(props: scope.props, emitter: scope.emitter, shared: scope.shared, node: scope.node)
    }
}
#endif
