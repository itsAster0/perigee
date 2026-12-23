package dev.perigee.jobs

import android.app.Activity
import android.app.Application
import android.content.Intent
import android.os.Bundle
import android.util.Log
import android.widget.TextView
import dev.perigee.api.NativeIntegrationHost
import dev.perigee.api.Value
import dev.perigee.background.*
import dev.perigee.boltffi.*
import dev.perigee.boltffi.generated.echo
import dev.perigee.boltffi.generated.jobHash
import dev.perigee.boltffi.generated.runJob
import dev.perigee.notifications.AndroidNotifications
import dev.perigee.notifications.tap
import dev.perigee.view.AndroidNativeBridge
import dev.perigee.view.BackgroundEventDispatcher

class JobsApplication : Application() {
    val host = NativeIntegrationHost.create("android", dispatcher = BackgroundEventDispatcher())
    val notices by lazy {
        AndroidNotifications(this, MainActivity::class.java, android.R.drawable.ic_dialog_info) { null }
    }
    val jobs by lazy {
        AndroidJobs(this, mapOf("news" to 5570)) { job, hash, run ->
            val answer = runJob(job.wire(), hash, JobControl(run), HostNotifications(notices))
            if (answer.detail.isNotEmpty()) Log.w("Jobs", "${answer.error}: ${answer.detail}")
            Outcome(answer.result, answer.error)
        }
    }

    override fun onCreate() {
        super.onCreate()
        val bridge = AndroidNativeBridge(host)
        bridge.onStartup()
        registerActivityLifecycleCallbacks(bridge.activityCallbacks())
        jobs.install()
    }
}

class MainActivity : Activity() {
    private val app get() = application as JobsApplication
    private val label by lazy {
        TextView(this).apply {
            textSize = 24f
            gravity = android.view.Gravity.CENTER
        }
    }
    private var taps = 0

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(label)
        // adb shell am start -n dev.perigee.jobs/.MainActivity --es echo ws://localhost:8765
        intent.getStringExtra("echo")?.let { url ->
            Thread {
                val report = runCatching { echo(url, HostSockets()) }.getOrElse { it.toString() }
                Log.i("Jobs", "echo $url\n$report")
                runOnUiThread { label.text = report }
            }.start()
            return
        }
        val tap = app.notices.tap(intent, app.host)
        app.host.setEventConsumer { event ->
            val fields = (event.payload as Value.Record).fields
            val route = (fields["route"] as? Value.Str)?.value
            if (event.channel != "@perigee/notifications/tap" || route !in setOf("inbox", "settings")) {
                false
            } else {
                runOnUiThread { label.text = "Opened $route, taps ${++taps}" }
                true
            }
        }
        // A pack uses `watch_events` instead. This app has no engine while it is open.
        app.notices.watchEvents { count -> if (count > 0) runOnUiThread { label.append("\nPresses $count") } }
        if (tap == null && savedInstanceState == null) {
            Thread {
                val jobs = HostBackground(app.jobs, jobHash())
                val scheduled = jobs.schedule(Job("news", "refresh", "new", true, 3600000, 0).wire())
                runOnUiThread { if (taps == 0) label.text = if (scheduled) "Scheduled" else "Failed" }
            }.start()
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        app.notices.tap(intent, app.host)
    }

    override fun onDestroy() {
        app.host.setEventConsumer(null)
        super.onDestroy()
    }
}
