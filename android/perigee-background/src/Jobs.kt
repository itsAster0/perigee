package dev.perigee.background

import android.app.job.JobInfo
import android.app.job.JobParameters
import android.app.job.JobScheduler
import android.app.job.JobService
import android.content.ComponentName
import android.content.Context
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.PersistableBundle
import org.json.JSONObject
import java.util.UUID
import java.util.concurrent.ArrayBlockingQueue
import java.util.concurrent.ThreadPoolExecutor
import java.util.concurrent.TimeUnit

data class Job(
    val id: String, val handler: String, val input: String, val network: Boolean,
    val intervalMs: Long, val delayMs: Long,
)

data class Record(val job: Job, val lastMs: Long, val result: String, val error: String, val scheduled: Boolean)
data class Outcome(val result: String, val error: String = "")

class Run internal constructor() {
    @Volatile var stopped = false
        internal set
    /** Asked for by [AndroidJobs.wake] during this run. */
    internal var next: Wake? = null
}

internal class Wake(val job: Job, val hash: String)

internal class Runs {
    private val active = mutableMapOf<Int, Run>()
    @Synchronized fun begin(id: Int): Run? {
        if (id in active || active.size >= 8) return null
        return Run().also { active[id] = it }
    }
    @Synchronized fun stop(id: Int) { active[id]?.stopped = true }
    /** Returns false if none runs that could be followed by [next]. */
    @Synchronized fun follow(id: Int, next: Wake): Boolean {
        val run = active[id] ?: return false
        run.next = next
        return true
    }
    @Synchronized fun end(id: Int, run: Run): Wake? {
        active.remove(id, run)
        return run.next
    }
}

/** Install once from Application.onCreate, including service-only process starts. */
class AndroidJobs(
    context: Context,
    private val slots: Map<String, Int>,
    private val execute: (Job, String, Run) -> Outcome,
) {
    private val app = context.applicationContext
    private val store = app.getSharedPreferences("dev.perigee.jobs", Context.MODE_PRIVATE)
    private val scheduler = app.getSystemService(JobScheduler::class.java)!!
    private val runs = Runs()
    private val worker = ThreadPoolExecutor(1, 1, 30, TimeUnit.SECONDS, ArrayBlockingQueue(8)).apply {
        allowCoreThreadTimeOut(true)
    }

    init {
        require(slots.size in 1..8 && slots.values.toSet().size == slots.size)
    }

    fun install() {
        check(installed == null)
        installed = this
    }

    /**
     * Runs [job] once, as soon as Android allows, such as for a push message. It replaces a job with
     * this ID that waits. If one runs, this one follows it, so no message is missed.
     */
    fun wake(job: Job, hash: String): Boolean {
        val slot = slots[job.id] ?: return false
        return runs.follow(slot, Wake(job, hash)) || schedule(job.copy(intervalMs = 0, delayMs = 0), hash, urgent = true)
    }

    fun schedule(job: Job, hash: String): Boolean = schedule(job, hash, urgent = false)

    @Synchronized private fun schedule(job: Job, hash: String, urgent: Boolean): Boolean {
        val slot = slots[job.id] ?: return false
        if (hash.length != 64 || job.input.toByteArray().size > 4096 || job.handler.length !in 1..64) return false
        val version = UUID.randomUUID().toString()
        val extras = PersistableBundle().apply { putString("version", version) }
        fun submit(expedited: Boolean) = runCatching {
            val builder = JobInfo.Builder(slot, ComponentName(app, BackgroundService::class.java))
                .setPersisted(true).setExtras(extras)
            if (job.network) builder.setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
            if (expedited && Build.VERSION.SDK_INT >= 31) builder.setExpedited(true)
            else if (job.intervalMs > 0) builder.setPeriodic(job.intervalMs)
            else builder.setMinimumLatency(job.delayMs)
            scheduler.schedule(builder.build()) == JobScheduler.RESULT_SUCCESS
        }.getOrDefault(false)
        val previous = store.getString(job.id, null)
        val old = previous?.let(::JSONObject)
        val data = JSONObject().put("hash", hash).put("version", version)
            .put("handler", job.handler).put("input", job.input).put("network", job.network)
            .put("interval", job.intervalMs).put("delay", job.delayMs).put("scheduled", true)
        if (old != null && old.optString("hash") == hash && old.optString("handler") == job.handler) {
            data.put("last", old.optLong("last")).put("result", old.optString("result")).put("error", old.optString("error"))
        }
        if (!store.edit().putString(job.id, data.toString()).commit()) return false
        // Android may refuse the faster kind.
        val accepted = (urgent && submit(expedited = true)) || submit(expedited = false)
        if (accepted) runs.stop(slot) else store.edit().putString(job.id, previous).commit()
        return accepted
    }

    @Synchronized fun cancel(id: String): Boolean {
        val slot = slots[id] ?: return false
        runs.stop(slot)
        scheduler.cancel(slot)
        return store.edit().remove(id).commit()
    }

    private fun read(id: String) = store.getString(id, null)?.let(::JSONObject)
    private fun JSONObject.job(id: String) = Job(id, getString("handler"), getString("input"),
        getBoolean("network"), getLong("interval"), getLong("delay"))

    @Synchronized fun records(): List<Record> = slots.keys.mapNotNull { id ->
        val row = read(id) ?: return@mapNotNull null
        Record(row.job(id), row.optLong("last"), row.optString("result"), row.optString("error"),
            row.optBoolean("scheduled") && scheduler.getPendingJob(slots.getValue(id)) != null)
    }

    private fun perform(id: String, version: String, run: Run): Outcome {
        val row = synchronized(this) { read(id) }
        if (row == null || row.optString("version") != version || !row.optBoolean("scheduled")) {
            return Outcome("failure", "stale")
        }
        if (run.stopped) return Outcome("retry", "cancelled")
        return execute(row.job(id), row.getString("hash"), run)
    }

    @Synchronized private fun record(id: String, version: String, outcome: Outcome) {
        val row = read(id) ?: return
        if (row.optString("version") != version) return
        val periodic = row.getLong("interval") > 0
        val scheduled = periodic || outcome.result == "retry"
        row.put("last", System.currentTimeMillis()).put("result", outcome.result.take(16))
            .put("error", outcome.error.take(64)).put("scheduled", scheduled)
        if (!scheduled) row.put("input", "")
        store.edit().putString(id, row.toString()).commit()
    }

    internal fun start(params: JobParameters, finish: (Run, Boolean) -> Unit): Run? {
        val slot = params.jobId
        val id = slots.entries.firstOrNull { it.value == slot }?.key ?: return null
        val version = params.extras.getString("version") ?: return null
        val run = runs.begin(slot)
        if (run == null) {
            val rejected = Run()
            Handler(Looper.getMainLooper()).post { finish(rejected, true) }
            return rejected
        }
        worker.execute {
            val outcome = runCatching { perform(id, version, run) }.getOrDefault(Outcome("failure", "host"))
            try {
                record(id, version, if (run.stopped) Outcome("retry", "cancelled") else outcome)
            } finally {
                val next = runs.end(slot, run)
                Handler(Looper.getMainLooper()).post {
                    finish(run, outcome.result == "retry" && next == null)
                    // Android would stop a run that it doesn't know to be over.
                    if (next != null) worker.execute { wake(next.job, next.hash) }
                }
            }
        }
        return run
    }

    companion object {
        @Volatile internal var installed: AndroidJobs? = null
            private set
    }
}

class BackgroundService : JobService() {
    private val active = mutableMapOf<Int, Run>()

    override fun onStartJob(params: JobParameters): Boolean {
        val run = AndroidJobs.installed?.start(params) { completed, retry ->
            if (active.remove(params.jobId, completed)) jobFinished(params, retry)
        } ?: return false
        active[params.jobId] = run
        return true
    }

    override fun onStopJob(params: JobParameters): Boolean {
        active.remove(params.jobId)?.stopped = true
        return true
    }
}
