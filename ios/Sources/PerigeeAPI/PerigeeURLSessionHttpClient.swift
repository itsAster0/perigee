import Foundation
import Security

public struct PerigeeHttpResult: Sendable {
    public var status: Int32 = 0
    public var headers: [(String, String)] = []
    public var bytes = Data()
    public var errorKind = ""
    public var limit: Int64 = 0
}

/// Blocking single-hop client for worker threads. Always close the request, including on redirects.
public final class PerigeeURLSessionHttpClient: @unchecked Sendable {
    private let lock = NSLock()
    private var active: [Int64: Transfer] = [:]
    private let protocolClasses: [AnyClass]?

    public convenience init() { self.init(protocolClasses: nil) }
    init(protocolClasses: [AnyClass]?) { self.protocolClasses = protocolClasses }

    public func prepare(requestId: Int64, method: String, url: String, headers: [(String, String)],
                        body: Data, timeoutMs: Int32, maxResponseBytes: Int32, extraCaPems: [Data]) throws {
        guard let url = URL(string: url), ["https", "http"].contains(url.scheme?.lowercased()),
              url.host != nil, url.user == nil, url.password == nil, timeoutMs > 0, maxResponseBytes >= 0
        else { throw URLError(.badURL) }
        var request = URLRequest(url: url)
        request.httpMethod = method
        request.httpShouldHandleCookies = false
        request.timeoutInterval = Double(timeoutMs) / 1000
        for (name, value) in headers where name.lowercased() != "accept-encoding" {
            request.addValue(value, forHTTPHeaderField: name)
        }
        request.setValue("gzip, deflate", forHTTPHeaderField: "Accept-Encoding")
        if !body.isEmpty { request.httpBody = body }

        let config = URLSessionConfiguration.ephemeral
        config.httpShouldSetCookies = false
        config.httpCookieStorage = nil
        config.urlCredentialStorage = nil
        config.urlCache = nil
        config.timeoutIntervalForResource = request.timeoutInterval
        if let protocolClasses { config.protocolClasses = protocolClasses }
        let transfer = try Transfer(request, config, Int(maxResponseBytes), extraCaPems)
        let inserted = lock.withLock {
            guard active[requestId] == nil else { return false }
            active[requestId] = transfer
            return true
        }
        if !inserted {
            transfer.cancel()
            throw URLError(.badURL)
        }
    }

    private func lookup(_ id: Int64) -> Transfer? { lock.withLock { active[id] } }

    public func open(requestId: Int64) -> PerigeeHttpResult {
        lookup(requestId)?.open() ?? PerigeeHttpResult(errorKind: "cancelled")
    }

    public func read(requestId: Int64) -> PerigeeHttpResult {
        lookup(requestId)?.read() ?? PerigeeHttpResult(errorKind: "cancelled")
    }

    public func cancel(requestId: Int64) { lookup(requestId)?.cancel() }

    public func close(requestId: Int64) {
        let transfer = lock.withLock { active.removeValue(forKey: requestId) }
        transfer?.cancel()
    }

    deinit { for transfer in active.values { transfer.cancel() } }
}

// A serial delegate per hop keeps TLS anchors and backpressure local to one request.
private final class Transfer: NSObject, URLSessionDataDelegate, @unchecked Sendable {
    private let condition = NSCondition()
    private let limit: Int
    private let anchors: [SecCertificate]
    private var task: URLSessionDataTask!
    private var session: URLSession!
    private var head: PerigeeHttpResult?
    private var chunk: Data?
    private var received = 0
    private var terminal: PerigeeHttpResult?

    init(_ request: URLRequest, _ config: URLSessionConfiguration, _ limit: Int, _ pems: [Data]) throws {
        self.limit = limit
        self.anchors = try pems.flatMap { pem -> [SecCertificate] in
            let text = String(decoding: pem, as: UTF8.self)
            let blocks = text.components(separatedBy: "-----BEGIN CERTIFICATE-----").dropFirst()
            guard !blocks.isEmpty else { throw URLError(.cannotDecodeContentData) }
            return try blocks.map { block in
                guard let end = block.range(of: "-----END CERTIFICATE-----"),
                      let der = Data(base64Encoded: String(block[..<end.lowerBound].filter { !$0.isWhitespace })),
                      let cert = SecCertificateCreateWithData(nil, der as CFData)
                else { throw URLError(.cannotDecodeContentData) }
                return cert
            }
        }
        super.init()
        session = URLSession(configuration: config, delegate: self, delegateQueue: nil)
        task = session.dataTask(with: request)
    }

    func cancel() {
        condition.withLock {
            terminal = PerigeeHttpResult(errorKind: "cancelled")
            chunk = nil
            condition.broadcast()
        }
        session.invalidateAndCancel()
    }

    func open() -> PerigeeHttpResult {
        task.resume()
        return condition.withLock {
            while head == nil && terminal == nil { condition.wait() }
            return head ?? terminal!
        }
    }

    func read() -> PerigeeHttpResult {
        condition.withLock {
            while chunk == nil && terminal == nil { condition.wait() }
            if let bytes = chunk {
                chunk = nil
                condition.broadcast()
                return PerigeeHttpResult(bytes: bytes)
            }
            return terminal!
        }
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                    newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void) {
        completionHandler(nil)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse,
                    completionHandler: @escaping (URLSession.ResponseDisposition) -> Void) {
        guard let http = response as? HTTPURLResponse else { completionHandler(.cancel); return }
        var result = PerigeeHttpResult(status: Int32(http.statusCode))
        let decoded = http.value(forHTTPHeaderField: "Content-Encoding") != nil
        for (key, raw) in http.allHeaderFields {
            let name = String(describing: key)
            let value = String(describing: raw)
            if decoded && ["content-encoding", "content-length"].contains(name.lowercased()) { continue }
            if name.lowercased() == "set-cookie" {
                // Foundation folds repeated headers. Keep the comma in Expires dates.
                let split = value.replacingOccurrences(of: #",\s*(?=[^\s;,=]+=)"#, with: "\n", options: .regularExpression)
                result.headers += split.split(separator: "\n").map { (name, String($0)) }
            } else {
                result.headers.append((name, value))
            }
        }
        condition.withLock {
            head = result
            condition.broadcast()
        }
        completionHandler(.allow)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        condition.lock()
        defer { condition.unlock() }
        guard data.count <= limit - received else {
            terminal = PerigeeHttpResult(errorKind: "too_large", limit: Int64(limit))
            condition.broadcast()
            dataTask.cancel()
            return
        }
        received += data.count
        // Keep at most one unread chunk. Closing an unread redirect also wakes this wait.
        for offset in stride(from: 0, to: data.count, by: 32 * 1024) {
            while chunk != nil && terminal == nil { condition.wait() }
            if terminal != nil { return }
            chunk = data.subdata(in: offset..<min(offset + 32 * 1024, data.count))
            condition.broadcast()
        }
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        condition.withLock {
            if terminal == nil {
                var kind = ""
                if let error {
                    switch (error as? URLError)?.code {
                    case .cancelled: kind = "cancelled"
                    case .timedOut: kind = "timeout"
                    default: kind = "network"
                    }
                }
                terminal = PerigeeHttpResult(errorKind: kind)
            }
            condition.broadcast()
        }
    }

    func urlSession(_ session: URLSession, didReceive challenge: URLAuthenticationChallenge,
                    completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void) {
        guard !anchors.isEmpty, challenge.protectionSpace.authenticationMethod == NSURLAuthenticationMethodServerTrust,
              let trust = challenge.protectionSpace.serverTrust else {
            completionHandler(.performDefaultHandling, nil)
            return
        }
        guard SecTrustSetAnchorCertificates(trust, anchors as CFArray) == errSecSuccess,
              SecTrustSetAnchorCertificatesOnly(trust, false) == errSecSuccess,
              SecTrustEvaluateWithError(trust, nil) else {
            completionHandler(.cancelAuthenticationChallenge, nil)
            return
        }
        completionHandler(.useCredential, URLCredential(trust: trust))
    }
}
