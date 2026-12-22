package dev.perigee.notifications

import android.app.AlarmManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.Build
import android.util.AtomicFile
import java.io.File
import java.io.IOException
import kotlin.concurrent.thread

private const val KEEP = PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
private const val FIND = PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_NO_CREATE

internal fun Context.frames() = Frames(AndroidFrames(this), ::fresh)

/** A build that strips resource names keeps the number, which [AndroidFrames.icon] also reads. */
internal fun Context.resourceName(id: Int): String =
    runCatching { resources.getResourceName(id) }.getOrNull()
        ?.takeIf { resources.getIdentifier(it, null, null) == id } ?: id.toString()

private class AndroidFrames(private val app: Context) : FrameDevice {
    // Not in a backup: another device shows none of this.
    private val file = AtomicFile(File(app.noBackupFilesDir, "perigee-notification-frames.json"))
    private val saved = app.getSharedPreferences(PREFIX + "frames", Context.MODE_PRIVATE)

    override val enabled get() = app.manager().areNotificationsEnabled()

    /** A file that is absent, or that another version of the app wrote, counts as empty. */
    override fun load() = runCatching { decodeGroups(file.readFully().decodeToString()) }.getOrDefault(emptyMap())

    override fun save(groups: Map<String, FrameGroup>): Boolean {
        val out = try { file.startWrite() } catch (_: IOException) { return false }
        return try {
            out.write(encodeGroups(groups).encodeToByteArray())
            file.finishWrite(out)
            true
        } catch (_: IOException) {
            file.failWrite(out)
            false
        }
    }

    override fun wakes() = saved.all.mapNotNull { (name, at) -> (at as? Long)?.let { name to it } }.toMap()

    override fun arm(wakes: Map<String, Long>) {
        saved.edit().clear().also { wakes.forEach(it::putLong) }.commit()
        val intent = Intent(app, PerigeeNotificationFramesReceiver::class.java).setAction(PREFIX + "frames")
        val at = wakes.values.minOrNull()
        if (at != null) return setAlarm(at, PendingIntent.getBroadcast(app, 0, intent, KEEP))
        PendingIntent.getBroadcast(app, 0, intent, FIND)?.let {
            app.alarms().cancel(it)
            it.cancel()
        }
    }

    /** Exact only if the app already may. Otherwise Android can delay it, mostly while the device idles. */
    private fun setAlarm(at: Long, wake: PendingIntent) {
        val alarms = app.alarms()
        try {
            if (Build.VERSION.SDK_INT < 31 || alarms.canScheduleExactAlarms()) {
                return alarms.setExactAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, at, wake)
            }
        } catch (_: SecurityException) {
            // The user took the permission away just now.
        }
        alarms.setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, at, wake)
    }

    override fun onScreen() = app.manager().activeNotifications.mapNotNull { it.tag }
        .filter { it.startsWith(PREFIX) }.mapTo(mutableSetOf()) { it.removePrefix(PREFIX) }

    override fun icon(name: String): Int =
        app.resources.getIdentifier(name, null, null).takeIf { it != 0 } ?: app.applicationInfo.icon

    override fun show(row: Row, nowMs: Long) {
        runCatching { app.manager().notify(PREFIX + row.key, 0, app.render(row, nowMs)) }
    }

    override fun hide(key: String) = app.manager().cancel(PREFIX + key, 0)

    override fun refresh(row: Row) = app.refreshTaps(row)
}

/** Shows frames at their times and after a reboot, an update or a new clock. It starts no engine. */
class PerigeeNotificationFramesReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val run: Frames.(Long) -> Unit = when (intent.action) {
            PREFIX + "frames" -> { now -> wake(now) }
            Intent.ACTION_TIME_CHANGED, Intent.ACTION_TIMEZONE_CHANGED -> { now -> recheck(now) }
            Intent.ACTION_BOOT_COMPLETED, Intent.ACTION_MY_PACKAGE_REPLACED -> { now -> restart(now) }
            else -> return
        }
        val app = context.applicationContext
        val done = goAsync()
        thread(name = "perigee-frames") {
            try {
                synchronized(lock) { app.frames().run(System.currentTimeMillis()) }
            } finally {
                done.finish()
            }
        }
    }
}
