import Foundation
import Network
import XCTest
@testable import PerigeeAPI

final class SocketsTests: XCTestCase {
    private let sockets = PerigeeSockets()
    private let queue = DispatchQueue(label: "test.server")

    /// A local server for one connection.
    private func serve(tls: Bool = false, _ serve: @escaping @Sendable (NWConnection) -> Void) throws {
        let listener = try NWListener(using: .tcp, on: .any)
        let started = expectation(description: "listening")
        listener.stateUpdateHandler = { if case .ready = $0 { started.fulfill() } }
        let queue = queue
        listener.newConnectionHandler = { connection in
            connection.start(queue: queue)
            serve(connection)
        }
        listener.start(queue: queue)
        wait(for: [started], timeout: 5)
        addTeardownBlock { listener.cancel() }
        try sockets.prepare(id: 1, host: "localhost", port: Int32(listener.port!.rawValue), tls: tls, writeTimeoutMs: 300)
    }

    /// Runs a call that must not block for long.
    private func soon(after delay: Double = 0, _ call: @escaping @Sendable () -> String, meanwhile: () -> Void = {}) -> String {
        let done = expectation(description: "returned")
        let answer = Answer()
        Thread.detachNewThread {
            answer.text = call()
            done.fulfill()
        }
        if delay > 0 { Thread.sleep(forTimeInterval: delay) }
        meanwhile()
        wait(for: [done], timeout: 5)
        return answer.text
    }

    private final class Answer: @unchecked Sendable { var text = "" }

    func testPassesBytesUntilTheEnd() throws {
        try serve { peer in
            peer.receive(minimumIncompleteLength: 3, maximumLength: 3) { bytes, _, _, _ in
                peer.send(content: bytes, contentContext: .finalMessage, isComplete: true, completion: .idempotent)
            }
        }
        XCTAssertEqual(sockets.connect(id: 1), "")
        XCTAssertEqual(sockets.write(id: 1, bytes: Data([0, 1, 2, 3])[1...]), "")
        XCTAssertEqual(sockets.read(id: 1).bytes, Data([1, 2, 3]))
        let end = sockets.read(id: 1)
        XCTAssertEqual(end.bytes, Data())
        XCTAssertEqual(end.errorKind, "")
        sockets.close(id: 1)
    }

    func testCloseEndsAWaitingRead() throws {
        try serve { _ in }
        XCTAssertEqual(sockets.connect(id: 1), "")
        let sockets = sockets
        XCTAssertEqual(soon(after: 0.05, { sockets.read(id: 1).errorKind }, meanwhile: { sockets.close(id: 1) }), "network")
        XCTAssertEqual(sockets.write(id: 1, bytes: Data([1])), "network")
        XCTAssertEqual(sockets.connect(id: 1), "network")
    }

    func testAServerThatStopsReadingTimesOut() throws {
        try serve { _ in }
        XCTAssertEqual(sockets.connect(id: 1), "")
        let sockets = sockets
        XCTAssertEqual(soon({ sockets.write(id: 1, bytes: Data(count: 64 << 20)) }), "timeout")
        sockets.close(id: 1)
    }

    func testCloseEndsATlsHandshake() throws {
        try serve(tls: true) { _ in }
        let sockets = sockets
        XCTAssertEqual(soon(after: 0.2, { sockets.connect(id: 1) }, meanwhile: { sockets.close(id: 1) }), "network")
    }

    func testARefusedConnectionFails() throws {
        // Nothing listens on this port.
        try sockets.prepare(id: 1, host: "localhost", port: 1, tls: false, writeTimeoutMs: 300)
        let sockets = sockets
        XCTAssertEqual(soon({ sockets.connect(id: 1) }), "network")
        sockets.close(id: 1)
    }
}
