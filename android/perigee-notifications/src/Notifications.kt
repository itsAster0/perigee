package dev.perigee.notifications

import android.Manifest
import android.app.Activity
import android.app.AlarmManager
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import dev.perigee.api.EventDispatchResult
import dev.perigee.api.NativeEvent
import dev.perigee.api.NativeIntegrationHost
import dev.perigee.api.Value
import org.json.JSONObject
import java.util.UUID
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference
import kotlin.concurrent.thread

internal const val PREFIX = "dev.perigee.notifications."
private const val LIMIT = 48
private const val FLAGS = PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT

private fun Context.ledger() = getSharedPreferences(PREFIX + "notices", Context.MODE_PRIVATE)
/** A row that another version of the app wrote may not decode. */
private fun Context.row(id: String) = ledger().getString(id, null)?.let { runCatching { JSONObject(it).toRow() }.getOrNull() }
internal fun Context.alarms() = getSystemService(AlarmManager::class.java)!!
private fun Context.alarm(id: String) = Intent(this, NotificationAlarm::class.java).setAction(PREFIX + id)
internal fun fresh() = UUID.randomUUID().toString()
/** Guards the stored notices and frames of this process. */
internal val lock = Any()

/** What the user could do with a swipe. A frame stays known, so that a redraw doesn't bring it back. */
internal fun Context.dismiss(key: String, nowMs: Long) {
    synchronized(lock) {
        if ('/' !in key) {
            // The app replaced it with one for later, which already took this one down.
            if ((row(key)?.notice?.atMs ?: 0) > nowMs) return
            ledger().edit().remove(key).commit()
        }
        manager().cancel(PREFIX + key, 0)
    }
}

data class PromotedStatus(val supported: Boolean, val allowed: Boolean)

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

    /** Android fixes the sound and vibration of a channel when it is first created. */
    fun channel(id: String, name: String, description: String? = null, silent: Boolean = false): Boolean =
        synchronized(lock) {
            val manager = app.manager()
            if (manager.getNotificationChannel(id) == null && manager.notificationChannels.size >= LIMIT) return false
            val importance = if (silent) NotificationManager.IMPORTANCE_LOW else NotificationManager.IMPORTANCE_DEFAULT
            val channel = NotificationChannel(id, name, importance)
            channel.description = description
            if (silent) {
                channel.setSound(null, null)
                channel.enableVibration(false)
            }
            manager.createNotificationChannel(channel)
            true
        }

    fun post(notice: Notice): Boolean = synchronized(lock) {
        val id = notice.id
        val manager = app.manager()
        if (!manager.areNotificationsEnabled() ||
            (manager.getNotificationChannel(notice.channel)?.importance ?: 0) == 0) return false
        val ledger = app.ledger()
        if (!ledger.contains(id) && ledger.all.size >= LIMIT) return false
        val row = Row(tokenFor(app.row(id), notice, ::fresh), notice, target.name, icon)
        if (!ledger.edit().putString(id, row.toJson().toString()).commit()) return false
        try {
            cancelAlarm(id)
            val now = System.currentTimeMillis()
            if (notice.atMs > now) {
                manager.cancel(PREFIX + id, 0)
                val intent = app.alarm(id).putExtra("id", id).putExtra("token", row.token)
                app.alarms().set(AlarmManager.RTC_WAKEUP, notice.atMs, PendingIntent.getBroadcast(app, 0, intent, FLAGS))
            } else manager.notify(PREFIX + id, 0, app.render(row, now))
            true
        } catch (_: RuntimeException) {
            ledger.edit().remove(id).apply()
            false
        }
    }

    fun promotedStatus() = PromotedStatus(Build.VERSION.SDK_INT >= 36, app.canPromote())

    /** Takes the stored presses of event buttons. Each one is returned at most once. */
    fun drainEvents(): List<ActionEvent> = eventLog.drain(SavedEvents(app))

    /** Replaces the listener of this process. It gets the stored count soon and after each press. */
    fun watchEvents(listener: (Int) -> Unit) {
        thread(name = "perigee-presses") { eventLog.watch(SavedEvents(app), listener) }
    }

    /**
     * Replaces the listener of this process. It gets the latest tap that none has taken, and each
     * later one, and returns whether it took it.
     */
    fun watchOpened(listener: (Opening) -> Boolean) {
        thread(name = "perigee-opened") { openings.watch(listener) }
    }

    /** Reports the tap on a notification that this class didn't post, such as one of a push. */
    fun opened(opening: Opening) = openings.add(opening)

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

    /**
     * Replaces every frame of [group] and shows them at their times, even after this process ended.
     * Returns false for an unknown channel, or while notifications are off. In the latter case the
     * set is stored, so its later frames show once they are on. A [redrawEveryMs] of 0 never redraws.
     */
    fun scheduleFrames(group: String, frames: List<NoticeFrame>, redrawEveryMs: Long = 0): Boolean = synchronized(lock) {
        val channels = frames.mapTo(mutableSetOf()) { it.notice.channel }
        if (channels.any { app.manager().getNotificationChannel(it) == null }) return false
        val set = FrameGroup(frames, redrawEveryMs, target.name, app.resourceName(icon))
        app.frames().schedule(group, set, System.currentTimeMillis())
    }

    /** Forgets the frames of [group] and takes down the ones on screen. */
    fun clearFrames(group: String): Boolean = synchronized(lock) {
        app.frames().clear(group, System.currentTimeMillis())
    }

    /**
     * Forward from onCreate and onNewIntent. Covers the body and the route buttons. Only local state
     * supplies route data, and a repeated intent does nothing.
     */
    fun tap(intent: Intent, enqueue: (String, Map<String, String>) -> Unit): Boolean {
        if (intent.action != PREFIX + "tap") return false
        val id = intent.data?.schemeSpecificPart?.takeIf { it.length <= 129 } ?: return false
        val token = intent.getStringExtra("token") ?: return false
        val opened = synchronized(lock) {
            if ('/' in id) return@synchronized app.frames().open(id, token, intent.data?.fragment) ?: return false
            val opened = app.row(id)?.open(token, intent.data?.fragment, ::fresh) ?: return false
            val next = opened.next
            if (next == null) {
                app.ledger().edit().remove(id).commit()
                // Android retires a notification after a tap on its body, but not on a button.
                app.manager().cancel(PREFIX + id, 0)
            } else {
                app.ledger().edit().putString(id, next.toJson().toString()).commit()
                app.refreshTaps(next)
            }
            opened
        }
        enqueue(opened.route, opened.params)
        val now = System.currentTimeMillis()
        // A tap on a frame names the frame, not its group.
        opened(Opening(id.substringAfterLast('/'), false, intent.data?.fragment, opened.route, opened.params, now))
        return true
    }

    companion object { const val REQUEST = 29401 }
}

/** Explicit, non-exported receiver. Only the latest version may fire. It is drawn as of now. */
class NotificationAlarm : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val id = intent.getStringExtra("id") ?: return
        synchronized(lock) {
            val row = context.row(id) ?: return
            val now = System.currentTimeMillis()
            if (row.token != intent.getStringExtra("token") || row.notice.atMs > now) return
            val manager = context.manager()
            if (manager.areNotificationsEnabled()) {
                runCatching { manager.notify(PREFIX + id, 0, context.render(row, now)) }
            }
        }
    }
}

/** The host buffers a cold tap until its deep-link consumer attaches. */
fun AndroidNotifications.tap(intent: Intent, host: NativeIntegrationHost): EventDispatchResult? {
    var result: EventDispatchResult? = null
    tap(intent) { route, params -> result = host.openRoute(route, params) }
    return result
}

/** Hands a tap to the app's link handler. */
fun NativeIntegrationHost.openRoute(route: String, params: Map<String, String>): EventDispatchResult =
    dispatchEvent(NativeEvent(
        "@perigee/notifications/tap",
        Value.record("route" to Value.Str(route), "params" to Value.Record(params.mapValues { Value.Str(it.value) })),
        System.currentTimeMillis() + 300_000,
    ))
