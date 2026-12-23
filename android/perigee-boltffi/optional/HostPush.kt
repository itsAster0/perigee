package dev.perigee.boltffi

import dev.perigee.boltffi.generated.PlatformPush
import dev.perigee.boltffi.generated.PlatformPushMessage
import dev.perigee.boltffi.generated.pushMessageStored
import dev.perigee.boltffi.generated.pushTokenChanged
import dev.perigee.push.AndroidPush

class HostPush(private val host: AndroidPush) : PlatformPush {
    override fun token() = host.token()
    override fun watchToken() = host.watchToken(::pushTokenChanged)
    override fun drainMessages() = host.drainMessages().map {
        val (keys, values) = it.data.toList().unzip()
        PlatformPushMessage(it.id, it.title, it.body, keys, values, it.atMs)
    }
    override fun watchMessages() = host.watchMessages(::pushMessageStored)
}
