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
