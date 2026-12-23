import Foundation
import Security

/// Give each secure store a distinct service and account.
public struct PerigeeKeychainKeyProvider: Sendable {
    let service: String
    let account: String
    let availableWhileLocked: Bool

    /// Background jobs mostly run while the device is locked. A store that they open needs
    /// `availableWhileLocked`: its key can be read from the first unlock after a restart on.
    /// It counts when the key is made. A key that exists keeps its protection.
    public init(service: String, account: String, availableWhileLocked: Bool = false) {
        self.service = service
        self.account = account
        self.availableWhileLocked = availableWhileLocked
    }

    public func loadOrCreate() throws -> Data {
        let identity: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecUseDataProtectionKeychain as String: true
        ]
        return try Self.resolve(read: {
            var query = identity
            query[kSecReturnData as String] = true
            var item: CFTypeRef?
            let status = SecItemCopyMatching(query as CFDictionary, &item)
            if status == errSecItemNotFound { return nil }
            guard status == errSecSuccess, let key = item as? Data else {
                throw NSError(domain: NSOSStatusErrorDomain, code: Int(status))
            }
            return key
        }, insert: { key in
            var item = identity
            item[kSecAttrAccessible as String] = availableWhileLocked
                ? kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
                : kSecAttrAccessibleWhenUnlockedThisDeviceOnly
            item[kSecValueData as String] = key
            return SecItemAdd(item as CFDictionary, nil)
        })
    }

    static func resolve(read: () throws -> Data?, insert: (Data) -> OSStatus) throws -> Data {
        if let key = try read() {
            guard key.count == 32 else { throw CocoaError(.fileReadCorruptFile) }
            return key
        }
        var key = Data(count: 32)
        let status = key.withUnsafeMutableBytes { buffer in
            SecRandomCopyBytes(kSecRandomDefault, buffer.count, buffer.baseAddress!)
        }
        guard status == errSecSuccess else { throw NSError(domain: NSOSStatusErrorDomain, code: Int(status)) }
        let result = insert(key)
        if result == errSecSuccess { return key }
        if result == errSecDuplicateItem, let existing = try read(), existing.count == 32 { return existing }
        throw NSError(domain: NSOSStatusErrorDomain, code: Int(result))
    }
}
