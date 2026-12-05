import SwiftUI

/// App settings: locking and the iCloud sync choice. Shows nothing and changes
/// nothing while fond is locked (the Mac's Settings window is reachable then).
struct SettingsView: View {
    @EnvironmentObject private var vault: VaultController
    @EnvironmentObject private var library: LibraryModel
    @Environment(\.dismiss) private var dismiss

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
        } header: {
            Text("Library")
        } footer: {
            Text("Copies the .cook files and their photos from a folder, such as your fond folder, into your encrypted library. The folder isn’t changed.")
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
