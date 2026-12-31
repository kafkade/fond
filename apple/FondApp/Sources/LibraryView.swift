import SwiftUI
import FondKit

/// The iPhone's tabs.
enum LibraryTab: String {
    case recipes, plan, pantry, groceries, search
}

/// Where one library window is: the tab at compact width (iPhone), the content
/// column at regular width (Mac, iPad), and what is open in each.
struct LibraryNavigation: Equatable {
    var tab = LibraryTab.recipes
    /// The recipe open beside the list, or pushed on the Recipes tab.
    var selection: String?
    /// The recipe pushed on the Search tab, so each tab keeps its place.
    var searchSelection: String?
    var showingDeleted = false
    /// The content column shows the recipes to plan and the detail the week
    /// (#191).
    var showingPlan = false
    /// The content column shows the pantry (#189), with its own selection.
    var showingPantry = false
    var pantrySelection: String?
    /// The content column shows the grocery list (#190), with its own selection.
    var showingGroceries = false
    var grocerySelection: String?
    /// Counts Show List, which returns the Groceries tab to its list.
    var groceriesVisit = 0

    mutating func showGroceries(compact: Bool) {
        if compact {
            tab = .groceries
            groceriesVisit += 1
        } else {
            showingPantry = false
            showingPlan = false
            showingDeleted = false
            showingGroceries = true
        }
    }

    /// Open a recipe the editor saved: where it was edited, or on Recipes when
    /// it's new.
    mutating func open(saved id: String, isNew: Bool, compact: Bool) {
        showingDeleted = false
        if compact, tab == .search, !isNew {
            searchSelection = id
        } else {
            selection = id
            if compact { tab = .recipes }
        }
    }

    /// Keep the same place when the window changes between tabs and columns
    /// (rotating a large iPhone, resizing on iPad).
    mutating func resize(compact: Bool, searching: Bool) {
        if compact {
            if showingPlan {
                tab = .plan
            } else if showingPantry {
                tab = .pantry
            } else if showingGroceries {
                tab = .groceries
            } else if searching {
                tab = .search
                searchSelection = selection
                selection = nil
            } else {
                tab = .recipes
            }
        } else {
            showingPlan = tab == .plan
            showingPantry = tab == .pantry
            showingGroceries = tab == .groceries
            if tab != .recipes { showingDeleted = false }
            if tab == .search, let id = searchSelection { selection = id }
            searchSelection = nil
        }
    }

    /// Close recipes that were deleted, whichever tab they are open on.
    mutating func close(deleted ids: [String]) {
        if let id = selection, ids.contains(id) { selection = nil }
        if let id = searchSelection, ids.contains(id) { searchSelection = nil }
    }
}

/// The library on the vault (R-03): tags | recipes | recipe.
///
/// At regular width (Mac, iPad) all three columns show. At compact width
/// (iPhone) a tab bar holds Recipes, Plan, Pantry, Groceries, and Search, and tags
/// become a filter menu in the recipe list's toolbar. A three-column split that
/// starts on its content column drops that column's title on iPhone, so the
/// recipe tabs use two columns instead.
struct LibraryView: View {
    @EnvironmentObject private var library: LibraryModel
    @EnvironmentObject private var session: CookSessionModel
    /// This scene's identity for cook mode: it outlives the view (relock).
    @SceneStorage("fond.scene") private var sceneID = ""
    @State private var navigation: LibraryNavigation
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
    #if os(iOS)
    @Environment(\.horizontalSizeClass) private var sizeClass
    /// The tab to return to after a relock, which happens whenever fond leaves
    /// the screen. Only the tab's name is kept, never what was open on it.
    @SceneStorage("fond.tab") private var savedTab = LibraryTab.recipes
    #endif

    init(
        selection: String? = nil, editor: EditorRequest? = nil, compare: String? = nil,
        showingDeleted: Bool = false, showingPantry: Bool = false, pantrySelection: String? = nil,
        showingGroceries: Bool = false, grocerySelection: String? = nil, showingPlan: Bool = false
    ) {
        _navigation = State(initialValue: LibraryNavigation(
            tab: showingPlan ? .plan : showingPantry ? .pantry : showingGroceries ? .groceries : .recipes,
            selection: selection, showingDeleted: showingDeleted, showingPlan: showingPlan,
            showingPantry: showingPantry, pantrySelection: pantrySelection,
            showingGroceries: showingGroceries, grocerySelection: grocerySelection))
        _editorRequest = State(initialValue: editor)
        _comparing = State(initialValue: compare.map { CompareRequest(recipeID: $0) })
    }

    private var actions: LibraryActions {
        LibraryActions(
            newRecipe: { if library.phase == .ready { editorRequest = .new } },
            edit: { id in editorRequest = .edit(recipeID: id) },
            compare: { request in comparing = request },
            showDeleted: { presentingDeleted = true },
            showGroceries: { navigation.showGroceries(compact: compact) })
    }

    private var compact: Bool {
        #if os(iOS)
        sizeClass == .compact
        #else
        false
        #endif
    }

    var body: some View {
        Group {
            #if os(iOS)
            if compact {
                tabs
            } else {
                threeColumns
                    .safeAreaInset(edge: .bottom) {
                        if session.isActive, !showsCook {
                            ReturnToCookingBar { session.claim(scene: sceneID) }
                                .glassEffect(.regular.interactive(), in: .rect(cornerRadius: 22, style: .continuous))
                                .padding(.horizontal, 12)
                                .padding(.bottom, 4)
                        }
                    }
            }
            #else
            threeColumns
            #endif
        }
        .environment(\.scaleMemory, scaleMemory)
        .environment(\.cookScene, sceneID)
        .onAppear { if sceneID.isEmpty { sceneID = UUID().uuidString } }
        #if os(iOS)
        .onAppear { if navigation.tab == .recipes { navigation.tab = savedTab } }
        .onChange(of: navigation.tab) { _, tab in
            // Search starts over with the library, so return to the tab before it.
            if tab != .search { savedTab = tab }
        }
        .onChange(of: compact) { _, compact in
            navigation.resize(compact: compact, searching: library.results != nil)
        }
        // The Recipes tab stays open behind a search, whose results say
        // nothing about its recipe.
        .onChange(of: library.deleted) { _, deleted in
            navigation.close(deleted: deleted.map(\.id))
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
                onSaved: { id in navigation.open(saved: id, isNew: request == .new, compact: compact) },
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
        // A recipe that left the list (deleted, or filtered out) is deselected.
        .onChange(of: library.recipes) { _, recipes in
            if let id = navigation.selection, library.results == nil, !recipes.contains(where: { $0.id == id }) {
                navigation.selection = nil
            }
        }
    }

    /// The cook screen belongs to this scene and should be up.
    private var showsCook: Bool {
        session.isActive && session.presented && !sceneID.isEmpty && session.ownerScene == sceneID
    }

    #if os(iOS)
    private var tabs: some View {
        TabView(selection: $navigation.tab) {
            Tab("Recipes", systemImage: "book.closed", value: LibraryTab.recipes) {
                recipes(.tab, selection: $navigation.selection)
            }
            Tab("Plan", systemImage: "calendar", value: LibraryTab.plan) {
                PlanDayScreen(plan: library.plan)
            }
            Tab("Pantry", systemImage: "cabinet", value: LibraryTab.pantry) {
                NavigationStack { PantryList(pantry: library.pantry) }
            }
            Tab("Groceries", systemImage: "cart", value: LibraryTab.groceries) {
                NavigationStack { GroceryList(groceries: library.groceries) }
                    .id(navigation.groceriesVisit)
            }
            Tab(value: LibraryTab.search, role: .search) {
                recipes(.search, selection: $navigation.searchSelection)
            }
        }
        .tabViewSearchActivation(.searchTabSelection)
        .modifier(CookingAccessory(isOn: session.isActive) { session.claim(scene: sceneID) })
        .tint(FondTheme.olive)
    }

    private func recipes(_ place: RecipeList.Place, selection: Binding<String?>) -> some View {
        NavigationSplitView {
            RecipeList(selection: selection, place: place)
                .listStyle(.plain)
        } detail: {
            NavigationStack { recipe(selection.wrappedValue) }
        }
    }
    #endif

    private var threeColumns: some View {
        NavigationSplitView(columnVisibility: $columns) {
            LibrarySidebar(
                showingDeleted: $navigation.showingDeleted, showingPantry: $navigation.showingPantry,
                showingGroceries: $navigation.showingGroceries, showingPlan: $navigation.showingPlan)
                .navigationSplitViewColumnWidth(min: 200, ideal: 230, max: 300)
                .tint(FondTheme.olive)
        } content: {
            Group {
                if navigation.showingPlan {
                    PlanRecipeSource(plan: library.plan)
                } else if navigation.showingPantry {
                    PantryList(pantry: library.pantry, selection: $navigation.pantrySelection)
                } else if navigation.showingGroceries {
                    GroceryList(groceries: library.groceries, selection: $navigation.grocerySelection)
                } else if navigation.showingDeleted {
                    RecentlyDeletedView()
                } else {
                    RecipeList(selection: $navigation.selection)
                }
            }
            .navigationSplitViewColumnWidth(min: 300, ideal: 340, max: 440)
            .tint(FondTheme.olive)
        } detail: {
            detail
        }
    }

    @ViewBuilder
    private var detail: some View {
        if navigation.showingPlan {
            // The board has its own stack, to open the recipes on it.
            PlanBoard(plan: library.plan)
                .tint(FondTheme.olive)
        } else {
            stackedDetail
        }
    }

    private var stackedDetail: some View {
        NavigationStack {
            if navigation.showingPantry {
                if let id = navigation.pantrySelection {
                    PantryItemEditor(pantry: library.pantry, id: id)
                        .id(id)
                        .tint(FondTheme.olive)
                } else {
                    ContentUnavailableView(
                        "Choose an item", systemImage: "cabinet",
                        description: Text("Its stock, quantity, par level, and use-by date appear here."))
                }
            } else if navigation.showingGroceries {
                GroceryLineEditor(groceries: library.groceries, itemID: navigation.grocerySelection)
                    .id(navigation.grocerySelection)
                    .tint(FondTheme.olive)
            } else {
                recipe(navigation.selection)
            }
        }
    }

    @ViewBuilder
    private func recipe(_ id: String?) -> some View {
        if let id {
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

// MARK: - Sidebar

enum SidebarItem: Hashable {
    case all
    case plan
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
    /// The content and detail columns show the meal plan.
    var showingPlan: Binding<Bool> = .constant(false)
    #if os(iOS)
    @EnvironmentObject private var vault: VaultController
    @EnvironmentObject private var sync: SyncController
    @State private var showingSettings = false
    #endif

    private var selection: Binding<SidebarItem?> {
        Binding(
            get: {
                if showingPlan.wrappedValue { return .plan }
                if showingPantry.wrappedValue { return .pantry }
                if showingGroceries.wrappedValue { return .groceries }
                if showingDeleted.wrappedValue { return .deleted }
                return library.selectedTag.map(SidebarItem.tag) ?? .all
            },
            set: { item in
                showingDeleted.wrappedValue = item == .deleted
                showingPantry.wrappedValue = item == .pantry
                showingGroceries.wrappedValue = item == .groceries
                showingPlan.wrappedValue = item == .plan
                switch item {
                case .tag(let name): library.selectedTag = name
                case .all, .plan, .pantry, .groceries, .deleted, nil: library.selectedTag = nil
                }
            }
        )
    }

    var body: some View {
        List(selection: selection) {
            Label("All Recipes", systemImage: "book.closed")
                .badge(library.totalCount)
                .tag(SidebarItem.all)
            PlanSidebarLabel(plan: library.plan)
                .tag(SidebarItem.plan)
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
    var place = Place.column
    #if os(iOS)
    @EnvironmentObject private var vault: VaultController
    @EnvironmentObject private var sync: SyncController
    @State private var showingSettings = false
    #endif
    @State private var deleting: VaultRecipeSummaryDto?

    enum Place {
        /// Beside the sidebar (Mac, iPad), with search on the list.
        case column
        /// The iPhone's Recipes tab: no sidebar, so tags and Settings live in
        /// its toolbar. Search is its own tab.
        case tab
        /// The iPhone's Search tab. It narrows to the tag chosen on Recipes, as
        /// search does on Mac, and says so.
        case search
    }

    private var results: [VaultRecipeSummaryDto]? { place == .tab ? nil : library.results }
    private var rows: [VaultRecipeSummaryDto] { results ?? library.recipes }
    private var searching: Bool { results != nil }
    private var title: String { place == .search ? "Search" : library.selectedTag ?? "Recipes" }

    var body: some View {
        List(selection: $selection) {
            if place == .search, let tag = library.selectedTag { SearchedTag(tag: tag) }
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
        .safeAreaInset(edge: .bottom) { if place != .search { importBanner } }
        .navigationTitle(title)
        #if os(iOS)
        .navigationBarTitleDisplayMode(.large)
        #endif
        .modifier(RecipeSearch(query: $library.query, isOn: place != .tab))
        .toolbar { toolbar }
        #if os(iOS)
        .sheet(isPresented: $showingSettings, onDismiss: library.folderImport.presentPendingPicker) {
            SettingsView()
                .environmentObject(vault)
                .environmentObject(library)
                .environmentObject(sync)
        }
        #endif
    }

    @ToolbarContentBuilder
    private var toolbar: some ToolbarContent {
        #if os(iOS)
        if place == .tab {
            ToolbarItem(placement: .topBarLeading) { TagFilterMenu() }
        }
        #endif
        if place != .search {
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
                    if place == .tab {
                        Divider()
                        Button("Settings", systemImage: "gearshape") { showingSettings = true }
                    }
                    #endif
                }
            }
        }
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

/// Over a search that covers one tag: which one, and the way out. The Search
/// tab hides its navigation bar while the field is in use, so the title can't
/// say it.
private struct SearchedTag: View {
    @EnvironmentObject private var library: LibraryModel
    let tag: String

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 12) {
                name
                Spacer(minLength: 8)
                clear
            }
            VStack(alignment: .leading, spacing: 8) {
                name
                clear
            }
        }
        .font(.subheadline)
        .listRowSeparator(.hidden)
    }

    private var name: some View {
        Label("In \(tag)", systemImage: "tag")
            .foregroundStyle(.secondary)
    }

    private var clear: some View {
        Button("Search All Recipes") { library.selectedTag = nil }
            .buttonStyle(.borderless)
            .foregroundStyle(FondTheme.olive)
            .multilineTextAlignment(.leading)
    }
}

/// The library's search field, where the list has one.
private struct RecipeSearch: ViewModifier {
    @Binding var query: String
    let isOn: Bool

    func body(content: Content) -> some View {
        if isOn {
            content.searchable(text: $query, prompt: "Title, ingredient, or tag")
        } else {
            content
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
/// The way back to a cook, over the tab bar on every tab. The tab bar's own
/// slot keeps it clear of Store Mode's bar, notices, and the search field.
private struct CookingAccessory: ViewModifier {
    let isOn: Bool
    let open: () -> Void

    func body(content: Content) -> some View {
        if #available(iOS 26.1, *) {
            content.tabViewBottomAccessory(isEnabled: isOn) { ReturnToCookingBar(open: open) }
        } else if isOn {
            // iOS 26.0 can't hide the slot. Adding it rebuilds the tabs, which
            // keep their recipes but not a pantry or grocery item left open.
            content.tabViewBottomAccessory { ReturnToCookingBar(open: open) }
        } else {
            content
        }
    }
}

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

/// The Plan row in the sidebar, counting this week's meals from today.
struct PlanSidebarLabel: View {
    @ObservedObject var plan: PlanModel

    var body: some View {
        Label("Plan", systemImage: "calendar")
            .badge(plan.isThisWeek ? plan.mealsFromToday : 0)
            .onAppear { if !plan.loaded { plan.reload() } }
    }
}
