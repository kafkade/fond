import Foundation
import UserNotifications

/// What a timer notification says. It never carries recipe text (R-06,
/// N-02): only "Timer done" and a label the owner typed for this timer.
struct TimerNotificationContent: Equatable {
    static let title = "Timer done"

    let title: String
    let body: String

    init(label: String) {
        title = Self.title
        body = label.trimmingCharacters(in: .whitespacesAndNewlines)
    }
}

/// Whether timer notifications can alert with sound.
enum AlertPermission: Equatable {
    /// Notifications are authorized with alerts and sound.
    case allowed
    /// Denied, or allowed without sound or banners.
    case off
}

/// The parts of `UNUserNotificationCenter` the timers use (faked in tests).
@MainActor
protocol TimerNotificationCenter: AnyObject {
    /// The current permission, asking the owner first when they haven't been.
    func permission(prompt: Bool) async -> AlertPermission
    func add(id: String, content: TimerNotificationContent, after seconds: TimeInterval) async throws
    func remove(id: String)
}

/// Keeps each timer's pending notification in step with the timer.
///
/// Callers only state what they want (`want`); one drain per timer runs a
/// single notification-center call at a time and, after every await, rechecks
/// the latest wish, so a Stop that lands while a slow `add` is in flight still
/// removes the request (#182).
@MainActor
final class TimerAlerts: ObservableObject {
    enum Wish: Equatable {
        case armed(fireAt: Date, label: String)
        case cleared
    }

    /// `nil` until known.
    @Published private(set) var permission: AlertPermission?

    private let center: TimerNotificationCenter?
    private let clock: () -> Date
    private var wishes: [UUID: Wish] = [:]
    private var settled: [UUID: Wish] = [:]
    private var requested: Set<UUID> = []
    private var draining: Set<UUID> = []
    private var asking: Task<AlertPermission, Never>?
    /// Bumped whenever the permission changes, so an `add` that was in flight
    /// across the change is reconsidered.
    private var permissionGeneration = 0
    /// Settings are being read again; alert decisions wait for them.
    private var refreshing = 0
    private var afterRefresh: [() -> Void] = []
    /// Timers whose current wish is a scheduled request that will sound.
    private(set) var armed: Set<UUID> = []

    init(center: TimerNotificationCenter?, clock: @escaping () -> Date = Date.init) {
        self.center = center
        self.clock = clock
    }

    func want(_ id: UUID, _ wish: Wish) {
        wishes[id] = wish
        if settled[id] != wish { armed.remove(id) }
        guard !draining.contains(id) else { return }
        draining.insert(id)
        Task { await drain(id) }
    }

    /// Whether the timer's notification will alert (else the app alerts
    /// itself when it is in front).
    func isArmed(_ id: UUID) -> Bool { armed.contains(id) }

    /// Run `decide` with current settings: now, or once a settings read in
    /// progress has finished.
    func whenCurrent(_ decide: @escaping () -> Void) {
        if refreshing > 0 { afterRefresh.append(decide) } else { decide() }
    }

    /// Re-read the permission without asking (the owner may have changed it
    /// in Settings).
    /// Alert decisions wait from this call (synchronously) until the read
    /// finishes; then `done` runs.
    func refresh(then done: (() -> Void)? = nil) {
        guard center != nil else {
            done?()
            return
        }
        refreshing += 1
        Task {
            await reread()
            finishRefresh()
            done?()
        }
    }

    /// `refresh`, finished before it returns.
    func refreshNow() async {
        guard center != nil else { return }
        refreshing += 1
        await reread()
        finishRefresh()
    }

    private func finishRefresh() {
        refreshing -= 1
        guard refreshing == 0 else { return }
        let waiting = afterRefresh
        afterRefresh.removeAll()
        waiting.forEach { $0() }
    }

    private func reread() async {
        guard let center else { return }
        let now = await center.permission(prompt: false)
        let changed = now != permission
        permission = now
        guard changed else { return }
        permissionGeneration += 1
        // Re-arm (or disarm) every running timer for the new settings.
        for (id, wish) in wishes {
            guard case .armed = wish else { continue }
            settled[id] = nil
            armed.remove(id)
            if !draining.contains(id) {
                draining.insert(id)
                Task { await drain(id) }
            }
        }
    }

    private func currentPermission() async -> AlertPermission {
        guard let center else { return .off }
        if let permission, permission == .allowed { return permission }
        if let asking { return await asking.value }
        let task = Task { await center.permission(prompt: true) }
        asking = task
        let value = await task.value
        asking = nil
        permission = value
        return value
    }

    private func drain(_ id: UUID) async {
        defer { draining.remove(id) }
        while let wish = wishes[id], settled[id] != wish {
            switch wish {
            case .cleared:
                if requested.remove(id) != nil { center?.remove(id: id.uuidString) }
                settled[id] = .cleared
                armed.remove(id)
                if wishes[id] == .cleared {
                    wishes[id] = nil
                    settled[id] = nil
                }
            case .armed(let fireAt, let label):
                let allowed = await currentPermission() == .allowed
                guard wishes[id] == wish else { continue }
                let delay = fireAt.timeIntervalSince(clock())
                guard allowed, delay > 0, let center else {
                    // Nothing that can sound: make sure nothing stale stays.
                    if requested.remove(id) != nil { center?.remove(id: id.uuidString) }
                    settled[id] = wish
                    armed.remove(id)
                    continue
                }
                let generation = permissionGeneration
                do {
                    try await center.add(id: id.uuidString, content: .init(label: label), after: delay)
                    requested.insert(id)
                    guard generation == permissionGeneration else {
                        // Settings changed meanwhile: decide again.
                        settled[id] = nil
                        armed.remove(id)
                        continue
                    }
                    settled[id] = wish
                    if wishes[id] == wish { armed.insert(id) }
                } catch {
                    // The earlier request (an old time or label) must not
                    // fire in place of this one.
                    if requested.remove(id) != nil { center.remove(id: id.uuidString) }
                    settled[id] = wish
                    armed.remove(id)
                }
            }
        }
    }
}

/// The real notification center.
@MainActor
final class SystemTimerNotifications: NSObject, TimerNotificationCenter, UNUserNotificationCenterDelegate {
    private let center = UNUserNotificationCenter.current()

    override init() {
        super.init()
        center.delegate = self
    }

    func permission(prompt: Bool) async -> AlertPermission {
        var settings = await center.notificationSettings()
        if settings.authorizationStatus == .notDetermined, prompt {
            _ = try? await center.requestAuthorization(options: [.alert, .sound])
            settings = await center.notificationSettings()
        }
        switch settings.authorizationStatus {
        case .authorized, .ephemeral:
            return settings.soundSetting == .enabled && settings.alertSetting == .enabled ? .allowed : .off
        default:
            return .off
        }
    }

    func add(id: String, content: TimerNotificationContent, after seconds: TimeInterval) async throws {
        let request = UNNotificationRequest(
            identifier: id,
            content: Self.notificationContent(content),
            trigger: UNTimeIntervalNotificationTrigger(timeInterval: max(1, seconds), repeats: false))
        try await center.add(request)
    }

    func remove(id: String) {
        center.removePendingNotificationRequests(withIdentifiers: [id])
        center.removeDeliveredNotifications(withIdentifiers: [id])
    }

    /// Only the generic title and the typed label: no user info, thread, or
    /// category that could carry anything else.
    static func notificationContent(_ content: TimerNotificationContent) -> UNMutableNotificationContent {
        let out = UNMutableNotificationContent()
        out.title = content.title
        out.body = content.body
        out.sound = .default
        out.interruptionLevel = .timeSensitive
        return out
    }

    // A timer that ends while fond is in front still sounds and shows.
    nonisolated func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        willPresent notification: UNNotification
    ) async -> UNNotificationPresentationOptions {
        [.banner, .sound, .list]
    }
}
