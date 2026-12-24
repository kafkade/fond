import Foundation
import FondKit

/// The grocery list (#190, R-12): lines to buy by store aisle, then what's in
/// the cart. Owned by `LibraryModel`, so every call runs in the library's
/// session: off the main thread, admitted under its lock, and dropped on
/// relock.
@MainActor
final class GroceryModel: ObservableObject {
    /// What the last delete, clear, or recipe removal took off the list, for
    /// Undo. Only IDs: no text is kept.
    struct Undo: Equatable {
        let ids: [String]
        /// Rows it took off, as the list counts them: one row can hold several
        /// recipes' amounts.
        let lines: Int
        let cleared: Bool

        var message: String {
            let items = lines == 1 ? "1 item" : "\(lines) items"
            return "\(items) \(cleared ? "cleared" : "deleted")."
        }
    }

    @Published private(set) var list = GroceryListDto(toBuy: [], inCart: [], hidden: 0, recipes: [])
    @Published private(set) var loaded = false
    @Published var undo: Undo?

    private unowned let library: LibraryModel
    private var request = 0

    init(library: LibraryModel) {
        self.library = library
    }

    var isEmpty: Bool { list.toBuy.isEmpty && list.inCart.isEmpty }
    var toBuyCount: Int { list.toBuy.reduce(0) { $0 + $1.lines.count } }
    /// Every checked item on screen.
    var inCartIDs: [String] { list.inCart.flatMap(\.itemIDs) }

    /// "9 to buy · 3 in cart", leaving out what's zero.
    var summary: String {
        [toBuyCount > 0 ? "\(toBuyCount) to buy" : nil,
         list.inCart.isEmpty ? nil : "\(list.inCart.count) in cart"]
            .compactMap { $0 }.joined(separator: " · ")
    }

    /// The line holding this item: checking a line moves it, but its items keep
    /// their IDs.
    func line(containing id: String) -> GroceryLineDto? {
        (list.toBuy.flatMap(\.lines) + list.inCart).first { $0.itemIDs.contains(id) }
    }

    /// Relock: forget the list and what could be undone.
    func lockDown() {
        request += 1
        list = GroceryListDto(toBuy: [], inCart: [], hidden: 0, recipes: [])
        undo = nil
        loaded = false
    }

    func reload() {
        request += 1
        let current = request
        Task { [weak self] in
            guard let self else { return }
            let found = try? await library.perform { vault, _ in try vault.groceryList() }
            guard let found, current == request else { return }
            list = found
            loaded = true
        }
    }

    // MARK: - Changes

    /// Add an item to buy. `nil` when the library locked first.
    @discardableResult
    func add(name: String, quantity: String = "", unit: String = "") async throws -> String? {
        try await change { try $0.groceryAdd(item: GroceryNewDto(name: name, qty: quantity, unit: unit)) }
    }

    func edit(_ id: String, name: String? = nil, quantity: FieldEditDto = .keep, unit: FieldEditDto = .keep)
        async throws {
        try await change { try $0.groceryEdit(id: id, edit: GroceryEditDto(name: name, qty: quantity, unit: unit)) }
    }

    func setChecked(_ line: GroceryLineDto, _ checked: Bool) async throws {
        try await change { try $0.grocerySetChecked(ids: line.itemIDs, checked: checked) }
    }

    func move(_ line: GroceryLineDto, to aisle: AisleDto) async throws {
        try await change { try $0.groceryMove(ids: line.itemIDs, aisle: aisle) }
    }

    func delete(_ ids: [String]) async throws {
        let before = list
        offerUndo(try await change { try $0.groceryDelete(ids: ids) }, from: before, cleared: false)
    }

    /// Take everything a recipe added off the list.
    func removeRecipe(_ id: String) async throws {
        let before = list
        offerUndo(try await change { try $0.groceryRemoveRecipe(recipe: id) }, from: before, cleared: false)
    }

    func undoLast() async throws {
        guard let undo else { return }
        self.undo = nil
        do {
            try await change { try $0.groceryRestore(ids: undo.ids) }
        } catch {
            self.undo = undo
            throw error
        }
    }

    /// The pantry items that checked items match and that are out of stock.
    func restockCandidates(_ seen: [String], in session: LibrarySession) async throws -> [GroceryRestockDto]? {
        try await library.perform(in: session) { vault, _ in try vault.groceryRestockCandidates(seen: seen) }
    }

    /// Clear the seen checked items and restock the confirmed pantry items, as
    /// one change, in the session they were seen in.
    func clear(_ seen: [String], restock: [String], in session: LibrarySession) async throws -> GroceryClearDto? {
        let before = list
        let outcome = try await change(in: session) { try $0.groceryClearChecked(seen: seen, restock: restock) }
        if case .cleared(let ids)? = outcome {
            offerUndo(ids, from: before, cleared: true)
            if !restock.isEmpty { library.pantry.reload() }
        }
        return outcome
    }

    /// Add a recipe's reviewed ingredients, in the session they were reviewed
    /// in. Returns how many were added; `nil` when that session ended.
    func addFromRecipe(_ recipe: String, _ rows: [GroceryNewDto], in session: LibrarySession) async throws -> Int? {
        try await change(in: session) { try $0.groceryAddFromRecipe(recipe: recipe, rows: rows) }?.count
    }

    private func offerUndo(_ ids: [String]?, from before: GroceryListDto, cleared: Bool) {
        guard let ids, !ids.isEmpty else { return }
        let gone = Set(ids)
        let lines = (before.toBuy.flatMap(\.lines) + before.inCart).filter { !gone.isDisjoint(with: $0.itemIDs) }
        undo = Undo(ids: ids, lines: max(lines.count, 1), cleared: cleared)
    }

    /// One grocery write in the current session (or `session`), then the list
    /// reloads.
    @discardableResult
    private func change<T>(
        in requested: LibrarySession? = nil, _ work: @escaping @Sendable (FondVault) throws -> T
    ) async throws -> T? {
        guard let session = requested ?? library.currentSession, library.isLive(session) else { return nil }
        let value = try await library.perform(in: session) { vault, session in
            try session.admit { try work(vault) }
        }
        if library.isLive(session) { reload() }
        return value ?? nil
    }
}

/// Clearing the cart (D4-A): at once when nothing checked is out in the pantry,
/// otherwise after offering to restock. Each list view has its own, so another
/// window never shows this one's sheet.
@MainActor
final class GroceryClearFlow: ObservableObject {
    struct Offer: Identifiable {
        let id = UUID()
        let seen: [String]
        let session: LibrarySession
    }

    /// The sheet, while it's up.
    @Published var offer: Offer?
    @Published private(set) var candidates: [GroceryRestockDto] = []
    /// Pantry items the owner selected; none to begin with.
    @Published private(set) var selected: Set<String> = []
    /// The pantry changed while the sheet was up, so it was reloaded.
    @Published private(set) var refreshed = false
    @Published private(set) var working = false
    @Published var failed = false

    /// The offer still to be answered: dismissing the sheet clears without
    /// restocking.
    private var unanswered: Offer?
    private var groceries: GroceryModel?

    func start(_ groceries: GroceryModel, in session: LibrarySession?) async {
        guard let session, !working, offer == nil else { return }
        self.groceries = groceries
        let seen = groceries.inCartIDs
        guard !seen.isEmpty else { return }
        working = true
        defer { working = false }
        do {
            guard let found = try await groceries.restockCandidates(seen, in: session) else { return }
            if found.isEmpty {
                _ = try await groceries.clear(seen, restock: [], in: session)
            } else {
                candidates = found
                selected = []
                refreshed = false
                let next = Offer(seen: seen, session: session)
                unanswered = next
                offer = next
            }
        } catch {
            failed = true
        }
    }

    func toggle(_ id: String) {
        if selected.remove(id) == nil { selected.insert(id) }
    }

    /// Clear, and restock what's selected. If the pantry changed meanwhile,
    /// nothing is saved and the sheet shows what's out now.
    func confirm() async {
        guard let groceries, let answered = unanswered, !working else { return }
        working = true
        defer { working = false }
        do {
            let restock = candidates.map(\.pantryId).filter(selected.contains)
            let outcome = try await groceries.clear(answered.seen, restock: restock, in: answered.session)
            if case .stale? = outcome {
                let found = try await groceries.restockCandidates(answered.seen, in: answered.session) ?? []
                candidates = found
                selected.formIntersection(found.map(\.pantryId))
                refreshed = true
                return
            }
        } catch {
            failed = true
        }
        unanswered = nil
        offer = nil
    }

    /// The sheet went away. Without an answer, clear and leave the pantry.
    func dismissed() async {
        guard let groceries, let skipped = unanswered else { return }
        unanswered = nil
        do {
            _ = try await groceries.clear(skipped.seen, restock: [], in: skipped.session)
        } catch {
            failed = true
        }
    }
}

/// Reviewing a recipe's ingredients before they join the list (D3-A): what the
/// pantry doesn't cover is selected; nothing is added until confirmed.
@MainActor
final class GroceryReviewModel: ObservableObject {
    enum Phase: Equatable {
        case loading
        case ready
        /// The recipe was deleted, or couldn't be read.
        case unavailable(String)
    }

    struct Row: Identifiable {
        let id: Int
        let value: GroceryReviewRowDto
    }

    @Published private(set) var phase: Phase = .loading
    @Published private(set) var rows: [Row] = []
    @Published private(set) var selected: Set<Int> = []
    /// The recipe was edited after the card was drawn.
    @Published private(set) var refreshed = false
    @Published private(set) var adding = false
    @Published var failed = false

    let recipeID: String
    private let library: LibraryModel
    private let session: LibrarySession?
    private let revision: String
    private let scale: ScaleFactorDto?
    private let rules: Bool

    init(library: LibraryModel, recipeID: String, revision: String, scale: ScaleFactorDto?, rules: Bool) {
        self.library = library
        self.recipeID = recipeID
        self.revision = revision
        self.scale = scale
        self.rules = rules
        session = library.currentSession
    }

    var toBuy: [Row] { rows.filter { $0.value.matchedName == nil && !$0.value.optional } }
    var inPantry: [Row] { rows.filter { $0.value.matchedName != nil && !$0.value.optional } }
    var optional: [Row] { rows.filter(\.value.optional) }

    func load() async {
        do {
            var outcome = try await review(expecting: revision)
            if case .changed? = outcome {
                refreshed = true
                outcome = try await review(expecting: nil)
            }
            switch outcome {
            case .review(_, let found)?:
                rows = found.enumerated().map { Row(id: $0.offset, value: $0.element) }
                selected = Set(rows.filter(\.value.selected).map(\.id))
                phase = .ready
            case .missing?:
                phase = .unavailable("This recipe isn’t here anymore.")
            case .changed?, nil:
                phase = .unavailable("This recipe’s ingredients couldn’t be read.")
            }
        } catch {
            phase = .unavailable("This recipe’s ingredients couldn’t be read.")
        }
    }

    func toggle(_ id: Int) {
        if selected.remove(id) == nil { selected.insert(id) }
    }

    /// Add what's selected, as shown. Returns how many were added, or `nil`
    /// when nothing was.
    func add() async -> Int? {
        guard let session, phase == .ready, !selected.isEmpty, !adding else { return nil }
        adding = true
        defer { adding = false }
        let chosen = rows.filter { selected.contains($0.id) }.map {
            GroceryNewDto(name: $0.value.name, qty: $0.value.qty, unit: $0.value.unit)
        }
        do {
            return try await library.groceries.addFromRecipe(recipeID, chosen, in: session)
        } catch FondError.RecordNotFound {
            phase = .unavailable("This recipe isn’t here anymore.")
        } catch {
            failed = true
        }
        return nil
    }

    private func review(expecting: String?) async throws -> GroceryReviewOutcomeDto? {
        guard let session else { return nil }
        let (id, scale, rules) = (recipeID, scale, rules)
        return try await library.perform(in: session) { vault, _ in
            try vault.groceryReview(recipe: id, expectedRevision: expecting, scale: scale, rules: rules)
        }
    }
}

extension GroceryLineDto {
    var itemIDs: [String] { items.map(\.id) }
}

extension AisleDto {
    var title: String {
        switch self {
        case .produce: "Produce"
        case .meatSeafood: "Meat & Seafood"
        case .dairyEggs: "Dairy & Eggs"
        case .bakery: "Bakery"
        case .grainsPasta: "Grains & Pasta"
        case .canned: "Canned & Jarred"
        case .oilsVinegars: "Oils & Vinegars"
        case .spices: "Spices & Seasonings"
        case .condiments: "Condiments & Sauces"
        case .baking: "Baking"
        case .frozen: "Frozen"
        case .beverages: "Beverages"
        case .other: "Other"
        }
    }
}
