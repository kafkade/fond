import FondKit
import Security
import XCTest
@testable import Fond

/// In-memory stand-in for the Keychain. `readKey` can be made to fail or to
/// wait until released.
final class FakeKeyStore: VaultKeyStore, @unchecked Sendable {
    private let lock = NSLock()
    private var keys: [String: Data] = [:]
    var readError: VaultKeyError?
    var createError: VaultKeyError?
    var gate: DispatchSemaphore?
    private(set) var existsCalls = 0
    private(set) var reads = 0

    var allKeys: [String: Data] {
        get { lock.withLock { keys } }
        set { lock.withLock { keys = newValue } }
    }

    func keyExists(id: String) throws -> Bool {
        lock.withLock {
            existsCalls += 1
            return keys[id] != nil
        }
    }

    func createKey(id: String) throws -> Data {
        if let createError { throw createError }
        let fresh = Data((0..<vaultKeyLength).map { _ in UInt8.random(in: 0...255) })
        lock.withLock { keys[id] = fresh }
        return fresh
    }

    func readKey(id: String, reason: String) throws -> Data {
        lock.withLock { reads += 1 }
        gate?.wait()
        if let readError { throw readError }
        guard let key = lock.withLock({ keys[id] }) else { throw VaultKeyError.notFound }
        return key
    }

    func deleteKey(id: String) throws {
        lock.withLock { keys[id] = nil }
    }
}

@MainActor
final class VaultControllerTests: XCTestCase {
    private var directory: URL!
    private var store: FakeKeyStore!

    override func setUpWithError() throws {
        directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("fond-vault-\(UUID().uuidString)", isDirectory: true)
        store = FakeKeyStore()
    }

    override func tearDownWithError() throws {
        try? FileManager.default.removeItem(at: directory)
    }

    private func controller(opener: VaultController.Opener? = nil) -> VaultController {
        if let opener {
            return VaultController(directory: directory, keyStore: store, opener: opener)
        }
        return VaultController(directory: directory, keyStore: store)
    }

    private var vaultFile: URL { directory.appendingPathComponent("vault.db") }

    private var keyID: String {
        (try? String(contentsOf: directory.appendingPathComponent("key-id"), encoding: .utf8)) ?? ""
    }

    /// A created, then locked, vault.
    private func lockedVault() async throws -> VaultController {
        let c = controller()
        c.evaluate()
        await c.createVault()
        XCTAssertEqual(c.state, .unlocked)
        c.lock()
        XCTAssertEqual(c.state, .locked)
        return c
    }

    func testFreshInstallShowsOnboardingWithoutTouchingTheKeychain() {
        let c = controller()
        c.evaluate()
        XCTAssertEqual(c.state, .onboarding)
        XCTAssertEqual(store.existsCalls, 0)
    }

    func testCreatingStoresAKeyCreatesTheVaultAndAsksForTheSyncChoice() async throws {
        let c = controller()
        var unlocked = 0
        c.onUnlock = { unlocked += 1 }
        c.evaluate()
        await c.createVault()

        XCTAssertEqual(c.state, .unlocked)
        XCTAssertEqual(unlocked, 1)
        XCTAssertEqual(store.allKeys.count, 1)
        XCTAssertEqual(store.allKeys[keyID]?.count, vaultKeyLength)
        XCTAssertTrue(FileManager.default.fileExists(atPath: vaultFile.path))
        XCTAssertNil(c.syncOptIn)
        XCTAssertTrue(c.needsSyncChoice)
        XCTAssertEqual(try c.vault?.countRecipes(), 0)
        XCTAssertEqual(try c.vault?.isPopulated(), false)

        c.setSyncOptIn(true)
        XCTAssertFalse(c.needsSyncChoice)
        c.lock()
        await c.unlock()
        XCTAssertEqual(c.syncOptIn, true, "the choice is kept in the vault")
        XCTAssertFalse(c.needsSyncChoice)
    }

    func testLockClosesTheVaultAndLaterCallsFail() async throws {
        let c = controller()
        var locked = 0
        c.onLock = { locked += 1 }
        c.evaluate()
        await c.createVault()
        let vault = try XCTUnwrap(c.vault)

        c.lock()
        XCTAssertEqual(c.state, .locked)
        XCTAssertEqual(locked, 1)
        XCTAssertNil(c.vault)
        XCTAssertNil(c.syncOptIn)
        // Refused at once, closed in the background.
        XCTAssertThrowsError(try vault.countRecipes())
        await c.drained()
        XCTAssertFalse(vault.isOpen())
        XCTAssertThrowsError(try vault.countRecipes()) { error in
            guard case FondError.Closed = error else { return XCTFail("\(error)") }
        }
        c.lock()
        XCTAssertEqual(locked, 1, "locking twice is harmless")
    }

    func testUnlockOpensAndACancelledUnlockStaysLocked() async throws {
        let c = try await lockedVault()
        XCTAssertFalse(c.takeLaunchPrompt(), "no automatic prompt after a relock")

        store.readError = .cancelled
        await c.unlock()
        XCTAssertEqual(c.state, .locked)
        XCTAssertNil(c.vault)
        XCTAssertNotNil(c.notice)

        store.readError = nil
        await c.unlock()
        XCTAssertEqual(c.state, .unlocked)
        XCTAssertNil(c.notice)
        XCTAssertEqual(try c.vault?.countRecipes(), 0)
    }

    func testRelaunchWithAVaultPromptsOnceAtLaunch() async throws {
        _ = try await lockedVault()
        let relaunched = controller()
        relaunched.evaluate()
        XCTAssertEqual(relaunched.state, .locked)
        XCTAssertTrue(relaunched.takeLaunchPrompt())
        XCTAssertFalse(relaunched.takeLaunchPrompt())
    }

    func testAMissingKeyNeverOverwritesTheVaultAndCanBeSetAside() async throws {
        _ = try await lockedVault()
        let original = try Data(contentsOf: vaultFile)
        store.allKeys = [:] // e.g. a device restored from backup

        let c = controller()
        c.evaluate()
        XCTAssertEqual(c.state, .cannotOpen(.keyMissing))
        XCTAssertEqual(try Data(contentsOf: vaultFile), original)

        c.setAsideAndStartNew()
        XCTAssertEqual(c.state, .onboarding)
        XCTAssertFalse(FileManager.default.fileExists(atPath: vaultFile.path))
        let setAside = try FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil)
            .filter { $0.lastPathComponent.hasPrefix("set-aside-") }
        XCTAssertEqual(setAside.count, 1)
        XCTAssertEqual(try Data(contentsOf: setAside[0].appendingPathComponent("vault.db")), original)

        await c.createVault()
        XCTAssertEqual(c.state, .unlocked, "a new library starts after setting the old one aside")
    }

    func testSettingAsideNeverDeletesTheOldKey() async throws {
        // A build that can't see the Keychain reports the key as missing even
        // though it exists. Setting aside and starting new must leave it intact.
        _ = try await lockedVault()
        let oldID = keyID
        let oldKey = try XCTUnwrap(store.allKeys[oldID])
        let hidden = store.allKeys
        store.allKeys = [:]

        let c = controller()
        c.evaluate()
        XCTAssertEqual(c.state, .cannotOpen(.keyMissing))
        c.setAsideAndStartNew()
        store.allKeys = hidden // the Keychain becomes visible again
        await c.createVault()

        XCTAssertEqual(c.state, .unlocked)
        XCTAssertNotEqual(keyID, oldID)
        XCTAssertEqual(store.allKeys[oldID], oldKey, "the set-aside vault's key survives")
        XCTAssertEqual(store.allKeys.count, 2)
    }

    func testAWrongKeyIsReportedAndChangesNothing() async throws {
        let c = try await lockedVault()
        let original = try Data(contentsOf: vaultFile)
        store.allKeys[keyID] = Data(repeating: 9, count: vaultKeyLength)

        await c.unlock()
        XCTAssertEqual(c.state, .cannotOpen(.wrongKey))
        XCTAssertNil(c.vault)
        XCTAssertEqual(try Data(contentsOf: vaultFile), original)
    }

    func testAKeyLeftFromAnEarlierInstallIsLeftAlone() async throws {
        let stale = Data(repeating: 1, count: vaultKeyLength)
        store.allKeys = ["earlier": stale]
        let c = controller()
        c.evaluate()
        XCTAssertEqual(c.state, .onboarding, "no vault file means a fresh install")
        await c.createVault()
        XCTAssertEqual(c.state, .unlocked)
        XCTAssertEqual(store.allKeys["earlier"], stale)
        XCTAssertNotNil(store.allKeys[keyID])
    }

    func testAVaultWithoutItsKeyIDCannotBeOpened() async throws {
        _ = try await lockedVault()
        try FileManager.default.removeItem(at: directory.appendingPathComponent("key-id"))
        let c = controller()
        c.evaluate()
        XCTAssertEqual(c.state, .cannotOpen(.keyMissing))
    }

    func testAFailedCreationRemovesOnlyWhatItCreated() async throws {
        struct Boom: Error {}
        let c = controller(opener: { dir, key in
            try FondVault.open(dataDir: dir.path, key: key).close()
            throw Boom()
        })
        c.evaluate()
        await c.createVault()
        XCTAssertEqual(c.state, .onboarding)
        XCTAssertNotNil(c.notice)
        XCTAssertTrue(store.allKeys.isEmpty)
        XCTAssertFalse(FileManager.default.fileExists(atPath: vaultFile.path))
        XCTAssertFalse(FileManager.default.fileExists(atPath: directory.appendingPathComponent("key-id").path))

        store.createError = .ownerAuthenticationUnavailable
        await c.createVault()
        XCTAssertEqual(c.state, .onboarding)
        XCTAssertEqual(c.notice, VaultKeyError.ownerAuthenticationUnavailable.message)
        XCTAssertFalse(FileManager.default.fileExists(atPath: vaultFile.path))
    }

    func testLockingDuringUnlockDiscardsTheLateResult() async throws {
        let c = try await lockedVault()
        let opened = OpenedVaults()
        let racing = controller(opener: { dir, key in
            let vault = try FondVault.open(dataDir: dir.path, key: key)
            opened.append(vault)
            return vault
        })
        racing.evaluate()
        _ = c
        let gate = DispatchSemaphore(value: 0)
        store.gate = gate

        let unlocking = Task { await racing.unlock() }
        while racing.state != .unlocking { await Task.yield() }
        racing.lock()
        XCTAssertEqual(racing.state, .locked)
        gate.signal()
        await unlocking.value

        XCTAssertEqual(racing.state, .locked)
        XCTAssertNil(racing.vault)
        XCTAssertEqual(opened.all.count, 1)
        await racing.drained()
        XCTAssertFalse(opened.all[0].isOpen(), "the late vault is closed")
    }

    func testTheKeyItemIsDeviceOnlyAndBiometricProtected() throws {
        let identity = VaultKeyItem.identity(id: "abc")
        XCTAssertEqual(identity[kSecAttrAccount as String] as? String, "vault-abc")
        XCTAssertEqual(identity[kSecClass as String] as? String, kSecClassGenericPassword as String)
        XCTAssertEqual(identity[kSecAttrSynchronizable as String] as? Bool, false)
        XCTAssertEqual(identity[kSecUseDataProtectionKeychain as String] as? Bool, true)
        XCTAssertEqual(VaultKeyItem.accessibility as String, kSecAttrAccessibleWhenUnlockedThisDeviceOnly as String)
        XCTAssertEqual(VaultKeyItem.accessFlags, .userPresence)

        let key = Data(repeating: 4, count: vaultKeyLength)
        let add = try VaultKeyItem.addAttributes(id: "abc", key: key)
        XCTAssertEqual(add[kSecValueData as String] as? Data, key)
        XCTAssertNotNil(add[kSecAttrAccessControl as String])
        XCTAssertNil(add[kSecAttrAccessible as String], "accessibility is carried by the access control")
        XCTAssertEqual(add[kSecAttrSynchronizable as String] as? Bool, false)
    }

    func testKeychainErrorsMapWithoutAFallback() {
        XCTAssertEqual(KeychainVaultKeyStore.map(errSecUserCanceled), .cancelled)
        XCTAssertEqual(KeychainVaultKeyStore.map(errSecItemNotFound), .notFound)
        XCTAssertEqual(KeychainVaultKeyStore.map(errSecAuthFailed), .authenticationFailed)
        XCTAssertEqual(KeychainVaultKeyStore.map(errSecMissingEntitlement), .keychainUnavailable(errSecMissingEntitlement))
    }

    // MARK: - Restore and replace (#184)

    private static let passphrase = "a long kitchen passphrase"

    /// An encrypted backup of a separate library holding `titles`.
    private func backup(of titles: [String]) throws -> URL {
        let source = FileManager.default.temporaryDirectory
            .appendingPathComponent("fond-source-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: source, withIntermediateDirectories: true)
        addTeardownBlock { try? FileManager.default.removeItem(at: source) }
        let vault = try FondVault.open(dataDir: source.path, key: Data(repeating: 3, count: vaultKeyLength))
        for title in titles {
            _ = try vault.createRecipe(text: "---\ntitle: \(title)\n---\nCook @rice{1%cup}.\n", slug: nil)
        }
        let file = source.appendingPathComponent("library.fondbackup")
        _ = try vault.writeSnapshot(path: file.path, passphrase: Self.passphrase, cancel: ScanCancel())
        vault.close()
        return file
    }

    private func entries(_ prefix: String) -> [URL] {
        ((try? FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil)) ?? [])
            .filter { $0.lastPathComponent.hasPrefix(prefix) }
    }

    func testRestoringFromOnboardingSwitchesInTheBackupAndSkipsTheSyncChoice() async throws {
        let file = try backup(of: ["Adobo", "Bread"])
        let c = controller()
        c.evaluate()
        XCTAssertEqual(c.state, .onboarding)

        let staged = try await c.prepareReplacement(from: .snapshot(file, passphrase: Self.passphrase))
        guard case .snapshot(let summary) = staged.contents else { return XCTFail("\(staged)") }
        XCTAssertEqual(summary.recipes, 2)
        XCTAssertEqual(c.state, .onboarding, "nothing switches before the owner confirms")
        XCTAssertFalse(FileManager.default.fileExists(atPath: vaultFile.path))
        XCTAssertEqual(entries("staging-").count, 1)

        await c.replaceLibrary(with: staged)
        XCTAssertEqual(c.state, .locked)
        XCTAssertTrue(c.takeLaunchPrompt(), "the lock screen asks for Face ID")
        XCTAssertEqual(keyID, staged.keyID)
        XCTAssertTrue(entries("staging-").isEmpty)
        XCTAssertTrue(entries("set-aside-").isEmpty, "nothing to set aside")

        await c.unlock()
        XCTAssertEqual(c.state, .unlocked)
        XCTAssertEqual(try c.vault?.countRecipes(), 2)
        XCTAssertEqual(c.syncOptIn, false, "a restored library isn't connected to sync")
        XCTAssertFalse(c.needsSyncChoice)
    }

    func testReplacingSetsTheCurrentLibraryAsideWithItsKey() async throws {
        let file = try backup(of: ["Adobo"])
        let c = controller()
        c.evaluate()
        await c.createVault()
        _ = try c.vault?.createRecipe(text: "---\ntitle: Mine\n---\nStir.\n", slug: nil)
        let oldID = keyID
        let oldKey = try XCTUnwrap(store.allKeys[oldID])

        let staged = try await c.prepareReplacement(from: .snapshot(file, passphrase: Self.passphrase))
        XCTAssertEqual(c.state, .unlocked)
        XCTAssertEqual(try c.vault?.countRecipes(), 1, "the current library stays open until the switch")

        var locks = 0
        c.onLock = { locks += 1 }
        await c.replaceLibrary(with: staged)
        XCTAssertEqual(locks, 1)
        XCTAssertEqual(c.state, .locked)
        XCTAssertNil(c.vault)

        let aside = try XCTUnwrap(entries("set-aside-").first)
        let asideKey = try String(contentsOf: aside.appendingPathComponent("key-id"), encoding: .utf8)
        XCTAssertEqual(asideKey.trimmingCharacters(in: .whitespacesAndNewlines), oldID)
        XCTAssertTrue(FileManager.default.fileExists(atPath: aside.appendingPathComponent("vault.db").path))
        XCTAssertEqual(store.allKeys[oldID], oldKey, "the set-aside library keeps its key")
        XCTAssertEqual(store.allKeys.count, 2)

        await c.unlock()
        XCTAssertEqual(try c.vault?.countRecipes(), 1)
        let titles = try c.vault?.listRecipes(tag: nil).map(\.title)
        XCTAssertEqual(titles, ["Adobo"])
    }

    func testAWrongPassphraseLeavesNoStagingAndNoKey() async throws {
        let file = try backup(of: ["Adobo"])
        let c = controller()
        c.evaluate()
        await c.createVault()
        let keys = store.allKeys

        do {
            _ = try await c.prepareReplacement(from: .snapshot(file, passphrase: "not the right passphrase"))
            XCTFail("a wrong passphrase must fail")
        } catch {
            XCTAssertFalse(VaultController.describe(error).isEmpty)
        }
        XCTAssertTrue(entries("staging-").isEmpty)
        XCTAssertEqual(store.allKeys, keys)
        XCTAssertNil(c.staged)
        XCTAssertEqual(c.state, .unlocked)
        XCTAssertEqual(try c.vault?.countRecipes(), 0)
    }

    func testRelockWhilePreparingStopsAndCleansUp() async throws {
        let file = try backup(of: ["Adobo"])
        let gate = DispatchSemaphore(value: 0)
        let stalled = OpenedVaults()
        let c = controller(opener: { dir, key in
            let vault = try FondVault.open(dataDir: dir.path, key: key)
            if dir.lastPathComponent.hasPrefix("staging-") {
                stalled.append(vault)
                gate.wait()
            }
            return vault
        })
        c.evaluate()
        await c.createVault()
        let keys = store.allKeys

        let preparing = Task { try await c.prepareReplacement(from: .snapshot(file, passphrase: Self.passphrase)) }
        while stalled.all.isEmpty { await Task.yield() }
        c.lock()
        XCTAssertEqual(c.state, .locked, "relock never waits for the staged work")
        gate.signal()
        do {
            _ = try await preparing.value
            XCTFail("a relock must stop the restore")
        } catch {
            XCTAssertEqual(error as? VaultController.ReplacementError, .cancelled)
        }
        await c.drained()
        XCTAssertTrue(entries("staging-").isEmpty)
        XCTAssertEqual(store.allKeys, keys)
        XCTAssertFalse(stalled.all[0].isOpen())
    }

    func testCancellingAPreparedReplacementRemovesIt() async throws {
        let file = try backup(of: ["Adobo"])
        let c = controller()
        c.evaluate()
        let staged = try await c.prepareReplacement(from: .snapshot(file, passphrase: Self.passphrase))
        XCTAssertNotNil(store.allKeys[staged.keyID])
        await c.discardStaged(staged)
        XCTAssertTrue(entries("staging-").isEmpty)
        XCTAssertNil(store.allKeys[staged.keyID])
        XCTAssertNil(c.staged)
        await c.replaceLibrary(with: staged)
        XCTAssertEqual(c.state, .onboarding, "a discarded library never switches in")
    }

    func testStagingLeftByACrashIsRemovedWithItsKeyAtLaunch() async throws {
        _ = try await lockedVault()
        let leftover = directory.appendingPathComponent("staging-20260101-000000-abcdef12", isDirectory: true)
        try FileManager.default.createDirectory(at: leftover, withIntermediateDirectories: true)
        let id = UUID().uuidString.lowercased()
        try Data(id.utf8).write(to: leftover.appendingPathComponent("key-id"))
        store.allKeys[id] = Data(repeating: 5, count: vaultKeyLength)
        let liveKey = keyID

        let relaunched = controller()
        relaunched.evaluate()
        XCTAssertEqual(relaunched.state, .locked)
        XCTAssertFalse(FileManager.default.fileExists(atPath: leftover.path))
        XCTAssertNil(store.allKeys[id])
        XCTAssertNotNil(store.allKeys[liveKey], "the library's own key is untouched")
    }

    func testASwitchWaitsForAnUnlockARelockLeftRunning() async throws {
        let file = try backup(of: ["Adobo"])
        _ = try await lockedVault()
        let firstGate = DispatchSemaphore(value: 0)
        let calls = OpenedVaults()
        let counter = NSLock()
        var count = 0
        let c = controller(opener: { dir, key in
            let n = counter.withLock { count += 1; return count }
            if n == 1 { firstGate.wait() }
            let vault = try FondVault.open(dataDir: dir.path, key: key)
            calls.append(vault)
            return vault
        })
        c.evaluate()
        let first = Task { await c.unlock() }
        while c.state != .unlocking { await Task.yield() }
        c.lock()
        await c.unlock()
        XCTAssertEqual(c.state, .unlocked, "a second unlock succeeds while the first is stuck")

        let staged = try await c.prepareReplacement(from: .snapshot(file, passphrase: Self.passphrase))
        let replacing = Task { await c.replaceLibrary(with: staged) }
        try await Task.sleep(for: .milliseconds(150))
        XCTAssertEqual(c.state, .switching)
        XCTAssertTrue(entries("set-aside-").isEmpty, "nothing moves while an open is settling")

        firstGate.signal()
        await first.value
        await replacing.value
        XCTAssertEqual(c.state, .locked)
        XCTAssertEqual(keyID, staged.keyID)
        XCTAssertEqual(entries("set-aside-").count, 1)
        XCTAssertTrue(calls.all.allSatisfy { !$0.isOpen() }, "every handle closed before the switch")
    }

    func testAStaleCreateNeverReopensTheGateDuringASwitch() async throws {
        let file = try backup(of: ["Adobo"])
        let createGate = DispatchSemaphore(value: 0)
        let counter = NSLock()
        var count = 0
        let c = controller(opener: { dir, key in
            let vault = try FondVault.open(dataDir: dir.path, key: key)
            // The first open (the creation) stalls after making the vault.
            if counter.withLock({ count += 1; return count }) == 1 { createGate.wait() }
            return vault
        })
        c.evaluate()
        let creating = Task { await c.createVault() }
        // The creation's vault is fully made (it stalls after opening).
        while counter.withLock({ count }) < 1 { await Task.yield() }
        c.lock()
        XCTAssertEqual(c.state, .locked)
        await c.unlock()
        XCTAssertEqual(c.state, .unlocked)

        let staged = try await c.prepareReplacement(from: .snapshot(file, passphrase: Self.passphrase))
        let replacing = Task { await c.replaceLibrary(with: staged) }
        while c.state != .switching { await Task.yield() }
        createGate.signal()
        await creating.value
        XCTAssertEqual(c.state, .switching, "a stale creation leaves the switch's state alone")
        await replacing.value
        XCTAssertEqual(c.state, .locked)
        XCTAssertEqual(keyID, staged.keyID)
    }

    func testALateDiscardNeverRemovesALibraryBeingSwitchedIn() async throws {
        let file = try backup(of: ["Adobo"])
        let c = controller()
        c.evaluate()
        let staged = try await c.prepareReplacement(from: .snapshot(file, passphrase: Self.passphrase))
        let replacing = Task { await c.replaceLibrary(with: staged) }
        while c.state != .switching { await Task.yield() }
        await c.discardStaged(staged)
        await replacing.value
        XCTAssertEqual(c.state, .locked)
        XCTAssertEqual(keyID, staged.keyID)
        XCTAssertNotNil(store.allKeys[staged.keyID], "the switched-in library keeps its key")
    }

    /// A cook finished on this library, with a pantry offer open and both
    /// items selected with a typed quantity (#189, SC-008). Returns their IDs.
    private func finishedCookWithAnOffer(
        _ c: VaultController, library: LibraryModel, cook: CookSessionModel
    ) async throws -> [String] {
        let vault = try XCTUnwrap(c.vault)
        let recipe = try vault.createRecipe(
            text: "---\ntitle: Rice\n---\nRinse @rice{1%cup} and add @salt{}.\n", slug: nil)
        var ids: [String] = []
        for (name, qty) in [("Rice", "2"), ("Salt", "1")] {
            let id = try vault.pantryAdd(name: name).id
            _ = try vault.pantryEdit(id: id, edit: PantryEditDto(
                name: nil, qty: .set(text: qty), unit: .set(text: "kg"), par: .keep, expiry: .keep))
            ids.append(id)
        }
        library.attach(vault)
        c.onLock = { [weak library, weak cook] in
            library?.detach()
            cook?.dropPlanForLock()
        }
        c.onReplace = { [weak cook] in cook?.libraryReplaced() }
        try await waitFor("the library") {
            if case .failed = library.phase { return true }
            return library.phase == .ready
        }
        guard library.phase == .ready else {
            XCTFail("the library failed to load: \(library.phase)")
            throw CancellationError()
        }
        // The recipe was written before any check, so the unlock's projection
        // refresh runs; its reload would make the cook plan read again.
        try await waitFor("the projection check") { library.lastProjectionRefresh != nil }
        cook.begin(recipeID: recipe, scale: nil, smart: false, scene: nil)
        await cook.load(using: library)
        cook.start(in: library)
        await cook.load(using: library)
        cook.next()
        await cook.preparePantryOffer(using: library)
        for (id, left) in zip(ids, ["1", "0.5"]) {
            cook.togglePantryItem(id)
            cook.setPantryLeft(id, left)
        }
        guard cook.pantryOffer?.items.map(\.selected) == [true, true] else {
            XCTFail("the offer wasn't built: \(String(describing: cook.pantryOffer))")
            throw CancellationError()
        }
        return ids
    }

    /// Wait for `condition` on the main actor, or fail instead of hanging.
    private func waitFor(_ what: String, _ condition: () -> Bool) async throws {
        let deadline = Date().addingTimeInterval(10)
        while !condition() {
            guard Date() < deadline else {
                XCTFail("timed out waiting for \(what)")
                throw CancellationError()
            }
            await Task.yield()
        }
    }

    /// Hold the library session's write lock until released, so a pantry
    /// update is queued behind it.
    private func holdWrites(_ session: LibrarySession) -> DispatchSemaphore {
        let held = DispatchSemaphore(value: 0)
        let release = DispatchSemaphore(value: 0)
        DispatchQueue.global().async {
            _ = try? session.admit {
                held.signal()
                release.wait()
            }
        }
        held.wait()
        return release
    }

    private func pantry(_ vault: FondVault?, _ ids: [String]) throws -> [(Bool, String?)] {
        let items = try XCTUnwrap(vault).pantryItems(includeDeleted: false)
        return try ids.map { id in
            let item = try XCTUnwrap(items.first { $0.id == id })
            return (item.present, item.qty)
        }
    }

    func testRelockDuringAPantryUpdateWritesNothingAndDropsTheOffer() async throws {
        let c = controller()
        c.evaluate()
        await c.createVault()
        let library = LibraryModel(samplesURL: nil)
        let cook = CookSessionModel()
        let ids = try await finishedCookWithAnOffer(c, library: library, cook: cook)

        let release = holdWrites(try XCTUnwrap(library.currentSession))
        defer { release.signal() }
        let applying = Task { await cook.applyPantryOffer(using: library) }
        try await waitFor("the update to start") { cook.applyingPantry }
        c.lock()
        release.signal()
        await applying.value
        await c.drained()
        XCTAssertNil(cook.pantryOffer, "the offer is gone with the session")
        XCTAssertNil(cook.pantryApplied)

        await c.unlock()
        let after = try pantry(c.vault, ids)
        XCTAssertEqual(after.map(\.0), [true, true], "neither item changed")
        XCTAssertEqual(after.map(\.1), ["2", "1"])
    }

    func testAPantryUpdateThatFinishesBeforeRelockChangesBothItems() async throws {
        let c = controller()
        c.evaluate()
        await c.createVault()
        let library = LibraryModel(samplesURL: nil)
        let cook = CookSessionModel()
        let ids = try await finishedCookWithAnOffer(c, library: library, cook: cook)
        await cook.applyPantryOffer(using: library)
        c.lock()
        await c.drained()
        await c.unlock()
        let after = try pantry(c.vault, ids)
        XCTAssertEqual(after.map(\.0), [false, false])
        XCTAssertEqual(after.map(\.1), ["1", "0.5"], "one change, both items")
    }

    func testRestoreDuringAPantryUpdateLeavesTheRestoredLibraryUntouched() async throws {
        let c = controller()
        c.evaluate()
        await c.createVault()
        let library = LibraryModel(samplesURL: nil)
        let cook = CookSessionModel()
        let ids = try await finishedCookWithAnOffer(c, library: library, cook: cook)
        // A backup of this same library: the same recipe, revision, and pantry IDs.
        let backupDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("fond-same-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: backupDir, withIntermediateDirectories: true)
        addTeardownBlock { try? FileManager.default.removeItem(at: backupDir) }
        let file = backupDir.appendingPathComponent("library.fondbackup")
        _ = try XCTUnwrap(c.vault).writeSnapshot(path: file.path, passphrase: Self.passphrase, cancel: ScanCancel())
        let staged = try await c.prepareReplacement(from: .snapshot(file, passphrase: Self.passphrase))

        let release = holdWrites(try XCTUnwrap(library.currentSession))
        defer { release.signal() }
        let applying = Task { await cook.applyPantryOffer(using: library) }
        try await waitFor("the update to start") { cook.applyingPantry }
        let replacing = Task { await c.replaceLibrary(with: staged) }
        try await waitFor("the switch") { c.state == .switching }
        release.signal()
        await applying.value
        await replacing.value
        XCTAssertNil(cook.pantryOffer, "an open offer never reaches the restored library")

        await c.unlock()
        let after = try pantry(c.vault, ids)
        XCTAssertEqual(after.map(\.0), [true, true], "the restored pantry is untouched")
        XCTAssertEqual(after.map(\.1), ["2", "1"])

        // The cook goes on in the restored library, but its offer never comes back.
        library.attach(try XCTUnwrap(c.vault))
        try await waitFor("the library") {
            if case .failed = library.phase { return true }
            return library.phase == .ready
        }
        guard library.phase == .ready else {
            XCTFail("the library failed to load: \(library.phase)")
            throw CancellationError()
        }
        await cook.load(using: library)
        await cook.preparePantryOffer(using: library)
        XCTAssertNil(cook.pantryOffer)
    }

    // MARK: - Groceries (#190, SC-009)

    /// A cart with Milk, which is out in the pantry, and the open restock
    /// offer with it selected.
    private func groceryOffer(_ c: VaultController, library: LibraryModel) async throws -> GroceryClearFlow {
        let vault = try XCTUnwrap(c.vault)
        let milk = try vault.pantryAdd(name: "Milk").id
        _ = try vault.pantrySetPresent(id: milk, present: false)
        let item = try vault.groceryAdd(item: GroceryNewDto(name: "Milk", qty: nil, unit: nil))
        _ = try vault.grocerySetChecked(ids: [item], checked: true)
        library.attach(vault)
        try await waitFor("the list") { library.groceries.list.inCart.count == 1 }
        let flow = GroceryClearFlow()
        await flow.start(library.groceries, in: library.currentSession)
        XCTAssertEqual(flow.candidates.map(\.pantryId), [milk])
        flow.toggle(milk)
        return flow
    }

    private func groceryState(_ vault: FondVault?) throws -> (cart: Int, milkInStock: Bool) {
        let vault = try XCTUnwrap(vault)
        return (try vault.groceryList().inCart.count,
                try XCTUnwrap(vault.pantryItems(includeDeleted: false).first).present)
    }

    func testRelockDuringAGroceryClearWritesNothingAndDropsTheOffer() async throws {
        let c = controller()
        c.evaluate()
        await c.createVault()
        let library = LibraryModel(samplesURL: nil)
        c.onLock = { library.detach() }
        let flow = try await groceryOffer(c, library: library)
        // A review sheet is open too.
        let soup = try XCTUnwrap(c.vault).createRecipe(text: "---\ntitle: Soup\n---\nBoil @leeks{2}.\n", slug: nil)
        let review = GroceryReviewModel(
            library: library, recipeID: soup, revision: try XCTUnwrap(c.vault?.getRecipe(id: soup)).displayedRev,
            scale: nil, rules: false)
        await review.load()
        XCTAssertEqual(review.selected.count, 1)
        let release = holdWrites(try XCTUnwrap(library.currentSession))
        defer { release.signal() }
        let clearing = Task { await flow.confirm() }
        try await waitFor("the clear to start") { flow.working }
        c.lock()
        release.signal()
        await clearing.value
        await c.drained()
        XCTAssertNil(flow.offer)
        XCTAssertTrue(library.groceries.isEmpty)

        await c.unlock()
        // The sheet going away late must not clear the next unlock's list.
        library.attach(try XCTUnwrap(c.vault))
        await flow.dismissed()
        let added = await review.add()
        XCTAssertNil(added)
        XCTAssertTrue(try XCTUnwrap(c.vault).groceryList().toBuy.isEmpty)
        let after = try groceryState(c.vault)
        XCTAssertEqual(after.cart, 1)
        XCTAssertFalse(after.milkInStock)
    }

    func testRestoreDuringAGroceryClearLeavesTheRestoredLibraryUntouched() async throws {
        let c = controller()
        c.evaluate()
        await c.createVault()
        let library = LibraryModel(samplesURL: nil)
        c.onLock = { library.detach() }
        let flow = try await groceryOffer(c, library: library)
        let backupDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("fond-grocery-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: backupDir, withIntermediateDirectories: true)
        addTeardownBlock { try? FileManager.default.removeItem(at: backupDir) }
        let file = backupDir.appendingPathComponent("library.fondbackup")
        _ = try XCTUnwrap(c.vault).writeSnapshot(path: file.path, passphrase: Self.passphrase, cancel: ScanCancel())
        let staged = try await c.prepareReplacement(from: .snapshot(file, passphrase: Self.passphrase))

        let release = holdWrites(try XCTUnwrap(library.currentSession))
        defer { release.signal() }
        let clearing = Task { await flow.confirm() }
        try await waitFor("the clear to start") { flow.working }
        let replacing = Task { await c.replaceLibrary(with: staged) }
        try await waitFor("the switch") { c.state == .switching }
        release.signal()
        await clearing.value
        await replacing.value
        XCTAssertNil(flow.offer)

        await c.unlock()
        let after = try groceryState(c.vault)
        XCTAssertEqual(after.cart, 1)
        XCTAssertFalse(after.milkInStock)
    }

    // MARK: - Meal plan (#191, FR-020, SC-010)

    /// A meal planned today, the library attached, and the week's review open.
    private func planReview(_ c: VaultController, library: LibraryModel) async throws -> PlanReviewModel {
        let vault = try XCTUnwrap(c.vault)
        let soup = try vault.createRecipe(text: "---\ntitle: Soup\n---\nBoil @leeks{2} and @stock{1%l}.\n", slug: nil)
        let today = CalendarDay.today()
        _ = try vault.planAdd(recipe: soup, date: today, meal: .dinner)
        library.attach(vault)
        try await waitFor("the library") { library.phase == .ready }
        let review = PlanReviewModel(library: library, from: today, to: today, dates: [:], today: today)
        await review.load()
        XCTAssertEqual(review.selected.count, 2)
        return review
    }

    func testRelockDuringAddToGroceriesFromThePlanWritesNothing() async throws {
        let c = controller()
        c.evaluate()
        await c.createVault()
        let library = LibraryModel(samplesURL: nil)
        c.onLock = { library.detach() }
        let review = try await planReview(c, library: library)
        let release = holdWrites(try XCTUnwrap(library.currentSession))
        defer { release.signal() }
        let adding = Task { await review.add() }
        try await waitFor("the add to start") { review.adding }
        c.lock()
        release.signal()
        let added = await adding.value
        XCTAssertNil(added)
        await c.drained()

        await c.unlock()
        library.attach(try XCTUnwrap(c.vault))
        // The review left open from before the relock writes nothing now.
        let late = await review.add()
        XCTAssertNil(late)
        XCTAssertTrue(try XCTUnwrap(c.vault).groceryList().toBuy.isEmpty)
    }

    func testRestoreDuringAddToGroceriesFromThePlanLeavesTheRestoredLibraryUntouched() async throws {
        let c = controller()
        c.evaluate()
        await c.createVault()
        let library = LibraryModel(samplesURL: nil)
        c.onLock = { library.detach() }
        let review = try await planReview(c, library: library)
        let backupDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("fond-plan-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: backupDir, withIntermediateDirectories: true)
        addTeardownBlock { try? FileManager.default.removeItem(at: backupDir) }
        let file = backupDir.appendingPathComponent("library.fondbackup")
        _ = try XCTUnwrap(c.vault).writeSnapshot(path: file.path, passphrase: Self.passphrase, cancel: ScanCancel())
        let staged = try await c.prepareReplacement(from: .snapshot(file, passphrase: Self.passphrase))

        let release = holdWrites(try XCTUnwrap(library.currentSession))
        defer { release.signal() }
        let adding = Task { await review.add() }
        try await waitFor("the add to start") { review.adding }
        let replacing = Task { await c.replaceLibrary(with: staged) }
        try await waitFor("the switch") { c.state == .switching }
        release.signal()
        let added = await adding.value
        await replacing.value
        XCTAssertNil(added)

        await c.unlock()
        let vault = try XCTUnwrap(c.vault)
        XCTAssertTrue(try vault.groceryList().toBuy.isEmpty)
        let planned = try vault.planWeek(day: CalendarDay.today(), firstWeekday: 1).days.reduce(0) { $0 + $1.entryCount }
        XCTAssertEqual(planned, 1, "the restored plan is the one backed up")
    }

    func testEndingASessionNeverWaitsForAWriteInProgress() throws {
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let vault = try FondVault.open(dataDir: directory.path, key: Data(repeating: 6, count: vaultKeyLength))
        defer { vault.close() }
        let session = LibrarySession(vault: vault)
        let started = DispatchSemaphore(value: 0)
        let release = DispatchSemaphore(value: 0)
        DispatchQueue.global().async {
            _ = try? session.admit {
                started.signal()
                release.wait()
            }
        }
        started.wait()
        let clock = ContinuousClock()
        let elapsed = clock.measure { session.invalidate() }
        XCTAssertLessThan(elapsed, .milliseconds(200))
        XCTAssertFalse(session.isValid)
        release.signal()
        XCTAssertNil(try session.admit { 1 }, "no write starts after the session ends")
    }

    func testDurableCreationMakesEveryMissingFolder() throws {
        let nested = directory.appendingPathComponent("a/b/staging-x", isDirectory: true)
        try VaultController.createDurably(nested)
        var isDirectory: ObjCBool = false
        XCTAssertTrue(FileManager.default.fileExists(atPath: nested.path, isDirectory: &isDirectory))
        XCTAssertTrue(isDirectory.boolValue)
        try VaultController.createDurably(nested)
    }

    func testPassphraseRulesCountCharactersLikeTheBackupFormat() {
        XCTAssertFalse(PassphraseRules.isAcceptable("short"))
        XCTAssertTrue(PassphraseRules.isAcceptable("twelve chars"))
        // "é" typed as e + combining accent is one character after NFC.
        XCTAssertEqual(PassphraseRules.length("cafe\u{301}"), 4)
        XCTAssertFalse(PassphraseRules.isAcceptable(String(repeating: "e\u{301}", count: 11)))
        XCTAssertEqual(PassphraseRules.hint("abc"), "9 more characters.")
        XCTAssertEqual(PassphraseRules.hint("salt pepper thyme bay"), "Strong.")
    }

    func testWipeZeroesTheBuffer() {
        var key = Data(repeating: 0xAB, count: vaultKeyLength)
        key.wipe()
        XCTAssertEqual(key, Data(count: vaultKeyLength))
    }
}

final class OpenedVaults: @unchecked Sendable {
    private let lock = NSLock()
    private var vaults: [FondVault] = []
    func append(_ vault: FondVault) { lock.withLock { vaults.append(vault) } }
    var all: [FondVault] { lock.withLock { vaults } }
}
