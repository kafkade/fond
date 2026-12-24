import CoreGraphics
import Foundation
import FondKit
import SwiftUI

/// What the editor sheet is for.
enum EditorRequest: Identifiable, Equatable {
    case new
    case edit(recipeID: String)

    var id: String {
        switch self {
        case .new: "new"
        case .edit(let id): "edit:\(id)"
        }
    }
}

/// Versions to compare, and the revision the owner just saved, if any.
struct CompareRequest: Identifiable, Equatable {
    let recipeID: String
    var highlight: String?
    var id: String { recipeID }
}

/// What a library window can open: each window presents its own editor,
/// compare, and Recently Deleted, so two Mac windows never share a draft.
struct LibraryActions {
    var newRecipe: () -> Void = {}
    var edit: (String) -> Void = { _ in }
    var compare: (CompareRequest) -> Void = { _ in }
    var showDeleted: () -> Void = {}
    var showGroceries: () -> Void = {}
}

private struct LibraryActionsKey: EnvironmentKey {
    static let defaultValue = LibraryActions()
}

extension EnvironmentValues {
    var libraryActions: LibraryActions {
        get { self[LibraryActionsKey.self] }
        set { self[LibraryActionsKey.self] = newValue }
    }
}

/// ⌘N acts on the focused library window.
struct NewRecipeActionKey: FocusedValueKey {
    typealias Value = () -> Void
}

extension FocusedValues {
    var newRecipeAction: (() -> Void)? {
        get { self[NewRecipeActionKey.self] }
        set { self[NewRecipeActionKey.self] = newValue }
    }
}

/// One recipe being created or edited (R-04, R-05).
///
/// The Cooklang lives in Rust: fields are read from and applied to the exact
/// text there, so a save changes only what was edited. Photo changes are
/// staged here and saved with the text as one vault change, or discarded with
/// Cancel. The editor belongs to the library session it opened in: a relock
/// ends it, and nothing from it is written to a later session.
@MainActor
final class RecipeEditorModel: ObservableObject {
    enum Mode: String, CaseIterable, Identifiable {
        case form, cooklang
        var id: String { rawValue }
    }

    enum Phase: Equatable {
        case loading
        case ready
        case saving
        /// Couldn't load the recipe.
        case failed(String)
    }

    /// A photo in the strip: one already saved, or one staged here.
    struct StagedPhoto: Identifiable, Equatable {
        let id: String
        /// The saved photo this is (nil for a new one).
        let saved: VaultPhotoDto?
        /// New bytes: the whole photo when new, the replacement when replacing.
        var data: Data?
        var thumbnail: CGImage?
        /// Whether the image says where it was taken; nil when unknown.
        var hasLocation: Bool?

        static func == (a: Self, b: Self) -> Bool {
            a.id == b.id && a.data == b.data && a.saved?.assetId == b.saved?.assetId
                && a.hasLocation == b.hasLocation && (a.thumbnail == nil) == (b.thumbnail == nil)
        }
    }

    /// A photo with a location, waiting for the owner's first answer.
    struct LocationQuestion: Identifiable {
        let id = UUID()
        let data: Data
        let replacing: String?
    }

    let request: EditorRequest
    @Published private(set) var phase: Phase = .loading
    @Published var mode: Mode = .form {
        didSet { if oldValue != mode { switchMode(from: oldValue) } }
    }
    @Published var fields: CookEditFieldsDto
    /// The Cooklang text while in Cooklang mode.
    @Published var text = ""
    @Published private(set) var problems: [String] = []
    @Published private(set) var ingredients: [IngredientDto] = []
    @Published private(set) var photos: [StagedPhoto] = []
    /// A message about the last save or photo that the sheet shows inline.
    @Published var notice: String?
    @Published var locationQuestion: LocationQuestion?

    private unowned let library: LibraryModel
    private let session: LibrarySession?
    /// The exact text the editor loaded (empty for a new recipe).
    private var originalText = ""
    private var baseRev = ""
    private var loadedPhotos: [VaultPhotoDto] = []
    private var removed: [String] = []
    private var originalFields: CookEditFieldsDto
    private var previewTask: Task<Void, Never>?
    /// Photos being read or prepared; Save waits for them.
    @Published private(set) var preparingPhotos = 0
    /// Bumped when the draft is discarded, so late photo work is dropped.
    private var generation = 0
    private var photoTasks: [UUID: Task<Void, Never>] = [:]

    init(request: EditorRequest, library: LibraryModel) {
        self.request = request
        self.library = library
        session = library.currentSession
        let empty = CookFieldDto(value: nil, editable: true)
        let blank = CookEditFieldsDto(
            title: empty, servings: empty, description: empty, source: empty, sourceUrl: empty,
            prepTime: empty, cookTime: empty, totalTime: empty, tags: [], tagsEditable: true,
            blocks: [CookEditBlockDto(origin: nil, kind: .step, text: "", editable: true)])
        fields = blank
        originalFields = blank
    }

    var isNew: Bool { request == .new }
    var isLive: Bool { session.map(library.isLive) ?? false }

    // MARK: - Loading

    func load() async {
        guard case .edit(let id) = request else {
            phase = .ready
            return
        }
        guard let session else { return }
        do {
            guard let found = try await library.perform(in: session, { vault, _ in
                (try vault.getRecipe(id: id), try vault.photos(recipeId: id))
            }), let recipe = found.0, recipe.visible else {
                phase = .failed("This recipe isn’t in your library anymore.")
                return
            }
            originalText = recipe.text
            baseRev = recipe.displayedRev
            loadedPhotos = found.1
            fields = try cookEditFields(text: recipe.text)
            originalFields = fields
            text = recipe.text
            photos = found.1.map { StagedPhoto(id: $0.id, saved: $0) }
            phase = .ready
            refreshPreview()
            await loadThumbnails()
        } catch {
            phase = .failed(LibraryModel.describe(error))
        }
    }

    private func loadThumbnails() async {
        for photo in photos {
            guard let saved = photo.saved, saved.available else { continue }
            let image = await library.thumbnail(recipeID: saved.recipeId, photoID: saved.id, assetID: saved.assetId)
            let located = await library.photoHasLocation(saved.id, assetID: saved.assetId)
            guard let i = photos.firstIndex(where: { $0.id == photo.id }), photos[i].data == nil else { continue }
            photos[i].thumbnail = image
            photos[i].hasLocation = located
        }
    }

    // MARK: - Text and fields

    private func switchMode(from old: Mode) {
        notice = nil
        switch (old, mode) {
        case (.form, .cooklang):
            do {
                text = try formText()
            } catch {
                notice = LibraryModel.describe(error)
                mode = .form
            }
            problems = cookTextProblems(text: text)
        case (.cooklang, .form):
            do {
                fields = try cookEditFields(text: text)
                // Fields now come from this text: block origins refer to it.
                rebase(on: text)
                refreshPreview()
            } catch {
                notice = LibraryModel.describe(error)
            }
        default: break
        }
    }

    /// After switching from Cooklang, the form edits the typed text.
    private var formBase: String?
    private func rebase(on text: String) { formBase = text }

    /// The text the form describes.
    private func formText() throws -> String {
        if isNew && formBase == nil { return try newCookText(fields: fields) }
        return try applyCookEdits(text: formBase ?? originalText, fields: fields)
    }

    /// The text a save would write.
    func finalText() throws -> String {
        mode == .cooklang ? text : try formText()
    }

    func cooklangChanged() {
        problems = cookTextProblems(text: text)
    }

    /// Recompute the ingredient preview from the steps, debounced.
    func refreshPreview() {
        previewTask?.cancel()
        let steps = fields.blocks.filter { $0.kind == .step }.map(\.text)
        previewTask = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(150))
            guard !Task.isCancelled, let self else { return }
            self.ingredients = (try? previewStepIngredients(steps: steps)) ?? []
        }
    }

    func addStep() {
        fields.blocks.append(CookEditBlockDto(origin: nil, kind: .step, text: "", editable: true))
    }

    func addTag(_ raw: String) {
        let tag = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !tag.isEmpty, !fields.tags.contains(tag) else { return }
        fields.tags.append(tag)
    }

    /// Whether a field value has a line break, which only Cooklang can hold.
    static func hasLineBreak(_ value: String?) -> Bool {
        value?.contains(where: \.isNewline) ?? false
    }

    var lineBreakField: Bool {
        guard mode == .form else { return false }
        let all = [fields.title, fields.servings, fields.description, fields.source, fields.sourceUrl,
                   fields.prepTime, fields.cookTime, fields.totalTime]
        return all.contains { $0.editable && Self.hasLineBreak($0.value) }
    }

    // MARK: - Photos

    /// Load and add a photo (from a picker or the camera), tracked so Save
    /// waits for it and a discard or relock drops it.
    func addPhoto(loading load: @escaping @Sendable () async -> Data?, replacing: String? = nil) {
        let id = UUID()
        let generation = generation
        preparingPhotos += 1
        photoTasks[id] = Task { [weak self] in
            let data = await load()
            guard let self else { return }
            defer {
                self.photoTasks[id] = nil
                if self.generation == generation { self.preparingPhotos -= 1 }
            }
            guard self.generation == generation, self.isLive, let data else { return }
            await self.addPhoto(data, replacing: replacing)
        }
    }

    /// Drop the draft's photo work (Cancel, or the editor closing).
    func discard() {
        generation += 1
        photoTasks.values.forEach { $0.cancel() }
        photoTasks = [:]
        preparingPhotos = 0
        locationQuestion = nil
        previewTask?.cancel()
    }

    /// Add a photo's bytes, asking about its location first when the owner
    /// hasn't decided yet.
    func addPhoto(_ data: Data, replacing: String? = nil) async {
        let generation = generation
        let located = await Task.detached { PhotoLocation.hasLocation(data) }.value
        guard self.generation == generation, isLive else { return }
        guard located != nil else {
            notice = "That file isn’t an image fond can use."
            return
        }
        if located == true {
            switch policy {
            case .ask:
                locationQuestion = LocationQuestion(data: data, replacing: replacing)
                return
            case .remove:
                await stage(data, replacing: replacing, removeLocation: true)
                return
            case .keep: break
            }
        }
        await stage(data, replacing: replacing, removeLocation: false)
    }

    /// The owner's first answer, saved as the setting.
    func answerLocation(remove: Bool) async {
        guard let question = locationQuestion else { return }
        locationQuestion = nil
        UserDefaults.standard.set(
            (remove ? PhotoLocation.Policy.remove : .keep).rawValue, forKey: PhotoLocation.policyKey)
        await stage(question.data, replacing: question.replacing, removeLocation: remove)
    }

    var policy: PhotoLocation.Policy {
        PhotoLocation.Policy(rawValue: UserDefaults.standard.string(forKey: PhotoLocation.policyKey) ?? "") ?? .ask
    }

    private func stage(_ data: Data, replacing: String?, removeLocation: Bool) async {
        let generation = generation
        preparingPhotos += 1
        defer { if self.generation == generation { preparingPhotos -= 1 } }
        let prepared = await Task.detached { () -> (Data, CGImage?, Bool?)? in
            var bytes = data
            if removeLocation {
                guard let clean = PhotoLocation.removingLocation(bytes) else { return nil }
                bytes = clean
            }
            guard let stored = FolderImportModel.storable(bytes) else { return nil }
            let thumb = PhotoCodec.image(from: stored, maxPixels: PhotoCodec.thumbnailPixels)
            return (stored, thumb, PhotoLocation.hasLocation(stored))
        }.value
        guard self.generation == generation, isLive else { return }
        guard let (bytes, thumb, located) = prepared else {
            notice = removeLocation
                ? "fond couldn’t remove this photo’s location, so it wasn’t added."
                : "That photo is too large or isn’t an image fond can use."
            return
        }
        if let replacing {
            // A replacement whose photo was removed meanwhile is dropped,
            // never added as a new photo.
            guard let i = photos.firstIndex(where: { $0.id == replacing }) else {
                notice = "That photo was removed, so the replacement wasn’t added."
                return
            }
            photos[i].data = bytes
            photos[i].thumbnail = thumb
            photos[i].hasLocation = located
        } else {
            photos.append(StagedPhoto(id: "new-\(UUID().uuidString)", saved: nil, data: bytes,
                                      thumbnail: thumb, hasLocation: located))
        }
        notice = nil
    }

    /// Remove the location from a photo in the strip (staged until Save).
    func removeLocation(_ id: String) async {
        guard let i = photos.firstIndex(where: { $0.id == id }) else { return }
        var data = photos[i].data
        if data == nil, let saved = photos[i].saved, let session {
            data = try? await library.perform(in: session) { vault, _ in
                try vault.photoBytes(photoId: saved.id)?.bytes
            } ?? nil
        }
        guard let data else {
            notice = "This photo isn’t on this device yet."
            return
        }
        await stage(data, replacing: id, removeLocation: true)
    }

    func removePhoto(_ id: String) {
        guard let i = photos.firstIndex(where: { $0.id == id }) else { return }
        if photos[i].saved != nil { removed.append(id) }
        photos.remove(at: i)
    }

    func movePhoto(_ id: String, by offset: Int) {
        guard let i = photos.firstIndex(where: { $0.id == id }) else { return }
        let j = min(max(i + offset, 0), photos.count - 1)
        guard i != j else { return }
        photos.move(fromOffsets: IndexSet(integer: i), toOffset: j > i ? j + 1 : j)
    }

    func makeCover(_ id: String) {
        guard let i = photos.firstIndex(where: { $0.id == id }), i > 0 else { return }
        photos.move(fromOffsets: IndexSet(integer: i), toOffset: 0)
    }

    private var photosChanged: Bool {
        !removed.isEmpty || photos.contains { $0.data != nil }
            || photos.compactMap(\.saved?.id) != loadedPhotos.map(\.id).filter { id in !removed.contains(id) }
    }

    private func photoEdits() -> PhotoEditsDto? {
        guard photosChanged else { return nil }
        var added: [Data] = []
        var replaced: [PhotoReplaceDto] = []
        var order: [PhotoSlotDto] = []
        for photo in photos {
            if let saved = photo.saved {
                if let data = photo.data { replaced.append(PhotoReplaceDto(photoId: saved.id, bytes: data)) }
                order.append(.existing(photoId: saved.id))
            } else if let data = photo.data {
                order.append(.new(index: UInt32(added.count)))
                added.append(data)
            }
        }
        return PhotoEditsDto(
            expected: loadedPhotos.map { PhotoSnapshotDto(photoId: $0.id, assetId: $0.assetId, pos: $0.pos) },
            added: added, replaced: replaced, removed: removed, order: order)
    }

    // MARK: - Saving

    /// Whether anything differs from what was loaded (byte for byte).
    var hasChanges: Bool {
        if photosChanged { return true }
        if isNew {
            return fields != originalFields || (mode == .cooklang && !text.isEmpty)
        }
        guard let final = try? finalText() else { return true }
        return Array(final.utf8) != Array(originalText.utf8)
    }

    var canSave: Bool {
        guard phase == .ready, isLive, !lineBreakField, preparingPhotos == 0, locationQuestion == nil else {
            return false
        }
        if isNew {
            return mode == .cooklang
                ? !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                : !(fields.title.value ?? "").trimmingCharacters(in: .whitespaces).isEmpty
        }
        return hasChanges
    }

    enum SaveResult: Equatable {
        /// Saved; `recipeID` is the recipe to show.
        case saved(recipeID: String)
        /// Saved, but another version was edited meanwhile: both are kept.
        /// `rev` is the version just saved.
        case conflict(recipeID: String, rev: String?)
        /// Nothing to save.
        case unchanged
    }

    /// Save the edit. Throws with a message the sheet shows; the draft stays.
    func save() async throws -> SaveResult {
        guard let session, isLive else { throw CancellationError() }
        // One save at a time, and none while photos are still being prepared.
        guard phase == .ready, preparingPhotos == 0 else { return .unchanged }
        let final = try finalText()
        let edits = photoEdits()
        phase = .saving
        defer { if phase == .saving { phase = .ready } }
        switch request {
        case .new:
            let photos = edits?.added ?? []
            let id = try await library.perform(in: session) { vault, session in
                try session.admit { try vault.createRecipeWithPhotos(text: final, photos: photos) }
            }
            guard let id = id ?? nil else { throw CancellationError() }
            library.reloadAll()
            return .saved(recipeID: id)
        case .edit(let id):
            let changedText = Array(final.utf8) != Array(originalText.utf8) ? final : nil
            if changedText == nil && edits == nil { return .unchanged }
            let base = baseRev
            let outcome = try await library.perform(in: session) { vault, session in
                try session.admit {
                    try vault.saveRecipeEdit(id: id, baseRev: base, text: changedText, photos: edits)
                }
            }
            guard let outcome = outcome ?? nil else { throw CancellationError() }
            switch outcome {
            case .noChange:
                return .unchanged
            case .saved(let rev, let inConflict):
                library.reloadAll()
                return inConflict ? .conflict(recipeID: id, rev: rev) : .saved(recipeID: id)
            case .stalePhotos:
                notice = "This recipe’s photos were changed somewhere else. Close the editor and open it again to see them; your text is still here."
                throw EditorError.stalePhotos
            }
        }
    }

    enum EditorError: Error { case stalePhotos }
}
