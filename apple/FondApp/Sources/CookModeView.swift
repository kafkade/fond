import SwiftUI
import FondKit
#if os(iOS)
import UIKit
#endif

/// Cook mode (R-06, #182): a plan first (when to eat, the timeline worked
/// backward from it), then one step at a time with its own ingredients and
/// timers, then done. On a wide screen the timeline stays beside the step.
///
/// Presented over the library on iPhone and iPad and in its own window on the
/// Mac. Everything it shows comes from a plan read from the vault; while the
/// vault is locked only the timers remain, without recipe text.
struct CookModeView: View {
    @EnvironmentObject private var library: LibraryModel
    @EnvironmentObject private var session: CookSessionModel
    @Environment(\.scenePhase) private var scenePhase
    @State private var addingTimer = false
    @State private var showingSteps = false
    @State private var confirmingClose = false
    @State private var confirmingEnd = false

    #if os(iOS)
    @Environment(\.horizontalSizeClass) private var sizeClass
    private var isWide: Bool { sizeClass == .regular }
    #else
    private var isWide: Bool { true }
    #endif

    var body: some View {
        Group {
            if isWide {
                NavigationSplitView {
                    sidebar
                        .navigationSplitViewColumnWidth(min: 280, ideal: 320, max: 400)
                } detail: {
                    NavigationStack { main }
                }
            } else {
                NavigationStack { main }
            }
        }
        .tint(FondTheme.olive)
        .task(id: loadKey) { await session.load(using: library) }
        .task(id: session.phase == .plan && session.serve == .asap) {
            // "As soon as possible" follows the clock while planning.
            guard session.phase == .plan, session.serve == .asap else { return }
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(60))
                guard !Task.isCancelled else { return }
                await session.load(using: library)
            }
        }
        .onAppear { KeepAwake.set(true) }
        .onDisappear { KeepAwake.set(false) }
        .sheet(isPresented: $addingTimer) {
            AddTimerSheet { seconds, label in session.startFreeTimer(seconds: seconds, label: label) }
        }
        .confirmationDialog(closeTitle, isPresented: $confirmingClose, titleVisibility: .visible) {
            Button("End Cooking", role: .destructive) { session.end() }
            Button("Keep Timers Running") { session.hide() }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text(closeMessage)
        }
        .confirmationDialog("End cooking?", isPresented: $confirmingEnd, titleVisibility: .visible) {
            Button("End Cooking", role: .destructive) { session.end() }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text(closeMessage)
        }
    }

    /// Reload on unlock (a new library session) and when the plan is stale.
    private var loadKey: String {
        "\(library.phase)|\(session.recipeID ?? "")|\(session.loadToken)|\(library.changeToken)"
    }

    // MARK: - Columns

    private var sidebar: some View {
        Group {
            if let plan = session.plan {
                CookTimeline(plan: plan, current: session.currentStep, finished: session.phase == .finished) {
                    session.go(to: $0)
                }
            } else {
                Color.clear
            }
        }
        .navigationTitle(navigationTitle)
    }

    @ViewBuilder
    private var main: some View {
        content
            .navigationTitle(isWide ? "" : navigationTitle)
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar { toolbar }
            #if os(iOS)
            .safeAreaBar(edge: .bottom) {
                if case .ready = session.planState { actionBar }
            }
            #endif
            .sheet(isPresented: $showingSteps) { stepsSheet }
    }

    #if os(iOS)
    /// Start, Back and Next, labelled and large enough to hit from arm's
    /// length (N-10).
    @ViewBuilder
    private var actionBar: some View {
        HStack(spacing: 12) {
            switch session.phase {
            case .plan:
                Button {
                    session.start(in: library)
                } label: {
                    Label("Start Cooking", systemImage: "flame")
                        .frame(maxWidth: .infinity)
                }
                .buttonStyle(.borderedProminent)
                .disabled(!session.canStart(in: library))
            case .cooking(let step):
                let last = step + 1 >= (session.plan?.steps.count ?? 0)
                Button {
                    session.back()
                } label: {
                    Label("Back", systemImage: "chevron.left")
                        .frame(maxWidth: .infinity)
                }
                .buttonStyle(.bordered)
                .disabled(step == 0)
                Button {
                    session.next()
                } label: {
                    Label(last ? "Finish" : "Next", systemImage: last ? "checkmark" : "chevron.right")
                        .frame(maxWidth: .infinity)
                }
                .buttonStyle(.borderedProminent)
            case .finished:
                Button {
                    session.go(to: max(0, (session.plan?.steps.count ?? 1) - 1))
                } label: {
                    Label("Back to Steps", systemImage: "chevron.left")
                        .frame(maxWidth: .infinity)
                }
                .buttonStyle(.bordered)
            }
        }
        .controlSize(.extraLarge)
        .frame(maxWidth: 560)
        .frame(maxWidth: .infinity)
        .padding(.horizontal, 16)
        .padding(.top, 8)
        .padding(.bottom, 4)
    }
    #endif

    private var navigationTitle: String {
        #if os(macOS)
        // The window title appears in the Window menu and Mission Control.
        "Cooking"
        #else
        session.plan?.title ?? "Cooking"
        #endif
    }

    @ViewBuilder
    private var content: some View {
        switch session.planState {
        case .idle, .loading:
            ProgressView()
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        case .failed(let message):
            ContentUnavailableView {
                Label("Can’t Plan This Recipe", systemImage: "exclamationmark.triangle")
            } description: {
                Text(message)
            } actions: {
                Button("Try Again") { Task { await session.load(using: library) } }
                    .buttonStyle(.borderedProminent)
            }
        case .changed where session.phase == .finished:
            // The cook is done; it can still be logged (by recipe, not version).
            FinishScreen(plan: nil)
        case .changed:
            ContentUnavailableView {
                Label("This Recipe Changed", systemImage: "arrow.triangle.2.circlepath")
            } description: {
                Text("It was edited while you were cooking. Start over with the new version, or end cooking. Your timers keep running.")
            } actions: {
                Button("Start Over") { session.startOver() }
                    .buttonStyle(.borderedProminent)
                Button("End Cooking", role: .destructive) { session.end() }
            }
        case .missing:
            ContentUnavailableView {
                Label("This Recipe Is Gone", systemImage: "trash")
            } description: {
                Text("It was deleted while you were cooking. Your timers keep running until you end cooking.")
            } actions: {
                Button("End Cooking", role: .destructive) { session.end() }
                    .buttonStyle(.borderedProminent)
            }
        case .ready(let plan):
            switch session.phase {
            case .plan:
                PlanScreen(plan: plan, showsTimeline: !isWide)
            case .cooking(let step) where !plan.steps.isEmpty:
                StepScreen(plan: plan, index: step)
            case .cooking:
                ContentUnavailableView(
                    "No Steps", systemImage: "list.number",
                    description: Text("This recipe has no steps to cook. Timers still work."))
            case .finished:
                FinishScreen(plan: plan)
            }
        }
    }

    // MARK: - Toolbar

    @ToolbarContentBuilder
    private var toolbar: some ToolbarContent {
        #if os(iOS)
        ToolbarItem(placement: .cancellationAction) {
            Button("Close", systemImage: "xmark") { close() }
        }
        #endif
        ToolbarItem(placement: .primaryAction) {
            Button("Add Timer", systemImage: "timer") { addingTimer = true }
                .help("Start a kitchen timer")
        }
        if !isWide, session.currentStep != nil {
            ToolbarItem(placement: .primaryAction) {
                Button("Steps", systemImage: "list.number") { showingSteps = true }
            }
        }
        #if os(macOS)
        ToolbarItem(placement: .secondaryAction) {
            Button("End Cooking", systemImage: "stop.circle") {
                if session.timers.hasLiveTimers { confirmingEnd = true } else { session.end() }
            }
        }
        #endif
        #if os(macOS)
        if case .ready = session.planState {
            bottomBar
        }
        #endif
    }

    #if os(macOS)
    @ToolbarContentBuilder
    private var bottomBar: some ToolbarContent {
        let placement = ToolbarItemPlacement.primaryAction
        switch session.phase {
        case .plan:
            ToolbarItem(placement: placement) {
                Button {
                    session.start(in: library)
                } label: {
                    Label("Start Cooking", systemImage: "flame")
                        .labelStyle(.titleAndIcon)
                        .frame(maxWidth: isWide ? nil : .infinity)
                }
                .buttonStyle(.borderedProminent)
                .controlSize(.large)
                .disabled(!session.canStart(in: library))
                .keyboardShortcut(.defaultAction)
            }
        case .cooking(let step):
            let last = step + 1 >= (session.plan?.steps.count ?? 0)
            ToolbarItem(placement: placement) {
                Button("Back", systemImage: "chevron.left") { session.back() }
                    .labelStyle(.titleAndIcon)
                    .controlSize(.large)
                    .disabled(step == 0)
                    .keyboardShortcut(.leftArrow, modifiers: [])
            }
            ToolbarItem(placement: placement) {
                Button(last ? "Finish" : "Next", systemImage: last ? "checkmark" : "chevron.right") {
                    session.next()
                }
                .labelStyle(.titleAndIcon)
                .buttonStyle(.borderedProminent)
                .controlSize(.large)
                .keyboardShortcut(.rightArrow, modifiers: [])
            }
        case .finished:
            ToolbarItem(placement: placement) {
                Button("Back to Steps", systemImage: "chevron.left") {
                    session.go(to: max(0, (session.plan?.steps.count ?? 1) - 1))
                }
                .labelStyle(.titleAndIcon)
                .controlSize(.large)
            }
        }
    }
    #endif

    private var stepsSheet: some View {
        NavigationStack {
            Group {
                if let plan = session.plan {
                    CookTimeline(plan: plan, current: session.currentStep, finished: false) { step in
                        session.go(to: step)
                        showingSteps = false
                    }
                }
            }
            .navigationTitle("Steps")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { showingSteps = false }
                }
            }
        }
        .presentationDetents([.medium, .large])
        .tint(FondTheme.olive)
    }

    // MARK: - Closing

    private func close() {
        if session.phase == .plan, !session.timers.hasLiveTimers {
            session.end()
        } else {
            confirmingClose = true
        }
    }

    private var closeTitle: String { "Leave cook mode?" }

    private var closeMessage: String {
        let live = session.timers.timers.filter { $0.state != .finished }.count
        switch live {
        case 0: return "Ending cooking stops any timers that have rung."
        case 1: return "Ending cooking stops your running timer."
        default: return "Ending cooking stops your \(live) running timers."
        }
    }
}

// MARK: - Plan

/// When to eat, what that means for when to start, and the timeline.
private struct PlanScreen: View {
    let plan: CookPlanDto
    let showsTimeline: Bool
    @EnvironmentObject private var session: CookSessionModel

    var body: some View {
        List {
            Section {
                Picker("Serve", selection: serveKind) {
                    Text("As Soon As Possible").tag(0)
                    Text("At a Time").tag(1)
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                if case .at(let date) = session.serve {
                    DatePicker(
                        "Serve at",
                        selection: Binding(get: { date }, set: { session.setServe(.at($0)) }),
                        in: Date()...)
                }
                LabeledContent("Start", value: session.serve == .asap ? "Now" : Self.time(plan.startAt))
                LabeledContent("Ready", value: Self.time(plan.serveAt))
            } footer: {
                Text(summary)
            }
            if !session.timers.timers.isEmpty {
                Section("Timers") {
                    TimerTray(model: session.timers, alerts: session.alerts, label: session.label)
                }
            }
            if plan.steps.isEmpty {
                Section {
                    Text("This recipe has no steps to cook. Add some in the editor, or use a timer.")
                        .foregroundStyle(.secondary)
                }
            } else if showsTimeline {
                Section {
                    ForEach(plan.steps, id: \.index) { step in
                        TimelineRow(step: step, state: .upcoming)
                    }
                } header: {
                    Text("Steps")
                } footer: {
                    if plan.hasUntimedSteps {
                        Text("Steps without a time aren’t counted.")
                    }
                }
            }
        }
        #if os(iOS)
        .listStyle(.insetGrouped)
        #endif
        .monospacedDigit()
    }

    private var serveKind: Binding<Int> {
        Binding(
            get: { session.serve == .asap ? 0 : 1 },
            set: { kind in
                if kind == 0 {
                    session.setServe(.asap)
                } else {
                    let ready = CookSessionModel.date(plan.serveAt)
                    // Round up to the next quarter hour.
                    let quarter = (ready.timeIntervalSince1970 / 900).rounded(.up) * 900
                    session.setServe(.at(Date(timeIntervalSince1970: quarter)))
                }
            })
    }

    private var summary: String {
        var parts: [String] = []
        if plan.activeSeconds > 0 { parts.append("\(Self.length(plan.activeSeconds)) hands-on") }
        if plan.passiveSeconds > 0 { parts.append("\(Self.length(plan.passiveSeconds)) hands-off") }
        if let servings = plan.servings, !servings.isEmpty {
            parts.append(Int(servings) != nil ? "for \(servings) servings" : "for \(servings)")
        }
        return parts.joined(separator: " · ")
    }

    static func time(_ seconds: Int64) -> String {
        CookSessionModel.date(seconds).formatted(date: .omitted, time: .shortened)
    }

    static func length(_ seconds: UInt64) -> String {
        Duration.seconds(Int64(min(seconds, UInt64(Int64.max))))
            .formatted(.units(allowed: [.hours, .minutes], width: .abbreviated))
    }
}

// MARK: - Timeline

/// The steps in order, each with its start time when it has a known length.
struct CookTimeline: View {
    let plan: CookPlanDto
    let current: Int?
    let finished: Bool
    let select: (Int) -> Void

    var body: some View {
        List {
            Section {
                ForEach(plan.steps, id: \.index) { step in
                    let index = Int(step.index)
                    Button {
                        select(index)
                    } label: {
                        TimelineRow(step: step, state: state(index))
                    }
                    .buttonStyle(.plain)
                    .disabled(current == nil && !finished)
                    .listRowBackground(index == current ? FondTheme.olive.opacity(0.12) : nil)
                }
            } header: {
                VStack(alignment: .leading, spacing: 2) {
                    Text(plan.title)
                        .font(.headline)
                        .foregroundStyle(.primary)
                        .textCase(nil)
                    Text("Ready \(PlanScreen.time(plan.serveAt))")
                        .font(.subheadline)
                        .monospacedDigit()
                        .textCase(nil)
                }
                .padding(.bottom, 4)
            } footer: {
                if plan.hasUntimedSteps {
                    Text("Steps without a time aren’t counted.")
                }
            }
        }
    }

    private func state(_ index: Int) -> TimelineRow.State {
        if finished { return .done }
        guard let current else { return .upcoming }
        return index < current ? .done : index == current ? .current : .upcoming
    }
}

private struct TimelineRow: View {
    enum State { case done, current, upcoming }
    let step: CookStepDto
    let state: State

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Group {
                if let start = step.start {
                    Text(PlanScreen.time(start))
                } else {
                    Text(" ")
                }
            }
            .font(.subheadline)
            .monospacedDigit()
            .foregroundStyle(.secondary)
            .frame(minWidth: 52, alignment: .trailing)
            Group {
                if state == .done {
                    Image(systemName: "checkmark")
                        .accessibilityLabel("Done")
                } else {
                    Text("\(step.index + 1)")
                }
            }
            .font(.body.weight(.bold))
            .monospacedDigit()
            .foregroundStyle(FondTheme.olive)
            .frame(minWidth: 22, alignment: .trailing)
            VStack(alignment: .leading, spacing: 6) {
                if let section = step.section, !section.isEmpty {
                    Text(section)
                        .font(.footnote.weight(.semibold))
                        .foregroundStyle(.secondary)
                }
                Text(step.body)
                    .lineLimit(3)
                    .foregroundStyle(state == .done ? .secondary : .primary)
                if let duration = step.duration {
                    TimerChip(text: CookFormat.length(duration.seconds),
                              estimated: duration.source == .heuristic)
                }
            }
            Spacer(minLength: 0)
        }
        .padding(.vertical, 4)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(state == .current ? .isSelected : [])
    }
}

/// The card's timer chip: informational, never a control.
private struct TimerChip: View {
    let text: String
    var estimated = false

    var body: some View {
        Label(estimated ? "about \(text)" : text, systemImage: "timer")
            .font(.caption.weight(.medium))
            .foregroundStyle(FondTheme.olive)
            .padding(.horizontal, 8)
            .padding(.vertical, 3)
            .background(FondTheme.olive.opacity(0.12), in: Capsule())
    }
}

// MARK: - One step

/// The step in large type, the ingredients it uses, and its timers.
private struct StepScreen: View {
    let plan: CookPlanDto
    let index: Int
    @EnvironmentObject private var session: CookSessionModel
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var step: CookStepDto { plan.steps[min(index, plan.steps.count - 1)] }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 24) {
                if session.timers.hasTimers {
                    VStack(alignment: .leading, spacing: 0) {
                        TimerTray(model: session.timers, alerts: session.alerts, label: session.label)
                        Divider()
                    }
                }
                VStack(alignment: .leading, spacing: 10) {
                    Text(position)
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                        .monospacedDigit()
                    HStack(alignment: .firstTextBaseline, spacing: 12) {
                        Text("\(step.index + 1)")
                            .font(.title2.weight(.bold))
                            .monospacedDigit()
                            .foregroundStyle(FondTheme.olive)
                            .accessibilityHidden(true)
                        Text(step.body)
                            .font(.title2)
                            .fixedSize(horizontal: false, vertical: true)
                            .textSelection(.enabled)
                    }
                    .accessibilityElement(children: .combine)
                    timerButtons
                        .padding(.top, 6)
                }
                if !step.ingredients.isEmpty {
                    ingredients
                }
            }
            .frame(maxWidth: 720, alignment: .leading)
            .padding(.horizontal, 20)
            .padding(.vertical, 16)
            .frame(maxWidth: .infinity, alignment: .leading)
            .id(index)
            .transition(reduceMotion ? .opacity : .push(from: .trailing))
        }
        .simultaneousGesture(swipe)
        .animation(.easeOut(duration: 0.2), value: index)
    }

    private var position: String {
        var text = "Step \(index + 1) of \(plan.steps.count)"
        if let section = step.section, !section.isEmpty { text += " · \(section)" }
        if let start = step.start { text += " · \(PlanScreen.time(start))" }
        return text
    }

    /// One button per timer the step can start; none once it is running.
    @ViewBuilder
    private var timerButtons: some View {
        let written = step.timers.enumerated().filter { $0.element.seconds != nil }
        if !written.isEmpty {
            FlowButtons {
                ForEach(written, id: \.offset) { offset, timer in
                    let source = KitchenTimer.Source(step: step.index, timer: offset)
                    if !session.timers.hasLiveTimer(for: source), let seconds = timer.seconds {
                        startButton(name: timer.name, seconds: seconds) {
                            session.startTimer(step: step.index, timer: offset, seconds: seconds)
                        }
                    }
                }
            }
        } else if let duration = step.duration, duration.source == .heuristic {
            let source = KitchenTimer.Source(step: step.index, timer: nil)
            if !session.timers.hasLiveTimer(for: source) {
                VStack(alignment: .leading, spacing: 6) {
                    startButton(name: nil, seconds: duration.seconds) {
                        session.startTimer(step: step.index, timer: nil, seconds: duration.seconds)
                    }
                    Text("Estimated from the step")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
            }
        }
    }

    private func startButton(name: String?, seconds: UInt64, action: @escaping () -> Void) -> some View {
        let length = CookFormat.length(seconds)
        let title: String = {
            if let name, !name.isEmpty { return "Start \(name) · \(length)" }
            return "Start \(length) Timer"
        }()
        return Button(action: action) {
            Label(title, systemImage: "timer")
        }
        .buttonStyle(.bordered)
        .controlSize(.large)
    }

    private var ingredients: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text("Ingredients")
                .font(.headline)
                .accessibilityAddTraits(.isHeader)
                .padding(.bottom, 4)
            ForEach(Array(step.ingredients.enumerated()), id: \.offset) { offset, item in
                if offset > 0 { Divider() }
                let quantity = CookFormat.quantity(item.quantity, item.unit)
                HStack(alignment: .firstTextBaseline) {
                    Text(item.name)
                    Spacer(minLength: 12)
                    Text(quantity)
                        .monospacedDigit()
                        .fontWeight(item.changed ? .semibold : .regular)
                        .foregroundStyle(item.changed ? FondTheme.olive : Color.secondary)
                        .multilineTextAlignment(.trailing)
                }
                .padding(.vertical, 9)
                .frame(minHeight: 44)
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(
                    [item.name, quantity.isEmpty ? nil : KitchenNumerals.spoken(quantity)]
                        .compactMap { $0 }.joined(separator: ", "))
            }
        }
    }

    /// Swipe left for the next step, right for the one before.
    private var swipe: some Gesture {
        DragGesture(minimumDistance: 40)
            .onEnded { value in
                let dx = value.translation.width, dy = value.translation.height
                guard abs(dx) > abs(dy) * 2, abs(dx) > 80 else { return }
                if dx < 0 {
                    if index + 1 < plan.steps.count { session.next() }
                } else {
                    session.back()
                }
            }
    }
}

/// Buttons that wrap onto more lines when they don't fit.
private struct FlowButtons<Content: View>: View {
    @ViewBuilder var content: Content

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 8) { content }
            VStack(alignment: .leading, spacing: 8) { content }
        }
    }
}

// MARK: - Finish

private struct FinishScreen: View {
    /// `nil` when the recipe changed after the cook finished.
    let plan: CookPlanDto?
    @EnvironmentObject private var library: LibraryModel
    @EnvironmentObject private var session: CookSessionModel
    @State private var ticket: CookSessionModel.LogTicket?

    var body: some View {
        ScrollView {
            VStack(spacing: 12) {
                Image(systemName: "checkmark.circle.fill")
                    .font(.largeTitle)
                    .foregroundStyle(FondTheme.olive)
                    .accessibilityHidden(true)
                Text("Done Cooking")
                    .font(.title2.weight(.bold))
                Text(detail)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .monospacedDigit()
                    .multilineTextAlignment(.center)
                if session.timers.hasTimers {
                    VStack(alignment: .leading, spacing: 0) {
                        TimerTray(model: session.timers, alerts: session.alerts, label: session.label)
                    }
                    .frame(maxWidth: 480)
                    .padding(.top, 12)
                }
                PantryOfferSection()
                    .frame(maxWidth: 480)
                    .padding(.top, 12)
                VStack(spacing: 12) {
                    if session.logged {
                        Label("Logged", systemImage: "checkmark")
                            .foregroundStyle(FondTheme.olive)
                            .font(.headline)
                    } else {
                        Button {
                            ticket = session.logTicket(in: library)
                        } label: {
                            Label("Log This Cook", systemImage: "book.pages")
                                .frame(minWidth: 200)
                        }
                        .buttonStyle(.borderedProminent)
                    }
                    Button {
                        session.end()
                    } label: {
                        Text(session.timers.hasLiveTimers ? "Stop Timers and Finish" : "Done")
                            .frame(minWidth: 200)
                    }
                    .buttonStyle(session.logged ? AnyPrimitiveButtonStyle(.borderedProminent) : AnyPrimitiveButtonStyle(.bordered))
                }
                .controlSize(.large)
                .padding(.top, 12)
            }
            .padding(24)
            .frame(maxWidth: .infinity)
            .padding(.top, 40)
        }
        .sheet(isPresented: Binding(get: { ticket != nil }, set: { if !$0 { ticket = nil } })) {
            if let ticket {
                FinishLogSheet(summary: detail) { note in
                    (try? await session.logCook(ticket, note: note, using: library)) ?? false
                }
            }
        }
        // Built once per cooked version (and again after a relock), so the
        // owner's choices survive redraws; `nil` plan means no offer.
        .task(id: plan?.revision) {
            if plan == nil || session.pantryOffer == nil {
                await session.preparePantryOffer(using: library)
            }
        }
    }

    private var detail: String {
        var parts: [String] = []
        if let title = plan?.title { parts.append(title) }
        if let started = session.startedAt {
            parts.append("Started \(started.formatted(date: .omitted, time: .shortened))")
            let minutes = Int((session.finishedAt ?? Date()).timeIntervalSince(started) / 60)
            if minutes > 0 {
                parts.append(Duration.seconds(minutes * 60)
                    .formatted(.units(allowed: [.hours, .minutes], width: .abbreviated)))
            }
        }
        return parts.joined(separator: " · ")
    }
}

/// "Ran out of anything?" after cooking (#189, US3, mockup A): the pantry
/// items that went into this version, none selected. A selected item is marked
/// out of stock, with what's left if the owner types it; nothing changes until
/// Mark Out.
private struct PantryOfferSection: View {
    @EnvironmentObject private var library: LibraryModel
    @EnvironmentObject private var session: CookSessionModel
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if let applied = session.pantryApplied {
                banner(applied)
            } else {
                if let notice = session.pantryNotice {
                    banner(notice)
                        .padding(.bottom, session.pantryOffer == nil ? 0 : 12)
                }
                if let offer = session.pantryOffer {
                    offerList(offer)
                }
            }
        }
        .multilineTextAlignment(.leading)
    }

    private func banner(_ text: String) -> some View {
        Text(text)
            .font(.subheadline)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(12)
            .background(FondTheme.olive.opacity(0.13), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
    }

    @ViewBuilder
    private func offerList(_ offer: CookSessionModel.PantryOffer) -> some View {
        Text("Ran out of anything?")
            .font(.headline)
            .accessibilityAddTraits(.isHeader)
        Text("From your pantry, used in this recipe. Nothing changes unless you mark it.")
            .font(.footnote)
            .foregroundStyle(.secondary)
            .padding(.top, 2)
            .fixedSize(horizontal: false, vertical: true)
        ForEach(offer.items) { item in
            row(item)
            Divider()
        }
        let count = offer.items.filter(\.selected).count
        Button {
            Task { await session.applyPantryOffer(using: library) }
        } label: {
            Text(count == 0 ? "Mark Out" : "Mark \(count) Out")
                .frame(minWidth: 200)
        }
        .buttonStyle(.bordered)
        .controlSize(.large)
        .disabled(count == 0 || session.applyingPantry)
        .frame(maxWidth: .infinity)
        .padding(.top, 14)
    }

    @ViewBuilder
    private func row(_ item: CookSessionModel.PantryOfferItem) -> some View {
        let layout = typeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 8))
            : AnyLayout(HStackLayout(alignment: .center, spacing: 10))
        layout {
            VStack(alignment: .leading, spacing: 1) {
                Text(item.name)
                if let quantity = item.shownQuantity {
                    Text(quantity).font(.footnote).foregroundStyle(.secondary)
                }
            }
            .accessibilityHidden(true)
            if !typeSize.isAccessibilitySize { Spacer(minLength: 8) }
            Button {
                session.togglePantryItem(item.id)
            } label: {
                Text(item.selected ? "Out" : "Used up")
                    .font(.subheadline.weight(.semibold))
                    .padding(.horizontal, 12)
                    .padding(.vertical, 5)
                    // White on the dark-mode olive is too faint; dark text reads.
                    .foregroundStyle(item.selected ? (colorScheme == .dark ? Color.black : Color.white) : Color.secondary)
                    .background(item.selected ? FondTheme.olive : Color.clear, in: Capsule())
                    .overlay(Capsule().strokeBorder(item.selected ? Color.clear : Color.secondary.opacity(0.5), lineWidth: 1.5))
                    .contentShape(Capsule())
            }
            .buttonStyle(.plain)
            .frame(minHeight: 44)
            .accessibilityLabel([item.name, item.shownQuantity, "used up"].compactMap { $0 }.joined(separator: ", "))
            .accessibilityValue(item.selected ? "marked out" : "not marked")
            .accessibilityAddTraits(item.selected ? [.isSelected] : [])
            .accessibilityHint("Marks it out of stock when you tap Mark Out")
        }
        .padding(.vertical, 6)
        if item.selected, item.seenQty != nil {
            HStack(spacing: 8) {
                Text("Left").font(.footnote).foregroundStyle(.secondary)
                    .accessibilityHidden(true)
                TextField("Optional", text: Binding(
                    get: { session.pantryOffer?.items.first { $0.id == item.id }?.left ?? "" },
                    set: { session.setPantryLeft(item.id, $0) }))
                    .textFieldStyle(.roundedBorder)
                    .frame(maxWidth: 180)
                    .accessibilityLabel("What's left of \(item.name), optional")
                Spacer()
            }
            .padding(.bottom, 8)
        }
    }
}

/// The two button styles the finish screen switches between.
private struct AnyPrimitiveButtonStyle: PrimitiveButtonStyle {
    private let make: (Configuration) -> AnyView

    init<S: PrimitiveButtonStyle>(_ style: S) {
        make = { AnyView(style.makeBody(configuration: $0)) }
    }

    func makeBody(configuration: Configuration) -> some View { make(configuration) }
}

/// Log the cook that just finished: what it was, and an optional note.
private struct FinishLogSheet: View {
    let summary: String
    let save: (String?) async -> Bool
    @Environment(\.dismiss) private var dismiss
    @State private var note = ""
    @State private var saving = false
    @State private var failed = false

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    Text(summary)
                        .foregroundStyle(.secondary)
                        .monospacedDigit()
                }
                Section {
                    TextEditor(text: $note)
                        .frame(minHeight: 120)
                        .accessibilityLabel("Note")
                } header: {
                    Text("Note")
                } footer: {
                    if failed {
                        Text("This cook couldn’t be logged. The recipe may have been deleted.")
                    } else if note.utf8.count > NoteEditorSheet.maxBytes {
                        Text("This note is too long to save.")
                    } else {
                        Text("Optional. How it went, what to change next time.")
                    }
                }
            }
            .formStyle(.grouped)
            .navigationTitle("Log This Cook")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save") {
                        saving = true
                        let trimmed = note.trimmingCharacters(in: .whitespacesAndNewlines)
                        Task {
                            if await save(trimmed.isEmpty ? nil : note) {
                                dismiss()
                            } else {
                                failed = true
                            }
                            saving = false
                        }
                    }
                    .disabled(saving || note.utf8.count > NoteEditorSheet.maxBytes)
                }
            }
        }
        .tint(FondTheme.olive)
        #if os(macOS)
        .frame(minWidth: 420, minHeight: 320)
        #endif
    }
}

// MARK: - Add Timer

/// A kitchen timer for anything (R-06): a length and an optional label.
struct AddTimerSheet: View {
    let start: (Int, String) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var hours = 0
    @State private var minutes = 10
    @State private var seconds = 0
    @State private var label = ""

    private var total: Int { hours * 3600 + minutes * 60 + seconds }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    #if os(iOS)
                    HStack(spacing: 0) {
                        wheel("hours", value: $hours, range: 0...23, unit: "hr")
                        wheel("minutes", value: $minutes, range: 0...59, unit: "min")
                        wheel("seconds", value: $seconds, range: 0...59, unit: "sec")
                    }
                    .frame(height: 180)
                    #else
                    Stepper("\(hours) hr", value: $hours, in: 0...23)
                    Stepper("\(minutes) min", value: $minutes, in: 0...59)
                    Stepper("\(seconds) sec", value: $seconds, in: 0...59, step: 5)
                    #endif
                }
                Section {
                    TextField("Label (optional)", text: $label)
                } footer: {
                    Text("The label is shown in this timer’s notification, including on the Lock Screen.")
                }
            }
            .formStyle(.grouped)
            .monospacedDigit()
            .navigationTitle("Add Timer")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Start") {
                        start(total, label)
                        dismiss()
                    }
                    .disabled(total == 0)
                }
            }
        }
        .tint(FondTheme.olive)
        #if os(macOS)
        .frame(minWidth: 360, minHeight: 300)
        #else
        .presentationDetents([.medium])
        #endif
    }

    #if os(iOS)
    private func wheel(_ name: String, value: Binding<Int>, range: ClosedRange<Int>, unit: String) -> some View {
        Picker(name, selection: value) {
            ForEach(Array(range), id: \.self) { Text("\($0) \(unit)").tag($0) }
        }
        .pickerStyle(.wheel)
        .labelsHidden()
        .accessibilityLabel(name.capitalized)
    }
    #endif
}

// MARK: - Helpers

enum CookFormat {
    static func length(_ seconds: UInt64) -> String {
        Duration.seconds(Int64(min(seconds, UInt64(Int64.max))))
            .formatted(.units(allowed: [.hours, .minutes, .seconds], width: .abbreviated))
    }

    static func quantity(_ quantity: String?, _ unit: String?) -> String {
        [quantity.map(KitchenNumerals.typographic), unit]
            .compactMap { $0?.isEmpty == false ? $0 : nil }
            .joined(separator: " ")
    }
}

/// Keeps the iPhone awake while cook mode is on screen.
enum KeepAwake {
    @MainActor static func set(_ on: Bool) {
        #if os(iOS)
        UIApplication.shared.isIdleTimerDisabled = on
        #endif
    }
}
