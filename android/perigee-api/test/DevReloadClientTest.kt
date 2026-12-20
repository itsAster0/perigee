package dev.perigee.api

import java.io.BufferedInputStream
import java.io.BufferedOutputStream
import java.io.ByteArrayOutputStream
import java.net.InetAddress
import java.net.ServerSocket
import java.security.MessageDigest
import java.util.Base64
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread
import kotlin.test.Test
import kotlin.test.assertContentEquals
import kotlin.test.assertEquals
import kotlin.test.assertNotNull
import kotlin.test.assertNull
import kotlin.test.assertTrue

class DevReloadClientTest {
    @Test
    fun parses_ws_urls_and_rejects_invalid_ones() {
        assertEquals("127.0.0.1" to 8089, DevReloadClient.parseUrl("ws://127.0.0.1:8089"))
        assertEquals("10.0.2.2" to 8089, DevReloadClient.parseUrl("ws://10.0.2.2"))
        assertEquals("localhost" to 9000, DevReloadClient.parseUrl("  WS://localhost:9000  "))
        assertNull(DevReloadClient.parseUrl(""))
        assertNull(DevReloadClient.parseUrl("http://127.0.0.1:8089"))
        assertNull(DevReloadClient.parseUrl("wss://127.0.0.1:8089"))
        assertNull(DevReloadClient.parseUrl("ws://"))
        assertNull(DevReloadClient.parseUrl("ws://127.0.0.1:99999"))
    }

    @Test
    fun connects_handles_reload_rejected_and_inspect_frames() {
        val server = ServerSocket(0, 1, InetAddress.getByName("127.0.0.1"))
        val receivedTexts = CopyOnWriteArrayList<String>()
        val serverDone = CountDownLatch(1)
        val serverThread = thread(name = "test-dev-ws-server", isDaemon = true) {
            try {
                server.accept().use { client ->
                    val input = BufferedInputStream(client.getInputStream())
                    val output = BufferedOutputStream(client.getOutputStream())
                    val key = readHandshakeKey(input)
                    val accept = Base64.getEncoder().encodeToString(
                        MessageDigest.getInstance("SHA-1")
                            .digest((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").toByteArray(Charsets.US_ASCII)),
                    )
                    output.write(
                        ("HTTP/1.1 101 Switching Protocols\r\n" +
                            "Upgrade: websocket\r\n" +
                            "Connection: Upgrade\r\n" +
                            "Sec-WebSocket-Accept: $accept\r\n\r\n").toByteArray(Charsets.US_ASCII),
                    )
                    output.flush()

                    // Expect host_hello from client.
                    receivedTexts += readMaskedTextFrame(input)

                    // Send reload frame with base64 candidate.
                    val payloadB64 = Base64.getEncoder().encodeToString("bundle-v2".toByteArray())
                    sendServerTextFrame(
                        output,
                        """{"kind":"reload","hash":"h2","revision":2,"bundle_base64":"$payloadB64"}""",
                    )

                    // Send inspect_request and capture inspect_response.
                    sendServerTextFrame(output, """{"kind":"inspect_request","id":"req-1"}""")
                    receivedTexts += readMaskedTextFrame(input)

                    // Send rejected frame.
                    sendServerTextFrame(
                        output,
                        """{"kind":"rejected","phase":"check","message":"syntax error","last_valid_hash":"h2"}""",
                    )

                    // Close cleanly.
                    sendServerCloseFrame(output)
                }
            } finally {
                server.close()
                serverDone.countDown()
            }
        }

        val reloaded = CopyOnWriteArrayList<ByteArray>()
        val statuses = CopyOnWriteArrayList<DevReloadStatus>()
        val target = object : DevReloadTarget {
            override fun reloadCandidate(candidate: ByteArray): String {
                reloaded += candidate
                return "h2"
            }

            override fun inspect(surface: Int): String = """{"surface":$surface,"nodes":3}"""
        }

        val client = assertNotNull(
            DevReloadClient.fromUrl(
                url = "ws://127.0.0.1:${server.localPort}",
                target = target,
                initialHash = "h1",
                reconnect = false,
                onStatus = { statuses += it },
            ),
        )
        client.start()
        assertTrue(serverDone.await(5, TimeUnit.SECONDS))
        assertTrue(client.awaitStopped(5_000))
        serverThread.join(2_000)

        assertEquals(1, reloaded.size)
        assertContentEquals("bundle-v2".toByteArray(), reloaded[0])
        assertTrue(receivedTexts.any { it.contains(""""kind":"host_hello"""") })
        assertTrue(receivedTexts.any { it.contains(""""kind":"inspect_response"""") && it.contains(""""nodes":3""") })
        assertTrue(statuses.any { it == DevReloadStatus.Fresh("h2", 2L) })
        assertTrue(statuses.any { it == DevReloadStatus.Stale("check", "syntax error", "h2") })
    }

    private fun readHandshakeKey(input: BufferedInputStream): String {
        val headerBuf = ByteArrayOutputStream()
        var state = 0
        while (state < 4) {
            val b = input.read()
            check(b >= 0) { "EOF in handshake" }
            headerBuf.write(b)
            state = when {
                (state == 0 || state == 2) && b == '\r'.code -> state + 1
                (state == 1 || state == 3) && b == '\n'.code -> state + 1
                else -> 0
            }
        }
        val text = headerBuf.toString(Charsets.US_ASCII)
        for (line in text.split("\r\n")) {
            if (line.startsWith("Sec-WebSocket-Key:", ignoreCase = true)) {
                return line.substringAfter(':').trim()
            }
        }
        error("missing Sec-WebSocket-Key")
    }

    private fun readMaskedTextFrame(input: BufferedInputStream): String {
        val b0 = input.read()
        val b1 = input.read()
        check(b0 >= 0 && b1 >= 0) { "EOF reading frame" }
        val lenCode = b1 and 0x7F
        val len = when (lenCode) {
            126 -> ((input.read() and 0xFF) shl 8) or (input.read() and 0xFF)
            else -> lenCode
        }
        val mask = ByteArray(4) { input.read().toByte() }
        val data = ByteArray(len) { i -> (input.read() xor (mask[i and 3].toInt() and 0xFF)).toByte() }
        return String(data, Charsets.UTF_8)
    }

    private fun sendServerTextFrame(output: BufferedOutputStream, text: String) {
        val payload = text.toByteArray(Charsets.UTF_8)
        output.write(0x81)
        if (payload.size <= 125) {
            output.write(payload.size)
        } else {
            output.write(126)
            output.write((payload.size ushr 8) and 0xFF)
            output.write(payload.size and 0xFF)
        }
        output.write(payload)
        output.flush()
    }

    private fun sendServerCloseFrame(output: BufferedOutputStream) {
        output.write(0x88)
        output.write(0)
        output.flush()
    }
}
