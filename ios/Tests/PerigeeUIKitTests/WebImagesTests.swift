import Foundation
import XCTest
@testable import PerigeeAPI
@testable import PerigeeUIKit
#if canImport(UIKit)
import UIKit
#endif

/// Answers every request of a session with `body`. Nil is a dead network.
final class FakeWeb: URLProtocol {
    private static let lock = NSLock()
    private nonisolated(unsafe) static var state: (body: Data?, headers: [String: String], requests: Int) = (nil, [:], 0)

    static func answer(_ body: Data?, _ headers: [String: String] = [:]) {
        lock.withLock { state.body = body; state.headers = headers }
    }
    static func start(_ body: String) { lock.withLock { state = (Data(body.utf8), [:], 0) } }
    static var requests: Int { lock.withLock { state.requests } }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func startLoading() {
        let (body, headers) = Self.lock.withLock { () -> (Data?, [String: String]) in
            Self.state.requests += 1
            return (Self.state.body, Self.state.headers)
        }
        guard let body else {
            client?.urlProtocol(self, didFailWithError: URLError(.notConnectedToInternet))
            return
        }
        let response = HTTPURLResponse(url: request.url!, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: headers)!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: body)
        client?.urlProtocolDidFinishLoading(self)
    }
    override func stopLoading() {}
}

@MainActor
final class WebImagesTests: XCTestCase {
    private let url = "https://img.example.com/a.png"
    private var now: TimeInterval = 1000
    private var memory: [String: String] = [:]
    private var images: WebImages<String>!
    private var remote: RemoteImages!

    private static func remote() -> RemoteImages {
        RemoteImages(hosts: ["img.example.com"],
                     folder: FileManager.default.temporaryDirectory.appendingPathComponent("web-\(UUID().uuidString)"),
                     maxDownloadBytes: 100_000, maxDiskBytes: 1_000_000, allowHttpLocalhost: false,
                     protocolClasses: [FakeWeb.self])
    }

    private func start(_ body: String = "one") {
        FakeWeb.start(body)
        images = WebImages<String>(
            decode: { $0 == Data("broken".utf8) ? nil : String(decoding: $0, as: UTF8.self) },
            cached: { [unowned self] in memory[$0] },
            cache: { [unowned self] in memory[$0] = $1 }
        )
        images.clock = { [unowned self] in now }
        remote = Self.remote()
        images.source = remote
    }

    /// Runs until the session's queue and the main queue have nothing left of a load.
    private func settle() async {
        for _ in 0..<20 { try? await Task.sleep(nanoseconds: 5_000_000) }
    }

    private func bind() async -> [String?] {
        var seen: [String?] = []
        _ = images.request(url) { seen.append($0) }
        await settle()
        return seen
    }

    func testAnImageServesAMinuteAndIsThenChecked() async {
        start()
        var seen = await bind()
        XCTAssertEqual(seen, ["one"])
        FakeWeb.answer(Data("two".utf8))
        now += WebImages<String>.recheck - 1
        seen = await bind()
        XCTAssertEqual(seen, ["one"])
        XCTAssertEqual(FakeWeb.requests, 1)
        now += 1
        seen = await bind()
        XCTAssertEqual(seen, ["one", "two"])
        now += WebImages<String>.recheck
        seen = await bind()
        XCTAssertEqual(seen, ["two"], "an unchanged image isn't decoded again")
        XCTAssertEqual(FakeWeb.requests, 3)
    }

    func testRowsShareADownloadThatStopsWithTheLastOne() async {
        start()
        var rows: [[String?]] = [[], [], []]
        let requests = rows.indices.map { row in images.request(url) { rows[row].append($0) } }
        requests[1].cancel()
        await settle()
        XCTAssertEqual(rows, [["one"], [], ["one"]])
        XCTAssertEqual(FakeWeb.requests, 1)

        images.forget()
        images.request(url) { _ in XCTFail("cancelled") }.cancel()
        let seen = await bind()
        XCTAssertEqual(seen, ["one"], "a new row doesn't join the stopped download")
    }

    func testAFailureRestsAndThenTriesAgain() async {
        start()
        FakeWeb.answer(nil)
        var seen = await bind()
        XCTAssertEqual(seen, [nil])
        seen = await bind()
        XCTAssertEqual(seen, [nil])
        XCTAssertEqual(FakeWeb.requests, 1)
        FakeWeb.answer(Data("one".utf8))
        now += WebImages<String>.retry
        seen = await bind()
        XCTAssertEqual(seen, ["one"])
        FakeWeb.answer(nil)
        now += WebImages<String>.recheck
        seen = await bind()
        XCTAssertEqual(seen, ["one", nil], "a failed check keeps the image")
        seen = await bind()
        XCTAssertEqual(seen, ["one"])
        images.source = nil
        seen = await bind()
        XCTAssertEqual(seen, [nil])
    }

    func testRulesOfTheServerAndBrokenBytes() async {
        start()
        FakeWeb.answer(Data("one".utf8), ["Cache-Control": "no-cache"])
        _ = await bind()
        now += WebImages<String>.recheck
        FakeWeb.answer(nil)
        var seen = await bind()
        XCTAssertEqual(seen, [nil], "it must not show unchecked")
        memory = [:]
        images.forget()
        FakeWeb.answer(Data("one".utf8), ["Cache-Control": "no-store"])
        seen = await bind()
        XCTAssertEqual(seen, ["one"])
        XCTAssertTrue(memory.isEmpty)
        FakeWeb.answer(Data("broken".utf8))
        seen = await bind()
        XCTAssertEqual(seen, [nil])
    }

    func testForgettingCoversARunningDownload() async {
        start()
        var seen: [String?] = []
        _ = images.request(url) { seen.append($0) }
        images.forget()
        await settle()
        XCTAssertEqual(seen, ["one"])
        XCTAssertTrue(memory.isEmpty)
    }

    func testOnlyWebAddressesAreWebSources() {
        XCTAssertTrue(isWebImageSource(" HTTPS://a") && isWebImageSource("http://a"))
        for source in ["hero", "file:///a", "perigee-file://f", "https"] { XCTAssertFalse(isWebImageSource(source), source) }
    }

    #if canImport(UIKit)
    private func makeEnvironment(
        width: Int32 = 800,
        height: Int32 = 1600,
        density: Float = 2.0,
        themeRevision: Int32 = 1,
        fontRevision: Int32 = 1,
        rtl: Bool = false,
        controls: [String: ControlMetrics] = ButtonUIKitBinding.defaultMetrics
    ) -> Environment {
        Environment(
            width: width,
            height: height,
            insets: Edges(start: 0, top: 0, end: 0, bottom: 0),
            density: density,
            fontScale: 1.0,
            locale: "en-US",
            rtl: rtl,
            contrast: .standard,
            reducedMotion: false,
            reducedTransparency: false,
            differentiateWithoutColor: false,
            fontRevision: fontRevision,
            themeRevision: themeRevision,
            metrics: Metrics(generation: 1, controls: controls)
        )
    }

    func testAViewShowsThePlaceholderUntilTheImageIsThere() async throws {
        func png(_ side: CGFloat) -> Data {
            UIGraphicsImageRenderer(size: CGSize(width: side, height: side), format: .init(for: .init(displayScale: 1)))
                .pngData { $0.fill(CGRect(x: 0, y: 0, width: side, height: side)) }
        }
        FakeWeb.start("")
        FakeWeb.answer(png(8))
        remote = Self.remote()
        PerigeeImageSources.remote = remote
        PerigeeImageSources.clearCache()
        defer { PerigeeImageSources.remote = nil }
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()], design: BuiltinsUIKitPlugin.design)
        let engine = FakeEngine(components: [ComponentChoice(name: "@perigee/image", control: "@perigee/uikit-image")])
        let replay = try SurfaceReplay(engine: engine, registry: registry)
        replay.attach(environment: makeEnvironment(density: 2.0), palette: .defaultLight)
        let small = "data:image/png;base64," + png(2).base64EncodedString()
        func record(_ id: UInt64, _ props: [UInt16: PropValue]) -> NodeRecord {
            NodeRecord(id: id, kind: 1, parent: nil, props: props, binding: .none,
                       rect: PxRect(left: 0, top: 0, width: 80, height: 40), content: nil)
        }
        replay.deliver(.snapshot(Snapshot(
            target: Target(surface: 1, mountGeneration: 1, attachment: 1), revision: 1, environment: 1,
            nodes: [
                record(1, [1: .string(url), 6: .string(small)]),
                record(2, [1: .string("https://other.example/a.png"), 6: .string(small)]),
            ])))
        await settle()
        let loaded = try XCTUnwrap(replay.node(1)?.view as? PerigeeImageView)
        let refused = try XCTUnwrap(replay.node(2)?.view as? PerigeeImageView)
        XCTAssertEqual(loaded.image?.size.width, 8)
        XCTAssertEqual(refused.image?.size.width, 2)
        XCTAssertEqual(FakeWeb.requests, 1)
    }
    #endif
}
