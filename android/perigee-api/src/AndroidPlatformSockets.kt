package dev.perigee.api

import java.io.IOException
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.Proxy
import java.net.ProxySelector
import java.net.Socket
import java.net.SocketTimeoutException
import java.net.URI
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.ScheduledThreadPoolExecutor
import java.util.concurrent.TimeUnit
import java.util.concurrent.locks.ReentrantLock
import javax.net.ssl.SSLSocket
import javax.net.ssl.SSLSocketFactory
import kotlin.concurrent.withLock

class AndroidSocketBytes(val bytes: ByteArray = byteArrayOf(), val errorKind: String = "")

/**
 * Blocking byte streams over TCP or TLS for worker threads, through the proxy of the device's
 * network. [close] can race any call after [prepare] and ends it. [connect] and [write] return an
 * error kind, `network` or `timeout`, or nothing.
 */
class AndroidPlatformSockets {
    private val active = ConcurrentHashMap<Long, Stream>()

    fun prepare(id: Long, host: String, port: Int, tls: Boolean, writeTimeoutMs: Int) {
        require(port in 1..65535 && writeTimeoutMs > 0)
        check(active.putIfAbsent(id, Stream(host, port, tls, writeTimeoutMs)) == null)
    }

    fun connect(id: Long): String = perform(id) { it.connect() }

    /** The next bytes, none at the end. */
    fun read(id: Long): AndroidSocketBytes {
        var bytes = byteArrayOf()
        val kind = perform(id) { bytes = it.read() }
        return AndroidSocketBytes(bytes, kind)
    }

    fun write(id: Long, bytes: ByteArray): String = perform(id) { it.write(bytes) }

    fun close(id: Long) {
        active.remove(id)?.close()
    }

    private inline fun perform(id: Long, block: (Stream) -> Unit): String {
        val stream = active[id] ?: return "network"
        return try {
            block(stream)
            ""
        } catch (_: SocketTimeoutException) {
            "timeout"
        } catch (_: Exception) {
            "network"
        }
    }

    private class Stream(
        private val host: String,
        private val port: Int,
        private val tls: Boolean,
        private val writeTimeoutMs: Int,
    ) {
        private val lock = ReentrantLock()
        private val changed = lock.newCondition()
        private var closed = false

        /** The TCP connection. Closing it ends everything on top of it at once. */
        private var tcp: Socket? = null

        @Volatile private var socket: Socket? = null

        @Volatile private var stalled = false
        private val buffer = ByteArray(64 * 1024)

        fun connect() {
            val proxy = proxy()
            val tcp = when (proxy?.type()) {
                Proxy.Type.HTTP -> {
                    val address = proxy.address() as InetSocketAddress
                    connect(address.hostString, address.port).also(::tunnel)
                }
                // Java speaks SOCKS itself, and lets the proxy resolve the name.
                Proxy.Type.SOCKS -> use(Socket(proxy)).apply { connect(InetSocketAddress.createUnresolved(host, port)) }
                else -> connect(host, port)
            }
            tcp.tcpNoDelay = true
            socket = if (tls) secure(tcp) else tcp
        }

        fun read(): ByteArray {
            val count = checkNotNull(socket).getInputStream().read(buffer)
            return if (count < 0) byteArrayOf() else buffer.copyOf(count)
        }

        fun write(bytes: ByteArray) {
            val out = checkNotNull(socket).getOutputStream()
            // Java has no timeout for writes. In pieces, a slow network still shows progress.
            for (at in bytes.indices step PIECE) {
                val watch = watchdog.schedule({
                    stalled = true
                    close()
                }, writeTimeoutMs.toLong(), TimeUnit.MILLISECONDS)
                try {
                    out.write(bytes, at, minOf(PIECE, bytes.size - at))
                    out.flush()
                } catch (error: IOException) {
                    throw if (stalled) SocketTimeoutException() else error
                } finally {
                    watch.cancel(false)
                }
            }
        }

        fun close() {
            val tcp = lock.withLock {
                closed = true
                changed.signalAll()
                tcp
            }
            runCatching { tcp?.close() }
        }

        /** Makes a socket that [close] reaches. */
        private fun use(socket: Socket): Socket = lock.withLock {
            if (closed) {
                socket.close()
                throw IOException("closed")
            }
            tcp = socket
            socket
        }

        private fun proxy(): Proxy? {
            // The selector decides by the kind of URL, and doesn't know wss.
            val name = if (':' in host) "[$host]" else host
            val uri = URI("${if (tls) "https" else "http"}://$name:$port/")
            return ProxySelector.getDefault()?.select(uri)?.firstOrNull()
        }

        private fun connect(host: String, port: Int): Socket {
            val addresses = resolve(host)
            for ((n, address) in addresses.withIndex()) {
                val last = n == addresses.size - 1
                try {
                    return use(Socket()).apply { connect(InetSocketAddress(address, port), if (last) 0 else 5_000) }
                } catch (error: IOException) {
                    if (last || lock.withLock { closed }) throw error
                }
            }
            throw IOException("no address")
        }

        /** A lookup can take long and nothing interrupts it, so it gets a thread that may stay behind. */
        private fun resolve(host: String): List<InetAddress> {
            var found: Result<List<InetAddress>>? = null
            Thread {
                val result = runCatching { InetAddress.getAllByName(host).toList() }
                lock.withLock {
                    found = result
                    changed.signalAll()
                }
            }.apply {
                isDaemon = true
                name = "perigee-lookup"
                start()
            }
            return lock.withLock {
                while (found == null && !closed) changed.await()
                found?.getOrThrow() ?: throw IOException("closed")
            }
        }

        /** Asks an HTTP proxy for a connection to the server. */
        private fun tunnel(socket: Socket) {
            val to = if (':' in host) "[$host]:$port" else "$host:$port"
            socket.getOutputStream().write("CONNECT $to HTTP/1.1\r\nHost: $to\r\n\r\n".toByteArray())
            val input = socket.getInputStream()
            val answer = StringBuilder()
            // One byte at a time, since what follows belongs to the server.
            while (!answer.endsWith("\r\n\r\n")) {
                val byte = input.read()
                if (byte < 0 || answer.length > 16 * 1024) throw IOException("no answer from the proxy")
                answer.append(byte.toChar())
            }
            if (answer.split(' ', limit = 3).getOrNull(1) != "200") throw IOException("refused by the proxy")
        }

        private fun secure(tcp: Socket): Socket {
            val factory = SSLSocketFactory.getDefault() as SSLSocketFactory
            val socket = factory.createSocket(tcp, host, port, true) as SSLSocket
            // Without this, a certificate for any other name would do.
            socket.sslParameters = socket.sslParameters.apply { endpointIdentificationAlgorithm = "HTTPS" }
            socket.startHandshake()
            return socket
        }
    }

    private companion object {
        const val PIECE = 16 * 1024

        val watchdog = ScheduledThreadPoolExecutor(1) { task ->
            Thread(task, "perigee-sockets").apply { isDaemon = true }
        }.apply { removeOnCancelPolicy = true }
    }
}
