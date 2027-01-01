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
///
/// The budget is 100 ms. On hosted CI (`FOND_PERF_NORMALIZE` set, passed as
/// `TEST_RUNNER_FOND_PERF_NORMALIZE`) it is scaled by how much slower the
/// runner is than the reference Mac, measured in the same run with
/// `referenceWorkload`, so the gate asks "would this be under 100 ms on the
/// reference Mac?" instead of failing on a slow shared runner (#245). Locally
/// and on devices the budget stays exactly 100 ms.
final class LibraryPerformanceTests: XCTestCase {
    private static let recipes = 3_000
    private static let budget: Double = 100 // ms
    /// Warm median of `referenceWorkload` on the reference Mac (Debug build,
    /// the configuration the tests run in). Re-measure it when the reference
    /// Mac or Xcode changes: run this test locally and read the printed
    /// "reference workload" line.
    private static let referenceMacMs: Double = 14.0 // Apple M4 Pro, Xcode 26, macOS 26; measured 2026-12-14

    /// Swift-only work shaped like receiving list rows: 3,000 records of
    /// strings and numbers, then sorted by title. It uses no fond code, so a
    /// regression in fond can't hide in the calibration.
    private static func referenceWorkload() -> Int {
        var rows: [(id: String, title: String, meta: String, tags: [String], minutes: Int)] = []
        rows.reserveCapacity(recipes)
        for i in 0..<recipes {
            rows.append((
                id: UUID().uuidString,
                title: "Recipe \((i * 7_919) % recipes) with chicken and lemon",
                meta: "\(10 + i % 120) min · Traditional Recipe",
                tags: ["dinner \(i % 7)", "quick \(i % 5)"],
                minutes: 10 + i % 120))
        }
        rows.sort { $0.title.localizedStandardCompare($1.title) == .orderedAscending }
        return rows.count
    }

    /// The budget for this run: 100 ms, or on hosted CI 100 ms times how much
    /// slower this runner is than the reference Mac (never less than 100 ms).
    private static func runBudget() -> Double {
        var samples: [Double] = []
        for _ in 0..<6 {
            let start = DispatchTime.now().uptimeNanoseconds
            XCTAssertEqual(referenceWorkload(), recipes)
            samples.append(Double(DispatchTime.now().uptimeNanoseconds - start) / 1_000_000)
        }
        samples.removeFirst()
        let median = samples.sorted()[samples.count / 2]
        let normalize = ProcessInfo.processInfo.environment["FOND_PERF_NORMALIZE"] != nil
        let scale = normalize ? max(1, median / referenceMacMs) : 1
        print(String(format: "N-09 reference workload: warm median %.1f ms (reference Mac %.1f ms); budget %.0f ms%@",
                     median, referenceMacMs, budget * scale, normalize ? " (scaled for this runner)" : ""))
        return budget * scale
    }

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

        let budget = Self.runBudget()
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
            XCTAssertLessThan(median, budget, "\(label) warm median \(median) ms")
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

        // The pantry (#189, SC-002): 500 live items, some out of stock, some
        // with details, plus 20 deleted; the recipe's ingredients among them.
        // An FFI benchmark on this machine; owner devices are measured by hand.
        var pantryIDs: [String] = []
        for i in 0..<517 {
            let name = i < proteins.count ? proteins[i] : "Pantry item \(i) \(tags[i % tags.count])"
            let id = try vault.pantryAdd(name: name).id
            pantryIDs.append(id)
            if i % 3 == 0 {
                _ = try vault.pantryEdit(id: id, edit: PantryEditDto(
                    name: nil, qty: .set(text: "\(1 + i % 4)"), unit: .set(text: "kg"), par: .set(text: "2"), expiry: .keep))
            }
            if i % 7 == 0, i >= proteins.count { _ = try vault.pantrySetPresent(id: id, present: false) }
        }
        for name in ["salt", "olive oil", "lemon"] { pantryIDs.append(try vault.pantryAdd(name: name).id) }
        for id in pantryIDs.dropFirst(proteins.count).prefix(20) { _ = try vault.pantryDelete(id: id) }
        try time("pantry list (500 items)") {
            XCTAssertEqual(try vault.pantryItems(includeDeleted: false).count, 500)
        }
        try time("recipe coverage (500 items)") {
            guard case .coverage(let found) = try vault.pantryCoverage(recipe: probe, expectedRevision: nil) else {
                return XCTFail("no coverage")
            }
            XCTAssertGreaterThan(found.covered, 0)
        }
        var present = true
        let toggled = pantryIDs[0]
        try time("pantry action (stock change)") {
            present.toggle()
            XCTAssertTrue(try vault.pantrySetPresent(id: toggled, present: present))
        }

        // Groceries (#190, SC-003): 300 items, half in the cart, some sharing
        // lines, some from recipes; a 30-ingredient recipe to add.
        let long = "---\ntitle: Everything Stew\nservings: 4\n---\n"
            + (0..<30).map { "Add @stew item \($0){\(1 + $0 % 5)%cups}." }.joined(separator: "\n\n") + "\n"
        let stew = try vault.createRecipe(text: long, slug: nil)
        var groceryIDs: [String] = []
        for i in 0..<250 {
            groceryIDs.append(try vault.groceryAdd(item: GroceryNewDto(
                name: "Grocery \(i % 200) \(tags[i % tags.count])", qty: "\(1 + i % 3)", unit: "kg")))
        }
        groceryIDs += try vault.groceryAddFromRecipe(recipe: probe, rows: (0..<50).map {
            GroceryNewDto(name: "Probe item \($0)", qty: "1/2", unit: "cup")
        })
        let cart = Array(groceryIDs.prefix(150))
        _ = try vault.grocerySetChecked(ids: cart, checked: true)
        try time("grocery list (300 items)") {
            XCTAssertGreaterThan(try vault.groceryList().inCart.count, 100)
        }
        var checked = false
        try time("grocery check") {
            checked.toggle()
            XCTAssertEqual(try vault.grocerySetChecked(ids: [groceryIDs[200]], checked: checked), 1)
        }
        try time("add to groceries (30 ingredients)") {
            guard case .review(_, let rows) = try vault.groceryReview(
                recipe: stew, expectedRevision: nil, scale: .toServings(servings: 6), rules: true) else {
                return XCTFail("no review")
            }
            let added = try vault.groceryAddFromRecipe(recipe: stew, rows: rows.map {
                GroceryNewDto(name: $0.name, qty: $0.qty, unit: $0.unit)
            })
            XCTAssertEqual(added.count, 30)
            _ = try vault.groceryDelete(ids: added)
        }
        try time("clear the cart (150 items)") {
            _ = try vault.groceryRestockCandidates(seen: cart)
            guard case .cleared(let ids) = try vault.groceryClearChecked(seen: cart, restock: []) else {
                return XCTFail("stale")
            }
            XCTAssertEqual(ids.count, 150)
            XCTAssertEqual(try vault.groceryRestore(ids: ids), 150)
        }

        // Meal plan (#191, SC-004): 1,000 entries over about five months, 14
        // recipes in the timed week (Monday 4 January 2027).
        var gregorian = Calendar(identifier: .gregorian)
        gregorian.timeZone = TimeZone(identifier: "UTC")!
        let monday = try XCTUnwrap(CalendarDay.date("2027-01-04", in: gregorian.timeZone))
        func day(_ offset: Int) -> String {
            CalendarDay.text(for: gregorian.date(byAdding: .day, value: offset, to: monday)!, in: gregorian.timeZone)
        }
        let week = (0..<7).map(day)
        let weekRecipes = [stew] + (1..<14).map { ids[$0 * 97] }
        for (i, recipe) in weekRecipes.enumerated() {
            _ = try vault.planAdd(recipe: recipe, date: week[i / 2], meal: i % 2 == 0 ? .dinner : .lunch)
        }
        for i in 0..<(1_000 - weekRecipes.count) {
            let offset = i % 2 == 0 ? -(i / 14 + 1) : 7 + i / 14
            _ = try vault.planAdd(recipe: ids[i % Self.recipes], date: day(offset), meal: MealDto.allCases[i % 4])
        }
        try time("plan week (1,000 entries)") {
            let shown = try vault.planWeek(day: week[2], firstWeekday: 2)
            XCTAssertEqual(shown.days.reduce(0) { $0 + $1.entryCount }, 14)
        }
        try time("plan add, move, and remove") {
            let id = try vault.planAdd(recipe: probe, date: week[3], meal: .breakfast)
            _ = try vault.planMove(id: id, date: week[4], meal: .snack)
            XCTAssertEqual(try vault.planRemove(ids: [id]), [id])
        }
        try time("week review and add to groceries (14 recipes)") {
            let choices = weekRecipes.map { PlanChoiceDto(recipe: $0, included: true, servings: nil) }
            let review = try vault.planGroceryReview(from: week[0], to: week[6], choices: choices)
            XCTAssertEqual(review.recipes.count, 14)
            guard case .added(let added) = try vault.planAddToGroceries(
                review: review, selected: review.lines.map(\.key)) else { return XCTFail("stale") }
            XCTAssertFalse(added.isEmpty)
            _ = try vault.groceryDelete(ids: added)
        }

        try refreshStaysOutOfTheWay(vault, probe: probe, budget: budget)
    }

    /// The projection refresh after an update (#265, spec 006 SC-002): this
    /// library was never checked, so a refresh is due. While it runs, a list,
    /// a search, and an edit each stay under the budget, and no vault call
    /// waits longer than one step, which may include a WAL checkpoint (50 ms,
    /// scaled like the budget; spec 006 plan, Revisions). It finishes within
    /// 10 s.
    private func refreshStaysOutOfTheWay(_ vault: FondVault, probe: String, budget: Double) throws {
        let stepLimit = 50 * budget / Self.budget
        let finished = DispatchSemaphore(value: 0)
        let outcome = SharedBox<Result<ProjectionRefreshDto, Error>?>(nil)
        let started = DispatchTime.now().uptimeNanoseconds
        DispatchQueue.global(qos: .utility).async {
            outcome.set(Result { try vault.refreshProjectionsIfDue() })
            finished.signal()
        }
        func ms(since start: UInt64) -> Double {
            Double(DispatchTime.now().uptimeNanoseconds - start) / 1_000_000
        }
        func during(_ label: String, _ body: () throws -> Void) rethrows {
            let start = DispatchTime.now().uptimeNanoseconds
            try body()
            let took = ms(since: start)
            print(String(format: "N-09 %@ during refresh: %.1f ms", label, took))
            XCTAssertLessThan(took, budget, "\(label) during the refresh took \(took) ms")
        }
        try during("list all") { XCTAssertGreaterThanOrEqual(try vault.listRecipes(tag: nil).count, Self.recipes) }
        try during("search common") { XCTAssertFalse(try vault.search(query: "chicken", tag: nil).isEmpty) }
        try during("edit") {
            let base = try XCTUnwrap(try vault.getRecipe(id: probe)).displayedRev
            let text = try XCTUnwrap(try vault.getRecipe(id: probe)).text + "\nRest before serving.\n"
            _ = try vault.saveRecipeText(id: probe, baseRev: base, text: text)
        }
        var longestWait = 0.0
        var probes = 0
        while finished.wait(timeout: .now() + .milliseconds(2)) == .timedOut {
            let start = DispatchTime.now().uptimeNanoseconds
            _ = try vault.countRecipes()
            longestWait = max(longestWait, ms(since: start))
            probes += 1
            XCTAssertLessThan(ms(since: started), 10_000, "the refresh takes under 10 s")
        }
        let total = ms(since: started)
        print(String(format: "N-09 projection refresh: %.0f ms in all; longest wait for the vault %.1f ms over %d calls",
                     total, longestWait, probes))
        guard case .success(.refreshed(let projected, _)) = outcome.get() else {
            return XCTFail("the refresh didn't run: \(String(describing: outcome.get()))")
        }
        XCTAssertGreaterThanOrEqual(projected, UInt64(Self.recipes))
        XCTAssertGreaterThan(probes, 0, "the refresh outlasted the probes")
        XCTAssertLessThan(longestWait, stepLimit, "a vault call waited \(longestWait) ms behind a refresh step")
        XCTAssertLessThan(total, 10_000)
    }
}

/// A value shared with a background queue.
private final class SharedBox<Value>: @unchecked Sendable {
    private let lock = NSLock()
    private var value: Value
    init(_ value: Value) { self.value = value }
    func set(_ new: Value) { lock.withLock { value = new } }
    func get() -> Value { lock.withLock { value } }
}
