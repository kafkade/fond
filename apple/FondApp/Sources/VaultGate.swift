import SwiftUI
import UniformTypeIdentifiers

/// Everything the app shows before the vault is open (R-01): first-run
/// onboarding, the lock screen, the sync choice, and the screens for a vault
/// this device can't open. Nothing here reads recipe data.
struct VaultGate<Content: View>: View {
    @EnvironmentObject private var vault: VaultController
    @ViewBuilder var content: () -> Content

    var body: some View {
        switch vault.state {
        case .checking:
            ProgressView()
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        case .onboarding, .creating:
            OnboardingView()
        case .locked, .unlocking:
            LockView()
        case .unlocked:
            if vault.needsSyncChoice {
                SyncChoiceView()
            } else {
                content()
            }
        case .cannotOpen(let reason):
            CannotOpenView(reason: reason)
        case .unavailable(let message):
            GateMessage(
                title: "fond can’t open its library",
                systemImage: "exclamationmark.lock",
                message: message
            )
        case .switching:
            GateLayout {
                ProgressView()
                    .controlSize(.large)
                Text("Switching libraries…")
                    .font(.title2.bold())
                Text("Your previous library is kept on this device, set aside.")
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
            }
        }
    }
}

// MARK: - Onboarding

private struct OnboardingView: View {
    @EnvironmentObject private var vault: VaultController
    @State private var pickingBackup = false
    @State private var restoring: PickedFile?

    var body: some View {
        GateLayout {
            Image(systemName: "lock.shield")
                .font(.system(size: 56))
                .foregroundStyle(.tint)
                .accessibilityHidden(true)
            Text("Welcome to fond")
                .font(.largeTitle.bold())
            VStack(alignment: .leading, spacing: 12) {
                Point(systemImage: "lock.fill",
                      text: "Your recipes, photos, and notes are kept in an encrypted library on this device.")
                Point(systemImage: "faceid",
                      text: "Face ID or Touch ID unlocks it, with your device passcode as a fallback.")
                Point(systemImage: "wifi.slash",
                      text: "No account or internet connection is needed.")
            }
            .frame(maxWidth: 420, alignment: .leading)

            if let notice = vault.notice {
                NoticeText(notice)
            }

            Button {
                Task { await vault.createVault() }
            } label: {
                if vault.state == .creating {
                    ProgressView()
                } else {
                    Text("Create My Library").frame(minWidth: 200)
                }
            }
            .buttonStyle(.borderedProminent)
            .controlSize(.large)
            .disabled(vault.state == .creating)

            VStack(spacing: 6) {
                Button("Restore from a Backup…") { pickingBackup = true }
                    .controlSize(.large)
                    .disabled(vault.state == .creating)
                Text("Your library’s key never leaves the device that made it, so a new device starts from an encrypted backup.")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
                    .frame(maxWidth: 420)
            }
        }
        .fileImporter(isPresented: $pickingBackup, allowedContentTypes: [.data]) { result in
            if case .success(let url) = result { restoring = PickedFile(url: url) }
        }
        .sheet(item: $restoring) { picked in
            ReplaceLibrarySheet(source: .snapshot(picked.url), fresh: true)
                .environmentObject(vault)
        }
    }
}

private struct Point: View {
    let systemImage: String
    let text: String

    var body: some View {
        Label {
            Text(text).fixedSize(horizontal: false, vertical: true)
        } icon: {
            Image(systemName: systemImage).foregroundStyle(.tint)
        }
    }
}

// MARK: - Sync choice

/// Onboarding's sync step (OD-4): optional, and recorded only on this device.
struct SyncChoiceView: View {
    @EnvironmentObject private var vault: VaultController
    @EnvironmentObject private var sync: SyncController
    @State private var showingProtection = false

    var body: some View {
        GateLayout {
            Image(systemName: "icloud.and.arrow.up")
                .font(.system(size: 56))
                .foregroundStyle(.tint)
                .accessibilityHidden(true)
            Text("Sync with iCloud?")
                .font(.largeTitle.bold())
            Text(SyncCopy.explanation)
                .frame(maxWidth: 440)
                .multilineTextAlignment(.center)
            VStack(spacing: 4) {
                Text(SyncCopy.protectionSummary)
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
                Button("How Sync Protects Your Library") { showingProtection = true }
                    .font(.footnote)
            }
            .frame(maxWidth: 440)
            if let notice = vault.notice {
                NoticeText(notice)
            }
            VStack(spacing: 10) {
                Button {
                    Task { await sync.turnOn() }
                } label: {
                    Text("Sync When Available").frame(minWidth: 220)
                }
                .buttonStyle(.borderedProminent)
                .controlSize(.large)
                Button("Keep This Device Only") {
                    Task { await sync.turnOff() }
                }
                .controlSize(.large)
            }
            Text("You can change this anytime in Settings.")
                .font(.footnote)
                .foregroundStyle(.secondary)
        }
        .sheet(isPresented: $showingProtection) {
            NavigationStack {
                SyncProtectionView()
                    .toolbar {
                        ToolbarItem(placement: .confirmationAction) {
                            Button("Done") { showingProtection = false }
                        }
                    }
            }
            .tint(FondTheme.olive)
            #if os(macOS)
            .frame(minWidth: 480, minHeight: 520)
            #endif
        }
    }
}

// MARK: - Lock

struct LockView: View {
    @EnvironmentObject private var vault: VaultController
    @EnvironmentObject private var session: CookSessionModel
    @Environment(\.scenePhase) private var scenePhase
    @State private var wasInBackground = false

    var body: some View {
        GateLayout {
            Image(systemName: "lock.fill")
                .font(.system(size: 56))
                .foregroundStyle(.tint)
                .accessibilityHidden(true)
            Text("fond is locked")
                .font(.title.bold())
            if let notice = vault.notice {
                NoticeText(notice)
            }
            Button {
                Task { await vault.unlock() }
            } label: {
                if vault.state == .unlocking {
                    ProgressView()
                } else {
                    Text("Unlock").frame(minWidth: 160)
                }
            }
            .buttonStyle(.borderedProminent)
            .controlSize(.large)
            .disabled(vault.state == .unlocking)

            // Running timers stay reachable while locked, without any
            // recipe text: the label the owner typed, or "Timer 2" (R-06).
            if session.timers.hasTimers {
                VStack(alignment: .leading, spacing: 4) {
                    Text("Timers")
                        .font(.headline)
                        .accessibilityAddTraits(.isHeader)
                    TimerTray(model: session.timers, alerts: session.alerts)
                }
                .frame(maxWidth: 420, alignment: .leading)
                .padding(.top, 24)
                .tint(FondTheme.olive)
            }
        }
        // Prompt by itself only at launch and when the app comes back from the
        // background, never right after a relock (the Mac's screen may be
        // locked) and never again after a cancelled prompt.
        .task {
            if scenePhase == .background {
                wasInBackground = true
            } else if scenePhase == .active, vault.takeLaunchPrompt() {
                await vault.unlock()
            }
        }
        .onChange(of: scenePhase) { _, phase in
            if phase == .background {
                wasInBackground = true
            } else if phase == .active, wasInBackground {
                wasInBackground = false
                Task { await vault.unlock() }
            }
        }
    }
}

// MARK: - Can't open

private struct CannotOpenView: View {
    @EnvironmentObject private var vault: VaultController
    let reason: VaultController.CannotOpen
    @State private var confirmSetAside = false

    var body: some View {
        GateLayout {
            Image(systemName: "lock.trianglebadge.exclamationmark")
                .font(.system(size: 56))
                .foregroundStyle(.orange)
                .accessibilityHidden(true)
            Text(title)
                .font(.title.bold())
                .multilineTextAlignment(.center)
            Text(message)
                .frame(maxWidth: 440)
                .multilineTextAlignment(.center)
            if let notice = vault.notice {
                NoticeText(notice)
            }
            if reason.canSetAside {
                Button("Set Aside and Start a New Library") {
                    confirmSetAside = true
                }
                .controlSize(.large)
            }
        }
        .confirmationDialog(
            "Set this library aside?",
            isPresented: $confirmSetAside,
            titleVisibility: .visible
        ) {
            Button("Set Aside and Start New") { vault.setAsideAndStartNew() }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("The encrypted library is moved to a “set-aside” folder inside the app and never deleted. A new, empty library is created.")
        }
    }

    private var title: String {
        switch reason {
        case .keyMissing, .wrongKey: return "This library can’t be unlocked on this device"
        case .notAVault: return "This isn’t a fond library"
        case .newerFormat: return "Update fond to open this library"
        }
    }

    private var message: String {
        switch reason {
        case .keyMissing:
            return "Its key stays on the device that created it and isn’t included in device backups, so a restored or new device can’t open it. Set it aside to start a new library or restore an encrypted fond backup."
        case .wrongKey:
            return "The key stored on this device doesn’t open the library. Nothing has been changed. You can recover from iCloud sync or an encrypted backup, or start a new library."
        case .notAVault:
            return "The library file isn’t one fond can open. Nothing has been changed."
        case .newerFormat:
            return "It was written by a newer version of fond. Nothing has been changed."
        }
    }
}

// MARK: - Shared layout

private struct GateMessage: View {
    let title: String
    let systemImage: String
    let message: String

    var body: some View {
        GateLayout {
            Image(systemName: systemImage)
                .font(.system(size: 56))
                .foregroundStyle(.orange)
                .accessibilityHidden(true)
            Text(title).font(.title.bold())
            Text(message)
                .frame(maxWidth: 440)
                .multilineTextAlignment(.center)
        }
    }
}

private struct NoticeText: View {
    let text: String
    init(_ text: String) { self.text = text }

    var body: some View {
        Label(text, systemImage: "exclamationmark.circle")
            .foregroundStyle(.orange)
            .frame(maxWidth: 440)
            .multilineTextAlignment(.center)
    }
}

private struct GateLayout<Content: View>: View {
    @ViewBuilder var content: () -> Content

    var body: some View {
        ScrollView {
            VStack(spacing: 24) {
                content()
            }
            .padding(32)
            .frame(maxWidth: .infinity)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .scrollBounceBehavior(.basedOnSize)
    }
}
