import FondKit
import LocalAuthentication
import Security
import XCTest
@testable import Fond

/// An in-memory CloudKit zone for one iCloud account, with CloudKit's
/// semantics: create-only `h`, `E`, and `A`; conditional replaces of `h` and
/// `D`; a change feed with tokens and pages. Knobs model eventual
/// consistency (`lag()` / `catchUp()`), duplicate deliveries, expired tokens,
/// failed fetches, and failed or over-quota saves.
final class MemoryCloud: SyncCloud, @unchecked Sendable {
    private let lock = NSLock()
    private var header: Data?
    private var records: [String: SyncRecordDto] = [:]
    private var holding = true
    /// Every change, in order: (sequence, record name).
    private var log: [(seq: Int, name: String)] = []
    private var visibleThrough: Int?
    private var failSaves = 0
    private var failFetches = 0
    private var expireOnce = false
    private var duplicates = false
    private var page = 1000
    private(set) var savesAttempted = 0
    private var user = "_owner"
    private(set) var creates = 0
    /// Switch account while the next create is in flight.
    var switchAccountDuringCreate = false
    var accountStatus: SyncAccountDto?
    /// Slow account checks (to cancel an action while it waits).
    var accountDelay: Duration?

    var storedHeader: Data? { lock.withLock { header } }
    var storedRecords: [SyncRecordDto] { lock.withLock { Array(records.values) } }

    /// While true, the `ready` replace of `h` fails, so `h` stays seeding:
    /// the creating device has uploaded its seed and will retry, and other
    /// devices keep waiting for the seed.
    var holdReady: Bool {
        get { lock.withLock { holding } }
        set { lock.withLock { holding = newValue } }
    }

    func setUser(_ name: String) { lock.withLock { user = name } }

    /// New changes stay invisible to the feed until `catchUp()`.
    func lag() { lock.withLock { visibleThrough = log.last?.seq ?? 0 } }
    func catchUp() { lock.withLock { visibleThrough = nil } }
    /// The next `n` saves fail (network, or over quota).
    func failNextSaves(_ n: Int) { lock.withLock { failSaves = n } }
    func failNextFetches(_ n: Int) { lock.withLock { failFetches = n } }
    /// The next fetch with a token reports it expired.
    func expireTokenOnce() { lock.withLock { expireOnce = true } }
    /// Each page also delivers again the last change of the page before.
    func deliverDuplicates(_ on: Bool) { lock.withLock { duplicates = on } }
    func pageSize(_ n: Int) { lock.withLock { page = n } }

    private func logChange(_ name: String) {
        log.append((seq: (log.last?.seq ?? 0) + 1, name: name))
    }

    private func current() -> String {
        lock.withLock { syncAccountHash(containerId: syncContainerID, userRecordName: user) }
    }

    func account() async -> SyncAccountDto {
        if let accountDelay { try? await Task.sleep(for: accountDelay) }
        if let accountStatus { return accountStatus }
        return lock.withLock { .available(containerId: syncContainerID, userRecordName: user) }
    }

    func fetchHeader(expectedAccount: String) async -> CloudFetch {
        guard current() == expectedAccount else { return .accountChanged }
        return lock.withLock { header.map(CloudFetch.present) ?? .absent }
    }

    func createHeader(_ bytes: Data, expectedAccount: String) async -> CloudCreate {
        if switchAccountDuringCreate { setUser("_someone_else") }
        guard current() == expectedAccount else { return .accountChanged }
        return lock.withLock {
            if header != nil { return .alreadyExists }
            header = bytes
            creates += 1
            logChange("h")
            return .created
        }
    }

    func save(_ records: [SyncRecordDto], expectedAccount: String) async -> CloudSave {
        guard current() == expectedAccount else { return .accountChanged }
        return lock.withLock {
            savesAttempted += 1
            if failSaves > 0 {
                failSaves -= 1
                return .outcomes(records.map { _ in .failed })
            }
            return .outcomes(records.map { r in
                if let held = self.records[r.name] { return .exists(bytes: held.bytes) }
                self.records[r.name] = r
                logChange(r.name)
                return .saved
            })
        }
    }

    func fetchChanges(since token: Data?, expectedAccount: String) async -> CloudChanges {
        guard current() == expectedAccount else { return .accountChanged }
        return lock.withLock {
            if failFetches > 0 {
                failFetches -= 1
                return .failed
            }
            if token != nil, expireOnce {
                expireOnce = false
                return .tokenExpired
            }
            let after = token.flatMap { Int(String(decoding: $0, as: UTF8.self)) } ?? 0
            let limit = visibleThrough ?? Int.max
            let visible = log.filter { $0.seq > after && $0.seq <= limit }
            let pageItems = visible.prefix(page)
            let last = pageItems.last?.seq ?? after
            let again = duplicates ? log.filter { $0.seq == after } : []
            let changed = (again + pageItems).compactMap { entry -> SyncRecordDto? in
                if entry.name == "h" { return header.map { SyncRecordDto(recordType: .header, name: "h", bytes: $0) } }
                guard let r = records[entry.name], r.recordType != .asset else { return nil }
                return r
            }
            return .changes(
                records: changed, deleted: [], token: Data(String(last).utf8), more: visible.count > pageItems.count)
        }
    }

    func fetchAssets(_ names: [String], expectedAccount: String) async -> CloudAssets {
        guard current() == expectedAccount else { return .accountChanged }
        return lock.withLock {
            if failFetches > 0 {
                failFetches -= 1
                return .failed
            }
            let limit = visibleThrough ?? Int.max
            return .records(names.map { name in
                guard let seq = log.last(where: { $0.name == name })?.seq, seq <= limit else { return nil }
                return records[name]?.bytes
            })
        }
    }

    func replace(_ record: SyncRecordDto, current expected: Data?, expectedAccount: String) async -> CloudReplace {
        if record.recordType == .header, holdReady { return .failed }
        guard current() == expectedAccount else { return .accountChanged }
        return lock.withLock {
            let held = record.recordType == .header ? header : records[record.name]?.bytes
            guard held == expected else { return .conflict(held) }
            if record.recordType == .header { header = record.bytes } else { records[record.name] = record }
            logChange(record.name)
            return .replaced
        }
    }
}

/// Account changes on demand (sign-out, switch).
final class FakeAccountEvents: SyncAccountEvents, @unchecked Sendable {
    private let lock = NSLock()
    private var continuations: [AsyncStream<Void>.Continuation] = []

    func changes() -> AsyncStream<Void> {
        AsyncStream { continuation in lock.withLock { continuations.append(continuation) } }
    }

    func send() {
        for c in lock.withLock({ continuations }) { c.yield() }
    }
}

/// iCloud Keychain shared by a user's devices (in memory).
final class MemoryKeychain: SyncKeyStore, @unchecked Sendable {
    private let lock = NSLock()
    private var item: Data?

    var stored: Data? {
        get { lock.withLock { item } }
        set { lock.withLock { item = newValue } }
    }

    func read() throws -> Data? { stored }

    func add(_ payload: Data) throws -> SyncKeyAddResult {
        lock.withLock {
            if let item { return .exists(item) }
            item = payload
            return .added
        }
    }
}

struct FakeAuthenticator: OwnerAuthenticator {
    var allow = true
    func authenticate(reason: String) async throws {
        if !allow { throw LAError(.userCancel) }
    }
}

@MainActor
final class SyncControllerTests: XCTestCase {
    private var dirs: [URL] = []

    override func tearDownWithError() throws {
        for d in dirs { try? FileManager.default.removeItem(at: d) }
    }

    private func vault() throws -> FondVault {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("fond-sync-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        dirs.append(dir)
        return try FondVault.open(dataDir: dir.path, key: Data(repeating: 4, count: vaultKeyLength))
    }

    /// Where a creating device stops while `MemoryCloud.holdReady` keeps `h`
    /// seeding: its seed is uploaded and the `ready` replace will be retried.
    static let seeded = SyncStateDto.unavailable(reason: .temporarilyUnavailable)

    private func eventually(_ what: String, _ condition: () -> Bool) async throws {
        let deadline = Date().addingTimeInterval(10)
        while !condition() {
            if Date() > deadline {
                XCTFail("timed out waiting for \(what)")
                return
            }
            try await Task.sleep(for: .milliseconds(10))
        }
    }

    private func device(
        cloud: SyncCloud, keys: SyncKeyStore, authenticator: OwnerAuthenticator = FakeAuthenticator()
    ) throws -> (SyncController, FondVault) {
        let vault = try vault()
        let sync = SyncController(cloud: cloud, keys: keys, authenticator: authenticator)
        sync.attach(vault)
        return (sync, vault)
    }

    // MARK: - Keychain items

    func testTheSyncKeyIsASynchronizableItemAndTheDatabaseKeyIsNot() throws {
        let add = SyncKeyItem.addAttributes(payload: Data([1, 2, 3]))
        XCTAssertEqual(add[kSecAttrSynchronizable as String] as? Bool, true)
        XCTAssertEqual(add[kSecUseDataProtectionKeychain as String] as? Bool, true)
        XCTAssertEqual(add[kSecAttrAccessible as String] as? String, kSecAttrAccessibleAfterFirstUnlock as String)
        XCTAssertNil(add[kSecAttrAccessControl as String], "a synchronizable item can't carry access control")
        XCTAssertEqual(add[kSecValueData as String] as? Data, Data([1, 2, 3]))
        let lookup = SyncKeyItem.lookup()
        XCTAssertEqual(lookup[kSecAttrSynchronizable as String] as? Bool, true)
        XCTAssertEqual(lookup[kSecUseDataProtectionKeychain as String] as? Bool, true)
        XCTAssertEqual(lookup[kSecReturnData as String] as? Bool, true)

        // The database key stays device-only, behind Face ID, in its own item.
        let vaultKey = VaultKeyItem.identity(id: "abc")
        XCTAssertEqual(vaultKey[kSecAttrSynchronizable as String] as? Bool, false)
        XCTAssertNotEqual(vaultKey[kSecAttrService as String] as? String, SyncKeyItem.service)
        XCTAssertEqual(VaultKeyItem.accessibility as String, kSecAttrAccessibleWhenUnlockedThisDeviceOnly as String)
    }

    // MARK: - Enrollment

    func testThisBuildSaysSyncIsNotAvailableYetAndKeepsTheChoice() async throws {
        let (sync, vault) = try device(cloud: UnavailableCloud(), keys: MemoryKeychain())
        try await eventually("off") { sync.step != nil }
        XCTAssertEqual(sync.state, .off)
        await sync.turnOn()
        try await eventually("unavailable") { sync.state == .unavailable(reason: .notInThisVersion) }
        XCTAssertEqual(try vault.syncOptIn(), true)
        await sync.turnOff()
        XCTAssertEqual(sync.state, .off)
        XCTAssertEqual(try vault.syncOptIn(), false)
    }

    func testCreatingShowsTheKitOnceThenAnotherDeviceWaitsForTheSeed() async throws {
        let cloud = MemoryCloud(), keychain = MemoryKeychain()
        let (a, _) = try device(cloud: cloud, keys: keychain)
        await a.turnOn()
        try await eventually("kit") { a.presentingKit }
        let prompt = try XCTUnwrap(a.kitPrompt)
        XCTAssertTrue(prompt.kit.code.hasPrefix("FK1-"))
        XCTAssertNil(cloud.storedHeader, "nothing reaches iCloud before the kit is saved")
        XCTAssertNil(keychain.stored)

        await a.confirmKit(prompt)
        try await eventually("seeding") { a.state == Self.seeded }
        XCTAssertEqual(cloud.creates, 1)
        XCTAssertNotNil(keychain.stored)
        XCTAssertNil(a.kitPrompt, "the kit leaves the screen once saved")

        // A second device of the same owner: the key arrives through iCloud
        // Keychain, and the library is still seeding.
        let (b, bVault) = try device(cloud: cloud, keys: keychain)
        try await eventually("b off") { b.step != nil }
        XCTAssertEqual(b.state, .off, "a key that arrives never starts sync")
        await b.turnOn()
        try await eventually("awaiting seed") { b.state == .awaitingSeed }
        XCTAssertEqual(cloud.creates, 1)
        XCTAssertEqual(try bVault.syncOptIn(), true)
    }

    func testATypedKitIsCheckedAgainstTheLibraryBeforeItIsStored() async throws {
        let cloud = MemoryCloud(), keychainA = MemoryKeychain()
        let (a, _) = try device(cloud: cloud, keys: keychainA)
        await a.turnOn()
        try await eventually("kit") { a.kitPrompt != nil }
        let code = try XCTUnwrap(a.kitPrompt).kit.code
        await a.confirmKit(try XCTUnwrap(a.kitPrompt))
        try await eventually("seeding") { a.state == Self.seeded }

        // This device's iCloud Keychain hasn't received the key yet.
        let keychainB = MemoryKeychain()
        let (b, _) = try device(cloud: cloud, keys: keychainB)
        await b.turnOn()
        try await eventually("awaiting key") { b.kitEntry != nil }
        XCTAssertEqual(b.state, .awaitingKey(kitError: nil))

        await b.enterKit(try XCTUnwrap(b.kitEntry), code: "FK1-NOT-A-KIT")
        try await eventually("typing error") { b.kitEntry?.problem != nil }
        XCTAssertNil(keychainB.stored)

        await b.enterKit(try XCTUnwrap(b.kitEntry), code: code.lowercased())
        try await eventually("verified") { b.state == .awaitingSeed }
        XCTAssertEqual(keychainB.stored, keychainA.stored)
        XCTAssertEqual(cloud.creates, 1)
    }

    func testRelockDropsTheKitAndALateConfirmationCreatesNothing() async throws {
        let cloud = MemoryCloud(), keychain = MemoryKeychain()
        let (a, vault) = try device(cloud: cloud, keys: keychain)
        await a.turnOn()
        try await eventually("kit") { a.kitPrompt != nil }
        let prompt = try XCTUnwrap(a.kitPrompt)
        a.detach()
        XCTAssertNil(a.kitPrompt)
        XCTAssertFalse(a.presentingKit)
        await a.confirmKit(prompt)
        // Unlock again: a new run shows the same library's kit; nothing was created.
        a.attach(vault)
        try await eventually("kit again") { a.kitPrompt != nil }
        XCTAssertEqual(a.kitPrompt?.kit.code, prompt.kit.code)
        XCTAssertEqual(cloud.creates, 0)
    }

    func testAnAccountSwitchDuringTheCreateWritesNothing() async throws {
        let cloud = MemoryCloud(), keychain = MemoryKeychain()
        cloud.switchAccountDuringCreate = true
        let (a, _) = try device(cloud: cloud, keys: keychain)
        await a.turnOn()
        try await eventually("kit") { a.kitPrompt != nil }
        await a.confirmKit(try XCTUnwrap(a.kitPrompt))
        try await eventually("paused") { a.state == .paused(reason: .accountChanged) }
        XCTAssertEqual(cloud.creates, 0)
        XCTAssertNil(keychain.stored)
    }

    func testShowingTheKitAgainNeedsTheOwner() async throws {
        let cloud = MemoryCloud(), keychain = MemoryKeychain()
        var auth = FakeAuthenticator(allow: false)
        let (a, vault) = try device(cloud: cloud, keys: keychain, authenticator: auth)
        await a.turnOn()
        try await eventually("kit") { a.kitPrompt != nil }
        let code = try XCTUnwrap(a.kitPrompt).kit.code
        await a.confirmKit(try XCTUnwrap(a.kitPrompt))
        try await eventually("seeding") { a.state == Self.seeded }

        await a.showKitAgain()
        XCTAssertNil(a.kitPrompt)
        XCTAssertNotNil(a.notice)

        auth.allow = true
        let b = SyncController(cloud: cloud, keys: keychain, authenticator: auth)
        b.attach(vault)
        try await eventually("seeding again") { b.state == Self.seeded }
        await b.showKitAgain()
        XCTAssertEqual(b.kitPrompt?.kit.code, code)
        XCTAssertNil(b.kitPrompt?.confirmation, "shown again, nothing to confirm")
    }

    func testStoppingACreationBeforeItReachesICloudTurnsSyncOff() async throws {
        let cloud = MemoryCloud(), keychain = MemoryKeychain()
        let (a, vault) = try device(cloud: cloud, keys: keychain)
        await a.turnOn()
        try await eventually("kit") { a.kitPrompt != nil }
        XCTAssertEqual(a.step?.canStopCreating, true)
        await a.stopCreating()
        XCTAssertEqual(a.state, .off)
        XCTAssertEqual(a.step?.hasEnrollment, false)
        XCTAssertEqual(try vault.syncOptIn(), false)
        XCTAssertNil(a.kitPrompt)
        XCTAssertEqual(cloud.creates, 0)
    }

    func testALateKitEntryFromAnEarlierUnlockIsIgnored() async throws {
        let cloud = MemoryCloud(), keychainA = MemoryKeychain()
        let (a, _) = try device(cloud: cloud, keys: keychainA)
        await a.turnOn()
        try await eventually("kit") { a.kitPrompt != nil }
        let code = try XCTUnwrap(a.kitPrompt).kit.code
        await a.confirmKit(try XCTUnwrap(a.kitPrompt))
        try await eventually("seeding") { a.state == Self.seeded }

        let keychainB = MemoryKeychain()
        let (b, bVault) = try device(cloud: cloud, keys: keychainB)
        await b.turnOn()
        try await eventually("asked") { b.kitEntry != nil }
        let old = try XCTUnwrap(b.kitEntry)
        // Relock and unlock: the new run asks again with the same counters.
        b.detach()
        b.attach(bVault)
        await b.turnOn()
        try await eventually("asked again") { b.kitEntry != nil && b.kitEntry?.id != old.id }
        XCTAssertEqual(b.kitEntry?.epoch, old.epoch)
        XCTAssertEqual(b.kitEntry?.actionID, old.actionID, "the engine's counters match; only the unlock differs")
        await b.enterKit(old, code: code)
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertNil(keychainB.stored, "the old sheet's kit is ignored")
        XCTAssertEqual(b.state, .awaitingKey(kitError: nil))
    }

    func testTurningSyncOffWhileAKeyWriteWaitsWritesNothing() async throws {
        let cloud = MemoryCloud(), keychainA = MemoryKeychain()
        let (a, _) = try device(cloud: cloud, keys: keychainA)
        await a.turnOn()
        try await eventually("kit") { a.kitPrompt != nil }
        let code = try XCTUnwrap(a.kitPrompt).kit.code
        await a.confirmKit(try XCTUnwrap(a.kitPrompt))
        try await eventually("seeding") { a.state == Self.seeded }

        let keychainB = MemoryKeychain()
        let (b, _) = try device(cloud: cloud, keys: keychainB)
        await b.turnOn()
        try await eventually("asked") { b.kitEntry != nil }
        cloud.accountDelay = .milliseconds(300)
        let prompt = try XCTUnwrap(b.kitEntry)
        let entering = Task { await b.enterKit(prompt, code: code) }
        // The kit is verified and the key write is waiting on the account check.
        try await Task.sleep(for: .milliseconds(150))
        await b.turnOff()
        _ = await entering.value
        try await Task.sleep(for: .milliseconds(400))
        XCTAssertNil(keychainB.stored, "a superseded key write never runs")
        XCTAssertEqual(b.state, .off)
    }

    func testForegroundingDuringASlowProbeDoesNotStrandEnrollment() async throws {
        let cloud = MemoryCloud(), keychain = MemoryKeychain()
        cloud.accountDelay = .milliseconds(200)
        let (a, _) = try device(cloud: cloud, keys: keychain)
        await a.turnOn()
        // Comes back to the foreground while the account check is slow.
        try await Task.sleep(for: .milliseconds(50))
        await a.checkAgain()
        try await eventually("kit") { a.kitPrompt != nil }
        cloud.accountDelay = nil
        await a.confirmKit(try XCTUnwrap(a.kitPrompt))
        try await eventually("seeding") { a.state == Self.seeded }
        XCTAssertEqual(cloud.creates, 1)
    }

    func testTurningOffDuringAReShowReadShowsNothing() async throws {
        let cloud = MemoryCloud()
        let slow = SlowKeychain()
        let (a, _) = try device(cloud: cloud, keys: slow)
        await a.turnOn()
        try await eventually("kit") { a.kitPrompt != nil }
        await a.confirmKit(try XCTUnwrap(a.kitPrompt))
        try await eventually("seeding") { a.state == Self.seeded }
        slow.readDelay = 0.3
        let showing = Task { await a.showKitAgain() }
        try await Task.sleep(for: .milliseconds(100))
        await a.turnOff()
        await showing.value
        XCTAssertNil(a.kitPrompt, "a kit read before Off is never shown")
        XCTAssertFalse(a.presentingKit)
    }

    func testASeededLibraryBecomesActiveAndUploadsOnlyCiphertext() async throws {
        let marker = "FOND-SWIFT-SYNC-MARKER-51b0"
        let cloud = MemoryCloud(), keychain = MemoryKeychain()
        cloud.holdReady = false
        let (a, vault) = try device(cloud: cloud, keys: keychain)
        let recipe = try vault.createRecipe(text: "Whisk \(marker).\n", slug: nil)
        _ = try vault.attachPhoto(recipeId: recipe, bytes: Data(marker.utf8) + Data(repeating: 7, count: 2048))
        await a.turnOn()
        try await eventually("kit") { a.presentingKit }
        await a.confirmKit(try XCTUnwrap(a.kitPrompt))
        try await eventually("active") { a.state == .active }

        let records = cloud.storedRecords
        for type in [SyncRecordTypeDto.asset, .batch, .head] {
            XCTAssertTrue(records.contains { $0.recordType == type }, "\(type)")
        }
        let needle = Data(marker.utf8)
        for blob in records.map(\.bytes) + [try XCTUnwrap(cloud.storedHeader)] {
            XCTAssertNil(blob.range(of: needle), "no plaintext leaves the device")
            XCTAssertNil(blob.range(of: Data(recipe.utf8)))
        }
        for r in records {
            XCTAssertEqual(r.name.count, 26, "opaque keyed-PRF names")
            XCTAssertFalse(r.name.contains(recipe))
        }
    }

    func testOnAndOffInQuickSuccessionEndOnTheLastChoice() async throws {
        let (a, vault) = try device(cloud: UnavailableCloud(), keys: MemoryKeychain())
        try await eventually("ready") { a.step != nil }
        for _ in 0..<5 {
            let on = Task { await a.turnOn() }
            let off = Task { await a.turnOff() }
            _ = await (on.value, off.value)
        }
        await a.turnOff()
        XCTAssertEqual(try vault.syncOptIn(), false)
        XCTAssertEqual(a.state, .off)
    }
}

/// A keychain whose reads can be slowed down.
final class SlowKeychain: SyncKeyStore, @unchecked Sendable {
    private let inner = MemoryKeychain()
    var readDelay: TimeInterval = 0

    func read() throws -> Data? {
        if readDelay > 0 { Thread.sleep(forTimeInterval: readDelay) }
        return try inner.read()
    }

    func add(_ payload: Data) throws -> SyncKeyAddResult { try inner.add(payload) }
}
