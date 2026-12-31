import FondKit
import Foundation
import XCTest
@testable import Fond

/// N-02 (#185): no authored content is readable from the app's container.
///
/// Runs the app's journeys on the real models with a unique marker in every
/// piece of authored content, then scans every file under the app's home
/// folder (the container) for the marker as UTF-8 and UTF-16. The open
/// export, the one allowed plaintext, is written outside the scan and
/// checked separately. The same scan runs on a device's container with
/// `apple/scripts/scan-container.py`.
@MainActor
final class PlaintextAtRestTests: XCTestCase {
    private var root: URL!
    private var outside: [URL] = []

    override func setUpWithError() throws {
        root = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("fond-scan-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws {
        try? FileManager.default.removeItem(at: root)
        for url in outside { try? FileManager.default.removeItem(at: url) }
    }

    struct Timeout: Error { let what: String }

    private func eventually(_ what: String, _ condition: () -> Bool) async throws {
        let deadline = Date().addingTimeInterval(15)
        while !condition() {
            if Date() > deadline { throw Timeout(what: what) }
            try await Task.sleep(for: .milliseconds(20))
        }
    }

    /// A JPEG whose comment segment carries `marker`.
    private func photo(with marker: String) -> Data {
        var jpeg = RecipeEditorTests.jpeg(gps: false)
        let text = Data(marker.utf8)
        let length = UInt16(text.count + 2)
        jpeg.insert(contentsOf: [0xFF, 0xFE, UInt8(length >> 8), UInt8(length & 0xFF)] + text, at: 2)
        return jpeg
    }

    /// A folder the owner keeps outside fond (removed before the scan).
    private func outsideFolder(_ name: String) throws -> URL {
        let url = FileManager.default.temporaryDirectory
            .appendingPathComponent("\(name)-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        outside.append(url)
        return url
    }

    func testNoJourneyLeavesAuthoredContentReadableInTheContainer() async throws {
        let marker = "FONDPLAIN" + UUID().uuidString.replacingOccurrences(of: "-", with: "")
        let store = FakeKeyStore()
        let vaultDir = root.appendingPathComponent("Vault", isDirectory: true)
        let controller = VaultController(directory: vaultDir, keyStore: store)
        let library = LibraryModel(samplesURL: nil)

        // Create the library and add a recipe with a photo.
        controller.evaluate()
        await controller.createVault()
        controller.setSyncOptIn(false)
        var vault = try XCTUnwrap(controller.vault)
        library.attach(vault)
        let text = "---\ntitle: \(marker) Adobo\nsource: \(marker) Lola\n---\nSimmer @\(marker) chicken{1%kg} for ~{20%minutes}.\n"
        let id = try vault.createRecipeWithPhotos(text: text, photos: [photo(with: marker)])

        // Edit it twice from the same version (a conflict), rate, note, cook.
        let first = try XCTUnwrap(try vault.getRecipe(id: id))
        _ = try vault.saveRecipeText(id: id, baseRev: first.displayedRev, text: first.text + "\n\(marker) edit one.\n")
        _ = try vault.saveRecipeText(id: id, baseRev: first.displayedRev, text: first.text + "\n\(marker) edit two.\n")
        _ = try vault.setRating(recipe: id, score: 4)
        _ = try vault.addNote(recipe: id, body: "\(marker) note")
        let now = Int64(Date().timeIntervalSince1970)
        _ = try vault.logCook(id: newRecordId(), recipe: id, input: CookLogInputDto(
            started: now - 3600, finished: now, stepsDone: 1, stepsTotal: 1, notes: "\(marker) cook"))

        // Browse, search, thumbnails, and photos.
        library.reloadAll()
        try await eventually("rows") { library.recipes.first?.coverAssetId != nil }
        let row = try XCTUnwrap(library.recipes.first)
        let photoID = try XCTUnwrap(row.coverPhotoId), assetID = try XCTUnwrap(row.coverAssetId)
        _ = await library.thumbnail(recipeID: id, photoID: photoID, assetID: assetID)
        _ = await library.photo(photoID, assetID: assetID, maxPixels: 256)
        XCTAssertFalse(try vault.search(query: marker, tag: nil).isEmpty)

        // The pantry (#189): an item named after the recipe's ingredient,
        // with every detail carrying the marker.
        let pantry = library.pantry
        try await eventually("pantry") { pantry.loaded }
        let added = try await pantry.add("\(marker) chicken")
        let item = try XCTUnwrap(added).id
        try await pantry.edit(item, PantryEditDto(
            name: nil, qty: .set(text: "\(marker) qty"), unit: .set(text: "\(marker) unit"),
            par: .set(text: "\(marker) par"), expiry: .set(text: "2027-01-31")))

        // Cook mode with a typed timer label, then the post-cook pantry offer:
        // mark the item out with what's left.
        let cook = CookSessionModel()
        cook.begin(recipeID: id, scale: nil, smart: false, scene: nil)
        await cook.load(using: library)
        cook.start(in: library)
        cook.startFreeTimer(seconds: 600, label: "\(marker) timer")
        await cook.load(using: library)
        cook.finish()
        await cook.preparePantryOffer(using: library)
        XCTAssertEqual(cook.pantryOffer?.items.map(\.id), [item], "the item covers the recipe")
        cook.togglePantryItem(item)
        cook.setPantryLeft(item, "\(marker) left")
        await cook.applyPantryOffer(using: library)
        XCTAssertNotNil(cook.pantryApplied, "the update was saved")
        cook.end()

        // Rename, delete, and restore it.
        let renamed = try await pantry.rename(item, to: "\(marker) thighs")
        guard case .renamed(let thighs)? = renamed else { return XCTFail("renamed: \(String(describing: renamed))") }
        try await pantry.delete(thighs)
        try await pantry.restore(thighs)
        try await eventually("pantry rows") { pantry.item(thighs)?.deleted == false }
        let stocked = try XCTUnwrap(pantry.item(thighs))
        XCTAssertEqual([stocked.qty, stocked.unit, stocked.par], ["\(marker) left", "\(marker) unit", "\(marker) par"])
        XCTAssertFalse(stocked.present)

        // Groceries (#190): one typed by hand and the recipe's own, cleared with
        // a restock and brought back.
        let groceries = library.groceries
        try await groceries.add(name: "\(marker) list", quantity: "\(marker) amount", unit: "\(marker) measure")
        let review = GroceryReviewModel(
            library: library, recipeID: id, revision: try XCTUnwrap(try vault.getRecipe(id: id)).displayedRev,
            scale: nil, rules: false)
        await review.load()
        let joined = await review.add()
        XCTAssertEqual(joined, 1)
        try await eventually("groceries") { groceries.toBuyCount == 2 }
        for line in groceries.list.toBuy.flatMap(\.lines) { try await groceries.setChecked(line, true) }
        try await eventually("the cart") { groceries.list.inCart.count == 2 }
        let clearing = GroceryClearFlow()
        await clearing.start(groceries, in: library.currentSession)
        await clearing.dismissed()
        try await eventually("cleared") { groceries.isEmpty }
        try await groceries.undoLast()
        try await eventually("back in the cart") { groceries.list.inCart.count == 2 }

        // Meal plan (#191): plan the marked recipe from its screen, move it,
        // and shop for the week, which puts its marked ingredient on the list.
        let plan = library.plan
        let today = CalendarDay.today()
        try await plan.addWithUndo(id, title: "\(marker) Adobo", on: today, meal: .dinner)
        try await eventually("planned") { plan.days.contains { $0.entryCount == 1 } }
        let planned = try XCTUnwrap(plan.days.flatMap { $0.meals.flatMap(\.entries) }.first)
        try await plan.move(planned, to: today, meal: .lunch)
        try await eventually("moved") { plan.undo != nil }
        let week = PlanReviewModel(library: library, from: today, to: today, dates: plan.entryDates, today: today)
        await week.load()
        await week.setIncluded(try XCTUnwrap(week.recipes.first), true)
        let shopped = await week.add()
        XCTAssertNotNil(shopped)

        // Delete and restore.
        _ = try vault.deleteRecipe(id: id)
        _ = try vault.restoreRecipeWithPhotos(id: id)

        // Import a Cooklang folder the owner keeps elsewhere.
        let source = try outsideFolder("scan-source")
        try FileManager.default.createDirectory(at: source.appendingPathComponent("recipes"), withIntermediateDirectories: true)
        try Data("---\ntitle: \(marker) Bread\n---\nKnead @flour{500%g}.\n".utf8)
            .write(to: source.appendingPathComponent("recipes/bread.cook"))
        let folderImport = library.folderImport
        folderImport.open(source)
        try await eventually("preview") { if case .preview = folderImport.phase { true } else { false } }
        folderImport.startImport()
        try await eventually("import") { if case .finished = folderImport.phase { true } else { false } }
        folderImport.close()
        // The folder stays the owner's, elsewhere: it isn't part of the app.
        try FileManager.default.removeItem(at: source)

        // The older unencrypted copy: import it, then delete it.
        let older = root.appendingPathComponent("fond", isDirectory: true)
        try FileManager.default.createDirectory(at: older.appendingPathComponent("recipes"), withIntermediateDirectories: true)
        try Data("---\ntitle: \(marker) Soup\n---\nStir @stock{1%l}.\n".utf8)
            .write(to: older.appendingPathComponent("recipes/soup.cook"))
        let olderCopy = OlderCopyModel(library: library, location: older)
        olderCopy.refresh()
        XCTAssertTrue(olderCopy.exists)
        folderImport.open(older, olderCopy: true)
        try await eventually("older preview") { if case .preview = folderImport.phase { true } else { false } }
        folderImport.startImport()
        try await eventually("older import") { if case .finished = folderImport.phase { true } else { false } }
        folderImport.close()
        await olderCopy.checkBeforeDelete()
        XCTAssertEqual(olderCopy.check, .ready(missing: 0, total: 1))
        try olderCopy.delete()
        XCTAssertFalse(FileManager.default.fileExists(atPath: older.path))

        // Open export (the one plaintext exemption) to a folder outside the
        // app: it does hold the marker, which also proves the scan finds it.
        let exportParent = try outsideFolder("scan-export")
        let export = try vault.writeOpenExport(parent: exportParent.path, cancel: ScanCancel())
        XCTAssertFalse(try ContainerScan.find(marker, under: URL(fileURLWithPath: export.folder)).isEmpty,
                       "the scan finds plaintext")
        try FileManager.default.removeItem(at: exportParent)

        // Back up (ciphertext stays in the temporary folder, as before the
        // owner saves it), then restore it over the library.
        let backupDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("fond-backup-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: backupDir, withIntermediateDirectories: true)
        outside.append(backupDir)
        let backup = backupDir.appendingPathComponent("library.fondbackup")
        _ = try vault.writeSnapshot(path: backup.path, passphrase: "a long kitchen passphrase", cancel: ScanCancel())
        let staged = try await controller.prepareReplacement(
            from: .snapshot(backup, passphrase: "a long kitchen passphrase"))
        library.detach()
        await controller.replaceLibrary(with: staged)
        await controller.unlock()
        vault = try XCTUnwrap(controller.vault)
        library.attach(vault)
        try await eventually("restored rows") { library.recipes.count == 3 }
        let restoredPantry = try vault.pantryItems(includeDeleted: true)
        XCTAssertEqual(restoredPantry.filter { !$0.deleted }.map(\.name), ["\(marker) thighs"], "the pantry came back")

        // Relock, and let every handle close.
        library.detach()
        controller.lock()
        await controller.drained()

        // Nothing under the app's home holds the marker, in any file or name.
        let home = URL(fileURLWithPath: NSHomeDirectory(), isDirectory: true)
        #if os(macOS)
        XCTAssertTrue(home.path.contains("/Library/Containers/"), "the scan covers the sandbox container")
        #endif
        let hits = try ContainerScan.find(marker, under: home)
        XCTAssertEqual(hits, [], "authored content readable at rest")
    }

    func testTheOlderCopySaysWhatDeletingWouldLoseAndAsksOncePerLaunch() async throws {
        let directory = root.appendingPathComponent("vault", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let vault = try FondVault.open(dataDir: directory.path, key: Data(repeating: 8, count: vaultKeyLength))
        defer { vault.close() }
        let library = LibraryModel(samplesURL: nil)
        let older = root.appendingPathComponent("fond", isDirectory: true)
        try FileManager.default.createDirectory(at: older.appendingPathComponent("recipes"), withIntermediateDirectories: true)
        try Data("Stir @stock{1%l}.\n".utf8).write(to: older.appendingPathComponent("recipes/soup.cook"))
        try Data("Toast @bread{}.\n".utf8).write(to: older.appendingPathComponent("recipes/toast.cook"))
        let model = OlderCopyModel(library: library, location: older)

        model.refresh()
        XCTAssertTrue(model.exists)
        XCTAssertFalse(model.showNotice, "nothing is shown while locked")
        library.attach(vault)
        model.refresh()
        XCTAssertTrue(model.showNotice)
        model.showNotice = false
        model.refresh()
        XCTAssertFalse(model.showNotice, "once per launch")

        await model.checkBeforeDelete()
        XCTAssertEqual(model.check, .ready(missing: 2, total: 2))
        try model.delete()
        XCTAssertFalse(model.exists)
        XCTAssertFalse(FileManager.default.fileExists(atPath: older.path))
        library.detach()
    }

    func testLaunchRemovesSavedWindowStateAndUnsavedBackups() throws {
        let library = try outsideFolder("scan-library"), temporary = try outsideFolder("scan-tmp")
        let bundle = try XCTUnwrap(Bundle.main.bundleIdentifier)
        let saved = library.appendingPathComponent("Saved Application State/\(bundle).savedState", isDirectory: true)
        try FileManager.default.createDirectory(at: saved, withIntermediateDirectories: true)
        try Data("window".utf8).write(to: saved.appendingPathComponent("windows.plist"))
        let backup = temporary.appendingPathComponent("fond-backup-1", isDirectory: true)
        try FileManager.default.createDirectory(at: backup, withIntermediateDirectories: true)
        let other = temporary.appendingPathComponent("keep-me")
        try Data().write(to: other)

        FondApp.removeLeftovers(library: library, temporary: temporary)
        XCTAssertFalse(FileManager.default.fileExists(atPath: saved.path))
        XCTAssertFalse(FileManager.default.fileExists(atPath: backup.path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: other.path))
    }

    func testTheScanFindsEveryEncodingAndFileNames() throws {
        let dir = try outsideFolder("scan-self-test")
        let marker = "FONDPLAIN" + UUID().uuidString.replacingOccurrences(of: "-", with: "")
        try Data(("x" + marker).utf8).write(to: dir.appendingPathComponent("a"))
        try XCTUnwrap(marker.data(using: .utf16LittleEndian)).write(to: dir.appendingPathComponent("b"))
        try XCTUnwrap(marker.data(using: .utf16BigEndian)).write(to: dir.appendingPathComponent("c"))
        try Data().write(to: dir.appendingPathComponent("\(marker).txt"))
        try Data("nothing here".utf8).write(to: dir.appendingPathComponent("d"))
        let hits = try ContainerScan.find(marker, under: dir).map { URL(fileURLWithPath: $0).lastPathComponent }
        XCTAssertEqual(Set(hits), ["a", "b", "c", "\(marker).txt"])
    }
}

/// Finds a marker in files (UTF-8, UTF-16 LE/BE) and in path names under a
/// folder, without following symbolic links.
enum ContainerScan {
    static func find(_ marker: String, under root: URL) throws -> [String] {
        let needles = [
            Data(marker.utf8),
            marker.data(using: .utf16LittleEndian)!,
            marker.data(using: .utf16BigEndian)!,
        ]
        let keys: [URLResourceKey] = [.isRegularFileKey, .isSymbolicLinkKey, .fileSizeKey]
        guard let walk = FileManager.default.enumerator(at: root, includingPropertiesForKeys: keys) else { return [] }
        var hits: [String] = []
        for case let url as URL in walk {
            let values = try url.resourceValues(forKeys: Set(keys))
            if values.isSymbolicLink == true {
                walk.skipDescendants()
                continue
            }
            if url.lastPathComponent.contains(marker) {
                hits.append(url.path)
                continue
            }
            guard values.isRegularFile == true else { continue }
            guard let data = try? Data(contentsOf: url, options: .alwaysMapped) else { continue }
            if needles.contains(where: { data.range(of: $0) != nil }) {
                hits.append(url.path)
            }
        }
        return hits.sorted()
    }
}
