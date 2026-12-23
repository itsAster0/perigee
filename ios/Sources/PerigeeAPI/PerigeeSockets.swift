import Foundation
import Network

/// Blocking byte streams over TCP or TLS for worker threads, through the proxy of the device's
/// network. `close` can race any call after `prepare` and ends it. `connect` and `write` return an
/// error kind, `network` or `timeout`, or nothing.
public final class PerigeeSockets: Sendable {
    private let active = Locked<[Int64: Stream]>([:])

    public init() {}

    public func prepare(id: Int64, host: String, port: Int32, tls: Bool, writeTimeoutMs: Int32) throws {
        guard let number = UInt16(exactly: port), let port = NWEndpoint.Port(rawValue: number), writeTimeoutMs > 0
        else { throw URLError(.badURL) }
        let stream = Stream(host: host, port: port, tls: tls, writeTimeout: Double(writeTimeoutMs) / 1000)
        let isNew = active.withLock { active in
            guard active[id] == nil else { return false }
            active[id] = stream
            return true
        }
        if !isNew { throw URLError(.badURL) }
    }

    public func connect(id: Int64) -> String { stream(id)?.connect() ?? "network" }

    /// The next bytes, none at the end.
    public func read(id: Int64) -> (bytes: Data, errorKind: String) { stream(id)?.read() ?? (Data(), "network") }

    public func write(id: Int64, bytes: Data) -> String { stream(id)?.write(bytes) ?? "network" }

    public func close(id: Int64) { active.withLock { $0.removeValue(forKey: id) }?.close() }

    private func stream(_ id: Int64) -> Stream? { active.withLock { $0[id] } }

    deinit { active.withLock { for stream in $0.values { stream.close() } } }
}

private final class Locked<Value>: @unchecked Sendable {
    private let lock = NSLock()
    private var value: Value
    init(_ value: Value) { self.value = value }
    func withLock<Result>(_ body: (inout Value) -> Result) -> Result { lock.withLock { body(&value) } }
}

/// `condition` guards the variables. The connection reports on `queue` and never waits for it long.
private final class Stream: @unchecked Sendable {
    private static let piece = 64 * 1024

    private let connection: NWConnection
    private let queue = DispatchQueue(label: "dev.perigee.socket")
    private let writeTimeout: Double
    private let condition = NSCondition()
    private var ready = false
    private var failed = false
    private var received: (bytes: Data, isEnd: Bool)?
    private var sent = true

    init(host: String, port: NWEndpoint.Port, tls: Bool, writeTimeout: Double) {
        let tcp = NWProtocolTCP.Options()
        tcp.noDelay = true
        // The system checks the certificate against the host.
        let parameters = NWParameters(tls: tls ? NWProtocolTLS.Options() : nil, tcp: tcp)
        connection = NWConnection(host: NWEndpoint.Host(host), port: port, using: parameters)
        self.writeTimeout = writeTimeout
    }

    func connect() -> String {
        connection.stateUpdateHandler = { [weak self] state in
            switch state {
            case .ready: self?.update { $0.ready = true }
            // It would wait for another network. The caller decides when to try again.
            case .waiting, .failed, .cancelled: self?.update { $0.failed = true }
            default: break
            }
        }
        condition.lock()
        defer { condition.unlock() }
        if failed { return "network" }
        connection.start(queue: queue)
        while !ready && !failed { condition.wait() }
        return failed ? "network" : ""
    }

    func read() -> (bytes: Data, errorKind: String) {
        condition.lock()
        defer { condition.unlock() }
        if failed { return (Data(), "network") }
        received = nil
        connection.receive(minimumIncompleteLength: 1, maximumLength: Self.piece) { [weak self] bytes, _, isEnd, error in
            self?.update {
                if let bytes, !bytes.isEmpty {
                    $0.received = (bytes, false)
                } else if isEnd && error == nil {
                    $0.received = (Data(), true)
                } else {
                    $0.failed = true
                }
            }
        }
        while received == nil && !failed { condition.wait() }
        if let received { return (received.bytes, "") }
        return (Data(), "network")
    }

    func write(_ bytes: Data) -> String {
        condition.lock()
        defer { condition.unlock() }
        // In pieces, a slow network still shows progress.
        for start in stride(from: 0, to: bytes.count, by: Self.piece) {
            if failed { return "network" }
            let from = bytes.startIndex + start
            let part = bytes[from..<min(from + Self.piece, bytes.endIndex)]
            sent = false
            connection.send(content: part, completion: .contentProcessed { [weak self] error in
                self?.update { if error == nil { $0.sent = true } else { $0.failed = true } }
            })
            let deadline = Date(timeIntervalSinceNow: writeTimeout)
            while !sent && !failed {
                if !condition.wait(until: deadline) && !sent && !failed {
                    failed = true
                    connection.forceCancel()
                    condition.broadcast()
                    return "timeout"
                }
            }
        }
        return failed ? "network" : ""
    }

    func close() {
        update { $0.failed = true }
        // Whatever was sent before still goes out.
        connection.cancel()
    }

    private func update(_ change: (Stream) -> Void) {
        condition.withLock {
            change(self)
            condition.broadcast()
        }
    }
}
