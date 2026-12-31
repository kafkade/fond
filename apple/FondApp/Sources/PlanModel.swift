import Foundation
import FondKit

/// Planned dates (#191): a calendar day stored as Gregorian `YYYY-MM-DD`
/// text, never a moment, so travel and daylight saving can't move a meal. The
/// only place the app converts between a device date and stored text; the week
/// itself comes from Rust. Conversions use an explicit Gregorian calendar,
/// never `Calendar.current`, which on a device set to the Buddhist or Japanese
/// calendar would write another year.
enum PlanDay {
    private static func gregorian(_ zone: TimeZone) -> Calendar {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = zone
        return calendar
    }

    /// The stored text for the day `date` falls on in `zone`.
    static func text(for date: Date, in zone: TimeZone = .autoupdatingCurrent) -> String {
        let c = gregorian(zone).dateComponents([.year, .month, .day], from: date)
        return String(format: "%04d-%02d-%02d", c.year ?? 0, c.month ?? 0, c.day ?? 0)
    }

    /// Today's stored text.
    static func today(now: Date = Date(), in zone: TimeZone = .autoupdatingCurrent) -> String {
        text(for: now, in: zone)
    }

    /// Noon on a stored day in `zone`, for display; `nil` unless `text` is a
    /// real `YYYY-MM-DD` date.
    static func date(_ text: String, in zone: TimeZone = .autoupdatingCurrent) -> Date? {
        let parts = text.split(separator: "-", omittingEmptySubsequences: false)
        guard parts.count == 3, parts[0].count == 4, parts[1].count == 2, parts[2].count == 2,
              let y = Int(parts[0]), let m = Int(parts[1]), let d = Int(parts[2]) else { return nil }
        let calendar = gregorian(zone)
        let components = DateComponents(year: y, month: m, day: d, hour: 12)
        guard let date = calendar.date(from: components) else { return nil }
        let back = calendar.dateComponents([.year, .month, .day], from: date)
        return back.year == y && back.month == m && back.day == d ? date : nil
    }

    /// The region's first day of the week, 1 (Sunday) to 7 (Saturday).
    static var firstWeekday: UInt8 { UInt8(clamping: Calendar.autoupdatingCurrent.firstWeekday) }

    // MARK: - Display, in the owner's own calendar and language

    static func weekday(_ text: String) -> String { format(text, .dateTime.weekday(.wide)) }
    static func shortWeekday(_ text: String) -> String { format(text, .dateTime.weekday(.abbreviated)) }
    static func narrowWeekday(_ text: String) -> String { format(text, .dateTime.weekday(.narrow)) }
    static func dayNumber(_ text: String) -> String { format(text, .dateTime.day()) }
    static func month(_ text: String) -> String { format(text, .dateTime.month(.wide).year()) }
    /// "Jan 8".
    static func short(_ text: String) -> String { format(text, .dateTime.month(.abbreviated).day()) }
    /// "Tuesday, January 5", for VoiceOver.
    static func spoken(_ text: String) -> String {
        format(text, .dateTime.weekday(.wide).month(.wide).day())
    }

    /// "Jan 3 – 9" for a week.
    static func range(_ first: String, _ last: String) -> String {
        guard let from = date(first), let to = date(last) else { return "" }
        return (from..<to).formatted(.interval.month(.abbreviated).day())
    }

    private static func format(_ text: String, _ style: Date.FormatStyle) -> String {
        date(text).map { $0.formatted(style) } ?? text
    }
}

extension MealDto: @retroactive CaseIterable, @retroactive Identifiable {
    public static var allCases: [MealDto] { [.breakfast, .lunch, .dinner, .snack] }
    public var id: Self { self }

    var title: String {
        switch self {
        case .breakfast: "Breakfast"
        case .lunch: "Lunch"
        case .dinner: "Dinner"
        case .snack: "Snack"
        }
    }
}

extension PlanMealDto {
    /// The meal's name; stored text an import or a newer build wrote, as it is.
    var title: String { meal?.title ?? key.capitalized }
}

extension PlanDayDto: @retroactive Identifiable {
    public var id: String { date }
    var entryCount: Int { meals.reduce(0) { $0 + $1.entries.count } }
}

/// The meal plan (#191, R-13): one ongoing calendar, shown a week at a time.
/// Owned by `LibraryModel`, so every call runs in the library's session: off
/// the main thread, admitted under its lock, and dropped on relock.
@MainActor
final class PlanModel: ObservableObject {
    /// What the last remove or move changed, for Undo. Only IDs and where an
    /// entry was: no text but the title shown in the notice.
    struct Undo: Equatable {
        enum Change: Equatable {
            case added(String)
            case removed([String])
            case moved(id: String, from: PlanSlotDto)
        }

        let change: Change
        let message: String
    }

    /// The day the shown week contains, and on iPhone the day shown.
    @Published private(set) var day: String
    @Published private(set) var today: String
    @Published private(set) var week: PlanWeekDto?
    /// Every visible recipe, for the board's list and photos.
    @Published private(set) var recipes: [VaultRecipeSummaryDto] = []
    @Published private(set) var loaded = false
    @Published var undo: Undo?

    private unowned let library: LibraryModel
    private var request = 0
    /// Tests set the clock and zone.
    var now: () -> Date = Date.init
    var zone: TimeZone = .autoupdatingCurrent
    var firstWeekday: UInt8 = PlanDay.firstWeekday

    init(library: LibraryModel) {
        self.library = library
        let today = PlanDay.today()
        self.today = today
        self.day = today
    }

    // MARK: - The shown week

    var days: [PlanDayDto] { week?.days ?? [] }
    var shownDay: PlanDayDto? { days.first { $0.date == day } }
    var isThisWeek: Bool { days.contains { $0.date == today } }
    var title: String { days.first.map { PlanDay.month($0.date) } ?? "" }
    var range: String {
        guard let first = days.first?.date, let last = days.last?.date else { return "" }
        return PlanDay.range(first, last)
    }

    /// Meals this week from today on: what Add to Groceries would review.
    var mealsFromToday: Int {
        days.filter { $0.date >= today }.reduce(0) { $0 + $1.entryCount }
    }

    func recipe(_ id: String) -> VaultRecipeSummaryDto? { recipes.first { $0.id == id } }

    /// Relock: forget the plan and what could be undone; open on today next
    /// time.
    func lockDown() {
        request += 1
        week = nil
        recipes = []
        undo = nil
        loaded = false
        today = PlanDay.today(now: now(), in: zone)
        day = today
    }

    func reload() {
        request += 1
        let current = request
        let (day, first) = (self.day, firstWeekday)
        Task { [weak self] in
            guard let self else { return }
            let found = try? await library.perform { vault, _ in
                (try vault.planWeek(day: day, firstWeekday: first), try vault.listRecipes(tag: nil))
            }
            guard let (week, recipes) = found, current == request else { return }
            self.week = week
            self.recipes = recipes
            loaded = true
        }
    }

    /// Show the day (and its week).
    func show(_ day: String) {
        guard day != self.day else { return }
        let sameWeek = days.contains { $0.date == day }
        self.day = day
        if !sameWeek { reload() }
    }

    /// Whether the shown day's week has loaded: changing week before then
    /// would step from the week before it.
    private var settled: Bool { days.contains { $0.date == day } }

    func previousWeek() { if settled, let d = week?.previous { show(shiftedDay(to: d)) } }
    func nextWeek() { if settled, let d = week?.next { show(shiftedDay(to: d)) } }
    func showToday() { show(today) }

    /// In another week, keep the same weekday shown. `target` is that week's
    /// first day.
    private func shiftedDay(to target: String) -> String {
        guard let index = days.firstIndex(where: { $0.date == day }), let first = PlanDay.date(target, in: zone)
        else { return target }
        var gregorian = Calendar(identifier: .gregorian)
        gregorian.timeZone = zone
        guard let moved = gregorian.date(byAdding: .day, value: index, to: first) else { return target }
        return PlanDay.text(for: moved, in: zone)
    }

    /// The date changed (midnight, or back from the background): today moves,
    /// and a plan left on the old today follows it.
    func refreshToday() {
        let fresh = PlanDay.today(now: now(), in: zone)
        guard fresh != today else { return }
        let followed = day == today
        today = fresh
        if followed { show(fresh) }
    }

    // MARK: - Changes

    /// Plan a recipe. `nil` when the library locked first.
    @discardableResult
    func add(_ recipe: String, on date: String, meal: MealDto) async throws -> String? {
        try await change { try $0.planAdd(recipe: recipe, date: date, meal: meal) }
    }

    /// Plan a recipe from the week grid; Undo takes it off again.
    func addWithUndo(_ recipe: String, title: String, on date: String, meal: MealDto) async throws {
        guard let id = try await add(recipe, on: date, meal: meal) else { return }
        let when = date == today ? "today" : PlanDay.weekday(date)
        undo = Undo(change: .added(id), message: "\(title) planned for \(when), \(meal.title.lowercased()).")
    }

    func remove(_ entry: PlanEntryDto) async throws {
        guard let ids = try await change({ try $0.planRemove(ids: [entry.id]) }), !ids.isEmpty else { return }
        undo = Undo(change: .removed(ids), message: "\(entry.title) removed.")
    }

    /// Move an entry; Undo puts it back where it was.
    func move(_ entry: PlanEntryDto, to date: String, meal: MealDto) async throws {
        guard let was = try await change({ try $0.planMove(id: entry.id, date: date, meal: meal) }),
              let from = was else { return }
        let when = date == today ? "today" : PlanDay.weekday(date)
        undo = Undo(change: .moved(id: entry.id, from: from), message: "\(entry.title) moved to \(when).")
    }

    func undoLast() async throws {
        guard let undo else { return }
        self.undo = nil
        do {
            switch undo.change {
            case .added(let id): try await change { try $0.planRemove(ids: [id]) }
            case .removed(let ids): try await change { try $0.planRestore(ids: ids) }
            case .moved(let id, let slot): try await change { try $0.planMoveBack(id: id, slot: slot) }
            }
        } catch {
            self.undo = undo
            throw error
        }
    }

    /// One plan write in the current session, then the week reloads.
    @discardableResult
    private func change<T>(_ work: @escaping @Sendable (FondVault) throws -> T) async throws -> T? {
        guard let session = library.currentSession, library.isLive(session) else { return nil }
        let value = try await library.perform(in: session) { vault, session in
            try session.admit { try work(vault) }
        }
        if library.isLive(session) { reload() }
        return value ?? nil
    }
}

extension PlanModel {
    /// The days Add to Groceries reviews: from the later of today and the
    /// week's first day to its last. `nil` for a past week or one with
    /// nothing planned from today on.
    var reviewRange: (from: String, to: String)? {
        guard let first = days.first?.date, let last = days.last?.date, last >= today, mealsFromToday > 0
        else { return nil }
        return (max(first, today), last)
    }

    /// Where each entry of the shown week is, for the review's "Today, Sat".
    var entryDates: [String: String] {
        var out: [String: String] = [:]
        for day in days { for meal in day.meals { for e in meal.entries { out[e.id] = day.date } } }
        return out
    }
}

/// The week's grocery review (#191, D3-A): every planned recipe from today on,
/// as one list. What the pantry doesn't cover starts selected; recipes already
/// on the list start left out. Tied to the session it opened in, so a relock
/// can never add to the next one.
@MainActor
final class PlanReviewModel: ObservableObject {
    enum Phase: Equatable {
        case loading
        case ready
        case unavailable(String)
    }

    @Published private(set) var phase: Phase = .loading
    @Published private(set) var review: PlanReviewDto?
    /// The plan or a recipe changed since the review was shown; nothing was
    /// added.
    @Published private(set) var refreshed = false
    @Published private(set) var adding = false
    @Published var tooLarge = false
    @Published var failed = false

    let from: String
    let to: String
    /// Entry ID → its date, from the week on screen.
    let dates: [String: String]
    let today: String
    private let library: LibraryModel
    private let session: LibrarySession?
    private var choices: [String: PlanChoiceDto] = [:]
    /// Lines the owner turned on or off, by key, so a reload keeps them.
    private var overrides: [String: Bool] = [:]

    init(library: LibraryModel, from: String, to: String, dates: [String: String], today: String) {
        self.library = library
        self.from = from
        self.to = to
        self.dates = dates
        self.today = today
        session = library.currentSession
    }

    var recipes: [PlanReviewRecipeDto] { review?.recipes ?? [] }
    var lines: [PlanReviewLineDto] { review?.lines ?? [] }
    var toBuy: [PlanReviewLineDto] { lines.filter { $0.section == .toBuy } }
    var inPantry: [PlanReviewLineDto] { lines.filter { $0.section == .inPantry } }
    var optional: [PlanReviewLineDto] { lines.filter { $0.section == .optional } }
    var included: [PlanReviewRecipeDto] { recipes.filter(\.included) }
    var leftOut: Int { recipes.count - included.count }

    func isSelected(_ line: PlanReviewLineDto) -> Bool { overrides[line.key] ?? line.selected }
    var selected: [PlanReviewLineDto] { lines.filter(isSelected) }

    func toggle(_ line: PlanReviewLineDto) { overrides[line.key] = !isSelected(line) }

    func setIncluded(_ recipe: PlanReviewRecipeDto, _ on: Bool) async {
        choices[recipe.id] = PlanChoiceDto(recipe: recipe.id, included: on, servings: choices[recipe.id]?.servings)
        await load()
    }

    func setServings(_ recipe: PlanReviewRecipeDto, _ servings: UInt32) async {
        guard servings >= 1 else { return }
        choices[recipe.id] = PlanChoiceDto(recipe: recipe.id, included: choices[recipe.id]?.included, servings: servings)
        await load()
    }

    /// "Planned twice · Today, Sat", "Wednesday", or why it's left out.
    func detail(_ recipe: PlanReviewRecipeDto) -> String {
        if let problem = recipe.problem {
            return problem == .noIngredients ? "Lists no ingredients" : "Its ingredients couldn’t be read"
        }
        if recipe.onList, !recipe.included { return "Already on your list" }
        let dated = recipe.entries.compactMap { dates[$0] }.sorted()
        let when = dated.map { day in
            day == today ? "Today" : dated.count == 1 ? PlanDay.weekday(day) : PlanDay.shortWeekday(day)
        }.joined(separator: ", ")
        let times = recipe.entries.count
        let planned = times == 2 ? "Planned twice" : times > 2 ? "Planned \(times) times" : nil
        return [planned, when.isEmpty ? nil : when].compactMap { $0 }.joined(separator: " · ")
    }

    func load() async {
        guard let session else { return phase = .unavailable("The library is locked.") }
        let (from, to, choices) = (from, to, Array(choices.values))
        do {
            guard let found = try await library.perform(in: session, { vault, _ in
                try vault.planGroceryReview(from: from, to: to, choices: choices)
            }) else { return }
            review = found
            phase = found.recipes.isEmpty ? .unavailable("Nothing is planned from today on.") : .ready
        } catch {
            phase = .unavailable("The plan couldn’t be read.")
        }
    }

    /// Add the selected lines as one change. Returns how many lines were
    /// added, or `nil` when nothing was (stale, too large, or failed).
    func add() async -> Int? {
        guard let session, let review, phase == .ready, !adding else { return nil }
        let keys = selected.map(\.key)
        guard !keys.isEmpty else { return nil }
        adding = true
        defer { adding = false }
        do {
            let outcome = try await library.perform(in: session) { vault, session in
                try session.admit { try vault.planAddToGroceries(review: review, selected: keys) }
            } ?? nil
            switch outcome {
            case .added?:
                library.groceries.reload()
                return keys.count
            case .stale?:
                refreshed = true
                await load()
            case nil:
                break
            }
        } catch FondError.TooLarge {
            tooLarge = true
        } catch {
            failed = true
        }
        return nil
    }
}
