import Foundation
import PerigeeAPI
import PerigeeBridge

final class HostDeviceKey: PlatformDeviceKey, Sendable {
    private let provider: PerigeeKeychainKeyProvider

    init(_ provider: PerigeeKeychainKeyProvider) { self.provider = provider }

    func loadOrCreate() throws -> Data { try provider.loadOrCreate() }
}
