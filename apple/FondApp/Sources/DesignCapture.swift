#if DEBUG
import FondKit
import SwiftUI
#if os(macOS)
import AppKit
#endif

/// Design captures only (Debug builds; compiled out of Release).
///
/// `FOND_DESIGN_CAPTURE=<scene>` launches the app on a throwaway vault in a
/// temp folder with a fixed key instead of the owner's vault: no unlock, no
/// Keychain, and the real vault is never opened. The `FondDesignCapture`
/// scheme's UI tests use it to grab real on-screen Mac windows.
struct DesignCapture {
    enum Scene: String {
        case split, empty, scaled, rule
    }

    let scene: Scene
    let dark: Bool
    let size: CGSize?
    /// `<sample-slug>` → JPEG bytes.
    let photos: [String: Data]

    static func fromEnvironment() -> DesignCapture? {
        let env = ProcessInfo.processInfo.environment
        guard let raw = env["FOND_DESIGN_CAPTURE"], let scene = Scene(rawValue: raw) else { return nil }
        var size: CGSize?
        if let parts = env["FOND_DESIGN_SIZE"]?.split(separator: "x").compactMap({ Double($0) }), parts.count == 2 {
            size = CGSize(width: parts[0], height: parts[1])
        }
        // `slug:base64;slug:base64`: the sandboxed app can't read the repo.
        var photos: [String: Data] = [:]
        for entry in (env["FOND_DESIGN_PHOTOS"] ?? "").split(separator: ";") {
            let pair = entry.split(separator: ":", maxSplits: 1).map(String.init)
            if pair.count == 2, let data = Data(base64Encoded: pair[1]) { photos[pair[0]] = data }
        }
        return DesignCapture(scene: scene, dark: env["FOND_DESIGN_APPEARANCE"] == "dark", size: size, photos: photos)
    }

    var preview: ScalePreview? {
        switch scene {
        case .scaled: ScalePreview(servings: 6, smart: true)
        case .rule: ScalePreview(servings: 6, smart: true, explainFirstRule: true)
        case .split, .empty: nil
        }
    }
}

@MainActor
enum DesignFixture {
    struct Failure: Error, CustomStringConvertible {
        let description: String
    }

    /// Prefix of every capture vault folder in the temp directory.
    static let folderPrefix = "fond-design-"
    private static var swept = false

    /// Remove capture vaults earlier launches left, once per process. Only
    /// folders untouched for ten minutes go, so a capture still running in
    /// another process keeps its vault.
    static func sweepPreviousRuns() {
        guard !swept else { return }
        swept = true
        let temp = FileManager.default.temporaryDirectory
        let cutoff = Date().addingTimeInterval(-600)
        let entries = (try? FileManager.default.contentsOfDirectory(
            at: temp, includingPropertiesForKeys: [.contentModificationDateKey])) ?? []
        for old in entries where old.lastPathComponent.hasPrefix(folderPrefix) {
            let modified = (try? old.resourceValues(forKeys: [.contentModificationDateKey]))?.contentModificationDate
            if let modified, modified < cutoff {
                try? FileManager.default.removeItem(at: old)
            }
        }
    }

    /// The samples carry no description, so captures give Adobo one (the
    /// bundled sample stays unchanged).
    static let story = """
        description: Vinegar, soy, garlic, and bay, the dish every Filipino \
        household cooks its own way. Braise it a day ahead and it only gets \
        better, the sauce turning glossy and sharp against steamed rice. Ours \
        goes heavy on the garlic and lets the peppercorns stay whole.
        """

    /// Fill a throwaway vault: the samples, any photos, and Adobo's story.
    /// Returns Adobo's ID.
    static func populate(_ vault: FondVault, library: LibraryModel, photos: [String: Data]) async throws -> String {
        library.attach(vault)
        library.importSamples()
        try await waitUntil { library.importState == .idle && library.totalCount > 0 }
        if !photos.isEmpty {
            for recipe in try vault.listRecipes(tag: nil) {
                if let bytes = photos[recipe.slug] {
                    _ = try vault.attachPhoto(recipeId: recipe.id, bytes: bytes)
                }
            }
            library.reloadAll()
            try await waitUntil { library.recipes.contains { $0.coverPhotoId != nil } }
        }
        guard let adobo = library.recipes.first(where: { $0.slug == "chicken-adobo" })?.id,
              let current = try vault.getRecipe(id: adobo) else {
            throw Failure(description: "the sample Adobo is missing")
        }
        let storied = current.text.replacingOccurrences(
            of: "title: Classic Chicken Adobo\n", with: "title: Classic Chicken Adobo\n\(story)\n")
        guard storied != current.text else {
            throw Failure(description: "couldn't add the story: Adobo's title line changed")
        }
        _ = try vault.saveRecipeText(id: adobo, baseRev: current.displayedRev, text: storied)
        library.reloadAll()
        return adobo
    }

    static func waitUntil(_ condition: () -> Bool) async throws {
        let deadline = Date().addingTimeInterval(15)
        while !condition() {
            if Date() > deadline { throw Failure(description: "timed out preparing the library") }
            try await Task.sleep(for: .milliseconds(20))
        }
    }
}

/// The app's root in capture mode.
struct DesignCaptureRoot: View {
    let capture: DesignCapture
    @StateObject private var library = LibraryModel()
    @StateObject private var session = CookSessionModel()
    @State private var controller: VaultController?
    @State private var adobo: String?
    @State private var failure: String?

    var body: some View {
        Group {
            if let controller {
                LibraryView(selection: adobo)
                    .environment(\.scalePreview, capture.preview)
                    .environmentObject(library)
                    .environmentObject(session)
                    .environmentObject(controller)
            } else if let failure {
                Text(failure)
            } else {
                ProgressView()
            }
        }
        .preferredColorScheme(capture.dark ? .dark : .light)
        .task { await prepare() }
    }

    private func prepare() async {
        let temp = FileManager.default.temporaryDirectory
        DesignFixture.sweepPreviousRuns()
        let dir = temp.appendingPathComponent("\(DesignFixture.folderPrefix)\(UUID().uuidString)", isDirectory: true)
        var opened: FondVault?
        do {
            try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            let vault = try FondVault.open(dataDir: dir.path, key: Data(repeating: 1, count: 32))
            opened = vault
            if capture.scene == .empty {
                library.attach(vault)
            } else {
                adobo = try await DesignFixture.populate(vault, library: library, photos: capture.photos)
            }
            #if os(macOS)
            if let size = capture.size, let window = NSApp.windows.first(where: { $0.isVisible }) {
                window.setContentSize(size)
                window.center()
            }
            #endif
            controller = VaultController(directory: dir)
        } catch {
            library.detach()
            opened?.close()
            try? FileManager.default.removeItem(at: dir)
            failure = "Design capture failed: \(error)"
        }
    }
}
#endif
