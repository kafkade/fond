import FondKit
import XCTest

/// Keyed vault open, exact text, wrong key, and relock through the Swift
/// bindings (#175, #177).
final class LibraryLifecycleTests: XCTestCase {
    private var dataDir: URL!

    override func setUpWithError() throws {
        dataDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("fondkit-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dataDir, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws {
        try? FileManager.default.removeItem(at: dataDir)
    }

    func testVaultOpensClosesKeepsExactTextAndRejectsAWrongKey() throws {
        let key = Data(repeating: 7, count: 32)
        let vault = try FondVault.open(dataDir: dataDir.path, key: key)
        XCTAssertTrue(vault.isOpen())
        XCTAssertEqual(try vault.countRecipes(), 0)

        let text = "---\r\ntitle: Toast\r\n---\r\nToast @bread{2%slices}.  \n"
        let id = try vault.createRecipe(text: text, slug: nil)
        XCTAssertEqual(try vault.getRecipe(id: id)?.text, text)
        XCTAssertEqual(try vault.countRecipes(), 1)

        vault.close()
        XCTAssertFalse(vault.isOpen())
        XCTAssertThrowsError(try vault.countRecipes()) { error in
            guard case FondError.Closed = error else {
                return XCTFail("expected .Closed, got \(error)")
            }
        }

        XCTAssertThrowsError(
            try FondVault.open(dataDir: dataDir.path, key: Data(repeating: 8, count: 32))
        ) { error in
            guard case FondError.WrongKey = error else {
                return XCTFail("expected .WrongKey, got \(error)")
            }
        }

        let reopened = try FondVault.open(dataDir: dataDir.path, key: key)
        XCTAssertEqual(try reopened.getRecipe(id: id)?.text, text)
        reopened.close()
    }
}
