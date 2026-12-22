#if DEBUG
import Foundation

/// Transport-neutral debug hot-reload and inspection target implemented by `BoltFfiEngine` in DEBUG builds.
public protocol DevReloadTarget: AnyObject, Sendable {
    func reloadCandidate(_ candidate: Data) throws -> String
    func inspect(surface: Int32) throws -> String
}

/// Latest status emitted by `DevReloadClient`.
public enum DevReloadStatus: Equatable, Sendable {
    case connecting
    case connected
    case fresh(hash: String, revision: Int64?)
    case stale(phase: String, message: String, lastValidHash: String?)
    case disconnected(reason: String)
}

/// Debug-only hot-reload and inspector client speaking the `perigee dev` WebSocket protocol
/// (`ws://127.0.0.1:8089`). Compiled out completely in Release builds.
public final class DevReloadClient: @unchecked Sendable {
    public static let defaultPort: Int = 8089
    private static let maxReconnectBackoffSec: TimeInterval = 3.0

    private let url: URL
    private let target: DevReloadTarget
    private let surface: Int32
    private let reconnect: Bool
    private let onStatus: (@Sendable (DevReloadStatus) -> Void)?

    private let lock = NSLock()
    private let session: URLSession
    private var task: URLSessionWebSocketTask?
    private var started = false
    private var closed = false
    private var lastAppliedHash: String?
    private var stale = false
    private var backoffSec: TimeInterval = 0.5

    /// Parses a `ws://host[:port]` URL, defaulting to port 8089. Returns `nil` for non-`ws` or invalid URLs.
    public static func parseURL(_ urlString: String) -> URL? {
        let trimmed = urlString.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty,
              !trimmed.unicodeScalars.contains(where: { $0.value < 0x20 }),
              var components = URLComponents(string: trimmed),
              components.scheme?.lowercased() == "ws",
              let host = components.host, !host.isEmpty
        else {
            return nil
        }
        if components.port == nil {
            components.port = defaultPort
        } else if let p = components.port, p < 1 || p > 65535 {
            return nil
        }
        if components.path.isEmpty {
            components.path = "/"
        }
        return components.url
    }

    public init?(
        urlString: String,
        target: DevReloadTarget,
        surface: Int32 = 1,
        initialHash: String? = nil,
        reconnect: Bool = true,
        onStatus: (@Sendable (DevReloadStatus) -> Void)? = nil
    ) {
        guard let parsed = Self.parseURL(urlString) else { return nil }
        self.url = parsed
        self.target = target
        self.surface = surface
        self.lastAppliedHash = initialHash
        self.reconnect = reconnect
        self.onStatus = onStatus
        let cfg = URLSessionConfiguration.ephemeral
        cfg.waitsForConnectivity = false
        self.session = URLSession(configuration: cfg)
    }

    deinit {
        close()
    }

    public func start() {
        lock.lock()
        guard !started, !closed else {
            lock.unlock()
            return
        }
        started = true
        lock.unlock()
        connect()
    }

    public func close() {
        lock.lock()
        if closed {
            lock.unlock()
            return
        }
        closed = true
        let active = task
        task = nil
        lock.unlock()
        active?.cancel(with: .normalClosure, reason: nil)
        session.invalidateAndCancel()
    }

    private func connect() {
        lock.lock()
        if closed {
            lock.unlock()
            return
        }
        var request = URLRequest(url: url)
        request.timeoutInterval = 5
        let ws = session.webSocketTask(with: request)
        ws.maximumMessageSize = 16 * 1024 * 1024
        task = ws
        lock.unlock()

        onStatus?(.connecting)
        ws.resume()
        ws.send(.string(#"{"kind":"host_hello"}"#)) { [weak self] error in
            guard let self else { return }
            if let error {
                self.handleDisconnect(ws: ws, reason: error.localizedDescription)
                return
            }
            self.lock.lock()
            self.backoffSec = 0.5
            self.lock.unlock()
            self.onStatus?(.connected)
            self.receiveNext(ws: ws)
        }
    }

    private func receiveNext(ws: URLSessionWebSocketTask) {
        ws.receive { [weak self] result in
            guard let self else { return }
            switch result {
            case .failure(let error):
                self.handleDisconnect(ws: ws, reason: error.localizedDescription)
            case .success(let message):
                switch message {
                case .string(let text):
                    if let reply = self.handleTextMessage(text) {
                        ws.send(.string(reply)) { _ in }
                    }
                case .data(let data):
                    if let reply = self.applyCandidate(data, revision: nil) {
                        ws.send(.string(reply)) { _ in }
                    }
                @unknown default:
                    break
                }
                self.lock.lock()
                let keepGoing = !self.closed && self.task === ws
                self.lock.unlock()
                if keepGoing {
                    self.receiveNext(ws: ws)
                }
            }
        }
    }

    private func handleDisconnect(ws: URLSessionWebSocketTask, reason: String) {
        lock.lock()
        let isClosed = closed
        if task === ws {
            task = nil
        }
        let delay = backoffSec
        backoffSec = min(backoffSec * 2.0, Self.maxReconnectBackoffSec)
        lock.unlock()

        ws.cancel(with: .goingAway, reason: nil)
        onStatus?(.disconnected(reason: isClosed ? "closed" : reason))

        guard reconnect, !isClosed else { return }
        DispatchQueue.global(qos: .utility).asyncAfter(deadline: .now() + delay) { [weak self] in
            self?.connect()
        }
    }

    /// Processes a single JSON text message from `perigee dev`. Returns an optional reply JSON frame.
    internal func handleTextMessage(_ text: String) -> String? {
        guard let data = text.data(using: .utf8),
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let kind = obj["kind"] as? String
        else {
            onStatus?(.stale(phase: "protocol", message: "invalid JSON", lastValidHash: nil))
            return nil
        }

        switch kind {
        case "reload":
            guard let encoded = obj["bundle_base64"] as? String else { return nil }
            let revision = (obj["revision"] as? NSNumber)?.int64Value
            let eventHash = obj["hash"] as? String
            lock.lock()
            let skip = !stale && eventHash != nil && eventHash == lastAppliedHash
            let lastHash = lastAppliedHash
            lock.unlock()
            if skip { return nil }
            guard let candidate = Data(base64Encoded: encoded) else {
                lock.lock()
                stale = true
                lock.unlock()
                onStatus?(.stale(phase: "decode", message: "invalid base64", lastValidHash: lastHash))
                return nil
            }
            return applyCandidate(candidate, revision: revision)

        case "rejected":
            let phase = (obj["phase"] as? String).flatMap { $0.isEmpty ? nil : $0 } ?? "rejected"
            let message = (obj["message"] as? String) ?? ""
            let lastValidHash = obj["last_valid_hash"] as? String
            lock.lock()
            stale = true
            lock.unlock()
            onStatus?(.stale(phase: phase, message: message, lastValidHash: lastValidHash))
            return nil

        case "inspect_request":
            let reqId = (obj["id"] as? String) ?? ""
            return buildInspectResponse(reqId: reqId)

        default:
            return nil
        }
    }

    @discardableResult
    internal func applyCandidate(_ candidate: Data, revision: Int64?) -> String? {
        do {
            let hash = try target.reloadCandidate(candidate)
            lock.lock()
            lastAppliedHash = hash
            stale = false
            lock.unlock()
            onStatus?(.fresh(hash: hash, revision: revision))
            return nil
        } catch let error as PerigeeError {
            lock.lock()
            stale = true
            let lastHash = lastAppliedHash
            lock.unlock()
            onStatus?(.stale(phase: error.code.rawValue, message: error.reason, lastValidHash: lastHash))
            return buildReloadError(revision: revision, code: error.code.rawValue, message: error.reason)
        } catch {
            lock.lock()
            stale = true
            let lastHash = lastAppliedHash
            lock.unlock()
            onStatus?(.stale(phase: "reload", message: error.localizedDescription, lastValidHash: lastHash))
            return buildReloadError(revision: revision, code: "reload", message: error.localizedDescription)
        }
    }

    private func buildReloadError(revision: Int64?, code: String, message: String) -> String {
        var envelope: [String: Any] = [
            "kind": "reload_error",
            "code": code,
            "message": message,
        ]
        if let revision {
            envelope["revision"] = revision
        }
        if let encoded = try? JSONSerialization.data(withJSONObject: envelope),
           let json = String(data: encoded, encoding: .utf8)
        {
            return json
        }
        return #"{"kind":"reload_error","code":"reload","message":"client refused reload"}"#
    }

    private func buildInspectResponse(reqId: String) -> String {
        let payloadObj: Any
        do {
            let raw = try target.inspect(surface: surface)
            if let data = raw.data(using: .utf8),
               let parsed = try? JSONSerialization.jsonObject(with: data)
            {
                payloadObj = parsed
            } else {
                payloadObj = ["error": "invalid inspection payload", "code": "invalid"]
            }
        } catch let error as PerigeeError {
            payloadObj = ["error": error.reason, "code": error.code.rawValue]
        } catch {
            payloadObj = ["error": error.localizedDescription, "code": "error"]
        }
        let envelope: [String: Any] = [
            "kind": "inspect_response",
            "id": reqId,
            "payload": payloadObj,
        ]
        if let encoded = try? JSONSerialization.data(withJSONObject: envelope),
           let json = String(data: encoded, encoding: .utf8)
        {
            return json
        }
        return #"{"kind":"inspect_response","id":"","payload":{"error":"encode failed","code":"error"}}"#
    }
}
#endif
