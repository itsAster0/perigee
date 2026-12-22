import Foundation
#if os(iOS)
import BackgroundTasks
#endif

public struct Job: Codable, Sendable {
    public let id, handler, input: String
    public let network: Bool
    public let intervalMs, delayMs: Int64

    public init(id: String, handler: String, input: String, network: Bool, intervalMs: Int64, delayMs: Int64) {
        self.id = id
        self.handler = handler
        self.input = input
        self.network = network
        self.intervalMs = intervalMs
        self.delayMs = delayMs
    }
}

public struct Outcome: Sendable {
    public let result, error: String
    public init(_ result: String, error: String = "") {
        self.result = result
        self.error = error
    }
}

public struct Record: Codable, Sendable {
    public fileprivate(set) var job: Job
    public let hash: String
    public fileprivate(set) var lastMs: Int64 = 0
    public fileprivate(set) var result = ""
    public fileprivate(set) var error = ""
    public fileprivate(set) var scheduled = true
    fileprivate var version = UUID()
}

public final class JobRun: @unchecked Sendable {
    fileprivate let record: Record
    private let lock = NSLock()
    private var cancelled = false
    public var stopped: Bool { lock.withLock { cancelled } }
    public func stop() { lock.withLock { cancelled = true } }
    fileprivate init(_ record: Record) { self.record = record }
}

public final class BackgroundJobs: @unchecked Sendable {
    public typealias Execute = @Sendable (Job, String, JobRun) -> Outcome
    private let slots: [String: String]
    private let store: UserDefaults
    private let lock = NSLock()
    private var running: [String: JobRun] = [:]
    private let submit: (String, Bool, Int64) -> Bool
    private let remove: (String) -> Void
    private let execute: Execute

    init(slots: [String: String], store: UserDefaults, submit: @escaping (String, Bool, Int64) -> Bool,
         cancel: @escaping (String) -> Void, execute: @escaping Execute) {
        precondition((1...8).contains(slots.count) && Set(slots.values).count == slots.count)
        self.slots = slots
        self.store = store
        self.submit = submit
        self.remove = cancel
        self.execute = execute
    }

    private func key(_ id: String) -> String { "dev.perigee.background." + id }
    private func read(_ id: String) -> Record? {
        guard let data = store.data(forKey: key(id)), data.count <= 32768 else { return nil }
        return try? JSONDecoder().decode(Record.self, from: data)
    }

    public func schedule(_ job: Job, hash: String) -> Bool {
        lock.withLock {
            guard let slot = slots[job.id], hash.utf8.count == 64, job.input.utf8.count <= 4096,
                  (1...64).contains(job.handler.utf8.count) else { return false }
            var row = Record(job: job, hash: hash)
            if let previous = read(job.id), previous.hash == hash, previous.job.handler == job.handler {
                row.lastMs = previous.lastMs
                row.result = previous.result
                row.error = previous.error
            }
            guard let data = try? JSONEncoder().encode(row),
                  submit(slot, job.network, max(job.delayMs, job.intervalMs)) else { return false }
            running[job.id]?.stop()
            store.set(data, forKey: key(job.id))
            return true
        }
    }

    public func records() -> [Record] {
        lock.withLock { slots.keys.sorted().compactMap(read) }
    }

    public func cancel(_ id: String) -> Bool {
        lock.withLock {
            guard let slot = slots[id] else { return false }
            running[id]?.stop()
            remove(slot)
            store.removeObject(forKey: key(id))
            return true
        }
    }

    func begin(_ id: String) -> JobRun? {
        lock.withLock {
            guard running[id] == nil, let row = read(id), row.scheduled else { return nil }
            let run = JobRun(row)
            running[id] = run
            return run
        }
    }

    func finish(_ run: JobRun, _ outcome: Outcome) -> Bool {
        lock.withLock {
            let id = run.record.job.id
            guard running[id] === run else { return false }
            running[id] = nil
            guard var row = read(id), row.version == run.record.version, let slot = slots[id] else { return false }
            let job = row.job
            let final = run.stopped ? Outcome("retry", error: "cancelled") : outcome
            row.result = String(final.result.prefix(16))
            row.error = String(final.error.prefix(64))
            row.lastMs = Int64(Date().timeIntervalSince1970 * 1000)
            row.scheduled = job.intervalMs > 0 || row.result == "retry"
            if row.scheduled && !submit(slot, job.network, max(900_000, job.intervalMs)) {
                row.scheduled = false
                row.result = "failure"
                row.error = "schedule"
            }
            if !row.scheduled {
                row.job = Job(id: id, handler: job.handler, input: "", network: job.network,
                              intervalMs: job.intervalMs, delayMs: job.delayMs)
            }
            store.set(try? JSONEncoder().encode(row), forKey: key(id))
            return row.result == "success"
        }
    }

    #if os(iOS)
    public convenience init(slots: [String: String], execute: @escaping Execute) {
        self.init(slots: slots, store: .standard, submit: { identifier, network, ms in
            let request = BGProcessingTaskRequest(identifier: identifier)
            request.requiresNetworkConnectivity = network
            request.earliestBeginDate = Date(timeIntervalSinceNow: Double(ms) / 1000)
            do {
                try BGTaskScheduler.shared.submit(request)
                return true
            } catch { return false }
        }, cancel: { BGTaskScheduler.shared.cancel(taskRequestWithIdentifier: $0) }, execute: execute)
    }

    /// Register during application launch, before any scene is connected.
    @MainActor public func install() -> Bool {
        for (id, identifier) in slots {
            let accepted = BGTaskScheduler.shared.register(forTaskWithIdentifier: identifier, using: nil) { task in
                guard let run = self.begin(id) else {
                    task.setTaskCompleted(success: false)
                    return
                }
                task.expirationHandler = { run.stop() }
                DispatchQueue.global(qos: .utility).async {
                    let result = self.execute(run.record.job, run.record.hash, run)
                    let success = self.finish(run, result)
                    task.expirationHandler = nil
                    task.setTaskCompleted(success: success)
                }
            }
            if !accepted { return false }
        }
        return true
    }
    #endif
}
