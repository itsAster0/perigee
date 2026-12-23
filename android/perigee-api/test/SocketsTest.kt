package dev.perigee.api

import java.net.InetSocketAddress
import java.net.Proxy
import java.net.ProxySelector
import java.net.ServerSocket
import java.net.Socket
import java.net.SocketAddress
import java.net.URI
import java.io.IOException
import java.util.concurrent.CompletableFuture
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread
import kotlin.test.Test
import kotlin.test.assertContentEquals
import kotlin.test.assertEquals

class SocketsTest {
    private val sockets = AndroidPlatformSockets()

    /** One connection to a local server. */
    private fun served(serve: (Socket) -> Unit, tls: Boolean = false, test: (ServerSocket) -> Unit) {
        ServerSocket(0).use { server ->
            thread(isDaemon = true) { runCatching { serve(server.accept()) } }
            sockets.prepare(1, "localhost", server.localPort, tls, 300)
            try {
                test(server)
            } finally {
                sockets.close(1)
            }
        }
    }

    /** Nothing here may block for long. */
    private fun <T> soon(call: () -> T): CompletableFuture<T> =
        CompletableFuture.supplyAsync(call).orTimeout(5, TimeUnit.SECONDS)

    @Test
    fun passesBytesUntilTheEnd() = served({ it.use { peer -> peer.getOutputStream().write(peer.getInputStream().readNBytes(3)) } }) {
        assertEquals("", sockets.connect(1))
        assertEquals("", sockets.write(1, byteArrayOf(1, 2, 3)))
        assertContentEquals(byteArrayOf(1, 2, 3), sockets.read(1).bytes)
        val end = sockets.read(1)
        assertEquals(0 to "", end.bytes.size to end.errorKind)
    }

    @Test
    fun closeEndsAWaitingRead() = served({ it.getInputStream().read() }) {
        assertEquals("", sockets.connect(1))
        val read = soon { sockets.read(1).errorKind }
        Thread.sleep(50)
        sockets.close(1)
        assertEquals("network", read.get())
        assertEquals("network", sockets.write(1, byteArrayOf(1)))
        assertEquals("network", sockets.connect(1))
    }

    @Test
    fun aServerThatStopsReadingTimesOut() = served({ Thread.sleep(10_000) }) {
        assertEquals("", sockets.connect(1))
        assertEquals("timeout", soon { sockets.write(1, ByteArray(32 shl 20)) }.get())
    }

    @Test
    fun closeEndsATlsHandshake() = served({ Thread.sleep(10_000) }, tls = true) {
        val open = soon { sockets.connect(1) }
        Thread.sleep(200)
        sockets.close(1)
        assertEquals("network", open.get())
    }

    @Test
    fun aRefusedConnectionFails() {
        val port = ServerSocket(0).use { it.localPort }
        sockets.prepare(1, "localhost", port, false, 300)
        assertEquals("network", sockets.connect(1))
        sockets.close(1)
    }

    @Test
    fun goesThroughAProxy() {
        var asked = ""
        val usual = ProxySelector.getDefault()
        val proxied = { answer: String ->
            { peer: Socket ->
                val input = peer.getInputStream()
                while (!asked.endsWith("\r\n\r\n")) asked += input.read().toChar()
                peer.getOutputStream().write("HTTP/1.1 $answer\r\nX: y\r\n\r\nfirst".toByteArray())
            }
        }
        try {
            for ((answer, result) in listOf("200 Connected" to "", "407 No" to "network")) {
                asked = ""
                served(proxied(answer)) { server ->
                    ProxySelector.setDefault(object : ProxySelector() {
                        override fun select(uri: URI) =
                            listOf(Proxy(Proxy.Type.HTTP, InetSocketAddress.createUnresolved("localhost", server.localPort)))

                        override fun connectFailed(uri: URI, address: SocketAddress, error: IOException) = Unit
                    })
                    sockets.close(1)
                    // Only the proxy has to know this name.
                    sockets.prepare(1, "server.invalid", 81, false, 300)
                    assertEquals(result, sockets.connect(1))
                    assertEquals("CONNECT server.invalid:81 HTTP/1.1", asked.lines().first())
                    if (result == "") assertEquals("first", String(sockets.read(1).bytes))
                }
            }
        } finally {
            ProxySelector.setDefault(usual)
        }
    }
}
