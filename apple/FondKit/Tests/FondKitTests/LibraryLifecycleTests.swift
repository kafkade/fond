import FondKit
import XCTest

/// Keyed open, wrong key, and relock through the Swift bindings (#175).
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

    func testEncryptedLibraryOpensClosesAndRejectsAWrongKey() throws {
        let key = Data(repeating: 7, count: 32)
        let client = try FondClient.openEncrypted(dataDir: dataDir.path, key: key)
        XCTAssertTrue(client.isOpen())
        XCTAssertEqual(try client.countRecipes(), 0)

        client.close()
        XCTAssertFalse(client.isOpen())
        XCTAssertThrowsError(try client.countRecipes()) { error in
            guard case FondError.Closed = error else {
                return XCTFail("expected .Closed, got \(error)")
            }
        }

        XCTAssertThrowsError(
            try FondClient.openEncrypted(dataDir: dataDir.path, key: Data(repeating: 8, count: 32))
        ) { error in
            guard case FondError.WrongKey = error else {
                return XCTFail("expected .WrongKey, got \(error)")
            }
        }
    }
}
