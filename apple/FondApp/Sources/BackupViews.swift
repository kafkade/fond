import SwiftUI
import FondKit
import UniformTypeIdentifiers
#if os(macOS)
import AppKit
#endif

/// Backup and export (#184, R-14): an encrypted backup of the whole library,
/// restoring one into a new library, an open (plain-text) export, importing an
/// export into a new library, and importing an older `fond backup` archive.
///
/// Every flow is a native grouped sheet in the folder-import style: facts as
/// `LabeledContent`, a native progress view, and an olive checkmark result.

/// A file or folder the owner picked, for `sheet(item:)`.
struct PickedFile: Identifiable, Equatable {
    let url: URL
    var id: String { url.path }
}

// MARK: - Passphrase rules

enum PassphraseRules {
    static let minimum = 12
    static let maximum = 1024

    /// Characters as fond counts them (Unicode scalars after NFC), matching
    /// the backup format.
    static func length(_ passphrase: String) -> Int {
        passphrase.precomposedStringWithCanonicalMapping.unicodeScalars.count
    }

    static func isAcceptable(_ passphrase: String) -> Bool {
        (minimum...maximum).contains(length(passphrase))
    }

    /// A short hint under the fields; never a colour.
    static func hint(_ passphrase: String) -> String {
        let n = length(passphrase)
        let words = passphrase.split(whereSeparator: { $0.isWhitespace || $0 == "-" }).count
        switch n {
        case 0:
            return "At least \(minimum) characters. A few unrelated words are easy to remember and hard to guess."
        case ..<minimum:
            let left = minimum - n
            return left == 1 ? "1 more character." : "\(left) more characters."
        case (maximum + 1)...:
            return "At most \(maximum) characters."
        default:
            return words >= 4 || n >= 20
                ? "Strong."
                : "Long enough. Another word or two makes it much harder to guess."
        }
    }
}

// MARK: - Words

enum BackupWords {
    static func count(_ n: UInt64, _ singular: String, _ plural: String? = nil) -> String {
        n == 1 ? "1 \(singular)" : "\(n) \(plural ?? singular + "s")"
    }

    static func describe(_ error: Error) -> String {
        if case FondError.Cancelled = error { return "Stopped. Nothing was changed." }
        return VaultController.describe(error)
    }

    static func fileName(_ date: Date = Date()) -> String {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.dateFormat = "yyyy-MM-dd"
        return "fond-backup-\(formatter.string(from: date)).fondbackup"
    }
}

// MARK: - Result header

/// The olive checkmark, a title3 headline, and a secondary line.
private struct ResultHeader: View {
    let systemImage: String
    let title: String
    let detail: String

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Label {
                Text(title).font(.title3.weight(.semibold))
            } icon: {
                Image(systemName: systemImage).foregroundStyle(FondTheme.olive)
            }
            if !detail.isEmpty {
                Text(detail).foregroundStyle(.secondary)
            }
        }
        .padding(.vertical, 6)
        .accessibilityElement(children: .combine)
    }
}

private struct Working: View {
    let title: String
    let detail: String?

    var body: some View {
        VStack(spacing: 12) {
            ProgressView(title)
            if let detail {
                Text(detail)
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
            }
        }
        .frame(maxWidth: 360)
        .padding()
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

private struct SheetFrame: ViewModifier {
    func body(content: Content) -> some View {
        content
            .tint(FondTheme.olive)
            #if os(macOS)
            .frame(minWidth: 480, idealWidth: 520, minHeight: 380, idealHeight: 460)
            #endif
    }
}

private extension View {
    func inlineTitle() -> some View {
        #if os(iOS)
        navigationBarTitleDisplayMode(.inline)
        #else
        self
        #endif
    }
}

// MARK: - Passphrase fields

private struct PassphraseFields: View {
    @Binding var passphrase: String
    @Binding var confirmation: String?
    let footer: String

    var body: some View {
        Section {
            SecureField("Passphrase", text: $passphrase)
                .textContentType(confirmation == nil ? .password : .newPassword)
            if let binding = Binding($confirmation) {
                SecureField("Confirm Passphrase", text: binding)
                    .textContentType(.newPassword)
            }
        } footer: {
            VStack(alignment: .leading, spacing: 6) {
                if confirmation != nil {
                    Text(PassphraseRules.hint(passphrase))
                    if let confirmation, !confirmation.isEmpty, confirmation != passphrase {
                        Text("The passphrases don’t match.")
                    }
                }
                Text(footer)
            }
        }
    }
}

// MARK: - Back up

/// Encrypt the library with a passphrase into the app's private temporary
/// folder (ciphertext only), then let the owner save it with the system's
/// file mover.
struct BackUpSheet: View {
    @EnvironmentObject private var library: LibraryModel
    @Environment(\.dismiss) private var dismiss

    private enum Phase: Equatable {
        case entering
        case writing
        case saving(URL, SnapshotSummaryDto)
        case saved(SnapshotSummaryDto)
        case failed(String)
    }

    @State private var phase = Phase.entering
    @State private var passphrase = ""
    @State private var confirmation: String? = ""
    @State private var cancel = ScanCancel()
    @State private var moving = false

    init() {}

    #if DEBUG
    /// Design captures: the form with a passphrase typed.
    init(previewPassphrase: String) {
        _passphrase = State(initialValue: previewPassphrase)
        _confirmation = State(initialValue: previewPassphrase)
    }
    #endif

    private var ready: Bool {
        PassphraseRules.isAcceptable(passphrase) && confirmation == passphrase
    }

    var body: some View {
        NavigationStack {
            content
                .navigationTitle("Back Up Library")
                .inlineTitle()
                .toolbar { toolbar }
        }
        .modifier(SheetFrame())
        .interactiveDismissDisabled(phase == .writing)
        .fileMover(isPresented: $moving, file: pendingFile) { result in
            guard case .saving(let url, let summary) = phase else { return }
            removeTemporary(url)
            switch result {
            case .success: phase = .saved(summary)
            case .failure(let error):
                let cancelled = (error as? CocoaError)?.code == .userCancelled
                phase = .failed(cancelled ? "The backup wasn’t saved." : error.localizedDescription)
            }
        }
        .onDisappear {
            cancel.cancel()
            passphrase = ""
            confirmation = nil
            if case .saving(let url, _) = phase { removeTemporary(url) }
        }
    }

    private var pendingFile: URL? {
        if case .saving(let url, _) = phase { return url }
        return nil
    }

    @ViewBuilder
    private var content: some View {
        switch phase {
        case .entering:
            Form {
                Section {
                    Text("The backup holds every recipe and its history, photos, notes, cooks, and kitchen lists, encrypted with a passphrase you choose.")
                } footer: {
                    Text("fond can’t recover a lost passphrase. Without it, the backup can’t be opened.")
                }
                PassphraseFields(
                    passphrase: $passphrase,
                    confirmation: $confirmation,
                    footer: "Keep the passphrase somewhere safe, apart from the backup."
                )
            }
            .formStyle(.grouped)
            .onSubmit { if ready { start() } }
        case .writing:
            Working(title: "Encrypting your library…", detail: "This can take a minute for a large library.")
        case .saving:
            Working(title: "Choose where to save the backup…", detail: nil)
        case .saved(let summary):
            Form {
                Section {
                    ResultHeader(
                        systemImage: "checkmark.circle",
                        title: "Backup saved",
                        detail: SummaryText.snapshot(summary)
                    )
                } footer: {
                    Text("Restore it from Settings, or when you set up fond on a new device, with its passphrase.")
                }
            }
            .formStyle(.grouped)
        case .failed(let message):
            ContentUnavailableView {
                Label("No backup was made", systemImage: "exclamationmark.triangle")
            } description: {
                Text(message)
            }
        }
    }

    @ToolbarContentBuilder
    private var toolbar: some ToolbarContent {
        switch phase {
        case .entering:
            ToolbarItem(placement: .cancellationAction) {
                Button("Cancel") { dismiss() }
            }
            ToolbarItem(placement: .confirmationAction) {
                Button("Back Up") { start() }.disabled(!ready)
            }
        case .writing, .saving:
            ToolbarItem(placement: .cancellationAction) {
                Button("Stop") {
                    cancel.cancel()
                    dismiss()
                }
            }
        case .saved, .failed:
            ToolbarItem(placement: .confirmationAction) {
                Button("Done") { dismiss() }
            }
        }
    }

    private func start() {
        guard ready else { return }
        let secret = passphrase
        passphrase = ""
        confirmation = nil
        phase = .writing
        let cancel = ScanCancel()
        self.cancel = cancel
        Task {
            let folder = FileManager.default.temporaryDirectory
                .appendingPathComponent("fond-backup-\(UUID().uuidString)", isDirectory: true)
            let file = folder.appendingPathComponent(BackupWords.fileName())
            do {
                try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
                let summary = try await library.perform { vault, _ in
                    try vault.writeSnapshot(path: file.path, passphrase: secret, cancel: cancel)
                }
                guard let summary else { throw FondError.Cancelled }
                phase = .saving(file, summary)
                moving = true
            } catch {
                try? FileManager.default.removeItem(at: folder)
                phase = .failed(BackupWords.describe(error))
            }
        }
    }

    private func removeTemporary(_ file: URL) {
        try? FileManager.default.removeItem(at: file.deletingLastPathComponent())
    }
}

// MARK: - Summaries

enum SummaryText {
    static func snapshot(_ s: SnapshotSummaryDto) -> String {
        var parts = [BackupWords.count(s.recipes, "recipe")]
        if s.photos > 0 { parts.append(BackupWords.count(s.photos, "photo")) }
        if s.notes > 0 { parts.append(BackupWords.count(s.notes, "note")) }
        if s.cooks > 0 { parts.append(BackupWords.count(s.cooks, "cook")) }
        return parts.joined(separator: " · ")
    }

    static func date(_ seconds: Int64) -> String {
        Date(timeIntervalSince1970: TimeInterval(seconds)).formatted(date: .abbreviated, time: .shortened)
    }
}

// MARK: - Restore and import into a new library

/// Restore a backup, or import a fond export, into a new library, show what
/// it holds, and switch it in after the owner confirms. The current library
/// is kept on the device, set aside.
struct ReplaceLibrarySheet: View {
    enum Source: Equatable {
        case snapshot(URL)
        case export(URL)
    }

    let source: Source
    /// True from onboarding: there's no current library to set aside.
    let fresh: Bool

    @EnvironmentObject private var vault: VaultController
    @Environment(\.dismiss) private var dismiss

    private enum Phase: Equatable {
        case passphrase
        case preparing
        case ready(VaultController.StagedLibrary)
        case failed(String)
    }

    @State private var phase: Phase
    @State private var passphrase = ""
    @State private var noConfirmation: String?
    @State private var confirming = false
    @State private var work: Task<Void, Never>?

    init(source: Source, fresh: Bool) {
        self.source = source
        self.fresh = fresh
        if case .export = source {
            _phase = State(initialValue: .preparing)
        } else {
            _phase = State(initialValue: .passphrase)
        }
    }

    #if DEBUG
    /// Design captures: the summary of a prepared library.
    init(source: Source, fresh: Bool, previewing staged: VaultController.StagedLibrary) {
        self.init(source: source, fresh: fresh)
        _phase = State(initialValue: .ready(staged))
    }
    #endif

    var body: some View {
        NavigationStack {
            content
                .navigationTitle(title)
                .inlineTitle()
                .toolbar { toolbar }
        }
        .modifier(SheetFrame())
        .interactiveDismissDisabled(phase == .preparing)
        .task {
            if case .export = source, work == nil { prepare() }
        }
        .onDisappear {
            passphrase = ""
            work?.cancel()
            if case .ready(let staged) = phase, vault.state != .switching {
                Task { await vault.discardStaged(staged) }
            }
        }
        .confirmationDialog(
            fresh ? "Use this library?" : "Replace your library?",
            isPresented: $confirming,
            titleVisibility: .visible
        ) {
            Button(fresh ? "Use This Library" : "Replace Library") { replace() }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text(fresh
                 ? "fond opens the restored library and asks for Face ID, Touch ID, or your passcode."
                 : "Your current library is moved to a “set-aside” folder on this device and never deleted. fond then opens the restored one.")
        }
    }

    private var title: String {
        switch source {
        case .snapshot: "Restore from Backup"
        case .export: "Import fond Export"
        }
    }

    private var sourceName: String {
        switch source {
        case .snapshot(let url), .export(let url): url.lastPathComponent
        }
    }

    @ViewBuilder
    private var content: some View {
        switch phase {
        case .passphrase:
            Form {
                Section {
                    LabeledContent("Backup", value: sourceName)
                }
                PassphraseFields(
                    passphrase: $passphrase,
                    confirmation: $noConfirmation,
                    footer: "The passphrase you chose when you made this backup."
                )
            }
            .formStyle(.grouped)
            .onSubmit { if !passphrase.isEmpty { prepare() } }
        case .preparing:
            Working(
                title: source.isSnapshot ? "Decrypting and checking the backup…" : "Reading and checking the export…",
                detail: "Your current library isn’t changed."
            )
        case .ready(let staged):
            Form {
                Section {
                    facts(staged.contents)
                } header: {
                    Text(sourceName)
                } footer: {
                    Text(footer(staged.contents))
                }
                Section {
                    Button(fresh ? "Use This Library" : "Replace Library…") { confirming = true }
                        .bold()
                }
            }
            .formStyle(.grouped)
        case .failed(let message):
            ContentUnavailableView {
                Label(source.isSnapshot ? "Couldn’t restore this backup" : "Couldn’t import this export",
                      systemImage: "exclamationmark.triangle")
            } description: {
                Text(message)
            } actions: {
                if source.isSnapshot {
                    Button("Try Again") { phase = .passphrase }
                }
            }
        }
    }

    @ViewBuilder
    private func facts(_ contents: VaultController.StagedLibrary.Contents) -> some View {
        switch contents {
        case .snapshot(let s):
            LabeledContent("Backed Up", value: SummaryText.date(s.created))
            LabeledContent("Recipes") { Text("\(s.recipes)").monospacedDigit() }
            LabeledContent("Versions") { Text("\(s.revisions)").monospacedDigit() }
            LabeledContent("Photos") { Text("\(s.photos)").monospacedDigit() }
            LabeledContent("Notes") { Text("\(s.notes)").monospacedDigit() }
            LabeledContent("Cooks") { Text("\(s.cooks)").monospacedDigit() }
        case .export(let r):
            LabeledContent("Recipes") { Text("\(r.recipes)").monospacedDigit() }
            LabeledContent("Photos") { Text("\(r.photos)").monospacedDigit() }
            LabeledContent("Notes") { Text("\(r.notes)").monospacedDigit() }
            LabeledContent("Cooks") { Text("\(r.cooks)").monospacedDigit() }
        }
    }

    private func footer(_ contents: VaultController.StagedLibrary.Contents) -> String {
        var lines: [String] = []
        if case .export(let r) = contents {
            if r.changedFiles > 0 {
                lines.append(BackupWords.count(r.changedFiles, "recipe file") + " changed after the export; each comes back as a new version.")
            }
            if r.photosMissing > 0 {
                lines.append(BackupWords.count(r.photosMissing, "photo") + " had no image in the export.")
            }
            if r.skippedRows > 0 {
                lines.append(BackupWords.count(r.skippedRows, "entry", "entries") + " belonging to other people weren’t imported.")
            }
        }
        lines.append(fresh
                     ? "Nothing has been switched yet."
                     : "Nothing has been switched yet. Your current library stays on this device, set aside.")
        lines.append("The new library isn’t connected to iCloud sync; you can turn sync on in Settings.")
        return lines.joined(separator: " ")
    }

    @ToolbarContentBuilder
    private var toolbar: some ToolbarContent {
        switch phase {
        case .passphrase:
            ToolbarItem(placement: .cancellationAction) {
                Button("Cancel") { dismiss() }
            }
            ToolbarItem(placement: .confirmationAction) {
                Button("Restore") { prepare() }.disabled(passphrase.isEmpty)
            }
        case .preparing:
            ToolbarItem(placement: .cancellationAction) {
                Button("Stop") {
                    vault.cancelPreparation()
                    dismiss()
                }
            }
        case .ready:
            ToolbarItem(placement: .cancellationAction) {
                Button("Cancel") { dismiss() }
            }
        case .failed:
            ToolbarItem(placement: .confirmationAction) {
                Button("Done") { dismiss() }
            }
        }
    }

    private func prepare() {
        let replacement: VaultController.ReplacementSource
        switch source {
        case .snapshot(let url):
            guard !passphrase.isEmpty else { return }
            replacement = .snapshot(url, passphrase: passphrase)
            passphrase = ""
        case .export(let url):
            replacement = .export(url)
        }
        phase = .preparing
        work = Task {
            do {
                let staged = try await vault.prepareReplacement(from: replacement)
                if Task.isCancelled {
                    await vault.discardStaged(staged)
                    return
                }
                phase = .ready(staged)
            } catch {
                guard !Task.isCancelled else { return }
                phase = .failed(BackupWords.describe(error))
            }
        }
    }

    private func replace() {
        guard case .ready(let staged) = phase else { return }
        Task {
            await vault.replaceLibrary(with: staged)
            dismiss()
        }
    }
}

private extension ReplaceLibrarySheet.Source {
    var isSnapshot: Bool {
        if case .snapshot = self { return true }
        return false
    }
}

// MARK: - Open export

/// Write the open export into a folder the owner chose (after the plain-text
/// warning).
struct ExportSheet: View {
    let parent: URL

    @EnvironmentObject private var library: LibraryModel
    @Environment(\.dismiss) private var dismiss

    private enum Phase: Equatable {
        case writing
        case done(ExportReportDto)
        case failed(String)
    }

    @State private var phase = Phase.writing
    @State private var cancel = ScanCancel()

    var body: some View {
        NavigationStack {
            content
                .navigationTitle("Export Library")
                .inlineTitle()
                .toolbar {
                    if phase == .writing {
                        ToolbarItem(placement: .cancellationAction) {
                            Button("Stop") {
                                cancel.cancel()
                                dismiss()
                            }
                        }
                    } else {
                        ToolbarItem(placement: .confirmationAction) {
                            Button("Done") { dismiss() }
                        }
                    }
                }
        }
        .modifier(SheetFrame())
        .interactiveDismissDisabled(phase == .writing)
        .task { await write() }
        .onDisappear { cancel.cancel() }
    }

    @ViewBuilder
    private var content: some View {
        switch phase {
        case .writing:
            Working(title: "Exporting your library…", detail: "Into “\(parent.lastPathComponent)”.")
        case .done(let report):
            Form {
                Section {
                    ResultHeader(
                        systemImage: "checkmark.circle",
                        title: report.recipes == 1 ? "Exported 1 recipe" : "Exported \(report.recipes) recipes",
                        detail: detail(report)
                    )
                    LabeledContent("Folder", value: URL(fileURLWithPath: report.folder).lastPathComponent)
                    #if os(macOS)
                    Button("Show in Finder") {
                        NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: report.folder)])
                    }
                    #endif
                } footer: {
                    Text("These files aren’t encrypted. Keep them somewhere private, or delete them when you’re done. Import fond Export in Settings brings them back as a new library.")
                }
            }
            .formStyle(.grouped)
        case .failed(let message):
            ContentUnavailableView {
                Label("Couldn’t export", systemImage: "exclamationmark.triangle")
            } description: {
                Text(message)
            }
        }
    }

    private func detail(_ r: ExportReportDto) -> String {
        var parts: [String] = []
        if r.photos > 0 { parts.append(BackupWords.count(r.photos, "photo")) }
        if r.conflictFiles > 0 { parts.append(BackupWords.count(r.conflictFiles, "other version")) }
        var text = parts.joined(separator: " · ")
        if r.photosMissing > 0 {
            text += (text.isEmpty ? "" : ". ")
                + BackupWords.count(r.photosMissing, "photo") + " had no image on this device and was listed without one."
        }
        return text
    }

    private func write() async {
        guard phase == .writing else { return }
        let access = FolderAccess(parent)
        let cancel = self.cancel
        do {
            let report = try await library.perform { vault, _ in
                try withExtendedLifetime(access) {
                    try vault.writeOpenExport(parent: access.url.path, cancel: cancel)
                }
            }
            guard let report else { throw FondError.Cancelled }
            phase = .done(report)
        } catch {
            phase = .failed(BackupWords.describe(error))
        }
    }
}

// MARK: - Older backups

/// Import the recipes (and their photos) from a backup made by the fond
/// command-line tool (`FONDBKP1`). Recipes already in the library are left as
/// they are.
struct LegacyBackupSheet: View {
    let file: URL

    @EnvironmentObject private var library: LibraryModel
    @Environment(\.dismiss) private var dismiss

    private enum Phase: Equatable {
        case checking
        case passphrase
        case importing
        case done(LegacyImportReportDto)
        case failed(String)
    }

    @State private var phase = Phase.checking
    @State private var passphrase = ""
    @State private var noConfirmation: String?
    /// The library this import belongs to; a relock ends it.
    @State private var session: LibrarySession?

    var body: some View {
        NavigationStack {
            content
                .navigationTitle("Import Older Backup")
                .inlineTitle()
                .toolbar { toolbar }
        }
        .modifier(SheetFrame())
        .interactiveDismissDisabled(phase == .importing)
        .task { await check() }
        .onDisappear { passphrase = "" }
    }

    @ViewBuilder
    private var content: some View {
        switch phase {
        case .checking:
            Working(title: "Reading the backup…", detail: nil)
        case .passphrase:
            Form {
                Section {
                    LabeledContent("Backup", value: file.lastPathComponent)
                }
                PassphraseFields(
                    passphrase: $passphrase,
                    confirmation: $noConfirmation,
                    footer: "This backup is encrypted. Enter the passphrase used with fond backup."
                )
            }
            .formStyle(.grouped)
            .onSubmit { open() }
        case .importing:
            Working(title: "Importing recipes…", detail: nil)
        case .done(let report):
            Form {
                Section {
                    ResultHeader(
                        systemImage: "checkmark.circle",
                        title: report.added == 0 ? "Nothing new imported"
                            : report.added == 1 ? "Imported 1 recipe" : "Imported \(report.added) recipes",
                        detail: detail(report)
                    )
                } footer: {
                    Text("Importing the same backup again adds only recipes that aren’t in your library yet.")
                }
            }
            .formStyle(.grouped)
        case .failed(let message):
            ContentUnavailableView {
                Label("Couldn’t import this backup", systemImage: "exclamationmark.triangle")
            } description: {
                Text(message)
            }
        }
    }

    private func detail(_ r: LegacyImportReportDto) -> String {
        var lines: [String] = []
        if r.photos > 0 { lines.append(BackupWords.count(r.photos, "photo") + " came with them.") }
        if r.alreadyThere > 0 {
            lines.append(r.alreadyThere == 1 ? "1 recipe was already in your library."
                         : "\(r.alreadyThere) recipes were already in your library.")
        }
        if r.photosSkipped > 0 {
            lines.append(BackupWords.count(r.photosSkipped, "photo") + " couldn’t be imported (missing, too large, or too many).")
        }
        if r.unreadable > 0 {
            lines.append(BackupWords.count(r.unreadable, "recipe file") + " isn’t text and was left out.")
        }
        if r.overlayFiles > 0 {
            lines.append("Notes, ratings, and other files from the command-line tool aren’t imported (\(r.overlayFiles)).")
        }
        return lines.joined(separator: " ")
    }

    @ToolbarContentBuilder
    private var toolbar: some ToolbarContent {
        switch phase {
        case .passphrase:
            ToolbarItem(placement: .cancellationAction) {
                Button("Cancel") { dismiss() }
            }
            ToolbarItem(placement: .confirmationAction) {
                Button("Import") { open() }.disabled(passphrase.isEmpty)
            }
        case .checking, .importing:
            ToolbarItem(placement: .cancellationAction) {
                Button("Cancel") { dismiss() }.disabled(phase == .importing)
            }
        case .done, .failed:
            ToolbarItem(placement: .confirmationAction) {
                Button("Done") { dismiss() }
            }
        }
    }

    private func check() async {
        guard phase == .checking else { return }
        session = library.currentSession
        let access = FolderAccess(file)
        let kind = await Task.detached {
            Result { try FolderImportModel.coordinated(access) { try legacyBackupKind(path: $0.path) } }
        }.value
        switch kind {
        case .success(.plaintext): await run(nil)
        case .success(.passphrase): phase = .passphrase
        case .success(.keychain):
            phase = .failed("This backup is locked with the fond command-line tool’s keychain key, which this app can’t use. Restore it with the tool, then use Import Cooklang Folder.")
        case .failure(let error): phase = .failed(BackupWords.describe(error))
        }
    }

    private func open() {
        guard !passphrase.isEmpty else { return }
        let secret = passphrase
        passphrase = ""
        Task { await run(secret) }
    }

    private func run(_ secret: String?) async {
        phase = .importing
        let access = FolderAccess(file)
        do {
            let archive = try await Task.detached {
                try FolderImportModel.coordinated(access) {
                    try openLegacyBackup(path: $0.path, passphrase: secret)
                }
            }.value
            // Only into the library the import started in, as one admitted
            // write per call: a relock or a replaced library gets nothing.
            guard let session, library.isLive(session) else { throw FondError.Cancelled }
            let report = try await library.perform(in: session) { vault, session in
                try session.admit { try vault.importLegacyBackup(archive: archive) }
            } ?? nil
            guard let report else { throw FondError.Cancelled }
            library.reloadAll()
            phase = .done(report)
        } catch {
            phase = .failed(BackupWords.describe(error))
        }
    }
}

// MARK: - Settings section

/// Settings ▸ Backup and Export.
struct BackupSection: View {
    @EnvironmentObject private var vault: VaultController
    @EnvironmentObject private var library: LibraryModel

    private enum Sheet: Identifiable {
        case backUp
        case restore(URL)
        case export(URL)
        case importExport(URL)
        case legacy(URL)

        var id: String {
            switch self {
            case .backUp: "backup"
            case .restore(let u): "restore-\(u.path)"
            case .export(let u): "export-\(u.path)"
            case .importExport(let u): "import-\(u.path)"
            case .legacy(let u): "legacy-\(u.path)"
            }
        }
    }

    private enum Picking {
        case backupFile, exportParent, exportFolder, legacyFile
    }

    @State private var sheet: Sheet?
    @State private var picking: Picking?
    @State private var warnPlaintext = false

    var body: some View {
        Section {
            Button {
                sheet = .backUp
            } label: {
                Label("Back Up Library…", systemImage: "lock.doc")
            }
            Button {
                picking = .backupFile
            } label: {
                Label("Restore from Backup…", systemImage: "clock.arrow.circlepath")
            }
            Button {
                warnPlaintext = true
            } label: {
                Label("Export Library…", systemImage: "square.and.arrow.up")
            }
            Button {
                picking = .exportFolder
            } label: {
                Label("Import fond Export…", systemImage: "square.and.arrow.down")
            }
            Button {
                picking = .legacyFile
            } label: {
                Label("Import Older Backup…", systemImage: "archivebox")
            }
        } header: {
            Text("Backup and Export")
        } footer: {
            Text("A backup is encrypted with a passphrase and restores everything, including history. An export is a plain folder of .cook files, photos, and JSON that any app can read. Restoring or importing an export replaces this library; the current one stays on this device, set aside.")
        }
        .alert("Export without encryption?", isPresented: $warnPlaintext) {
            Button("Choose Folder…") { picking = .exportParent }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("The export is a folder of plain .cook files, photos, and JSON. Anyone with these files can read your recipes and notes. For a private copy, use Back Up Library.")
        }
        .fileImporter(
            isPresented: Binding(get: { picking != nil }, set: { if !$0 { picking = nil } }),
            allowedContentTypes: picking == .backupFile || picking == .legacyFile ? [.data] : [.folder]
        ) { result in
            let kind = picking
            picking = nil
            guard case .success(let url) = result, let kind else { return }
            switch kind {
            case .backupFile: sheet = .restore(url)
            case .exportParent: sheet = .export(url)
            case .exportFolder: sheet = .importExport(url)
            case .legacyFile: sheet = .legacy(url)
            }
        }
        .sheet(item: $sheet) { sheet in
            Group {
                switch sheet {
                case .backUp: BackUpSheet()
                case .restore(let url): ReplaceLibrarySheet(source: .snapshot(url), fresh: false)
                case .export(let url): ExportSheet(parent: url)
                case .importExport(let url): ReplaceLibrarySheet(source: .export(url), fresh: false)
                case .legacy(let url): LegacyBackupSheet(file: url)
                }
            }
            .environmentObject(vault)
            .environmentObject(library)
        }
    }
}
