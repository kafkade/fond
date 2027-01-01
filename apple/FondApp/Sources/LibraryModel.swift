import CoreGraphics
import Foundation
import FondKit

/// The library on the open vault: recipes, tags, search, and photos for the
/// browse and recipe screens (R-03).
///
/// Every unlock starts a `LibrarySession` that owns that unlock's vault; every
/// relock invalidates it. Work captures its session when it is created and runs
/// off the main thread on the vault's owner thread, so queued work never reaches
/// a later unlock's vault. A result or an error is published only while its
/// session is current, writes are admitted under the session's lock (a relock
/// waits for an admitted write, then admits nothing), and superseded requests
/// are dropped. Locking cancels tracked tasks and drops every decrypted recipe
/// and image from memory.
@MainActor
final class LibraryModel: ObservableObject {
    enum Phase: Equatable {
        /// No vault (locked).
        case closed
        case loading
        case ready
        case failed(String)
    }

    enum ImportState: Equatable {
        case idle
        case importing(done: Int, total: Int)
        case failed(String)
    }

    @Published private(set) var phase: Phase = .closed
    /// Recipes for the selected tag (all when `nil`), by display slug.
    @Published private(set) var recipes: [VaultRecipeSummaryDto] = []
    @Published private(set) var tags: [VaultTagDto] = []
    /// Visible recipes in the whole library.
    @Published private(set) var totalCount = 0
    /// Search results for `query`, best first; `nil` when not searching.
    @Published private(set) var results: [VaultRecipeSummaryDto]?
    @Published private(set) var importState: ImportState = .idle
    /// Bumped after every write, so open screens reload.
    @Published private(set) var changeToken = 0
    /// Recently Deleted, newest first (loaded on demand).
    @Published private(set) var deleted: [DeletedRecipeDto] = []
    @Published var selectedTag: String? {
        didSet { if oldValue != selectedTag, session != nil { reloadList(); runSearch() } }
    }
    @Published var query = "" {
        didSet { if oldValue != query, session != nil { runSearch() } }
    }

    private var session: LibrarySession?
    private var tasks: [UUID: Task<Void, Never>] = [:]
    private var listRequest = 0
    /// Counts whole-library loads, so a superseded one publishes nothing.
    private var loadRequest = 0
    private var searchRequest = 0
    private var searchTask: Task<Void, Never>?
    private let images = NSCache<NSString, ImageBox>()
    private var locationCache: [String: Bool] = [:]

    /// Projection refresh checks finished, and how many of them rebuilt
    /// stored recipe data (tests).
    private(set) var projectionChecks = 0
    private(set) var projectionRefreshes = 0
    /// What the latest finished check did.
    private(set) var lastProjectionRefresh: ProjectionRefreshDto?

    /// Bundled sample recipes (`SampleData/recipes`).
    private let samplesURL: URL?
    /// Import from a folder of `.cook` files; reset on every relock.
    private(set) lazy var folderImport = FolderImportModel(library: self)
    /// The unencrypted library an earlier fond left in the app (#185).
    private(set) lazy var olderCopy = OlderCopyModel(library: self)
    /// The household pantry (#189); reset on every relock.
    private(set) lazy var pantry = PantryModel(library: self)
    /// The grocery list (#190); reset on every relock.
    private(set) lazy var groceries = GroceryModel(library: self)
    /// The meal plan (#191); reset on every relock.
    private(set) lazy var plan = PlanModel(library: self)

    init(samplesURL: URL? = Bundle.main.url(forResource: "recipes", withExtension: nil)) {
        self.samplesURL = samplesURL
        // Decoded images cost width × height × 4 bytes.
        images.totalCostLimit = 48 * 1024 * 1024
    }

    // MARK: - Session

    /// Start a session on a freshly unlocked vault.
    func attach(_ vault: FondVault) {
        detach()
        session = LibrarySession(vault: vault)
        phase = .loading
        reloadAll()
        purgeRemovedPhotos()
        olderCopy.refresh()
        pantry.reload()
        refreshProjectionsIfDue()
    }

    /// End the session (relock): invalidate it first so nothing late is
    /// published or written, cancel tracked work, and forget everything.
    func detach() {
        session?.invalidate()
        session = nil
        folderImport.lockDown()
        olderCopy.lockDown()
        pantry.lockDown()
        groceries.lockDown()
        plan.lockDown()
        searchTask?.cancel()
        searchTask = nil
        tasks.values.forEach { $0.cancel() }
        tasks.removeAll()
        listRequest += 1
        loadRequest += 1
        searchRequest += 1
        images.removeAllObjects()
        locationCache = [:]
        recipes = []
        tags = []
        results = nil
        totalCount = 0
        query = ""
        selectedTag = nil
        importState = .idle
        deleted = []
        changeToken += 1
        phase = .closed
    }

    var isEmpty: Bool { phase == .ready && totalCount == 0 }
    var canImportSamples: Bool { samplesURL != nil && session != nil }

    /// The live session, if unlocked.
    var currentSession: LibrarySession? {
        guard let session, session.isValid else { return nil }
        return session
    }

    /// Whether `session` is the live one (for work that started in it).
    func isLive(_ session: LibrarySession) -> Bool { isCurrent(session) }

    /// Whether `session` is still the live one.
    private func isCurrent(_ session: LibrarySession) -> Bool {
        session === self.session && session.isValid
    }

    /// Run `work` off the main thread on the vault of `session` (the current
    /// one when `nil`). Returns `nil`, and swallows errors, when the session
    /// ended before the work started or finished.
    func perform<T>(
        in session: LibrarySession? = nil,
        _ work: @escaping @Sendable (FondVault, LibrarySession) throws -> T
    ) async throws -> T? {
        guard let session = session ?? self.session, isCurrent(session) else { return nil }
        do {
            let value = try await Task.detached(priority: .userInitiated) {
                guard session.isValid else { throw CancellationError() }
                return try work(session.vault, session)
            }.value
            return isCurrent(session) ? value : nil
        } catch {
            if isCurrent(session) { throw error }
            return nil
        }
    }

    /// Track a task in the current session so a relock cancels it.
    private func track(_ body: @escaping @MainActor (LibrarySession) async -> Void) {
        guard let session else { return }
        let id = UUID()
        tasks[id] = Task { [weak self] in
            await body(session)
            self?.tasks[id] = nil
        }
    }

    // MARK: - Projection refresh

    /// Bring stored search text and structured recipe rows up to this
    /// build's reading of recipes, once after an update (#265). Runs in short
    /// vault steps behind the owner's own work; a relock stops it, and the
    /// next unlock carries on. Shows nothing: the library reloads when it's
    /// done.
    private func refreshProjectionsIfDue() {
        track { [weak self] session in
            guard let self else { return }
            let outcome = try? await self.perform(in: session) { vault, _ in
                try vault.refreshProjectionsIfDue()
            }
            guard let outcome else { return }
            self.projectionChecks += 1
            self.lastProjectionRefresh = outcome
            if case .refreshed = outcome {
                self.projectionRefreshes += 1
                self.reloadAll()
            }
        }
    }

    // MARK: - Loading

    func reloadAll() {
        changeToken += 1
        // A recipe that is deleted, restored, or renamed changes the list.
        groceries.reload()
        // Titles, photos, and deleted recipes' hidden meals.
        plan.reload()
        track { [weak self] _ in await self?.loadDeleted() }
        listRequest += 1
        loadRequest += 1
        let request = listRequest
        let load = loadRequest
        let tag = selectedTag
        track { [weak self] session in
            guard let self else { return }
            do {
                let loaded = try await self.perform(in: session) { vault, _ in
                    // Each call reads on its own, so a write can land between
                    // them. Unfiltered, the list is every visible recipe: count
                    // it rather than read a count that could be ahead of it.
                    let recipes = try vault.listRecipes(tag: tag)
                    let count = tag == nil ? UInt64(recipes.count) : try vault.countRecipes()
                    return (try vault.listTags(), recipes, count)
                }
                // A newer load read later state: tags, count, and list from
                // this one would disagree with what it shows.
                guard let (tags, recipes, count) = loaded, load == self.loadRequest else { return }
                self.tags = tags
                if request == self.listRequest { self.recipes = recipes }
                self.totalCount = Int(count)
                if let selected = self.selectedTag, !tags.contains(where: { $0.name == selected }) {
                    self.selectedTag = nil
                }
                self.phase = .ready
                self.runSearch()
            } catch {
                if self.isCurrent(session), load == self.loadRequest { self.phase = .failed(Self.describe(error)) }
            }
        }
    }

    private func reloadList() {
        listRequest += 1
        let request = listRequest
        let tag = selectedTag
        track { [weak self] session in
            guard let self else { return }
            let recipes = try? await self.perform(in: session) { vault, _ in try vault.listRecipes(tag: tag) }
            if let recipes, request == self.listRequest { self.recipes = recipes }
        }
    }

    /// Search as the query changes. No debounce: each keystroke cancels the
    /// previous search and only the latest result is shown.
    private func runSearch() {
        searchRequest += 1
        let request = searchRequest
        searchTask?.cancel()
        searchTask = nil
        let text = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, let session else {
            results = nil
            return
        }
        let tag = selectedTag
        searchTask = Task { [weak self] in
            guard let self, !Task.isCancelled else { return }
            let found = try? await self.perform(in: session) { vault, _ in try vault.search(query: text, tag: tag) }
            guard let found, !Task.isCancelled, request == self.searchRequest else { return }
            self.results = found
        }
    }

    // MARK: - Recipes

    func detail(_ id: String) async throws -> VaultRecipeDetailDto? {
        try await perform { vault, _ in try vault.getRecipeDetail(id: id) } ?? nil
    }

    func scale(_ id: String, factor: ScaleFactorDto, rules: Bool) async throws -> ScaledRecipeDto? {
        try await perform { vault, _ in try vault.scaleRecipe(id: id, factor: factor, rules: rules) }
    }

    /// Plan a recipe for cook mode (`nil` when locked).
    func cookPlan(
        _ id: String, expected: String?, serve: CookServeDto, scale: ScaleFactorDto?, rules: Bool
    ) async throws -> CookPlanOutcomeDto? {
        try await perform { vault, _ in
            try vault.cookPlan(
                id: id, expectedRevision: expected, serve: serve, scale: scale, rules: rules)
        }
    }

    // MARK: - Notes, rating, and cooks (#183)

    /// The owner's notes, rating, and cooks for a recipe (`nil` when locked or
    /// the recipe isn't visible).
    func journal(_ id: String) async throws -> RecipeJournalDto? {
        try await perform { vault, _ in try vault.recipeJournal(recipe: id) } ?? nil
    }

    /// One journal change in `session` (the current one when `nil`), then the
    /// list (ratings, last cooked) and open screens reload. `nil` when that
    /// session has ended (the library locked first).
    @discardableResult
    func journalChange<T>(
        in session: LibrarySession? = nil,
        _ work: @escaping @Sendable (FondVault) throws -> T
    ) async throws -> T? {
        guard let session = session ?? currentSession, isLive(session) else { return nil }
        let value = try await perform(in: session) { vault, session in
            try session.admit { try work(vault) }
        }
        if isLive(session) { reloadAll() }
        return value ?? nil
    }

    // MARK: - Editing and Recently Deleted

    /// Move a recipe and its photos to Recently Deleted.
    func delete(_ id: String) async throws {
        _ = try await perform { vault, session in
            try session.admit { try vault.deleteRecipe(id: id) }
        }
        reloadAll()
        await loadDeleted()
    }

    /// Restore a recipe and the photos its delete removed, in one change;
    /// with `inSteps`, the text first and then each photo (for a recipe too
    /// large to come back in one change).
    func restore(_ id: String, inSteps: Bool = false) async throws -> RestoreOutcomeDto? {
        // Every step belongs to the session it started in: a relock (and a
        // new unlock) never continues an earlier restore.
        guard let session = currentSession else { return nil }
        guard inSteps else {
            let outcome = try await perform(in: session) { vault, session in
                try session.admit { try vault.restoreRecipeWithPhotos(id: id) }
            }
            reloadAll()
            await loadDeleted()
            return outcome ?? nil
        }
        let rev = try await perform(in: session) { vault, session in
            try session.admit { try vault.restoreRecipeText(id: id) }
        }
        guard let rev = rev ?? nil, isLive(session) else { return nil }
        let restored = try await restorePhotos(id, in: session)
        guard isLive(session) else { return nil }
        reloadAll()
        await loadDeleted()
        let left = try? await perform(in: session) { vault, _ in try vault.restorablePhotos(id: id) }
        return RestoreOutcomeDto(rev: rev, photosRestored: restored, photosMissing: (left ?? nil)?.missing ?? 0)
    }

    /// Bring back the photos a recipe's delete removed, one change at a time,
    /// within `session` (the current one when nil), stopping if it ends; what's
    /// left can be restored later.
    func restorePhotos(_ id: String, in session: LibrarySession? = nil) async throws -> UInt32 {
        guard let session = session ?? currentSession else { return 0 }
        var total: UInt32 = 0
        while isLive(session) {
            let step = try await perform(in: session) { vault, session in
                try session.admit { try vault.restoreRemovedPhotos(id: id, limit: 1) }
            }
            guard let restored = step ?? nil, restored > 0 else { break }
            total += restored
        }
        if isLive(session) { reloadAll() }
        return total
    }

    /// Photos a recipe's delete removed that could still come back.
    func restorablePhotos(_ id: String) async -> RestorablePhotosDto? {
        (try? await perform { vault, _ in try vault.restorablePhotos(id: id) }) ?? nil
    }

    func loadDeleted() async {
        guard let list = try? await perform({ vault, _ in try vault.listDeletedRecipes() }) else { return }
        deleted = list
    }

    /// Clear removed photos' bytes past their 30 days (bounded, off the main
    /// thread). Nothing is cleared while a change still needs to upload them.
    func purgeRemovedPhotos() {
        track { [weak self] session in
            _ = try? await self?.perform(in: session) { vault, session in
                try session.admit { try vault.purgeRemovedPhotoBytes() }
            }
        }
    }

    /// Whether a photo version says where it was taken (`nil` if unknown,
    /// for example while its bytes aren't on this device). Cached by version.
    func photoHasLocation(_ photoID: String, assetID: String) async -> Bool? {
        if let known = locationCache[assetID] { return known }
        let found = try? await perform { vault, _ -> Bool? in
            guard let photo = try vault.photoBytes(photoId: photoID), photo.assetId == assetID else { return nil }
            return PhotoLocation.hasLocation(photo.bytes)
        }
        let value = found ?? nil
        if let value, session != nil { locationCache[assetID] = value }
        return value
    }

    /// Remove the location from a saved photo, if it still shows `assetID`.
    func removeLocation(photoID: String, assetID: String) async throws -> Bool {
        let done = try await perform { vault, session -> Bool in
            guard let photo = try vault.photoBytes(photoId: photoID), photo.assetId == assetID,
                  let clean = PhotoLocation.removingLocation(photo.bytes),
                  let stored = FolderImportModel.storable(clean) else { return false }
            let replaced = try session.admit {
                try vault.replacePhotoIf(photoId: photoID, expectedAssetId: assetID, bytes: stored)
            }
            return (replaced ?? nil) != nil
        }
        reloadAll()
        return done ?? false
    }

    // MARK: - Samples

    /// Import the bundled sample recipes. Each file is its own transaction and
    /// re-importing writes nothing, so a relock mid-way keeps what finished and a
    /// retry completes the rest. The list refreshes after any commit.
    func importSamples() {
        guard session != nil else { return }
        if case .importing = importState { return }
        guard let samplesURL else {
            importState = .failed("This build has no sample recipes.")
            return
        }
        let files: [URL]
        do {
            files = try FileManager.default.contentsOfDirectory(at: samplesURL, includingPropertiesForKeys: nil)
                .filter { $0.pathExtension == "cook" }
                .sorted { $0.lastPathComponent < $1.lastPathComponent }
        } catch {
            importState = .failed("The sample recipes couldn’t be read.")
            return
        }
        guard !files.isEmpty else {
            importState = .failed("This build has no sample recipes.")
            return
        }
        importState = .importing(done: 0, total: files.count)
        track { [weak self] session in
            guard let self else { return }
            var failure: String?
            for (index, file) in files.enumerated() {
                guard !Task.isCancelled, self.isCurrent(session) else { return }
                do {
                    let bytes = try Data(contentsOf: file)
                    let name = file.lastPathComponent
                    _ = try await self.perform(in: session) { vault, session in
                        try session.admit { try vault.importCookFile(fileName: name, bytes: bytes) }
                    }
                } catch {
                    failure = "Some sample recipes couldn’t be added: \(Self.describe(error))"
                    break
                }
                guard self.isCurrent(session) else { return }
                self.importState = .importing(done: index + 1, total: files.count)
            }
            guard self.isCurrent(session) else { return }
            self.importState = failure.map(ImportState.failed) ?? .idle
            self.reloadAll()
        }
    }

    func dismissImportError() {
        if case .failed = importState { importState = .idle }
    }

    // MARK: - Photos

    /// A small image for a list row: the stored thumbnail of `assetID`, or one
    /// made now in memory and stored for next time. Cached by image version.
    func thumbnail(recipeID: String, photoID: String, assetID: String) async -> CGImage? {
        let key = "thumb:\(assetID)" as NSString
        if let cached = images.object(forKey: key) { return cached.image }
        let image = try? await perform { vault, session -> CGImage? in
            if let stored = try vault.photoThumbnail(photoId: photoID), stored.assetId == assetID {
                return PhotoCodec.image(from: stored.bytes, maxPixels: PhotoCodec.thumbnailPixels)
            }
            // Bytes come with their version; a replaced image is not the one
            // this row asked for.
            guard let photo = try vault.photoBytes(photoId: photoID), photo.assetId == assetID,
                  let image = PhotoCodec.image(from: photo.bytes, maxPixels: PhotoCodec.thumbnailPixels),
                  let jpeg = PhotoCodec.jpeg(image)
            else { return nil }
            // Stored only if this session is live and `assetID` is still the
            // photo's current image.
            _ = try session.admit {
                try vault.setPhotoThumbnail(
                    photoId: photoID, assetId: assetID, bytes: jpeg,
                    width: UInt32(image.width), height: UInt32(image.height))
            }
            return image
        }
        return cache(image ?? nil, key)
    }

    /// A photo version downsampled to `maxPixels` for the recipe screen.
    func photo(_ photoID: String, assetID: String, maxPixels: Int) async -> CGImage? {
        let key = "photo:\(assetID):\(maxPixels)" as NSString
        if let cached = images.object(forKey: key) { return cached.image }
        let image = try? await perform { vault, _ -> CGImage? in
            guard let photo = try vault.photoBytes(photoId: photoID), photo.assetId == assetID else { return nil }
            return PhotoCodec.image(from: photo.bytes, maxPixels: maxPixels)
        }
        return cache(image ?? nil, key)
    }

    private func cache(_ image: CGImage?, _ key: NSString) -> CGImage? {
        guard let image, session != nil else { return nil }
        images.setObject(ImageBox(image), forKey: key, cost: image.width * image.height * 4)
        return image
    }

    nonisolated static func describe(_ error: Error) -> String {
        if let fondError = error as? FondError {
            switch fondError {
            case .Closed, .Cancelled: return "The library was locked."
            default: return String(describing: fondError)
            }
        }
        return error.localizedDescription
    }
}

/// One unlock of the library and its vault. Invalidated first thing on relock.
///
/// Validity checks take only a short lock; writes hold a separate one, so an
/// ordinary check never waits for vault I/O.
final class LibrarySession: @unchecked Sendable {
    let vault: FondVault
    private let stateLock = NSLock()
    private let writeLock = NSLock()
    private var valid = true

    init(vault: FondVault) {
        self.vault = vault
    }

    var isValid: Bool { stateLock.withLock { valid } }

    /// End the session: no write starts after this returns. Never waits: a
    /// write already admitted is stopped by the vault's cancellation and
    /// finishes before the vault closes (the relock closes the vault in the
    /// background, and a library switch waits for that).
    func invalidate() {
        stateLock.withLock { valid = false }
    }

    /// Run a write only while the session is live: once `invalidate` returns,
    /// none starts. Returns `nil` when the session has ended.
    func admit<T>(_ write: () throws -> T) throws -> T? {
        try writeLock.withLock {
            guard isValid else { return nil }
            return try write()
        }
    }
}

final class ImageBox {
    let image: CGImage
    init(_ image: CGImage) { self.image = image }
}
