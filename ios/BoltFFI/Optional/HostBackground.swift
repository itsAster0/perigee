import PerigeeBridge
import PerigeeBackground

extension Job {
    func wire() -> ScheduledJob {
        ScheduledJob(id: id, handler: handler, input: input, network: network, intervalMs: intervalMs, delayMs: delayMs)
    }
}

final class JobControl: PlatformJobControl, Sendable {
    let run: JobRun
    init(_ run: JobRun) { self.run = run }
    func stopped() -> Bool { run.stopped }
}

final class HostBackground: PlatformBackground, Sendable {
    let jobs: BackgroundJobs
    let hash: String
    init(jobs: BackgroundJobs, hash: String) {
        self.jobs = jobs
        self.hash = hash
    }
    func schedule(job: ScheduledJob) -> Bool {
        jobs.schedule(Job(id: job.id, handler: job.handler, input: job.input, network: job.network,
                          intervalMs: job.intervalMs, delayMs: job.delayMs), hash: hash)
    }
    func cancel(id: String) -> Bool { jobs.cancel(id) }
    func records() -> [JobRecord] {
        jobs.records().map { row in
            JobRecord(id: row.job.id, handler: row.job.handler, network: row.job.network, intervalMs: row.job.intervalMs,
                      lastMs: row.lastMs, result: row.result, error: row.error, scheduled: row.scheduled)
        }
    }
}
