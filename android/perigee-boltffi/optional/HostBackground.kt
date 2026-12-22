package dev.perigee.boltffi

import dev.perigee.background.*
import dev.perigee.boltffi.generated.*

fun Job.wire() = ScheduledJob(id, handler, input, network, intervalMs, delayMs)

class JobControl(private val run: Run) : PlatformJobControl {
    override fun stopped() = run.stopped
}

class HostBackground(private val jobs: AndroidJobs, private val hash: String) : PlatformBackground {
    override fun schedule(job: ScheduledJob) = with(job) {
        jobs.schedule(Job(id, handler, input, network, intervalMs, delayMs), hash)
    }
    override fun cancel(id: String) = jobs.cancel(id)
    override fun records() = jobs.records().map { row ->
        with(row.job) { JobRecord(id, handler, network, intervalMs, row.lastMs, row.result, row.error, row.scheduled) }
    }
}
