package dev.perigee.boltffi

import dev.perigee.boltffi.generated.LocalNotification
import dev.perigee.boltffi.generated.PlatformNotifications
import dev.perigee.notifications.AndroidNotifications

class HostNotifications(private val host: AndroidNotifications) : PlatformNotifications {
    override fun permission(prompt: Boolean) = host.permission(prompt)
    override fun channel(id: String, name: String) = host.channel(id, name)
    override fun cancel(id: String) = host.cancel(id)
    override fun post(notice: LocalNotification) = with(notice) {
        host.post(id, channel, title, body, atMs, route, keys.zip(values).toMap())
    }
}
