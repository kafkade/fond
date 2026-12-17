import Foundation
import FondKit

/// Owns the encrypted vault's lifecycle on this device (R-01): first-run
/// creation, Face ID / Touch ID unlock, and relock.
///
/// - The database key lives only in the Keychain (`VaultKeyStore`) and, briefly,
///   in memory while the vault opens; Rust zeroizes its copy and this type wipes
///   its own buffer.
/// - Relock closes the vault: in-flight and queued calls are cancelled at once
///   and later calls fail; the handle finishes closing in the background, so
///   relock never waits on a stalled call.
/// - A restore or an export import (#184) builds a new library in a staging
///   folder with its own key, then switches it in through a crash-safe journal;
///   the replaced library is set aside, never deleted.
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
        /// Replacing the library with a restored one; nothing opens meanwhile.
        case switching
    }

    /// Where a replacement library comes from.
    enum ReplacementSource {
        /// An encrypted backup file and its passphrase.
        case snapshot(URL, passphrase: String)
        /// A fond export folder.
        case export(URL)
    }

    /// A replacement library built in staging, ready to switch in.
    struct StagedLibrary: Equatable {
        enum Contents: Equatable {
            case snapshot(SnapshotSummaryDto)
            case export(ExportImportReportDto)
        }

        let name: String
        let keyID: String
        let contents: Contents
    }

    enum ReplacementError: Error, Equatable {
        /// Another restore is being prepared.
        case busy
        /// Not enough free space for the restored library.
        case notEnoughSpace
        /// Relocked or cancelled while preparing.
        case cancelled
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
    /// Called on the main actor when another library replaces this one
    /// (restore or a fresh library), before `onLock`: anything tied to the
    /// old library, like a post-cook pantry offer, must not carry over.
    var onReplace: (() -> Void)?

    let directory: URL
    private let keyStore: VaultKeyStore
    private let opener: Opener
    /// Bumped by every lock, so an unlock that finishes after a lock is
    /// discarded and its vault closed.
    private var generation = 0
    /// Handles still closing after a relock; a switch waits for them.
    /// Keyed by identity; each entry holds its vault so the identifier can't
    /// be reused by a new handle while the entry exists.
    private var draining: [ObjectIdentifier: (vault: FondVault, closing: Task<Void, Never>)] = [:]
    /// Unlocks and creations whose vault hasn't been adopted or retired yet.
    /// A switch waits for these too, so no handle on the library survives it.
    private var openAttempts = 0
    /// The staged library being prepared, its vault while open, and its stop.
    private var preparing: String?
    private var stagedVault: FondVault?
    private var stagedCancel: ScanCancel?
    /// A prepared replacement awaiting the owner's confirmation.
    private(set) var staged: StagedLibrary?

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
        // Finish a library switch a crash interrupted, before anything opens.
        if FileManager.default.fileExists(atPath: directory.path) {
            if case .failed(let message) = recoverVaultSwitch(dir: directory.path) {
                state = .unavailable(
                    "A library restore was interrupted and couldn’t be finished. Nothing was deleted. (\(message))")
                return
            }
            if preparing == nil, staged == nil { removeAbandonedStaging() }
        }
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
        guard state == .onboarding, !vaultExists, preparing == nil, staged == nil else { return }
        state = .creating
        notice = nil
        let started = generation
        openAttempts += 1
        defer { openAttempts -= 1 }
        let directory = directory, store = keyStore, opener = opener
        let result = await Self.blocking { () -> Result<FondVault, Error> in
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
        }
        guard started == generation else {
            // Locked while creating: retire the late vault. Only a state this
            // creation still owns is updated; a newer unlock or a switch
            // keeps its own.
            if case .success(let vault) = result { retire(vault) }
            if state == .creating { state = vaultExists ? .locked : .onboarding }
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
        openAttempts += 1
        defer { openAttempts -= 1 }
        let directory = directory, store = keyStore, opener = opener
        let result = await Self.blocking { () -> Result<FondVault, Error> in
            do {
                var key = try store.readKey(id: keyID, reason: Self.unlockReason)
                defer { key.wipe() }
                return .success(try opener(directory, key))
            } catch {
                return .failure(error)
            }
        }

        guard started == generation else {
            // Locked while unlocking: never expose the late result.
            if case .success(let vault) = result { retire(vault) }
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
        // Refuse new and queued calls first, so ending the library session
        // never waits behind a stalled one.
        let closing = vault
        closing?.invalidate()
        if wasOpen { onLock?() }
        vault = nil
        syncOptIn = nil
        if let closing { retire(closing) }
        // Stop any restore being prepared; it cleans up after itself.
        stagedCancel?.cancel()
        if let stagedVault { retire(stagedVault) }
        stagedVault = nil
        if wasOpen { notice = nil }
    }

    /// Refuse new work on `vault` now and close it in the background.
    @discardableResult
    private func retire(_ vault: FondVault) -> Task<Void, Never> {
        vault.invalidate()
        let key = ObjectIdentifier(vault)
        if let entry = draining[key], entry.vault === vault { return entry.closing }
        let closing = Task { await Self.blocking { vault.close() } }
        draining[key] = (vault, closing)
        return closing
    }

    /// Wait until every open attempt has settled and every retired handle
    /// has closed. A task stays listed until it finishes, so concurrent
    /// waiters all see it.
    func drained() async {
        while openAttempts > 0 {
            try? await Task.sleep(for: .milliseconds(10))
        }
        while !draining.isEmpty {
            let pending = draining
            for entry in pending.values { await entry.closing.value }
            for (key, entry) in pending where draining[key]?.vault === entry.vault {
                draining[key] = nil
            }
        }
    }

    private func adopt(_ vault: FondVault) {
        self.vault = vault
        syncOptIn = try? vault.syncOptIn()
        state = .unlocked
        onUnlock?()
    }

    // MARK: - Sync choice

    /// Re-read the sync choice after enrollment changed it.
    func reloadSyncOptIn() {
        guard let vault else { return }
        syncOptIn = try? vault.syncOptIn()
    }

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

    // MARK: - Restore and import (#184)

    /// Build a replacement library in a new staging folder with its own key:
    /// restore a backup or import an export into it, close it, and keep it for
    /// `replaceLibrary`. The current library isn't touched. On failure or
    /// relock the staging folder and its key are removed.
    func prepareReplacement(from source: ReplacementSource) async throws -> StagedLibrary {
        guard state == .unlocked || state == .onboarding, preparing == nil else {
            throw ReplacementError.busy
        }
        if let staged { await discardStaged(staged) }
        let started = generation
        let name = "staging-\(Self.stamp())-\(UUID().uuidString.prefix(8).lowercased())"
        let keyID = UUID().uuidString.lowercased()
        let cancel = ScanCancel()
        preparing = name
        stagedCancel = cancel
        defer {
            preparing = nil
            stagedCancel = nil
        }
        let directory = directory, store = keyStore, opener = opener
        let stagingURL = directory.appendingPathComponent(name, isDirectory: true)
        var openedVault: FondVault?
        do {
            if case .snapshot(let url, _) = source {
                try Self.checkSpace(for: url, in: directory)
            }
            let opened = try await Self.blocking { () throws -> FondVault in
                // Every new folder's entry is durable before the key exists.
                try Self.createDurably(stagingURL)
                Self.protect(directory)
                Self.protect(stagingURL)
                // The key ID is durable before its Keychain item exists, so an
                // abandoned staging folder can always find and remove its key.
                try Self.writeDurably(Data(keyID.utf8), to: stagingURL.appendingPathComponent("key-id"))
                var key = try store.createKey(id: keyID)
                defer { key.wipe() }
                return try opener(stagingURL, key)
            }
            openedVault = opened
            guard started == generation else { throw ReplacementError.cancelled }
            stagedVault = opened
            let contents = try await Self.blocking { () throws -> StagedLibrary.Contents in
                switch source {
                case .snapshot(let url, let passphrase):
                    let access = FolderAccess(url)
                    return .snapshot(try FolderImportModel.coordinated(access) { url in
                        try opened.restoreSnapshot(path: url.path, passphrase: passphrase, cancel: cancel)
                    })
                case .export(let url):
                    let access = FolderAccess(url)
                    return .export(try FolderImportModel.coordinated(access) { url in
                        try opened.importOpenExport(folder: url.path, cancel: cancel)
                    })
                }
            }
            // Only this library's own handle must be closed; never wait on
            // anything else (an unlock may be waiting for Face ID).
            if stagedVault === opened { stagedVault = nil }
            await retire(opened).value
            guard started == generation, !cancel.isCancelled() else { throw ReplacementError.cancelled }
            let library = StagedLibrary(name: name, keyID: keyID, contents: contents)
            staged = library
            return library
        } catch {
            if stagedVault === openedVault { stagedVault = nil }
            if let openedVault { await retire(openedVault).value }
            Self.removeStaging(at: stagingURL, keyStore: store)
            if started != generation || cancel.isCancelled() { throw ReplacementError.cancelled }
            if case FondError.Cancelled = error { throw ReplacementError.cancelled }
            throw error
        }
    }

    /// Stop the replacement being prepared (the owner pressed Stop).
    func cancelPreparation() {
        stagedCancel?.cancel()
        if let open = stagedVault {
            stagedVault = nil
            retire(open)
        }
    }

    /// Forget a prepared replacement: remove its staging folder and key.
    func discardStaged(_ library: StagedLibrary) async {
        guard staged == library else { return }
        staged = nil
        // Its handle closed before it was offered.
        Self.removeStaging(at: directory.appendingPathComponent(library.name, isDirectory: true), keyStore: keyStore)
    }

    /// Switch the prepared library in: close everything, set the current
    /// library aside (kept with its key), and move the staged one into place
    /// through the crash-safe journal. Then the lock screen asks for Face ID.
    ///
    /// Only from `.unlocked` or `.onboarding`. `.switching` refuses new unlocks
    /// and creations, and the switch waits for any still settling (a relock
    /// can leave one running) before a file moves.
    func replaceLibrary(with library: StagedLibrary) async {
        guard staged == library, state == .unlocked || state == .onboarding else { return }
        // The switch owns the staged library from here: a late discard can't
        // remove it.
        staged = nil
        state = .switching
        generation += 1
        launchPrompt = false
        let wasOpen = vault != nil
        vault?.invalidate()
        onReplace?()
        if wasOpen { onLock?() }
        if let closing = vault { retire(closing) }
        vault = nil
        syncOptIn = nil
        notice = nil
        await drained()

        let oldKey = vaultExists ? keyID : nil
        let aside = "set-aside-\(Self.stamp())"
        let dir = directory.path
        let result = await Self.blocking { () -> Result<Void, Error> in
            Result {
                try beginVaultSwitch(
                    dir: dir, staging: library.name, aside: aside, newKeyId: library.keyID, oldKeyId: oldKey)
            }
        }
        // Finishes an interrupted switch, or cleans up one that never started.
        evaluate()
        if case .failure(let error) = result, state != .switching {
            notice = Self.describe(error)
        }
        if case .unavailable = state { return }
        if state == .switching { state = .locked }
    }

    /// Remove staging folders a crash or a quit left behind, with their keys.
    /// A key that the library or a set-aside library uses is never deleted.
    private func removeAbandonedStaging() {
        let fm = FileManager.default
        guard let entries = try? fm.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil) else { return }
        var inUse = Set<String>()
        if let id = Self.readKeyID(in: directory) { inUse.insert(id) }
        for url in entries where url.lastPathComponent.hasPrefix("set-aside-") {
            if let id = Self.readKeyID(in: url) { inUse.insert(id) }
        }
        for url in entries where url.lastPathComponent.hasPrefix("staging-") {
            Self.removeStaging(at: url, keyStore: keyStore, keeping: inUse)
        }
    }

    /// Delete a staging folder's key (if it names one), then the folder. A
    /// key that can't be deleted, or a key ID that can't be read, keeps the
    /// folder for a later attempt.
    nonisolated private static func removeStaging(
        at url: URL, keyStore: VaultKeyStore, keeping inUse: Set<String> = []
    ) {
        let marker = url.appendingPathComponent("key-id")
        if FileManager.default.fileExists(atPath: marker.path) {
            guard let id = readKeyID(in: url) else { return }
            if !inUse.contains(id) {
                do { try keyStore.deleteKey(id: id) } catch { return }
            }
        }
        try? FileManager.default.removeItem(at: url)
    }

    /// A restore needs room for the library and its write-ahead log.
    nonisolated static func checkSpace(for snapshot: URL, in directory: URL) throws {
        let access = FolderAccess(snapshot)
        let size = (try? access.url.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0
        var probe = directory
        while !FileManager.default.fileExists(atPath: probe.path), probe.pathComponents.count > 1 {
            probe.deleteLastPathComponent()
        }
        let values = try? probe.resourceValues(forKeys: [.volumeAvailableCapacityForImportantUsageKey])
        guard let available = values?.volumeAvailableCapacityForImportantUsage else { return }
        if Double(available) < Double(size) * 2.5 { throw ReplacementError.notEnoughSpace }
    }

    /// Write `data` to a new file and make it and its folder entry durable.
    nonisolated static func writeDurably(_ data: Data, to url: URL) throws {
        let fd = open(url.path, O_WRONLY | O_CREAT | O_EXCL, 0o600)
        guard fd >= 0 else { throw CocoaError(.fileWriteUnknown) }
        defer { close(fd) }
        let written = data.withUnsafeBytes { write(fd, $0.baseAddress, $0.count) }
        guard written == data.count, fullSync(fd) else { throw CocoaError(.fileWriteUnknown) }
        try syncDirectory(url.deletingLastPathComponent())
    }

    /// Create `url` and any missing ancestors, making each new entry durable
    /// in its parent.
    nonisolated static func createDurably(_ url: URL) throws {
        var missing: [URL] = []
        var probe = url
        while !FileManager.default.fileExists(atPath: probe.path), probe.pathComponents.count > 1 {
            missing.append(probe)
            probe.deleteLastPathComponent()
        }
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        for created in missing.reversed() {
            try syncDirectory(created.deletingLastPathComponent())
        }
    }

    /// Run blocking work (Keychain and Face ID, opening, restoring, closing,
    /// file moves) on a GCD thread, never on Swift's small cooperative pool:
    /// an unlock waiting for Face ID must not starve the rest of the app.
    nonisolated static func blocking<T: Sendable>(_ body: @escaping @Sendable () -> T) async -> T {
        await withCheckedContinuation { continuation in
            DispatchQueue.global(qos: .userInitiated).async { continuation.resume(returning: body()) }
        }
    }

    nonisolated static func blocking<T: Sendable>(_ body: @escaping @Sendable () throws -> T) async throws -> T {
        try await withCheckedThrowingContinuation { continuation in
            DispatchQueue.global(qos: .userInitiated).async {
                continuation.resume(with: Result { try body() })
            }
        }
    }

    /// Make a folder's entries durable.
    nonisolated static func syncDirectory(_ url: URL) throws {
        let dir = open(url.path, O_RDONLY)
        guard dir >= 0 else { throw CocoaError(.fileWriteUnknown) }
        defer { close(dir) }
        guard fullSync(dir) else { throw CocoaError(.fileWriteUnknown) }
    }

    nonisolated private static func fullSync(_ fd: Int32) -> Bool {
        fcntl(fd, F_FULLFSYNC) == 0 || fsync(fd) == 0
    }

    nonisolated private static func stamp() -> String {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.timeZone = TimeZone(identifier: "UTC")
        formatter.dateFormat = "yyyyMMdd-HHmmss"
        return formatter.string(from: Date())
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

    /// Capitalized, with a final period.
    nonisolated private static func sentence(_ text: String) -> String {
        guard let first = text.first else { return text }
        let body = first.uppercased() + text.dropFirst()
        return body.hasSuffix(".") ? body : body + "."
    }

    nonisolated static func describe(_ error: Error) -> String {
        if let keyError = error as? VaultKeyError { return keyError.message }
        if let replacement = error as? ReplacementError {
            switch replacement {
            case .busy: return "Another restore is being prepared."
            case .notEnoughSpace: return "There isn’t enough free space on this device to restore this backup."
            case .cancelled: return "The restore was stopped. Nothing was changed."
            }
        }
        if let fondError = error as? FondError {
            switch fondError {
            case .EncryptionUnavailable:
                return "This build can’t open encrypted libraries."
            case .InvalidArgument(let message):
                return sentence(message.replacingOccurrences(of: "crypto error: ", with: ""))
            case .TooLarge(let what, _):
                return sentence("\(what) is too large")
            case .Io(let message):
                return sentence(message)
            default:
                return String(describing: fondError)
            }
        }
        return error.localizedDescription
    }
}
