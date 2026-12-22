package dev.perigee.notifications

import android.Manifest
import android.app.*
import android.content.*
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import dev.perigee.api.EventDispatchResult
import dev.perigee.api.NativeEvent
import dev.perigee.api.NativeIntegrationHost
import dev.perigee.api.Value
import java.util.UUID
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference

private const val PREFIX = "dev.perigee.notifications."
private const val LIMIT = 48
private const val FLAGS = PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT

internal fun consume(id: String, token: String, read: (String) -> String?, remove: (String) -> Unit): Boolean {
    if (token.isEmpty() || read(id) != token) return false
    remove(id)
    return true
}

private fun Context.ledger() = getSharedPreferences(PREFIX + "tokens", Context.MODE_PRIVATE)
private fun Context.manager() = getSystemService(NotificationManager::class.java)!!
private fun Context.alarms() = getSystemService(AlarmManager::class.java)!!
private fun Context.alarm(id: String) = Intent(this, NotificationAlarm::class.java).setAction(PREFIX + id)
private val lock = Any()

class AndroidNotifications(
    context: Context,
    private val target: Class<out Activity>,
    private val icon: Int,
    private val currentActivity: () -> Activity?,
) {
    private val app = context.applicationContext
    private val prompt = AtomicReference<CountDownLatch?>()

    fun permission(request: Boolean): String {
        if (Build.VERSION.SDK_INT >= 33 && request &&
            app.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
            val activity = checkNotNull(currentActivity())
            val done = CountDownLatch(1)
            check(prompt.compareAndSet(null, done))
            try {
                activity.runOnUiThread {
                    if (prompt.get() === done && !activity.isFinishing && !activity.isDestroyed) {
                        runCatching { activity.requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), REQUEST) }
                            .onFailure { done.countDown() }
                    } else done.countDown()
                }
                check(done.await(30, TimeUnit.SECONDS))
            } finally {
                prompt.compareAndSet(done, null)
            }
        }
        return if (app.manager().areNotificationsEnabled()) "granted" else "denied"
    }

    fun permissionResult(code: Int) {
        if (code == REQUEST) prompt.get()?.countDown()
    }

    fun channel(id: String, name: String): Boolean = synchronized(lock) {
        val manager = app.manager()
        if (manager.getNotificationChannel(id) == null && manager.notificationChannels.size >= LIMIT) return false
        manager.createNotificationChannel(NotificationChannel(id, name, NotificationManager.IMPORTANCE_DEFAULT))
        true
    }

    fun post(id: String, channel: String, title: String, body: String, atMs: Long,
             route: String, params: Map<String, String>): Boolean = synchronized(lock) {
        val manager = app.manager()
        if (!manager.areNotificationsEnabled() ||
            (manager.getNotificationChannel(channel)?.importance ?: 0) == 0) return false
        val ledger = app.ledger()
        if (!ledger.contains(id) && ledger.all.size >= LIMIT) return false
        val token = UUID.randomUUID().toString()
        val notice = Notification.Builder(app, channel).setSmallIcon(icon)
            .setContentTitle(title).setContentText(body).setAutoCancel(true)
        if (route.isNotEmpty()) {
            val tap = Intent(app, target).setAction(PREFIX + "tap")
                .setData(Uri.fromParts("perigee-notification", id, null))
                .addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP)
                .putExtra("token", token)
            notice.setContentIntent(PendingIntent.getActivity(app, 0, tap, FLAGS))
        }
        val payload = org.json.JSONObject().put("token", token).put("route", route)
            .put("params", org.json.JSONObject(params)).put("when", atMs)
        if (!ledger.edit().putString(id, payload.toString()).commit()) return false
        try {
            cancelAlarm(id)
            if (atMs > System.currentTimeMillis()) {
                manager.cancel(PREFIX + id, 0)
                val intent = app.alarm(id).putExtra("id", id).putExtra("token", token)
                    .putExtra("notice", notice.build())
                app.alarms().set(AlarmManager.RTC_WAKEUP, atMs, PendingIntent.getBroadcast(app, 0, intent, FLAGS))
            } else manager.notify(PREFIX + id, 0, notice.build())
            true
        } catch (_: RuntimeException) {
            ledger.edit().remove(id).apply()
            false
        }
    }

    private fun cancelAlarm(id: String) {
        PendingIntent.getBroadcast(app, 0, app.alarm(id),
            PendingIntent.FLAG_NO_CREATE or PendingIntent.FLAG_IMMUTABLE)?.let {
            app.alarms().cancel(it)
            it.cancel()
        }
    }

    fun cancel(id: String): Boolean = synchronized(lock) {
        cancelAlarm(id)
        app.manager().cancel(PREFIX + id, 0)
        app.ledger().edit().remove(id).commit()
    }

    /** Forward from onCreate and onNewIntent. Only local state supplies route data. */
    fun tap(intent: Intent, enqueue: (String, Map<String, String>) -> Unit): Boolean {
        if (intent.action != PREFIX + "tap") return false
        val id = intent.data?.schemeSpecificPart?.takeIf { it.length <= 64 } ?: return false
        val token = intent.getStringExtra("token") ?: return false
        val record = synchronized(lock) {
            val ledger = app.ledger()
            val data = org.json.JSONObject(ledger.getString(id, null) ?: return false)
            if (!consume(id, token, { data.getString("token") }) { ledger.edit().remove(it).apply() }) return false
            data
        }
        val params = record.getJSONObject("params")
        enqueue(record.getString("route"), params.keys().asSequence().associateWith(params::getString))
        return true
    }

    companion object { const val REQUEST = 29401 }
}

/** Explicit, non-exported receiver. Only the latest version may fire. */
class NotificationAlarm : BroadcastReceiver() {
    @Suppress("DEPRECATION")
    override fun onReceive(context: Context, intent: Intent) {
        val id = intent.getStringExtra("id") ?: return
        synchronized(lock) {
            val record = context.ledger().getString(id, null) ?: return
            if (org.json.JSONObject(record).getString("token") != intent.getStringExtra("token")) return
            val notice = intent.getParcelableExtra<Notification>("notice") ?: return
            val manager = context.manager()
            if (manager.areNotificationsEnabled()) runCatching { manager.notify(PREFIX + id, 0, notice) }
        }
    }
}

/** The host buffers a cold tap until its deep-link consumer attaches. */
fun AndroidNotifications.tap(intent: Intent, host: NativeIntegrationHost): EventDispatchResult? {
    var result: EventDispatchResult? = null
    tap(intent) { route, params ->
        result = host.dispatchEvent(NativeEvent(
            "@perigee/notifications/tap",
            Value.record("route" to Value.Str(route), "params" to Value.Record(params.mapValues { Value.Str(it.value) })),
            System.currentTimeMillis() + 300_000,
        ))
    }
    return result
}
