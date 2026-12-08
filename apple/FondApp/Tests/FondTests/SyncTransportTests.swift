import CloudKit
import FondKit
import XCTest
@testable import Fond

/// Sync between simulated devices over the fake CloudKit zone (#188):
/// round trip and recovery, CloudKit's failure modes, refusal of a second
/// populated library, sign-out, and how records are laid out in CloudKit.
@MainActor
final class SyncTransportTests: XCTestCase {
    private var dirs: [URL] = []
    private let marker = "FOND-TRANSPORT-MARKER-0a4d"

    override func tearDownWithError() throws {
        for d in dirs { try? FileManager.default.removeItem(at: d) }
    }

    private func vault() throws -> FondVault {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("fond-transport-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        dirs.append(dir)
        return try FondVault.open(dataDir: dir.path, key: Data(repeating: 6, count: vaultKeyLength))
    }

    private func eventually(_ what: String, _ condition: () -> Bool) async throws {
        let deadline = Date().addingTimeInterval(15)
        while !condition() {
            if Date() > deadline {
                XCTFail("timed out waiting for \(what)")
                return
            }
            try await Task.sleep(for: .milliseconds(10))
        }
    }

    private func device(
        _ cloud: MemoryCloud, _ keys: MemoryKeychain, events: SyncAccountEvents = NoAccountEvents()
    ) throws -> (SyncController, FondVault) {
        let vault = try vault()
        let sync = SyncController(cloud: cloud, accountEvents: events, keys: keys, authenticator: FakeAuthenticator())
        sync.attach(vault)
        return (sync, vault)
    }

    private var photo: Data { Data(marker.utf8) + Data((0..<4096).map { UInt8($0 % 251) }) }

    /// A device whose library (one recipe, one photo) is in iCloud. Returns
    /// the recipe ID and the recovery kit.
    private func creator(
        _ cloud: MemoryCloud, _ keys: MemoryKeychain, events: SyncAccountEvents = NoAccountEvents()
    ) async throws -> (SyncController, FondVault, String, String) {
        cloud.holdReady = false
        let (a, vault) = try device(cloud, keys, events: events)
        let recipe = try vault.createRecipe(text: ">> servings: 2\nWhisk @eggs{2} \(marker).\n", slug: nil)
        _ = try vault.attachPhoto(recipeId: recipe, bytes: photo)
        await a.turnOn()
        try await eventually("kit") { a.presentingKit }
        let prompt = try XCTUnwrap(a.kitPrompt)
        await a.confirmKit(prompt)
        try await eventually("creator active") { a.state == .active }
        return (a, vault, recipe, prompt.kit.code)
    }

    private func assertSameLibrary(_ joined: FondVault, _ recipe: String, _ source: FondVault) throws {
        let mine = try XCTUnwrap(try joined.getRecipe(id: recipe))
        XCTAssertEqual(mine.text, try XCTUnwrap(try source.getRecipe(id: recipe)).text)
        let photos = try joined.photos(recipeId: recipe)
        XCTAssertEqual(photos.count, 1)
        XCTAssertEqual(try joined.photoBytes(photoId: photos[0].id)?.bytes, photo)
    }

    // MARK: - CloudKit layout

    func testRecordsAreBuiltForTheFondZoneOfThePrivateDatabase() throws {
        XCTAssertEqual(CloudKitRecords.databaseScope, .private)
        let types: [(SyncRecordTypeDto, String)] = [(.header, "H"), (.batch, "E"), (.head, "D"), (.asset, "A")]
        for (type, name) in types {
            let dto = SyncRecordDto(recordType: type, name: "abcdefghijklmnopqrstuvwxyz", bytes: Data([1, 2, 3]))
            let (record, file) = try CloudKitRecords.record(for: dto)
            defer { if let file { try? FileManager.default.removeItem(at: file) } }
            XCTAssertEqual(record.recordType, name)
            XCTAssertEqual(record.recordID.zoneID.zoneName, "fond")
            XCTAssertEqual(record.recordID.zoneID.ownerName, CKCurrentUserDefaultName)
            XCTAssertEqual(record.recordID.recordName, dto.name)
            XCTAssertEqual(record.allKeys(), ["p"], "one field, nothing readable")
            XCTAssertEqual(CloudKitRecords.dto(from: record), dto)
            if type == .asset {
                let file = try XCTUnwrap(file)
                XCTAssertTrue(file.lastPathComponent.hasPrefix(CloudKitRecords.assetFilePrefix))
                XCTAssertTrue(record["p"] is CKAsset)
            }
        }
        // A save that finds our name taken reports what's there, never replaces it.
        let held = try CloudKitRecords.record(
            for: SyncRecordDto(recordType: .batch, name: "x", bytes: Data([9]))).record
        let taken = CKError(.serverRecordChanged, userInfo: [CKRecordChangedErrorServerRecordKey: held])
        XCTAssertEqual(CloudKitCloud.outcome(taken), .exists(bytes: Data([9])))
        XCTAssertEqual(CloudKitCloud.outcome(CKError(.quotaExceeded)), .failed)
        XCTAssertTrue(CloudKitCloud.isAbsent(CKError(.unknownItem)))
        XCTAssertFalse(CloudKitCloud.isAbsent(CKError(.networkFailure)), "a failed read is never absence")
    }

    func testUploadedRecordsHaveGenericTypesAndOpaqueNames() async throws {
        let cloud = MemoryCloud(), keys = MemoryKeychain()
        let (_, _, recipe, _) = try await creator(cloud, keys)
        let records = cloud.storedRecords
        XCTAssertEqual(Set(records.map(\.recordType)), [.batch, .head, .asset])
        for r in records {
            XCTAssertEqual(r.name.count, 26)
            XCTAssertTrue(r.name.allSatisfy { "abcdefghijklmnopqrstuvwxyz234567".contains($0) })
            XCTAssertNil(r.bytes.range(of: Data(marker.utf8)))
            XCTAssertNil(r.bytes.range(of: Data(recipe.utf8)))
        }
    }

    // MARK: - Round trip and recovery

    func testOneRecipeAndPhotoRoundTripAndRecoverIntoACleanVault() async throws {
        let cloud = MemoryCloud(), keys = MemoryKeychain()
        let (_, a, recipe, kit) = try await creator(cloud, keys)

        // Another device: the key arrives through iCloud Keychain.
        let (b, bVault) = try device(cloud, keys)
        var reloaded = false
        b.onLibraryChanged = { reloaded = true }
        await b.turnOn()
        try await eventually("b active") { b.state == .active }
        try assertSameLibrary(bVault, recipe, a)
        XCTAssertTrue(reloaded, "the library list reloads after the join")

        // A clean device with only the recovery kit.
        let (c, cVault) = try device(cloud, MemoryKeychain())
        await c.turnOn()
        try await eventually("kit asked") { c.kitEntry != nil }
        await c.enterKit(try XCTUnwrap(c.kitEntry), code: kit)
        try await eventually("c active") { c.state == .active }
        try assertSameLibrary(cVault, recipe, a)
    }

    func testJoiningRidesOutEventualConsistencyDuplicatesPagingAndRetries() async throws {
        let cloud = MemoryCloud(), keys = MemoryKeychain()
        // A quota error on the first upload: the creator retries later.
        cloud.holdReady = false
        cloud.failNextSaves(1)
        let (a, aVault) = try device(cloud, keys)
        let recipe = try aVault.createRecipe(text: "Stir \(marker).\n", slug: nil)
        _ = try aVault.attachPhoto(recipeId: recipe, bytes: photo)
        cloud.lag()
        await a.turnOn()
        try await eventually("kit") { a.presentingKit }
        await a.confirmKit(try XCTUnwrap(a.kitPrompt))
        try await eventually("quota") { a.state == .unavailable(reason: .temporarilyUnavailable) }
        await a.checkAgain()
        try await eventually("a active") { a.state == .active }

        // B sees `h` ready, but the feed hasn't caught up: it waits.
        let (b, bVault) = try device(cloud, keys)
        await b.turnOn()
        try await eventually("b waiting") { b.state == .joining && !b.isWorking }
        XCTAssertFalse(try bVault.isPopulated(), "nothing applied from a partial library")

        // iCloud catches up. A fetch fails; then the feed comes in small
        // pages that repeat earlier changes, after its token expired.
        cloud.catchUp()
        cloud.failNextFetches(1)
        await b.checkAgain()
        try await eventually("fetch failed") { b.state == .unavailable(reason: .temporarilyUnavailable) }
        cloud.pageSize(1)
        cloud.deliverDuplicates(true)
        cloud.expireTokenOnce()
        await b.checkAgain()
        try await eventually("b active") { b.state == .active }
        try assertSameLibrary(bVault, recipe, aVault)
    }

    func testRacingCreatesMakeOneLibrary() async throws {
        let cloud = MemoryCloud(), keys = MemoryKeychain()
        cloud.holdReady = false
        let (a, _) = try device(cloud, keys)
        let (b, _) = try device(cloud, keys)
        await a.turnOn()
        await b.turnOn()
        try await eventually("both kits") { a.presentingKit && b.presentingKit }
        let pa = try XCTUnwrap(a.kitPrompt), pb = try XCTUnwrap(b.kitPrompt)
        async let confirmA: Void = a.confirmKit(pa)
        async let confirmB: Void = b.confirmKit(pb)
        _ = await (confirmA, confirmB)
        XCTAssertEqual(cloud.creates, 1, "one library")
        // The losing device follows the winner's library once its key and
        // seed arrive (foreground checks).
        for _ in 0..<100 where !(a.state == .active && b.state == .active) {
            try await Task.sleep(for: .milliseconds(30))
            if a.state != .active { await a.checkAgain() }
            if b.state != .active { await b.checkAgain() }
        }
        XCTAssertEqual(a.state, .active)
        XCTAssertEqual(b.state, .active)
        XCTAssertEqual(cloud.creates, 1)
    }

    func testTurningSyncOffPausesUploadsAndTurningItOnResumes() async throws {
        let cloud = MemoryCloud(), keys = MemoryKeychain()
        let (a, aVault, _, _) = try await creator(cloud, keys)
        let uploaded = cloud.storedRecords.count
        await a.turnOff()
        XCTAssertEqual(a.state, .off)
        _ = try aVault.createRecipe(text: "Made while paused.\n", slug: nil)
        await a.checkAgain()
        XCTAssertEqual(cloud.storedRecords.count, uploaded, "nothing uploads while off")
        await a.turnOn()
        try await eventually("resumed") { a.state == .active && !a.isWorking }
        XCTAssertGreaterThan(cloud.storedRecords.count, uploaded, "the change made meanwhile uploads")
    }

    // MARK: - Refusal and account

    func testJoiningASecondPopulatedLibraryIsRefusedWithoutDataLoss() async throws {
        let cloud = MemoryCloud(), keys = MemoryKeychain()
        _ = try await creator(cloud, keys)
        let before = cloud.storedRecords.count

        let (b, bVault) = try device(cloud, keys)
        let own = try bVault.createRecipe(text: "B's own soup.\n", slug: nil)
        await b.turnOn()
        try await eventually("refused") { b.state == .refused }
        XCTAssertEqual(try bVault.getRecipe(id: own)?.text, "B's own soup.\n", "nothing lost")
        XCTAssertEqual(try bVault.countRecipes(), 1, "nothing merged")
        XCTAssertEqual(cloud.storedRecords.count, before, "nothing uploaded")
    }

    func testSignOutPausesWithoutDeletingOrReuploadingThenResumes() async throws {
        let cloud = MemoryCloud(), keys = MemoryKeychain(), events = FakeAccountEvents()
        let (a, aVault, recipe, _) = try await creator(cloud, keys, events: events)
        let uploaded = cloud.storedRecords.count
        let saves = cloud.savesAttempted

        cloud.accountStatus = .noAccount
        events.send()
        try await eventually("paused") { a.state == .paused(reason: .accountChanged) }
        await a.checkAgain()
        try await eventually("signed out") { a.state == .paused(reason: .signedOut) }
        _ = try aVault.createRecipe(text: "Made while signed out.\n", slug: nil)
        await a.checkAgain()
        XCTAssertEqual(cloud.savesAttempted, saves, "nothing uploaded while signed out")
        XCTAssertEqual(cloud.storedRecords.count, uploaded, "nothing deleted")
        XCTAssertNotNil(try aVault.getRecipe(id: recipe), "local data intact")

        // Signed back in: resume uploads the change made meanwhile, once.
        cloud.accountStatus = nil
        await a.checkAgain()
        try await eventually("resumed") { a.state == .active }
        XCTAssertGreaterThan(cloud.storedRecords.count, uploaded)
    }
}
