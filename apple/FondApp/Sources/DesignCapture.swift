#if DEBUG
import FondKit
import ImageIO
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
        case split, empty, scaled, rule, importPreview, importResult, editor, deleted, versions, pantry, coverage, groceries, plan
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
        default: nil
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

    /// A fond home for the import captures: a sample's exact copy (already
    /// imported), an edited sample under its name, new recipes (one with a
    /// photo), and a file that can't be imported.
    static func importFolder(in dir: URL, photo: Data?) throws -> URL {
        let root = dir.appendingPathComponent("Recipes from fond", isDirectory: true)
        let recipes = root.appendingPathComponent("recipes", isDirectory: true)
        let fm = FileManager.default
        try fm.createDirectory(at: recipes.appendingPathComponent("weeknight"), withIntermediateDirectories: true)
        try fm.createDirectory(at: root.appendingPathComponent("photos/a1"), withIntermediateDirectories: true)
        if let samples = Bundle.main.url(forResource: "recipes", withExtension: nil) {
            let adobo = samples.appendingPathComponent("chicken-adobo.cook")
            try fm.copyItem(at: adobo, to: recipes.appendingPathComponent("chicken-adobo.cook"))
            let eggs = try String(contentsOf: samples.appendingPathComponent("simple-eggs.cook"), encoding: .utf8)
            try (eggs + "\nFinish with chives.\n").write(
                to: recipes.appendingPathComponent("simple-eggs.cook"), atomically: true, encoding: .utf8)
        }
        let image = photo ?? Data()
        let pancakes = image.isEmpty ? "" : "image: photos/a1/pancakes.jpg\n"
        if !image.isEmpty {
            try image.write(to: root.appendingPathComponent("photos/a1/pancakes.jpg"))
        }
        let files: [(String, String)] = [
            ("buttermilk-pancakes.cook", "---\ntitle: Buttermilk Pancakes\n\(pancakes)---\nWhisk @flour{2%cups} with @buttermilk{2%cups}.\n"),
            ("weeknight/garlic-noodles.cook", "---\ntitle: Garlic Noodles\n---\nToss @noodles{200%g} with @garlic{6%cloves}.\n"),
            ("weeknight/tomato-soup.cook", "---\ntitle: Roasted Tomato Soup\n---\nRoast @tomatoes{1%kg}.\n"),
            ("lemon-bars.cook", "---\ntitle: Lemon Bars\nimage: https://example.com/lemon.jpg\n---\nBake @butter{200%g}.\n"),
        ]
        for (path, text) in files {
            try text.write(to: recipes.appendingPathComponent(path), atomically: true, encoding: .utf8)
        }
        try Data([0xFF, 0xFE, 0x00]).write(to: recipes.appendingPathComponent("scan.cook"))
        return root
    }

    /// A small JPEG that says where it was taken (GPS and a city).
    static func locatedJPEG() -> Data {
        let width = 4, height = 2
        var pixels = [UInt8](repeating: 0x80, count: width * height * 4)
        guard let context = CGContext(
            data: &pixels, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
            space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue),
              let image = context.makeImage() else { return Data() }
        let data = NSMutableData()
        guard let destination = CGImageDestinationCreateWithData(data, "public.jpeg" as CFString, 1, nil) else {
            return Data()
        }
        let props: [CFString: Any] = [
            kCGImagePropertyGPSDictionary: [kCGImagePropertyGPSLatitude: 37.33, kCGImagePropertyGPSLatitudeRef: "N"],
        ]
        CGImageDestinationAddImage(destination, image, props as CFDictionary)
        CGImageDestinationFinalize(destination)
        return data as Data
    }

    /// A kitchen's pantry (#189): eleven in stock, three out, two deleted.
    /// Returns the Eggs item's ID.
    static func populatePantry(_ vault: FondVault, library: LibraryModel) async throws -> String {
        let items: [(String, Bool, String?, String?, String?, String?)] = [
            ("Bay leaves", true, nil, nil, nil, nil), ("Black peppercorns", true, "1", "jar", nil, nil),
            ("Butter", true, "250", "g", nil, "2026-12-20"), ("Chicken thighs", false, nil, nil, "1 kg", nil),
            ("Eggs", true, "6", nil, "12", "2026-12-22"), ("Flour", true, "2", "kg", nil, nil),
            ("Garlic", true, "1", "head", nil, nil), ("Milk", false, nil, nil, "1 l", nil),
            ("Olive oil", true, "1/2", "bottle", nil, nil), ("Rice", true, "1 1/2", "kg", nil, nil),
            ("Salt", true, nil, nil, nil, nil), ("Soy sauce", true, "1/2", "bottle", nil, nil),
            ("White vinegar", false, nil, nil, nil, nil), ("Yeast", true, "3", "packets", nil, "2027-03-02"),
        ]
        var eggs = ""
        for (name, present, qty, unit, par, expiry) in items {
            let id = try vault.pantryAdd(name: name).id
            if name == "Eggs" { eggs = id }
            let set: (String?) -> FieldEditDto = { $0.map { .set(text: $0) } ?? .keep }
            _ = try vault.pantryEdit(id: id, edit: PantryEditDto(
                name: nil, qty: set(qty), unit: set(unit), par: set(par), expiry: set(expiry)))
            if !present { _ = try vault.pantrySetPresent(id: id, present: false) }
        }
        for name in ["Oat milk", "Saffron"] {
            _ = try vault.pantryDelete(id: try vault.pantryAdd(name: name).id)
        }
        library.pantry.reload()
        try await waitUntil { library.pantry.items.count == items.count }
        return eggs
    }

    /// A grocery list (#190) from two recipes and by hand: nine lines to buy,
    /// three in the cart. Returns an item of the Onions line.
    static func populateGroceries(_ vault: FondVault, library: LibraryModel, adobo: String) async throws -> String {
        func recipe(_ slug: String) throws -> String {
            guard let id = library.recipes.first(where: { $0.slug == slug })?.id else {
                throw Failure(description: "the sample \(slug) is missing")
            }
            return id
        }
        func rows(_ items: [(String, String, String?)]) -> [GroceryNewDto] {
            items.map { GroceryNewDto(name: $0.0, qty: $0.1, unit: $0.2) }
        }
        let onions = try vault.groceryAddFromRecipe(recipe: adobo, rows: rows([
            ("Onions", "1", nil), ("Garlic", "6", "cloves"), ("Chicken thighs", "2", "lbs"),
            ("White vinegar", "1/2", "cup"),
        ]))[0]
        _ = try vault.groceryAddFromRecipe(recipe: try recipe("thai-green-curry"), rows: rows([
            ("Onions", "1/2", nil), ("Garlic", "2", "cloves"), ("Thai basil", "1", "bunch"),
            ("Coconut milk", "2", "cans"),
        ]))
        _ = try vault.groceryAddFromRecipe(recipe: try recipe("chocolate-chip-cookies"), rows: rows([
            ("Butter", "200", "g"),
        ]))
        for item in rows([("Butter", "1", "stick"), ("Lemons", "2", nil), ("Milk", "1", "l")]) {
            _ = try vault.groceryAdd(item: item)
        }
        let cart = try rows([("Eggs", "12", nil), ("Coffee", "", nil), ("Rice", "1", "kg")])
            .map { try vault.groceryAdd(item: $0) }
        _ = try vault.grocerySetChecked(ids: cart, checked: true)
        library.groceries.reload()
        try await waitUntil { library.groceries.toBuyCount == 9 && library.groceries.list.inCart.count == 3 }
        return onions
    }

    /// This week's meal plan (#191): dinner most days, two meals today, and
    /// three on the last day. Returns today's stored date.
    static func populatePlan(_ vault: FondVault, library: LibraryModel) async throws -> String {
        // Two of the mockups' recipes; the samples may have been deleted.
        let made = [
            "garlic-rice": try vault.createRecipe(
                text: "---\ntitle: Garlic Rice\ntime: 20 min\n---\nFry @garlic{4%cloves} in @oil{2%tbsp}, then @cooked rice{3%cups}.\n",
                slug: nil),
            "cilbir": try vault.createRecipe(
                text: "---\ntitle: Çılbır\ntime: 25 min\n---\nPoach @eggs{2} over @yogurt{1%cup} with @chili butter{2%tbsp}.\n",
                slug: nil),
        ]
        // Every recipe, whatever tag the library is filtered by.
        let all = try vault.listRecipes(tag: nil)
        func recipe(_ slug: String) throws -> String {
            guard let id = made[slug] ?? all.first(where: { $0.slug == slug })?.id else {
                throw Failure(description: "the sample \(slug) is missing")
            }
            return id
        }
        let today = CalendarDay.today()
        let days = try vault.planWeek(day: today, firstWeekday: library.plan.firstWeekday).days.map(\.date)
        let meals: [(Int, MealDto, String)] = [
            (0, .dinner, "thai-green-curry"), (1, .breakfast, "cilbir"), (1, .dinner, "garlic-rice"),
            (3, .dinner, "thai-green-curry"), (4, .lunch, "cilbir"), (4, .dinner, "chicken-adobo"),
            (6, .breakfast, "cilbir"), (6, .dinner, "chicken-adobo"), (6, .snack, "chocolate-chip-cookies"),
        ]
        for (index, meal, slug) in meals where index < days.count {
            _ = try vault.planAdd(recipe: try recipe(slug), date: days[index], meal: meal)
        }
        // Today: Adobo (with its photo) and Garlic Rice share dinner.
        if let i = days.firstIndex(of: today) {
            let dinner = try vault.planWeek(day: today, firstWeekday: library.plan.firstWeekday).days[i]
                .meals.first { $0.meal == .dinner }?.entries ?? []
            _ = try vault.planRemove(ids: dinner.map(\.id))
            _ = try vault.planAdd(recipe: try recipe("chicken-adobo"), date: days[i], meal: .dinner)
            _ = try vault.planAdd(recipe: try recipe("garlic-rice"), date: days[i], meal: .dinner)
        }
        library.plan.reload()
        try await waitUntil { library.plan.loaded && library.plan.days.reduce(0) { $0 + $1.entryCount } >= meals.count - 1 }
        return today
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
    @State private var initialEditor: EditorRequest?
    @State private var initialCompare: String?
    @State private var initialShowingDeleted = false
    @State private var initialPantry: String?
    @State private var initialGrocery: String?
    @State private var initialPlan = false
    @State private var failure: String?

    var body: some View {
        Group {
            if let controller {
                LibraryView(selection: adobo, editor: initialEditor, compare: initialCompare,
                            showingDeleted: initialShowingDeleted,
                            showingPantry: initialPantry != nil, pantrySelection: initialPantry,
                            showingGroceries: initialGrocery != nil, grocerySelection: initialGrocery,
                            showingPlan: initialPlan)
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
            if capture.scene == .editor, let adobo {
                _ = try vault.attachPhoto(recipeId: adobo, bytes: DesignFixture.locatedJPEG())
                library.reloadAll()
                initialEditor = .edit(recipeID: adobo)
            }
            if capture.scene == .deleted {
                for slug in ["simple-eggs", "sourdough-bread"] {
                    if let id = library.recipes.first(where: { $0.slug == slug })?.id { try vault.deleteRecipe(id: id) }
                }
                library.reloadAll()
                await library.loadDeleted()
                initialShowingDeleted = true
            }
            if capture.scene == .pantry {
                initialPantry = try await DesignFixture.populatePantry(vault, library: library)
            }
            if capture.scene == .coverage {
                // Adobo with the kitchen's pantry: 5 of 7 in stock.
                _ = try await DesignFixture.populatePantry(vault, library: library)
            }
            if capture.scene == .groceries, let adobo {
                try await DesignFixture.waitUntil { library.recipes.count > 4 }
                _ = try await DesignFixture.populatePantry(vault, library: library)
                initialGrocery = try await DesignFixture.populateGroceries(vault, library: library, adobo: adobo)
            }
            if capture.scene == .plan {
                try await DesignFixture.waitUntil { library.recipes.count > 4 }
                _ = try await DesignFixture.populatePantry(vault, library: library)
                _ = try await DesignFixture.populatePlan(vault, library: library)
                initialPlan = true
            }
            if capture.scene == .versions,
               let curry = library.recipes.first(where: { $0.slug == "thai-green-curry" })?.id,
               let current = try vault.getRecipe(id: curry) {
                _ = try vault.saveRecipeText(id: curry, baseRev: current.displayedRev,
                                             text: current.text + "\nAdd Thai basil at the end.\n")
                _ = try vault.saveRecipeText(id: curry, baseRev: current.displayedRev,
                                             text: current.text + "\nServe with jasmine rice.\n")
                library.reloadAll()
                initialCompare = curry
            }
            controller = VaultController(directory: dir)
            if capture.scene == .importPreview || capture.scene == .importResult {
                // A folder inside the app's own temp directory (the sandbox
                // allows it); the sheet opens over the library.
                let folder = try DesignFixture.importFolder(in: dir, photo: capture.photos["chocolate-chip-cookies"])
                let model = library.folderImport
                model.picked(.success(folder))
                try await DesignFixture.waitUntil { if case .preview = model.phase { true } else { false } }
                if capture.scene == .importResult {
                    model.startImport()
                    try await DesignFixture.waitUntil { if case .finished = model.phase { true } else { false } }
                }
            }
        } catch {
            library.detach()
            opened?.close()
            try? FileManager.default.removeItem(at: dir)
            failure = "Design capture failed: \(error)"
        }
    }
}
#endif
