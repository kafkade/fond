import SwiftUI
import PhotosUI
import UniformTypeIdentifiers
import FondKit
#if os(iOS)
import UIKit
#endif

/// The recipe editor sheet (R-04, R-05): a native form for the recipe's
/// details, tags, steps, and photos, or its Cooklang text. Nothing is written
/// until Save; Cancel discards text and photo changes alike.
struct RecipeEditorView: View {
    @StateObject private var model: RecipeEditorModel
    @EnvironmentObject private var library: LibraryModel
    @Environment(\.dismiss) private var dismiss
    /// Called with the recipe to show after a save.
    var onSaved: (String) -> Void = { _ in }
    /// Called when a save kept two versions; the window compares them once
    /// this sheet has gone.
    var onConflict: (CompareRequest) -> Void = { _ in }

    @State private var confirmingDiscard = false
    @State private var confirmingDelete = false
    @State private var saveError: String?
    @State private var keptBoth: CompareRequest?
    @State private var newTag = ""

    /// `initialMode` opens in Cooklang (design captures).
    private let initialMode: RecipeEditorModel.Mode

    init(
        request: EditorRequest, library: LibraryModel, initialMode: RecipeEditorModel.Mode = .form,
        onSaved: @escaping (String) -> Void = { _ in },
        onConflict: @escaping (CompareRequest) -> Void = { _ in }
    ) {
        _model = StateObject(wrappedValue: RecipeEditorModel(request: request, library: library))
        self.initialMode = initialMode
        self.onSaved = onSaved
        self.onConflict = onConflict
    }

    var body: some View {
        NavigationStack {
            content
                .navigationTitle(model.isNew ? "New Recipe" : "Edit Recipe")
                #if os(iOS)
                .navigationBarTitleDisplayMode(.inline)
                #endif
                .toolbar { toolbar }
        }
        .tint(FondTheme.olive)
        .interactiveDismissDisabled(model.hasChanges || model.phase == .saving)
        #if os(macOS)
        .frame(minWidth: 560, idealWidth: 620, minHeight: 620, idealHeight: 760)
        #endif
        .task {
            await model.load()
            if initialMode != .form { model.mode = initialMode }
        }
        .onChange(of: model.isLive) { _, live in
            if !live {
                model.discard()
                dismiss()
            }
        }
        .onDisappear { model.discard() }
        .confirmationDialog("Discard your changes?", isPresented: $confirmingDiscard, titleVisibility: .visible) {
            Button("Discard Changes", role: .destructive) {
                model.discard()
                dismiss()
            }
            Button("Keep Editing", role: .cancel) {}
        }
        .alert(
            "This photo includes where it was taken",
            isPresented: Binding(get: { model.locationQuestion != nil }, set: { if !$0 { model.locationQuestion = nil } })
        ) {
            Button("Remove Location") { Task { await model.answerLocation(remove: true) } }
            Button("Keep Location") { Task { await model.answerLocation(remove: false) } }
        } message: {
            Text("fond can remove the GPS location and place names saved in the photo. Your choice applies to new photos from now on; you can change it in Settings.")
        }
        .alert("Couldn’t save", isPresented: Binding(get: { saveError != nil }, set: { if !$0 { saveError = nil } })) {
            Button("OK", role: .cancel) {}
        } message: {
            Text(saveError ?? "")
        }
        .alert("Both versions were kept", isPresented: Binding(
            get: { keptBoth != nil }, set: { if !$0 { keptBoth = nil } })
        ) {
            Button("Compare Versions") {
                if let request = keptBoth {
                    onSaved(request.recipeID)
                    onConflict(request)
                }
                dismiss()
            }
        } message: {
            Text("This recipe was changed somewhere else while you edited it. Nothing was overwritten; choose which version to keep.")
        }
    }

    @ViewBuilder
    private var content: some View {
        switch model.phase {
        case .loading:
            ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
        case .failed(let message):
            ContentUnavailableView("Couldn’t open this recipe", systemImage: "exclamationmark.triangle",
                                   description: Text(message))
        case .ready, .saving:
            Form {
                Section {
                    Picker("Edit as", selection: $model.mode) {
                        Text("Form").tag(RecipeEditorModel.Mode.form)
                        Text("Cooklang").tag(RecipeEditorModel.Mode.cooklang)
                    }
                    .pickerStyle(.segmented)
                    .labelsHidden()
                    if let notice = model.notice {
                        Label(notice, systemImage: "exclamationmark.triangle")
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                    }
                }
                if model.mode == .form {
                    EditorPhotoStrip(model: model)
                    details
                    tags
                    steps
                    if !model.ingredients.isEmpty { ingredients }
                } else {
                    cooklang
                }
                if !model.isNew {
                    Section {
                        Button("Delete Recipe", role: .destructive) { confirmingDelete = true }
                    } footer: {
                        Text("Deleted recipes go to Recently Deleted, with their photos.")
                    }
                }
            }
            .formStyle(.grouped)
            .disabled(model.phase == .saving)
            .confirmationDialog(
                "Delete “\(model.fields.title.value ?? "this recipe")”?",
                isPresented: $confirmingDelete, titleVisibility: .visible
            ) {
                Button("Delete Recipe", role: .destructive) { deleteRecipe() }
                Button("Cancel", role: .cancel) {}
            } message: {
                Text("It moves to Recently Deleted, with its photos, where you can restore it.")
            }
        }
    }

    @ToolbarContentBuilder
    private var toolbar: some ToolbarContent {
        ToolbarItem(placement: .cancellationAction) {
            Button("Cancel") {
                if model.hasChanges { confirmingDiscard = true } else { dismiss() }
            }
            .disabled(model.phase == .saving)
        }
        ToolbarItem(placement: .confirmationAction) {
            if model.phase == .saving || model.preparingPhotos > 0 {
                ProgressView()
                    .accessibilityLabel(model.phase == .saving ? "Saving" : "Preparing photos")
            } else {
                Button("Save") { save() }
                    .disabled(!model.canSave)
            }
        }
    }

    // MARK: - Form sections

    private var details: some View {
        Section {
            field("Title", $model.fields.title, style: .title)
            field("Description", $model.fields.description, style: .multiline)
            field("Servings", $model.fields.servings)
            field("Source", $model.fields.source)
            field("Source URL", $model.fields.sourceUrl, style: .url)
            field("Prep time", $model.fields.prepTime)
            field("Cook time", $model.fields.cookTime)
            field("Total time", $model.fields.totalTime)
        } header: {
            Text("Details")
        } footer: {
            if model.lineBreakField {
                Text("Line breaks aren’t supported in these fields. Switch to Cooklang to write more than one line.")
            }
        }
    }

    enum FieldStyle { case title, multiline, short, url }

    /// Title and description take the full row (their placeholders name
    /// them); short fields are labelled, with the value trailing.
    @ViewBuilder
    private func field(_ label: String, _ binding: Binding<CookFieldDto>, style: FieldStyle = .short) -> some View {
        if binding.wrappedValue.editable {
            let text = Binding<String>(
                get: { binding.wrappedValue.value ?? "" },
                set: { binding.wrappedValue.value = $0.isEmpty ? nil : $0 })
            switch style {
            case .title:
                TextField(label, text: text, prompt: Text(label), axis: .vertical)
                    .lineLimit(1...3)
                    .font(.headline)
                    .labelsHidden()
                    .multilineTextAlignment(.leading)
            case .multiline:
                TextField(label, text: text, prompt: Text(label), axis: .vertical)
                    .lineLimit(2...8)
                    .labelsHidden()
                    .multilineTextAlignment(.leading)
            case .short, .url:
                LabeledContent(label) {
                    TextField(label, text: text, prompt: Text(style == .url ? "https://" : "—"))
                        .multilineTextAlignment(.trailing)
                        .labelsHidden()
                        #if os(iOS)
                        .keyboardType(style == .url ? .URL : .default)
                        .textInputAutocapitalization(style == .url ? .never : .sentences)
                        #endif
                        .autocorrectionDisabled(style == .url)
                }
            }
        } else {
            LabeledContent(label) {
                VStack(alignment: .trailing, spacing: 2) {
                    Text(binding.wrappedValue.value ?? "—").lineLimit(2)
                    Text("Edit in Cooklang").font(.caption).foregroundStyle(.secondary)
                }
            }
        }
    }

    private var tags: some View {
        Section {
            if model.fields.tagsEditable {
                ForEach(model.fields.tags, id: \.self) { tag in
                    Text(tag)
                }
                .onDelete { model.fields.tags.remove(atOffsets: $0) }
                .onMove { model.fields.tags.move(fromOffsets: $0, toOffset: $1) }
                HStack {
                    TextField("Add a tag", text: $newTag)
                        .onSubmit(addTag)
                        #if os(iOS)
                        .textInputAutocapitalization(.never)
                        #endif
                    Button("Add", action: addTag)
                        .disabled(newTag.trimmingCharacters(in: .whitespaces).isEmpty)
                }
            } else {
                Text(model.fields.tags.joined(separator: " · "))
                    .foregroundStyle(.secondary)
            }
        } header: {
            Text("Tags")
        } footer: {
            if !model.fields.tagsEditable { Text("These tags are written in a way the form can’t edit. Use Cooklang.") }
        }
    }

    private func addTag() {
        model.addTag(newTag)
        newTag = ""
    }

    private var steps: some View {
        Section {
            ForEach(model.fields.blocks.indices, id: \.self) { i in
                if model.fields.blocks[i].editable {
                    StepField(block: $model.fields.blocks[i], number: stepNumber(at: i), onChange: model.refreshPreview)
                } else {
                    // `>>` metadata: kept as written; edit it as Cooklang.
                    VStack(alignment: .leading, spacing: 4) {
                        Text("Metadata · Edit in Cooklang").font(.caption).foregroundStyle(.secondary)
                        Text(model.fields.blocks[i].text)
                            .font(.system(.callout, design: .monospaced))
                            .foregroundStyle(.secondary)
                    }
                    .deleteDisabled(true)
                    .moveDisabled(true)
                }
            }
            .onDelete { model.fields.blocks.remove(atOffsets: $0); model.refreshPreview() }
            .onMove { model.fields.blocks.move(fromOffsets: $0, toOffset: $1) }
            Button("Add Step", systemImage: "plus") { model.addStep() }
        } header: {
            Text("Method")
        } footer: {
            Text("Write ingredients as @name{amount%unit}, cookware as #name{}, and timers as ~{time%unit}.")
        }
    }

    private func stepNumber(at index: Int) -> Int? {
        let blocks = model.fields.blocks
        guard blocks.indices.contains(index), blocks[index].kind == .step else { return nil }
        return blocks[..<index].filter { $0.kind == .step }.count + 1
    }

    private var ingredients: some View {
        Section("Ingredients") {
            ForEach(Array(model.ingredients.enumerated()), id: \.offset) { _, item in
                HStack(alignment: .firstTextBaseline) {
                    Text(item.name)
                    Spacer()
                    Text(KitchenNumerals.typographic([item.quantity, item.unit].compactMap { $0 }.joined(separator: " ")))
                        .monospacedDigit()
                        .foregroundStyle(.secondary)
                }
                .accessibilityElement(children: .combine)
            }
        }
    }

    private var cooklang: some View {
        Section {
            TextEditor(text: $model.text)
                .font(.system(.body, design: .monospaced))
                .frame(minHeight: 360)
                .autocorrectionDisabled()
                #if os(iOS)
                .textInputAutocapitalization(.never)
                #endif
                .onChange(of: model.text) { _, _ in model.cooklangChanged() }
                .accessibilityLabel("Cooklang text")
        } footer: {
            if model.problems.isEmpty {
                Text("The exact text of the recipe. Only what you change is saved differently.")
            } else {
                ForEach(model.problems, id: \.self) { problem in
                    Label(problem, systemImage: "exclamationmark.triangle")
                }
            }
        }
    }

    // MARK: - Actions

    private func save() {
        Task {
            do {
                switch try await model.save() {
                case .saved(let id):
                    onSaved(id)
                    dismiss()
                case .conflict(let id, let rev):
                    keptBoth = CompareRequest(recipeID: id, highlight: rev)
                case .unchanged:
                    dismiss()
                }
            } catch RecipeEditorModel.EditorError.stalePhotos {
                // The notice explains; the draft stays.
            } catch is CancellationError {
                dismiss()
            } catch {
                saveError = LibraryModel.describe(error)
            }
        }
    }

    private func deleteRecipe() {
        guard case .edit(let id) = model.request else { return }
        Task {
            do {
                try await library.delete(id)
                dismiss()
            } catch {
                saveError = LibraryModel.describe(error)
            }
        }
    }
}

/// One body block: a numbered step, or a section, note, or comment kept as
/// written.
private struct StepField: View {
    @Binding var block: CookEditBlockDto
    let number: Int?
    let onChange: () -> Void

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 12) {
            if let number {
                Text("\(number)")
                    .font(.body.weight(.bold))
                    .monospacedDigit()
                    .foregroundStyle(FondTheme.olive)
                    .frame(minWidth: 22, alignment: .trailing)
                    .accessibilityHidden(true)
            }
            VStack(alignment: .leading, spacing: 4) {
                if number == nil {
                    Text(kindLabel).font(.caption).foregroundStyle(.secondary)
                }
                TextField(number.map { "Step \($0)" } ?? kindLabel, text: $block.text,
                          prompt: Text(number == nil ? kindLabel : "Describe this step"), axis: .vertical)
                    .lineLimit(1...10)
                    .labelsHidden()
                    .multilineTextAlignment(.leading)
                    .onChange(of: block.text) { _, _ in onChange() }
                    .accessibilityLabel(number.map { "Step \($0)" } ?? kindLabel)
            }
        }
    }

    private var kindLabel: String {
        switch block.kind {
        case .section: "Section"
        case .note: "Note"
        case .comment, .blockComment: "Comment (not shown on the recipe)"
        case .step: "Step"
        }
    }
}

// MARK: - Photo strip

/// The recipe's photos in order, cover first, with add, replace, remove,
/// reorder, and location controls. Changes are staged until Save.
private struct EditorPhotoStrip: View {
    @ObservedObject var model: RecipeEditorModel
    @State private var pickerItem: PhotosPickerItem?
    @State private var replacingItem: PhotosPickerItem?
    @State private var replacing: String?
    @State private var choosingFile = false
    @State private var showingLibrary = false
    @State private var showingReplaceLibrary = false
    #if os(iOS)
    @State private var takingPhoto = false
    #endif

    private let side: CGFloat = 72

    var body: some View {
        Section {
            ScrollView(.horizontal) {
                HStack(alignment: .top, spacing: 12) {
                    ForEach(Array(model.photos.enumerated()), id: \.element.id) { index, photo in
                        tile(photo, index: index)
                    }
                    addMenu
                }
                .padding(.vertical, 4)
            }
            .scrollIndicators(.hidden)
        } header: {
            Text("Photos")
        } footer: {
            if model.photos.count > 1 {
                Text("The first photo is the cover. Touch and hold a photo to move, replace, or remove it.")
            }
        }
        .photosPicker(isPresented: $showingLibrary, selection: $pickerItem, matching: .images)
        .photosPicker(isPresented: $showingReplaceLibrary, selection: $replacingItem, matching: .images)
        .onChange(of: pickerItem) { _, item in load(item, replacing: nil); pickerItem = nil }
        .onChange(of: replacingItem) { _, item in load(item, replacing: replacing); replacingItem = nil }
        .fileImporter(isPresented: $choosingFile, allowedContentTypes: [.image]) { result in
            guard case .success(let url) = result else { return }
            let target = replacing
            model.addPhoto(loading: {
                let scoped = url.startAccessingSecurityScopedResource()
                defer { if scoped { url.stopAccessingSecurityScopedResource() } }
                return try? Data(contentsOf: url)
            }, replacing: target)
        }
        #if os(iOS)
        .fullScreenCover(isPresented: $takingPhoto) {
            CameraPicker { data in
                takingPhoto = false
                if let data { model.addPhoto(loading: { data }) }
            }
            .ignoresSafeArea()
        }
        #endif
    }

    private func load(_ item: PhotosPickerItem?, replacing: String?) {
        guard let item else { return }
        // Loaded straight into memory; no file is written.
        model.addPhoto(loading: { try? await item.loadTransferable(type: Data.self) }, replacing: replacing)
    }

    private func tile(_ photo: RecipeEditorModel.StagedPhoto, index: Int) -> some View {
        VStack(spacing: 4) {
            ZStack(alignment: .topTrailing) {
                Group {
                    if let image = photo.thumbnail {
                        Image(decorative: image, scale: 1).resizable().scaledToFill()
                    } else {
                        FondTheme.olive.opacity(0.12)
                            .overlay { Image(systemName: "photo").foregroundStyle(FondTheme.olive) }
                    }
                }
                .frame(width: side, height: side)
                .clipShape(RoundedRectangle(cornerRadius: side * 0.22, style: .continuous))
                if photo.hasLocation == true {
                    LocationMarker(compact: true)
                        .padding(4)
                }
            }
            Text(index == 0 ? "Cover" : " ")
                .font(.caption)
                .foregroundStyle(.secondary)
        }
        .contextMenu { menu(photo, index: index) }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(label(photo, index: index))
        .accessibilityActions {
            if index > 0 { Button("Make Cover") { model.makeCover(photo.id) } }
            if index > 0 { Button("Move Earlier") { model.movePhoto(photo.id, by: -1) } }
            if index < model.photos.count - 1 { Button("Move Later") { model.movePhoto(photo.id, by: 1) } }
            if photo.hasLocation == true { Button("Remove Location") { Task { await model.removeLocation(photo.id) } } }
            Button("Remove Photo") { model.removePhoto(photo.id) }
        }
    }

    private func label(_ photo: RecipeEditorModel.StagedPhoto, index: Int) -> String {
        var parts = ["Photo \(index + 1) of \(model.photos.count)"]
        if index == 0 { parts.append("cover") }
        if photo.hasLocation == true { parts.append("includes location") }
        if photo.saved == nil { parts.append("not saved yet") }
        return parts.joined(separator: ", ")
    }

    @ViewBuilder
    private func menu(_ photo: RecipeEditorModel.StagedPhoto, index: Int) -> some View {
        if index > 0 {
            Button("Make Cover", systemImage: "star") { model.makeCover(photo.id) }
            Button("Move Earlier", systemImage: "arrow.left") { model.movePhoto(photo.id, by: -1) }
        }
        if index < model.photos.count - 1 {
            Button("Move Later", systemImage: "arrow.right") { model.movePhoto(photo.id, by: 1) }
        }
        Button("Replace from Photos…", systemImage: "photo.on.rectangle") {
            replacing = photo.id
            showingReplaceLibrary = true
        }
        Button("Replace from Files…", systemImage: "folder") {
            replacing = photo.id
            choosingFile = true
        }
        if photo.hasLocation == true {
            Button("Remove Location", systemImage: "location.slash") {
                Task { await model.removeLocation(photo.id) }
            }
        }
        Divider()
        Button("Remove Photo", systemImage: "trash", role: .destructive) { model.removePhoto(photo.id) }
    }

    private var addMenu: some View {
        Menu {
            Button("Photo Library", systemImage: "photo.on.rectangle") { showingLibrary = true }
            Button("Choose File…", systemImage: "folder") {
                replacing = nil
                choosingFile = true
            }
            #if os(iOS)
            if UIImagePickerController.isSourceTypeAvailable(.camera) {
                Button("Take Photo", systemImage: "camera") { takingPhoto = true }
            }
            #endif
        } label: {
            VStack(spacing: 4) {
                RoundedRectangle(cornerRadius: side * 0.22, style: .continuous)
                    .strokeBorder(FondTheme.olive.opacity(0.5), style: StrokeStyle(lineWidth: 1, dash: [4, 3]))
                    .frame(width: side, height: side)
                    .overlay { Image(systemName: "plus").font(.title3).foregroundStyle(FondTheme.olive) }
                Text("Add").font(.caption).foregroundStyle(.secondary)
            }
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .accessibilityLabel("Add Photo")
    }
}

/// A small marker meaning "this photo says where it was taken".
struct LocationMarker: View {
    var compact = false

    var body: some View {
        Image(systemName: "location.fill")
            .font(compact ? .caption2 : .caption)
            .foregroundStyle(.primary)
            .padding(compact ? 4 : 6)
            .background(.thinMaterial, in: Capsule())
            .accessibilityLabel("Includes location")
    }
}

#if os(iOS)
/// The camera, returning a JPEG in memory.
private struct CameraPicker: UIViewControllerRepresentable {
    let done: (Data?) -> Void

    func makeUIViewController(context: Context) -> UIImagePickerController {
        let picker = UIImagePickerController()
        picker.sourceType = .camera
        picker.delegate = context.coordinator
        return picker
    }

    func updateUIViewController(_ controller: UIImagePickerController, context: Context) {}

    func makeCoordinator() -> Coordinator { Coordinator(done: done) }

    final class Coordinator: NSObject, UIImagePickerControllerDelegate, UINavigationControllerDelegate {
        let done: (Data?) -> Void
        init(done: @escaping (Data?) -> Void) { self.done = done }

        func imagePickerController(
            _ picker: UIImagePickerController, didFinishPickingMediaWithInfo info: [UIImagePickerController.InfoKey: Any]
        ) {
            let image = info[.originalImage] as? UIImage
            done(image?.jpegData(compressionQuality: 0.9))
        }

        func imagePickerControllerDidCancel(_ picker: UIImagePickerController) { done(nil) }
    }
}
#endif
