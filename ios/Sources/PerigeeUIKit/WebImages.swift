import Foundation
import PerigeeAPI

func isWebImageSource(_ source: String) -> Bool {
    let lower = source.trimmingCharacters(in: .whitespacesAndNewlines).prefix(8).lowercased()
    return lower.hasPrefix("https://") || lower.hasPrefix("http://")
}

/// Views of one URL share a download, and one that no view waits for any more stops.
@MainActor
final class WebImages<T: Sendable> {
    /// A decoded image is used this long before the disk cache or its server is asked again.
    nonisolated static var recheck: TimeInterval { 60 }
    /// A failed URL rests this long, so that a scrolling list doesn't repeat it for every row.
    nonisolated static var retry: TimeInterval { 10 }

    var source: RemoteImages?
    var clock: () -> TimeInterval = { ProcessInfo.processInfo.systemUptime }
    private let decode: @Sendable (Data) -> T?
    private let cached: (String) -> T?
    private let cache: (String, T) -> Void

    /// The last load of a URL. Without a version it failed.
    private struct Known {
        var version: String?
        var checkFirst: Bool
        var at: TimeInterval
    }

    private final class Job {
        var waiting: [ObjectIdentifier: Request] = [:]
        var image: T?
        var cancelled = false
        var stop: @Sendable () -> Void = {}
        let epoch: Int
        init(epoch: Int) { self.epoch = epoch }
    }

    @MainActor
    final class Request {
        fileprivate let onImage: (T?) -> Void
        fileprivate var stop: () -> Void = {}
        fileprivate init(_ onImage: @escaping (T?) -> Void) { self.onImage = onImage }
        func cancel() { stop() }
    }

    private var jobs: [String: Job] = [:]
    private var known: [String: Known] = [:]
    private var epoch = 0

    init(decode: @escaping @Sendable (Data) -> T?, cached: @escaping (String) -> T?, cache: @escaping (String, T) -> Void) {
        self.decode = decode
        self.cached = cached
        self.cache = cache
    }

    /// Calls `onImage` with each version of the image, at once if it is in memory, or with nil if it
    /// can't load. Nil after an image means that a check of it failed.
    func request(_ url: String, onImage: @escaping (T?) -> Void) -> Request {
        let request = Request(onImage)
        guard let source else {
            onImage(nil)
            return request
        }
        let last = known[url]
        let age = last.map { clock() - $0.at } ?? .infinity
        let image = last?.version == nil ? nil : cached(url)
        let visible = image != nil && (age < Self.recheck || last?.checkFirst == false)
        if visible { onImage(image) }
        if visible && age < Self.recheck { return request }
        if let last, last.version == nil, age < Self.retry {
            onImage(nil)
            return request
        }
        let running = jobs[url]
        let job = running ?? Job(epoch: epoch)
        jobs[url] = job
        let id = ObjectIdentifier(request)
        job.waiting[id] = request
        request.stop = { [weak self, weak job] in
            guard let self, let job, job.waiting.removeValue(forKey: id) != nil, job.waiting.isEmpty else { return }
            job.cancelled = true
            job.stop()
            if self.jobs[url] === job { self.jobs[url] = nil }
        }
        if running != nil {
            if !visible, let image = job.image { onImage(image) }
            return request
        }
        job.stop = source.load(url, shown: visible ? last?.version : nil, show: { [decode] copy in
            guard let image = decode(copy.bytes) else { return false }
            DispatchQueue.main.async { self.arrived(url, job, copy, image) }
            return true
        }, done: { failure in
            if let failure, failure != .cancelled {
                // The address can carry a secret, so only the host is logged.
                NSLog("Perigee: image from %@: %@", URL(string: url)?.host ?? "?", failure.rawValue)
            }
            DispatchQueue.main.async { self.ended(url, job, failure) }
        })
        return request
    }

    private func arrived(_ url: String, _ job: Job, _ copy: RemoteImages.Copy, _ image: T) {
        guard !job.cancelled else { return }
        if !copy.reuse {
            known[url] = nil
        } else if job.epoch == epoch {
            cache(url, image)
            remember(url, Known(version: copy.version, checkFirst: copy.checkFirst, at: clock()))
        }
        job.image = image
        for request in job.waiting.values { request.onImage(image) }
    }

    private func ended(_ url: String, _ job: Job, _ failure: RemoteImages.Failure?) {
        guard !job.cancelled else { return }
        if jobs[url] === job { jobs[url] = nil }
        if failure == nil {
            if known[url]?.version != nil { known[url]?.at = clock() }
            return
        }
        // An image that may show unchecked stays, and its next check waits as long as after a good one.
        let last = known[url]
        remember(url, Known(version: last?.checkFirst == false ? last?.version : nil, checkFirst: false, at: clock()))
        for request in job.waiting.values { request.onImage(nil) }
    }

    private func remember(_ url: String, _ value: Known) {
        if known.count >= 512, known[url] == nil {
            let now = clock()
            known = known.filter { now - $0.value.at < Self.recheck }
            if known.count >= 512 { known.removeAll() }
        }
        known[url] = value
    }

    /// Forgets what is in memory. Loads that run now aren't kept either.
    func forget() {
        epoch += 1
        known.removeAll()
    }
}
