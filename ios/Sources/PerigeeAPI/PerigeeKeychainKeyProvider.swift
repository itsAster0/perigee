import Foundation
import Security

/// Give each secure store a distinct service and account.
public struct PerigeeKeychainKeyProvider: Sendable {
    let service: String
    let account: String

    public init(service: String, account: String) {
        self.service = service
        self.account = account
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
            item[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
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
