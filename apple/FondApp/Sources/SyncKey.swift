import Foundation
import Security

/// The library's sync key in iCloud Keychain (ADR-025 §3.2, #186).
///
/// One synchronizable item holds the 52-byte payload (library ID, generation,
/// root). Synchronizable items can't be device-only or sit behind Face ID, so
/// this item is readable after first unlock; fond reads it only while the
/// library is unlocked. It is never the database key: that one is a separate,
/// device-only, Face ID–protected item (`VaultKeyItem`) and is never derived
/// from this one.
protocol SyncKeyStore: Sendable {
    /// The payload, or `nil` if there is no item. A read failure throws; it is
    /// never reported as absence.
    func read() throws -> Data?
    /// Add the item. Never replaces one: if an item exists, returns it.
    func add(_ payload: Data) throws -> SyncKeyAddResult
}

enum SyncKeyAddResult: Equatable {
    case added
    case exists(Data)
}

/// The Keychain item's attributes, built as plain dictionaries so tests can
/// assert them without touching the Keychain.
enum SyncKeyItem {
    static let service = "com.kafkade.fond.sync-key"
    static let account = "library"
    /// Readable after first unlock; synchronizable items can't be device-only.
    static let accessibility = kSecAttrAccessibleAfterFirstUnlock

    /// Attributes that identify the item (lookups and adds).
    static func identity() -> [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            // iCloud Keychain, so the owner's other devices receive it.
            kSecAttrSynchronizable as String: kCFBooleanTrue as Any,
            kSecUseDataProtectionKeychain as String: kCFBooleanTrue as Any,
        ]
    }

    static func lookup() -> [String: Any] {
        var query = identity()
        query[kSecReturnData as String] = kCFBooleanTrue
        query[kSecMatchLimit as String] = kSecMatchLimitOne
        return query
    }

    static func addAttributes(payload: Data) -> [String: Any] {
        var attributes = identity()
        attributes[kSecValueData as String] = payload
        attributes[kSecAttrAccessible as String] = accessibility
        attributes[kSecAttrLabel as String] = "fond sync key"
        return attributes
    }
}

struct KeychainSyncKeyStore: SyncKeyStore {
    func read() throws -> Data? {
        var result: CFTypeRef?
        let status = SecItemCopyMatching(SyncKeyItem.lookup() as CFDictionary, &result)
        switch status {
        case errSecSuccess:
            guard let data = result as? Data else { throw VaultKeyError.keychain(errSecDecode) }
            return data
        case errSecItemNotFound:
            return nil
        default:
            throw KeychainVaultKeyStore.map(status)
        }
    }

    func add(_ payload: Data) throws -> SyncKeyAddResult {
        let status = SecItemAdd(SyncKeyItem.addAttributes(payload: payload) as CFDictionary, nil)
        switch status {
        case errSecSuccess:
            return .added
        case errSecDuplicateItem:
            guard let existing = try read() else { throw VaultKeyError.keychain(errSecDuplicateItem) }
            return .exists(existing)
        default:
            throw KeychainVaultKeyStore.map(status)
        }
    }
}
