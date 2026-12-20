package dev.perigee.api

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertNull
import kotlin.test.assertSame

class ControllerLeaseTest {
    private class MediaController(val tag: String)
    private class OtherController

    @Test
    fun `acquire requires exact lease, attachment, node, kind, generation and controller type`() {
        val registry = ControllerLeaseRegistry()
        val kindHash = handleKindHash("@test/media", "player")
        val otherKindHash = handleKindHash("@test/media", "audio")
        val lease = HandleLease(leaseId = 11L, attachment = 100L, kindHash = kindHash, generation = 2L)
        val controller = MediaController("main")

        assertEquals(0, registry.activeLeaseCount)
        // Unregistered lease never acquires.
        assertNull(registry.acquire(lease, 100L, 42L, kindHash, MediaController::class.java))

        registry.authorize(lease, nodeId = 42L, controller = controller)
        assertEquals(1, registry.activeLeaseCount)

        // Exact match succeeds.
        assertSame(controller, registry.acquire(lease, 100L, 42L, kindHash, MediaController::class.java))

        // Wrong attachment fails.
        assertNull(registry.acquire(lease, 101L, 42L, kindHash, MediaController::class.java))
        assertNull(registry.acquire(lease.copy(attachment = 101L), 101L, 42L, kindHash, MediaController::class.java))

        // Wrong node ID fails (even with matching lease/attachment/kind).
        assertNull(registry.acquire(lease, 100L, 43L, kindHash, MediaController::class.java))

        // Wrong kind hash fails.
        assertNull(registry.acquire(lease, 100L, 42L, otherKindHash, MediaController::class.java))
        assertNull(registry.acquire(lease.copy(kindHash = otherKindHash), 100L, 42L, otherKindHash, MediaController::class.java))

        // Stale generation fails.
        assertNull(registry.acquire(lease.copy(generation = 1L), 100L, 42L, kindHash, MediaController::class.java))

        // Wrong controller class fails.
        assertNull(registry.acquire(lease, 100L, 42L, kindHash, OtherController::class.java))

        // Zero IDs are rejected on authorize and never acquire.
        assertNull(registry.acquire(lease.copy(leaseId = 0L), 100L, 42L, kindHash, MediaController::class.java))
        assertNull(registry.acquire(lease.copy(attachment = 0L), 0L, 42L, kindHash, MediaController::class.java))
        assertNull(registry.acquire(lease, 100L, 0L, kindHash, MediaController::class.java))
        assertFailsWith<IllegalArgumentException> { registry.authorize(lease.copy(leaseId = 0L), 42L, controller) }
        assertFailsWith<IllegalArgumentException> { registry.authorize(lease.copy(attachment = 0L), 42L, controller) }
        assertFailsWith<IllegalArgumentException> { registry.authorize(lease, 0L, controller) }
    }

    @Test
    fun `releaseLease, revokeAttachment, and revokeHandle remove only targeted leases`() {
        val registry = ControllerLeaseRegistry()
        val mediaKind = handleKindHash("@test/media", "player")
        val mapKind = handleKindHash("@test/maps", "viewport")

        val l1 = HandleLease(1L, 10L, mediaKind, 1L)
        val l2 = HandleLease(2L, 10L, mapKind, 1L)
        val l3 = HandleLease(3L, 20L, mediaKind, 1L)
        val l4 = HandleLease(4L, 20L, mediaKind, 2L)

        registry.authorize(l1, 1L, MediaController("1"))
        registry.authorize(l2, 2L, MediaController("2"))
        registry.authorize(l3, 3L, MediaController("3"))
        registry.authorize(l4, 4L, MediaController("4"))
        assertEquals(4, registry.activeLeaseCount)

        // Release a single lease.
        registry.releaseLease(l1.leaseId)
        assertEquals(3, registry.activeLeaseCount)
        assertNull(registry.acquire(l1, 10L, 1L, mediaKind, MediaController::class.java))

        // Revoke attachment 10 removes l2, leaving attachment 20 untouched.
        registry.revokeAttachment(10L)
        assertEquals(2, registry.activeLeaseCount)
        assertNull(registry.acquire(l2, 10L, 2L, mapKind, MediaController::class.java))

        // Revoke handle (mediaKind, gen 1) removes l3, leaving gen 2 (l4) live.
        registry.revokeHandle(mediaKind, 1L)
        assertEquals(1, registry.activeLeaseCount)
        assertNull(registry.acquire(l3, 20L, 3L, mediaKind, MediaController::class.java))
        assertEquals("4", registry.acquire(l4, 20L, 4L, mediaKind, MediaController::class.java)?.tag)
    }
}
