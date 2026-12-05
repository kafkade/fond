import SwiftUI
#if os(macOS)
import AppKit
#else
import UIKit
#endif

/// fond for iPhone and Mac: a SwiftUI app over the Rust core via UniFFI.
///
/// The whole app sits behind the encrypted vault (R-01): nothing opens until
/// the owner unlocks it with Face ID / Touch ID, and relock closes everything.
/// The library is read from the vault (R-03); recipes come in through sample
/// recipes or a Cooklang folder import (#179).
@main
struct FondApp: App {
    @StateObject private var vault = VaultController()
    @StateObject private var library = LibraryModel()
    @StateObject private var session = CookSessionModel()
    #if os(macOS)
    @StateObject private var relock = MacRelockTriggers()
    #endif

    @Environment(\.scenePhase) private var scenePhase

    var body: some Scene {
        WindowGroup(id: "library") {
            #if DEBUG
            if let capture = DesignCapture.fromEnvironment() {
                DesignCaptureRoot(capture: capture)
            } else {
                gated
            }
            #else
            gated
            #endif
        }
        #if os(macOS)
        .defaultSize(width: 1100, height: 720)
        #endif
        #if os(iOS)
        .onChange(of: scenePhase) { _, phase in
            // Cover every window, popovers and sheets included, whenever the
            // app isn't active (app switcher, Control Center), and relock as
            // soon as it leaves the screen.
            PrivacyCover.shared.update(covered: phase != .active)
            if phase == .background { vault.lock() }
        }
        #endif
        .commands {
            CommandGroup(after: .appSettings) {
                Button("Lock fond") { vault.lock() }
                    .keyboardShortcut("l", modifiers: .command)
            }
            // ⌘N is New Recipe; New Window moves to ⌥⌘N.
            CommandGroup(replacing: .newItem) {
                NewRecipeButton()
                NewWindowButton()
            }
            CommandGroup(after: .importExport) {
                Button("Import Cooklang Folder…") { library.folderImport.choose() }
                    .keyboardShortcut("i", modifiers: [.command, .shift])
                    .disabled(vault.state != .unlocked)
            }
        }

        #if os(macOS)
        Settings {
            SettingsView()
                .environmentObject(vault)
                .environmentObject(library)
                .frame(minWidth: 460, minHeight: 360)
        }
        #endif
    }

    private var gated: some View {
        VaultGate {
            LibraryView()
        }
        .environmentObject(vault)
        .environmentObject(library)
        .environmentObject(session)
        .task { start() }
    }

    private func start() {
        // Hosted unit tests launch the app; they must never touch the Keychain.
        guard ProcessInfo.processInfo.environment["XCTestConfigurationFilePath"] == nil else { return }
        guard vault.state == .checking else { return }
        // The plaintext synced-folder mode was removed in #180; forget its
        // bookmark. The folder itself is untouched.
        UserDefaults.standard.removeObject(forKey: "recipesFolderBookmark")
        vault.onUnlock = { [weak vault, weak library] in
            if let open = vault?.vault { library?.attach(open) }
        }
        // Runs before the vault closes, so the library's session ends first.
        vault.onLock = { [weak library, weak session] in
            library?.detach()
            session?.dropScheduleForLock()
        }
        #if os(macOS)
        relock.start { [weak vault] in vault?.lock() }
        #endif
        vault.evaluate()
    }
}

#if os(iOS)
/// A window above everything in each scene (presented sheets and popovers
/// included) that hides the app while it isn't active, so the app switcher and
/// Control Center never show a recipe (N-02).
@MainActor
final class PrivacyCover {
    static let shared = PrivacyCover()
    private var windows: [UIWindow] = []

    func update(covered: Bool) {
        if covered {
            guard windows.isEmpty else { return }
            for case let scene as UIWindowScene in UIApplication.shared.connectedScenes {
                let window = UIWindow(windowScene: scene)
                window.windowLevel = .alert + 1
                window.rootViewController = UIHostingController(rootView: PrivacyCoverView())
                window.isHidden = false
                windows.append(window)
            }
        } else {
            windows.forEach { $0.isHidden = true }
            windows.removeAll()
        }
    }
}

private struct PrivacyCoverView: View {
    var body: some View {
        ZStack {
            Rectangle().fill(.background)
            Image(systemName: "lock.fill")
                .font(.largeTitle)
                .foregroundStyle(.secondary)
        }
        .ignoresSafeArea()
        .accessibilityHidden(true)
    }
}
#endif

#if os(macOS)
/// Relocks the Mac app when the screen locks, the display sleeps, the Mac
/// sleeps, or the user switches away (fast user switching).
@MainActor
final class MacRelockTriggers: ObservableObject {
    private var tokens: [NSObjectProtocol] = []

    func start(_ lock: @escaping @MainActor () -> Void) {
        guard tokens.isEmpty else { return }
        let fire: @Sendable (Notification) -> Void = { _ in
            Task { @MainActor in lock() }
        }
        let workspace = NSWorkspace.shared.notificationCenter
        for name in [
            NSWorkspace.screensDidSleepNotification,
            NSWorkspace.willSleepNotification,
            NSWorkspace.sessionDidResignActiveNotification,
        ] {
            tokens.append(workspace.addObserver(forName: name, object: nil, queue: .main, using: fire))
        }
        tokens.append(DistributedNotificationCenter.default().addObserver(
            forName: Notification.Name("com.apple.screenIsLocked"), object: nil, queue: .main, using: fire))
    }
}
#endif

/// File ▸ New Recipe in the focused library window (none while locked).
private struct NewRecipeButton: View {
    @FocusedValue(\.newRecipeAction) private var newRecipe

    var body: some View {
        Button("New Recipe") { newRecipe?() }
            .keyboardShortcut("n", modifiers: .command)
            .disabled(newRecipe == nil)
    }
}

/// File ▸ New Window, kept on ⌥⌘N now that ⌘N makes a recipe.
private struct NewWindowButton: View {
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        Button("New Window") { openWindow(id: "library") }
            .keyboardShortcut("n", modifiers: [.command, .option])
    }
}
