import FondKit
import SwiftUI
#if os(iOS)
import UIKit
#else
import AppKit
#endif

/// Sync settings, the recovery kit, and what sync protects (#186).

// MARK: - Words

enum SyncCopy {
    /// The onboarding and Settings explanation.
    static let explanation = """
        Sync keeps your library the same on your iPhone and Mac, end-to-end encrypted through your \
        own iCloud. It isn’t in this version of fond yet: if you choose it, sync starts after an \
        update adds it. fond works fully without it.
        """

    /// One-line summary of the threat model for the opt-in step.
    static let protectionSummary = """
        Your library is encrypted before it leaves this device; Apple can't read it. Anyone who \
        takes over your Apple Account and its iCloud Keychain could.
        """

    /// What a state means, in the owner's words.
    static func status(_ state: SyncStateDto) -> (title: String, detail: String?) {
        switch state {
        case .off:
            return ("Off", nil)
        case .checkingAccount, .probing:
            return ("Checking iCloud…", nil)
        case .unavailable(let reason):
            switch reason {
            case .notInThisVersion:
                return ("Not available yet", "iCloud sync isn’t in this version of fond. Your choice is saved; sync starts after an update adds it.")
            case .noAccount:
                return ("Sign in to iCloud", "Sign in to iCloud in Settings to sync. Nothing leaves this device until you do.")
            case .restricted:
                return ("iCloud is restricted", "iCloud is turned off for apps on this device.")
            case .temporarilyUnavailable:
                return ("iCloud isn’t reachable", "fond will try again. Nothing on this device changes.")
            }
        case .creating:
            return ("Creating your synced library", "Save your recovery kit to continue.")
        case .seeding:
            return ("Uploading your library", "fond is uploading your encrypted library to iCloud. Your recovery kit is the way back in.")
        case .awaitingSeed:
            return ("Waiting for your other device", "Another device is still uploading your library. This device joins once it’s done.")
        case .awaitingKey:
            return ("Waiting for the sync key", "It arrives through iCloud Keychain from your other devices, or enter your recovery kit.")
        case .joining:
            return ("Joining your library", "fond downloads your library from iCloud and checks it before showing it. If iCloud is still catching up, Check Again in a little while.")
        case .refused:
            return ("This device has its own library", "Your iCloud library already exists, and fond never merges two libraries. Export or back up this library first.")
        case .wrongKey(let reason):
            switch reason {
            case .kitForAnotherLibrary:
                return ("That kit is for another library", "Nothing was stored. Enter the kit for this library.")
            case .keyDoesNotOpen, .keyUnreadable:
                return ("The sync key doesn’t match", "The key in iCloud Keychain doesn’t open your iCloud library. Nothing was changed.")
            }
        case .libraryMissing:
            return ("Your iCloud library is gone", "It was removed from iCloud, or replaced from another device. Nothing on this device changed. Forget it here to start again.")
        case .paused(let reason):
            switch reason {
            case .accountChanged:
                return ("Paused: another iCloud account", "This library belongs to a different iCloud account. Nothing is uploaded until you sign back in.")
            case .signedOut:
                return ("Paused: signed out of iCloud", "Nothing is uploaded or deleted. Sign back in to continue.")
            case .headerChanged:
                return ("Paused: your iCloud library changed", "It no longer matches what this device joined. Nothing was changed.")
            case .updateRequired:
                return ("Paused: update fond", "Your library was synced by a newer version of fond.")
            case .keyConflict:
                return ("Paused: a different sync key", "iCloud Keychain holds a key for another library. Nothing was overwritten.")
            case .diverged:
                return ("Paused: iCloud doesn’t match this device", "iCloud holds something else where this device’s changes belong. Nothing was overwritten.")
            }
        case .active:
            return ("On", "fond syncs when it opens and each time you come back to it.")
        }
    }
}

// MARK: - Settings section

struct SyncSettingsSection: View {
    @ObservedObject var sync: SyncController
    @EnvironmentObject private var vault: VaultController
    @State private var confirmForget = false
    @State private var confirmAbandon = false

    var body: some View {
        Section {
            Toggle("Sync with iCloud", isOn: Binding(
                get: { vault.syncOptIn == true },
                set: { on in Task { on ? await sync.turnOn() : await sync.turnOff() } }
            ))
            if vault.syncOptIn == true {
                let status = SyncCopy.status(sync.state)
                LabeledContent("Status") {
                    HStack(spacing: 6) {
                        if sync.isWorking { ProgressView().controlSize(.small) }
                        Text(sync.isWorking && sync.state == .active ? "Syncing…" : status.title)
                    }
                }
                if let detail = status.detail {
                    Text(detail)
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
                actions
            }
            if let notice = sync.notice {
                Text(notice)
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            }
            NavigationLink("How Sync Protects Your Library") {
                SyncProtectionView()
            }
        } header: {
            Text("iCloud Sync")
        } footer: {
            Text(SyncCopy.explanation)
        }
        .confirmationDialog("Forget this library?", isPresented: $confirmForget, titleVisibility: .visible) {
            Button("Forget This Library", role: .destructive) { Task { await sync.forget() } }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Sync turns off and this device forgets the iCloud library it knew. Your recipes on this device stay. Turning sync on again starts over.")
        }
        .confirmationDialog("Abandon library creation?", isPresented: $confirmAbandon, titleVisibility: .visible) {
            Button("Abandon Library Creation", role: .destructive) { Task { await sync.abandonCreating() } }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("A library may already exist in iCloud that can’t be finished from here. Starting over will need a new library, not just your recovery kit. Your recipes on this device stay.")
        }
    }

    @ViewBuilder
    private var actions: some View {
        let step = sync.step
        switch sync.state {
        case .unavailable, .paused, .awaitingSeed, .libraryMissing, .awaitingKey, .wrongKey, .joining:
            Button(Self.resumes(sync.state) ? "Resume" : "Check Again") { Task { await sync.checkAgain() } }
                .disabled(sync.isWorking)
        case .active:
            Button("Sync Now") { Task { await sync.checkAgain() } }
                .disabled(sync.isWorking)
        default:
            if sync.notice != nil {
                Button("Check Again") { Task { await sync.checkAgain() } }
            }
        }
        if sync.kitEntry != nil {
            Button("Enter Recovery Kit…") { sync.presentingKitEntry = true }
        }
        if sync.kitPrompt?.confirmation != nil {
            Button("Show Recovery Kit…") { sync.presentingKit = true }
        }
        if step?.hasEnrollment == true, [.seeding, .joining, .awaitingSeed, .active].contains(sync.state) {
            Button("Show Recovery Kit…") { Task { await sync.showKitAgain() } }
        }
        if step?.canStopCreating == true {
            Button("Stop Creating Library") { Task { await sync.stopCreating() } }
        }
        if step?.canAbandonCreating == true, sync.state != .seeding {
            Button("Abandon Library Creation…", role: .destructive) { confirmAbandon = true }
        }
        if step?.hasEnrollment == true, forgettable(sync.state) {
            Button("Forget This Library…", role: .destructive) { confirmForget = true }
        }
    }

    /// Paused by something the owner fixed (signed back in): resume.
    private static func resumes(_ state: SyncStateDto) -> Bool {
        switch state {
        case .paused(.accountChanged), .paused(.signedOut): true
        default: false
        }
    }

    private func forgettable(_ state: SyncStateDto) -> Bool {
        switch state {
        case .libraryMissing, .refused, .wrongKey, .paused(.headerChanged), .paused(.keyConflict), .paused(.diverged): true
        default: false
        }
    }
}

// MARK: - Presenting the kit

/// Shows the kit sheets wherever the library is unlocked.
struct SyncPrompts: ViewModifier {
    @ObservedObject var sync: SyncController

    func body(content: Content) -> some View {
        content
            .sheet(isPresented: $sync.presentingKit, onDismiss: {
                // A kit shown again is forgotten once closed.
                if sync.kitPrompt?.confirmation == nil { sync.dismissKit() }
            }) {
                if let prompt = sync.kitPrompt {
                    RecoveryKitSheet(prompt: prompt, sync: sync)
                }
            }
            .sheet(isPresented: Binding(
                get: { sync.presentingKitEntry && !sync.presentingKit },
                set: { sync.presentingKitEntry = $0 }
            )) {
                if let prompt = sync.kitEntry {
                    EnterKitSheet(prompt: prompt, sync: sync)
                }
            }
    }
}

/// The recovery kit, shown once for a new library (and again on request).
struct RecoveryKitSheet: View {
    let prompt: SyncController.KitPrompt
    @ObservedObject var sync: SyncController
    @Environment(\.dismiss) private var dismiss
    @State private var confirming = false

    private var isNew: Bool { prompt.confirmation != nil }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    KitCode(code: prompt.kit.code)
                } footer: {
                    Text("This kit is the key to your synced library. With it, any device signed in to your iCloud can open your library; without it and without your other devices, nobody can, including fond. Print it or write it down, and keep it somewhere safe and offline.")
                }
                Section {
                    LabeledContent("Library", value: String(prompt.kit.libraryId.prefix(8)))
                    LabeledContent("Version", value: "\(prompt.kit.generation)")
                    if let ms = prompt.kit.createdMs {
                        LabeledContent("Created", value: Date(timeIntervalSince1970: TimeInterval(ms) / 1000)
                            .formatted(date: .abbreviated, time: .omitted))
                    }
                }
                Section {
                    Button("Print…") { KitPrinter.print(prompt.kit) }
                }
            }
            .formStyle(.grouped)
            .navigationTitle("Recovery Kit")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                if isNew {
                    ToolbarItem(placement: .cancellationAction) {
                        Button("Not Now") { sync.presentingKit = false }
                    }
                    ToolbarItem(placement: .confirmationAction) {
                        Button("I Saved It") { confirming = true }
                    }
                } else {
                    ToolbarItem(placement: .confirmationAction) {
                        Button("Done") { dismiss() }
                    }
                }
            }
            .alert("Is your recovery kit saved?", isPresented: $confirming) {
                Button("Yes, It’s Saved") { Task { await sync.confirmKit(prompt) } }
                Button("Not Yet", role: .cancel) {}
            } message: {
                Text("fond won’t show it again until you ask, after confirming it’s you.")
            }
        }
        .tint(FondTheme.olive)
        #if os(macOS)
        .frame(minWidth: 480, minHeight: 460)
        #endif
    }
}

/// The kit in 18 groups, legible at arm's length.
private struct KitCode: View {
    let code: String

    var body: some View {
        let groups = code.split(separator: "-").map(String.init)
        VStack(alignment: .leading, spacing: 6) {
            Text(groups.first ?? "")
                .font(.footnote.weight(.semibold))
                .foregroundStyle(.secondary)
            LazyVGrid(columns: Array(repeating: GridItem(.flexible(), alignment: .leading), count: 3), spacing: 8) {
                ForEach(Array(groups.dropFirst().enumerated()), id: \.offset) { _, group in
                    Text(group).font(.title3.monospaced())
                }
            }
        }
        .padding(.vertical, 6)
        .textSelection(.disabled)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Recovery kit")
        .accessibilityValue(groups.joined(separator: ", "))
    }
}

/// Type the recovery kit.
struct EnterKitSheet: View {
    let prompt: SyncController.KitEntryPrompt
    @ObservedObject var sync: SyncController
    @Environment(\.dismiss) private var dismiss
    @State private var code = ""

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField("FK1-XXXXX-XXXXX-…", text: $code, axis: .vertical)
                        .font(.body.monospaced())
                        .autocorrectionDisabled()
                        #if os(iOS)
                        .textInputAutocapitalization(.characters)
                        #endif
                        .lineLimit(3...6)
                } footer: {
                    VStack(alignment: .leading, spacing: 6) {
                        if let problem = prompt.problem {
                            Text(problem)
                        }
                        Text("Type the kit as printed; spaces, dashes, and lowercase are fine. It’s checked against your iCloud library before it’s saved.")
                    }
                }
            }
            .formStyle(.grouped)
            .navigationTitle("Recovery Kit")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Continue") {
                        let typed = code
                        code = ""
                        Task { await sync.enterKit(prompt, code: typed) }
                    }
                    .disabled(code.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }
        }
        .tint(FondTheme.olive)
        .onDisappear { code = "" }
        #if os(macOS)
        .frame(minWidth: 460, minHeight: 280)
        #endif
    }
}

// MARK: - Printing (in memory; no file)

enum KitPrinter {
    /// Relock: close any print panel and drop the kit it holds.
    @MainActor
    static func reset() {
        #if os(iOS)
        let controller = UIPrintInteractionController.shared
        controller.dismiss(animated: false)
        controller.printingItem = nil
        #endif
    }

    @MainActor
    static func print(_ kit: SyncKitDto) {
        let page = PrintedKit(kit: kit)
        #if os(iOS)
        let renderer = ImageRenderer(content: page.frame(width: 540).padding(36))
        renderer.scale = 2
        guard let image = renderer.uiImage else { return }
        let controller = UIPrintInteractionController.shared
        let info = UIPrintInfo.printInfo()
        info.outputType = .grayscale
        info.jobName = "fond recovery kit"
        controller.printInfo = info
        controller.printingItem = image
        // The shared controller would otherwise keep the kit's image.
        controller.present(animated: true) { controller, _, _ in
            controller.printingItem = nil
        }
        #else
        let view = NSHostingView(rootView: page.frame(width: 540).padding(36))
        view.frame = NSRect(x: 0, y: 0, width: 612, height: 792)
        let operation = NSPrintOperation(view: view)
        operation.jobTitle = "fond recovery kit"
        operation.run()
        #endif
    }
}

private struct PrintedKit: View {
    let kit: SyncKitDto

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("fond recovery kit").font(.title2.bold())
            Text(kit.code).font(.title3.monospaced())
            Text("Library \(kit.libraryId) · version \(kit.generation)" + (kit.createdMs.map {
                " · created " + Date(timeIntervalSince1970: TimeInterval($0) / 1000).formatted(date: .long, time: .omitted)
            } ?? ""))
            .font(.footnote)
            Text("Anyone with this kit and access to your iCloud account can read your synced library. Keep it offline and private.")
                .font(.footnote)
        }
        .foregroundStyle(.black)
        .background(.white)
    }
}

// MARK: - Threat model

/// What sync protects, and what it can't (ADR-025 §10, OD-3).
struct SyncProtectionView: View {
    var body: some View {
        Form {
            Section {
                Text("Before anything leaves this device, fond encrypts it with a key only your devices have. iCloud stores only ciphertext and coded record names: Apple can’t read your recipes, photos, or notes, and can’t change them without fond noticing.")
            }
            Section("Who could read your synced library") {
                Bullet("Someone who takes over your Apple Account and can recover its iCloud Keychain, or add a trusted device to it, could get the sync key, read your whole synced library including its history, and add changes. They still couldn’t unlock the library on any of your devices: each one is protected by its own key, Face ID, Touch ID, or passcode.")
                Bullet("Anyone with your recovery kit and access to your iCloud account could do the same. Keep the kit offline.")
                Bullet("A device that was once part of your library keeps what it already downloaded. If you lose a device or suspect your account was taken over, remove the device from your Apple Account and start a new synced library.")
            }
            Section("What iCloud can still see") {
                Bullet("That you use fond, how many records your library has and roughly how large they are, and when they change. Not what they are.")
                Bullet("iCloud can delete or hold back records. fond notices missing history it already knew about and pauses rather than losing anything.")
            }
            Section("On this device") {
                Bullet("The sync key lives in iCloud Keychain, readable after this device’s first unlock; fond uses it only while your library is unlocked. Your library’s own key never leaves this device and never comes from the sync key.")
                Bullet("fond’s encryption doesn’t depend on Advanced Data Protection; turning it on in iCloud adds protection for your Apple Account’s other data.")
            }
        }
        .formStyle(.grouped)
        .navigationTitle("How Sync Protects Your Library")
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
    }
}

private struct Bullet: View {
    let text: String
    init(_ text: String) { self.text = text }

    var body: some View {
        Text(text).fixedSize(horizontal: false, vertical: true)
    }
}
