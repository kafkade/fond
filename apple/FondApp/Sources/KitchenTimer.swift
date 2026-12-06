import SwiftUI
import Combine
import AudioToolbox
#if os(iOS)
import UIKit
#else
import AppKit
#endif

/// One kitchen countdown. It holds no recipe text: a step timer remembers only
/// which step it came from, and the label is one the owner typed (R-06).
struct KitchenTimer: Identifiable, Equatable {
    enum State: Equatable { case running, paused, finished }

    /// Where a timer was started.
    struct Source: Equatable {
        /// Index of the step in the recipe.
        var step: UInt32
        /// Index of the timer written in that step, `nil` for the step's
        /// estimated length.
        var timer: Int?
    }

    let id: UUID
    /// 1, 2, … in the order the cook started them ("Timer 2").
    let number: Int
    var source: Source?
    /// Typed by the owner; shown in the notification. Empty by default.
    var label: String
    var total: Int
    var state: State
    /// Wall-clock end; authoritative while `running`.
    var deadline: Date
    /// Seconds left; authoritative while `paused` or `finished`.
    var remaining: Int

    func secondsLeft(at now: Date) -> Int {
        switch state {
        case .running: return max(0, Int(deadline.timeIntervalSince(now).rounded(.up)))
        case .paused, .finished: return remaining
        }
    }

    /// "Tea" or "Timer 2": what fond shows when it can't show the step.
    var genericLabel: String {
        let typed = label.trimmingCharacters(in: .whitespacesAndNewlines)
        return typed.isEmpty ? "Timer \(number)" : typed
    }
}

/// Every running kitchen timer, ticking once a second from wall-clock
/// deadlines, so a timer stays right however long fond was suspended. Each
/// change keeps the timer's notification in step (`TimerAlerts`).
@MainActor
final class KitchenTimerModel: ObservableObject {
    @Published private(set) var timers: [KitchenTimer] = []

    let alerts: TimerAlerts
    private let clock: () -> Date
    private var ticker: AnyCancellable?
    private var nextNumber = 1
    /// Called with the timers that just ran out.
    var onFinish: (([KitchenTimer]) -> Void)?

    init(alerts: TimerAlerts, clock: @escaping () -> Date = Date.init) {
        self.alerts = alerts
        self.clock = clock
    }

    var now: Date { clock() }
    var hasTimers: Bool { !timers.isEmpty }
    var hasLiveTimers: Bool { timers.contains { $0.state != .finished } }

    /// The most urgent first: rung, then running by end time, then paused.
    var ordered: [KitchenTimer] {
        let now = clock()
        func rank(_ t: KitchenTimer) -> Int {
            switch t.state { case .finished: 0; case .running: 1; case .paused: 2 }
        }
        return timers.sorted {
            rank($0) != rank($1) ? rank($0) < rank($1) : $0.secondsLeft(at: now) < $1.secondsLeft(at: now)
        }
    }

    @discardableResult
    func start(seconds: Int, label: String = "", source: KitchenTimer.Source? = nil) -> UUID? {
        reconcile()
        guard seconds > 0 else { return nil }
        let timer = KitchenTimer(
            id: UUID(), number: nextNumber, source: source, label: label, total: seconds,
            state: .running, deadline: clock().addingTimeInterval(Double(seconds)), remaining: seconds)
        nextNumber += 1
        timers.append(timer)
        arm(timer)
        ensureTicking()
        return timer.id
    }

    func pause(_ id: UUID) {
        reconcile()
        guard let i = index(id), timers[i].state == .running else { return }
        timers[i].remaining = timers[i].secondsLeft(at: clock())
        timers[i].state = .paused
        alerts.want(id, .cleared)
    }

    func resume(_ id: UUID) {
        reconcile()
        guard let i = index(id), timers[i].state == .paused else { return }
        timers[i].deadline = clock().addingTimeInterval(Double(timers[i].remaining))
        timers[i].state = .running
        arm(timers[i])
        ensureTicking()
    }

    /// One more minute; a timer that has rung starts again for a minute.
    func addMinute(_ id: UUID) {
        reconcile()
        guard let i = index(id) else { return }
        switch timers[i].state {
        case .running:
            timers[i].deadline.addTimeInterval(60)
            timers[i].total += 60
            arm(timers[i])
        case .paused:
            timers[i].remaining += 60
            timers[i].total += 60
        case .finished:
            timers[i].total = 60
            timers[i].remaining = 60
            timers[i].deadline = clock().addingTimeInterval(60)
            timers[i].state = .running
            arm(timers[i])
            ensureTicking()
        }
    }

    func rename(_ id: UUID, to label: String) {
        reconcile()
        guard let i = index(id) else { return }
        timers[i].label = label.trimmingCharacters(in: .whitespacesAndNewlines)
        if timers[i].state == .running { arm(timers[i]) }
    }

    func stop(_ id: UUID) {
        guard index(id) != nil else { return }
        timers.removeAll { $0.id == id }
        alerts.want(id, .cleared)
        stopTickingIfIdle()
    }

    func stopAll() {
        for timer in timers { alerts.want(timer.id, .cleared) }
        timers.removeAll()
        stopTickingIfIdle()
    }

    /// Forget which steps timers came from (their recipe changed).
    func detachFromSteps() {
        for i in timers.indices { timers[i].source = nil }
    }

    func hasLiveTimer(for source: KitchenTimer.Source) -> Bool {
        timers.contains { $0.source == source && $0.state != .finished }
    }

    /// Flip every timer whose time is up to finished. Runs on every tick and
    /// before every action, and when fond comes back to the front.
    func reconcile() {
        let now = clock()
        var finished: [KitchenTimer] = []
        for i in timers.indices where timers[i].state == .running && timers[i].deadline <= now {
            timers[i].state = .finished
            timers[i].remaining = 0
            finished.append(timers[i])
        }
        if !finished.isEmpty { onFinish?(finished) }
        stopTickingIfIdle()
    }

    // MARK: - Ticking

    private func index(_ id: UUID) -> Int? { timers.firstIndex { $0.id == id } }

    private func arm(_ timer: KitchenTimer) {
        alerts.want(timer.id, .armed(fireAt: timer.deadline, label: timer.label))
    }

    private func ensureTicking() {
        guard ticker == nil else { return }
        ticker = Timer.publish(every: 1, on: .main, in: .common)
            .autoconnect()
            .sink { [weak self] _ in
                guard let self else { return }
                self.reconcile()
                // Countdowns derive from the clock: redraw every second.
                self.objectWillChange.send()
            }
    }

    private func stopTickingIfIdle() {
        if !timers.contains(where: { $0.state == .running }) {
            ticker?.cancel()
            ticker = nil
        }
    }

    static func clock(_ seconds: Int) -> String {
        let s = max(0, seconds)
        let h = s / 3600, m = (s % 3600) / 60, sec = s % 60
        return h > 0
            ? String(format: "%d:%02d:%02d", h, m, sec)
            : String(format: "%d:%02d", m, sec)
    }

    /// "1 hour, 4 minutes, 5 seconds" for VoiceOver.
    static func spoken(_ seconds: Int) -> String {
        Duration.seconds(max(0, seconds)).formatted(
            .units(allowed: [.hours, .minutes, .seconds], width: .wide))
    }
}

/// The alert fond plays itself when a timer rings while it is in front and its
/// notification can't sound.
enum KitchenAlert {
    static func ring() {
        #if os(iOS)
        UINotificationFeedbackGenerator().notificationOccurred(.success)
        AudioServicesPlayAlertSound(SystemSoundID(1005))
        #else
        if let sound = NSSound(named: "Glass") {
            sound.play()
        } else {
            NSSound.beep()
        }
        #endif
    }
}

// MARK: - Timer rows

/// One timer: its label, the time left in large tabular digits, and its
/// controls. Flat on the background, olive only; a rung timer reads "Done".
struct TimerRow: View {
    let timer: KitchenTimer
    /// The label to show (the step's name while unlocked, else generic).
    let label: String
    let now: Date
    let model: KitchenTimerModel
    @Environment(\.dynamicTypeSize) private var typeSize
    @State private var renaming = false
    @State private var draft = ""

    var body: some View {
        // At accessibility sizes the controls go under the time, so the
        // digits never wrap.
        let layout = typeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 8))
            : AnyLayout(HStackLayout(alignment: .center, spacing: 12))
        layout {
            readout
            if !typeSize.isAccessibilitySize { Spacer(minLength: 8) }
            HStack(spacing: 12) { controls }
        }
        .padding(.vertical, 8)
        .contextMenu { menuItems }
        .alert("Timer Label", isPresented: $renaming) {
            TextField("Label", text: $draft)
            Button("Cancel", role: .cancel) {}
            Button("Save") { model.rename(timer.id, to: draft) }
        } message: {
            Text("Shown in this timer’s notification, including on the Lock Screen.")
        }
    }

    private var readout: some View {
        let left = timer.secondsLeft(at: now)
        return VStack(alignment: .leading, spacing: 2) {
                Text(label)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                if timer.state == .finished {
                    Label("Done", systemImage: "bell.fill")
                        .font(.title2.weight(.semibold))
                        .foregroundStyle(FondTheme.olive)
                } else {
                    Text(KitchenTimerModel.clock(left))
                        .font(.title2.weight(.semibold))
                        .monospacedDigit()
                        .foregroundStyle(timer.state == .paused ? Color.secondary : Color.primary)
                        .lineLimit(1)
                }
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(label)
            .accessibilityValue(
                timer.state == .finished ? "Done"
                    : timer.state == .paused ? "Paused, \(KitchenTimerModel.spoken(left)) left"
                    : "\(KitchenTimerModel.spoken(left)) left")
    }

    @ViewBuilder
    private var controls: some View {
        switch timer.state {
        case .running:
            iconButton("Pause", "pause.fill") { model.pause(timer.id) }
            iconButton("Add 1 Minute", "goforward.60") { model.addMinute(timer.id) }
            iconButton("Stop", "xmark") { model.stop(timer.id) }
        case .paused:
            iconButton("Resume", "play.fill") { model.resume(timer.id) }
            iconButton("Add 1 Minute", "goforward.60") { model.addMinute(timer.id) }
            iconButton("Stop", "xmark") { model.stop(timer.id) }
        case .finished:
            iconButton("1 More Minute", "goforward.60") { model.addMinute(timer.id) }
            Button("Stop") { model.stop(timer.id) }
                .buttonStyle(.borderedProminent)
                .controlSize(.large)
        }
    }

    @ViewBuilder
    private var menuItems: some View {
        Button("Label…", systemImage: "character.cursor.ibeam") {
            draft = timer.label
            renaming = true
        }
        Button("Stop", systemImage: "xmark", role: .destructive) { model.stop(timer.id) }
    }

    private func iconButton(_ title: String, _ symbol: String, action: @escaping () -> Void) -> some View {
        Button(title, systemImage: symbol, action: action)
            .labelStyle(.iconOnly)
            .buttonStyle(.bordered)
            .buttonBorderShape(.circle)
            .controlSize(.large)
            .help(title)
    }
}

/// The running timers, most urgent first, separated by hairlines.
struct TimerTray: View {
    @ObservedObject var model: KitchenTimerModel
    @ObservedObject var alerts: TimerAlerts
    /// What to call a timer; generic when no plan is open.
    var label: (KitchenTimer) -> String = { $0.genericLabel }

    var body: some View {
        if model.hasTimers {
            VStack(alignment: .leading, spacing: 0) {
                let now = model.now
                ForEach(Array(model.ordered.enumerated()), id: \.element.id) { offset, timer in
                    if offset > 0 { Divider() }
                    TimerRow(timer: timer, label: label(timer), now: now, model: model)
                }
                if alerts.permission == .off {
                    Text("Notifications are off, so timers only alert while fond is open.")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                        .padding(.top, 4)
                }
            }
        }
    }
}
