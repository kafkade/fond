import FondKit
import XCTest
@testable import Fond

/// The pantry through the library on a real keyed vault (#189).
@MainActor
final class PantryTests: XCTestCase {
    private var directory: URL!
    private var vault: FondVault!
    private var library: LibraryModel!
    private var pantry: PantryModel { library.pantry }

    override func setUp() async throws {
        directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("fond-pantry-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        vault = try FondVault.open(dataDir: directory.path, key: Data(repeating: 9, count: 32))
        library = LibraryModel()
        library.attach(vault)
        await wait("the pantry") { self.library.phase == .ready && self.pantry.loaded }
    }

    override func tearDown() async throws {
        library.detach()
        vault?.close()
        try? FileManager.default.removeItem(at: directory)
    }

    private func wait(_ what: String, _ condition: () -> Bool) async {
        let deadline = Date().addingTimeInterval(10)
        while !condition() {
            if Date() > deadline { return XCTFail("timed out waiting for \(what)") }
            try? await Task.sleep(for: .milliseconds(10))
        }
    }

    private func names(_ items: [PantryItemDto]) -> [String] { items.map(\.name) }

    func testOutItemsLeadAndStockChangesMoveThem() async throws {
        for name in ["Eggs", "Milk", "Butter"] { try await pantry.add(name) }
        await wait("three items") { self.pantry.items.count == 3 }
        XCTAssertEqual(names(pantry.inStock), ["Butter", "Eggs", "Milk"])
        XCTAssertTrue(pantry.out.isEmpty)

        let milk = try XCTUnwrap(pantry.items.first { $0.name == "Milk" })
        try await pantry.setPresent(milk.id, false)
        await wait("Milk out") { self.pantry.out.count == 1 }
        XCTAssertEqual(names(pantry.out), ["Milk"])
        XCTAssertEqual(names(pantry.inStock), ["Butter", "Eggs"])

        try await pantry.setPresent(milk.id, true)
        await wait("Milk back") { self.pantry.out.isEmpty }
    }

    func testDuplicateNamesAreOneItemAndReAddingADeletedNameRevivesIt() async throws {
        let first = try await XCTUnwrapAsync(await pantry.add("Eggs"))
        let again = try await XCTUnwrapAsync(await pantry.add("  EGGS "))
        XCTAssertEqual(again.id, first.id)
        XCTAssertEqual(again.outcome, .restocked)
        let edit = PantryEditDto(name: nil, qty: .set(text: "6"), unit: .keep, par: .keep, expiry: .keep)
        try await pantry.edit(first.id, edit)
        try await pantry.delete(first.id)
        await wait("deleted") { self.pantry.items.isEmpty && self.pantry.deleted.count == 1 }

        let revived = try await XCTUnwrapAsync(await pantry.add("eggs"))
        XCTAssertEqual(revived.id, first.id)
        XCTAssertEqual(revived.outcome, .revived)
        await wait("revived") { self.pantry.items.count == 1 }
        XCTAssertNil(pantry.items.first?.qty, "re-adding clears details")
    }

    /// #264: a use-by date picked on a device set to the Buddhist or Japanese
    /// calendar is stored as the Gregorian day, and reads back as that day.
    func testUseByDatesAreStoredInTheGregorianCalendarWhateverTheDeviceShows() async throws {
        let id = try await XCTUnwrapAsync(await pantry.add("Yeast")).id
        let zone = TimeZone.autoupdatingCurrent
        for (calendarID, year) in [(Calendar.Identifier.buddhist, 2570), (.japanese, 9)] {
            var calendar = Calendar(identifier: calendarID)
            calendar.timeZone = zone
            // 2 March 2027, as that calendar numbers it (Buddhist 2570, Reiwa 9).
            var parts = DateComponents(year: year, month: 3, day: 2, hour: 9)
            if calendarID == .japanese { parts.era = 236 }
            let picked = try XCTUnwrap(calendar.date(from: parts), "\(calendarID)")
            XCTAssertEqual(pantryDateText(picked, in: zone), "2027-03-02", "\(calendarID)")

            try await pantry.edit(id, PantryEditDto(
                name: nil, qty: .keep, unit: .keep, par: .keep, expiry: .set(text: pantryDateText(picked, in: zone))))
            await wait("saved") { self.pantry.item(id)?.expiry == "2027-03-02" }
            let read = try XCTUnwrap(pantry.item(id)?.useByDate)
            XCTAssertEqual(calendar.dateComponents([.year, .month, .day], from: read).day, 2, "\(calendarID)")
            XCTAssertEqual(calendar.component(.year, from: read), year, "shown in the device's own calendar")
        }
        XCTAssertNil(PantryItemDto(id: "", name: "", present: true, qty: nil, unit: nil, par: nil,
                                   expiry: "2569-02-30", deleted: false, updated: 0).useByDate,
                     "a date that isn't real has none")
    }

    func testDetailsAndUseByDateSaveAndRestoreKeepsThem() async throws {
        let id = try await XCTUnwrapAsync(await pantry.add("Flour")).id
        let day = try XCTUnwrap(Calendar.current.date(from: DateComponents(year: 2027, month: 3, day: 2, hour: 12)))
        let edit = PantryEditDto(
            name: nil, qty: .set(text: "1 1/2"), unit: .set(text: "kg"), par: .set(text: "2"),
            expiry: .set(text: pantryDateText(day)))
        try await pantry.edit(id, edit)
        await wait("details") { self.pantry.item(id)?.qty == "1 1/2" }
        let item = try XCTUnwrap(pantry.item(id))
        XCTAssertEqual(item.expiry, "2027-03-02")
        XCTAssertEqual(item.useByDate.map { Calendar.current.component(.day, from: $0) }, 2)
        XCTAssertEqual(KitchenNumerals.typographic("1 1/2 kg"), "1½ kg")

        try await pantry.delete(id)
        try await pantry.restore(id)
        await wait("restored") { self.pantry.item(id)?.deleted == false }
        XCTAssertEqual(pantry.item(id)?.par, "2")
    }

    func testRenameMovesTheItemAndRefusesALiveName() async throws {
        let eggs = try await XCTUnwrapAsync(await pantry.add("Eggs")).id
        try await pantry.add("Milk")
        let refused = try await pantry.rename(eggs, to: "milk")
        guard case .targetExists = refused else { return XCTFail("expected TargetExists, got \(String(describing: refused))") }
        let renamed = try await pantry.rename(eggs, to: "Free-range eggs")
        guard case .renamed(let id) = renamed else { return XCTFail("not renamed") }
        await wait("renamed") { self.pantry.item(id)?.name == "Free-range eggs" }
        XCTAssertEqual(names(pantry.items), ["Free-range eggs", "Milk"])
        XCTAssertEqual(names(pantry.deleted), ["Eggs"])
    }

    func testRelockForgetsThePantryAndALaterWriteIsDropped() async throws {
        try await pantry.add("Eggs")
        await wait("one item") { self.pantry.items.count == 1 }
        library.detach()
        XCTAssertTrue(pantry.items.isEmpty)
        XCTAssertFalse(pantry.loaded)
        let late = try await pantry.add("Milk")
        XCTAssertNil(late, "no session, nothing written")
    }

    // MARK: - Coverage (US2, FR-006, FR-007, SC-003)

    private func newRecipe(_ body: String) throws -> String {
        try vault.createRecipe(text: "---\ntitle: Coverage \(UUID().uuidString)\n---\n\(body)\n", slug: nil)
    }

    /// The live pantry is exactly `names`, in stock; their IDs by name.
    @discardableResult
    private func stock(_ names: [String]) throws -> [String: String] {
        for item in try vault.pantryItems(includeDeleted: false) { _ = try vault.pantryDelete(id: item.id) }
        var ids: [String: String] = [:]
        for name in names { ids[name] = try vault.pantryAdd(name: name).id }
        return ids
    }

    private func coverage(_ recipe: String, file: StaticString = #filePath, line: UInt = #line) throws -> PantryCoverageDto {
        guard case .coverage(let found) = try vault.pantryCoverage(recipe: recipe, expectedRevision: nil) else {
            XCTFail("no coverage", file: file, line: line)
            throw CancellationError()
        }
        return found
    }

    /// The `fond-core` table (T027) through `FondVault.pantryCoverage`: the
    /// same matches, counts, and percentages on this platform.
    func testCoverageFollowsTheSharedRule() throws {
        struct Case {
            let what: String
            let pantry: [String]
            let body: String
            let matched: [String?]
            let total: UInt32, covered: UInt32, percent: UInt8?
        }
        let things = (0..<9).map { "@thing\($0){}" }.joined(separator: " ")
        let cases = [
            Case(what: "exact and phrase, both directions", pantry: ["Olive Oil", "chicken thighs", "Salt"],
                 body: "Mix @extra-virgin olive oil{1%tbsp}, @chicken{}, @salt{}, and @saffron{}.",
                 matched: ["Olive Oil", "chicken thighs", "Salt", nil], total: 4, covered: 3, percent: 75),
            Case(what: "preparation words as whole words", pantry: ["garlic", "beef", "groundnut oil"],
                 body: "Add @garlic finely minced{}, @ground beef{}, @groundnut oil{}, @black pepper to taste{}.",
                 matched: ["garlic", "beef", "groundnut oil", nil], total: 4, covered: 3, percent: 75),
            Case(what: "exact beats phrase", pantry: ["oil", "olive oil"], body: "Use @olive oil{}.",
                 matched: ["olive oil"], total: 1, covered: 1, percent: 100),
            Case(what: "longer phrase wins", pantry: ["oil", "olive oil"], body: "Use @extra virgin olive oil{}.",
                 matched: ["olive oil"], total: 1, covered: 1, percent: 100),
            Case(what: "smaller name wins", pantry: ["chicken wings", "chicken thighs"], body: "Roast @chicken{}.",
                 matched: ["chicken thighs"], total: 1, covered: 1, percent: 100),
            Case(what: "optional shown, not counted", pantry: ["eggs", "chives"],
                 body: "Scramble @eggs{3}, top with @?chives{} and @?parsley{}.",
                 matched: ["eggs", "chives", nil], total: 1, covered: 1, percent: 100),
            Case(what: "rounds down", pantry: (0..<7).map { "thing\($0)" }, body: "Use \(things).",
                 matched: (0..<9).map { $0 < 7 ? "thing\($0)" : nil }, total: 9, covered: 7, percent: 77),
            Case(what: "nothing stocked", pantry: [], body: "Whisk @flour{} and @milk{}.",
                 matched: [nil, nil], total: 2, covered: 0, percent: 0),
            Case(what: "no ingredients", pantry: ["salt"], body: "Boil water.",
                 matched: [], total: 0, covered: 0, percent: nil),
            Case(what: "only optional", pantry: ["chives"], body: "Garnish with @?chives{}.",
                 matched: ["chives"], total: 0, covered: 0, percent: nil),
            Case(what: "non-Latin and accented", pantry: ["Miso blanco", "味噌", "Crème fraîche"],
                 body: "Stir @味噌{} into @CRÈME FRAÎCHE{} and serve with @ψωμί{}.",
                 matched: ["味噌", "Crème fraîche", nil], total: 3, covered: 2, percent: 66),
        ]
        for c in cases {
            let ids = try stock(c.pantry)
            let found = try coverage(try newRecipe(c.body))
            XCTAssertEqual(found.ingredients.map(\.matchedName), c.matched, c.what)
            XCTAssertEqual(found.ingredients.map(\.matchedId), c.matched.map { $0.flatMap { ids[$0] } }, c.what)
            XCTAssertEqual([found.total, found.covered], [c.total, c.covered], c.what)
            XCTAssertEqual(found.percent, c.percent, c.what)
        }
    }

    func testEqualNamesAfterNormalizingGoToTheSmallerID() throws {
        let ids = try stock(["Fresh basil", "basil!"])
        let found = try coverage(try newRecipe("Tear @basil{}."))
        XCTAssertEqual(found.ingredients.first?.matchedId, ids.values.min())
    }

    func testOutOfStockAndDeletedItemsNeverCover() throws {
        let ids = try stock(["Eggs", "Butter"])
        let recipe = try newRecipe("Fry @eggs{2} in @butter{}.")
        _ = try vault.pantrySetPresent(id: try XCTUnwrap(ids["Eggs"]), present: false)
        _ = try vault.pantryDelete(id: try XCTUnwrap(ids["Butter"]))
        let found = try coverage(recipe)
        XCTAssertEqual(found.ingredients.map(\.matchedName), [nil, nil])
        XCTAssertEqual(found.percent, 0)
    }

    /// Acceptance scenario 4: the shown coverage follows pantry changes on
    /// its own, without the screen asking again.
    func testShownCoverageFollowsThePantry() async throws {
        let recipe = try newRecipe("Cook @eggs{3} in @butter{} with @salt{}.")
        let revision = try XCTUnwrap(try vault.getRecipe(id: recipe)).displayedRev
        let eggs = try await XCTUnwrapAsync(await pantry.add("Eggs")).id
        let model = RecipeCoverageModel(library: library)
        model.show(recipeID: recipe, revision: revision)
        await wait("1 of 3") { model.coverage?.covered == 1 }

        let before = pantry.changeToken
        try await pantry.add("Butter")
        XCTAssertGreaterThan(pantry.changeToken, before, "a committed write signals at once")
        await wait("2 of 3") { model.coverage?.covered == 2 }
        try await pantry.setPresent(eggs, false)
        await wait("eggs out") { model.coverage?.covered == 1 && model.coverage?.ingredients[0].matchedName == nil }

        // A change the pantry model didn't make shows after a library reload.
        _ = try vault.pantryAdd(name: "Salt")
        library.reloadAll()
        await wait("salt") { model.coverage?.covered == 2 }
    }

    func testCoverageIsOnlyEverForTheShownRevision() async throws {
        let recipe = try newRecipe("Fry @eggs{2}.")
        let first = try XCTUnwrap(try vault.getRecipe(id: recipe)).displayedRev
        try stock(["Eggs"])
        let model = RecipeCoverageModel(library: library)
        model.show(recipeID: recipe, revision: first)
        await wait("first") { model.coverage?.revision == first }

        _ = try vault.saveRecipeText(id: recipe, baseRev: first, text: "---\ntitle: Milk\n---\nWarm @milk{}.\n")
        let second = try XCTUnwrap(try vault.getRecipe(id: recipe)).displayedRev
        // Asked again for the old revision: Changed, so nothing is shown.
        model.reload()
        await wait("cleared") { model.coverage == nil }
        model.show(recipeID: recipe, revision: second)
        await wait("second") { model.coverage?.revision == second }
        XCTAssertEqual(model.coverage?.covered, 0)
        XCTAssertNil(model.coverage(recipeID: recipe, revision: first), "never handed out for another revision")
    }

    func testALateReplyForAnEarlierRevisionIsDropped() async throws {
        let recipe = try newRecipe("Fry @eggs{2}.")
        let first = try XCTUnwrap(try vault.getRecipe(id: recipe)).displayedRev
        try stock(["Eggs"])
        let stale = try coverage(recipe)
        _ = try vault.saveRecipeText(id: recipe, baseRev: first, text: "---\ntitle: Milk\n---\nWarm @milk{}.\n")
        let second = try XCTUnwrap(try vault.getRecipe(id: recipe)).displayedRev
        let fresh = try coverage(recipe)
        let gate = Gate()
        let model = RecipeCoverageModel(library: library) { _, _, revision in
            guard revision == first else { return .coverage(coverage: fresh) }
            await gate.hold()
            return .coverage(coverage: stale)
        }
        model.show(recipeID: recipe, revision: first)
        await wait("held") { gate.held == 1 }
        model.show(recipeID: recipe, revision: second)
        await wait("second") { model.coverage?.revision == second }
        gate.release()
        await wait("returned") { gate.returned == 1 }
        XCTAssertEqual(model.coverage?.revision, second)
    }

    func testAReplyThatOutlivesTheSessionIsDropped() async throws {
        let recipe = try newRecipe("Fry @eggs{2}.")
        let revision = try XCTUnwrap(try vault.getRecipe(id: recipe)).displayedRev
        try stock(["Eggs"])
        let found = try coverage(recipe)
        let gate = Gate()
        let model = RecipeCoverageModel(library: library) { _, _, _ in
            await gate.hold()
            return .coverage(coverage: found)
        }
        model.show(recipeID: recipe, revision: revision)
        await wait("held") { gate.held == 1 }
        library.detach()
        gate.release()
        await wait("returned") { gate.returned == 1 }
        XCTAssertNil(model.coverage)
    }

    func testAnEditKeepsTheSavedScaleOrTakesTheNewServings() {
        typealias Choice = ScaleMemory.Choice
        XCTAssertEqual(Choice.afterEdit(saved: nil, originalServings: 6), Choice(servings: 6, factor: 1, smart: false))
        let saved = Choice(servings: 8, factor: 1, smart: true)
        XCTAssertEqual(Choice.afterEdit(saved: saved, originalServings: 6), saved)
        // A multiplier on a recipe that now has a serving count: its own count.
        let doubled = Choice(servings: nil, factor: 2, smart: true)
        XCTAssertEqual(Choice.afterEdit(saved: doubled, originalServings: 6), Choice(servings: 6, factor: 1, smart: true))
        XCTAssertEqual(Choice.afterEdit(saved: doubled, originalServings: nil), doubled)
        // A serving count on a recipe that lost its count: unscaled.
        XCTAssertEqual(Choice.afterEdit(saved: saved, originalServings: nil), Choice(servings: nil, factor: 1, smart: true))
    }

    /// Rows and coverage only line up for the displayed ingredients: a
    /// scaling reply or coverage for an edited text is not used.
    func testOnlyTheDisplayedIngredientsGetMarks() async throws {
        let recipe = try newRecipe("Serve @steamed rice{} with @soy sauce{1%tbsp} and @onion{1}.")
        try stock(["Rice", "Soy sauce"])
        let revision = try XCTUnwrap(try vault.getRecipe(id: recipe)).displayedRev
        let old = try coverage(recipe)
        let oldScaled = try vault.scaleRecipe(id: recipe, factor: .multiplier(value: 2), rules: false)
        let shown = try XCTUnwrap(try vault.getRecipeDetail(id: recipe)?.parsed)
        let marks = try XCTUnwrap(CoverageRows.marks(old, for: shown.ingredients))
        XCTAssertEqual(marks.map(CoverageRows.differentName), ["Rice", nil, nil])
        XCTAssertTrue(CoverageRows.matches(oldScaled, shown.ingredients))

        _ = try vault.saveRecipeText(id: recipe, baseRev: revision,
                                     text: "---\ntitle: Soup\n---\nServe @steamed rice{} with @soy sauce{1%tbsp} and @leek{1}.\n")
        let edited = try XCTUnwrap(try vault.getRecipeDetail(id: recipe)?.parsed)
        XCTAssertNil(CoverageRows.marks(old, for: edited.ingredients))
        XCTAssertFalse(CoverageRows.matches(oldScaled, edited.ingredients))
        XCTAssertNotNil(CoverageRows.marks(try coverage(recipe), for: edited.ingredients))
    }

    func testTheSummaryReadsAsOneSentence() throws {
        try stock(["Eggs"])
        let found = try coverage(try newRecipe("Fry @eggs{2} in @butter{}."))
        XCTAssertEqual(CoverageRows.summaryLabel(found, percent: 50, pantryEmpty: false),
                       "Pantry has 1 of 2 ingredients in stock, 50 percent")
        XCTAssertEqual(CoverageRows.summaryLabel(found, percent: 50, pantryEmpty: true),
                       "Pantry has 1 of 2 ingredients in stock, 50 percent. \(CoverageRows.emptyPantryHint)")
    }
}

/// Holds loader replies until the test releases them.
@MainActor
private final class Gate {
    private(set) var held = 0
    private(set) var returned = 0
    private var waiting: [CheckedContinuation<Void, Never>] = []

    func hold() async {
        held += 1
        await withCheckedContinuation { waiting.append($0) }
        returned += 1
    }

    func release() {
        let resumed = waiting
        waiting = []
        resumed.forEach { $0.resume() }
    }
}

private func XCTUnwrapAsync<T>(_ value: T?, file: StaticString = #filePath, line: UInt = #line) throws -> T {
    try XCTUnwrap(value, file: file, line: line)
}
