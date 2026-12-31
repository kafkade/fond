import FondKit
import XCTest
@testable import Fond

/// Notes, ratings, and cook logs through the library on a real keyed vault
/// (#183).
@MainActor
final class JournalTests: XCTestCase {
    private var directory: URL!
    private var vault: FondVault!
    private var library: LibraryModel!
    private var recipeID: String!

    private let text = """
        ---
        title: Rice
        ---
        Rinse @rice{1%cup}.

        Simmer for ~{18%minutes}.

        """

    override func setUp() async throws {
        directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("fond-journal-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        vault = try FondVault.open(dataDir: directory.path, key: Data(repeating: 8, count: 32))
        recipeID = try vault.importCookFile(fileName: "rice.cook", bytes: Data(text.utf8)).recipeId
        library = LibraryModel()
        library.attach(vault)
        await wait("the library") { self.library.phase == .ready }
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

    func testNotesRatingAndCooksShowOnTheRecipeAndInTheList() async throws {
        let id = recipeID!
        try await library.journalChange { try $0.addNote(recipe: id, body: "Rinse twice") }
        try await library.journalChange { try $0.setRating(recipe: id, score: 4) }
        let log = newRecordId()
        let input = CookLogInputDto(started: 1_800_000_000, finished: 1_800_001_200,
                                    stepsDone: nil, stepsTotal: nil, notes: "Fluffy")
        try await library.journalChange { try $0.logCook(id: log, recipe: id, input: input) }

        let loaded = try await library.journal(id)
        let journal = try XCTUnwrap(loaded)
        XCTAssertEqual(journal.notes.map(\.body), ["Rinse twice"])
        XCTAssertEqual(journal.rating, 4)
        XCTAssertEqual(journal.cooks.first?.notes, "Fluffy")
        // The rating's own reload can land before the cook's: wait for the
        // list that has both.
        await wait("the list") {
            self.library.recipes.first?.rating == 4 && self.library.recipes.first?.lastCooked != nil
        }
        XCTAssertEqual(library.recipes.first?.lastCooked, 1_800_001_200)
    }

    func testARatingChangeRefreshesAnActiveSearch() async throws {
        library.query = "rice"
        await wait("the search") { self.library.results?.count == 1 }
        let id = recipeID!
        try await library.journalChange { try $0.setRating(recipe: id, score: 5) }
        await wait("the refreshed search") { self.library.results?.first?.rating == 5 }
    }

    func testACookIsLoggedOnceHoweverOftenItIsSaved() async throws {
        let session = CookSessionModel()
        session.begin(recipeID: recipeID, scale: nil, smart: false, scene: nil)
        await session.load(using: library)
        session.start(in: library)
        await session.load(using: library)
        session.next()
        session.next()
        XCTAssertEqual(session.phase, .finished)
        let id = try XCTUnwrap(session.logID)
        // Back to the steps and finished again: the same cook.
        session.go(to: 0)
        session.next()
        session.next()
        XCTAssertEqual(session.logID, id)

        let first = try await session.logCook(note: "Good", using: library)
        let again = try await session.logCook(note: "Good", using: library)
        XCTAssertTrue(first)
        XCTAssertTrue(again)
        let after = try await library.journal(recipeID)
        let cooks = try XCTUnwrap(after).cooks
        XCTAssertEqual(cooks.count, 1)
        XCTAssertEqual(cooks[0].stepsDone, 2)
        XCTAssertEqual(cooks[0].stepsTotal, 2)
        XCTAssertTrue(session.logged)

        // A finished cook can still be logged after the recipe changed.
        session.end()
        XCTAssertNil(session.logID)
    }

    func testALateLogForAnEndedCookNeverMarksTheNextOne() async throws {
        let session = CookSessionModel()
        session.begin(recipeID: recipeID, scale: nil, smart: false, scene: nil)
        await session.load(using: library)
        session.start(in: library)
        await session.load(using: library)
        session.finish()
        let first = try XCTUnwrap(session.logTicket(in: library))
        // Another cook takes its place before the first one's save lands.
        session.end()
        session.begin(recipeID: recipeID, scale: nil, smart: false, scene: nil)
        await session.load(using: library)
        session.start(in: library)
        await session.load(using: library)
        session.finish()
        let saved = try await session.logCook(first, note: nil, using: library)
        XCTAssertTrue(saved)
        XCTAssertFalse(session.logged, "the newer cook is still unlogged")
        XCTAssertNotEqual(session.logID, first.logID)
    }

    func testEditingACookWhoseStartIsInTheFutureStillHasAValidRange() {
        let now = Date()
        let draft = CookDraft(
            logID: "id", newID: "id", finished: now.addingTimeInterval(7_200), note: "",
            started: now.addingTimeInterval(3_600))
        let range = CookLogSheet.range(for: draft, now: now)
        XCTAssertTrue(range.contains(draft.finished))
        XCTAssertEqual(range.lowerBound, draft.started)
    }

    func testNothingIsWrittenOnceTheLibraryLocks() async throws {
        let id = recipeID!
        library.detach()
        let wrote = try await library.journalChange { try $0.addNote(recipe: id, body: "late") }
        XCTAssertNil(wrote)
        library.attach(vault)
        await wait("the library") { self.library.phase == .ready }
        let notes = try await library.journal(id)?.notes.count
        XCTAssertEqual(notes, 0)
    }
}
