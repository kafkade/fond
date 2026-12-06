import FondKit
import XCTest
@testable import Fond

/// N-09 on the release-built Rust library: lists, search, tag filter, recipe
/// detail, scaling, and a recipe's history stay under 100 ms with 3,000
/// recipes, 3,000 photos, and about 10,000 notes, ratings, and cook logs
/// (lists show each recipe's rating and last cook, #183).
///
/// Calls go through the real FFI on a keyed vault. Warm medians are the gate;
/// cold (first-call) timings are printed. The owner-device measurement with the
/// full fixture (including 20,000 activity records, which browse never queries)
/// is #199 / #218.
final class LibraryPerformanceTests: XCTestCase {
    private static let recipes = 3_000
    private static let budget: Double = 100 // ms

    func testBrowseStaysUnderBudgetWith3000Recipes() throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("fond-perf-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let vault = try FondVault.open(dataDir: directory.path, key: Data(repeating: 3, count: 32))
        defer { vault.close() }

        let tags = ["quick", "dinner", "baking", "soup", "vegetarian", "thai", "filipino", "dessert", "breakfast", "grill"]
        let proteins = ["chicken", "tofu", "beef", "salmon", "lentils", "eggs", "pork", "mushrooms"]
        var ids: [String] = []
        ids.reserveCapacity(Self.recipes)
        let photo = LibraryModelTests.tinyPNG + Data(repeating: 0, count: 2_048)
        for i in 0..<Self.recipes {
            let protein = proteins[i % proteins.count]
            let text = """
                ---
                title: Recipe \(i) with \(protein)
                servings: 4
                total time: \(10 + i % 120) min
                tags: [\(tags[i % tags.count]), \(tags[(i / 7) % tags.count])]
                ---
                Season @\(protein){500%g} with @salt{1%tsp} and @black pepper{}.

                Cook in a #pan{} with @olive oil{2%tbsp} for ~{\(5 + i % 30)%minutes}.

                Finish with @lemon{1} and serve.

                """
            let id = try vault.createRecipe(text: text, slug: nil)
            ids.append(id)
            _ = try vault.attachPhoto(recipeId: id, bytes: photo)
        }
        let probe = ids[Self.recipes / 2]
        // History: most recipes rated (some cleared), cook logs skewed toward
        // one recipe, some deleted, and notes.
        for (i, id) in ids.enumerated() where i % 5 != 0 {
            _ = try vault.setRating(recipe: id, score: UInt8(1 + i % 5))
            if i % 17 == 0 { _ = try vault.setRating(recipe: id, score: nil) }
        }
        for i in 0..<6_000 {
            let recipe = i < 1_000 ? probe : ids[i % Self.recipes]
            let log = newRecordId()
            let start = Int64(1_700_000_000 + i * 3_600)
            _ = try vault.logCook(id: log, recipe: recipe, input: CookLogInputDto(
                started: start, finished: start + 2_700, stepsDone: 3, stepsTotal: 3, notes: nil))
            if i % 9 == 0 { _ = try vault.deleteCookLog(id: log) }
        }
        for i in 0..<1_000 {
            _ = try vault.addNote(recipe: ids[i * 3], body: "Note \(i): less salt, more lemon.")
        }

        func time(_ label: String, _ body: () throws -> Void) rethrows {
            var samples: [Double] = []
            for _ in 0..<6 {
                let start = DispatchTime.now().uptimeNanoseconds
                try body()
                samples.append(Double(DispatchTime.now().uptimeNanoseconds - start) / 1_000_000)
            }
            let cold = samples.removeFirst()
            let median = samples.sorted()[samples.count / 2]
            print(String(format: "N-09 %@: cold %.1f ms, warm median %.1f ms", label, cold, median))
            XCTAssertLessThan(median, Self.budget, "\(label) warm median \(median) ms")
        }

        try time("list all") { XCTAssertEqual(try vault.listRecipes(tag: nil).count, Self.recipes) }
        try time("list tags") { XCTAssertEqual(try vault.listTags().count, tags.count) }
        try time("list by tag") { XCTAssertFalse(try vault.listRecipes(tag: "soup").isEmpty) }
        try time("search common") { XCTAssertFalse(try vault.search(query: "chicken", tag: nil).isEmpty) }
        try time("search common in tag") { _ = try vault.search(query: "salt", tag: "dinner") }
        try time("search rare") { XCTAssertFalse(try vault.search(query: "\"Recipe 2999\"", tag: nil).isEmpty) }
        try time("recipe detail") { XCTAssertNotNil(try vault.getRecipeDetail(id: probe)) }
        try time("recipe history (1,000 cooks)") {
            XCTAssertGreaterThan(try XCTUnwrap(try vault.recipeJournal(recipe: probe)).cooks.count, 800)
        }
        try time("scale with rules") {
            _ = try vault.scaleRecipe(id: probe, factor: .toServings(servings: 6), rules: true)
        }
        let cover = try XCTUnwrap(try vault.listRecipes(tag: nil).first?.coverPhotoId)
        try time("cover thumbnail decode") {
            let photo = try XCTUnwrap(try vault.photoBytes(photoId: cover))
            XCTAssertNotNil(PhotoCodec.image(from: photo.bytes, maxPixels: PhotoCodec.thumbnailPixels))
        }
    }
}
