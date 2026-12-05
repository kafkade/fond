import CoreGraphics
import FondKit
import ImageIO
import XCTest
@testable import Fond

/// The recipe editor on a real keyed vault (#181): lossless saves, staged
/// photos, stale edits, relock, Recently Deleted, and photo locations.
@MainActor
final class RecipeEditorTests: XCTestCase {
    private var directory: URL!
    private var vault: FondVault!
    private var library: LibraryModel!

    private let text = "---\ntitle: Toast\nx-oven: 200C   \nservings: 2\n---\n\nToast @bread{2%slices}.\n\n\n-- keep\n\nSpread @butter{1%tbsp}.\n"

    override func setUp() async throws {
        directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("fond-editor-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        vault = try FondVault.open(dataDir: directory.path, key: Data(repeating: 6, count: 32))
        library = LibraryModel()
        library.attach(vault)
        await eventually("the library") { self.library.phase == .ready }
    }

    override func tearDown() async throws {
        library.detach()
        vault?.close()
        try? FileManager.default.removeItem(at: directory)
    }

    private func eventually(_ what: String, timeout: TimeInterval = 10, _ condition: () -> Bool) async {
        let deadline = Date().addingTimeInterval(timeout)
        while !condition() {
            if Date() > deadline { return XCTFail("timed out waiting for \(what)") }
            try? await Task.sleep(for: .milliseconds(10))
        }
    }

    private func editor(_ id: String) async -> RecipeEditorModel {
        let model = RecipeEditorModel(request: .edit(recipeID: id), library: library)
        await model.load()
        XCTAssertEqual(model.phase, .ready)
        return model
    }

    func testAFieldEditChangesOnlyThatLineAndModeSwitchesKeepBytes() async throws {
        let id = try vault.createRecipe(text: text, slug: "toast")
        let model = await editor(id)
        XCTAssertFalse(model.hasChanges)

        // Switching to Cooklang and back without typing changes nothing.
        model.mode = .cooklang
        XCTAssertEqual(Array(model.text.utf8), Array(text.utf8))
        model.mode = .form
        XCTAssertFalse(model.hasChanges)

        model.fields.servings.value = "4"
        XCTAssertTrue(model.hasChanges)
        let result = try await model.save()
        XCTAssertEqual(result, .saved(recipeID: id))
        let saved = try XCTUnwrap(vault.getRecipe(id: id)).text
        XCTAssertEqual(saved, text.replacingOccurrences(of: "servings: 2", with: "servings: 4"))
    }

    func testANewRecipeWithAPhotoIsOneChangeAndCancelWritesNothing() async throws {
        let model = RecipeEditorModel(request: .new, library: library)
        await model.load()
        XCTAssertFalse(model.canSave, "a new recipe needs a title")
        model.fields.title.value = "Rice"
        model.fields.blocks[0].text = "Simmer @rice{1%cup}."
        UserDefaults.standard.set(PhotoLocation.Policy.keep.rawValue, forKey: PhotoLocation.policyKey)
        defer { UserDefaults.standard.removeObject(forKey: PhotoLocation.policyKey) }
        await model.addPhoto(Self.jpeg(gps: false))
        XCTAssertEqual(model.photos.count, 1)
        guard case .saved(let id) = try await model.save() else { return XCTFail("saved") }
        XCTAssertEqual(try vault.photos(recipeId: id).count, 1)
        XCTAssertEqual(try vault.listRecipes(tag: nil).first?.title, "Rice")

        // An abandoned draft writes nothing.
        let abandoned = RecipeEditorModel(request: .new, library: library)
        await abandoned.load()
        abandoned.fields.title.value = "Never saved"
        XCTAssertEqual(try vault.countRecipes(), 1)
    }

    func testPhotosChangedElsewhereRefuseTheSaveAndKeepTheDraft() async throws {
        let id = try vault.createRecipeWithPhotos(text: text, photos: [Self.jpeg(gps: false)])
        let model = await editor(id)
        model.removePhoto(model.photos[0].id)
        model.fields.title.value = "Toast for two"
        // Another window replaces the photo meanwhile.
        let photo = try vault.photos(recipeId: id)[0]
        _ = try vault.replacePhotoIf(photoId: photo.id, expectedAssetId: photo.assetId, bytes: Self.jpeg(gps: false))
        do {
            _ = try await model.save()
            XCTFail("stale photos must refuse the save")
        } catch RecipeEditorModel.EditorError.stalePhotos {}
        XCTAssertEqual(try XCTUnwrap(vault.getRecipe(id: id)).text, text, "nothing written")
        XCTAssertEqual(model.fields.title.value, "Toast for two", "draft kept")
        XCTAssertNotNil(model.notice)
    }

    func testARelockEndsTheEditor() async throws {
        let id = try vault.createRecipe(text: text, slug: "toast")
        let model = await editor(id)
        model.fields.title.value = "Changed"
        library.detach()
        XCTAssertFalse(model.isLive)
        XCTAssertFalse(model.canSave)
        do {
            _ = try await model.save()
            XCTFail("a relocked editor can't save")
        } catch {}
        XCTAssertEqual(try XCTUnwrap(vault.getRecipe(id: id)).text, text)
    }

    func testDeleteAndRestoreThroughTheLibrary() async throws {
        let id = try vault.createRecipeWithPhotos(text: text, photos: [Self.jpeg(gps: false)])
        library.reloadAll()
        try await library.delete(id)
        await eventually("Recently Deleted") { self.library.deleted.map(\.id) == [id] }
        let outcome = try await library.restore(id)
        XCTAssertEqual(outcome?.photosRestored, 1)
        await eventually("restored") { self.library.deleted.isEmpty }
        XCTAssertEqual(try vault.photos(recipeId: id).count, 1)

        // The two-step path (offered when one change is too large) restores
        // the text, then each photo, and leaves nothing pending.
        try await library.delete(id)
        let steps = try await library.restore(id, inSteps: true)
        XCTAssertEqual(steps?.photosRestored, 1)
        let pending = await library.restorablePhotos(id)
        XCTAssertEqual(pending?.present, 0)
        XCTAssertEqual(try vault.photos(recipeId: id).count, 1)
    }

    func testAPhotoRestoreFromAnEndedSessionWritesNothingInTheNextOne() async throws {
        let id = try vault.createRecipeWithPhotos(text: text, photos: [Self.jpeg(gps: false)])
        try vault.deleteRecipe(id: id)
        _ = try vault.restoreRecipeText(id: id)
        let old = try XCTUnwrap(library.currentSession)
        // Relock, then unlock again.
        library.detach()
        library.attach(vault)
        await eventually("the new session") { self.library.phase == .ready }
        let restored = try await library.restorePhotos(id, in: old)
        XCTAssertEqual(restored, 0)
        XCTAssertEqual(try vault.restorablePhotos(id: id).present, 1, "only an explicit restore continues")
        let resumed = try await library.restorePhotos(id)
        XCTAssertEqual(resumed, 1)
    }

    func testRemovingLocationClearsGPSAndPlaceNamesAndKeepsOrientation() throws {
        let located = Self.jpeg(gps: true, orientation: 6)
        XCTAssertEqual(PhotoLocation.hasLocation(located), true)
        XCTAssertEqual(PhotoLocation.hasLocation(Self.jpeg(gps: false)), false)
        XCTAssertNil(PhotoLocation.hasLocation(Data("not an image".utf8)))

        let clean = try XCTUnwrap(PhotoLocation.removingLocation(located))
        XCTAssertEqual(PhotoLocation.hasLocation(clean), false)
        let source = try XCTUnwrap(CGImageSourceCreateWithData(clean as CFData, nil))
        let props = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any] ?? [:]
        let orientation = props[kCGImagePropertyOrientation] as? Int
        // Either kept as a tag (lossless copy) or applied to the pixels.
        if let orientation {
            XCTAssertEqual(orientation, 6)
        } else {
            XCTAssertEqual(props[kCGImagePropertyPixelWidth] as? Int, 2)
        }
        XCTAssertNil(PhotoLocation.removingLocation(Data("nope".utf8)))
    }

    func testAReplacementForARemovedPhotoIsDroppedAndSaveWaitsForPhotos() async throws {
        let id = try vault.createRecipeWithPhotos(text: text, photos: [Self.jpeg(gps: false)])
        let model = await editor(id)
        UserDefaults.standard.set(PhotoLocation.Policy.keep.rawValue, forKey: PhotoLocation.policyKey)
        defer { UserDefaults.standard.removeObject(forKey: PhotoLocation.policyKey) }
        let target = model.photos[0].id
        model.removePhoto(target)
        await model.addPhoto(Self.jpeg(gps: false), replacing: target)
        XCTAssertTrue(model.photos.isEmpty, "never added as a new photo")
        XCTAssertNotNil(model.notice)

        // A photo still loading blocks Save until it's ready.
        model.fields.title.value = "Toast again"
        let jpeg = Self.jpeg(gps: false)
        model.addPhoto(loading: {
            try? await Task.sleep(for: .milliseconds(300))
            return jpeg
        })
        XCTAssertFalse(model.canSave)
        await eventually("the photo") { model.preparingPhotos == 0 && model.photos.count == 1 }
        XCTAssertTrue(model.canSave)

        // Discarding drops photo work still in flight.
        model.addPhoto(loading: {
            try? await Task.sleep(for: .milliseconds(300))
            return jpeg
        })
        model.discard()
        try await Task.sleep(for: .milliseconds(500))
        XCTAssertEqual(model.photos.count, 1)
    }

    func testLocationInXMPUnderAnyPrefixIsFoundAndRemoved() throws {
        let width = 4, height = 2
        var pixels = [UInt8](repeating: 0x40, count: width * height * 4)
        let context = try XCTUnwrap(CGContext(
            data: &pixels, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
            space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue))
        let image = try XCTUnwrap(context.makeImage())
        let metadata = CGImageMetadataCreateMutable()
        let uri = "http://ns.adobe.com/photoshop/1.0/" as CFString
        XCTAssertTrue(CGImageMetadataRegisterNamespaceForPrefix(metadata, uri, "zz" as CFString, nil))
        XCTAssertTrue(CGImageMetadataSetValueWithPath(metadata, nil, "zz:City" as CFString, "Cupertino" as CFString))
        let data = NSMutableData()
        let destination = try XCTUnwrap(CGImageDestinationCreateWithData(data, "public.jpeg" as CFString, 1, nil))
        CGImageDestinationAddImageAndMetadata(destination, image, metadata, nil)
        XCTAssertTrue(CGImageDestinationFinalize(destination))
        XCTAssertEqual(PhotoLocation.hasLocation(data as Data), true)
        let clean = try XCTUnwrap(PhotoLocation.removingLocation(data as Data))
        XCTAssertEqual(PhotoLocation.hasLocation(clean), false)
    }

    func testChangingTheLocationSettingExplainsExistingPhotos() {
        XCTAssertNotNil(SettingsView.notice(from: "remove", to: "keep"))
        XCTAssertNotNil(SettingsView.notice(from: "ask", to: "remove"))
        XCTAssertNil(SettingsView.notice(from: "keep", to: "keep"))
    }

    /// A 4 × 2 JPEG, optionally with a GPS position and a city.
    static func jpeg(gps: Bool, orientation: Int = 1) -> Data {
        let width = 4, height = 2
        var pixels = [UInt8](repeating: 0x80, count: width * height * 4)
        let context = CGContext(
            data: &pixels, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
            space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)!
        let image = context.makeImage()!
        let data = NSMutableData()
        let destination = CGImageDestinationCreateWithData(data, "public.jpeg" as CFString, 1, nil)!
        var props: [CFString: Any] = [kCGImagePropertyOrientation: orientation]
        if gps {
            props[kCGImagePropertyGPSDictionary] = [
                kCGImagePropertyGPSLatitude: 37.33, kCGImagePropertyGPSLatitudeRef: "N",
                kCGImagePropertyGPSLongitude: 122.03, kCGImagePropertyGPSLongitudeRef: "W",
            ]
            props[kCGImagePropertyIPTCDictionary] = [kCGImagePropertyIPTCCity: "Cupertino"]
        }
        CGImageDestinationAddImage(destination, image, props as CFDictionary)
        CGImageDestinationFinalize(destination)
        return data as Data
    }
}
