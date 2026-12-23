import CryptoKit
import Foundation

/// Loads `https` images for `ui.Image`, with a disk cache that follows `Cache-Control` and `ETag`.
/// `hosts` lists the servers, `example.com` or `*.example.com` for a name and everything below it.
public final class RemoteImages: @unchecked Sendable {
    /// Image bytes. `version` changes with them. If `reuse` is false, the server forbids keeping them.
    public struct Copy: Sendable {
        public let bytes: Data
        public let version: String
        public let reuse: Bool
        public let checkFirst: Bool
    }

    public enum Failure: String, Sendable {
        case notAllowed = "not allowed"
        case network
        case refused
        case tooLarge = "too large"
        case cancelled
    }

    /// Takes an image off the main thread. It returns false for bytes that are no usable image,
    /// which are then not kept.
    public typealias Show = @Sendable (Copy) -> Bool

    private let hosts: Set<String>
    private let maxDownloadBytes: Int
    private let allowHttpLocalhost: Bool
    let cache: URLCache
    private let queue: OperationQueue
    private let session: URLSession
    private let transfers = Transfers()

    /// iOS keeps no single image above a twentieth of `maxDiskBytes`. `allowHttpLocalhost` allows
    /// `http://localhost`, for a development server. Pass the app's debug flag.
    public convenience init(hosts: [String], folder: URL? = nil, maxDownloadBytes: Int = 8 * 1024 * 1024,
                            maxDiskBytes: Int = 160 * 1024 * 1024, allowHttpLocalhost: Bool = false) {
        self.init(hosts: hosts, folder: folder, maxDownloadBytes: maxDownloadBytes, maxDiskBytes: maxDiskBytes,
                  allowHttpLocalhost: allowHttpLocalhost, protocolClasses: nil)
    }

    init(hosts: [String], folder: URL?, maxDownloadBytes: Int, maxDiskBytes: Int, allowHttpLocalhost: Bool,
         protocolClasses: [AnyClass]?) {
        precondition(maxDownloadBytes > 0 && maxDiskBytes > 0)
        self.hosts = Set(hosts.map { $0.trimmingCharacters(in: .whitespaces).lowercased() })
        self.maxDownloadBytes = maxDownloadBytes
        self.allowHttpLocalhost = allowHttpLocalhost
        let folder = folder ?? FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("dev.perigee.images")
        cache = URLCache(memoryCapacity: 0, diskCapacity: maxDiskBytes, directory: folder)
        let config = URLSessionConfiguration.ephemeral
        config.urlCache = cache
        config.requestCachePolicy = .useProtocolCachePolicy
        config.httpShouldSetCookies = false
        config.httpCookieStorage = nil
        config.urlCredentialStorage = nil
        config.timeoutIntervalForRequest = 15
        config.timeoutIntervalForResource = 60
        config.httpAdditionalHeaders = ["Accept": "image/*"]
        if let protocolClasses { config.protocolClasses = protocolClasses }
        queue = OperationQueue()
        queue.maxConcurrentOperationCount = 1
        queue.qualityOfService = .userInitiated
        session = URLSession(configuration: config, delegate: transfers, delegateQueue: queue)
    }

    deinit { session.invalidateAndCancel() }

    /// Whether `url` is `https` on a listed host.
    public func allows(_ url: URL) -> Bool {
        guard let host = url.host?.lowercased(), !host.isEmpty, url.user == nil, url.password == nil,
              url.absoluteString.utf8.count <= 8 * 1024 else { return false }
        switch url.scheme?.lowercased() {
        case "https":
            return hosts.contains(host) || hosts.contains { $0.hasPrefix("*.") && ".\(host)".hasSuffix($0.dropFirst()) }
        case "http":
            return allowHttpLocalhost && ["localhost", "127.0.0.1", "::1"].contains(host)
        default:
            return false
        }
    }

    /// Calls `show` with the image, unless `shown` already names its version, and `done` with nil once
    /// it is up to date. A stored copy past its time is shown first and again if the server has a new
    /// one. With `no-cache` or `must-revalidate` the server is asked before. The result cancels.
    public func load(_ address: String, shown: String?, show: @escaping Show,
                     done: @escaping @Sendable (Failure?) -> Void) -> @Sendable () -> Void {
        guard let url = URL(string: address), allows(url) else {
            queue.addOperation { done(.notAllowed) }
            return {}
        }
        let request = URLRequest(url: url)
        let task = session.dataTask(with: request)
        let transfer = Transfer(limit: maxDownloadBytes, shown: shown, show: show, done: done,
                                allows: { [weak self] in self?.allows($0) == true },
                                drop: { [cache] in cache.removeCachedResponse(for: request) })
        transfers.add(transfer, for: task)
        queue.addOperation { [cache] in
            // A fresh copy comes again from the task, which then has the same version.
            if let old = cache.cachedResponse(for: request), let response = old.response as? HTTPURLResponse,
               response.statusCode == 200, !response.checkFirst, !old.data.isEmpty,
               !transfer.give(old.data, reuse: true, checkFirst: false) {
                transfer.drop()
            }
            task.resume()
        }
        return { task.cancel() }
    }

    /// Deletes all stored images, for example at logout. A running load stores nothing any more.
    public func clear() {
        transfers.clear()
        cache.removeAllCachedResponses()
    }
}

extension HTTPURLResponse {
    private var rules: [String] {
        (value(forHTTPHeaderField: "Cache-Control") ?? "").lowercased().split(separator: ",")
            .map { $0.trimmingCharacters(in: .whitespaces) }
    }
    /// The server wants to be asked before an old copy is used.
    var checkFirst: Bool {
        rules.contains { $0 == "no-cache" || $0.hasPrefix("no-cache=") || $0 == "must-revalidate" }
            || value(forHTTPHeaderField: "Vary") == "*"
    }
    var mayStore: Bool { !rules.contains("no-store") }
}

/// One load. Used on the session's serial queue only.
private final class Transfer: @unchecked Sendable {
    let limit: Int
    let allows: (URL) -> Bool
    let drop: () -> Void
    private let show: RemoteImages.Show
    private let done: (RemoteImages.Failure?) -> Void
    private var shown: String?
    var keep = true
    var body = Data()
    var failure: RemoteImages.Failure?
    var redirects = 0
    private var given = false

    init(limit: Int, shown: String?, show: @escaping RemoteImages.Show, done: @escaping (RemoteImages.Failure?) -> Void,
         allows: @escaping (URL) -> Bool, drop: @escaping () -> Void) {
        self.limit = limit
        self.shown = shown
        self.show = show
        self.done = done
        self.allows = allows
        self.drop = drop
    }

    func give(_ bytes: Data, reuse: Bool, checkFirst: Bool) -> Bool {
        let version = SHA256.hash(data: bytes).map { String(format: "%02x", $0) }.joined()
        if version == shown { return true }
        guard show(.init(bytes: bytes, version: version, reuse: reuse, checkFirst: checkFirst)) else { return false }
        shown = version
        return true
    }

    /// Hands out the finished download once. iOS asks whether to store it before it reports the end.
    func finish(_ response: URLResponse?) {
        guard !given, failure == nil, let response = response as? HTTPURLResponse else { return }
        given = true
        if body.isEmpty {
            failure = .network
        } else if !give(body, reuse: response.mayStore, checkFirst: response.checkFirst) {
            failure = .refused
            drop()
        }
    }

    func end(_ response: URLResponse?, _ error: (any Error)?) {
        if failure == nil, let error {
            failure = (error as? URLError)?.code == .cancelled ? .cancelled : .network
        }
        finish(response)
        done(failure)
    }
}

private final class Transfers: NSObject, URLSessionDataDelegate, @unchecked Sendable {
    private let lock = NSLock()
    private var active: [Int: Transfer] = [:]

    func add(_ transfer: Transfer, for task: URLSessionTask) {
        lock.withLock { active[task.taskIdentifier] = transfer }
    }
    private func transfer(_ task: URLSessionTask) -> Transfer? { lock.withLock { active[task.taskIdentifier] } }
    func clear() { lock.withLock { for transfer in active.values { transfer.keep = false } } }

    func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                    newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void) {
        guard let transfer = transfer(task) else { return completionHandler(nil) }
        transfer.redirects += 1
        if transfer.redirects > 5 {
            transfer.failure = .refused
        } else if request.url.map(transfer.allows) != true {
            transfer.failure = .notAllowed
        }
        completionHandler(transfer.failure == nil ? request : nil)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse,
                    completionHandler: @escaping (URLSession.ResponseDisposition) -> Void) {
        guard let transfer = transfer(dataTask), let http = response as? HTTPURLResponse, transfer.failure == nil else {
            return completionHandler(.cancel)
        }
        if http.statusCode != 200 {
            transfer.failure = .refused
            if [404, 410].contains(http.statusCode) { transfer.drop() }
        } else if response.expectedContentLength > Int64(transfer.limit) {
            transfer.failure = .tooLarge
        }
        completionHandler(transfer.failure == nil ? .allow : .cancel)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        guard let transfer = transfer(dataTask), transfer.failure == nil else { return }
        guard data.count <= transfer.limit - transfer.body.count else {
            transfer.failure = .tooLarge
            return dataTask.cancel()
        }
        transfer.body.append(data)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, willCacheResponse proposed: CachedURLResponse,
                    completionHandler: @escaping (CachedURLResponse?) -> Void) {
        guard let transfer = transfer(dataTask) else { return completionHandler(nil) }
        transfer.finish(proposed.response)
        let keep = lock.withLock { transfer.keep }
        completionHandler(keep && transfer.failure == nil ? proposed : nil)
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: (any Error)?) {
        lock.withLock { active.removeValue(forKey: task.taskIdentifier) }?.end(task.response, error)
    }
}
