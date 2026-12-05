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
    @State private var selection: String?
    @State private var columns: NavigationSplitViewVisibility = .all
    /// Survives the split being rebuilt when the size class changes; dies
    /// with this view (lock, window close).
    @State private var scaleMemory = ScaleMemory()
    #if os(iOS)
    @Environment(\.horizontalSizeClass) private var sizeClass
    #endif

    init(selection: String? = nil) {
        _selection = State(initialValue: selection)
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
        .modifier(FolderImportPresenter(model: library.folderImport))
        // A recipe that left the list (deleted, or filtered out) is deselected.
        .onChange(of: library.recipes) { _, recipes in
            if let id = selection, library.results == nil, !recipes.contains(where: { $0.id == id }) {
                selection = nil
            }
        }
    }

    private var threeColumns: some View {
        NavigationSplitView(columnVisibility: $columns) {
            LibrarySidebar()
                .navigationSplitViewColumnWidth(min: 200, ideal: 230, max: 300)
                .tint(FondTheme.olive)
        } content: {
            RecipeList(selection: $selection)
                .navigationSplitViewColumnWidth(min: 300, ideal: 340, max: 440)
                .tint(FondTheme.olive)
        } detail: {
            detail
        }
    }

    private var detail: some View {
        NavigationStack {
            if let id = selection {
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
    case tag(String)
}

struct LibrarySidebar: View {
    @EnvironmentObject private var library: LibraryModel
    #if os(iOS)
    @EnvironmentObject private var vault: VaultController
    @State private var showingSettings = false
    #endif

    private var selection: Binding<SidebarItem?> {
        Binding(
            get: { library.selectedTag.map(SidebarItem.tag) ?? .all },
            set: { item in
                switch item {
                case .tag(let name): library.selectedTag = name
                case .all, nil: library.selectedTag = nil
                }
            }
        )
    }

    var body: some View {
        List(selection: selection) {
            Label("All Recipes", systemImage: "book.closed")
                .badge(library.totalCount)
                .tag(SidebarItem.all)
            if !library.tags.isEmpty {
                Section("Tags") {
                    ForEach(library.tags) { tag in
                        Label(tag.name, systemImage: "tag")
                            .badge(Int(tag.count))
                            .tag(SidebarItem.tag(tag.name))
                    }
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
        }
        #endif
    }
}

// MARK: - Recipe list

struct RecipeList: View {
    @EnvironmentObject private var library: LibraryModel
    @Binding var selection: String?
    /// Compact width: no sidebar, so tags and Settings live in this toolbar.
    var compact = false
    #if os(iOS)
    @EnvironmentObject private var vault: VaultController
    @State private var showingSettings = false
    #endif

    private var rows: [VaultRecipeSummaryDto] { library.results ?? library.recipes }
    private var searching: Bool { library.results != nil }

    var body: some View {
        List(selection: $selection) {
            ForEach(rows) { recipe in
                RecipeRow(recipe: recipe)
                    .tag(recipe.id)
            }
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
            }
            #endif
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
        } label: {
            Label("Tags", systemImage: library.selectedTag == nil
                  ? "line.3.horizontal.decrease.circle"
                  : "line.3.horizontal.decrease.circle.fill")
        }
        .accessibilityLabel("Filter by tag")
        .accessibilityValue(library.selectedTag ?? "All Recipes")
        .disabled(library.isEmpty)
    }

    private func count(_ n: Int) -> String {
        n == 1 ? "1 recipe" : "\(n) recipes"
    }
}
#endif

private struct EmptyLibrary: View {
    @EnvironmentObject private var library: LibraryModel

    var body: some View {
        ContentUnavailableView {
            Label("Your library is empty", systemImage: "book.closed")
        } description: {
            Text("Import a folder of Cooklang recipes, such as your fond folder, or add a few samples to try browsing, scaling, and cook mode.")
        } actions: {
            if case .failed(let message) = library.importState {
                Text(message).font(.footnote).foregroundStyle(.red)
            }
            // Stacked, so both fit the narrow list column on Mac.
            VStack(spacing: 12) {
                Button("Import Cooklang Folder…") { library.folderImport.choose() }
                    .buttonStyle(.borderedProminent)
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
                if !meta.isEmpty {
                    Text(meta)
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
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

    private var meta: String {
        [RecipeFormat.duration(recipe.totalTimeMinutes, fallback: recipe.totalTime), recipe.source]
            .filter { !$0.isEmpty }
            .joined(separator: " · ")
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
