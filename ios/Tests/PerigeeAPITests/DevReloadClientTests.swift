#if DEBUG
import Foundation
import XCTest
@testable import PerigeeAPI

final class DevReloadClientTests: XCTestCase {
    private final class FakeTarget: DevReloadTarget, @unchecked Sendable {
        var reloaded: [Data] = []
        var nextHash = "h2"
        var inspectPayload = #"{"surface":1,"nodes":4}"#

        func reloadCandidate(_ candidate: Data) throws -> String {
            reloaded.append(candidate)
            return nextHash
        }

        func inspect(surface: Int32) throws -> String {
            inspectPayload
        }
    }

    func testParsesValidWsUrlsAndRejectsInvalidOnes() {
        XCTAssertEqual(DevReloadClient.parseURL("ws://127.0.0.1:8089")?.absoluteString, "ws://127.0.0.1:8089/")
        XCTAssertEqual(DevReloadClient.parseURL("ws://127.0.0.1")?.absoluteString, "ws://127.0.0.1:8089/")
        XCTAssertNil(DevReloadClient.parseURL(""))
        XCTAssertNil(DevReloadClient.parseURL("http://127.0.0.1:8089"))
        XCTAssertNil(DevReloadClient.parseURL("wss://127.0.0.1:8089"))
        XCTAssertNil(DevReloadClient.parseURL("ws://"))
    }

    private final class StatusBox: @unchecked Sendable {
        var items: [DevReloadStatus] = []
    }

    func testHandlesReloadDeduplicationRejectedAndInspectMessages() throws {
        let target = FakeTarget()
        let statuses = StatusBox()
        let client = try XCTUnwrap(DevReloadClient(
            urlString: "ws://127.0.0.1:8089",
            target: target,
            initialHash: "h1",
            reconnect: false,
            onStatus: { statuses.items.append($0) }
        ))
        defer { client.close() }

        // Deduplicates initial hash when fresh.
        let b64 = Data("bundle-v1".utf8).base64EncodedString()
        XCTAssertNil(client.handleTextMessage(#"{"kind":"reload","hash":"h1","revision":1,"bundle_base64":"\#(b64)"}"#))
        XCTAssertTrue(target.reloaded.isEmpty)

        // Applies new bundle hash.
        let b64v2 = Data("bundle-v2".utf8).base64EncodedString()
        XCTAssertNil(client.handleTextMessage(#"{"kind":"reload","hash":"h2","revision":2,"bundle_base64":"\#(b64v2)"}"#))
        XCTAssertEqual(target.reloaded, [Data("bundle-v2".utf8)])
        XCTAssertEqual(statuses.items.last, .fresh(hash: "h2", revision: 2))

        // Responds to inspect_request with inspect_response JSON.
        let reply = try XCTUnwrap(client.handleTextMessage(#"{"kind":"inspect_request","id":"req-9"}"#))
        XCTAssertTrue(reply.contains(#""kind":"inspect_response""#))
        XCTAssertTrue(reply.contains(#""id":"req-9""#))
        XCTAssertTrue(reply.contains(#""nodes":4"#))

        // Marks stale on rejected event.
        XCTAssertNil(client.handleTextMessage(#"{"kind":"rejected","phase":"check","message":"bad luau","last_valid_hash":"h2"}"#))
        XCTAssertEqual(statuses.items.last, .stale(phase: "check", message: "bad luau", lastValidHash: "h2"))
    }
}
#endif
