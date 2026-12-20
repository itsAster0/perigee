package dev.perigee.api

/**
 * Thread-safe registry of provider-authorized native controller leases.
 *
 * Acquiring a controller requires an exact match on the active lease ID, live attachment, target
 * node ID, expected handle kind hash, generation, and controller type. Matching a component
 * fingerprint alone or presenting a stale, wrong-node, or wrong-attachment lease never grants
 * access.
 */
public class ControllerLeaseRegistry {
    private data class Entry(
        val lease: HandleLease,
        val nodeId: Long,
        val controller: Any,
    )

    private val lock = Any()
    private val entries = HashMap<Long, Entry>()

    public fun authorize(lease: HandleLease, nodeId: Long, controller: Any) {
        require(lease.leaseId != 0L) { "leaseId must be non-zero" }
        require(lease.attachment != 0L) { "attachment must be non-zero" }
        require(nodeId != 0L) { "nodeId must be non-zero" }
        synchronized(lock) {
            entries[lease.leaseId] = Entry(lease, nodeId, controller)
        }
    }

    public fun <T : Any> acquire(
        lease: HandleLease,
        expectedAttachment: Long,
        expectedNodeId: Long,
        expectedKindHash: Long,
        type: Class<T>,
    ): T? {
        if (lease.leaseId == 0L || lease.attachment == 0L || expectedAttachment == 0L || expectedNodeId == 0L) {
            return null
        }
        if (lease.attachment != expectedAttachment || lease.kindHash != expectedKindHash) {
            return null
        }
        val entry = synchronized(lock) { entries[lease.leaseId] } ?: return null
        if (entry.lease != lease || entry.nodeId != expectedNodeId) {
            return null
        }
        return if (type.isInstance(entry.controller)) type.cast(entry.controller) else null
    }

    public fun releaseLease(leaseId: Long) {
        synchronized(lock) {
            entries.remove(leaseId)
        }
    }

    public fun revokeAttachment(attachment: Long) {
        synchronized(lock) {
            entries.values.removeAll { it.lease.attachment == attachment }
        }
    }

    public fun revokeHandle(kindHash: Long, generation: Long) {
        synchronized(lock) {
            entries.values.removeAll {
                it.lease.kindHash == kindHash && it.lease.generation == generation
            }
        }
    }

    public val activeLeaseCount: Int
        get() = synchronized(lock) { entries.size }
}
