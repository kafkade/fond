import Combine
import FondKit
import XCTest
@testable import Fond

/// The shipped app binary runs SQLCipher on CommonCrypto, not a system SQLite.
final class AppStorageEngineTests: XCTestCase {
    func testAppRunsSQLCipherOnCommonCrypto() throws {
        let engine = try storageEngine()
        XCTAssertNotNil(engine.cipherVersion)
        XCTAssertEqual(engine.cipherProvider, "commoncrypto")
    }

    /// CVE-2026-119375 (#219) is fixed in SQLite 3.54.0 and SQLCipher 4.20.0.
    func testTheEngineIsPastCVE2026119375() throws {
        let engine = try storageEngine()
        func version(_ text: String) -> [Int] {
            (text.split(separator: " ").first ?? "").split(separator: ".").compactMap { Int($0) }
        }
        let cipher = try XCTUnwrap(engine.cipherVersion)
        XCTAssertTrue(version(cipher).lexicographicallyPrecedes([4, 20, 0]) == false, "SQLCipher \(cipher)")
        XCTAssertTrue(version(engine.sqliteVersion).lexicographicallyPrecedes([3, 54, 0]) == false,
                      "SQLite \(engine.sqliteVersion)")
    }
}

/// The library on a real keyed vault: sample import, browse, search, scale, and
/// what a relock leaves behind.
@MainActor
final class LibraryModelTests: XCTestCase {
    private var directory: URL!
    private var vault: FondVault!

    override func setUpWithError() throws {
        directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("fond-library-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        vault = try FondVault.open(dataDir: directory.path, key: Data(repeating: 5, count: 32))
    }

    override func tearDownWithError() throws {
        vault?.close()
        try? FileManager.default.removeItem(at: directory)
    }

    /// Wait until `condition` holds, or fail.
    private func eventually(
        _ what: String, timeout: TimeInterval = 10, _ condition: () -> Bool
    ) async {
        let deadline = Date().addingTimeInterval(timeout)
        while !condition() {
            if Date() > deadline { return XCTFail("timed out waiting for \(what)") }
            try? await Task.sleep(for: .milliseconds(10))
        }
    }

    private var bundledSamples: [URL] {
        guard let url = Bundle.main.url(forResource: "recipes", withExtension: nil) else { return [] }
        return ((try? FileManager.default.contentsOfDirectory(at: url, includingPropertiesForKeys: nil)) ?? [])
            .filter { $0.pathExtension == "cook" }
    }

    func testTheAppBundlesSampleRecipesAndImportsThemOnce() async throws {
        let samples = bundledSamples
        XCTAssertFalse(samples.isEmpty, "the app bundle must carry the sample recipes")
        let library = LibraryModel()
        library.attach(vault)
        await eventually("the empty library") { library.phase == .ready }
        XCTAssertTrue(library.isEmpty)

        library.importSamples()
        await eventually("the import") { library.importState == .idle && library.totalCount == samples.count }
        XCTAssertEqual(library.recipes.count, samples.count)
        XCTAssertFalse(library.tags.isEmpty)

        // Exact bytes are stored, and a second import writes nothing new.
        let adobo = try XCTUnwrap(library.recipes.first { $0.slug == "chicken-adobo" })
        let found = try await library.detail(adobo.id)
        let detail = try XCTUnwrap(found)
        let file = try XCTUnwrap(samples.first { $0.lastPathComponent == "chicken-adobo.cook" })
        XCTAssertEqual(detail.recipe.text, try String(contentsOf: file, encoding: .utf8))
        library.importSamples()
        await eventually("the second import") { library.importState == .idle }
        XCTAssertEqual(try vault.countRecipes(), UInt64(samples.count))
    }

    func testSearchTagsAndScalingOnTheVault() async throws {
        let library = LibraryModel()
        library.attach(vault)
        library.importSamples()
        await eventually("samples") { library.importState == .idle && library.totalCount > 0 }

        library.query = "soy sauce"
        await eventually("search") { library.results?.isEmpty == false }
        XCTAssertTrue(library.results!.contains { $0.slug == "chicken-adobo" })
        library.query = "zzzz-nothing"
        await eventually("no results") { library.results?.isEmpty == true }
        library.query = ""
        XCTAssertNil(library.results)

        let tag = try XCTUnwrap(library.tags.first)
        library.selectedTag = tag.name
        await eventually("tag filter") { library.recipes.count == Int(tag.count) }
        XCTAssertTrue(library.recipes.allSatisfy { $0.tags.contains(tag.name) })

        let id = try XCTUnwrap(library.recipes.first).id
        let linearResult = try await library.scale(id, factor: .multiplier(value: 2), rules: false)
        let linear = try XCTUnwrap(linearResult)
        XCTAssertFalse(linear.rulesApplied)
        let ruledResult = try await library.scale(id, factor: .multiplier(value: 2), rules: true)
        let ruled = try XCTUnwrap(ruledResult)
        XCTAssertTrue(ruled.rulesApplied)
    }

    func testOverlappingLoadsNeverShowACountTheListDisagreesWith() async throws {
        let library = LibraryModel()
        library.attach(vault)
        await eventually("ready") { library.phase == .ready }
        var mismatches: [String] = []
        // `@Published` emits before the value is stored; recipes are already
        // set by then.
        let watch = library.$totalCount.dropFirst().sink { count in
            if library.recipes.count != count { mismatches.append("\(count) vs \(library.recipes.count)") }
        }
        defer { watch.cancel() }
        for index in 0..<40 {
            _ = try vault.createRecipe(text: "---\ntitle: Dish \(index)\n---\nCook @rice{}.\n", slug: nil)
            library.reloadAll()
        }
        await eventually("all loaded") { library.totalCount == 40 && library.recipes.count == 40 }
        XCTAssertEqual(mismatches, [], "a superseded load published its count without its list")
    }

    /// Writes that land while a load is reading (a sample import, a sync apply)
    /// never leave the count ahead of the list it was published with.
    func testACountPublishedWhileWritesLandMatchesItsList() async throws {
        let library = LibraryModel()
        library.attach(vault)
        await eventually("ready") { library.phase == .ready }
        var mismatches: [String] = []
        let watch = library.$totalCount.dropFirst().sink { count in
            if library.recipes.count != count { mismatches.append("\(count) vs \(library.recipes.count)") }
        }
        defer { watch.cancel() }
        let vault = self.vault!
        let writer = Task.detached {
            for index in 0..<60 {
                _ = try vault.createRecipe(text: "---\ntitle: Dish \(index)\n---\nCook @rice{}.\n", slug: nil)
            }
        }
        let deadline = Date().addingTimeInterval(10)
        while try vault.countRecipes() < 60, Date() < deadline {
            library.reloadAll()
            try await Task.sleep(for: .milliseconds(1))
        }
        try await writer.value
        library.reloadAll()
        await eventually("all loaded") { library.totalCount == 60 && library.recipes.count == 60 }
        XCTAssertEqual(mismatches, [], "a load published a count its list doesn't show")
    }

    func testARelockDropsEverythingAndLateResultsAreIgnored() async throws {
        let library = LibraryModel()
        library.attach(vault)
        library.importSamples()
        await eventually("samples") { library.importState == .idle && library.totalCount > 0 }
        let id = try XCTUnwrap(library.recipes.first).id
        let photo = try vault.attachPhoto(recipeId: id, bytes: Self.tinyPNG)

        library.query = "a"
        library.detach()
        XCTAssertEqual(library.phase, .closed)
        XCTAssertTrue(library.recipes.isEmpty)
        XCTAssertTrue(library.tags.isEmpty)
        XCTAssertNil(library.results)
        XCTAssertEqual(library.totalCount, 0)
        // Work started after the relock returns nothing.
        let afterLock = try await library.detail(id)
        XCTAssertNil(afterLock)
        let asset = try XCTUnwrap(try vault.photos(recipeId: id).first).assetId
        let thumb = await library.thumbnail(recipeID: id, photoID: photo, assetID: asset)
        XCTAssertNil(thumb)
        try? await Task.sleep(for: .milliseconds(100))
        XCTAssertNil(library.results, "a search in flight never lands after relock")
        XCTAssertNil(try vault.photoThumbnail(photoId: photo), "no thumbnail was written after relock")
    }

    func testThumbnailsAreMadeInMemoryAndStoredInTheVault() async throws {
        let library = LibraryModel()
        library.attach(vault)
        let id = try vault.createRecipe(text: "---\ntitle: Toast\n---\nToast @bread{}.\n", slug: nil)
        let photo = try vault.attachPhoto(recipeId: id, bytes: Self.tinyPNG)
        library.reloadAll()
        await eventually("row") { library.recipes.first?.coverPhotoId == photo }

        let asset = try XCTUnwrap(library.recipes.first?.coverAssetId)
        let image = await library.thumbnail(recipeID: id, photoID: photo, assetID: asset)
        XCTAssertNotNil(image)
        let stored = try XCTUnwrap(try vault.photoThumbnail(photoId: photo))
        XCTAssertGreaterThan(stored.width, 0)
        // Bytes whose version isn't the one asked for (the image was replaced
        // since the row was read) are never shown or cached.
        let other = try vault.attachPhoto(recipeId: id, bytes: Self.tinyPNG + Data([0]))
        let otherAsset = try XCTUnwrap(try vault.photos(recipeId: id).first { $0.id == other }).assetId
        let mismatched = await library.photo(photo, assetID: otherAsset, maxPixels: 64)
        XCTAssertNil(mismatched)
        let matched = await library.photo(photo, assetID: asset, maxPixels: 64)
        XCTAssertNotNil(matched)
        let tmp = try FileManager.default.contentsOfDirectory(atPath: NSTemporaryDirectory())
        XCTAssertFalse(tmp.contains { $0.hasSuffix(".jpg") || $0.hasSuffix(".jpeg") }, "no image temp files")
    }

    func testWorkInFlightAcrossARelockNeverReachesTheNextSession() async throws {
        let library = LibraryModel()
        library.attach(vault)
        await eventually("ready") { library.phase == .ready }
        let id = try vault.createRecipe(text: "---\ntitle: Toast\n---\nToast.\n", slug: nil)
        let photo = try vault.attachPhoto(recipeId: id, bytes: Self.tinyPNG)
        let asset = try XCTUnwrap(try vault.photos(recipeId: id).first).assetId

        // Work that is running on the old session when the relock happens.
        let gate = DispatchSemaphore(value: 0)
        let seen = SeenVaults()
        let inFlight = Task { @MainActor in
            try await library.perform { vault, session -> String in
                gate.wait()
                seen.record(vault)
                _ = try session.admit {
                    try vault.setPhotoThumbnail(photoId: photo, assetId: asset, bytes: Data([1]), width: 1, height: 1)
                }
                return "late"
            }
        }
        try await Task.sleep(for: .milliseconds(50))

        // Relock and unlock a different vault while it waits.
        library.detach()
        let otherDir = directory.appendingPathComponent("other", isDirectory: true)
        try FileManager.default.createDirectory(at: otherDir, withIntermediateDirectories: true)
        let other = try FondVault.open(dataDir: otherDir.path, key: Data(repeating: 6, count: 32))
        defer { other.close() }
        library.attach(other)
        gate.signal()

        let result = try await inFlight.value
        XCTAssertNil(result, "a result from the ended session is dropped")
        XCTAssertTrue(seen.all.allSatisfy { $0 === vault }, "old work stays on its own vault")
        XCTAssertNil(try vault.photoThumbnail(photoId: photo), "an ended session admits no write")
        await eventually("new session") { library.phase == .ready }
        XCTAssertEqual(library.totalCount, 0, "the new session shows only its own vault")
    }

    func testASupersededSearchNeverLands() async throws {
        let library = LibraryModel()
        library.attach(vault)
        library.importSamples()
        await eventually("samples") { library.importState == .idle && library.totalCount > 0 }
        for text in ["s", "so", "soy", "soy s", "soy sa", "soy sau", "soy sauc"] { library.query = text }
        library.query = "zzzz-nothing"
        await eventually("latest search") { library.results?.isEmpty == true }
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertEqual(library.results?.isEmpty, true, "an earlier search never overwrites the latest")
    }

    /// A fond home with recipes, a photo, a same-name copy, and a link.
    private func makeFolder() throws -> URL {
        let root = directory.appendingPathComponent("home-\(UUID().uuidString)", isDirectory: true)
        let fm = FileManager.default
        try fm.createDirectory(at: root.appendingPathComponent("recipes/sides"), withIntermediateDirectories: true)
        try fm.createDirectory(at: root.appendingPathComponent("photos/ab"), withIntermediateDirectories: true)
        try Data("---\ntitle: Toast\nimage: photos/ab/cd.png\n---\nToast @bread{2%slices}.\n".utf8)
            .write(to: root.appendingPathComponent("recipes/toast.cook"))
        try Self.tinyPNG.write(to: root.appendingPathComponent("photos/ab/cd.png"))
        try Data("Simmer @water{1%l}.\n".utf8).write(to: root.appendingPathComponent("recipes/soup.cook"))
        try Data("Other toast.\n".utf8).write(to: root.appendingPathComponent("recipes/sides/toast.cook"))
        try Data([0xFF, 0xFE]).write(to: root.appendingPathComponent("recipes/bad.cook"))
        return root
    }

    private func preview(_ model: FolderImportModel) -> FolderImportModel.Plan? {
        if case .preview(let plan) = model.phase { return plan }
        return nil
    }

    private func summary(_ model: FolderImportModel) -> FolderImportModel.Summary? {
        if case .finished(let summary) = model.phase { return summary }
        return nil
    }

    func testAFolderPreviewsThenImportsWithPhotosOnce() async throws {
        let root = try makeFolder()
        let library = LibraryModel()
        library.attach(vault)
        await eventually("the empty library") { library.phase == .ready }
        let model = library.folderImport

        model.picked(.success(root))
        XCTAssertTrue(model.isPresented)
        await eventually("the preview") { self.preview(model) != nil }
        let plan = try XCTUnwrap(preview(model))
        XCTAssertTrue(plan.isHome)
        XCTAssertEqual(plan.new.map(\.displayPath), ["soup.cook", "toast.cook"])
        XCTAssertEqual(plan.sameName.map(\.displayPath), ["sides/toast.cook"])
        XCTAssertEqual(plan.problems.map(\.path), ["bad.cook"])
        XCTAssertEqual(model.selection.count, 2, "same-name copies are off by default")

        model.startImport()
        await eventually("the import") { self.summary(model) != nil }
        let done = try XCTUnwrap(summary(model))
        XCTAssertEqual(done.added, 2)
        XCTAssertEqual(done.photos, 1)
        XCTAssertTrue(done.problems.isEmpty)
        await eventually("the list") { library.totalCount == 2 }
        let toast = try XCTUnwrap(library.recipes.first { $0.title == "Toast" })
        XCTAssertNotNil(toast.coverPhotoId)

        // Again: everything is already there, and nothing is added.
        model.close()
        model.picked(.success(root))
        await eventually("the second preview") { self.preview(model) != nil }
        let again = try XCTUnwrap(preview(model))
        XCTAssertTrue(again.new.isEmpty)
        XCTAssertEqual(again.already.count, 2)
        XCTAssertEqual(again.sameName.count, 1)
        model.includedCopies = [again.sameName[0].path]
        model.startImport()
        await eventually("the copy") { self.summary(model) != nil }
        XCTAssertEqual(summary(model)?.added, 1)
        await eventually("the list") { library.totalCount == 3 }
        XCTAssertEqual(try vault.photos(recipeId: toast.id).count, 1, "photos aren't added twice")
    }

    func testARelockClosesTheImportAndForgetsTheFolder() async throws {
        let root = try makeFolder()
        let library = LibraryModel()
        library.attach(vault)
        await eventually("the empty library") { library.phase == .ready }
        let model = library.folderImport
        model.picked(.success(root))
        await eventually("the preview") { self.preview(model) != nil }

        library.detach()
        XCTAssertFalse(model.isPresented)
        XCTAssertEqual(model.phase, .idle)
        XCTAssertTrue(model.selection.isEmpty)
        model.startImport()
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertEqual(try vault.countRecipes(), 0, "nothing is written after a relock")
    }

    func testStopBeforeTheFirstWriteImportsNothing() async throws {
        let root = try makeFolder()
        let library = LibraryModel()
        library.attach(vault)
        await eventually("the empty library") { library.phase == .ready }
        let model = library.folderImport
        model.picked(.success(root))
        await eventually("the preview") { self.preview(model) != nil }

        model.startImport()
        model.stop()
        await eventually("the result") { self.summary(model) != nil }
        let done = try XCTUnwrap(summary(model))
        XCTAssertTrue(done.stopped)
        XCTAssertEqual(done.added, 0)
        XCTAssertEqual(try vault.countRecipes(), 0)
    }

    func testPhotosAreCheckedAndBigOnesDownsizedInMemory() throws {
        XCTAssertNil(FolderImportModel.storable(Data("not an image".utf8)))
        XCTAssertEqual(FolderImportModel.storable(Self.tinyPNG), Self.tinyPNG, "small images are kept as is")

        // A noisy 4000 × 3000 image as an uncompressed TIFF is over 10 MB.
        let width = 4000, height = 3000
        var pixels = [UInt8](repeating: 0, count: width * height * 4)
        var seed: UInt32 = 7
        for i in 0..<pixels.count {
            seed = seed &* 1_664_525 &+ 1_013_904_223
            pixels[i] = UInt8(truncatingIfNeeded: seed >> 24)
        }
        let context = try XCTUnwrap(CGContext(
            data: &pixels, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
            space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue))
        let image = try XCTUnwrap(context.makeImage())
        let data = NSMutableData()
        let destination = try XCTUnwrap(CGImageDestinationCreateWithData(data, "public.tiff" as CFString, 1, nil))
        CGImageDestinationAddImage(destination, image, nil)
        CGImageDestinationFinalize(destination)
        XCTAssertGreaterThan(data.length, FolderImportModel.maxStoredPhotoBytes)
        let stored = try XCTUnwrap(FolderImportModel.storable(data as Data))
        XCTAssertLessThanOrEqual(stored.count, FolderImportModel.maxStoredPhotoBytes)
    }

    /// A 4 × 4 olive PNG.
    static let tinyPNG: Data = {
        let width = 4, height = 4
        var pixels = [UInt8](repeating: 0, count: width * height * 4)
        for i in stride(from: 0, to: pixels.count, by: 4) {
            pixels[i] = 0x53; pixels[i + 1] = 0x69; pixels[i + 2] = 0x07; pixels[i + 3] = 0xFF
        }
        let context = CGContext(
            data: &pixels, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
            space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
        let image = context.makeImage()!
        let data = NSMutableData()
        let destination = CGImageDestinationCreateWithData(data, "public.png" as CFString, 1, nil)!
        CGImageDestinationAddImage(destination, image, nil)
        CGImageDestinationFinalize(destination)
        return data as Data
    }()
}

final class SeenVaults: @unchecked Sendable {
    private let lock = NSLock()
    private var vaults: [FondVault] = []
    func record(_ vault: FondVault) { lock.withLock { vaults.append(vault) } }
    var all: [FondVault] { lock.withLock { vaults } }
}

final class KitchenNumeralsTests: XCTestCase {
    func testFractionsBecomeGlyphs() {
        XCTAssertEqual(KitchenNumerals.typographic("1 1/2"), "1½")
        XCTAssertEqual(KitchenNumerals.typographic("5/8 to 3/4"), "⅝ to ¾")
        XCTAssertEqual(KitchenNumerals.typographic("2 1/3 to 3"), "2⅓ to 3")
        // No glyph, or not a fraction: unchanged.
        XCTAssertEqual(KitchenNumerals.typographic("3/16"), "3/16")
        XCTAssertEqual(KitchenNumerals.typographic("12"), "12")
        XCTAssertEqual(KitchenNumerals.typographic(""), "")
    }

    func testGlyphsAreSpokenAsWords() {
        XCTAssertEqual(KitchenNumerals.spoken("1½ tsp"), "1 and one half tsp")
        XCTAssertEqual(KitchenNumerals.spoken("⅝ to ¾ cup"), "five eighths to three quarters cup")
        XCTAssertEqual(KitchenNumerals.spoken("4 to 5"), "4 to 5")
    }
}
