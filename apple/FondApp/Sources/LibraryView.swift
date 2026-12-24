import SwiftUI
import FondKit

/// The library on the vault (R-03): tags | recipes | recipe.
///
/// At regular width (Mac, iPad) all three columns show. At compact width
/// (iPhone) the library opens on the recipe list, because finding is mostly
/// search; tags become a filter menu in its toolbar. A three-column split that
/// starts on its content column drops that column's title on iPhone, so
/// compact width uses two columns instead.
struct LibraryView: View {
    @EnvironmentObject private var library: LibraryModel
    @EnvironmentObject private var session: CookSessionModel
    /// This scene's identity for cook mode: it outlives the view (relock).
    @SceneStorage("fond.scene") private var sceneID = ""
    @State private var selection: String?
    @State private var columns: NavigationSplitViewVisibility = .all
    /// Survives the split being rebuilt when the size class changes; dies
    /// with this view (lock, window close).
    @State private var scaleMemory = ScaleMemory()
    /// This window's sheets (never shared with another window).
    @State private var editorRequest: EditorRequest?
    @State private var comparing: CompareRequest?
    /// Compare to open once the editor sheet has gone.
    @State private var pendingCompare: CompareRequest?
    @State private var presentingDeleted = false
    @State private var showingDeleted = false
    /// The content column shows the pantry (#189), with its own selection.
    @State private var showingPantry = false
    @State private var pantrySelection: String?
    /// The content column shows the grocery list (#190), with its own selection.
    @State private var showingGroceries = false
    @State private var grocerySelection: String?
    /// The list over a recipe at compact width (Show List after adding).
    @State private var presentingGroceries = false
    #if os(iOS)
    @Environment(\.horizontalSizeClass) private var sizeClass
    #endif

    init(
        selection: String? = nil, editor: EditorRequest? = nil, compare: String? = nil,
        showingDeleted: Bool = false, showingPantry: Bool = false, pantrySelection: String? = nil,
        showingGroceries: Bool = false, grocerySelection: String? = nil
    ) {
        _selection = State(initialValue: selection)
        _editorRequest = State(initialValue: editor)
        _comparing = State(initialValue: compare.map { CompareRequest(recipeID: $0) })
        _showingDeleted = State(initialValue: showingDeleted)
        _showingPantry = State(initialValue: showingPantry)
        _pantrySelection = State(initialValue: pantrySelection)
        _showingGroceries = State(initialValue: showingGroceries)
        _grocerySelection = State(initialValue: grocerySelection)
    }

    private var actions: LibraryActions {
        LibraryActions(
            newRecipe: { if library.phase == .ready { editorRequest = .new } },
            edit: { id in editorRequest = .edit(recipeID: id) },
            compare: { request in comparing = request },
            showDeleted: { presentingDeleted = true },
            showGroceries: showGroceries)
    }

    private func showGroceries() {
        #if os(iOS)
        if sizeClass == .compact {
            presentingGroceries = true
            return
        }
        #endif
        showingPantry = false
        showingDeleted = false
        showingGroceries = true
    }

    var body: some View {
        Group {
            #if os(iOS)
            if sizeClass == .compact {
                NavigationSplitView {
                    RecipeList(selection: $selection, compact: true)
                        .listStyle(.plain)
                        .tint(FondTheme.olive)
                } detail: {
                    detail
                }
            } else {
                threeColumns
            }
            #else
            threeColumns
            #endif
        }
        .environment(\.scaleMemory, scaleMemory)
        .environment(\.cookScene, sceneID)
        .onAppear { if sceneID.isEmpty { sceneID = UUID().uuidString } }
        #if os(iOS)
        .safeAreaInset(edge: .bottom) {
            if session.isActive, !showsCook {
                ReturnToCookingBar { session.claim(scene: sceneID) }
            }
        }
        .fullScreenCover(isPresented: Binding(
            get: { showsCook },
            set: { if !$0 { session.hide() } }
        )) {
            CookModeView()
                .environmentObject(library)
                .environmentObject(session)
        }
        #endif
        .modifier(FolderImportPresenter(model: library.folderImport))
        .modifier(OlderCopyNotice(model: library.olderCopy))
        .environment(\.libraryActions, actions)
        .focusedSceneValue(\.newRecipeAction, actions.newRecipe)
        .sheet(item: $editorRequest, onDismiss: {
            if let next = pendingCompare {
                pendingCompare = nil
                comparing = next
            }
        }) { request in
            RecipeEditorView(
                request: request, library: library,
                onSaved: { id in
                    showingDeleted = false
                    selection = id
                },
                onConflict: { request in pendingCompare = request })
            .environmentObject(library)
        }
        .sheet(item: $comparing) { request in
            RecipeVersionsView(recipeID: request.recipeID, highlight: request.highlight)
                .environmentObject(library)
        }
        .sheet(isPresented: $presentingDeleted) {
            NavigationStack { RecentlyDeletedView(inSheet: true) }
                .environmentObject(library)
                .tint(FondTheme.olive)
                #if os(macOS)
                .frame(minWidth: 460, minHeight: 480)
                #endif
        }
        .sheet(isPresented: $presentingGroceries) {
            NavigationStack {
                GroceryList(groceries: library.groceries, inSheet: true)
            }
            .environmentObject(library)
            .tint(FondTheme.olive)
        }
        // A recipe that left the list (deleted, or filtered out) is deselected.
        .onChange(of: library.recipes) { _, recipes in
            if let id = selection, library.results == nil, !recipes.contains(where: { $0.id == id }) {
                selection = nil
            }
        }
    }

    /// The cook screen belongs to this scene and should be up.
    private var showsCook: Bool {
        session.isActive && session.presented && !sceneID.isEmpty && session.ownerScene == sceneID
    }

    private var threeColumns: some View {
        NavigationSplitView(columnVisibility: $columns) {
            LibrarySidebar(
                showingDeleted: $showingDeleted, showingPantry: $showingPantry, showingGroceries: $showingGroceries)
                .navigationSplitViewColumnWidth(min: 200, ideal: 230, max: 300)
                .tint(FondTheme.olive)
        } content: {
            Group {
                if showingPantry {
                    PantryList(pantry: library.pantry, selection: $pantrySelection)
                } else if showingGroceries {
                    GroceryList(groceries: library.groceries, selection: $grocerySelection)
                } else if showingDeleted {
                    RecentlyDeletedView()
                } else {
                    RecipeList(selection: $selection)
                }
            }
            .navigationSplitViewColumnWidth(min: 300, ideal: 340, max: 440)
            .tint(FondTheme.olive)
        } detail: {
            detail
        }
    }

    private var detail: some View {
        NavigationStack {
            if showingPantry {
                if let id = pantrySelection {
                    PantryItemEditor(pantry: library.pantry, id: id)
                        .id(id)
                        .tint(FondTheme.olive)
                } else {
                    ContentUnavailableView(
                        "Choose an item", systemImage: "cabinet",
                        description: Text("Its stock, quantity, par level, and use-by date appear here."))
                }
            } else if showingGroceries {
                GroceryLineEditor(groceries: library.groceries, itemID: grocerySelection)
                    .id(grocerySelection)
                    .tint(FondTheme.olive)
            } else if let id = selection {
                RecipeView(recipeID: id)
                    .id(id)
            } else {
                ContentUnavailableView(
                    "Choose a recipe",
                    systemImage: "fork.knife",
                    description: Text("Its photo, ingredients, and method appear here.")
                )
            }
        }
    }
}

// MARK: - Sidebar

enum SidebarItem: Hashable {
    case all
    case pantry
    case groceries
    case tag(String)
    case deleted
}

struct LibrarySidebar: View {
    @EnvironmentObject private var library: LibraryModel
    /// The content column shows Recently Deleted.
    var showingDeleted: Binding<Bool> = .constant(false)
    /// The content column shows the pantry.
    var showingPantry: Binding<Bool> = .constant(false)
    /// The content column shows the grocery list.
    var showingGroceries: Binding<Bool> = .constant(false)
    #if os(iOS)
    @EnvironmentObject private var vault: VaultController
    @EnvironmentObject private var sync: SyncController
    @State private var showingSettings = false
    #endif

    private var selection: Binding<SidebarItem?> {
        Binding(
            get: {
                if showingPantry.wrappedValue { return .pantry }
                if showingGroceries.wrappedValue { return .groceries }
                if showingDeleted.wrappedValue { return .deleted }
                return library.selectedTag.map(SidebarItem.tag) ?? .all
            },
            set: { item in
                showingDeleted.wrappedValue = item == .deleted
                showingPantry.wrappedValue = item == .pantry
                showingGroceries.wrappedValue = item == .groceries
                switch item {
                case .tag(let name): library.selectedTag = name
                case .all, .pantry, .groceries, .deleted, nil: library.selectedTag = nil
                }
            }
        )
    }

    var body: some View {
        List(selection: selection) {
            Label("All Recipes", systemImage: "book.closed")
                .badge(library.totalCount)
                .tag(SidebarItem.all)
            PantrySidebarLabel(pantry: library.pantry)
                .tag(SidebarItem.pantry)
            GrocerySidebarLabel(groceries: library.groceries)
                .tag(SidebarItem.groceries)
            if !library.tags.isEmpty {
                Section("Tags") {
                    ForEach(library.tags) { tag in
                        Label(tag.name, systemImage: "tag")
                            .badge(Int(tag.count))
                            .tag(SidebarItem.tag(tag.name))
                    }
                }
            }
            if !library.deleted.isEmpty || showingDeleted.wrappedValue {
                Section {
                    Label("Recently Deleted", systemImage: "trash")
                        .badge(library.deleted.count)
                        .tag(SidebarItem.deleted)
                }
            }
        }
        .navigationTitle("fond")
        #if os(iOS)
        .toolbar {
            ToolbarItem {
                Button("Settings", systemImage: "gearshape") { showingSettings = true }
            }
        }
        .sheet(isPresented: $showingSettings, onDismiss: library.folderImport.presentPendingPicker) {
            SettingsView()
                .environmentObject(vault)
                .environmentObject(library)
                .environmentObject(sync)
        }
        #endif
    }
}

// MARK: - Recipe list

struct RecipeList: View {
    @EnvironmentObject private var library: LibraryModel
    @Environment(\.libraryActions) private var actions
    @Binding var selection: String?
    /// Compact width: no sidebar, so tags and Settings live in this toolbar.
    var compact = false
    #if os(iOS)
    @EnvironmentObject private var vault: VaultController
    @EnvironmentObject private var sync: SyncController
    @State private var showingSettings = false
    @State private var showingPantry = false
    @State private var showingGroceries = false
    #endif

    private var rows: [VaultRecipeSummaryDto] { library.results ?? library.recipes }
    @State private var deleting: VaultRecipeSummaryDto?
    private var searching: Bool { library.results != nil }

    var body: some View {
        List(selection: $selection) {
            ForEach(rows) { recipe in
                RecipeRow(recipe: recipe)
                    .tag(recipe.id)
                    .contextMenu {
                        Button("Edit", systemImage: "pencil") { actions.edit(recipe.id) }
                        Divider()
                        Button("Delete", systemImage: "trash", role: .destructive) { deleting = recipe }
                    }
                    .swipeActions(edge: .trailing, allowsFullSwipe: false) {
                        Button("Delete", systemImage: "trash", role: .destructive) { deleting = recipe }
                    }
            }
        }
        .confirmationDialog(
            "Delete “\(deleting?.title ?? "")”?",
            isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } }),
            titleVisibility: .visible,
            presenting: deleting
        ) { recipe in
            Button("Delete Recipe", role: .destructive) {
                if selection == recipe.id { selection = nil }
                Task { try? await library.delete(recipe.id) }
            }
            Button("Cancel", role: .cancel) {}
        } message: { _ in
            Text("It moves to Recently Deleted, with its photos, where you can restore it.")
        }
        .overlay { overlay }
        .safeAreaInset(edge: .bottom) { importBanner }
        .navigationTitle(library.selectedTag ?? "Recipes")
        #if os(iOS)
        .navigationBarTitleDisplayMode(.large)
        #endif
        .searchable(text: $library.query, prompt: "Title, ingredient, or tag")
        .toolbar {
            #if os(iOS)
            if compact {
                ToolbarItem(placement: .topBarLeading) { TagFilterMenu() }
                ToolbarItem(placement: .topBarLeading) {
                    Button("Pantry", systemImage: "cabinet") { showingPantry = true }
                }
                ToolbarItem(placement: .topBarLeading) {
                    Button("Groceries", systemImage: "cart") { showingGroceries = true }
                }
            }
            #endif
            ToolbarItem(placement: .primaryAction) {
                Button("New Recipe", systemImage: "plus") { actions.newRecipe() }
                    .disabled(library.phase != .ready)
                    .help("New Recipe (⌘N)")
            }
            ToolbarItem {
                Menu("More", systemImage: "ellipsis.circle") {
                    Button("Import Cooklang Folder…", systemImage: "folder.badge.plus") {
                        library.folderImport.choose()
                    }
                    .disabled(library.phase != .ready)
                    Button("Add Sample Recipes", systemImage: "square.and.arrow.down") {
                        library.importSamples()
                    }
                    .disabled(!library.canImportSamples || importing)
                    #if os(iOS)
                    if compact {
                        Divider()
                        Button("Settings", systemImage: "gearshape") { showingSettings = true }
                    }
                    #endif
                }
            }
        }
        #if os(iOS)
        .sheet(isPresented: $showingSettings, onDismiss: library.folderImport.presentPendingPicker) {
            SettingsView()
                .environmentObject(vault)
                .environmentObject(library)
                .environmentObject(sync)
        }
        .navigationDestination(isPresented: $showingPantry) {
            PantryList(pantry: library.pantry)
        }
        .navigationDestination(isPresented: $showingGroceries) {
            GroceryList(groceries: library.groceries)
        }
        #endif
    }

    /// Import progress or failure in a library that already has recipes (the
    /// empty state shows its own).
    @ViewBuilder
    private var importBanner: some View {
        if !library.isEmpty {
            switch library.importState {
            case .importing(let done, let total):
                ProgressView(value: Double(done), total: Double(total)) {
                    Text("Adding sample recipes… \(done) of \(total)").font(.footnote)
                }
                .padding(.horizontal)
                .padding(.vertical, 10)
                .background(.bar)
            case .failed(let message):
                HStack(alignment: .firstTextBaseline) {
                    Label(message, systemImage: "exclamationmark.triangle")
                        .font(.footnote)
                    Spacer()
                    Button("Dismiss") { library.dismissImportError() }
                        .font(.footnote)
                }
                .padding(.horizontal)
                .padding(.vertical, 10)
                .background(.bar)
            case .idle:
                EmptyView()
            }
        }
    }

    private var importing: Bool {
        if case .importing = library.importState { return true }
        return false
    }

    @ViewBuilder
    private var overlay: some View {
        switch library.phase {
        case .closed, .loading:
            ProgressView()
        case .failed(let message):
            ContentUnavailableView {
                Label("Couldn’t open the library", systemImage: "exclamationmark.triangle")
            } description: {
                Text(message)
            } actions: {
                Button("Try Again") { library.reloadAll() }
            }
        case .ready:
            if library.isEmpty, case .importing(let done, let total) = library.importState {
                ProgressView(value: Double(done), total: Double(total)) {
                    Text("Adding sample recipes…")
                } currentValueLabel: {
                    Text("\(done) of \(total)")
                }
                .frame(maxWidth: 260)
                .padding()
            } else if searching, rows.isEmpty {
                ContentUnavailableView.search(text: library.query)
            } else if library.isEmpty {
                EmptyLibrary()
            }
        }
    }
}

#if os(iOS)
/// Tags at compact width: a filter menu, checked on the current tag.
private struct TagFilterMenu: View {
    @EnvironmentObject private var library: LibraryModel
    @Environment(\.libraryActions) private var actions

    var body: some View {
        Menu {
            Picker("Tag", selection: $library.selectedTag) {
                Label {
                    Text("All Recipes")
                    Text(count(library.totalCount))
                } icon: {
                    Image(systemName: "book.closed")
                }
                .tag(String?.none)
                ForEach(library.tags) { tag in
                    Label {
                        Text(tag.name)
                        Text(count(Int(tag.count)))
                    } icon: {
                        Image(systemName: "tag")
                    }
                    .tag(String?.some(tag.name))
                }
            }
            if !library.deleted.isEmpty {
                Divider()
                Button("Recently Deleted", systemImage: "trash") { actions.showDeleted() }
            }
        } label: {
            Label("Tags", systemImage: library.selectedTag == nil
                  ? "line.3.horizontal.decrease.circle"
                  : "line.3.horizontal.decrease.circle.fill")
        }
        .accessibilityLabel("Filter by tag")
        .accessibilityValue(library.selectedTag ?? "All Recipes")
        .disabled(library.isEmpty && library.deleted.isEmpty)
    }

    private func count(_ n: Int) -> String {
        n == 1 ? "1 recipe" : "\(n) recipes"
    }
}
#endif

private struct EmptyLibrary: View {
    @EnvironmentObject private var library: LibraryModel
    @Environment(\.libraryActions) private var actions

    var body: some View {
        ContentUnavailableView {
            Label("Your library is empty", systemImage: "book.closed")
        } description: {
            Text("Write a recipe, import a folder of Cooklang recipes such as your fond folder, or add a few samples to try browsing, scaling, and cook mode.")
        } actions: {
            if case .failed(let message) = library.importState {
                Text(message).font(.footnote).foregroundStyle(.red)
            }
            // Stacked, so both fit the narrow list column on Mac.
            VStack(spacing: 12) {
                Button("New Recipe") { actions.newRecipe() }
                    .buttonStyle(.borderedProminent)
                Button("Import Cooklang Folder…") { library.folderImport.choose() }
                    .buttonStyle(.bordered)
                Button("Add Sample Recipes") { library.importSamples() }
                    .buttonStyle(.bordered)
                    .disabled(!library.canImportSamples)
            }
        }
    }
}

struct RecipeRow: View {
    let recipe: VaultRecipeSummaryDto

    var body: some View {
        HStack(spacing: 12) {
            RecipeThumbnail(recipe: recipe, side: 52)
            VStack(alignment: .leading, spacing: 3) {
                Text(recipe.title)
                    .font(.headline)
                    .lineLimit(2)
                if let meta = metaText {
                    meta
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                        .lineLimit(2)
                        .accessibilityLabel(spokenMeta)
                }
                if !recipe.tags.isEmpty {
                    Text(recipe.tags.prefix(2).joined(separator: " · "))
                        .font(.caption)
                        .foregroundStyle(FondTheme.olive)
                        .lineLimit(1)
                }
            }
            Spacer(minLength: 0)
            if recipe.inConflict {
                Image(systemName: "square.on.square")
                    .foregroundStyle(.secondary)
                    .accessibilityLabel("Two versions")
            }
        }
        .padding(.vertical, 4)
        .accessibilityElement(children: .combine)
    }

    /// Total time · rating · last cooked · source, joined with middle dots.
    private var parts: [Text] {
        var out: [Text] = []
        let time = RecipeFormat.duration(recipe.totalTimeMinutes, fallback: recipe.totalTime)
        if !time.isEmpty { out.append(Text(time)) }
        if let rating = recipe.rating {
            out.append(Text("\(Image(systemName: "star.fill")) \(rating)"))
        }
        if let cooked = recipe.lastCooked { out.append(Text("Cooked \(JournalFormat.short(cooked))")) }
        if !recipe.source.isEmpty { out.append(Text(recipe.source)) }
        return out
    }

    private var metaText: Text? {
        guard let first = parts.first else { return nil }
        return parts.dropFirst().reduce(first) { Text("\($0) · \($1)") }
    }

    private var spokenMeta: String {
        var out: [String] = []
        let time = RecipeFormat.duration(recipe.totalTimeMinutes, fallback: recipe.totalTime)
        if !time.isEmpty { out.append(time) }
        if let rating = recipe.rating { out.append("rated \(rating) of 5") }
        if let cooked = recipe.lastCooked { out.append("cooked \(JournalFormat.short(cooked))") }
        if !recipe.source.isEmpty { out.append(recipe.source) }
        return out.joined(separator: ", ")
    }
}

/// A recipe's cover photo, or a quiet olive tile with its initial.
struct RecipeThumbnail: View {
    @EnvironmentObject private var library: LibraryModel
    let recipe: VaultRecipeSummaryDto
    let side: CGFloat
    @State private var image: CGImage?

    var body: some View {
        ZStack {
            if let image {
                Image(decorative: image, scale: 1)
                    .resizable()
                    .aspectRatio(contentMode: .fill)
            } else {
                FondTheme.olive.opacity(0.12)
                Text(initial)
                    .font(.title3.weight(.semibold))
                    .foregroundStyle(FondTheme.olive)
            }
        }
        .frame(width: side, height: side)
        .clipShape(RoundedRectangle(cornerRadius: side * 0.22, style: .continuous))
        .accessibilityHidden(true)
        // Keyed by image version, so a replaced photo reloads.
        .task(id: recipe.coverAssetId) {
            guard let photo = recipe.coverPhotoId, let asset = recipe.coverAssetId else {
                image = nil
                return
            }
            image = await library.thumbnail(recipeID: recipe.id, photoID: photo, assetID: asset)
        }
    }

    private var initial: String {
        recipe.title.first.map { String($0).uppercased() } ?? "·"
    }
}

enum RecipeFormat {
    /// "45 min", "1 h", "1 h 20 min"; the recipe's own text when unparsed.
    static func duration(_ minutes: UInt32?, fallback: String) -> String {
        guard let minutes, minutes > 0 else { return fallback }
        let h = minutes / 60, m = minutes % 60
        switch (h, m) {
        case (0, _): return "\(m) min"
        case (_, 0): return "\(h) h"
        default: return "\(h) h \(m) min"
        }
    }
}

// MARK: - Cooking

extension EnvironmentValues {
    /// The scene a library view is in, for cook mode (empty on the Mac).
    @Entry var cookScene = ""
}

#if os(iOS)
/// Under the library while a cook is on and its screen is closed: the soonest
/// timer and the way back.
private struct ReturnToCookingBar: View {
    @EnvironmentObject private var session: CookSessionModel
    let open: () -> Void

    var body: some View {
        Button(action: open) {
            HStack(spacing: 12) {
                Image(systemName: "flame")
                    .font(.title3)
                    .foregroundStyle(FondTheme.olive)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text("Return to Cooking")
                        .font(.headline)
                    if let detail {
                        Text(detail)
                            .font(.subheadline)
                            .monospacedDigit()
                            .foregroundStyle(.secondary)
                    }
                }
                Spacer(minLength: 0)
                Image(systemName: "chevron.up")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(.secondary)
                    .accessibilityHidden(true)
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 10)
            .frame(maxWidth: .infinity, minHeight: 56)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .glassEffect(.regular.interactive(), in: .rect(cornerRadius: 22, style: .continuous))
        .padding(.horizontal, 12)
        .padding(.bottom, 4)
    }

    /// "Timer 2 · 4:12" for the timer that ends soonest.
    private var detail: String? {
        let timers = session.timers
        guard let next = timers.ordered.first else { return session.plan?.title }
        let left = next.state == .finished
            ? "Done" : KitchenTimerModel.clock(next.secondsLeft(at: timers.now))
        return "\(session.label(for: next)) · \(left)"
    }
}
#endif

/// The Pantry row in the sidebar, counting live items.
private struct PantrySidebarLabel: View {
    @ObservedObject var pantry: PantryModel

    var body: some View {
        Label("Pantry", systemImage: "cabinet")
            .badge(pantry.items.count)
    }
}

/// The Groceries row in the sidebar, counting lines still to buy.
private struct GrocerySidebarLabel: View {
    @ObservedObject var groceries: GroceryModel

    var body: some View {
        Label("Groceries", systemImage: "cart")
            .badge(groceries.toBuyCount)
    }
}
