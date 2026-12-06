import SwiftUI
import FondKit
import UniformTypeIdentifiers

/// Presents the folder picker and the import sheet for `FolderImportModel`.
/// Attach once, at the library's root.
struct FolderImportPresenter: ViewModifier {
    @ObservedObject var model: FolderImportModel

    func body(content: Content) -> some View {
        content
            .fileImporter(isPresented: $model.isPicking, allowedContentTypes: [.folder]) { result in
                model.picked(result)
            }
            .sheet(isPresented: Binding(
                get: { model.isPresented },
                set: { if !$0 { model.close() } }
            )) {
                FolderImportView(model: model)
            }
    }
}

/// The folder import sheet: reading, preview, progress, and the result.
struct FolderImportView: View {
    @ObservedObject var model: FolderImportModel

    var body: some View {
        NavigationStack {
            content
                .navigationTitle("Import Folder")
                #if os(iOS)
                .navigationBarTitleDisplayMode(.inline)
                #endif
                .toolbar { toolbar }
        }
        .tint(FondTheme.olive)
        .interactiveDismissDisabled(model.isBusy)
        #if os(macOS)
        .frame(minWidth: 520, idealWidth: 560, minHeight: 460, idealHeight: 600)
        #endif
    }

    @ViewBuilder
    private var content: some View {
        switch model.phase {
        case .idle:
            Color.clear
        case .scanning(let folder):
            ProgressView("Reading “\(folder)”…")
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        case .preview(let plan):
            if plan.items.isEmpty && plan.problems.isEmpty && plan.truncation == nil {
                ContentUnavailableView {
                    Label("No Cooklang recipes", systemImage: "folder")
                } description: {
                    Text("“\(plan.folderName)” has no .cook files.")
                } actions: {
                    Button("Choose Another Folder") { model.chooseAnother() }
                }
            } else {
                FolderImportPreview(model: model, plan: plan)
            }
        case .importing(let done, let total, let current):
            VStack(spacing: 12) {
                ProgressView(value: Double(done), total: Double(max(total, 1))) {
                    Text("Importing recipes…")
                } currentValueLabel: {
                    Text("\(done) of \(total)").monospacedDigit()
                }
                Text(current)
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
            .frame(maxWidth: 320)
            .padding()
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        case .finished(let summary):
            FolderImportResult(summary: summary, olderCopy: model.isOlderCopy)
        case .failed(let message):
            ContentUnavailableView {
                Label("Couldn’t read the folder", systemImage: "exclamationmark.triangle")
            } description: {
                Text(message)
            } actions: {
                Button("Choose Another Folder") { model.chooseAnother() }
            }
        }
    }

    @ToolbarContentBuilder
    private var toolbar: some ToolbarContent {
        switch model.phase {
        case .scanning, .importing:
            ToolbarItem(placement: .cancellationAction) {
                Button("Stop") { model.stop() }
            }
        case .preview:
            ToolbarItem(placement: .cancellationAction) {
                Button("Cancel") { model.close() }
            }
            ToolbarItem(placement: .confirmationAction) {
                Button("Import") { model.startImport() }
                    .disabled(model.selection.isEmpty)
            }
        case .finished, .failed, .idle:
            ToolbarItem(placement: .confirmationAction) {
                Button("Done") { model.close() }
            }
        }
    }
}

private struct FolderImportPreview: View {
    @ObservedObject var model: FolderImportModel
    let plan: FolderImportModel.Plan
    @State private var showingAlready = false

    var body: some View {
        Form {
            Section {
                LabeledContent("Folder", value: plan.folderName)
                LabeledContent("To import", value: toImport)
                    .monospacedDigit()
            } footer: {
                Text("fond copies recipes into your encrypted library. The folder isn’t changed.")
            }

            if !plan.new.isEmpty {
                Section {
                    ForEach(plan.new) { FolderImportRow(item: $0) }
                } header: {
                    header("New", plan.new.count)
                }
            }

            if !plan.sameName.isEmpty {
                Section {
                    ForEach(plan.sameName) { item in
                        Toggle(isOn: included(item)) {
                            FolderImportRow(item: item)
                        }
                    }
                } header: {
                    header("Same Name", plan.sameName.count)
                } footer: {
                    Text("These share a name with a recipe already here but have different text. Importing one adds a second recipe; nothing is replaced.")
                }
            }

            if !plan.already.isEmpty {
                Section {
                    DisclosureGroup(isExpanded: $showingAlready) {
                        ForEach(plan.already) { FolderImportRow(item: $0) }
                    } label: {
                        Text(plan.already.count == 1
                             ? "1 recipe from this folder"
                             : "\(plan.already.count) recipes from this folder")
                    }
                } header: {
                    header("Already in Your Library", plan.already.count)
                }
            }

            if !plan.problems.isEmpty || plan.truncation != nil {
                Section {
                    ForEach(plan.problems) { FolderImportProblemRow(problem: $0) }
                } header: {
                    header("Can’t Import", plan.problems.count)
                } footer: {
                    if let truncation = plan.truncation { Text(truncation) }
                }
            }
        }
        .formStyle(.grouped)
    }

    private var toImport: String {
        let recipes = model.selection
        let photos = recipes.reduce(0) { $0 + $1.photos.count }
        let r = recipes.count == 1 ? "1 recipe" : "\(recipes.count) recipes"
        guard photos > 0 else { return r }
        return r + " · " + (photos == 1 ? "1 photo" : "\(photos) photos")
    }

    private func header(_ title: String, _ count: Int) -> some View {
        HStack {
            Text(title)
            Spacer()
            Text("\(count)").monospacedDigit()
        }
        .accessibilityElement(children: .combine)
    }

    private func included(_ item: FolderImportModel.Item) -> Binding<Bool> {
        Binding(
            get: { model.includedCopies.contains(item.path) },
            set: { on in
                if on { model.includedCopies.insert(item.path) } else { model.includedCopies.remove(item.path) }
            }
        )
    }
}

/// A recipe in the preview: title, where it is, and its photos.
private struct FolderImportRow: View {
    let item: FolderImportModel.Item

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(item.title)
                .font(.headline)
                .lineLimit(2)
            Text(item.displayPath)
                .font(.subheadline)
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .truncationMode(.middle)
            if !notes.isEmpty {
                Text(notes)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
            }
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .combine)
    }

    /// Photos and anything worth knowing, joined with middle dots.
    private var notes: String {
        var parts: [String] = []
        switch item.photos.count {
        case 0: break
        case 1: parts.append("1 photo")
        default: parts.append("\(item.photos.count) photos")
        }
        switch item.photoIssues.count {
        case 0: break
        case 1: parts.append("1 photo left out")
        default: parts.append("\(item.photoIssues.count) photos left out")
        }
        switch item.status {
        case .sameName(inLibrary: false): parts.append("same name as another file here")
        case .importedThenDeleted: parts.append("deleted from your library")
        default: break
        }
        return parts.joined(separator: " · ")
    }
}

private struct FolderImportProblemRow: View {
    let problem: FolderImportModel.Problem

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(problem.path)
                .lineLimit(1)
                .truncationMode(.middle)
            Text(problem.reason)
                .font(.subheadline)
                .foregroundStyle(.secondary)
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .combine)
    }
}

/// What the import did.
private struct FolderImportResult: View {
    let summary: FolderImportModel.Summary
    let olderCopy: Bool

    var body: some View {
        Form {
            Section {
                VStack(alignment: .leading, spacing: 8) {
                    Label {
                        Text(headline).font(.title3.weight(.semibold))
                    } icon: {
                        Image(systemName: summary.stopped ? "pause.circle" : summary.added == 0 && summary.skipped > 0 ? "exclamationmark.circle" : "checkmark.circle")
                            .foregroundStyle(FondTheme.olive)
                    }
                    Text(detail)
                        .foregroundStyle(.secondary)
                }
                .padding(.vertical, 6)
                .accessibilityElement(children: .combine)
            } footer: {
                Text(olderCopy
                     ? "The older copy is still on this device without encryption. Once everything you want is in your library, delete it in Settings ▸ Library."
                     : "The folder wasn’t changed, and its plain-text files stay where they are. Importing it again adds only recipes that aren’t in your library yet.")
            }

            if !summary.problems.isEmpty {
                Section("Not Imported") {
                    ForEach(summary.problems) { FolderImportProblemRow(problem: $0) }
                }
            }
        }
        .formStyle(.grouped)
    }

    private var headline: String {
        if summary.stopped { return "Import stopped" }
        switch summary.added {
        case 0 where summary.skipped > 0: return "No recipes imported"
        case 0: return "Nothing new imported"
        case 1: return "Imported 1 recipe"
        default: return "Imported \(summary.added) recipes"
        }
    }

    private var detail: String {
        var lines: [String] = []
        if summary.stopped {
            lines.append("\(summary.added) of \(summary.total) recipes were imported before you stopped.")
        }
        if summary.photos > 0 {
            lines.append(summary.photos == 1 ? "1 photo came with them." : "\(summary.photos) photos came with them.")
        }
        if summary.skipped > 0 {
            lines.append(summary.skipped == 1
                         ? "1 recipe wasn’t imported; see below."
                         : "\(summary.skipped) recipes weren’t imported; see below.")
        }
        if summary.alreadyThere > 0 {
            lines.append(summary.alreadyThere == 1
                         ? "1 recipe was already in your library."
                         : "\(summary.alreadyThere) recipes were already in your library.")
        }
        return lines.isEmpty ? "Everything you chose is now in your library." : lines.joined(separator: " ")
    }
}
