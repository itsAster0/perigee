package dev.perigee.boltffi

import dev.perigee.api.AndroidPlatformSockets
import dev.perigee.boltffi.generated.PlatformSocketBytes
import dev.perigee.boltffi.generated.PlatformSockets

class HostSockets : PlatformSockets {
    private val sockets = AndroidPlatformSockets()

    override fun prepare(id: Long, host: String, port: Int, tls: Boolean, writeTimeoutMs: Int) =
        sockets.prepare(id, host, port, tls, writeTimeoutMs)

    override fun connect(id: Long): String = sockets.connect(id)
    override fun read(id: Long) = sockets.read(id).let { PlatformSocketBytes(it.bytes, it.errorKind) }
    override fun write(id: Long, bytes: ByteArray): String = sockets.write(id, bytes)
    override fun close(id: Long) = sockets.close(id)
}
