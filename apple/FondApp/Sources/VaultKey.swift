import Foundation
import LocalAuthentication
import Security

/// Length of the vault's raw SQLCipher key in bytes.
let vaultKeyLength = 32

/// Why the vault key could not be created or read. Messages never include key
/// material.
enum VaultKeyError: Error, Equatable {
    /// The owner cancelled Face ID / Touch ID / passcode (or the app did).
    case cancelled
    /// Authentication failed (for example, too many attempts).
    case authenticationFailed
    /// No key is stored on this device.
    case notFound
    /// The device has no passcode (or no way to authenticate the owner), so a
    /// biometric-protected key cannot be stored. There is no fallback.
    case ownerAuthenticationUnavailable
    /// This build cannot use the protected Keychain (for example an unsigned or
    /// ad-hoc build without the Keychain entitlement). There is no fallback.
    case keychainUnavailable(OSStatus)
    /// Any other Keychain failure.
    case keychain(OSStatus)
    /// The OS random generator failed.
    case randomUnavailable

    var message: String {
        switch self {
        case .cancelled:
            return "Unlock was cancelled."
        case .authenticationFailed:
            return "fond could not confirm it’s you. Try again."
        case .notFound:
            return "This device has no key for the library."
        case .ownerAuthenticationUnavailable:
            return "Set a device passcode (and optionally Face ID or Touch ID) to create an encrypted library."
        case .keychainUnavailable(let status):
            return "This build of fond can’t store its key in the protected Keychain (\(status)). Use a signed build."
        case .keychain(let status):
            return "The Keychain returned an error (\(status))."
        case .randomUnavailable:
            return "The system random number generator failed."
        }
    }
}

/// Stores the vault's device-local database key (ADR-024 D-06, ADR-025 §3.1).
///
/// The key is random, never derived from anything, never synced, and can be
/// read only after the owner authenticates. Each vault has its own key, named
/// by the vault's non-secret key ID, so creating a new vault never touches an
/// older vault's key.
protocol VaultKeyStore: Sendable {
    /// Whether the key exists, without asking the owner to authenticate.
    func keyExists(id: String) throws -> Bool
    /// Generate a fresh key, store it under `id`, and return it. Storing does
    /// not require authentication.
    func createKey(id: String) throws -> Data
    /// Read the key after Face ID / Touch ID (passcode fallback). Blocks until
    /// the owner responds; call it off the main thread.
    func readKey(id: String, reason: String) throws -> Data
    /// Delete the key, if any.
    func deleteKey(id: String) throws
}

/// The Keychain item that holds the vault key.
///
/// Its attributes are built here as plain dictionaries so tests can assert
/// them without touching the Keychain.
enum VaultKeyItem {
    static let service = "com.kafkade.fond.vault-key"

    static func account(id: String) -> String { "vault-\(id)" }

    /// Accessible only while the device is unlocked, and never migrated to
    /// another device or restored from a backup.
    static let accessibility = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
    /// Face ID / Touch ID with the device passcode as fallback.
    static let accessFlags: SecAccessControlCreateFlags = .userPresence

    /// Attributes that identify the item.
    static func identity(id: String) -> [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account(id: id),
            // Never iCloud Keychain: the database key is device-only.
            kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
            // The modern keychain on macOS too (required for access control).
            kSecUseDataProtectionKeychain as String: kCFBooleanTrue as Any,
        ]
    }

    static func accessControl() throws -> SecAccessControl {
        var error: Unmanaged<CFError>?
        guard let control = SecAccessControlCreateWithFlags(nil, accessibility, accessFlags, &error) else {
            throw VaultKeyError.keychain(errSecParam)
        }
        return control
    }

    /// Attributes for adding the item.
    static func addAttributes(id: String, key: Data) throws -> [String: Any] {
        var attributes = identity(id: id)
        attributes[kSecValueData as String] = key
        attributes[kSecAttrAccessControl as String] = try accessControl()
        attributes[kSecAttrLabel as String] = "fond library key"
        return attributes
    }
}

/// The real Keychain.
struct KeychainVaultKeyStore: VaultKeyStore {
    func keyExists(id: String) throws -> Bool {
        var query = VaultKeyItem.identity(id: id)
        query[kSecReturnAttributes as String] = kCFBooleanTrue
        query[kSecMatchLimit as String] = kSecMatchLimitOne
        // Attributes only: never show an authentication prompt here.
        let context = LAContext()
        context.interactionNotAllowed = true
        query[kSecUseAuthenticationContext as String] = context
        let status = SecItemCopyMatching(query as CFDictionary, nil)
        switch status {
        case errSecSuccess, errSecInteractionNotAllowed:
            return true
        case errSecItemNotFound:
            return false
        default:
            throw Self.map(status)
        }
    }

    func createKey(id: String) throws -> Data {
        var error: NSError?
        guard LAContext().canEvaluatePolicy(.deviceOwnerAuthentication, error: &error) else {
            throw VaultKeyError.ownerAuthenticationUnavailable
        }
        var key = Data(count: vaultKeyLength)
        let rc = key.withUnsafeMutableBytes { SecRandomCopyBytes(kSecRandomDefault, vaultKeyLength, $0.baseAddress!) }
        guard rc == errSecSuccess else { throw VaultKeyError.randomUnavailable }

        let status = SecItemAdd(try VaultKeyItem.addAttributes(id: id, key: key) as CFDictionary, nil)
        guard status == errSecSuccess else {
            key.wipe()
            throw Self.map(status)
        }
        return key
    }

    func readKey(id: String, reason: String) throws -> Data {
        var query = VaultKeyItem.identity(id: id)
        query[kSecReturnData as String] = kCFBooleanTrue
        query[kSecMatchLimit as String] = kSecMatchLimitOne
        let context = LAContext()
        context.localizedReason = reason
        query[kSecUseAuthenticationContext as String] = context
        var result: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &result)
        guard status == errSecSuccess else { throw Self.map(status) }
        guard let key = result as? Data, key.count == vaultKeyLength else {
            throw VaultKeyError.keychain(errSecDecode)
        }
        return key
    }

    func deleteKey(id: String) throws {
        let status = SecItemDelete(VaultKeyItem.identity(id: id) as CFDictionary)
        guard status == errSecSuccess || status == errSecItemNotFound else { throw Self.map(status) }
    }

    static func map(_ status: OSStatus) -> VaultKeyError {
        switch status {
        case errSecUserCanceled: return .cancelled
        case errSecAuthFailed: return .authenticationFailed
        case errSecItemNotFound: return .notFound
        case errSecMissingEntitlement, errSecNotAvailable, errSecNoSuchKeychain:
            return .keychainUnavailable(status)
        default: return .keychain(status)
        }
    }
}

extension Data {
    /// Overwrite the bytes in place (best effort: Swift may hold other copies).
    mutating func wipe() {
        withUnsafeMutableBytes { buffer in
            guard let base = buffer.baseAddress else { return }
            _ = memset_s(base, buffer.count, 0, buffer.count)
        }
    }
}
