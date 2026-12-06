import FondKit
import Foundation
import SwiftUI

/// The unencrypted library an earlier fond kept inside the app,
/// `Application Support/fond` (`.cook` files, photos, and a plain index).
/// No authored content may stay readable in the container (N-02, #185), so
/// the owner is asked to import it into the encrypted library and then
/// delete it. fond never deletes it on its own.
@MainActor
final class OlderCopyModel: ObservableObject {
    /// What deleting would lose.
    enum Check: Equatable {
        case idle
        case checking
        /// `missing` of `total` recipes in it aren't in the library.
        case ready(missing: Int, total: Int)
        case failed(String)
    }

    @Published private(set) var exists = false
    @Published private(set) var check = Check.idle
    /// The once-per-launch notice is up.
    @Published var showNotice = false

    let location: URL
    private unowned let library: LibraryModel
    private var noticed = false
    private var checkRun = 0

    init(library: LibraryModel, location: URL = OlderCopyModel.defaultLocation()) {
        self.library = library
        self.location = location
    }

    /// `<Application Support>/fond`.
    nonisolated static func defaultLocation() -> URL {
        FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("fond", isDirectory: true)
    }

    /// Look again (after unlock, import, or delete). Raises the notice once
    /// per launch while the copy is there.
    func refresh() {
        exists = FileManager.default.fileExists(atPath: location.path)
        if exists, !noticed, library.currentSession != nil {
            noticed = true
            showNotice = true
        }
    }

    /// Relock: forget what was checked.
    func lockDown() {
        checkRun += 1
        check = .idle
        showNotice = false
    }

    /// Preview it in the folder import sheet.
    func importCopy() {
        library.folderImport.open(location, olderCopy: true)
    }

    /// From Settings on iPhone: preview it once the sheet is gone.
    func importAfterDismiss() {
        library.folderImport.openAfterSheetDismiss(location, olderCopy: true)
    }

    /// Count the recipes in it that aren't in the library yet, so deleting
    /// says what would be lost.
    func checkBeforeDelete() async {
        guard let session = library.currentSession, exists else { return }
        checkRun += 1
        let run = checkRun
        check = .checking
        let location = location
        do {
            let scan = try await VaultController.blocking { () throws -> CookFolderScanDto in
                try CookFolder.open(path: location.path).scan(cancel: ScanCancel())
            }
            let probes = scan.recipes.map {
                CookFileProbeDto(digest: $0.digest, slug: $0.slug, textJsonLen: $0.textJsonLen)
            }
            let statuses = try await library.perform(in: session) { vault, _ in
                try vault.classifyCookFiles(probes: probes)
            }
            guard run == checkRun, let statuses else { return }
            let plan = FolderImportModel.plan(folderName: "fond", scan: scan, statuses: statuses)
            check = .ready(missing: plan.new.count + plan.sameName.count, total: plan.items.count)
        } catch {
            guard run == checkRun else { return }
            check = .failed(FolderImportModel.describeFolderError(error))
        }
    }

    /// Delete it: its recipes, photos, and plain index.
    func delete() throws {
        checkRun += 1
        check = .idle
        if FileManager.default.fileExists(atPath: location.path) {
            try FileManager.default.removeItem(at: location)
        }
        exists = false
    }
}

// MARK: - Views

/// The once-per-launch notice over the library.
struct OlderCopyNotice: ViewModifier {
    @ObservedObject var model: OlderCopyModel

    func body(content: Content) -> some View {
        content.alert("An older copy isn’t encrypted", isPresented: $model.showNotice) {
            Button("Import…") { model.importCopy() }
            Button("Not Now", role: .cancel) {}
        } message: {
            Text("An earlier version of fond kept your recipes on this device without encryption. Import them into your encrypted library, then delete the older copy in Settings ▸ Library.")
        }
    }
}

/// Settings ▸ Library's footer.
struct OlderCopyFooter: View {
    @ObservedObject var model: OlderCopyModel

    var body: some View {
        Text(model.exists
             ? "Copies the .cook files and their photos from a folder, such as your fond folder, into your encrypted library. The folder isn’t changed. An earlier version of fond left an unencrypted copy of your recipes on this device: import it, then delete it."
             : "Copies the .cook files and their photos from a folder, such as your fond folder, into your encrypted library. The folder isn’t changed.")
    }
}

/// Settings ▸ Library rows while the older copy is on the device.
struct OlderCopyRows: View {
    @ObservedObject var model: OlderCopyModel
    /// Closes Settings first (iPhone).
    let dismissSettings: () -> Void
    @State private var confirming = false
    @State private var failure: String?

    var body: some View {
        if model.exists {
            Button {
                #if os(iOS)
                model.importAfterDismiss()
                dismissSettings()
                #else
                dismissSettings()
                model.importCopy()
                #endif
            } label: {
                Label("Import Older Copy…", systemImage: "tray.and.arrow.down")
            }
            Button(role: .destructive) {
                confirming = true
                Task { await model.checkBeforeDelete() }
            } label: {
                Label("Delete Older Copy…", systemImage: "trash")
            }
            .confirmationDialog(
                "Delete the older copy?",
                isPresented: $confirming,
                titleVisibility: .visible
            ) {
                Button("Delete Older Copy", role: .destructive) {
                    do { try model.delete() } catch { failure = error.localizedDescription }
                }
                .disabled(model.check == .checking)
                Button("Cancel", role: .cancel) {}
            } message: {
                Text(message)
            }
            .alert(
                "Couldn’t delete the older copy",
                isPresented: Binding(get: { failure != nil }, set: { if !$0 { failure = nil } })
            ) {
                Button("OK", role: .cancel) {}
            } message: {
                Text(failure ?? "")
            }
        }
    }

    private var message: String {
        let tail = "Its unencrypted recipes, photos, and index are removed from this device. This can’t be undone."
        switch model.check {
        case .idle, .checking:
            return "Checking which of its recipes are in your library… \(tail)"
        case .ready(0, let total):
            return total == 1
                ? "Its recipe is in your encrypted library. \(tail)"
                : "All \(total) of its recipes are in your encrypted library. \(tail)"
        case .ready(let missing, _):
            return (missing == 1
                ? "1 of its recipes isn’t in your encrypted library yet. Import it first, or it will be lost. "
                : "\(missing) of its recipes aren’t in your encrypted library yet. Import them first, or they will be lost. ")
                + tail
        case .failed(let reason):
            return "fond couldn’t check it (\(reason)). \(tail)"
        }
    }
}
