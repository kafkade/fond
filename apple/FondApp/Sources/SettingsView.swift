import SwiftUI

/// App settings: locking and the iCloud sync choice. Shows nothing and changes
/// nothing while fond is locked (the Mac's Settings window is reachable then).
struct SettingsView: View {
    @EnvironmentObject private var vault: VaultController
    @EnvironmentObject private var library: LibraryModel
    @Environment(\.dismiss) private var dismiss
    @AppStorage(PhotoLocation.policyKey) private var locationPolicy = PhotoLocation.Policy.ask.rawValue
    @State private var policyNotice: String?

    var body: some View {
        if vault.state == .unlocked {
            settings
        } else {
            ContentUnavailableView(
                "fond is locked",
                systemImage: "lock.fill",
                description: Text("Unlock fond to change its settings.")
            )
        }
    }

    private var settings: some View {
        NavigationStack {
            Form {
                librarySection
                BackupSection()
                photosSection
                securitySection
                iCloudSyncSection
                if let notice = vault.notice {
                    Section {
                        Label(notice, systemImage: "exclamationmark.triangle")
                            .foregroundStyle(.orange)
                    }
                }
            }
            .formStyle(.grouped)
            .navigationTitle("Settings")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { dismiss() }
                }
            }
            #endif
        }
    }

    private var librarySection: some View {
        Section {
            Button {
                #if os(iOS)
                // The picker opens once this sheet is gone.
                library.folderImport.chooseAfterDismiss()
                dismiss()
                #else
                dismiss()
                library.folderImport.choose()
                #endif
            } label: {
                Label("Import Cooklang Folder…", systemImage: "folder.badge.plus")
            }
            NavigationLink {
                RecentlyDeletedView()
                    .environmentObject(library)
            } label: {
                Label("Recently Deleted", systemImage: "trash")
            }
        } header: {
            Text("Library")
        } footer: {
            Text("Copies the .cook files and their photos from a folder, such as your fond folder, into your encrypted library. The folder isn’t changed.")
        }
    }

    private var photosSection: some View {
        Section {
            Picker("Location in New Photos", selection: Binding(
                get: { locationPolicy },
                set: { new in
                    let old = locationPolicy
                    locationPolicy = new
                    policyNotice = Self.notice(from: old, to: new)
                }
            )) {
                Text("Ask Each Time").tag(PhotoLocation.Policy.ask.rawValue)
                Text("Remove Location").tag(PhotoLocation.Policy.remove.rawValue)
                Text("Keep Location").tag(PhotoLocation.Policy.keep.rawValue)
            }
        } header: {
            Text("Photos")
        } footer: {
            Text("Applies to photos you add from now on. Removing clears the GPS location and place names saved in a photo. A photo that keeps its location shows a location marker, which you can tap to remove it.")
        }
        .alert(
            "Location in New Photos",
            isPresented: Binding(get: { policyNotice != nil }, set: { if !$0 { policyNotice = nil } })
        ) {
            Button("OK", role: .cancel) {}
        } message: {
            Text(policyNotice ?? "")
        }
    }

    /// What changing the setting means for photos already in the library.
    static func notice(from old: String, to new: String) -> String? {
        guard old != new else { return nil }
        switch PhotoLocation.Policy(rawValue: new) {
        case .keep?, .ask?:
            return old == PhotoLocation.Policy.remove.rawValue
                ? "Photos whose location was already removed don’t get it back. New photos keep theirs\(new == PhotoLocation.Policy.ask.rawValue ? " if you choose to" : "") and show a location marker."
                : nil
        case .remove?:
            return "Photos you already added keep their location. Each shows a location marker; tap it to remove the location from that photo."
        case nil:
            return nil
        }
    }

    private var securitySection: some View {
        Section {
            Button {
                dismiss()
                vault.lock()
            } label: {
                Label("Lock fond", systemImage: "lock.fill")
            }
        } header: {
            Text("Security")
        } footer: {
            Text("Your library is encrypted on this device and unlocks with Face ID, Touch ID, or your device passcode. fond locks itself when it leaves the screen (iPhone) or when your Mac locks or sleeps; ⌘L locks it right away.")
        }
    }

    private var iCloudSyncSection: some View {
        Section {
            Toggle(
                "Sync When Available",
                isOn: Binding(
                    get: { vault.syncOptIn == true },
                    set: { vault.setSyncOptIn($0) }
                )
            )
        } header: {
            Text("iCloud Sync")
        } footer: {
            Text(SyncCopy.explanation)
        }
    }
}
