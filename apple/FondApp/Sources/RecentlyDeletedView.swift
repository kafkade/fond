import SwiftUI
import FondKit

/// Deleted recipes, newest first, with Restore. Restoring brings back the
/// photos the delete removed while they're still on this device.
struct RecentlyDeletedView: View {
    @EnvironmentObject private var library: LibraryModel
    /// Shown in a sheet (iPhone menu, Settings): adds Done.
    var inSheet = false
    @Environment(\.dismiss) private var dismiss
    @State private var message: String?
    @State private var restoring: String?
    /// A recipe too large to restore with its photos in one change.
    @State private var tooLarge: DeletedRecipeDto?

    var body: some View {
        List {
            ForEach(library.deleted, id: \.id) { recipe in
                row(recipe)
                    .swipeActions(edge: .trailing, allowsFullSwipe: false) {
                        Button("Restore", systemImage: "arrow.uturn.backward") { restore(recipe) }
                            .tint(FondTheme.olive)
                    }
                    .contextMenu {
                        Button("Restore", systemImage: "arrow.uturn.backward") { restore(recipe) }
                    }
            }
        }
        .overlay {
            if library.deleted.isEmpty {
                ContentUnavailableView(
                    "No deleted recipes", systemImage: "trash",
                    description: Text("Recipes you delete wait here so you can restore them."))
            }
        }
        .safeAreaInset(edge: .bottom) {
            VStack(alignment: .leading, spacing: 6) {
                if let message {
                    Label(message, systemImage: "checkmark.circle").foregroundStyle(FondTheme.olive)
                }
                Text("Restoring a recipe brings back the photos deleted with it while they’re still on this device. Removed photos are cleared from this device at least 30 days after removal, once sync no longer needs them.")
                    .foregroundStyle(.secondary)
            }
            .font(.footnote)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal)
            .padding(.vertical, 10)
            .background(.bar)
        }
        .alert(
            "Restore in two steps?",
            isPresented: Binding(get: { tooLarge != nil }, set: { if !$0 { tooLarge = nil } }),
            presenting: tooLarge
        ) { recipe in
            Button("Restore Recipe, Then Photos") { restore(recipe, inSteps: true) }
            Button("Cancel", role: .cancel) {}
        } message: { _ in
            Text("This recipe and its photos are too large to restore together. fond can restore the recipe first and then each photo; if something stops partway, restoring again finishes the rest.")
        }
        .navigationTitle("Recently Deleted")
        .toolbar {
            if inSheet {
                ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
            }
        }
        .task(id: library.changeToken) { await library.loadDeleted() }
    }

    private func row(_ recipe: DeletedRecipeDto) -> some View {
        HStack {
            VStack(alignment: .leading, spacing: 3) {
                Text(recipe.title).font(.headline).lineLimit(2)
                Text(deletedLabel(recipe.deletedMs)).font(.subheadline).foregroundStyle(.secondary)
            }
            Spacer(minLength: 12)
            #if os(macOS)
            Button("Restore") { restore(recipe) }
                .disabled(restoring != nil)
            #endif
            if restoring == recipe.id { ProgressView().controlSize(.small) }
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .combine)
        .accessibilityAction(named: "Restore") { restore(recipe) }
    }

    private func deletedLabel(_ ms: UInt64) -> String {
        let date = Date(timeIntervalSince1970: TimeInterval(ms) / 1000)
        return "Deleted " + date.formatted(.relative(presentation: .named))
    }

    private func restore(_ recipe: DeletedRecipeDto, inSteps: Bool = false) {
        guard restoring == nil else { return }
        restoring = recipe.id
        Task {
            defer { restoring = nil }
            do {
                guard let outcome = try await library.restore(recipe.id, inSteps: inSteps) else { return }
                var text = "Restored “\(recipe.title)”"
                if outcome.photosRestored > 0 {
                    text += outcome.photosRestored == 1 ? " with its photo" : " with \(outcome.photosRestored) photos"
                }
                if outcome.photosMissing > 0 {
                    text += outcome.photosMissing == 1
                        ? ". 1 photo is no longer on this device."
                        : ". \(outcome.photosMissing) photos are no longer on this device."
                } else {
                    text += "."
                }
                message = text
            } catch FondError.TooLarge(_, _) where !inSteps {
                tooLarge = recipe
            } catch {
                message = LibraryModel.describe(error)
            }
        }
    }
}

/// The recipe's versions side by side (stacked by choice on narrow screens),
/// with lines that differ marked, to keep one or both.
struct RecipeVersionsView: View {
    let recipeID: String
    /// The revision the owner just saved, labelled "Your edit".
    var highlight: String?
    @EnvironmentObject private var library: LibraryModel
    @Environment(\.dismiss) private var dismiss
    #if os(iOS)
    @Environment(\.horizontalSizeClass) private var sizeClass
    #endif
    @State private var heads: [RecipeHeadDto] = []
    /// The version shown on a narrow screen, by revision (never by index, so
    /// a refresh that removes a version can't point past the list).
    @State private var selectedRev: String?
    @State private var error: String?
    @State private var working = false

    var body: some View {
        NavigationStack {
            content
                .navigationTitle("Compare Versions")
                #if os(iOS)
                .navigationBarTitleDisplayMode(.inline)
                #endif
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                }
        }
        .tint(FondTheme.olive)
        #if os(macOS)
        .frame(minWidth: 760, idealWidth: 900, minHeight: 560, idealHeight: 680)
        #endif
        .task { await load() }
    }

    /// Distinct versions (byte-identical text shown once, newest first).
    /// Compared as UTF-8 bytes: text that only looks the same is distinct.
    private var versions: [RecipeHeadDto] {
        var seen = Set<[UInt8]>()
        return heads.filter { seen.insert(Array($0.text.utf8)).inserted }
    }

    @ViewBuilder
    private var content: some View {
        let versions = versions
        if let error {
            ContentUnavailableView("Couldn’t compare", systemImage: "exclamationmark.triangle", description: Text(error))
        } else if heads.isEmpty {
            ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
        } else if versions.count < 2 {
            ContentUnavailableView("Nothing to compare", systemImage: "checkmark.circle",
                                   description: Text("This recipe has one version now."))
        } else {
            VStack(spacing: 0) {
                if narrow {
                    let shown = versions.firstIndex { $0.rev == selectedRev } ?? 0
                    Picker("Version", selection: Binding(
                        get: { versions[shown].rev },
                        set: { selectedRev = $0 }
                    )) {
                        ForEach(versions.indices, id: \.self) { i in Text(title(versions[i], i)).tag(versions[i].rev) }
                    }
                    .pickerStyle(.segmented)
                    .padding()
                    column(versions, shown)
                } else {
                    HStack(alignment: .top, spacing: 0) {
                        ForEach(versions.indices, id: \.self) { i in
                            column(versions, i)
                            if i < versions.count - 1 { Divider() }
                        }
                    }
                }
            }
        }
    }

    private var narrow: Bool {
        #if os(iOS)
        sizeClass == .compact
        #else
        false
        #endif
    }

    /// "Newer · 2 days ago", "Older · last week"; with more than two
    /// versions, "Version 3 · …".
    private func title(_ head: RecipeHeadDto, _ i: Int) -> String {
        let date = Date(timeIntervalSince1970: TimeInterval(head.writtenMs) / 1000)
        let when = date.formatted(.relative(presentation: .named))
        let name = head.rev == highlight ? "Your edit"
            : versions.count > 2 ? "Version \(i + 1)" : (i == 0 ? "Newer" : "Older")
        return "\(name) · \(when)"
    }

    private func column(_ versions: [RecipeHeadDto], _ i: Int) -> some View {
        let head = versions[i]
        let other = versions[i == 0 ? 1 : 0]
        let marks = changedLines(a: head.text, b: other.text).a
        let lines = head.text.components(separatedBy: "\n")
        return VStack(alignment: .leading, spacing: 0) {
            if !narrow {
                Text(title(head, i))
                    .font(.headline)
                    .padding([.horizontal, .top])
            }
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(lines.indices, id: \.self) { n in
                        let changed = n < marks.count && marks[n]
                        HStack(alignment: .firstTextBaseline, spacing: 8) {
                            Image(systemName: "circle.fill")
                                .font(.caption2)
                                .imageScale(.small)
                                .foregroundStyle(FondTheme.olive)
                                .opacity(changed ? 1 : 0)
                                .accessibilityHidden(true)
                            Text(lines[n].isEmpty ? " " : lines[n])
                                .font(.system(.callout, design: .monospaced))
                                .fixedSize(horizontal: false, vertical: true)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                        .padding(.horizontal, 6)
                        .padding(.vertical, 1)
                        .background(changed ? FondTheme.olive.opacity(0.12) : .clear)
                        .accessibilityElement(children: .combine)
                        .accessibilityValue(changed ? "Different in the other version" : "")
                    }
                }
                .padding()
                .textSelection(.enabled)
            }
            VStack(spacing: 8) {
                Button("Keep This Version") { keep(head.rev, copy: nil) }
                    .buttonStyle(.borderedProminent)
                // Keeping both is offered for two versions only, so no third
                // one is ever set aside without being shown as kept.
                if versions.count == 2 {
                    Button("Keep Both") { keep(head.rev, copy: other.rev) }
                        .buttonStyle(.bordered)
                }
            }
            .disabled(working)
            .frame(maxWidth: .infinity)
            .padding()
            Text(versions.count == 2
                 ? "Keep Both makes the other version its own recipe, without photos."
                 : "Keeping one version replaces the others; their text stays in this recipe’s history.")
                .font(.footnote)
                .foregroundStyle(.secondary)
                .padding([.horizontal, .bottom])
        }
        .frame(maxWidth: .infinity, alignment: .topLeading)
    }

    private func load() async {
        do {
            heads = try await library.perform { vault, _ in try vault.recipeHeads(id: recipeID) } ?? []
        } catch {
            self.error = LibraryModel.describe(error)
        }
    }

    private func keep(_ rev: String, copy: String?) {
        let reviewed = heads.map(\.rev)
        working = true
        Task {
            defer { working = false }
            do {
                let outcome = try await library.perform { vault, session in
                    try session.admit {
                        try vault.keepRecipeVersion(id: recipeID, keep: rev, copy: copy, reviewed: reviewed)
                    }
                }
                switch outcome ?? nil {
                case .resolved?:
                    library.reloadAll()
                    dismiss()
                case .stale?:
                    // Another version arrived: show the current ones.
                    heads = []
                    await load()
                case nil:
                    dismiss()
                }
            } catch {
                self.error = LibraryModel.describe(error)
            }
        }
    }
}
