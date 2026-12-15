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
}

private func XCTUnwrapAsync<T>(_ value: T?, file: StaticString = #filePath, line: UInt = #line) throws -> T {
    try XCTUnwrap(value, file: file, line: line)
}
