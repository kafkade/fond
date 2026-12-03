import FondKit
import XCTest

/// Proves, through the linked package, that the Rust core runs on SQLCipher
/// with Apple's CommonCrypto provider (#171).
final class StorageEngineTests: XCTestCase {
    func testLinkedSQLiteIsSQLCipherOnCommonCrypto() throws {
        let engine = try storageEngine()
        XCTAssertFalse(engine.sqliteVersion.isEmpty)
        XCTAssertNotNil(engine.cipherVersion, "SQLCipher must be the linked SQLite")
        XCTAssertEqual(engine.cipherProvider, "commoncrypto")
    }
}
