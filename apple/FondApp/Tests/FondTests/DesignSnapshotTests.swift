import FondKit
import SwiftUI
import XCTest
@testable import Fond
#if os(iOS)
import UIKit
#endif

/// Renders the real browse and recipe views over a temporary keyed vault for
/// design review on iPhone and iPad (Mac captures come from the
/// `FondDesignCapture` scheme's UI tests, which need real on-screen windows). Development only: skipped unless `FOND_SNAPSHOT_DIR` names an
/// output folder (pass `TEST_RUNNER_FOND_SNAPSHOT_DIR=…` to xcodebuild); the
/// images land in the host's temp folder, printed as `FOND SNAPSHOTS:`.
/// `FOND_SNAPSHOT_PHOTOS` may name a folder of `<sample-slug>.jpg` photos to
/// attach (readable from the host). Never touches the Keychain.
@MainActor
final class DesignSnapshotTests: XCTestCase {
    func testRenderBrowseAndRecipeScreens() async throws {
        #if os(macOS) || !DEBUG
        // The capture fixture is Debug-only; Mac captures come from
        // FondDesignUITests.
        throw XCTSkip("design snapshots run on iPhone and iPad Debug builds")
        #else
        let env = ProcessInfo.processInfo.environment
        guard let requested = env["FOND_SNAPSHOT_DIR"] else {
            throw XCTSkip("set FOND_SNAPSHOT_DIR to render design snapshots")
        }
        // A sandboxed host (macOS) can't write outside its container: fall back
        // to its temp folder and copy from there.
        var out = URL(fileURLWithPath: requested, isDirectory: true)
        let probe = out.appendingPathComponent(".probe")
        if (try? FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)) == nil
            || (try? Data().write(to: probe)) == nil {
            out = FileManager.default.temporaryDirectory.appendingPathComponent("fond-snapshots", isDirectory: true)
            try FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
        }
        try? FileManager.default.removeItem(at: probe)
        print("FOND SNAPSHOTS: \(out.path)")
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("fond-snap-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let vault = try FondVault.open(dataDir: dir.path, key: Data(repeating: 1, count: 32))
        defer { vault.close() }

        var photos: [String: Data] = [:]
        if let folder = env["FOND_SNAPSHOT_PHOTOS"] {
            for slug in ["chicken-adobo", "chocolate-chip-cookies", "simple-eggs"] {
                let url = URL(fileURLWithPath: folder).appendingPathComponent("\(slug).jpg")
                photos[slug] = try? Data(contentsOf: url)
            }
        }
        let library = LibraryModel()
        let adobo: String
        // Snapshots were asked for, so a broken fixture fails loudly.
        adobo = try await DesignFixture.populate(vault, library: library, photos: photos)
        let session = CookSessionModel()

        // With FOND_SNAPSHOT_EXTERNAL set, each window stays on screen while a
        // host script grabs it (`<name>.ready` names it), e.g. with
        // `xcrun simctl io <device> screenshot`, so bars and popovers render as
        // they do for real.
        let external = env["FOND_SNAPSHOT_EXTERNAL"] != nil
        func handoff(_ name: String) async throws {
            try "".write(to: out.appendingPathComponent("\(name).ready"), atomically: true, encoding: .utf8)
            try await Task.sleep(for: .milliseconds(3500))
        }

        func screen(_ view: some View) -> some View {
            view
                .environmentObject(library)
                .environmentObject(session)
                .environmentObject(VaultController(directory: dir))
        }
        func recipe(_ preview: ScalePreview? = nil) -> AnyView {
            AnyView(screen(NavigationStack { RecipeView(recipeID: adobo) }
                .tint(FondTheme.olive)
                .environment(\.scalePreview, preview)))
        }
        let scaled = ScalePreview(servings: 6, smart: true)
        let explained = ScalePreview(servings: 6, smart: true, explainFirstRule: true)

        let size = UIScreen.main.bounds.size
        let device = UIDevice.current.userInterfaceIdiom == .pad ? "ipad" : "iphone"
        let shots: [(String, AnyView, UIUserInterfaceStyle, DynamicTypeSize)] = [
            ("\(device)-library-light", AnyView(screen(LibraryView())), .light, .large),
            ("\(device)-library-dark", AnyView(screen(LibraryView())), .dark, .large),
            ("\(device)-recipe-light", recipe(), .light, .large),
            ("\(device)-recipe-dark", recipe(), .dark, .large),
            ("\(device)-recipe-ax", recipe(), .light, .accessibility2),
            ("\(device)-recipe-scaled-light", recipe(scaled), .light, .large),
            ("\(device)-recipe-scaled-dark", recipe(scaled), .dark, .large),
            ("\(device)-recipe-rule-light", recipe(explained), .light, .large),
            ("\(device)-split-light", AnyView(screen(LibraryView(selection: adobo))), .light, .large),
        ] + (device == "ipad" ? [
            ("ipad-tags-light", AnyView(screen(NavigationStack { LibrarySidebar().tint(FondTheme.olive) })), .light, .large),
            ("ipad-tags-dark", AnyView(screen(NavigationStack { LibrarySidebar().tint(FondTheme.olive) })), .dark, .large),
        ] : [
            // Tags are a filter menu at compact width: show a filtered list.
            ("iphone-filtered-light", AnyView(screen(LibraryView())), .light, .large),
            ("iphone-filtered-dark", AnyView(screen(LibraryView())), .dark, .large),
        ])
        let only = env["FOND_SNAPSHOT_ONLY"].map { Set($0.split(separator: ",").map(String.init)) }
        func shoot(_ name: String, _ view: AnyView, _ style: UIUserInterfaceStyle, _ type: DynamicTypeSize) async throws {
            guard only?.contains(name) ?? true else { return }
            let host = UIHostingController(rootView: view.dynamicTypeSize(type))
            let scene = try XCTUnwrap(
                UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
            let window = UIWindow(windowScene: scene)
            window.frame = CGRect(origin: .zero, size: size)
            window.windowLevel = .alert + 1
            window.overrideUserInterfaceStyle = style
            window.rootViewController = host
            window.makeKeyAndVisible()
            try await Task.sleep(for: .milliseconds(2500))
            if external {
                try await handoff(name)
            } else {
                let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                    window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
                }
                try XCTUnwrap(image.pngData()).write(to: out.appendingPathComponent("\(name).png"))
            }
            window.isHidden = true
        }
        for (name, view, style, type) in shots {
            library.selectedTag = name.contains("filtered") ? "filipino" : nil
            try await shoot(name, view, style, type)
        }
        library.selectedTag = nil

        // The folder import sheet, on the real model over a folder in the
        // simulator's temp directory: preview, then the result.
        let folder = try DesignFixture.importFolder(in: dir, photo: photos["chocolate-chip-cookies"])
        let model = library.folderImport
        model.picked(.success(folder))
        try await DesignFixture.waitUntil { if case .preview = model.phase { true } else { false } }
        func sheet() -> AnyView {
            AnyView(screen(FolderImportView(model: model)))
        }
        try await shoot("\(device)-import-preview-light", sheet(), .light, .large)
        try await shoot("\(device)-import-preview-dark", sheet(), .dark, .large)
        try await shoot("\(device)-import-preview-ax", sheet(), .light, .accessibility2)
        model.startImport()
        try await DesignFixture.waitUntil { if case .finished = model.phase { true } else { false } }
        try await shoot("\(device)-import-result-light", sheet(), .light, .large)
        try await shoot("\(device)-import-result-dark", sheet(), .dark, .large)
        model.lockDown()

        // Editing (#181): the form with a photo that keeps its location, the
        // Cooklang text, Recently Deleted, and two versions to compare.
        UserDefaults.standard.set(PhotoLocation.Policy.keep.rawValue, forKey: PhotoLocation.policyKey)
        defer { UserDefaults.standard.removeObject(forKey: PhotoLocation.policyKey) }
        _ = try vault.attachPhoto(recipeId: adobo, bytes: RecipeEditorTests.jpeg(gps: true))
        library.reloadAll()
        func editorShot(_ mode: RecipeEditorModel.Mode) -> AnyView {
            AnyView(screen(EditorSnapshotHost(recipeID: adobo, mode: mode)))
        }
        try await shoot("\(device)-editor-light", editorShot(.form), .light, .large)
        try await shoot("\(device)-editor-dark", editorShot(.form), .dark, .large)
        try await shoot("\(device)-editor-ax", editorShot(.form), .light, .accessibility2)
        try await shoot("\(device)-editor-cooklang", editorShot(.cooklang), .light, .large)
        if let eggs = library.recipes.first(where: { $0.slug == "simple-eggs" })?.id {
            try vault.deleteRecipe(id: eggs)
        }
        if let curry = library.recipes.first(where: { $0.slug == "thai-green-curry" })?.id,
           let current = try vault.getRecipe(id: curry) {
            _ = try vault.saveRecipeText(id: curry, baseRev: current.displayedRev,
                                         text: current.text + "\nAdd Thai basil at the end.\n")
            _ = try vault.saveRecipeText(id: curry, baseRev: current.displayedRev,
                                         text: current.text + "\nServe with jasmine rice.\n")
            try await shoot("\(device)-versions-light", AnyView(screen(RecipeVersionsView(recipeID: curry))), .light, .large)
        }
        library.reloadAll()
        await library.loadDeleted()
        try await shoot("\(device)-deleted-light",
                        AnyView(screen(NavigationStack { RecentlyDeletedView(inSheet: true) }.tint(FondTheme.olive))),
                        .light, .large)

        // The pantry (#189): Out first, then In Stock; the item editor; and
        // the split at regular width.
        let eggs = try await DesignFixture.populatePantry(vault, library: library)
        func pantryList() -> AnyView {
            AnyView(screen(NavigationStack { PantryList(pantry: library.pantry) }.tint(FondTheme.olive)))
        }
        try await shoot("\(device)-pantry-light", pantryList(), .light, .large)
        try await shoot("\(device)-pantry-dark", pantryList(), .dark, .large)
        try await shoot("\(device)-pantry-ax", pantryList(), .light, .accessibility2)
        try await shoot("\(device)-pantry-item-light",
                        AnyView(screen(NavigationStack { PantryItemEditor(pantry: library.pantry, id: eggs) }
                            .tint(FondTheme.olive))), .light, .large)
        if device == "ipad" {
            try await shoot("ipad-pantry-split-light",
                            AnyView(screen(LibraryView(showingPantry: true, pantrySelection: eggs))), .light, .large)
        }
        // Coverage (#189): Adobo against that pantry, 5 of 7 in stock.
        try await shoot("\(device)-recipe-coverage-light", recipe(), .light, .large)
        try await shoot("\(device)-recipe-coverage-dark", recipe(), .dark, .large)
        try await shoot("\(device)-recipe-coverage-ax", recipe(), .light, .accessibility2)

        // Groceries (#190): the list, Store Mode (iPhone), the line editor,
        // the add-from-recipe review, and the restock offer.
        try await shoot("\(device)-groceries-empty-light",
                        AnyView(screen(NavigationStack { GroceryList(groceries: library.groceries) }.tint(FondTheme.olive))),
                        .light, .large)
        let onions = try await DesignFixture.populateGroceries(vault, library: library, adobo: adobo)
        func groceryList() -> AnyView {
            AnyView(screen(NavigationStack { GroceryList(groceries: library.groceries) }.tint(FondTheme.olive)))
        }
        for (name, scheme, size) in [
            ("light", UIUserInterfaceStyle.light, DynamicTypeSize.large), ("dark", .dark, .large), ("ax", .light, .accessibility2),
        ] {
            try await shoot("\(device)-groceries-\(name)", groceryList(), scheme, size)
            guard device == "iphone" else { continue }
            UserDefaults.standard.set(true, forKey: "fond.groceries.storeMode")
            try await shoot("iphone-groceries-store-\(name)", groceryList(), scheme, size)
            UserDefaults.standard.removeObject(forKey: "fond.groceries.storeMode")
        }
        try await shoot("\(device)-groceries-item-light",
                        AnyView(screen(NavigationStack { GroceryLineEditor(groceries: library.groceries, itemID: onions) }
                            .tint(FondTheme.olive))), .light, .large)
        if device == "ipad" {
            try await shoot("ipad-groceries-split-light",
                            AnyView(screen(LibraryView(showingGroceries: true, grocerySelection: onions))), .light, .large)
        }
        let shown = try XCTUnwrap(try vault.getRecipe(id: adobo)).displayedRev
        func reviewSheet() -> AnyView {
            AnyView(screen(GroceryReviewSheet(library: library, request: GroceryReviewRequest(
                recipeID: adobo, revision: shown, title: "Classic Chicken Adobo", amount: "4 servings",
                scale: nil, rules: false)) { _ in }))
        }
        try await shoot("\(device)-groceries-review-light", reviewSheet(), .light, .large)
        try await shoot("\(device)-groceries-review-dark", reviewSheet(), .dark, .large)
        try await shoot("\(device)-groceries-review-ax", reviewSheet(), .light, .accessibility2)
        let bought = library.groceries.list.toBuy.flatMap(\.lines).filter { ["Milk", "Chicken thighs"].contains($0.name) }
        for line in bought { try await library.groceries.setChecked(line, true) }
        try await DesignFixture.waitUntil { library.groceries.list.inCart.count == 5 }
        let restock = GroceryClearFlow()
        await restock.start(library.groceries, in: library.currentSession)
        restock.toggle(try XCTUnwrap(restock.candidates.first).pantryId)
        try await shoot("\(device)-groceries-restock-light", AnyView(screen(groceryList().sheet(isPresented: .constant(true)) { RestockSheet(flow: restock) })), .light, .large)
        restock.offer = nil
        await restock.dismissed()
        try await DesignFixture.waitUntil { library.groceries.undo != nil && library.groceries.list.inCart.isEmpty }
        try await shoot("\(device)-groceries-undo-light", groceryList(), .light, .large)

        // Meal planning (#191): the week (one day at a time on iPhone, the
        // board on iPad), and the recipe picker.
        let today = try await DesignFixture.populatePlan(vault, library: library)
        func planScreen() -> AnyView {
            device == "ipad"
                ? AnyView(screen(LibraryView(showingPlan: true)))
                : AnyView(screen(PlanDayScreen(plan: library.plan)))
        }
        for (name, scheme, type) in [
            ("light", UIUserInterfaceStyle.light, DynamicTypeSize.large), ("dark", .dark, .large), ("ax", .light, .accessibility2),
        ] {
            try await shoot("\(device)-plan-\(name)", planScreen(), scheme, type)
        }
        try await shoot("\(device)-plan-picker-light", AnyView(screen(
            PlanRecipePicker(plan: library.plan, request: PlanAddRequest(date: today, meal: .lunch)))), .light, .large)
        if let dinner = library.plan.days.first(where: { $0.date == today })?.meals.first(where: { $0.meal == .dinner }),
           let rice = dinner.entries.last {
            try await shoot("\(device)-plan-move-light", AnyView(screen(PlanWeekGrid(plan: library.plan, request: PlanGridRequest(
                mode: .move(rice, from: today, meal: "dinner"))))), .light, .large)
        }
        try await shoot("\(device)-plan-add-light", AnyView(screen(PlanWeekGrid(plan: library.plan, request: PlanGridRequest(
            mode: .add(recipe: adobo, title: "Classic Chicken Adobo"))))), .dark, .large)
        if let range = library.plan.reviewRange {
            func review() -> AnyView {
                AnyView(screen(PlanReviewSheet(library: library, request: PlanReviewRequest(
                    from: range.from, to: range.to, dates: library.plan.entryDates, today: library.plan.today)) { _ in }))
            }
            try await shoot("\(device)-plan-review-light", review(), .light, .large)
            try await shoot("\(device)-plan-review-dark", review(), .dark, .large)
        }

        // Notes, rating, and cooks (#183): the header stars, the section after
        // the method, its sheets, and library rows with rating and last cook.
        _ = try vault.setRating(recipe: adobo, score: 4)
        _ = try vault.addNote(recipe: adobo, body: "Brown the chicken first: dry it well and sear skin side down until deep gold.")
        _ = try vault.addNote(recipe: adobo, body: "Coconut vinegar works if the cane vinegar runs out.")
        let now = Int64(Date().timeIntervalSince1970)
        _ = try vault.logCook(id: newRecordId(), recipe: adobo, input: CookLogInputDto(
            started: now - 9 * 86_400 - 4_320, finished: now - 9 * 86_400, stepsDone: 7, stepsTotal: 7,
            notes: "Reduced the sauce longer; perfect over garlic rice."))
        _ = try vault.logCook(id: newRecordId(), recipe: adobo, input: CookLogInputDto(
            started: now - 2 * 86_400, finished: now - 2 * 86_400, stepsDone: nil, stepsTotal: nil, notes: nil))
        library.reloadAll()
        try await DesignFixture.waitUntil { library.recipes.contains { $0.rating == 4 } }
        let history = try XCTUnwrap(try vault.recipeJournal(recipe: adobo))
        func journalShot() -> AnyView {
            AnyView(screen(NavigationStack {
                ScrollView {
                    VStack(alignment: .leading, spacing: 16) {
                        StarRating(rating: history.rating) { _ in }
                        JournalSection(recipeID: adobo, journal: history)
                    }
                    .padding(16)
                }
                .navigationTitle("Classic Chicken Adobo")
                #if os(iOS)
                .navigationBarTitleDisplayMode(.inline)
                #endif
            }.tint(FondTheme.olive)))
        }
        try await shoot("\(device)-journal-light", journalShot(), .light, .large)
        try await shoot("\(device)-journal-dark", journalShot(), .dark, .large)
        try await shoot("\(device)-journal-ax", journalShot(), .light, .accessibility2)
        try await shoot("\(device)-journal-library-light", AnyView(screen(LibraryView())), .light, .large)
        try await shoot("\(device)-journal-note-sheet",
                        AnyView(screen(NoteEditorSheet(draft: NoteDraft(noteID: nil, text: "")) { _ in nil })),
                        .light, .large)
        try await shoot("\(device)-journal-cook-sheet",
                        AnyView(screen(CookLogSheet(draft: CookDraft(
                            logID: nil, newID: newRecordId(), finished: Date(), note: "", started: nil)) { _ in nil })),
                        .light, .large)

        // Cook mode (#182): the plan, a step with its timers, the finish, and
        // the lock screen with timers running.
        library.reloadAll()
        let cook = CookSessionModel()
        cook.begin(recipeID: adobo, scale: .toServings(servings: 6), smart: false, scene: nil)
        await cook.load(using: library)
        func cookShot() -> AnyView {
            AnyView(CookModeView().environmentObject(library).environmentObject(cook))
        }
        try await shoot("\(device)-cook-plan-light", cookShot(), .light, .large)
        try await shoot("\(device)-cook-plan-dark", cookShot(), .dark, .large)
        cook.start(in: library)
        await cook.load(using: library)
        cook.go(to: 1)
        if let step = cook.plan?.steps[1], let seconds = step.timers.first?.seconds {
            cook.startTimer(step: step.index, timer: 0, seconds: seconds)
        }
        cook.startFreeTimer(seconds: 18 * 60, label: "Rice")
        try await shoot("\(device)-cook-step-light", cookShot(), .light, .large)
        try await shoot("\(device)-cook-step-dark", cookShot(), .dark, .large)
        try await shoot("\(device)-cook-step-ax", cookShot(), .light, .accessibility2)
        cook.finish()
        try await shoot("\(device)-cook-finish-light", cookShot(), .light, .large)
        // The pantry offer (#189, US3): Garlic marked out, with what's left.
        await cook.preparePantryOffer(using: library)
        if let garlic = cook.pantryOffer?.items.first(where: { $0.name == "Garlic" })?.id {
            cook.togglePantryItem(garlic)
            cook.setPantryLeft(garlic, "2 cloves")
        }
        try await shoot("\(device)-cook-finish-pantry-light", cookShot(), .light, .large)
        try await shoot("\(device)-cook-finish-pantry-dark", cookShot(), .dark, .large)
        try await shoot("\(device)-cook-finish-pantry-ax", cookShot(), .light, .accessibility2)
        cook.dropPlanForLock()
        let lock = AnyView(LockView()
            .environmentObject(VaultController(directory: dir))
            .environmentObject(cook)
            .tint(FondTheme.olive))
        try await shoot("\(device)-lock-timers-light", lock, .light, .large)
        try await shoot("\(device)-lock-timers-dark", lock, .dark, .large)
        cook.end()

        // Backup and export (#184): the Settings section, the backup form, a
        // restore's summary, and onboarding's way back in.
        func backupShot(_ view: some View) -> AnyView {
            AnyView(screen(view.environmentObject(VaultController(directory: dir))))
        }
        try await shoot("\(device)-backup-settings-light", backupShot(NavigationStack {
            Form { BackupSection() }.formStyle(.grouped).navigationTitle("Settings")
        }.tint(FondTheme.olive)), .light, .large)
        try await shoot("\(device)-backup-form-light",
                        backupShot(BackUpSheet(previewPassphrase: "salt pepper thyme")), .light, .large)
        try await shoot("\(device)-backup-form-dark",
                        backupShot(BackUpSheet(previewPassphrase: "salt pepper thyme")), .dark, .large)
        let staged = VaultController.StagedLibrary(
            name: "staging", keyID: "preview",
            contents: .snapshot(SnapshotSummaryDto(
                recipes: 128, revisions: 214, photos: 96, photoBytes: 180_000_000, notes: 41, cooks: 77,
                created: Int64(Date().timeIntervalSince1970) - 3 * 86_400)))
        let backupFile = URL(fileURLWithPath: "/tmp/fond-backup-2026-12-02.fondbackup")
        try await shoot("\(device)-restore-summary-light", backupShot(ReplaceLibrarySheet(
            source: .snapshot(backupFile), fresh: false, previewing: staged)), .light, .large)
        try await shoot("\(device)-restore-summary-dark", backupShot(ReplaceLibrarySheet(
            source: .snapshot(backupFile), fresh: false, previewing: staged)), .dark, .large)
        try await shoot("\(device)-restore-passphrase-ax", backupShot(ReplaceLibrarySheet(
            source: .snapshot(backupFile), fresh: true)), .light, .accessibility2)
        let onboardingDir = dir.appendingPathComponent("onboarding", isDirectory: true)
        let onboarding = VaultController(directory: onboardingDir)
        onboarding.evaluate()
        try await shoot("\(device)-onboarding-light", AnyView(VaultGate { EmptyView() }
            .environmentObject(onboarding).environmentObject(session).tint(FondTheme.olive)), .light, .large)

        // A fresh, empty library with its two ways in.
        let emptyDir = dir.appendingPathComponent("empty", isDirectory: true)
        try FileManager.default.createDirectory(at: emptyDir, withIntermediateDirectories: true)
        let emptyVault = try FondVault.open(dataDir: emptyDir.path, key: Data(repeating: 2, count: 32))
        defer { emptyVault.close() }
        let emptyLibrary = LibraryModel()
        emptyLibrary.attach(emptyVault)
        try await DesignFixture.waitUntil { emptyLibrary.phase == .ready }
        let empty = AnyView(LibraryView()
            .environmentObject(emptyLibrary)
            .environmentObject(session)
            .environmentObject(VaultController(directory: emptyDir)))
        try await shoot("\(device)-empty-light", empty, .light, .large)
        try await shoot("\(device)-empty-dark", empty, .dark, .large)
        #endif
    }
}

#if os(iOS) && DEBUG
/// The editor sheet's content in a given mode, for snapshots.
private struct EditorSnapshotHost: View {
    let recipeID: String
    let mode: RecipeEditorModel.Mode
    @EnvironmentObject private var library: LibraryModel

    var body: some View {
        RecipeEditorView(request: .edit(recipeID: recipeID), library: library, initialMode: mode)
    }
}
#endif
