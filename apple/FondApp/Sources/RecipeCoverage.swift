import Combine
import FondKit
import Foundation

/// A recipe's pantry coverage (#189, FR-006) for the revision the screen
/// shows. It reloads by itself when the library or the pantry changes, and a
/// reply is published only if no newer request started and its session is
/// still live, so coverage never outlives a relock or a different revision.
@MainActor
final class RecipeCoverageModel: ObservableObject {
    /// Reads coverage of one revision in a session (`nil` once it ended).
    typealias Loader = @MainActor (LibrarySession, String, String) async throws -> PantryCoverageOutcomeDto?

    /// `nil` until a result for the current recipe and revision lands, and
    /// after relock, `Changed`, `Missing`, or an error.
    @Published private(set) var coverage: PantryCoverageDto?

    private unowned let library: LibraryModel
    private let load: Loader
    private var target: (recipeID: String, revision: String)?
    private var request = 0
    private var observers: Set<AnyCancellable> = []

    init(library: LibraryModel, load: Loader? = nil) {
        self.library = library
        self.load = load ?? { [unowned library] session, recipe, revision in
            try await library.perform(in: session) { vault, _ in
                try vault.pantryCoverage(recipe: recipe, expectedRevision: revision)
            }
        }
        // `@Published` emits before the value changes; reload on the next turn
        // so the request sees the new state.
        library.$changeToken.merge(with: library.pantry.$changeToken)
            .dropFirst(2)
            .receive(on: RunLoop.main)
            .sink { [weak self] _ in self?.reload() }
            .store(in: &observers)
    }

    /// Coverage for `revision` of `recipeID`, if that's what is shown.
    func coverage(recipeID: String, revision: String) -> PantryCoverageDto? {
        guard let target, target.recipeID == recipeID, target.revision == revision else { return nil }
        return coverage
    }

    /// Show coverage for `revision` of `recipeID`; does nothing if already.
    func show(recipeID: String, revision: String) {
        if let target, target.recipeID == recipeID, target.revision == revision { return }
        target = (recipeID, revision)
        coverage = nil
        reload()
    }

    func reload() {
        request += 1
        let current = request
        guard let target, let session = library.currentSession else {
            coverage = nil
            return
        }
        // A change that lands while this reads queues another reload; until
        // it runs, this reply is already out of date.
        let tokens = (library.changeToken, library.pantry.changeToken)
        Task { [weak self] in
            guard let self else { return }
            let outcome = try? await load(session, target.recipeID, target.revision)
            guard current == request, library.isLive(session),
                  tokens == (library.changeToken, library.pantry.changeToken) else { return }
            if case .coverage(let found)? = outcome, found.revision == target.revision {
                coverage = found
            } else {
                coverage = nil
            }
        }
    }
}

/// Lining coverage and scaled rows up with the displayed ingredients. Each
/// comes from its own read of the recipe, so it is used only when its
/// ingredients are the displayed ones, in order.
enum CoverageRows {
    /// Coverage per displayed ingredient, or `nil` when it isn't for them.
    static func marks(_ coverage: PantryCoverageDto?, for ingredients: [IngredientDto]) -> [IngredientCoverageDto]? {
        guard let coverage,
              same(coverage.ingredients.map { ($0.name, $0.optional) }, ingredients) else { return nil }
        return coverage.ingredients
    }

    /// Whether a scaling reply is for the displayed ingredients.
    static func matches(_ scaled: ScaledRecipeDto, _ ingredients: [IngredientDto]) -> Bool {
        same(scaled.ingredients.map { ($0.name, $0.optional) }, ingredients)
    }

    /// The pantry item's name when it reads differently from the ingredient
    /// ("from Rice" under "steamed rice"); `nil` for the same name.
    static func differentName(_ mark: IngredientCoverageDto) -> String? {
        guard let matched = mark.matchedName else { return nil }
        let fold = { (s: String) in s.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() }
        return fold(matched) == fold(mark.name) ? nil : matched
    }

    /// Shown under the summary while the pantry has no items.
    static let emptyPantryHint = "Your pantry is empty. Add what you have in Pantry to see what’s in stock."

    /// What VoiceOver reads for the summary, with the hint when it shows.
    static func summaryLabel(_ coverage: PantryCoverageDto, percent: UInt8, pantryEmpty: Bool) -> String {
        let label = "Pantry has \(coverage.covered) of \(coverage.total) ingredients in stock, \(percent) percent"
        return pantryEmpty ? "\(label). \(emptyPantryHint)" : label
    }

    private static func same(_ rows: [(String, Bool)], _ ingredients: [IngredientDto]) -> Bool {
        rows.count == ingredients.count
            && zip(rows, ingredients).allSatisfy { $0.0 == $1.name && $0.1 == $1.optional }
    }
}
