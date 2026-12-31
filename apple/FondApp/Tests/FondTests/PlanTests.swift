import FondKit
import XCTest
@testable import Fond

/// The meal plan through the library on a real keyed vault (#191), and
/// `CalendarDay`'s date conversions (SC-006).
@MainActor
final class PlanTests: XCTestCase {
    private var directory: URL!
    private var vault: FondVault!
    private var library: LibraryModel!
    private var plan: PlanModel { library.plan }
    private var adobo: String!
    private var rice: String!

    /// Tuesday 5 January 2027, 15:00 UTC.
    private let tuesday = Date(timeIntervalSince1970: 1_799_161_200)
    private let utc = TimeZone(identifier: "UTC")!

    override func setUp() async throws {
        directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("fond-plan-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        vault = try FondVault.open(dataDir: directory.path, key: Data(repeating: 4, count: 32))
        adobo = try vault.createRecipe(
            text: "---\ntitle: Adobo\nservings: 4\n---\nMix @soy sauce{1/2%cup} and @garlic{6%cloves}. "
                + "Add @chicken thighs{2%lbs}.\n", slug: nil)
        rice = try vault.createRecipe(
            text: "---\ntitle: Garlic rice\n---\nFry @garlic{2%cloves}, then @rice{2%cups}.\n", slug: nil)
        try await open()
    }

    override func tearDown() async throws {
        library.detach()
        vault?.close()
        try? FileManager.default.removeItem(at: directory)
    }

    /// A library whose plan's clock reads Tuesday, with Monday-first weeks.
    private func open() async throws {
        library = LibraryModel(samplesURL: nil)
        plan.now = { self.tuesday }
        plan.zone = utc
        plan.firstWeekday = 2
        plan.lockDown()
        library.attach(vault)
        await wait("the plan") { self.library.phase == .ready && self.plan.loaded }
    }

    private func wait(_ what: String, _ condition: () -> Bool) async {
        let deadline = Date().addingTimeInterval(10)
        while !condition() {
            if Date() > deadline { return XCTFail("timed out waiting for \(what)") }
            try? await Task.sleep(for: .milliseconds(10))
        }
    }

    /// "date meal: titles" for every meal with entries this week.
    private var planned: [String] {
        plan.days.flatMap { day in
            day.meals.filter { !$0.entries.isEmpty }.map { meal in
                "\(day.date) \(meal.key): \(meal.entries.map(\.title).joined(separator: ", "))"
            }
        }
    }

    private func entry(_ title: String) throws -> PlanEntryDto {
        try XCTUnwrap(plan.days.flatMap { $0.meals.flatMap(\.entries) }.first { $0.title == title }, title)
    }

    private var entries: Int { plan.days.reduce(0) { $0 + $1.entryCount } }

    /// Plan a recipe in the shown week and wait for it to show.
    private func add(_ recipe: String, _ date: String, _ meal: MealDto) async throws {
        let before = entries
        try await plan.add(recipe, on: date, meal: meal)
        await wait("\(recipe) planned") { self.entries > before }
    }

    // MARK: - The week

    func testThePlanOpensOnTodayInAWeekFromTheRegionsFirstDay() {
        XCTAssertEqual(plan.today, "2027-01-05")
        XCTAssertEqual(plan.day, "2027-01-05")
        XCTAssertEqual(plan.days.map(\.date).first, "2027-01-04")
        XCTAssertEqual(plan.days.map(\.date).last, "2027-01-10")
        XCTAssertTrue(plan.isThisWeek)
        XCTAssertEqual(plan.shownDay?.meals.map(\.title), ["Breakfast", "Lunch", "Dinner", "Snack"])
    }

    func testAddingPutsRecipesOnTheirDayAndMealAndTwoCanShareAMeal() async throws {
        try await add(adobo, "2027-01-05", .dinner)
        try await add(rice, "2027-01-05", .dinner)
        try await add(adobo, "2027-01-08", .lunch)
        XCTAssertEqual(planned, ["2027-01-05 dinner: Adobo, Garlic rice", "2027-01-08 lunch: Adobo"])
        XCTAssertEqual(plan.mealsFromToday, 3)
        XCTAssertEqual(plan.recipe(adobo)?.title, "Adobo", "the board's list knows every recipe")
    }

    func testOtherWeeksKeepTheWeekdayAndTodayComesBack() async throws {
        try await plan.add(adobo, on: "2027-01-12", meal: .dinner)
        plan.nextWeek()
        await wait("next week") { self.plan.days.first?.date == "2027-01-11" }
        XCTAssertEqual(plan.day, "2027-01-12", "still Tuesday")
        XCTAssertFalse(plan.isThisWeek)
        XCTAssertEqual(planned, ["2027-01-12 dinner: Adobo"])
        plan.previousWeek()
        plan.previousWeek()
        XCTAssertEqual(plan.day, "2027-01-05", "a second tap waits for the first week to load")
        await wait("this week") { self.plan.days.first?.date == "2027-01-04" }
        plan.previousWeek()
        await wait("the week before") { self.plan.days.first?.date == "2026-12-28" }
        XCTAssertEqual(plan.day, "2026-12-29")
        plan.showToday()
        await wait("this week") { self.plan.isThisWeek }
        XCTAssertEqual(plan.day, "2027-01-05")
    }

    func testRemovingCanBeUndone() async throws {
        try await add(adobo, "2027-01-05", .dinner)
        try await plan.remove(entry("Adobo"))
        await wait("removed") { self.planned.isEmpty }
        XCTAssertEqual(plan.undo?.message, "Adobo removed.")
        try await plan.undoLast()
        await wait("back") { self.planned == ["2027-01-05 dinner: Adobo"] }
        XCTAssertNil(plan.undo)
    }

    func testADeletedRecipesMealsAreHiddenUntilItIsRestored() async throws {
        try await add(adobo, "2027-01-05", .dinner)
        try await add(adobo, "2027-01-07", .lunch)
        try await library.delete(adobo)
        await wait("hidden") { self.plan.week?.hidden == 2 }
        XCTAssertTrue(planned.isEmpty)
        _ = try await library.restore(adobo)
        await wait("restored") { self.plan.week?.hidden == 0 && self.planned.count == 2 }
    }

    func testThePlanSurvivesARelaunchAndRelockForgetsUndo() async throws {
        try await add(adobo, "2027-01-06", .breakfast)
        try await plan.remove(entry("Adobo"))
        await wait("removed") { self.planned.isEmpty }
        try await add(rice, "2027-01-06", .breakfast)
        plan.nextWeek()
        library.detach()
        XCTAssertNil(plan.undo, "nothing to undo after a relock")
        XCTAssertNil(plan.week)
        XCTAssertEqual(plan.day, "2027-01-05", "back on today")
        vault.close()
        vault = try FondVault.open(dataDir: directory.path, key: Data(repeating: 4, count: 32))
        try await open()
        XCTAssertEqual(planned, ["2027-01-06 breakfast: Garlic rice"])
    }

    func testAtMidnightTodayMovesAndAPlanLeftOnTodayFollows() async {
        plan.now = { self.tuesday.addingTimeInterval(12 * 3600) }
        plan.refreshToday()
        XCTAssertEqual(plan.today, "2027-01-06")
        XCTAssertEqual(plan.day, "2027-01-06")
        plan.show("2027-01-08")
        plan.now = { self.tuesday.addingTimeInterval(36 * 3600) }
        plan.refreshToday()
        XCTAssertEqual(plan.today, "2027-01-07")
        XCTAssertEqual(plan.day, "2027-01-08", "a day the owner chose stays")
    }

    // MARK: - Shopping for the week (US2)

    private func review() async throws -> PlanReviewModel {
        let range = try XCTUnwrap(plan.reviewRange, "the week has meals from today on")
        let model = PlanReviewModel(
            library: library, from: range.from, to: range.to, dates: plan.entryDates, today: plan.today)
        await model.load()
        XCTAssertEqual(model.phase, .ready)
        return model
    }

    private func line(_ model: PlanReviewModel, _ name: String) throws -> PlanReviewLineDto {
        try XCTUnwrap(model.lines.first { $0.name == name }, name)
    }

    /// "name quantity" of the lines to buy on the grocery list.
    private func groceries() throws -> [String] {
        try vault.groceryList().toBuy.flatMap(\.lines).map { "\($0.name) \($0.quantity ?? "-")" }.sorted()
    }

    func testTheReviewStartsTodaySelectsWhatThePantryLacksAndCancelAddsNothing() async throws {
        try await add(adobo, "2027-01-04", .dinner) // yesterday
        try await add(rice, "2027-01-05", .dinner)
        _ = try vault.pantryAdd(name: "Rice")
        let model = try await review()
        XCTAssertEqual(model.from, "2027-01-05")
        XCTAssertEqual(model.recipes.map(\.title), ["Garlic rice"], "yesterday is left out")
        XCTAssertTrue(model.isSelected(try line(model, "garlic")))
        XCTAssertEqual(try line(model, "rice").section, .inPantry)
        XCTAssertFalse(model.isSelected(try line(model, "rice")))
        XCTAssertEqual(model.detail(model.recipes[0]), "Today")
        // Closing the sheet without adding:
        XCTAssertTrue(try groceries().isEmpty)
    }

    func testLeavingOutIncludingAndServingsChangeTheLinesAndConfirmAddsTheSelection() async throws {
        try await add(adobo, "2027-01-06", .dinner)
        try await add(adobo, "2027-01-09", .dinner)
        try await add(rice, "2027-01-06", .dinner)
        let model = try await review()
        XCTAssertEqual(model.detail(try XCTUnwrap(model.recipes.first { $0.id == adobo })), "Planned twice · Wed, Sat")
        XCTAssertEqual(try line(model, "garlic").quantity, "14 cloves")
        XCTAssertEqual(try line(model, "chicken thighs").quantity, "4 lbs")

        let adoboRow = try XCTUnwrap(model.recipes.first { $0.id == adobo })
        await model.setServings(adoboRow, 8)
        XCTAssertEqual(try line(model, "chicken thighs").quantity, "8 lbs")
        model.toggle(try line(model, "soy sauce"))
        XCTAssertFalse(model.isSelected(try line(model, "soy sauce")))

        let riceRow = try XCTUnwrap(model.recipes.first { $0.id == rice })
        await model.setIncluded(riceRow, false)
        XCTAssertEqual(try line(model, "garlic").quantity, "24 cloves", "rice left out; adobo at 8 servings, twice")
        XCTAssertFalse(model.isSelected(try line(model, "soy sauce")), "choices survive a recalculation")
        await model.setIncluded(try XCTUnwrap(model.recipes.first { $0.id == rice }), true)
        XCTAssertNotNil(model.lines.first { $0.name == "rice" })

        let added = await model.add()
        XCTAssertEqual(added, model.selected.count)
        XCTAssertEqual(try groceries(), ["chicken thighs 8 lbs", "garlic 26 cloves", "rice 2 cups"])
        let credited = try vault.groceryList().recipes.map(\.title).sorted()
        XCTAssertEqual(credited, ["Adobo", "Garlic rice"])
    }

    func testAChangedPlanReloadsTheReviewAndLaterPlanChangesLeaveTheList() async throws {
        try await add(adobo, "2027-01-06", .dinner)
        try await add(rice, "2027-01-06", .dinner)
        let model = try await review()
        // Adobo is planned again while the review is open.
        try await add(adobo, "2027-01-07", .lunch)
        let first = await model.add()
        XCTAssertNil(first, "nothing is added from a review the plan has moved past")
        XCTAssertTrue(model.refreshed)
        XCTAssertEqual(model.recipes.first { $0.id == adobo }?.entries.count, 2)
        XCTAssertTrue(try groceries().isEmpty)

        let second = await model.add()
        XCTAssertNotNil(second)
        let list = try groceries()
        try await plan.move(entry("Adobo"), to: "2027-01-08", meal: .lunch)
        try await plan.remove(entry("Garlic rice"))
        await wait("moved and removed") { self.planned == ["2027-01-07 lunch: Adobo", "2027-01-08 lunch: Adobo"] }
        XCTAssertEqual(try groceries(), list, "the grocery list doesn't follow the plan")
    }

    func testAWeekWithNothingFromTodayOnHasNoReview() async throws {
        try await add(adobo, "2027-01-04", .dinner)
        XCTAssertNil(plan.reviewRange, "only yesterday is planned")
        try await add(adobo, "2027-01-05", .lunch)
        XCTAssertNotNil(plan.reviewRange)
        plan.previousWeek()
        await wait("last week") { self.plan.days.first?.date == "2026-12-28" }
        XCTAssertNil(plan.reviewRange, "a past week")
    }

    // MARK: - Changing the plan (US3)

    func testAMoveKeepsTheMealAcrossDaysMealsAndWeeksAndUndoPutsItBack() async throws {
        try await add(adobo, "2027-01-05", .dinner)
        let id = try entry("Adobo").id
        try await plan.move(entry("Adobo"), to: "2027-01-07", meal: .lunch)
        await wait("moved") { self.planned == ["2027-01-07 lunch: Adobo"] }
        XCTAssertEqual(try entry("Adobo").id, id, "the same meal, not a copy")
        XCTAssertEqual(plan.undo?.message, "Adobo moved to Thursday.")

        try await plan.move(entry("Adobo"), to: "2027-01-12", meal: .breakfast)
        await wait("next week") { self.planned.isEmpty }
        try await plan.undoLast()
        await wait("back on Thursday") { self.planned == ["2027-01-07 lunch: Adobo"] }

        // A move to where it already is changes nothing and offers no Undo.
        plan.undo = nil
        try await plan.move(entry("Adobo"), to: "2027-01-07", meal: .lunch)
        XCTAssertNil(plan.undo)
    }

    func testPlanningFromARecipeCanBeUndone() async throws {
        try await plan.addWithUndo(rice, title: "Garlic rice", on: "2027-01-08", meal: .dinner)
        await wait("planned") { self.planned == ["2027-01-08 dinner: Garlic rice"] }
        XCTAssertEqual(plan.undo?.message, "Garlic rice planned for Friday, dinner.")
        try await plan.addWithUndo(rice, title: "Garlic rice", on: "2027-01-05", meal: .lunch)
        XCTAssertEqual(plan.undo?.message, "Garlic rice planned for today, lunch.")
        try await plan.undoLast()
        await wait("taken off again") { self.planned == ["2027-01-08 dinner: Garlic rice"] }
    }

    // MARK: - CalendarDay (SC-006)

    func testTodayIsTheDayInTheDevicesTimeZone() {
        // 23:30 UTC on 4 January is already 5 January in Tokyo, still 4 in LA.
        let late = Date(timeIntervalSince1970: 1_799_105_400)
        XCTAssertEqual(CalendarDay.today(now: late, in: utc), "2027-01-04")
        XCTAssertEqual(CalendarDay.today(now: late, in: TimeZone(identifier: "Asia/Tokyo")!), "2027-01-05")
        XCTAssertEqual(CalendarDay.today(now: late, in: TimeZone(identifier: "America/Los_Angeles")!), "2027-01-04")
    }

    func testAStoredDayIsTheSameDayOnDaylightSavingDaysAndYearEnds() {
        let newYork = TimeZone(identifier: "America/New_York")!
        for day in ["2027-03-14", "2027-11-07", "2026-12-31", "2027-01-01", "2028-02-29"] {
            let date = CalendarDay.date(day, in: newYork)
            XCTAssertNotNil(date, day)
            XCTAssertEqual(date.map { CalendarDay.text(for: $0, in: newYork) }, day)
        }
        XCTAssertNil(CalendarDay.date("2027-02-29"))
        XCTAssertNil(CalendarDay.date("2027-1-5"))
        XCTAssertNil(CalendarDay.date("05/01/2027"))
    }

    func testOtherCalendarsStillStoreGregorianDates() throws {
        // The same day as a Buddhist (2570) or Japanese (Reiwa 9) calendar
        // shows it: the stored text keeps the Gregorian year.
        for id in [Calendar.Identifier.buddhist, .japanese] {
            var calendar = Calendar(identifier: id)
            calendar.timeZone = utc
            let local = calendar.dateComponents([.era, .year, .month, .day], from: tuesday)
            XCTAssertNotEqual(local.year, 2027, "\(id) shows another year")
            let date = try XCTUnwrap(calendar.date(from: local))
            XCTAssertEqual(CalendarDay.text(for: date, in: utc), "2027-01-05", "\(id)")
        }
    }
}
