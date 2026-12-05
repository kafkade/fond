import Foundation
import FondKit

/// Owns the encrypted vault's lifecycle on this device (R-01): first-run
/// creation, Face ID / Touch ID unlock, and relock.
///
/// - The database key lives only in the Keychain (`VaultKeyStore`) and, briefly,
///   in memory while the vault opens; Rust zeroizes its copy and this type wipes
///   its own buffer.
/// - Relock closes the vault: in-flight and queued calls are cancelled and later
///   calls fail with `Closed`.
/// - Nothing here falls back to plaintext. A cancelled or failed unlock leaves
///   the vault closed; a vault this device can't open is never overwritten.
@MainActor
final class VaultController: ObservableObject {
    enum State: Equatable {
        /// Looking at the device; nothing shown yet.
        case checking
        /// No vault on this device: show onboarding.
        case onboarding
        /// A vault exists and is closed.
        case locked
        /// Creating the vault (from onboarding).
        case creating
        /// Waiting for Face ID / Touch ID and opening the vault.
        case unlocking
        /// The vault is open.
        case unlocked
        /// A vault exists but this device can't open it.
        case cannotOpen(CannotOpen)
        /// The device can't be checked (for example, the Keychain is unavailable).
        case unavailable(String)
    }

    enum CannotOpen: Equatable {
        /// The key is gone, e.g. after restoring the device from a backup: the
        /// key is device-only by design.
        case keyMissing
        /// The stored key does not open the vault.
        case wrongKey
        /// The file is not a fond vault.
        case notAVault
        /// The vault was written by a newer fond.
        case newerFormat

        /// Whether the owner may set the vault aside and start a new one.
        var canSetAside: Bool { self != .newerFormat }
    }

    typealias Opener = @Sendable (URL, Data) throws -> FondVault

    nonisolated static let unlockReason = "Unlock your fond library"

    @Published private(set) var state: State = .checking
    /// A transient problem to show on the current screen (cancelled unlock,
    /// failed creation). Cleared by the next attempt.
    @Published private(set) var notice: String?
    /// The owner's sync choice on this device; `nil` until they decide.
    @Published private(set) var syncOptIn: Bool?

    /// Whether the lock screen should prompt by itself (once, at launch).
    private var launchPrompt = false

    /// The open vault, only while `state == .unlocked`.
    private(set) var vault: FondVault?

    /// Called on the main actor after the vault opens and before it closes.
    var onUnlock: (() -> Void)?
    var onLock: (() -> Void)?

    let directory: URL
    private let keyStore: VaultKeyStore
    private let opener: Opener
    /// Bumped by every lock, so an unlock that finishes after a lock is
    /// discarded and its vault closed.
    private var generation = 0

    init(
        directory: URL = VaultController.defaultDirectory(),
        keyStore: VaultKeyStore = KeychainVaultKeyStore(),
        opener: @escaping Opener = { dir, key in try FondVault.open(dataDir: dir.path, key: key) }
    ) {
        self.directory = directory
        self.keyStore = keyStore
        self.opener = opener
    }

    /// `<Application Support>/Vault`.
    nonisolated static func defaultDirectory() -> URL {
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        return support.appendingPathComponent("Vault", isDirectory: true)
    }

    /// The vault's files. `key-id` names the vault's Keychain item; it is
    /// random and not secret.
    nonisolated static let vaultFiles = ["vault.db", "vault.db-wal", "vault.db-shm", "key-id"]

    var vaultURL: URL { directory.appendingPathComponent("vault.db") }

    /// The ID of this vault's Keychain item, or `nil` if the file is missing.
    private var keyID: String? {
        Self.readKeyID(in: directory)
    }

    nonisolated private static func readKeyID(in directory: URL) -> String? {
        let url = directory.appendingPathComponent("key-id")
        guard let text = try? String(contentsOf: url, encoding: .utf8) else { return nil }
        let id = text.trimmingCharacters(in: .whitespacesAndNewlines)
        return UUID(uuidString: id) == nil ? nil : id
    }

    private var vaultExists: Bool { FileManager.default.fileExists(atPath: vaultURL.path) }

    /// Whether the owner still has to make the sync choice (onboarding).
    var needsSyncChoice: Bool { state == .unlocked && syncOptIn == nil }

    // MARK: - Evaluate

    /// Decide what to show from what is on this device. Never prompts.
    func evaluate() {
        guard vaultExists else {
            state = .onboarding
            return
        }
        guard let keyID else {
            state = .cannotOpen(.keyMissing)
            return
        }
        do {
            state = try keyStore.keyExists(id: keyID) ? .locked : .cannotOpen(.keyMissing)
            launchPrompt = state == .locked
        } catch let error as VaultKeyError {
            state = .unavailable(error.message)
        } catch {
            state = .unavailable(error.localizedDescription)
        }
    }

    // MARK: - Create

    /// Create the vault on first run: store a fresh key, then create and open
    /// the vault with it. No Apple Account or network is involved. On failure,
    /// removes only what this call created.
    func createVault() async {
        guard state == .onboarding, !vaultExists else { return }
        state = .creating
        notice = nil
        let started = generation
        let directory = directory, store = keyStore, opener = opener
        let result = await Task.detached { () -> Result<FondVault, Error> in
            do {
                try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
                Self.protect(directory)
                // A new vault always gets a new key item: an older vault's key
                // (set aside, or left by an earlier install) is never touched.
                let id = UUID().uuidString.lowercased()
                try Data(id.utf8).write(to: directory.appendingPathComponent("key-id"), options: .atomic)
                var key: Data
                do {
                    key = try store.createKey(id: id)
                } catch {
                    try? FileManager.default.removeItem(at: directory.appendingPathComponent("key-id"))
                    throw error
                }
                defer { key.wipe() }
                do {
                    return .success(try opener(directory, key))
                } catch {
                    try? store.deleteKey(id: id)
                    for name in Self.vaultFiles {
                        try? FileManager.default.removeItem(at: directory.appendingPathComponent(name))
                    }
                    throw error
                }
            } catch {
                return .failure(error)
            }
        }.value
        guard started == generation else {
            // Locked while creating: the vault exists now, so it stays locked.
            if case .success(let vault) = result { vault.close() }
            state = vaultExists ? .locked : .onboarding
            return
        }
        switch result {
        case .success(let vault):
            adopt(vault)
        case .failure(let error):
            state = .onboarding
            notice = Self.describe(error)
        }
    }

    // MARK: - Unlock and lock

    /// Ask for Face ID / Touch ID (passcode fallback) and open the vault. A
    /// cancelled or failed attempt leaves it locked.
    func unlock() async {
        guard state == .locked else { return }
        guard let keyID else {
            state = .cannotOpen(.keyMissing)
            return
        }
        state = .unlocking
        notice = nil
        let started = generation
        let directory = directory, store = keyStore, opener = opener
        let result = await Task.detached { () -> Result<FondVault, Error> in
            do {
                var key = try store.readKey(id: keyID, reason: Self.unlockReason)
                defer { key.wipe() }
                return .success(try opener(directory, key))
            } catch {
                return .failure(error)
            }
        }.value

        guard started == generation else {
            // Locked while unlocking: never expose the late result.
            if case .success(let vault) = result { vault.close() }
            return
        }
        switch result {
        case .success(let vault):
            adopt(vault)
        case .failure(VaultKeyError.notFound):
            state = .cannotOpen(.keyMissing)
        case .failure(FondError.WrongKey):
            state = .cannotOpen(.wrongKey)
        case .failure(FondError.NotAVault):
            state = .cannotOpen(.notAVault)
        case .failure(FondError.UnsupportedVaultFormat):
            state = .cannotOpen(.newerFormat)
        case .failure(let error):
            state = .locked
            notice = Self.describe(error)
        }
    }

    /// Consume the one automatic prompt allowed at launch.
    func takeLaunchPrompt() -> Bool {
        defer { launchPrompt = false }
        return launchPrompt
    }

    /// Relock: close the vault (cancelling its work) and forget it. Safe to call
    /// in any state; a racing unlock is discarded.
    func lock() {
        generation += 1
        launchPrompt = false
        let wasOpen = vault != nil
        // Hide content and end the library session before waiting for the
        // vault to close.
        if state == .unlocked || state == .unlocking || state == .creating, vaultExists {
            state = .locked
        }
        if wasOpen { onLock?() }
        let closing = vault
        vault = nil
        syncOptIn = nil
        closing?.close()
        if wasOpen { notice = nil }
    }

    private func adopt(_ vault: FondVault) {
        self.vault = vault
        syncOptIn = try? vault.syncOptIn()
        state = .unlocked
        onUnlock?()
    }

    // MARK: - Sync choice

    /// Record the owner's sync choice on this device. Sync itself arrives with
    /// #186; it starts only after this is `true`.
    func setSyncOptIn(_ enabled: Bool) {
        guard let vault else { return }
        do {
            try vault.setSyncOptIn(enabled: enabled)
            syncOptIn = enabled
        } catch {
            notice = Self.describe(error)
        }
    }

    // MARK: - Set aside

    /// Move a vault this device can't open into `set-aside-<timestamp>/` (never
    /// deleting it or its key) and start onboarding.
    func setAsideAndStartNew() {
        guard case .cannotOpen(let reason) = state, reason.canSetAside else { return }
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.dateFormat = "yyyyMMdd-HHmmss"
        let target = directory.appendingPathComponent(
            "set-aside-\(formatter.string(from: Date()))", isDirectory: true)
        do {
            let fm = FileManager.default
            try fm.createDirectory(at: target, withIntermediateDirectories: true)
            for name in Self.vaultFiles {
                let source = directory.appendingPathComponent(name)
                if fm.fileExists(atPath: source.path) {
                    try fm.moveItem(at: source, to: target.appendingPathComponent(name))
                }
            }
            notice = nil
            state = .onboarding
        } catch {
            notice = Self.describe(error)
        }
    }

    // MARK: - Helpers

    /// iOS: keep the vault files unreadable while the device is locked. The
    /// vault is closed before then (relock on background).
    nonisolated private static func protect(_ directory: URL) {
        #if os(iOS)
        try? FileManager.default.setAttributes(
            [.protectionKey: FileProtectionType.complete], ofItemAtPath: directory.path)
        #endif
    }

    nonisolated static func describe(_ error: Error) -> String {
        if let keyError = error as? VaultKeyError { return keyError.message }
        if let fondError = error as? FondError {
            switch fondError {
            case .EncryptionUnavailable:
                return "This build can’t open encrypted libraries."
            default:
                return String(describing: fondError)
            }
        }
        return error.localizedDescription
    }
}
