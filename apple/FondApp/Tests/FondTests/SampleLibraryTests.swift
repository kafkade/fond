import FondKit
import XCTest
@testable import Fond

/// The bundled sample library seeds and indexes inside the app (hosted tests).
@MainActor
final class SampleLibraryTests: XCTestCase {
    private var support: URL!

    override func setUpWithError() throws {
        support = FileManager.default.temporaryDirectory
            .appendingPathComponent("fond-tests-\(UUID().uuidString)", isDirectory: true)
    }

    override func tearDownWithError() throws {
        try? FileManager.default.removeItem(at: support)
    }

    private func cookFiles(in dataDir: URL) throws -> [URL] {
        let recipes = dataDir.appendingPathComponent("recipes", isDirectory: true)
        return try FileManager.default
            .contentsOfDirectory(at: recipes, includingPropertiesForKeys: nil)
            .filter { $0.pathExtension == "cook" }
            .sorted { $0.lastPathComponent < $1.lastPathComponent }
    }

    func testSeedingCopiesBundledRecipesAndNeverOverwritesEdits() throws {
        let dataDir = try AppModel.prepareSampleDataDir(in: support)
        let files = try cookFiles(in: dataDir)
        XCTAssertFalse(files.isEmpty, "the app bundle must carry the sample recipes")

        let edited = files[0]
        try Data("---\ntitle: Edited\n---\n\nEdited step.\n".utf8).write(to: edited)
        _ = try AppModel.prepareSampleDataDir(in: support)

        XCTAssertEqual(try String(contentsOf: edited, encoding: .utf8), "---\ntitle: Edited\n---\n\nEdited step.\n")
        XCTAssertEqual(try cookFiles(in: dataDir).count, files.count)
    }

    func testSampleLibraryIndexesWithoutErrors() throws {
        let dataDir = try AppModel.prepareSampleDataDir(in: support)
        let client = try FondClient(dataDir: dataDir.path)
        defer { client.close() }

        let report = try client.reindex()
        XCTAssertEqual(Int(report.indexed), try cookFiles(in: dataDir).count)
        XCTAssertTrue(report.errors.isEmpty, "\(report.errors)")
        XCTAssertFalse(try client.listRecipes(filter: nil).isEmpty)
    }
}

/// The shipped app binary runs SQLCipher on CommonCrypto, not a system SQLite.
final class AppStorageEngineTests: XCTestCase {
    func testAppRunsSQLCipherOnCommonCrypto() throws {
        let engine = try storageEngine()
        XCTAssertNotNil(engine.cipherVersion)
        XCTAssertEqual(engine.cipherProvider, "commoncrypto")
    }
}
