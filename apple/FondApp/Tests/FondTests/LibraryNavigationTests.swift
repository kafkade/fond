import XCTest
@testable import Fond

/// Where a library window goes: the iPhone's tabs, and the columns on Mac and
/// iPad.
final class LibraryNavigationTests: XCTestCase {
    func testShowListSwitchesTabsAndLeavesTheRecipeOpen() {
        var navigation = LibraryNavigation(tab: .search, selection: "a", searchSelection: "b")
        navigation.showGroceries(compact: true)
        XCTAssertEqual(navigation.tab, .groceries)
        XCTAssertEqual(navigation.selection, "a")
        XCTAssertEqual(navigation.searchSelection, "b")
        XCTAssertFalse(navigation.showingGroceries)

        // Every Show List returns to the list, even from an item left open.
        let visit = navigation.groceriesVisit
        navigation.tab = .recipes
        navigation.showGroceries(compact: true)
        XCTAssertNotEqual(navigation.groceriesVisit, visit)
    }

    func testShowListReplacesTheContentColumn() {
        var navigation = LibraryNavigation(showingDeleted: true, showingPantry: true)
        navigation.showGroceries(compact: false)
        XCTAssertTrue(navigation.showingGroceries)
        XCTAssertFalse(navigation.showingPantry)
        XCTAssertFalse(LibraryNavigation(showingPlan: true).showingGroceries)
        var planning = LibraryNavigation(showingPlan: true)
        planning.showGroceries(compact: false)
        XCTAssertFalse(planning.showingPlan)
        XCTAssertTrue(planning.showingGroceries)
        XCTAssertFalse(navigation.showingDeleted)
        XCTAssertEqual(navigation.tab, .recipes)
    }

    func testASavedRecipeOpensWhereItWasEdited() {
        var navigation = LibraryNavigation(tab: .search, selection: "a", searchSelection: "b")
        navigation.open(saved: "b", isNew: false, compact: true)
        XCTAssertEqual(navigation, LibraryNavigation(tab: .search, selection: "a", searchSelection: "b"))

        // New Recipe (⌘N) works from any tab and opens on Recipes.
        for tab in [LibraryTab.pantry, .groceries, .search] {
            navigation = LibraryNavigation(tab: tab)
            navigation.open(saved: "new", isNew: true, compact: true)
            XCTAssertEqual(navigation, LibraryNavigation(tab: .recipes, selection: "new"))
        }
    }

    func testRotatingKeepsThePlace() {
        for tab in [LibraryTab.plan, .pantry, .groceries, .recipes] {
            let before = LibraryNavigation(tab: tab, selection: "a")
            var navigation = before
            navigation.resize(compact: false, searching: false)
            XCTAssertEqual(navigation.showingPlan, tab == .plan)
            XCTAssertEqual(navigation.showingPantry, tab == .pantry)
            XCTAssertEqual(navigation.showingGroceries, tab == .groceries)
            XCTAssertEqual(navigation.selection, "a")
            navigation.resize(compact: true, searching: false)
            XCTAssertEqual(navigation.tab, tab)
        }

        var navigation = LibraryNavigation(tab: .search, selection: "a", searchSelection: "b")
        navigation.resize(compact: false, searching: true)
        XCTAssertEqual(navigation.selection, "b")
        navigation.resize(compact: true, searching: true)
        XCTAssertEqual(navigation, LibraryNavigation(tab: .search, searchSelection: "b"))
    }

    func testADeletedRecipeClosesOnBothTabs() {
        var navigation = LibraryNavigation(selection: "a", searchSelection: "a")
        navigation.close(deleted: ["b"])
        XCTAssertEqual(navigation.selection, "a")
        navigation.close(deleted: ["a", "b"])
        XCTAssertNil(navigation.selection)
        XCTAssertNil(navigation.searchSelection)
    }
}
