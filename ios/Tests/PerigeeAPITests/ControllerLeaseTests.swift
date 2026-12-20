import Foundation
import XCTest
@testable import PerigeeAPI

final class ControllerLeaseTests: XCTestCase {
    private final class FakeMediaPlayer: @unchecked Sendable {
        let name: String
        init(name: String) { self.name = name }
    }

    private final class FakeCameraController: @unchecked Sendable {}

    func testExactAuthorizationAndStrictRejection() {
        let registry = ControllerLeaseRegistry()
        let kindHash = handleKindHash("@app/media", "player")
        let lease = HandleLease(leaseId: 101, attachment: 55, kindHash: kindHash, generation: 2)
        let player = FakeMediaPlayer(name: "main")

        registry.authorize(lease: lease, nodeId: 9, controller: player)
        XCTAssertEqual(registry.activeLeaseCount, 1)

        // Exact match succeeds.
        let acquired = registry.acquire(
            lease: lease,
            expectedAttachment: 55,
            expectedNodeId: 9,
            expectedKindHash: kindHash,
            as: FakeMediaPlayer.self
        )
        XCTAssertTrue(acquired === player)

        // Wrong attachment rejected.
        XCTAssertNil(registry.acquire(
            lease: lease, expectedAttachment: 56, expectedNodeId: 9, expectedKindHash: kindHash, as: FakeMediaPlayer.self
        ))

        // Wrong node rejected.
        XCTAssertNil(registry.acquire(
            lease: lease, expectedAttachment: 55, expectedNodeId: 10, expectedKindHash: kindHash, as: FakeMediaPlayer.self
        ))

        // Wrong kindHash rejected.
        XCTAssertNil(registry.acquire(
            lease: lease, expectedAttachment: 55, expectedNodeId: 9, expectedKindHash: handleKindHash("@app/media", "audio"), as: FakeMediaPlayer.self
        ))

        // Wrong generation rejected.
        let staleGen = HandleLease(leaseId: 101, attachment: 55, kindHash: kindHash, generation: 1)
        XCTAssertNil(registry.acquire(
            lease: staleGen, expectedAttachment: 55, expectedNodeId: 9, expectedKindHash: kindHash, as: FakeMediaPlayer.self
        ))

        // Wrong controller type rejected.
        XCTAssertNil(registry.acquire(
            lease: lease, expectedAttachment: 55, expectedNodeId: 9, expectedKindHash: kindHash, as: FakeCameraController.self
        ))

        // Zero IDs rejected.
        XCTAssertNil(registry.acquire(
            lease: HandleLease(leaseId: 0, attachment: 55, kindHash: kindHash, generation: 2),
            expectedAttachment: 55, expectedNodeId: 9, expectedKindHash: kindHash, as: FakeMediaPlayer.self
        ))
    }

    func testRotationAttachmentRevocationAndHandleRevocationCleanup() {
        let registry = ControllerLeaseRegistry()
        let playerHash = handleKindHash("@app/media", "player")
        let camHash = handleKindHash("@app/camera", "preview")

        let leaseA = HandleLease(leaseId: 1, attachment: 10, kindHash: playerHash, generation: 1)
        let leaseB = HandleLease(leaseId: 2, attachment: 11, kindHash: playerHash, generation: 1)
        let leaseC = HandleLease(leaseId: 3, attachment: 11, kindHash: camHash, generation: 4)

        registry.authorize(lease: leaseA, nodeId: 1, controller: FakeMediaPlayer(name: "A"))
        registry.authorize(lease: leaseB, nodeId: 1, controller: FakeMediaPlayer(name: "B"))
        registry.authorize(lease: leaseC, nodeId: 2, controller: FakeCameraController())
        XCTAssertEqual(registry.activeLeaseCount, 3)

        // Revoking old attachment 10 cleans up leaseA only.
        registry.revokeAttachment(10)
        XCTAssertEqual(registry.activeLeaseCount, 2)
        XCTAssertNil(registry.acquire(
            lease: leaseA, expectedAttachment: 10, expectedNodeId: 1, expectedKindHash: playerHash, as: FakeMediaPlayer.self
        ))
        XCTAssertNotNil(registry.acquire(
            lease: leaseB, expectedAttachment: 11, expectedNodeId: 1, expectedKindHash: playerHash, as: FakeMediaPlayer.self
        ))

        // Revoking handle generation cleans up leaseB without touching leaseC.
        registry.revokeHandle(kindHash: playerHash, generation: 1)
        XCTAssertEqual(registry.activeLeaseCount, 1)
        XCTAssertNil(registry.acquire(
            lease: leaseB, expectedAttachment: 11, expectedNodeId: 1, expectedKindHash: playerHash, as: FakeMediaPlayer.self
        ))
        XCTAssertNotNil(registry.acquire(
            lease: leaseC, expectedAttachment: 11, expectedNodeId: 2, expectedKindHash: camHash, as: FakeCameraController.self
        ))

        // Releasing individual lease empties registry.
        registry.releaseLease(3)
        XCTAssertEqual(registry.activeLeaseCount, 0)
    }
}
