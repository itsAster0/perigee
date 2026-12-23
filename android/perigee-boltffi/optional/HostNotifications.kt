package dev.perigee.boltffi

import dev.perigee.boltffi.generated.LocalNotification
import dev.perigee.boltffi.generated.LocalNotificationTone
import dev.perigee.boltffi.generated.NotificationFrame
import dev.perigee.boltffi.generated.NotificationPress
import dev.perigee.boltffi.generated.OpenedNotification
import dev.perigee.boltffi.generated.PlatformNotifications
import dev.perigee.boltffi.generated.PromotedNotifications
import dev.perigee.boltffi.generated.notificationOpened
import dev.perigee.boltffi.generated.notificationPressed
import dev.perigee.notifications.AndroidNotifications
import dev.perigee.notifications.Notice
import dev.perigee.notifications.NoticeAction
import dev.perigee.notifications.NoticeFrame
import dev.perigee.notifications.NoticeProgress
import dev.perigee.notifications.NoticeTone

class HostNotifications(private val host: AndroidNotifications) : PlatformNotifications {
    override fun permission(prompt: Boolean) = host.permission(prompt)
    override fun channel(id: String, name: String, description: String?, silent: Boolean) =
        host.channel(id, name, description, silent)
    override fun cancel(id: String) = host.cancel(id)
    override fun post(notice: LocalNotification) = host.post(notice.local())
    override fun scheduleFrames(group: String, frames: List<NotificationFrame>, redrawEveryMs: Long) =
        host.scheduleFrames(group, frames.map { NoticeFrame(it.fromMs, it.endMs, it.notice.local()) }, redrawEveryMs)
    override fun clearFrames(group: String) = host.clearFrames(group)
    override fun drainEvents() = host.drainEvents().map {
        NotificationPress(it.id, it.action, it.params.keys.toList(), it.params.values.toList(), it.atMs)
    }
    override fun watchEvents() = host.watchEvents(::notificationPressed)
    override fun watchOpened() = host.watchOpened {
        val (keys, values) = it.params.toList().unzip()
        notificationOpened(OpenedNotification(it.id, it.push, it.action, it.route, keys, values, it.atMs))
    }
    override fun promotedStatus() = host.promotedStatus().run { PromotedNotifications(supported, allowed) }
}

private fun LocalNotificationTone.local() = NoticeTone(start, end, tone)

private fun LocalNotification.local() =
    Notice(
        id = id,
        channel = channel,
        title = title,
        body = body,
        titleTone = titleTone?.local(),
        bodyTone = bodyTone?.local(),
        atMs = atMs,
        route = route,
        params = keys.zip(values).toMap(),
        bigText = bigText,
        lines = lines,
        subText = subText,
        shortText = shortText,
        countdownToMs = countdownToMs,
        ongoing = ongoing,
        onlyAlertOnce = onlyAlertOnce,
        autoCancel = autoCancel,
        timeoutMs = timeoutMs,
        progress = progress?.run {
            NoticeProgress(
                value = value,
                max = max,
                indeterminate = indeterminate,
                fromMs = fromMs,
                toMs = toMs,
                segments = segments.toList(),
                segmentTones = segmentTones,
                points = points.toList(),
                pointTones = pointTones,
                promoted = promoted,
            )
        },
        actions = actions.map { NoticeAction(it.id, it.title, it.route, it.keys.zip(it.values).toMap(), it.dismiss) },
    )
