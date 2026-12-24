import FondKit
import XCTest
@testable import Fond

/// The grocery list through the library on a real keyed vault (#190).
@MainActor
final class GroceryTests: XCTestCase {
    private var directory: URL!
    private var vault: FondVault!
    private var library: LibraryModel!
    private var groceries: GroceryModel { library.groceries }

    private let adobo = """
        ---
        title: Adobo
        servings: 4
        ---
        Mix @soy sauce{1/2%cup}, @garlic{6%cloves}, and @white vinegar{1/2%cup}. Add @chicken thighs{2%lbs} \
        and top with @?green onions{2}.

        """

    override func setUp() async throws {
        directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("fond-grocery-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        try await open()
    }

    override func tearDown() async throws {
        library.detach()
        vault?.close()
        try? FileManager.default.removeItem(at: directory)
    }

    private func open() async throws {
        vault = try FondVault.open(dataDir: directory.path, key: Data(repeating: 9, count: 32))
        library = LibraryModel(samplesURL: nil)
        library.attach(vault)
        await wait("the list") { self.library.phase == .ready && self.groceries.loaded }
    }

    private func wait(_ what: String, _ condition: () -> Bool) async {
        let deadline = Date().addingTimeInterval(10)
        while !condition() {
            if Date() > deadline { return XCTFail("timed out waiting for \(what)") }
            try? await Task.sleep(for: .milliseconds(10))
        }
    }

    /// "aisle: line quantity" for what's to buy.
    private var toBuy: [String] {
        groceries.list.toBuy.flatMap { aisle in
            aisle.lines.map { "\(aisle.aisle.title): \($0.name) \($0.quantity ?? "-")" }
        }
    }
    private var inCart: [String] { groceries.list.inCart.map(\.name) }

    private func found(_ name: String) -> GroceryLineDto? {
        (groceries.list.toBuy.flatMap(\.lines) + groceries.list.inCart).first { $0.name == name }
    }
    private func line(_ name: String) throws -> GroceryLineDto { try XCTUnwrap(found(name), name) }

    private func add(_ names: String...) async throws {
        for name in names { try await groceries.add(name: name) }
        await wait("\(names)") { names.allSatisfy { self.found($0) != nil } }
    }

    private func check(_ names: String...) async throws {
        for name in names { try await groceries.setChecked(line(name), true) }
        await wait("\(names) in the cart") { names.allSatisfy(self.inCart.contains) }
    }

    private func outOfStock(_ names: String...) throws -> [String] {
        try names.map { name in
            let id = try vault.pantryAdd(name: name).id
            _ = try vault.pantrySetPresent(id: id, present: false)
            return id
        }
    }

    private func inStock(_ id: String) throws -> Bool {
        try XCTUnwrap(vault.pantryItems(includeDeleted: false).first { $0.id == id }).present
    }

    // MARK: - The list

    func testItemsGroupByAisleAndCombineAndCheckingMovesALineToTheCart() async throws {
        try await groceries.add(name: "Milk", quantity: "1", unit: "l")
        try await groceries.add(name: "Lemons", quantity: "1")
        try await groceries.add(name: "lemons ", quantity: "1/2")
        await wait("three items") { self.toBuy == ["Produce: Lemons 1 1/2", "Dairy & Eggs: Milk 1 l"] }
        XCTAssertEqual(groceries.summary, "2 to buy")

        let lemons = try line("Lemons")
        try await groceries.setChecked(lemons, true)
        await wait("lemons in the cart") { self.inCart == ["Lemons"] }
        XCTAssertEqual(groceries.summary, "1 to buy · 1 in cart")
        XCTAssertEqual(groceries.line(containing: lemons.id)?.checked, true, "the selection follows the line")
        try await groceries.setChecked(line("Lemons"), false)
        await wait("lemons back") { self.inCart.isEmpty }

        try await groceries.move(line("Milk"), to: .frozen)
        await wait("moved") { self.toBuy.contains("Frozen: Milk 1 l") }
        let milk = try line("Milk").id
        try await groceries.edit(milk, name: "Oat milk", quantity: .set(text: "a carton"), unit: .clear)
        await wait("edited") { self.toBuy.contains("Frozen: Oat milk a carton") }
    }

    func testDeleteAndClearCanBeUndone() async throws {
        try await add("Milk", "Eggs", "Tea")
        try await groceries.delete(line("Milk").itemIDs)
        await wait("deleted") { self.toBuy.count == 2 }
        XCTAssertEqual(groceries.undo?.message, "1 item deleted.")
        try await groceries.undoLast()
        await wait("back") { self.toBuy.count == 3 }
        XCTAssertNil(groceries.undo)

        try await check("Eggs", "Tea")
        let flow = GroceryClearFlow()
        await flow.start(groceries, in: library.currentSession)
        XCTAssertNil(flow.offer, "nothing is out in the pantry, so it clears at once")
        await wait("cleared") { self.inCart.isEmpty }
        XCTAssertEqual(groceries.undo?.message, "2 items cleared.")
        try await groceries.undoLast()
        await wait("the cart back") { self.inCart == ["Tea", "Eggs"] || self.inCart == ["Eggs", "Tea"] }
    }

    func testTheListAndCheckedStateSurviveRelaunchAndRelockForgetsThem() async throws {
        try await add("Milk", "Eggs")
        try await check("Eggs")
        try await groceries.delete(line("Milk").itemIDs)
        let ended = library.currentSession
        library.detach()
        XCTAssertTrue(groceries.isEmpty && !groceries.loaded)
        XCTAssertNil(groceries.undo)
        XCTAssertNil(ended.flatMap { $0.isValid ? $0 : nil })
        let late = try await groceries.add(name: "Too late")
        XCTAssertNil(late)
        vault.close()

        try await open()
        XCTAssertEqual(inCart, ["Eggs"])
        XCTAssertTrue(toBuy.isEmpty)
    }

    // MARK: - Add from a recipe

    private func reviewed(_ id: String, scale: ScaleFactorDto? = nil) async throws -> GroceryReviewModel {
        let revision = try XCTUnwrap(vault.getRecipe(id: id)).displayedRev
        let review = GroceryReviewModel(library: library, recipeID: id, revision: revision, scale: scale, rules: false)
        await review.load()
        XCTAssertEqual(review.phase, .ready)
        return review
    }

    private func names(_ rows: [GroceryReviewModel.Row]) -> [String] { rows.map(\.value.name) }

    func testTheReviewSelectsWhatThePantryLacksAndAddsOnlyWhatIsConfirmed() async throws {
        let id = try vault.createRecipe(text: adobo, slug: nil)
        for name in ["Soy sauce", "Garlic"] { _ = try vault.pantryAdd(name: name) }
        try await add("White vinegar")

        let review = try await reviewed(id, scale: .toServings(servings: 6))
        XCTAssertEqual(names(review.toBuy), ["white vinegar", "chicken thighs"])
        XCTAssertEqual(names(review.inPantry), ["soy sauce", "garlic"])
        XCTAssertEqual(names(review.optional), ["green onions"])
        XCTAssertEqual(review.selected, Set(review.toBuy.map(\.id)))
        XCTAssertEqual(review.toBuy.map(\.value.onList), [true, false])
        // Closing the sheet adds nothing: only `add` writes.
        XCTAssertEqual(try vault.groceryList().recipes, [])

        review.toggle(review.toBuy[0].id)
        review.toggle(review.inPantry[1].id)
        let added = await review.add()
        XCTAssertEqual(added, 2)
        await wait("the recipe") { self.groceries.list.recipes.map(\.title) == ["Adobo"] }
        XCTAssertEqual(
            toBuy, ["Produce: garlic 9 cloves", "Meat & Seafood: chicken thighs 3 lbs", "Oils & Vinegars: White vinegar -"])
    }

    func testTwoRecipesShareALineAndRemovingOneLeavesTheOther() async throws {
        let first = try vault.createRecipe(text: adobo, slug: nil)
        let second = try vault.createRecipe(
            text: "---\ntitle: Soup\n---\nBoil @garlic{2%cloves}.\n", slug: nil)
        for id in [first, second] { _ = await (try await reviewed(id)).add() }
        await wait("both") { self.groceries.list.recipes.count == 2 }
        XCTAssertEqual(try line("garlic").quantity, "8 cloves")
        XCTAssertEqual(try line("garlic").recipes.map(\.title), ["Adobo", "Soup"])

        // One row holds both amounts, so deleting it is one item.
        try await groceries.delete(line("garlic").itemIDs)
        XCTAssertEqual(groceries.undo?.ids.count, 2)
        XCTAssertEqual(groceries.undo?.message, "1 item deleted.")
        try await groceries.undoLast()
        await wait("garlic back") { self.found("garlic")?.quantity == "8 cloves" }

        try await groceries.removeRecipe(first)
        await wait("one recipe") { self.toBuy == ["Produce: garlic 2 cloves"] }
        XCTAssertEqual(groceries.undo?.ids.count, 4)
        try await groceries.undoLast()
        await wait("both again") { self.groceries.list.recipes.count == 2 }

        // Deleting the recipe hides its items; restoring it brings them back.
        try await library.delete(first)
        await wait("hidden") { self.groceries.list.hidden == 4 }
        XCTAssertEqual(toBuy, ["Produce: garlic 2 cloves"])
        _ = try await library.restore(first)
        await wait("shown") { self.groceries.list.hidden == 0 && self.groceries.list.recipes.count == 2 }
    }

    func testAReviewOfAnEditedRecipeShowsItsCurrentIngredientsAndADeletedOneAddsNothing() async throws {
        let id = try vault.createRecipe(text: adobo, slug: nil)
        let old = try XCTUnwrap(vault.getRecipe(id: id)).displayedRev
        _ = try vault.saveRecipeText(
            id: id, baseRev: old, text: adobo.replacingOccurrences(of: "2%lbs", with: "5%lbs"))
        let review = GroceryReviewModel(library: library, recipeID: id, revision: old, scale: nil, rules: false)
        await review.load()
        XCTAssertTrue(review.refreshed)
        XCTAssertEqual(review.rows.first { $0.value.name == "chicken thighs" }?.value.qty, "5")

        _ = try vault.deleteRecipe(id: id)
        let added = await review.add()
        XCTAssertNil(added)
        guard case .unavailable = review.phase else { return XCTFail("\(review.phase)") }
        XCTAssertTrue(try vault.groceryList().toBuy.isEmpty)
    }

    // MARK: - Clear and restock

    /// Milk, Tea, and Eggs in the cart; Milk and Tea are out in the pantry.
    private func offered() async throws -> (GroceryClearFlow, milk: String, tea: String) {
        let ids = try outOfStock("Milk", "Tea")
        try await add("Milk", "Tea", "Eggs")
        try await check("Milk", "Tea", "Eggs")
        let flow = GroceryClearFlow()
        await flow.start(groceries, in: library.currentSession)
        XCTAssertNotNil(flow.offer)
        XCTAssertEqual(flow.candidates.map(\.name), ["Milk", "Tea"])
        XCTAssertTrue(flow.selected.isEmpty)
        XCTAssertEqual(try vault.groceryList().inCart.count, 3, "nothing is cleared until answered")
        return (flow, ids[0], ids[1])
    }

    func testDismissingTheRestockOfferClearsAndLeavesThePantry() async throws {
        let (flow, milk, tea) = try await offered()
        flow.toggle(milk)
        flow.offer = nil
        await flow.dismissed()
        await wait("cleared") { self.groceries.isEmpty }
        XCTAssertEqual([try inStock(milk), try inStock(tea)], [false, false])
    }

    func testConfirmingRestocksOnlyWhatWasSelectedAndUndoKeepsIt() async throws {
        let (flow, milk, tea) = try await offered()
        flow.toggle(milk)
        await flow.confirm()
        XCTAssertNil(flow.offer)
        await flow.dismissed()
        await wait("cleared") { self.groceries.isEmpty }
        XCTAssertEqual([try inStock(milk), try inStock(tea)], [true, false])
        try await groceries.undoLast()
        await wait("the cart back") { self.inCart.count == 3 }
        XCTAssertTrue(try inStock(milk), "Undo brings back the items, not the pantry")
    }

    func testAPantryChangeDuringTheOfferReloadsIt() async throws {
        let (flow, milk, tea) = try await offered()
        flow.toggle(milk)
        flow.toggle(tea)
        _ = try vault.pantrySetPresent(id: tea, present: true)
        await flow.confirm()
        XCTAssertTrue(flow.refreshed)
        XCTAssertNotNil(flow.offer)
        XCTAssertEqual(flow.candidates.map(\.name), ["Milk"])
        XCTAssertEqual(flow.selected, [milk])
        XCTAssertEqual(try vault.groceryList().inCart.count, 3, "nothing was saved")
        XCTAssertFalse(try inStock(milk))
        await flow.confirm()
        XCTAssertNil(flow.offer)
        XCTAssertTrue(try inStock(milk))
    }
}
