import Foundation
import Network
import XCTest
@testable import PerigeeAPI

final class RemoteImagesTests: XCTestCase {
    private struct Reply {
        var status = 200
        var headers: [String] = []
        var body = "one"
    }

    /// An HTTP server that answers from `reply` and closes each connection.
    private final class Server: @unchecked Sendable {
        private let lock = NSLock()
        private var requests: [String] = []
        private var answer = Reply()
        var reply: Reply {
            get { lock.withLock { answer } }
            set { lock.withLock { answer = newValue } }
        }
        var seen: [String] { lock.withLock { requests } }
        var listener: NWListener!

        func serve(_ peer: NWConnection, _ request: String = "") {
            peer.receive(minimumIncompleteLength: 1, maximumLength: 64 * 1024) { bytes, _, ended, _ in
                let request = request + String(decoding: bytes ?? Data(), as: UTF8.self)
                guard request.contains("\r\n\r\n") else { return ended ? peer.cancel() : self.serve(peer, request) }
                let reply = self.lock.withLock { () -> Reply in
                    self.requests.append(request)
                    // The path /2 answers what a redirect to it found.
                    return request.hasPrefix("GET /2") ? Reply(headers: ["Cache-Control: max-age=60"], body: "two") : self.answer
                }
                var head = ["HTTP/1.1 \(reply.status) X", "Connection: close", "Content-Type: image/png"]
                if !reply.headers.contains(where: { $0.hasPrefix("Content-Length") }) && reply.status != 304 {
                    head.append("Content-Length: \(reply.body.utf8.count)")
                }
                head += reply.headers
                let text = head.joined(separator: "\r\n") + "\r\n\r\n" + (reply.status == 304 ? "" : reply.body)
                peer.send(content: Data(text.utf8), contentContext: .finalMessage, isComplete: true,
                          completion: .contentProcessed { _ in peer.cancel() })
            }
        }
    }

    private final class Seen: @unchecked Sendable {
        var shown: [String] = []
        var copies: [RemoteImages.Copy] = []
        var failure: RemoteImages.Failure?
    }

    private let server = Server()
    private var folder: URL!
    private var images: RemoteImages!
    private var url = ""

    override func setUpWithError() throws {
        let listener = try NWListener(using: .tcp, on: .any)
        let started = expectation(description: "listening")
        listener.stateUpdateHandler = { if case .ready = $0 { started.fulfill() } }
        let queue = DispatchQueue(label: "test.http")
        listener.newConnectionHandler = { [server] peer in
            peer.start(queue: queue)
            server.serve(peer)
        }
        listener.start(queue: queue)
        wait(for: [started], timeout: 5)
        server.listener = listener
        url = "http://localhost:\(listener.port!.rawValue)/a.png"
        folder = FileManager.default.temporaryDirectory.appendingPathComponent("perigee-images-\(UUID().uuidString)")
        images = make()
    }

    override func tearDown() {
        server.listener.cancel()
        images = nil
        try? FileManager.default.removeItem(at: folder)
    }

    private func make(download: Int = 1000) -> RemoteImages {
        RemoteImages(hosts: ["img.example.com", "*.cdn.example"], folder: folder, maxDownloadBytes: download,
                     allowHttpLocalhost: true)
    }

    @discardableResult
    private func load(_ address: String? = nil, version: String? = nil, usable: Bool = true) -> Seen {
        let seen = Seen()
        let done = expectation(description: "done")
        _ = images.load(address ?? url, shown: version, show: { copy in
            XCTAssertFalse(Thread.isMainThread)
            seen.shown.append(String(decoding: copy.bytes, as: UTF8.self))
            seen.copies.append(copy)
            return usable
        }, done: { failure in
            seen.failure = failure
            done.fulfill()
        })
        wait(for: [done], timeout: 10)
        return seen
    }

    /// `URLCache` writes in the background.
    private func waitForDisk(stored: Bool = true) {
        let request = URLRequest(url: URL(string: url)!)
        let end = Date(timeIntervalSinceNow: 5)
        while (images.cache.cachedResponse(for: request) != nil) != stored, Date() < end { usleep(20_000) }
        XCTAssertEqual(images.cache.cachedResponse(for: request) != nil, stored)
    }

    func testAFreshCopyNeedsNoRequest() {
        server.reply = Reply(headers: ["Cache-Control: max-age=600"])
        XCTAssertEqual(load().shown, ["one"])
        waitForDisk()
        XCTAssertEqual(load().shown, ["one"])
        // The next start of the app reads what this one wrote.
        for _ in 0..<50 where images.cache.currentDiskUsage < 1 { usleep(20_000) }
        usleep(500_000)
        images = make()
        waitForDisk()
        let again = load()
        XCTAssertEqual(again.shown, ["one"])
        XCTAssertNil(again.failure)
        XCTAssertEqual(server.seen.count, 1)
        XCTAssertTrue(server.seen[0].contains("Accept: image/*"))
        XCTAssertEqual(load(version: again.copies[0].version).shown, [])
    }

    func testAnOldCopyShowsAtOnceAndIsCheckedByEtag() {
        server.reply = Reply(headers: ["Cache-Control: max-age=0", "ETag: \"1\""])
        load()
        waitForDisk()
        server.reply = Reply(status: 304, headers: ["Cache-Control: max-age=0", "ETag: \"1\""])
        let same = load()
        XCTAssertEqual(same.shown, ["one"])
        XCTAssertNil(same.failure)
        XCTAssertTrue(server.seen[1].contains("If-None-Match: \"1\""), server.seen[1])
        server.reply = Reply(headers: ["Cache-Control: max-age=0", "ETag: \"2\""], body: "two")
        XCTAssertEqual(load().shown, ["one", "two"])
    }

    func testWithoutANetworkOnlyAnUnrestrictedCopyShows() {
        server.reply = Reply(headers: ["Cache-Control: max-age=0"])
        load()
        waitForDisk()
        server.reply = Reply(status: 503)
        let old = load()
        XCTAssertEqual(old.shown, ["one"])
        XCTAssertEqual(old.failure, .refused)

        server.reply = Reply(headers: ["Cache-Control: no-cache", "ETag: \"1\""])
        load()
        let strict = load()
        XCTAssertEqual(strict.shown, ["one"], "only after its server answered")
        XCTAssertTrue(strict.copies[0].checkFirst)
        server.listener.cancel()
        usleep(200_000)
        let offline = load()
        XCTAssertEqual(offline.shown, [])
        XCTAssertEqual(offline.failure, .network)
    }

    func testNoStoreAndUnusableBytesAreNotKept() {
        server.reply = Reply(headers: ["Cache-Control: no-store"])
        XCTAssertEqual(load().copies.first?.reuse, false)
        waitForDisk(stored: false)
        server.reply = Reply(headers: ["Cache-Control: max-age=600"])
        XCTAssertEqual(load(usable: false).failure, .refused)
        usleep(200_000)
        waitForDisk(stored: false)
    }

    func testOnlyHttpsAndListedHostsAreAsked() {
        for address in ["http://img.example.com/a.png", "https://example.com/a.png", "https://img.example.com.evil.org/a",
                        "https://evilcdn.example/a.png", "https://user@img.example.com/a.png", "https://",
                        "ftp://img.example.com/a", "https://img.example.com/" + String(repeating: "a", count: 9000)] {
            XCTAssertEqual(load(address).failure, .notAllowed, address)
        }
        for address in ["https://IMG.example.com:8443/a.png?x=1", "https://a.b.cdn.example/a", "https://cdn.example/a"] {
            XCTAssertTrue(images.allows(URL(string: address)!), address)
        }
        let release = RemoteImages(hosts: [], folder: folder)
        XCTAssertFalse(release.allows(URL(string: "http://localhost/a.png")!))
    }

    func testRedirectsStayOnAllowedHosts() {
        server.reply = Reply(status: 302, headers: ["Location: /2"], body: "")
        XCTAssertEqual(load().shown, ["two"])
        server.reply = Reply(status: 302, headers: ["Location: /a.png"], body: "")
        XCTAssertEqual(load().failure, .refused)
        for bad in ["https://evil.org/x.png", "http://img.example.com/a.png", "file:///etc/hosts"] {
            server.reply = Reply(status: 302, headers: ["Location: \(bad)"], body: "")
            let seen = load()
            // iOS itself refuses to leave HTTP.
            XCTAssertEqual(seen.failure, bad.hasPrefix("file") ? .network : .notAllowed, bad)
            XCTAssertEqual(seen.shown, [])
        }
    }

    func testALargeOrCutOffImageIsDropped() {
        images = make(download: 10)
        server.reply = Reply(body: String(repeating: "x", count: 11))
        XCTAssertEqual(load().failure, .tooLarge)
        server.reply = Reply(headers: ["Transfer-Encoding: chunked", "Content-Length-Unknown: 1"],
                             body: "b\r\nxxxxxxxxxxx\r\n0\r\n\r\n")
        XCTAssertEqual(load().failure, .tooLarge)
        server.reply = Reply(headers: ["Content-Length: 5"], body: "xxxx")
        XCTAssertEqual(load().failure, .network)
        server.reply = Reply(body: "")
        XCTAssertEqual(load().failure, .network)
        waitForDisk(stored: false)
    }

    func testAGoneImageAndClearRemoveTheCopy() {
        server.reply = Reply(headers: ["Cache-Control: max-age=0"])
        load()
        waitForDisk()
        server.reply = Reply(status: 404)
        XCTAssertEqual(load().failure, .refused)
        waitForDisk(stored: false)
        server.reply = Reply(headers: ["Cache-Control: max-age=600"])
        load()
        waitForDisk()
        images.clear()
        waitForDisk(stored: false)
        XCTAssertEqual(load().shown, ["one"])
    }

    func testCancelEndsTheLoad() {
        let done = expectation(description: "done")
        let cancel = images.load(url, shown: nil, show: { _ in
            XCTFail("shown")
            return true
        }, done: { failure in
            XCTAssertEqual(failure, .cancelled)
            done.fulfill()
        })
        cancel()
        wait(for: [done], timeout: 5)
    }
}
