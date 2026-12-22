import XCTest
@testable import PerigeeAPI

private final class StubHTTP: URLProtocol {
    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func startLoading() {
        let response = HTTPURLResponse(url: request.url!, statusCode: 302, httpVersion: nil,
            headerFields: ["Location": "/other", "Set-Cookie": "a=1; Expires=Wed, 21 Oct 2037 07:28:00 GMT, b=2"])!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data([1, 2, 3]))
        client?.urlProtocolDidFinishLoading(self)
    }
    override func stopLoading() {}
}

final class NativeHostTests: XCTestCase {
    func testSingleHopCookiesBoundsAndCancel() throws {
        let client = PerigeeURLSessionHttpClient(protocolClasses: [StubHTTP.self])
        func prepare(_ limit: Int32) throws {
            try client.prepare(requestId: 1, method: "GET", url: "https://example.test/",
                               headers: [], body: Data(), timeoutMs: 5000, maxResponseBytes: limit, extraCaPems: [])
        }
        try prepare(3)
        let head = client.open(requestId: 1)
        XCTAssertEqual(head.status, 302)
        XCTAssertEqual(head.headers.filter { $0.0.lowercased() == "set-cookie" }.count, 2)
        XCTAssertEqual(client.read(requestId: 1).bytes, Data([1, 2, 3]))
        XCTAssertTrue(client.read(requestId: 1).bytes.isEmpty)
        client.close(requestId: 1)
        try prepare(2)
        _ = client.open(requestId: 1)
        XCTAssertEqual(client.read(requestId: 1).errorKind, "too_large")
        client.close(requestId: 1)
        try prepare(3)
        client.cancel(requestId: 1)
        XCTAssertEqual(client.open(requestId: 1).errorKind, "cancelled")
        client.close(requestId: 1)
    }

    func testDeviceKeyCreationRaceAndLockedStore() throws {
        let key = Data(repeating: 3, count: 32)
        var reads = 0
        let loaded = try PerigeeKeychainKeyProvider.resolve(read: {
            reads += 1
            return reads == 1 ? nil : key
        }, insert: { candidate in
            XCTAssertEqual(candidate.count, 32)
            return errSecDuplicateItem
        })
        XCTAssertEqual(loaded, key)
        XCTAssertThrowsError(try PerigeeKeychainKeyProvider.resolve(read: { Data() }, insert: { _ in
            XCTFail("must not replace a damaged key")
            return errSecSuccess
        }))
        XCTAssertThrowsError(try PerigeeKeychainKeyProvider.resolve(read: { throw CocoaError(.fileReadNoPermission) }, insert: { _ in
            XCTFail("must not replace a locked key")
            return errSecSuccess
        }))
    }
}
