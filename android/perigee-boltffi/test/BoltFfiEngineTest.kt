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
        private val onPrepareDesign: (PerigeeMount, String?, List<PerigeeEntry>) -> Unit = { _, _, _ -> },
        private val onReloadCandidate: (ByteArray) -> String = { "0".repeat(64) },
        private val onInspect: (UInt) -> String = { """{"surface":1,"reload_state":"fresh"}""" },
    ) : NativeHandle {
        var stopped = false
        var joined = false
        var closed = false
        var lastReloadBytes: ByteArray? = null
        var lastInspectedSurface: UInt? = null
        val preparedCalls = ArrayList<Triple<PerigeeMount, String?, List<PerigeeEntry>>>()

        override fun loadBundle(targeting: List<PerigeeEntry>) = "hash"
        override fun components() = onComponents()
        override fun mount(surface: UInt, headless: Boolean, environment: ByteArray, input: ByteArray?) =
            PerigeeMount(surface, 1u)
        override fun receive(message: ByteArray) = Unit
        override fun prepareDesign(mount: PerigeeMount, design: String?, overrides: List<PerigeeEntry>) {
            preparedCalls += Triple(mount, design, overrides)
            onPrepareDesign(mount, design, overrides)
        }
        override fun updateInput(mount: PerigeeMount, value: ByteArray) = Unit
        override fun dispose(mount: PerigeeMount) = Unit
        override fun reloadCandidate(candidate: ByteArray): String {
            lastReloadBytes = candidate
            return onReloadCandidate(candidate)
        }
        override fun inspect(surface: UInt): String {
            lastInspectedSurface = surface
            return onInspect(surface)
        }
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

    @Test
    fun reload_candidate_and_inspect_delegate_and_translate_errors() {
        val native = FakeNative(
            onReloadCandidate = { bytes ->
                if (bytes.isEmpty()) throw PerigeeError(PerigeeErrorCode.MALFORMED, "empty candidate")
                "a".repeat(64)
            },
            onInspect = { surface ->
                if (surface == 99u) throw PerigeeError(PerigeeErrorCode.NO_MOUNT, "no surface")
                """{"surface":$surface,"reload_state":"fresh"}"""
            },
        )
        val engine = BoltFfiEngine(
            unusedText, emptyList(),
            openHandle = { _, _, _, _ -> native },
            spawnClose = { it() },
        )

        val candidate = byteArrayOf(1, 2, 3, 4)
        assertEquals("a".repeat(64), engine.reloadCandidate(candidate))
        assertTrue(candidate.contentEquals(native.lastReloadBytes))

        val badReload = assertFailsWith<PerigeeException> { engine.reloadCandidate(byteArrayOf()) }
        assertEquals(ErrorCode.Malformed, badReload.code)

        assertEquals("""{"surface":1,"reload_state":"fresh"}""", engine.inspect(1))
        assertEquals(1u, native.lastInspectedSurface)

        val missing = assertFailsWith<PerigeeException> { engine.inspect(99) }
        assertEquals(ErrorCode.NoMount, missing.code)

        engine.close()
        assertEquals(ErrorCode.Stopped, assertFailsWith<PerigeeException> { engine.reloadCandidate(candidate) }.code)
        assertEquals(ErrorCode.Stopped, assertFailsWith<PerigeeException> { engine.inspect(1) }.code)
    }

    @Test
    fun prepare_design_records_mount_nullable_design_sorted_overrides_translates_errors_and_rejects_after_close() {
        val native = FakeNative(
            onPrepareDesign = { mount, design, _ ->
                if (design == "broken") throw PerigeeError(PerigeeErrorCode.INVALID, "unknown design")
                if (mount.surface == 99u) throw PerigeeError(PerigeeErrorCode.NO_MOUNT, "missing mount")
            },
        )
        val engine = BoltFfiEngine(
            unusedText, emptyList(),
            openHandle = { _, _, _, _ -> native },
            spawnClose = { it() },
        )

        engine.prepareDesign(
            MountId(2, 5),
            "@perigee/material",
            linkedMapOf(
                "@perigee/text" to "@custom/text",
                "@perigee/button" to "@perigee/foundation-button",
                "@perigee/slider" to "@custom/slider",
            ),
        )
        engine.prepareDesign(MountId(2, 5), null, emptyMap())

        assertEquals(2, native.preparedCalls.size)
        val first = native.preparedCalls[0]
        assertEquals(PerigeeMount(2u, 5u), first.first)
        assertEquals("@perigee/material", first.second)
        assertEquals(
            listOf(
                PerigeeEntry("@perigee/button", "@perigee/foundation-button"),
                PerigeeEntry("@perigee/slider", "@custom/slider"),
                PerigeeEntry("@perigee/text", "@custom/text"),
            ),
            first.third,
        )
        val second = native.preparedCalls[1]
        assertEquals(PerigeeMount(2u, 5u), second.first)
        assertEquals(null, second.second)
        assertEquals(emptyList(), second.third)

        val invalid = assertFailsWith<PerigeeException> {
            engine.prepareDesign(MountId(2, 5), "broken", emptyMap())
        }
        assertEquals(ErrorCode.Invalid, invalid.code)
        val missing = assertFailsWith<PerigeeException> {
            engine.prepareDesign(MountId(99, 1), null, emptyMap())
        }
        assertEquals(ErrorCode.NoMount, missing.code)

        engine.close()
        val afterClose = assertFailsWith<PerigeeException> {
            engine.prepareDesign(MountId(2, 5), "@perigee/material", emptyMap())
        }
        assertEquals(ErrorCode.Stopped, afterClose.code)
    }
}
