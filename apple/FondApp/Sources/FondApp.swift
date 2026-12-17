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
    @StateObject private var sync = FondApp.makeSync()
    @StateObject private var session = CookSessionModel(alerts: FondApp.makeAlerts())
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
        // Saved window state can hold a window's title (a recipe's) in
        // plain text; nothing about open windows is saved (N-02).
        .restorationBehavior(.disabled)
        #endif
        .onChange(of: scenePhase) { _, phase in
            if phase == .active {
                // Notification settings changed in Settings, then timers that
                // ran out while fond was away, locked or not.
                session.alerts.refresh { [weak session] in session?.timers.reconcile() }
                // A sync key may have arrived through iCloud Keychain.
                if vault.state == .unlocked { Task { await sync.checkAgain() } }
            }
            #if os(iOS)
            // Relock as soon as the app leaves the screen. Each scene covers
            // itself while inactive (`PrivacyCovered`).
            if phase == .background { vault.lock() }
            #endif
        }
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
            #if os(macOS)
            CommandGroup(after: .windowArrangement) {
                ReturnToCookingButton()
                    .environmentObject(session)
                    .disabled(vault.state != .unlocked)
            }
            #endif
            CommandGroup(after: .importExport) {
                Button("Import Cooklang Folder…") { library.folderImport.choose() }
                    .keyboardShortcut("i", modifiers: [.command, .shift])
                    .disabled(vault.state != .unlocked)
            }
        }

        #if os(macOS)
        // Cook mode's own window (#182). Its title stays "Cooking" so the
        // Window menu and Mission Control never show a recipe.
        Window("Cooking", id: "cook") {
            VaultGate {
                CookModeView()
            }
            .modifier(CookWindowLifecycle())
            .environmentObject(vault)
            .environmentObject(library)
            .environmentObject(session)
            .environmentObject(sync)
        }
        .defaultSize(width: 980, height: 680)
        .restorationBehavior(.disabled)

        Settings {
            SettingsView()
                .environmentObject(vault)
                .environmentObject(library)
                .environmentObject(sync)
                .modifier(SyncPrompts(sync: sync))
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
        .environmentObject(sync)
        .modifier(SyncPrompts(sync: sync))
        #if os(iOS)
        .modifier(PrivacyCovered())
        #endif
        .task { start() }
    }

    /// Files nothing should keep (N-02): saved window state from builds
    /// that allowed it, and backup files a quit left in the temporary
    /// folder before they were saved (ciphertext, but not ours to keep).
    nonisolated static func removeLeftovers(
        library: URL = FileManager.default.urls(for: .libraryDirectory, in: .userDomainMask)[0],
        temporary: URL = FileManager.default.temporaryDirectory
    ) {
        let fm = FileManager.default
        if let bundle = Bundle.main.bundleIdentifier {
            try? fm.removeItem(at: library.appendingPathComponent(
                "Saved Application State/\(bundle).savedState", isDirectory: true))
        }
        let leftovers = (try? fm.contentsOfDirectory(at: temporary, includingPropertiesForKeys: nil)) ?? []
        // Backups, and sealed photo records staged for a CloudKit upload.
        for url in leftovers
        where url.lastPathComponent.hasPrefix("fond-backup-") || url.lastPathComponent.hasPrefix(CloudKitRecords.assetFilePrefix) {
            try? fm.removeItem(at: url)
        }
    }

    /// CloudKit only in builds with the iCloud entitlement (#218): touching
    /// a container without it raises an exception that can't be caught.
    private static func makeSync() -> SyncController {
        #if FOND_CLOUDKIT
        let testing = ProcessInfo.processInfo.environment["XCTestConfigurationFilePath"] != nil
        if !testing {
            return SyncController(cloud: CloudKitCloud(), accountEvents: CloudKitAccountEvents())
        }
        #endif
        return SyncController()
    }

    /// Timer notifications, except in hosted unit tests.
    private static func makeAlerts() -> TimerAlerts {
        let testing = ProcessInfo.processInfo.environment["XCTestConfigurationFilePath"] != nil
        return TimerAlerts(center: testing ? nil : SystemTimerNotifications())
    }

    private func start() {
        // Hosted unit tests launch the app; they must never touch the Keychain.
        guard ProcessInfo.processInfo.environment["XCTestConfigurationFilePath"] == nil else { return }
        guard vault.state == .checking else { return }
        // The plaintext synced-folder mode was removed in #180; forget its
        // bookmark. The folder itself is untouched.
        UserDefaults.standard.removeObject(forKey: "recipesFolderBookmark")
        Self.removeLeftovers()
        vault.onUnlock = { [weak vault, weak library, weak sync] in
            if let open = vault?.vault {
                library?.attach(open)
                sync?.attach(open)
            }
        }
        sync.onOptInChanged = { [weak vault] in vault?.reloadSyncOptIn() }
        sync.onLibraryChanged = { [weak library] in library?.reloadAll() }
        // Runs before the vault closes, so the library's session ends first.
        vault.onLock = { [weak library, weak session, weak sync] in
            sync?.detach()
            library?.detach()
            session?.dropPlanForLock()
        }
        vault.onReplace = { [weak session] in session?.libraryReplaced() }
        // A timer that rings while fond is in front and whose notification
        // can't sound (notifications off, or not scheduled) rings in the app.
        session.timers.onFinish = { [weak session] finished in
            guard let session else { return }
            let now = Date()
            // Only timers that rang just now, not ones found finished on return.
            let fresh = finished.filter { now.timeIntervalSince($0.deadline) < 5 }
            guard !fresh.isEmpty else { return }
            session.alerts.whenCurrent { [weak session] in
                guard let session, AppActivity.isActive else { return }
                if fresh.contains(where: { !session.alerts.isArmed($0.id) }) {
                    KitchenAlert.ring()
                }
            }
        }
        #if os(macOS)
        relock.start { [weak vault] in vault?.lock() }
        #endif
        vault.evaluate()
    }
}

#if os(iOS)
/// A window above everything in a scene (presented sheets, popovers, and the
/// cook screen included) that hides it while that scene isn't active, so the
/// app switcher and Control Center never show a recipe (N-02). Each scene
/// follows its own phase: on iPad one window can go inactive while another
/// stays in front.
@MainActor
final class PrivacyCover {
    static let shared = PrivacyCover()
    private var windows: [ObjectIdentifier: UIWindow] = [:]

    func update(_ scene: UIWindowScene, covered: Bool) {
        let key = ObjectIdentifier(scene)
        if covered {
            guard windows[key] == nil else { return }
            let window = UIWindow(windowScene: scene)
            window.windowLevel = .alert + 1
            window.rootViewController = UIHostingController(rootView: PrivacyCoverView())
            window.isHidden = false
            windows[key] = window
        } else {
            windows[key]?.isHidden = true
            windows[key] = nil
        }
    }
}

/// Covers this view's scene whenever the scene isn't active.
struct PrivacyCovered: ViewModifier {
    @Environment(\.scenePhase) private var phase
    @State private var scene: UIWindowScene?

    func body(content: Content) -> some View {
        content
            .background(SceneReader(scene: $scene).frame(width: 0, height: 0))
            .onChange(of: phase) { _, phase in update(phase) }
            .onChange(of: scene) { _, _ in update(phase) }
    }

    private func update(_ phase: ScenePhase) {
        guard let scene else { return }
        PrivacyCover.shared.update(scene, covered: phase != .active)
    }
}

/// Finds the `UIWindowScene` a SwiftUI view is in.
private struct SceneReader: UIViewRepresentable {
    @Binding var scene: UIWindowScene?

    func makeUIView(context: Context) -> SceneProbe {
        let view = SceneProbe()
        view.onScene = { scene = $0 }
        return view
    }

    func updateUIView(_ uiView: SceneProbe, context: Context) {}

    final class SceneProbe: UIView {
        var onScene: ((UIWindowScene?) -> Void)?
        override func didMoveToWindow() {
            super.didMoveToWindow()
            let scene = window?.windowScene
            DispatchQueue.main.async { [weak self] in self?.onScene?(scene) }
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

#if os(macOS)
/// Window ▸ Return to Cooking, while a cook is on and its window is closed.
private struct ReturnToCookingButton: View {
    @EnvironmentObject private var session: CookSessionModel
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        Button("Return to Cooking") { openWindow(id: "cook") }
            .keyboardShortcut("r", modifiers: [.command, .shift])
            .disabled(!session.isActive)
    }
}

/// Tracks whether the cook window is open and closes it when the cook ends.
private struct CookWindowLifecycle: ViewModifier {
    @EnvironmentObject private var session: CookSessionModel
    @Environment(\.dismissWindow) private var dismissWindow

    func body(content: Content) -> some View {
        content
            .onAppear {
                if session.isActive { session.presented = true } else { dismissWindow(id: "cook") }
            }
            .onDisappear { session.presented = false }
            .onChange(of: session.isActive) { _, active in
                if !active { dismissWindow(id: "cook") }
            }
    }
}
#endif

/// Whether fond is the app in front.
enum AppActivity {
    @MainActor static var isActive: Bool {
        #if os(iOS)
        UIApplication.shared.applicationState == .active
        #else
        NSApp.isActive
        #endif
    }
}
