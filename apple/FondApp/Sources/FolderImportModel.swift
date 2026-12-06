import CoreGraphics
import Foundation
import FondKit
import ImageIO
import UniformTypeIdentifiers

/// Imports a folder of Cooklang recipes into the vault (#179, J7): pick a
/// folder, preview what it holds against the library, then import the chosen
/// recipes with their photos.
///
/// The folder is only read. Its security scope is held from the pick until the
/// sheet closes, and every read goes through `CookFolder`, which never follows
/// links out of the folder. Each recipe and its photos are one vault change,
/// keyed by the file's bytes, so stopping, relocking, or failing part-way keeps
/// what finished and importing again adds only the rest. Work belongs to the
/// library session it started in; a relock resets the sheet.
@MainActor
final class FolderImportModel: ObservableObject {
    /// A recipe in the preview.
    struct Item: Identifiable, Equatable {
        enum Status: Equatable {
            case new
            /// Same name as a recipe in the library (`true`) or an earlier
            /// file in this folder (`false`).
            case sameName(inLibrary: Bool)
            case imported
            case importedThenDeleted
        }

        var id: String { path }
        let path: String
        let displayPath: String
        let fileName: String
        let title: String
        let digest: String
        let photos: [CookFolderPhotoDto]
        /// Photos found but not importable, with reasons.
        let photoIssues: [String]
        let status: Status
    }

    /// A file that won't be imported, and why, in the owner's words.
    struct Problem: Identifiable, Equatable {
        let id = UUID()
        let path: String
        let reason: String
    }

    struct Plan: Equatable {
        let folderName: String
        let isHome: Bool
        let items: [Item]
        let problems: [Problem]
        /// Why the scan stopped early, if it did.
        let truncation: String?

        var new: [Item] { items.filter { $0.status == .new } }
        var sameName: [Item] { items.filter { if case .sameName = $0.status { true } else { false } } }
        var already: [Item] { items.filter { $0.status == .imported || $0.status == .importedThenDeleted } }
    }

    struct Summary: Equatable {
        var added = 0
        var photos = 0
        var alreadyThere = 0
        /// Chosen recipes that weren't imported.
        var skipped = 0
        var stopped = false
        /// Recipes not imported, and photos left out, with reasons.
        var problems: [Problem] = []
        var total = 0
    }

    enum Phase: Equatable {
        case idle
        case scanning(folder: String)
        case preview(Plan)
        case importing(done: Int, total: Int, current: String)
        case finished(Summary)
        case failed(String)
    }

    @Published private(set) var phase: Phase = .idle
    /// The sheet is up.
    @Published var isPresented = false
    /// The folder picker is up.
    @Published var isPicking = false
    /// Same-name recipes the owner chose to import anyway (by path).
    @Published var includedCopies: Set<String> = []
    /// The folder is the unencrypted copy an earlier fond kept in the app (#185).
    @Published private(set) var isOlderCopy = false

    private unowned let library: LibraryModel
    /// The folder's security scope, held by this model and by any worker
    /// still reading; released when the last one lets go.
    private var access: FolderAccess?
    private var folder: CookFolder?
    private var scanCancel: ScanCancel?
    /// Set by Stop or a reset; checked before each write is admitted.
    private var importCancel: ScanCancel?
    private var work: Task<Void, Never>?
    /// Bumped on every reset, so late work from an earlier run is ignored.
    private var run = 0
    /// Set by Settings on iPhone: open the picker once its sheet is gone.
    private var pickAfterDismiss = false
    /// Set by Settings on iPhone: open this folder once its sheet is gone.
    private var openAfterDismiss: (url: URL, olderCopy: Bool)?

    init(library: LibraryModel) {
        self.library = library
    }

    var isBusy: Bool {
        switch phase {
        case .scanning, .importing: true
        default: false
        }
    }

    // MARK: - Entry points

    /// Show the folder picker.
    func choose() {
        guard library.currentSession != nil, !isBusy else { return }
        isPicking = true
    }

    /// From a sheet that is dismissing itself: open the picker after it's gone.
    func chooseAfterDismiss() {
        pickAfterDismiss = true
    }

    /// Call from the presenting sheet's `onDismiss`.
    func presentPendingPicker() {
        if let pending = openAfterDismiss {
            openAfterDismiss = nil
            open(pending.url, olderCopy: pending.olderCopy)
            return
        }
        guard pickAfterDismiss else { return }
        pickAfterDismiss = false
        choose()
    }

    /// The picker's result.
    func picked(_ result: Result<URL, Error>) {
        guard case .success(let url) = result else { return }
        open(url)
    }

    /// Preview a known folder (no picker), such as the older copy.
    func open(_ url: URL, olderCopy: Bool = false) {
        guard library.currentSession != nil, !isBusy else { return }
        reset()
        isOlderCopy = olderCopy
        isPresented = true
        begin(url)
    }

    /// From a sheet that is dismissing itself: open `url` after it's gone.
    func openAfterSheetDismiss(_ url: URL, olderCopy: Bool) {
        openAfterDismiss = (url, olderCopy)
    }

    /// Pick another folder from the sheet.
    func chooseAnother() {
        reset()
        isPresented = false
        isPicking = true
    }

    // MARK: - Scan

    private func begin(_ url: URL) {
        guard let session = library.currentSession else { return }
        let access = FolderAccess(url)
        self.access = access
        let name = FileManager.default.displayName(atPath: url.path)
        phase = .scanning(folder: name)
        let cancel = ScanCancel()
        scanCancel = cancel
        let run = self.run
        work = Task { [weak self] in
            do {
                let (folder, scan) = try await Task.detached(priority: .userInitiated) {
                    try Self.coordinated(access) { url in
                        let folder = try CookFolder.open(path: url.path)
                        return (folder, try folder.scan(cancel: cancel))
                    }
                }.value
                guard let self, self.run == run else { return }
                if cancel.isCancelled() { throw FondError.Cancelled }
                self.folder = folder
                let probes = scan.recipes.map {
                    CookFileProbeDto(digest: $0.digest, slug: $0.slug, textJsonLen: $0.textJsonLen)
                }
                let statuses = try await self.library.perform(in: session) { vault, _ in
                    try vault.classifyCookFiles(probes: probes)
                }
                guard self.run == run, let statuses else { return }
                if cancel.isCancelled() { throw FondError.Cancelled }
                self.phase = .preview(Self.plan(folderName: name, scan: scan, statuses: statuses))
            } catch {
                guard let self, self.run == run else { return }
                if case FondError.Cancelled = error {
                    // Stopped while reading the folder: close the sheet.
                    self.reset()
                    self.isPresented = false
                    return
                }
                self.phase = .failed(Self.describeFolderError(error))
            }
        }
    }

    nonisolated static func plan(
        folderName: String, scan: CookFolderScanDto, statuses: [CookFileStatusDto]
    ) -> Plan {
        var items: [Item] = []
        var problems = scan.skipped.map { Problem(path: $0.displayPath, reason: reason($0.reason)) }
        for (recipe, status) in zip(scan.recipes, statuses) {
            let mapped: Item.Status
            switch status {
            case .new: mapped = .new
            case .imported: mapped = .imported
            case .importedThenDeleted: mapped = .importedThenDeleted
            case .sameName(let recipeId): mapped = .sameName(inLibrary: recipeId != nil)
            case .tooLarge:
                problems.append(Problem(path: recipe.displayPath, reason: "Too long to import"))
                continue
            }
            items.append(Item(
                path: recipe.path, displayPath: recipe.displayPath, fileName: recipe.fileName,
                title: recipe.title, digest: recipe.digest, photos: recipe.photos,
                photoIssues: recipe.photoIssues.map(photoReason), status: mapped))
        }
        return Plan(
            folderName: folderName, isHome: scan.layout == .home, items: items,
            problems: problems, truncation: scan.truncated.map(truncation))
    }

    // MARK: - Import

    /// The recipes the Import button will bring in.
    var selection: [Item] {
        guard case .preview(let plan) = phase else { return [] }
        return plan.items.filter { item in
            switch item.status {
            case .new: true
            case .sameName: includedCopies.contains(item.path)
            default: false
            }
        }
    }

    func startImport() {
        guard case .preview(let plan) = phase, let folder, let session = library.currentSession,
              let access else { return }
        let items = selection
        guard !items.isEmpty else { return }
        let cancel = ScanCancel()
        importCancel = cancel
        let run = self.run
        var summary = Summary(alreadyThere: plan.already.count, total: items.count)
        phase = .importing(done: 0, total: items.count, current: items[0].title)
        work = Task { [weak self] in
            for (index, item) in items.enumerated() {
                guard let self, self.run == run else { return }
                if cancel.isCancelled() || Task.isCancelled {
                    summary.stopped = true
                    break
                }
                self.phase = .importing(done: index, total: items.count, current: item.title)
                do {
                    let allowCopy: Bool = if case .sameName = item.status { true } else { false }
                    // Reads and image work happen outside the vault write.
                    let prepared = try await Task.detached(priority: .userInitiated) {
                        try Self.coordinated(access) { _ in try Self.read(item, from: folder) }
                    }.value
                    guard self.run == run else { return }
                    if cancel.isCancelled() {
                        summary.stopped = true
                        break
                    }
                    let result = try await self.library.perform(in: session) { vault, session in
                        try session.admit { () throws -> CookImportResultDto? in
                            // Stop pressed while this recipe was being read.
                            guard !cancel.isCancelled() else { return nil }
                            return try vault.importCookRecipe(
                                fileName: item.fileName, bytes: prepared.bytes, photos: prepared.photos,
                                expectedDigest: item.digest, allowSameName: allowCopy)
                        }
                    }
                    guard self.run == run else { return }
                    // nil: the session ended, or Stop came before the write.
                    let outcome: CookImportResultDto? = result.flatMap { $0 }.flatMap { $0 }
                    if case .created = outcome {
                        summary.problems += prepared.problems
                        summary.problems += item.photoIssues.map { Problem(path: item.displayPath, reason: $0) }
                    }
                    switch outcome {
                    case .created(_, let photos)?:
                        summary.added += 1
                        summary.photos += Int(photos)
                    case .existing?:
                        summary.alreadyThere += 1
                    case .sameName?:
                        summary.skipped += 1
                        summary.problems.append(Problem(
                            path: item.displayPath, reason: "A recipe with this name was added; not imported"))
                    case .changedSincePreview?:
                        summary.skipped += 1
                        summary.problems.append(Problem(
                            path: item.displayPath, reason: "Changed since the preview; not imported"))
                    case nil:
                        // Stopped before the write, or the session ended
                        // (relock, and reset() already ran).
                        guard self.run == run else { return }
                        summary.stopped = true
                    }
                    if summary.stopped { break }
                } catch {
                    guard self.run == run else { return }
                    summary.skipped += 1
                    summary.problems.append(Problem(path: item.displayPath, reason: Self.describeImportError(error)))
                }
            }
            guard let self, self.run == run else { return }
            self.phase = .finished(summary)
            self.library.reloadAll()
        }
    }

    /// Stop after the recipe being written.
    func stop() {
        importCancel?.cancel()
        scanCancel?.cancel()
    }

    /// Close the sheet.
    func close() {
        if isBusy { return }
        reset()
        isPresented = false
    }

    /// Forget everything and release the folder (sheet closed, or relock).
    func reset() {
        run += 1
        scanCancel?.cancel()
        scanCancel = nil
        importCancel?.cancel()
        importCancel = nil
        work?.cancel()
        work = nil
        folder = nil
        access = nil
        includedCopies = []
        isOlderCopy = false
        phase = .idle
    }

    /// Relock: close the sheet and the picker, drop everything.
    func lockDown() {
        reset()
        isPresented = false
        isPicking = false
        pickAfterDismiss = false
        openAfterDismiss = nil
    }

    // MARK: - Reading

    struct Prepared: Sendable {
        let bytes: Data
        let photos: [Data]
        let problems: [Problem]
    }

    /// Largest photo stored as is; bigger ones are downsized (spike 005).
    nonisolated static let maxStoredPhotoBytes = 10 * 1024 * 1024
    /// Photo bytes one recipe carries into its vault change.
    nonisolated static let maxPhotoBytesPerRecipe = 24 * 1024 * 1024
    /// Images larger than this many pixels aren't decoded.
    nonisolated static let maxPixels = 100_000_000

    nonisolated static func read(_ item: Item, from folder: CookFolder) throws -> Prepared {
        let bytes = try folder.readRecipe(path: item.path)
        var photos: [Data] = []
        var problems: [Problem] = []
        var total = 0
        for photo in item.photos {
            let name = (photo.path as NSString).lastPathComponent
            guard let raw = try? folder.readPhoto(path: photo.path) else {
                problems.append(Problem(path: item.displayPath, reason: "Photo \(name) couldn’t be read"))
                continue
            }
            guard let stored = storable(raw) else {
                problems.append(Problem(path: item.displayPath, reason: "Photo \(name) isn’t an image fond can use"))
                continue
            }
            guard total + stored.count <= maxPhotoBytesPerRecipe else {
                problems.append(Problem(path: item.displayPath, reason: "Photo \(name) left out: too many large photos"))
                continue
            }
            total += stored.count
            photos.append(stored)
        }
        return Prepared(bytes: bytes, photos: photos, problems: problems)
    }

    /// The bytes to store for a photo: the original when it's a readable
    /// image within the size limit, else a downsized JPEG made in memory.
    nonisolated static func storable(_ data: Data) -> Data? {
        let options = [kCGImageSourceShouldCache: false] as CFDictionary
        guard let source = CGImageSourceCreateWithData(data as CFData, options),
              CGImageSourceGetType(source) != nil, CGImageSourceGetCount(source) > 0,
              let props = CGImageSourceCopyPropertiesAtIndex(source, 0, options) as? [CFString: Any],
              let width = props[kCGImagePropertyPixelWidth] as? Int,
              let height = props[kCGImagePropertyPixelHeight] as? Int,
              width > 0, height > 0, width.multipliedReportingOverflow(by: height).partialValue <= maxPixels
        else { return nil }
        if data.count <= maxStoredPhotoBytes { return data }
        for edge in [4096, 3072, 2048] {
            if let image = PhotoCodec.image(from: data, maxPixels: edge),
               let jpeg = PhotoCodec.jpeg(image, quality: 0.85),
               jpeg.count <= maxStoredPhotoBytes {
                return jpeg
            }
        }
        return nil
    }

    /// Run `body` under a coordinated read of the folder, so a file provider
    /// (iCloud Drive) settles the folder first. `body` gets the URL the
    /// coordinator grants; `access` keeps the security scope open meanwhile.
    nonisolated static func coordinated<T>(_ access: FolderAccess, _ body: (URL) throws -> T) throws -> T {
        var coordinationError: NSError?
        var result: Result<T, Error>?
        NSFileCoordinator().coordinate(
            readingItemAt: access.url, options: [.withoutChanges], error: &coordinationError
        ) { url in
            result = Result { try withExtendedLifetime(access) { try body(url) } }
        }
        if let coordinationError { throw coordinationError }
        guard let result else { throw CocoaError(.fileReadUnknown) }
        return try result.get()
    }

    // MARK: - Words

    nonisolated static func reason(_ reason: CookFolderSkipReasonDto) -> String {
        switch reason {
        case .notText: "Not a text file"
        case .empty: "Empty file"
        case .tooLarge: "Too long to import"
        case .unreadable: "Couldn’t be read"
        case .notDownloaded: "Not downloaded to this device"
        case .symlink: "A link to another place; links aren’t followed"
        case .duplicate(let of): "Same text as \(of)"
        }
    }

    nonisolated static func photoReason(_ issue: CookFolderPhotoIssueDto) -> String {
        let name = (issue.reference as NSString).lastPathComponent
        switch issue.kind {
        case .remote: return "Photo \(name) is on the web; fond doesn’t download it"
        case .outsideFolder: return "Photo \(name) is outside the folder"
        case .missing: return "Photo \(name) wasn’t found"
        case .notAFile: return "Photo \(name) is a link or folder; links aren’t followed"
        case .tooLarge: return "Photo \(name) is larger than 50 MB"
        case .tooMany: return "Only the first 8 photos are imported"
        }
    }

    nonisolated static func truncation(_ t: CookFolderTruncationDto) -> String {
        switch t {
        case .tooManyRecipes: "Stopped at 5,000 recipes. Import these, then choose a subfolder for the rest."
        case .tooManyEntries: "Stopped after 20,000 files. Choose a smaller folder for the rest."
        case .readBudget: "Stopped after reading 256 MB of recipes. Choose a subfolder for the rest."
        case .tooDeep: "Folders more than 8 levels deep were skipped."
        }
    }

    nonisolated static func describeFolderError(_ error: Error) -> String {
        if let fondError = error as? FondError {
            switch fondError {
            case .Closed: return "fond was locked."
            case .Io: return "This folder couldn’t be read. Check that fond can access it, then try again."
            default: break
            }
        }
        return "This folder couldn’t be read."
    }

    nonisolated static func describeImportError(_ error: Error) -> String {
        if let fondError = error as? FondError {
            switch fondError {
            case .TooLarge: return "Too large to import"
            case .Io, .InvalidArgument: return "Couldn’t be read"
            case .Closed, .Cancelled: return "fond was locked"
            default: break
            }
        }
        return "Couldn’t be imported"
    }
}

/// A folder's security-scoped access, released when the last holder lets go,
/// so a worker still reading keeps it open after the sheet resets.
final class FolderAccess: @unchecked Sendable {
    let url: URL
    private let accessing: Bool

    init(_ url: URL) {
        self.url = url
        accessing = url.startAccessingSecurityScopedResource()
    }

    deinit {
        if accessing { url.stopAccessingSecurityScopedResource() }
    }
}
