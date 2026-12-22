package dev.perigee.notifications

import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.graphics.drawable.Icon
import android.net.Uri
import android.os.Build
import android.os.Bundle

private const val FLAGS = PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT

internal fun Context.manager() = getSystemService(NotificationManager::class.java)!!

private fun link(id: String, action: String?) = Uri.fromParts("perigee-notification", id, action)

/** Creating it again also hands the token of [row] to the notification that is already on screen. */
private fun Context.openIntent(row: Row, action: String?): PendingIntent {
    val tap = Intent().setClassName(this, row.target).setAction(PREFIX + "tap").setData(link(row.notice.id, action))
        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        .putExtra("token", row.token)
    return PendingIntent.getActivity(this, 0, tap, FLAGS)
}

private fun Context.eventIntent(id: String, action: NoticeAction): PendingIntent {
    val press = Intent(this, PerigeeNotificationActionReceiver::class.java).setAction(PREFIX + "event")
        .setData(link(id, action.id)).putExtra("params", action.params.toBundle())
    return PendingIntent.getBroadcast(this, 0, press, FLAGS)
}

internal fun Context.refreshTaps(row: Row) {
    if (row.notice.route.isNotEmpty()) openIntent(row, null)
    row.notice.actions.forEach { if (it.route != null) openIntent(row, it.id) }
}

internal fun Context.canPromote() = Build.VERSION.SDK_INT >= 36 && Promoted.allowed(manager())

/** Builds the notification as it looks at [nowMs], from stored data only. */
internal fun Context.render(row: Row, nowMs: Long): Notification {
    val notice = row.notice
    val progress = notice.progress
    val promote = progress?.promoted == true && canPromote()
    val builder = Notification.Builder(this, notice.channel).setSmallIcon(row.icon)
        .setContentTitle(notice.title).setContentText(notice.body).setSubText(notice.subText)
        .setAutoCancel(notice.autoCancel).setOnlyAlertOnce(notice.onlyAlertOnce)
        // Android promotes ongoing notifications only.
        .setOngoing(notice.ongoing || promote)
    if (notice.timeoutMs > 0) builder.setTimeoutAfter(notice.timeoutMs)
    notice.countdownToMs?.let {
        builder.setWhen(it).setShowWhen(true).setUsesChronometer(true).setChronometerCountDown(true)
    }
    if (Build.VERSION.SDK_INT >= 36) Promoted.describe(builder, notice.shortText, promote)
    when (notice.style(Build.VERSION.SDK_INT)) {
        NoticeStyle.Progress -> builder.style = Promoted.style(progress!!, nowMs)
        NoticeStyle.Lines -> builder.style = Notification.InboxStyle().also { notice.lines.forEach(it::addLine) }
        NoticeStyle.BigText -> builder.style = Notification.BigTextStyle().bigText(notice.bigText)
        NoticeStyle.Plain -> {}
    }
    if (progress != null && progress.hasBar) {
        builder.setProgress(progress.max, progress.valueAt(nowMs), progress.indeterminate)
    }
    if (notice.route.isNotEmpty()) builder.setContentIntent(openIntent(row, null))
    for (action in notice.actions) {
        val intent = if (action.route != null) openIntent(row, action.id) else eventIntent(notice.id, action)
        builder.addAction(Notification.Action.Builder(null as Icon?, action.title, intent).build())
    }
    return builder.build()
}

/** Android 16 only. A class of its own, so that older versions never load it. */
private object Promoted {
    fun allowed(manager: NotificationManager) = manager.canPostPromotedNotifications()

    fun describe(builder: Notification.Builder, shortText: String?, promote: Boolean) {
        builder.setShortCriticalText(shortText)
        // The first Android 16 release reads this extra but lacks the setter.
        if (promote) builder.addExtras(Bundle().apply { putBoolean("android.requestPromotedOngoing", true) })
    }

    fun style(progress: NoticeProgress, nowMs: Long): Notification.Style {
        val lengths = progress.segments.ifEmpty { listOf(progress.max) }
        return Notification.ProgressStyle()
            .setProgressSegments(lengths.map { Notification.ProgressStyle.Segment(it) })
            .setProgressPoints(progress.points.map { Notification.ProgressStyle.Point(it) })
            .setProgress(progress.valueAt(nowMs))
            .setProgressIndeterminate(progress.indeterminate)
    }
}
