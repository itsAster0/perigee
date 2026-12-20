import Foundation

/// Thread-safe registry of provider-authorized native controller leases.
///
/// Acquiring a controller requires an exact match on the active lease ID, live attachment,
/// target node ID, expected handle kind hash, generation, and controller type.
public final class ControllerLeaseRegistry: @unchecked Sendable {
    private struct Entry {
        let lease: HandleLease
        let nodeId: UInt64
        let controller: Any
    }

    private let lock = NSLock()
    private var entries: [UInt64: Entry] = [:]

    public init() {}

    public func authorize(lease: HandleLease, nodeId: UInt64, controller: Any) {
        precondition(lease.leaseId != 0, "leaseId must be non-zero")
        precondition(lease.attachment != 0, "attachment must be non-zero")
        precondition(nodeId != 0, "nodeId must be non-zero")
        lock.lock()
        defer { lock.unlock() }
        entries[lease.leaseId] = Entry(lease: lease, nodeId: nodeId, controller: controller)
    }

    public func acquire<T>(
        lease: HandleLease,
        expectedAttachment: UInt64,
        expectedNodeId: UInt64,
        expectedKindHash: UInt64,
        as type: T.Type = T.self
    ) -> T? {
        if lease.leaseId == 0 || lease.attachment == 0 || expectedAttachment == 0 || expectedNodeId == 0 {
            return nil
        }
        if lease.attachment != expectedAttachment || lease.kindHash != expectedKindHash {
            return nil
        }
        lock.lock()
        let entry = entries[lease.leaseId]
        lock.unlock()
        guard let entry, entry.lease == lease, entry.nodeId == expectedNodeId else {
            return nil
        }
        return entry.controller as? T
    }

    public func releaseLease(_ leaseId: UInt64) {
        lock.lock()
        defer { lock.unlock() }
        entries.removeValue(forKey: leaseId)
    }

    public func revokeAttachment(_ attachment: UInt64) {
        lock.lock()
        defer { lock.unlock() }
        entries = entries.filter { $0.value.lease.attachment != attachment }
    }

    public func revokeHandle(kindHash: UInt64, generation: UInt64) {
        lock.lock()
        defer { lock.unlock() }
        entries = entries.filter {
            !($0.value.lease.kindHash == kindHash && $0.value.lease.generation == generation)
        }
    }

    public var activeLeaseCount: Int {
        lock.lock()
        defer { lock.unlock() }
        return entries.count
    }
}
