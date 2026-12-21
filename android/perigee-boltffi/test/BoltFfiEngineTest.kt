package dev.perigee.boltffi

import dev.perigee.api.ErrorCode
import dev.perigee.api.HostConfig
import dev.perigee.api.MemoryPressure
import dev.perigee.api.MountId
import dev.perigee.api.PerigeeException
import dev.perigee.api.Protocol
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
        private val onSetSurfaceGrants: (UInt, List<String>) -> Unit = { _, _ -> },
        private val onRevokeGrant: (String) -> Unit = {},
        private val onRetireSession: (ULong) -> Unit = {},
        private val onMemoryPressure: (UByte) -> Unit = {},
        private val onReloadCandidate: (ByteArray) -> String = { "0".repeat(64) },
        private val onInspect: (UInt) -> String = { """{"surface":1,"reload_state":"fresh"}""" },
    ) : NativeHandle {
        var stopped = false
        var joined = false
        var closed = false
        var lastReloadBytes: ByteArray? = null
        var lastInspectedSurface: UInt? = null
        val preparedCalls = ArrayList<Triple<PerigeeMount, String?, List<PerigeeEntry>>>()
        val grantCalls = ArrayList<Pair<UInt, List<String>>>()
        val revokedGrants = ArrayList<String>()
        val retiredSessions = ArrayList<ULong>()
        val pressureLevels = ArrayList<UByte>()

        override fun loadBundle(targeting: List<PerigeeEntry>) = "hash"
        override fun components() = onComponents()
        override fun mount(surface: UInt, headless: Boolean, environment: ByteArray, input: ByteArray?, grants: List<String>) =
            PerigeeMount(surface, 1u)
        override fun startHeadless(environment: ByteArray, input: ByteArray?, channels: List<String>, grants: List<String>, deadlineMs: ULong) = 1uL
        override fun sendHostEvent(channel: String, payload: ByteArray, ttlMs: ULong) = Unit
        override fun cancelHeadless(context: ULong) = Unit
        override fun receive(message: ByteArray) = Unit
        override fun prepareDesign(mount: PerigeeMount, design: String?, overrides: List<PerigeeEntry>) {
            preparedCalls += Triple(mount, design, overrides)
            onPrepareDesign(mount, design, overrides)
        }
        override fun updateInput(mount: PerigeeMount, value: ByteArray) = Unit
        override fun dispose(mount: PerigeeMount) = Unit
        override fun setSurfaceGrants(surface: UInt, grants: List<String>) {
            grantCalls += surface to grants
            onSetSurfaceGrants(surface, grants)
        }
        override fun revokeGrant(grant: String) {
            revokedGrants += grant
            onRevokeGrant(grant)
        }
        override fun retireSession(session: ULong) {
            retiredSessions += session
            onRetireSession(session)
        }
        override fun memoryPressure(level: UByte) {
            pressureLevels += level
            onMemoryPressure(level)
        }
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
    fun invalid_plain_data_is_reported_as_malformed() {
        val engine = BoltFfiEngine(unusedText, emptyList(), openHandle = { _, _, _, _ -> FakeNative() })
        engine.use {
            val error = assertFailsWith<PerigeeException> { it.updateInput(MountId(1, 1), Double.NaN) }
            assertEquals(ErrorCode.Malformed, error.code)
        }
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

        val batchErr = assertFailsWith<PerigeeHostError.Failed> {
            capturedText!!.measureBatch(byteArrayOf())
        }
        assertFalse(secret in batchErr.reason)
        assertEquals("host callback failed", batchErr.reason)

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

    @Test
    fun grants_session_retirement_and_memory_pressure_delegate_translate_errors_and_reject_after_close() {
        val native = FakeNative(
            onSetSurfaceGrants = { surface, grants ->
                if (grants.contains("bad!")) throw PerigeeError(PerigeeErrorCode.INVALID, "invalid grant")
                if (surface == 99u) throw PerigeeError(PerigeeErrorCode.NO_MOUNT, "no mount")
            },
            onRevokeGrant = { grant ->
                if (grant.isEmpty()) throw PerigeeError(PerigeeErrorCode.INVALID, "blank grant")
            },
            onRetireSession = { session ->
                if (session == 0uL) throw PerigeeError(PerigeeErrorCode.INVALID, "zero session")
            },
        )
        val engine = BoltFfiEngine(
            unusedText, emptyList(),
            openHandle = { _, _, _, _ -> native },
            spawnClose = { it() },
        )

        engine.setSurfaceGrants(3, listOf("camera.capture", "location.foreground"))
        engine.revokeGrant("camera.capture")
        engine.retireSession(42L)
        engine.memoryPressure(MemoryPressure.Moderate)
        engine.memoryPressure(MemoryPressure.Critical)

        assertEquals(listOf(3u to listOf("camera.capture", "location.foreground")), native.grantCalls)
        assertEquals(listOf("camera.capture"), native.revokedGrants)
        assertEquals(listOf(42uL), native.retiredSessions)
        assertEquals(listOf<UByte>(1u, 2u), native.pressureLevels)

        assertEquals(
            ErrorCode.Invalid,
            assertFailsWith<PerigeeException> { engine.setSurfaceGrants(3, listOf("bad!")) }.code,
        )
        assertEquals(
            ErrorCode.NoMount,
            assertFailsWith<PerigeeException> { engine.setSurfaceGrants(99, emptyList()) }.code,
        )
        assertEquals(
            ErrorCode.Invalid,
            assertFailsWith<PerigeeException> { engine.revokeGrant("") }.code,
        )
        assertEquals(
            ErrorCode.Invalid,
            assertFailsWith<PerigeeException> { engine.retireSession(0L) }.code,
        )

        engine.close()
        assertEquals(ErrorCode.Stopped, assertFailsWith<PerigeeException> { engine.setSurfaceGrants(1, emptyList()) }.code)
        assertEquals(ErrorCode.Stopped, assertFailsWith<PerigeeException> { engine.revokeGrant("camera") }.code)
        assertEquals(ErrorCode.Stopped, assertFailsWith<PerigeeException> { engine.retireSession(1L) }.code)
        assertEquals(
            ErrorCode.Stopped,
            assertFailsWith<PerigeeException> { engine.memoryPressure(MemoryPressure.Critical) }.code,
        )
    }

    @Test
    fun measure_batch_delegates_to_text_port_and_maps_unavailable() {
        val batchCalls = ArrayList<Int>()
        var throwUnavailable = false
        val port = object : TextPort {
            override fun measure(request: TextRequest): TextMetrics = error("expected batch call")
            override fun measureBatch(requests: List<TextRequest>): List<TextMetrics> {
                if (throwUnavailable) throw TextUnavailableException("generation gone")
                batchCalls += requests.size
                return requests.map { TextMetrics(10, 20, floatArrayOf(15f), intArrayOf(1), 1, false) }
            }
        }
        var capturedText: PerigeeTextPort? = null
        val engine = BoltFfiEngine(
            port,
            emptyList(),
            openHandle = { _, text, _, _ ->
                capturedText = text
                FakeNative()
            },
            spawnClose = { it() },
        )

        val textCallback = capturedText!!
        val emptyBatch = byteArrayOf(Protocol.VERSION.toByte(), 0, 0, 0, 0, 0)
        val encoded = textCallback.measureBatch(emptyBatch)
        assertTrue(emptyBatch.contentEquals(encoded))
        assertEquals(listOf(0), batchCalls)

        throwUnavailable = true
        assertFailsWith<PerigeeHostError.Unavailable> {
            textCallback.measureBatch(emptyBatch)
        }
        engine.close()
    }

    @Test
    fun host_config_converts_paths_and_sorted_entries() {
        val generated = HostConfig(
            dataDir = "/data/user/0/app/files",
            cacheDir = "/data/user/0/app/cache",
            entries = mapOf("z" to "last", "a" to "first"),
        ).generated()
        assertEquals("/data/user/0/app/files", generated.dataDir)
        assertEquals("/data/user/0/app/cache", generated.cacheDir)
        val keys = generated.entries.map { it.key }
        assertEquals(keys.sorted(), keys)
        val map = generated.entries.associate { it.key to it.value }
        assertEquals("first", map["a"])
        assertEquals("last", map["z"])
        assertTrue(map[HOST_UTC_OFFSET_MINUTES_KEY]?.toIntOrNull() != null)
        assertTrue(!map[HOST_TIMEZONE_ID_KEY].isNullOrBlank())

        // Caller-supplied timezone entries override platform defaults.
        val custom = HostConfig(
            entries = mapOf(HOST_UTC_OFFSET_MINUTES_KEY to "330", HOST_TIMEZONE_ID_KEY to "Asia/Kolkata"),
        ).generated().entries.associate { it.key to it.value }
        assertEquals("330", custom[HOST_UTC_OFFSET_MINUTES_KEY])
        assertEquals("Asia/Kolkata", custom[HOST_TIMEZONE_ID_KEY])
    }
}
