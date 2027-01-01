import FondKit
import XCTest
@testable import Fond

/// Stored recipe data is refreshed once after an update (#265, spec 006):
/// on unlock, in the background, with no screen of its own. Whether the
/// refreshed rows equal a full rebuild is tested in Rust
/// (`fond-store` vault tests, `fond-ffi` `tests/projection_refresh.rs`).
@MainActor
final class ProjectionRefreshTests: XCTestCase {
    private var directory: URL!
    private var vault: FondVault!

    override func setUpWithError() throws {
        directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("fond-refresh-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        vault = try FondVault.open(dataDir: directory.path, key: Data(repeating: 6, count: 32))
    }

    override func tearDownWithError() throws {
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

    /// A library whose recipes were written before any refresh check, as an
    /// earlier build's would be.
    private func makeStale() throws -> [String] {
        try [
            "---\ntitle: Adobo\n---\nSimmer @garlic{6%cloves} in @soy sauce{1/2%cup}.\n",
            "---\ntitle: Toast\ntags: [quick]\n---\nToast @bread{2%slices}.\n",
            "Add @{} now.\n",
        ].map { try vault.createRecipe(text: $0, slug: nil) }
    }

    func testAStaleLibraryIsRefreshedOnceAndReloads() async throws {
        let ids = try makeStale()
        let library = LibraryModel(samplesURL: nil)
        library.attach(vault)
        library.query = "garlic"
        await wait("the refresh") { library.projectionChecks == 1 }
        XCTAssertEqual(library.projectionRefreshes, 1)
        // The reload after the refresh brings the list and the active search.
        await wait("the reload") {
            library.phase == .ready && library.recipes.count == 3 && library.results?.map(\.id) == [ids[0]]
        }
        XCTAssertEqual(try vault.refreshProjectionsIfDue(), .current, "nothing left to do")

        // Later reloads, from any screen or window, start no refresh.
        library.reloadAll()
        await wait("the second load") { library.phase == .ready && library.recipes.count == 3 }

        // Nor does the next unlock.
        library.detach()
        library.attach(vault)
        await wait("the second check") { library.projectionChecks == 2 }
        XCTAssertEqual(library.projectionRefreshes, 1)
    }

    func testANewLibraryRunsNoRefresh() async throws {
        let library = LibraryModel(samplesURL: nil)
        library.attach(vault)
        await wait("the check") { library.projectionChecks == 1 }
        XCTAssertEqual(library.projectionRefreshes, 0)
        // Its first recipes don't make a refresh due on the next unlock.
        _ = try vault.createRecipe(text: "Toast @bread{2%slices}.\n", slug: nil)
        library.detach()
        library.attach(vault)
        await wait("the second check") { library.projectionChecks == 2 }
        XCTAssertEqual(library.projectionRefreshes, 0)
    }

    // MARK: - Interruptions (US2)

    private static let passphrase = "a long kitchen passphrase"

    /// A vault controller wired to `library` as the app wires it, holding a
    /// library of `count` recipes that no refresh check has seen yet.
    private func controllerWithStaleLibrary(
        _ library: LibraryModel, count: Int, in dir: URL
    ) async throws -> VaultController {
        let c = VaultController(directory: dir, keyStore: FakeKeyStore())
        c.evaluate()
        await c.createVault()
        let vault = try XCTUnwrap(c.vault)
        for i in 0..<count {
            _ = try vault.createRecipe(
                text: "---\ntitle: Dish \(i)\ntags: [t\(i % 5)]\n---\nCook @rice{\(i)%g}.\n", slug: nil)
        }
        c.onUnlock = { [weak c, weak library] in
            if let open = c?.vault { library?.attach(open) }
        }
        c.onLock = { [weak library] in library?.detach() }
        return c
    }

    private func controllerDirectory() -> URL {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("fond-refresh-c-\(UUID().uuidString)", isDirectory: true)
        addTeardownBlock { try? FileManager.default.removeItem(at: dir) }
        return dir
    }

    func testARelockDuringARefreshLeavesAUsableLibraryAndTheNextUnlockFinishesIt() async throws {
        let library = LibraryModel(samplesURL: nil)
        let c = try await controllerWithStaleLibrary(library, count: 1500, in: controllerDirectory())
        c.lock()
        await c.drained()
        await c.unlock()
        // Relock while the refresh runs.
        c.lock()
        await c.drained()
        XCTAssertEqual(library.phase, .closed)

        await c.unlock()
        await wait("the check") { library.lastProjectionRefresh != nil }
        await wait("the library") { library.phase == .ready && library.recipes.count == 1500 }
        library.query = "rice"
        await wait("the search") { library.results?.count == 1500 }
        XCTAssertEqual(try XCTUnwrap(c.vault).refreshProjectionsIfDue(), .current)
        c.lock()
        await c.drained()
    }

    func testRestoringDuringARefreshEndsItAndTheRestoredLibraryIsCurrent() async throws {
        let library = LibraryModel(samplesURL: nil)
        let c = try await controllerWithStaleLibrary(library, count: 1500, in: controllerDirectory())
        let backupDir = controllerDirectory()
        try FileManager.default.createDirectory(at: backupDir, withIntermediateDirectories: true)
        let file = backupDir.appendingPathComponent("library.fondbackup")
        _ = try XCTUnwrap(c.vault).writeSnapshot(path: file.path, passphrase: Self.passphrase, cancel: ScanCancel())
        let staged = try await c.prepareReplacement(from: .snapshot(file, passphrase: Self.passphrase))
        c.lock()
        await c.drained()
        await c.unlock()

        // Restore while the refresh runs.
        await c.replaceLibrary(with: staged)
        await c.drained()
        let before = library.projectionChecks
        if c.state != .unlocked { await c.unlock() }
        await wait("the restored library's check") { library.projectionChecks > before }
        XCTAssertEqual(library.lastProjectionRefresh, .current, "a restore leaves it current")
        await wait("the library") { library.phase == .ready && library.recipes.count == 1500 }
        c.lock()
        await c.drained()
    }

    func testAFailedRefreshShowsNothingAndTheNextUnlockRetries() async throws {
        _ = try (0..<1500).map {
            try vault.createRecipe(text: "---\ntitle: Dish \($0)\n---\nCook @rice.\n", slug: nil)
        }
        let library = LibraryModel(samplesURL: nil)
        library.attach(vault)
        await wait("the first load") { library.phase == .ready }
        // The vault goes away under the refresh (as on relock, without the
        // library ending its session first).
        vault.invalidate()
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertEqual(library.phase, .ready, "no error is shown")
        XCTAssertNil(library.lastProjectionRefresh)
        library.detach()
        vault.close()

        vault = try FondVault.open(dataDir: directory.path, key: Data(repeating: 6, count: 32))
        library.attach(vault)
        await wait("the retry") { library.lastProjectionRefresh != nil }
        XCTAssertEqual(library.projectionRefreshes, 1)
        library.detach()
    }
}
