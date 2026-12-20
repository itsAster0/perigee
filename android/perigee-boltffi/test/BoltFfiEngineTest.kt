package dev.perigee.boltffi

import dev.perigee.api.ErrorCode
import dev.perigee.api.MountId
import dev.perigee.api.PerigeeException
import dev.perigee.api.TextMetrics
import dev.perigee.api.TextPort
import dev.perigee.api.TextRequest
import dev.perigee.api.TextUnavailableException
import dev.perigee.boltffi.generated.PerigeeComponent
import dev.perigee.boltffi.generated.PerigeeEntry
import dev.perigee.boltffi.generated.PerigeeError
import dev.perigee.boltffi.generated.PerigeeErrorCode
import dev.perigee.boltffi.generated.PerigeeEvent
import dev.perigee.boltffi.generated.PerigeeEventKind
import dev.perigee.boltffi.generated.PerigeeHost
import dev.perigee.boltffi.generated.PerigeeHostError
import dev.perigee.boltffi.generated.PerigeeMount
import dev.perigee.boltffi.generated.PerigeeSink
import dev.perigee.boltffi.generated.PerigeeTextPort
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class BoltFfiEngineTest {
    private class FakeNative(
        private val onComponents: () -> List<PerigeeComponent> = { emptyList() },
        private val onStop: () -> Unit = {},
    ) : NativeHandle {
        var stopped = false
        var joined = false
        var closed = false

        override fun loadBundle(targeting: List<PerigeeEntry>) = "hash"
        override fun components() = onComponents()
        override fun mount(surface: UInt, headless: Boolean, environment: ByteArray, input: ByteArray?) =
            PerigeeMount(surface, 1u)
        override fun receive(message: ByteArray) = Unit
        override fun updateInput(mount: PerigeeMount, value: ByteArray) = Unit
        override fun dispose(mount: PerigeeMount) = Unit
        override fun stop() {
            stopped = true
            onStop()
        }
        override fun join() { joined = true }
        override fun close() { closed = true }
    }

    private val unusedText = TextPort { _: TextRequest ->
        TextMetrics(0, 0, floatArrayOf(), intArrayOf(), 0, false)
    }

    @Test
    fun init_closes_native_when_components_fails() {
        val native = FakeNative(onComponents = {
            throw PerigeeError(PerigeeErrorCode.INVALID, "bad controls")
        })
        val error = assertFailsWith<PerigeeException> {
            BoltFfiEngine(unusedText, emptyList(), openHandle = { _, _, _, _ -> native })
        }
        assertEquals(ErrorCode.Invalid, error.code)
        assertTrue(native.closed, "native handle must be closed when init fails")
    }

    @Test
    fun close_releases_native_even_if_stop_throws() {
        val native = FakeNative(onStop = {
            throw PerigeeError(PerigeeErrorCode.STOPPED, "already stopped")
        })
        val engine = BoltFfiEngine(
            unusedText, emptyList(),
            openHandle = { _, _, _, _ -> native },
            spawnClose = { it() },
        )
        val error = assertFailsWith<PerigeeException> { engine.close() }
        assertEquals(ErrorCode.Stopped, error.code)
        assertTrue(native.stopped)
        assertTrue(native.joined)
        assertTrue(native.closed, "native handle must still be closed when stop throws")
        val after = assertFailsWith<PerigeeException> { engine.dispose(MountId(1, 1)) }
        assertEquals(ErrorCode.Stopped, after.code)
    }

    @Test
    fun host_callback_errors_are_redacted() {
        val secret = "/Users/alice/private/token=secret-12345"
        var capturedText: PerigeeTextPort? = null
        var capturedSink: PerigeeSink? = null
        var capturedHost: PerigeeHost? = null
        val engine = BoltFfiEngine(
            TextPort { throw IllegalStateException("leaked $secret") },
            emptyList(),
            openHandle = { _, text, sink, host ->
                capturedText = text
                capturedSink = sink
                capturedHost = host
                FakeNative()
            },
            spawnClose = { it() },
        )
        engine.addListener { throw RuntimeException("listener $secret") }

        val textErr = assertFailsWith<PerigeeHostError.Failed> {
            capturedText!!.measure(byteArrayOf())
        }
        assertFalse(secret in textErr.reason)
        assertEquals("host callback failed", textErr.reason)

        val notifyErr = assertFailsWith<PerigeeHostError.Failed> {
            capturedHost!!.notify(PerigeeEvent(PerigeeMount(1u, 1u), PerigeeEventKind.STARTED, "", "", 0u, "", 0u))
        }
        assertFalse(secret in notifyErr.reason)
        assertEquals("host callback failed", notifyErr.reason)

        // TextUnavailableException still maps to Unavailable.
        assertFailsWith<PerigeeHostError.Unavailable> {
            answered<Unit> { throw TextUnavailableException("gone") }
        }

        // Delivery without a route succeeds silently.
        capturedSink!!.deliver(dev.perigee.boltffi.generated.PerigeeTarget(PerigeeMount(1u, 1u), 99u), byteArrayOf())
        engine.close()
    }
}
