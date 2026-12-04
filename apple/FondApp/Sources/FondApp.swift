import SwiftUI
#if os(macOS)
import AppKit
#endif

/// fond for iPhone and Mac: a SwiftUI app over the Rust core via UniFFI.
///
/// The whole app sits behind the encrypted vault (R-01): nothing opens until
/// the owner unlocks it with Face ID / Touch ID, and relock closes everything.
/// Until the library moves into the vault (#179, #180), unlocking also opens
/// today's legacy library (sample or synced folder).
@main
struct FondApp: App {
    @StateObject private var vault = VaultController()
    @StateObject private var model = AppModel()
    @StateObject private var session = CookSessionModel()
    #if os(macOS)
    @StateObject private var relock = MacRelockTriggers()
    #endif

    @Environment(\.scenePhase) private var scenePhase

    var body: some Scene {
        WindowGroup {
            VaultGate {
                RootView()
            }
            .environmentObject(vault)
            .environmentObject(model)
            .environmentObject(session)
            .task { start() }
        }
        #if os(macOS)
        .defaultSize(width: 1100, height: 720)
        #endif
        .onChange(of: scenePhase) { _, phase in
            switch phase {
            #if os(iOS)
            case .background:
                // iPhone relocks as soon as the app leaves the screen.
                vault.lock()
            #endif
            case .active:
                // Pick up edits a sync daemon landed while the app was away.
                model.reindexFromDisk()
            default:
                break
            }
        }
        .commands {
            CommandGroup(after: .appSettings) {
                Button("Lock fond") { vault.lock() }
                    .keyboardShortcut("l", modifiers: .command)
            }
        }

        #if os(macOS)
        Settings {
            SettingsView()
                .environmentObject(vault)
                .environmentObject(model)
                .frame(minWidth: 460, minHeight: 520)
        }
        #endif
    }

    private func start() {
        // Hosted unit tests launch the app; they must never touch the Keychain.
        guard ProcessInfo.processInfo.environment["XCTestConfigurationFilePath"] == nil else { return }
        guard vault.state == .checking else { return }
        vault.onUnlock = { [weak model] in model?.open() }
        vault.onLock = { [weak model] in model?.close() }
        #if os(macOS)
        relock.start { [weak vault] in vault?.lock() }
        #endif
        vault.evaluate()
    }
}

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
