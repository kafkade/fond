import Combine
import Foundation
import FondKit

/// The one cook in progress, app-wide (J5: one recipe at a time).
///
/// While the vault is locked it keeps only what isn't recipe content: the
/// recipe's ID and revision, the serve choice, the step the cook is on, the
/// scale, and the timers (which carry no recipe text). The plan itself, with
/// the title and steps, is read again after unlock and dropped on lock.
@MainActor
final class CookSessionModel: ObservableObject {
    enum Serve: Equatable {
        case asap
        case at(Date)
    }

    enum Phase: Equatable {
        case plan
        case cooking(step: Int)
        case finished
    }

    enum PlanState {
        case idle
        case loading
        case ready(CookPlanDto)
        /// Edited while cooking; step positions no longer apply.
        case changed
        /// Deleted while cooking.
        case missing
        case failed(String)
    }

    @Published private(set) var recipeID: String?
    @Published private(set) var serve: Serve = .asap
    @Published private(set) var phase: Phase = .plan
    @Published private(set) var planState: PlanState = .idle
    /// The cook screen should be on screen (iPhone cover, Mac window). Kept
    /// through a relock so the cook comes straight back after Face ID.
    @Published var presented = false
    /// The iPhone/iPad scene that shows the cook screen.
    @Published private(set) var ownerScene: String?
    private(set) var startedAt: Date?
    /// When the cook reached its finish (kept if the cook goes back to the
    /// steps and finishes again).
    private(set) var finishedAt: Date?
    /// The furthest step reached, and the step count then (for the log).
    private(set) var furthestStep = 0
    private(set) var stepsTotal: Int?
    /// The ID this cook is logged under, chosen once (#183): logging again,
    /// after a relock or a retry, writes nothing new.
    private(set) var logID: String?
    @Published private(set) var logged = false
    /// Bumped when the plan must be read again; the cook screen loads on it.
    @Published private(set) var loadToken = 0
    /// A newer plan is being read; the one shown stays until it arrives.
    @Published private(set) var reloading = false
    /// The serve choice the shown plan was made for.
    private var planServe: Serve?
    /// The library's change token when the shown plan was read.
    private(set) var planLibraryToken: Int?

    /// The revision being cooked, fixed once cooking starts.
    private(set) var revision: String?
    private(set) var scale: ScaleFactorDto?
    private(set) var smart = false
    /// Bumped by everything that makes an in-flight plan load stale.
    private var request = 0

    // MARK: Pantry offer (#189, US3)

    /// One in-stock pantry item that went into the cooked version, with the
    /// stock it had when the offer was shown (the update is applied only if
    /// it still has it).
    struct PantryOfferItem: Identifiable, Equatable {
        let id: String
        let name: String
        let seenPresent: Bool
        let seenQty: String?
        let unit: String?
        var selected = false
        /// What's left, typed by the owner; empty keeps the quantity.
        var left = ""

        /// "1 head", "½ bottle", or `nil` without a quantity.
        var shownQuantity: String? {
            guard let seenQty, !seenQty.isEmpty else { return nil }
            return KitchenNumerals.typographic([seenQty, unit].compactMap { $0 }.joined(separator: " "))
        }
    }

    /// The offer after cooking: the items, none selected, built in one
    /// library session and only ever applied there. Never stored.
    struct PantryOffer: Equatable {
        var items: [PantryOfferItem]
        /// The pantry changed after the offer was shown; it was read again.
        var reloaded = false
        let session: LibrarySession

        static func == (a: PantryOffer, b: PantryOffer) -> Bool {
            a.items == b.items && a.reloaded == b.reloaded && a.session === b.session
        }
    }

    @Published var pantryOffer: PantryOffer?
    /// What the confirmed update changed, for one line on the finish screen.
    @Published private(set) var pantryApplied: String?
    /// Why nothing was saved (the pantry changed, or the save failed); shown
    /// with or without rows until the owner acts again.
    @Published private(set) var pantryNotice: String?
    @Published private(set) var applyingPantry = false
    /// Bumped by everything that makes an in-flight offer stale.
    private var offerRequest = 0
    /// Off once another library replaced the one this cook started in: its
    /// pantry is not the one the cook used.
    private var pantryEligible = true

    static let staleNotice = "Your pantry changed while this was open, so nothing was saved. Here it is again; check and mark out again."
    static let failedNotice = "Your pantry couldn’t be updated. Try again."

    let alerts: TimerAlerts
    let timers: KitchenTimerModel
    private let clock: () -> Date
    private var cancellables = Set<AnyCancellable>()

    init(alerts: TimerAlerts? = nil, clock: @escaping () -> Date = Date.init) {
        let alerts = alerts ?? TimerAlerts(center: nil, clock: clock)
        self.alerts = alerts
        self.clock = clock
        timers = KitchenTimerModel(alerts: alerts, clock: clock)
        // Views observing the session redraw with the timers' ticks.
        timers.objectWillChange
            .sink { [weak self] in self?.objectWillChange.send() }
            .store(in: &cancellables)
    }

    var isActive: Bool { recipeID != nil }

    var plan: CookPlanDto? {
        if case .ready(let plan) = planState { return plan }
        return nil
    }

    var isLoading: Bool {
        if case .loading = planState { return true }
        return false
    }

    /// Start Cooking applies to the plan on screen only when it is current.
    var canStart: Bool {
        phase == .plan && !(plan?.steps.isEmpty ?? true) && !reloading && planServe == serve
    }

    /// `canStart`, and the plan was read after the library's last change.
    func canStart(in library: LibraryModel) -> Bool {
        canStart && planLibraryToken == library.changeToken
    }

    var currentStep: Int? {
        if case .cooking(let step) = phase { return step }
        return nil
    }

    // MARK: - Lifecycle

    /// Start planning `recipeID`, scaled as on its card. The caller has
    /// already confirmed ending a cook of another recipe.
    func begin(recipeID: String, scale: ScaleFactorDto?, smart: Bool, scene: String?) {
        if self.recipeID != recipeID {
            end()
            self.recipeID = recipeID
            self.scale = scale
            self.smart = smart
        } else if phase == .plan, scale != self.scale || smart != self.smart {
            // Re-planning the same recipe picks up the card's current scale;
            // the plan on screen is stale until it is read again.
            self.scale = scale
            self.smart = smart
            planServe = nil
            request += 1
            loadToken += 1
        }
        claim(scene: scene)
    }

    /// Show the cook screen in `scene` (any scene can take it over).
    func claim(scene: String?) {
        if ownerScene != scene { request += 1 }
        ownerScene = scene
        presented = true
    }

    /// Leave the cook screen; the cook and its timers carry on.
    func hide() { presented = false }

    func setServe(_ serve: Serve) {
        guard phase == .plan, serve != self.serve else { return }
        self.serve = serve
        request += 1
        loadToken += 1
    }

    /// Begin cooking at the first step. "As soon as possible" is fixed to now.
    func start(in library: LibraryModel) {
        guard canStart(in: library) else { return }
        startedAt = clock()
        revision = plan?.revision
        phase = .cooking(step: 0)
        request += 1
        // Fix "as soon as possible" to the moment cooking began.
        if serve == .asap { loadToken += 1 }
    }

    /// Read the plan again (the library changed).
    func refreshPlan() {
        guard isActive else { return }
        loadToken += 1
    }

    func go(to step: Int) {
        guard phase != .plan, let count = plan?.steps.count, count > 0 else { return }
        let step = min(max(0, step), count - 1)
        phase = .cooking(step: step)
        furthestStep = max(furthestStep, step)
    }

    func next() {
        guard let step = currentStep, let count = plan?.steps.count else { return }
        if step + 1 < count {
            phase = .cooking(step: step + 1)
            furthestStep = max(furthestStep, step + 1)
        } else {
            reachFinish()
        }
    }

    private func reachFinish() {
        phase = .finished
        if finishedAt == nil { finishedAt = clock() }
        if let count = plan?.steps.count { stepsTotal = count }
        if logID == nil { logID = newRecordId() }
    }

    /// Everything needed to log this cook, captured when the owner opens
    /// the log sheet, so a late save never lands on a different cook.
    struct LogTicket {
        let recipeID: String
        let logID: String
        let input: CookLogInputDto
        let session: LibrarySession?
    }

    func logTicket(in library: LibraryModel) -> LogTicket? {
        guard let recipeID, let logID, let startedAt else { return nil }
        let finished = finishedAt ?? clock()
        let total = stepsTotal.map { UInt32(min($0, 9999)) }
        let done = total.map { min(UInt32(furthestStep + 1), $0) }
        return LogTicket(
            recipeID: recipeID, logID: logID,
            input: CookLogInputDto(
                started: Self.seconds(startedAt),
                finished: max(Self.seconds(finished), Self.seconds(startedAt)),
                stepsDone: done, stepsTotal: total, notes: nil),
            session: library.currentSession)
    }

    /// Log the cook a ticket names (once; a repeat writes nothing). `false`
    /// when its library session has ended. Marks the cook logged only if it is
    /// still the one in progress.
    func logCook(_ ticket: LogTicket, note: String?, using library: LibraryModel) async throws -> Bool {
        guard let session = ticket.session else { return false }
        var input = ticket.input
        input.notes = note
        let result = try await library.journalChange(in: session) {
            try $0.logCook(id: ticket.logID, recipe: ticket.recipeID, input: input)
        }
        guard result != nil else { return false }
        if logID == ticket.logID { logged = true }
        return true
    }

    /// Log this cook now (tests and callers without a sheet).
    func logCook(note: String?, using library: LibraryModel) async throws -> Bool {
        guard let ticket = logTicket(in: library) else { return false }
        return try await logCook(ticket, note: note, using: library)
    }

    // MARK: - Pantry offer

    /// Build the pantry offer for the version that was cooked, once the cook
    /// is finished: the in-stock items that cover its ingredients, in recipe
    /// order, none selected. No offer when nothing matched, the plan is gone,
    /// the recipe changed (fond can't tell which version was cooked), or the
    /// library was replaced since the cook started. The latest call wins; a
    /// reply for a plan that has since changed is dropped.
    func preparePantryOffer(using library: LibraryModel, notice: String? = nil) async {
        offerRequest += 1
        let current = offerRequest
        guard pantryEligible, phase == .finished, pantryApplied == nil,
              let recipeID, let revision, plan?.revision == revision,
              let session = library.currentSession else {
            pantryOffer = nil
            return
        }
        let found = try? await library.perform(in: session) { vault, _ -> [PantryOfferItem] in
            guard case .coverage(let coverage) = try vault.pantryCoverage(recipe: recipeID, expectedRevision: revision)
            else { return [] }
            let matched = coverage.ingredients.compactMap(\.matchedId)
            guard !matched.isEmpty else { return [] }
            let items = Dictionary(
                try vault.pantryItems(includeDeleted: false).map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
            var seen = Set<String>()
            return matched.compactMap { id in
                guard seen.insert(id).inserted, let item = items[id], item.present else { return nil }
                return PantryOfferItem(
                    id: item.id, name: item.name, seenPresent: item.present, seenQty: item.qty, unit: item.unit)
            }
        }
        guard current == offerRequest, library.isLive(session), stillOffering(recipeID, revision) else { return }
        if notice != nil { pantryNotice = notice }
        if let found, !found.isEmpty {
            pantryOffer = PantryOffer(items: found, reloaded: notice != nil, session: session)
        } else {
            pantryOffer = nil
        }
    }

    /// The finished cook of `recipeID` at `revision` can still be offered.
    private func stillOffering(_ recipeID: String, _ revision: String) -> Bool {
        pantryEligible && phase == .finished && pantryApplied == nil
            && recipeID == self.recipeID && revision == self.revision && plan?.revision == revision
    }

    /// Apply the selected items as one change. `Stale` (something changed
    /// since it was shown) writes nothing and reads the offer again; a failed
    /// save keeps the offer to try again; an ended session drops it.
    func applyPantryOffer(using library: LibraryModel) async {
        guard let offer = pantryOffer, !applyingPantry, let recipeID, let revision,
              stillOffering(recipeID, revision) else { return }
        let chosen = offer.items.filter(\.selected)
        guard !chosen.isEmpty else { return }
        let changes = chosen.map { item in
            let left = item.left.trimmingCharacters(in: .whitespacesAndNewlines)
            return PantryChangeDto(
                id: item.id, seenPresent: item.seenPresent, seenQty: item.seenQty,
                qty: left.isEmpty ? .keep : .set(text: left))
        }
        offerRequest += 1
        let current = offerRequest
        applyingPantry = true
        pantryNotice = nil
        defer { applyingPantry = false }
        let outcome: PantryUpdateDto?
        do {
            outcome = try await library.pantry.applyUpdate(changes, in: offer.session)
        } catch {
            guard current == offerRequest, library.isLive(offer.session) else { return }
            pantryNotice = Self.failedNotice
            return
        }
        guard current == offerRequest else { return }
        switch outcome {
        case .applied?:
            pantryOffer = nil
            pantryApplied = Self.appliedText(chosen)
        case .stale?:
            await preparePantryOffer(using: library, notice: Self.staleNotice)
        case nil:
            // The library locked or was replaced: the offer is gone with it.
            pantryOffer = nil
        }
    }

    /// "Garlic is marked out in your pantry, with 2 cloves left." or
    /// "3 items are marked out in your pantry."
    static func appliedText(_ items: [PantryOfferItem]) -> String {
        guard items.count == 1, let item = items.first else {
            return "\(items.count) items are marked out in your pantry."
        }
        let left = item.left.trimmingCharacters(in: .whitespacesAndNewlines)
        return left.isEmpty
            ? "\(item.name) is marked out in your pantry."
            : "\(item.name) is marked out in your pantry, with \(left) left."
    }

    /// Select or unselect an offered item (by ID, so a reloaded offer never
    /// gets another item's choice).
    func togglePantryItem(_ id: String) {
        guard let index = pantryOffer?.items.firstIndex(where: { $0.id == id }) else { return }
        pantryOffer?.items[index].selected.toggle()
    }

    func setPantryLeft(_ id: String, _ text: String) {
        guard let index = pantryOffer?.items.firstIndex(where: { $0.id == id }) else { return }
        pantryOffer?.items[index].left = text
    }

    private func dropPantryOffer() {
        offerRequest += 1
        pantryOffer = nil
        pantryApplied = nil
        pantryNotice = nil
        applyingPantry = false
    }

    /// The cooked version is no longer the shown one: no offer, and any
    /// read in flight is dropped.
    private func invalidatePantryOffer() {
        offerRequest += 1
        pantryOffer = nil
    }

    /// Another library replaced the one this cook started in (restore or a
    /// fresh library): its pantry offer, and any later one, would describe a
    /// pantry the cook didn't use.
    func libraryReplaced() {
        dropPantryOffer()
        pantryEligible = false
    }

    func back() {
        guard let step = currentStep, step > 0 else { return }
        phase = .cooking(step: step - 1)
    }

    func finish() {
        guard isActive else { return }
        reachFinish()
    }

    /// Back to planning with the recipe as it is now (after it changed).
    func startOver() {
        timers.detachFromSteps()
        revision = nil
        startedAt = nil
        finishedAt = nil
        furthestStep = 0
        stepsTotal = nil
        logID = nil
        logged = false
        dropPantryOffer()
        pantryEligible = true
        phase = .plan
        planState = .loading
        planServe = nil
        request += 1
        loadToken += 1
    }

    /// End the cook: stop its timers and forget it.
    func end() {
        timers.stopAll()
        recipeID = nil
        revision = nil
        scale = nil
        smart = false
        serve = .asap
        phase = .plan
        planState = .idle
        planServe = nil
        reloading = false
        presented = false
        ownerScene = nil
        startedAt = nil
        finishedAt = nil
        furthestStep = 0
        stepsTotal = nil
        logID = nil
        logged = false
        dropPantryOffer()
        pantryEligible = true
        request += 1
    }

    /// On relock: drop the plan (titles, steps, ingredients); keep the cook.
    /// The pantry offer belongs to the library session that just ended.
    func dropPlanForLock() {
        planState = .idle
        planServe = nil
        reloading = false
        offerRequest += 1
        pantryOffer = nil
        pantryNotice = nil
        applyingPantry = false
        request += 1
    }

    // MARK: - Loading the plan

    /// Whether the plan needs (re)loading.
    var needsPlan: Bool {
        guard isActive else { return false }
        switch planState {
        case .idle, .loading: return true
        default: return false
        }
    }

    /// Load the plan for the current choices. Only the latest request applies.
    func load(using library: LibraryModel) async {
        guard let recipeID else { return }
        request += 1
        let current = request
        if plan == nil { planState = .loading }
        reloading = true
        let requestedServe = serve
        let libraryToken = library.changeToken
        let now = clock()
        let serveDto: CookServeDto
        switch (phase, serve) {
        case (.plan, .asap):
            serveDto = .asap(now: Self.seconds(now))
        case (_, .asap):
            serveDto = .asap(now: Self.seconds(startedAt ?? now))
        case (_, .at(let date)):
            serveDto = .at(serveAt: Self.seconds(date))
        }
        let expected = phase == .plan ? nil : revision
        let scale = scale, smart = smart
        do {
            let outcome = try await library.cookPlan(
                recipeID, expected: expected, serve: serveDto, scale: scale, rules: smart)
            guard current == request, recipeID == self.recipeID else { return }
            reloading = false
            guard let outcome else {
                // The library session isn't open (locked); load after unlock.
                planState = .idle
                return
            }
            apply(outcome)
            planServe = requestedServe
            planLibraryToken = libraryToken
        } catch {
            guard current == request, recipeID == self.recipeID else { return }
            reloading = false
            planState = .failed(LibraryModel.describe(error))
        }
    }

    func apply(_ outcome: CookPlanOutcomeDto) {
        switch outcome {
        case .plan(let plan):
            planState = .ready(plan)
            if case .cooking(let step) = phase, step >= plan.steps.count {
                phase = .cooking(step: max(0, plan.steps.count - 1))
            }
        case .changed:
            planState = .changed
            timers.detachFromSteps()
            invalidatePantryOffer()
        case .missing:
            planState = .missing
            timers.detachFromSteps()
            invalidatePantryOffer()
        }
    }

    // MARK: - Timers

    /// What to call a timer: the label the owner typed, the step's timer
    /// name, or "Step 3" while a plan is open, else "Timer 2".
    func label(for timer: KitchenTimer) -> String {
        let typed = timer.label.trimmingCharacters(in: .whitespacesAndNewlines)
        if !typed.isEmpty { return typed }
        guard let plan, let source = timer.source, Int(source.step) < plan.steps.count else {
            return timer.genericLabel
        }
        let step = plan.steps[Int(source.step)]
        if let index = source.timer, index < step.timers.count,
           let name = step.timers[index].name, !name.isEmpty {
            return name.prefix(1).uppercased() + name.dropFirst()
        }
        return "Step \(source.step + 1)"
    }

    func startTimer(step: UInt32, timer: Int?, seconds: UInt64) {
        guard let seconds = Int(exactly: seconds), seconds > 0 else { return }
        let source = KitchenTimer.Source(step: step, timer: timer)
        guard !timers.hasLiveTimer(for: source) else { return }
        timers.start(seconds: seconds, source: source)
    }

    func startFreeTimer(seconds: Int, label: String) {
        timers.start(seconds: seconds, label: label)
    }

    // MARK: - Helpers

    static func seconds(_ date: Date) -> Int64 { Int64(date.timeIntervalSince1970.rounded(.down)) }

    static func date(_ seconds: Int64) -> Date { Date(timeIntervalSince1970: TimeInterval(seconds)) }

    /// The card's scale choice as an FFI factor (`nil` when unscaled).
    static func factor(_ choice: ScaleMemory.Choice?, originalServings: Int?) -> ScaleFactorDto? {
        guard let choice else { return nil }
        if let original = originalServings, let servings = choice.servings {
            return servings == original ? nil : .toServings(servings: UInt32(servings))
        }
        return choice.factor == 1 ? nil : .multiplier(value: choice.factor)
    }
}
