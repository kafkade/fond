import SwiftUI
import FondKit

/// A recipe as a kitchen card (fiche): a photo and two lines of story, then the
/// ingredients beside the method on a wide screen, stacked on a narrow one.
/// The servings control scales in place; changed quantities flash olive once,
/// and a rule-adjusted one carries an ember dot that explains itself.
struct RecipeView: View {
    let recipeID: String
    @EnvironmentObject private var library: LibraryModel
    @EnvironmentObject private var session: CookSessionModel
    @Environment(\.libraryActions) private var actions
    @Environment(\.dynamicTypeSize) private var typeSize
    @Environment(\.scaleMemory) private var scaleMemory
    @Environment(\.cookScene) private var cookScene
    #if os(macOS)
    @Environment(\.openWindow) private var openWindow
    #endif

    @State private var detail: VaultRecipeDetailDto?
    @State private var loadError: String?
    @State private var loaded = false
    @State private var hero: CGImage?
    @State private var width: CGFloat = 0
    @State private var height: CGFloat = 0
    @State private var confirmingSwitch = false
    @State private var titlePassed = false
    @State private var heroPhoto: VaultPhotoDto?
    @State private var heroHasLocation = false
    @State private var showingLocation = false
    /// Photos deleted with this recipe that can still come back (an
    /// interrupted two-step restore).
    @State private var restorable: UInt32 = 0
    /// The owner's notes, rating, and cooks (#183).
    @State private var journal: RecipeJournalDto?
    /// Rating writes run one at a time, in tap order.
    @State private var ratingWrite: Task<Void, Never>?
    @State private var ratingProblem: String?
    /// The rating the vault holds (the card may show a newer pending one).
    @State private var savedRating: UInt8?
    @State private var restoringPhotos = false
    /// How many ingredients just joined the grocery list (#190).
    @State private var addedToGroceries: Int?
    /// Add to Plan (#191): the week grid, then its Undo notice here.
    @State private var planning: PlanGridRequest?
    @State private var planned: String?

    var body: some View {
        content
            .environment(\.groceriesAdded, $addedToGroceries)
            .overlay(alignment: .bottom) {
                if let planned {
                    FloatingNotice(text: planned, action: "Undo") {
                        self.planned = nil
                        Task { try? await library.plan.undoLast() }
                    }
                } else if let count = addedToGroceries {
                    FloatingNotice(text: "\(count) \(count == 1 ? "item" : "items") added.", action: "Show List") {
                        addedToGroceries = nil
                        actions.showGroceries()
                    }
                }
            }
            .task(id: planned) {
                guard planned != nil else { return }
                try? await Task.sleep(for: .seconds(8))
                if !Task.isCancelled { planned = nil }
            }
            .sheet(item: $planning) { request in
                PlanWeekGrid(plan: library.plan, request: request) { planned = $0 }
                    .environmentObject(library)
            }
            .task(id: addedToGroceries) {
                guard addedToGroceries != nil else { return }
                try? await Task.sleep(for: .seconds(8))
                if !Task.isCancelled { addedToGroceries = nil }
            }
            .navigationTitle(detail?.parsed?.title ?? detail?.recipe.slug ?? "")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                // The large title lives in the card; the bar shows it only once
                // it has scrolled away.
                ToolbarItem(placement: .principal) {
                    Text(detail?.parsed?.title ?? "")
                        .font(.headline)
                        .opacity(titlePassed ? 1 : 0)
                        .accessibilityHidden(!titlePassed)
                }
            }
            #endif
            .toolbar {
                if detail != nil {
                    ToolbarItem(placement: .secondaryAction) {
                        Button("Edit", systemImage: "pencil") { actions.edit(recipeID) }
                            .help("Edit this recipe and its photos")
                    }
                }
                if let parsed = detail?.parsed {
                    ToolbarItem(placement: .secondaryAction) {
                        Button("Add to Plan", systemImage: "calendar.badge.plus") {
                            planning = PlanGridRequest(mode: .add(recipe: recipeID, title: parsed.title))
                        }
                        .help("Plan \(parsed.title) for a day and meal")
                    }
                }
                if let parsed = detail?.parsed {
                    ToolbarItem(placement: .primaryAction) {
                        Button(cookingThis ? "Return to Cooking" : "Start Cooking", systemImage: "flame") {
                            startCooking()
                        }
                            #if os(macOS)
                            .labelStyle(.titleAndIcon)
                            #endif
                            .keyboardShortcut("r", modifiers: .command)
                            .help("Plan the timeline and cook \(parsed.title)")
                    }
                }
            }
            .confirmationDialog("End the current cook?", isPresented: $confirmingSwitch, titleVisibility: .visible) {
                Button("End and Start This Recipe", role: .destructive) { beginCooking() }
                Button("Cancel", role: .cancel) {}
            } message: {
                Text("fond cooks one recipe at a time. Ending the current cook stops its timers.")
            }
            .tint(FondTheme.olive)
            .task(id: "\(recipeID)#\(library.changeToken)") { await load() }
    }

    private var cookingThis: Bool { session.recipeID == recipeID }

    private func startCooking() {
        if session.isActive, !cookingThis {
            confirmingSwitch = true
        } else {
            beginCooking()
        }
    }

    /// Cook this recipe as the card is scaled now.
    private func beginCooking() {
        let original = detail?.parsed?.servings.flatMap { Int($0.trimmingCharacters(in: .whitespaces)) }
        let choice = scaleMemory?.choices[recipeID]
        session.begin(
            recipeID: recipeID,
            scale: CookSessionModel.factor(choice, originalServings: original),
            smart: choice?.smart ?? false,
            scene: cookScene.isEmpty ? nil : cookScene)
        #if os(macOS)
        openWindow(id: "cook")
        #endif
    }

    @ViewBuilder
    private var content: some View {
        if let detail {
            card(detail)
        } else if let loadError {
            ContentUnavailableView(
                "Couldn’t open this recipe", systemImage: "exclamationmark.triangle",
                description: Text(loadError))
        } else if loaded {
            ContentUnavailableView(
                "This recipe isn’t here anymore", systemImage: "fork.knife",
                description: Text("It may have been deleted."))
        } else {
            ProgressView()
        }
    }

    private var wide: Bool { width >= 680 && !typeSize.isAccessibilitySize }

    private func card(_ detail: VaultRecipeDetailDto) -> some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                if let hero {
                    // A fixed band; the photo fills it without widening the
                    // column to the image's pixel width.
                    Color.clear
                        .frame(maxWidth: .infinity)
                        .frame(height: heroHeight)
                        .overlay {
                            Image(decorative: hero, scale: 1)
                                .resizable()
                                .scaledToFill()
                        }
                        .clipped()
                        .accessibilityElement()
                        .accessibilityLabel("Photo of \(detail.parsed?.title ?? "the recipe")")
                        .accessibilityAddTraits(.isImage)
                        .overlay(alignment: .bottomTrailing) {
                            if heroHasLocation { locationButton }
                        }
                }
                RecipeHeader(detail: detail, rating: journal.map(\.rating), ratingProblem: ratingProblem, onRate: rate)
                    .padding(.horizontal, margin)
                    .padding(.top, hero == nil ? 16 : 20)
                    .onScrollVisibilityChange(threshold: 0.2) { visible in
                        withAnimation(.easeOut(duration: 0.2)) { titlePassed = !visible }
                    }
                if restorable > 0 {
                    restorableNotice
                        .padding(.horizontal, margin)
                        .padding(.top, 12)
                }
                if let parsed = detail.parsed {
                    CoveredFiche(library: library, recipeID: recipeID, revision: detail.recipe.displayedRev,
                                 recipe: parsed, wide: wide)
                        .padding(.horizontal, margin)
                        .padding(.top, 24)
                } else {
                    RawText(text: detail.recipe.text)
                        .padding(.horizontal, margin)
                        .padding(.top, margin)
                }
                if let journal {
                    JournalSection(recipeID: recipeID, journal: journal)
                        .padding(.horizontal, margin)
                        .padding(.top, 40)
                }
                Color.clear.frame(height: 40)
            }
            .frame(maxWidth: 1100, alignment: .leading)
            .frame(maxWidth: .infinity)
        }
        .background(.background)
        #if os(iOS)
        .ignoresSafeArea(.container, edges: hero == nil ? [] : .top)
        #endif
        .onGeometryChange(for: CGSize.self) { $0.size } action: { size in
            width = size.width
            height = size.height
        }
    }

    private var margin: CGFloat { wide ? 32 : 16 }

    /// About a third of the screen, never taller than a 16:9 band.
    private var heroHeight: CGFloat {
        let byWidth = width * 0.56
        let byHeight = height * 0.36
        return max(160, min(byWidth, byHeight > 0 ? byHeight : byWidth))
    }

    private func load() async {
        do {
            let found = try await library.detail(recipeID)
            let history = found == nil ? nil : try? await library.journal(recipeID)
            guard !Task.isCancelled else { return }
            detail = found
            journal = history
            savedRating = history?.rating
            loaded = true
            restorable = found == nil ? 0 : (await library.restorablePhotos(recipeID))?.present ?? 0
            if let cover = found?.photos.first(where: \.available) {
                hero = await library.photo(cover.id, assetID: cover.assetId, maxPixels: 2048)
                heroPhoto = cover
                heroHasLocation = await library.photoHasLocation(cover.id, assetID: cover.assetId) == true
            } else {
                // The cover was removed or isn't on this device.
                hero = nil
                heroPhoto = nil
                heroHasLocation = false
            }
        } catch {
            loadError = LibraryModel.describe(error)
        }
    }

    /// Rate (or clear) at once; the vault writes follow in tap order, and a
    /// failed write puts back the saved rating.
    private func rate(_ score: UInt8?) {
        journal?.rating = score
        ratingProblem = nil
        let previous = ratingWrite
        let session = library.currentSession
        let id = recipeID
        ratingWrite = Task {
            await previous?.value
            do {
                guard try await library.journalChange(in: session, {
                    try $0.setRating(recipe: id, score: score)
                }) != nil else { return }
                savedRating = score
            } catch {
                // Put back what the vault holds, unless a newer tap is showing.
                if journal?.rating == score { journal?.rating = savedRating }
                ratingProblem = "The rating couldn’t be saved."
            }
        }
    }

    private var restorableNotice: some View {
        VStack(alignment: .leading, spacing: 8) {
            Label(
                restorable == 1
                    ? "1 photo deleted with this recipe can be restored."
                    : "\(restorable) photos deleted with this recipe can be restored.",
                systemImage: "photo.on.rectangle"
            )
            .foregroundStyle(.secondary)
            Button(restoringPhotos ? "Restoring…" : "Restore Photos") {
                restoringPhotos = true
                Task {
                    defer { restoringPhotos = false }
                    _ = try? await library.restorePhotos(recipeID)
                }
            }
            .buttonStyle(.bordered)
            .disabled(restoringPhotos)
        }
        .font(.footnote)
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.quaternary.opacity(0.6), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
    }

    /// Marks a cover photo that says where it was taken; offers to remove it.
    private var locationButton: some View {
        Button { showingLocation = true } label: {
            LocationMarker()
                .frame(minWidth: 44, minHeight: 44)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .padding(8)
        .accessibilityLabel("Photo includes location")
        .accessibilityHint("Shows how to remove it")
        .popover(isPresented: $showingLocation) {
            VStack(alignment: .leading, spacing: 10) {
                Label("This photo includes where it was taken", systemImage: "location.fill")
                    .font(.headline)
                Text("Removing it clears the GPS location and place names saved in this photo in your library. The original file, and earlier copies kept for sync, aren’t changed.")
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                Button("Remove Location") {
                    showingLocation = false
                    guard let photo = heroPhoto else { return }
                    Task { _ = try? await library.removeLocation(photoID: photo.id, assetID: photo.assetId) }
                }
                .buttonStyle(.borderedProminent)
            }
            .padding()
            .frame(idealWidth: 320)
            .presentationCompactAdaptation(.popover)
        }
    }
}

// MARK: - Header

private struct RecipeHeader: View {
    let detail: VaultRecipeDetailDto
    /// `nil` until the journal has loaded; then the rating, if any.
    let rating: UInt8??
    let ratingProblem: String?
    let onRate: (UInt8?) -> Void
    @Environment(\.libraryActions) private var actions
    @State private var expanded = false
    @State private var truncated = false

    private var recipe: RecipeDto? { detail.parsed }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(recipe?.title ?? detail.recipe.slug)
                .font(.largeTitle.weight(.bold))
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityAddTraits(.isHeader)
            if !meta.isEmpty {
                Text(meta)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
            }
            if let rating {
                StarRating(rating: rating, onChange: onRate)
                if let ratingProblem {
                    Text(ratingProblem)
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
            }
            if let story = recipe?.description, !story.isEmpty {
                story_(story)
            }
            if detail.recipe.inConflict {
                VStack(alignment: .leading, spacing: 8) {
                    Label(
                        "This recipe was edited in two places, so it has two versions.",
                        systemImage: "square.on.square"
                    )
                    .foregroundStyle(.secondary)
                    Button("Compare Versions…") { actions.compare(CompareRequest(recipeID: detail.recipe.id)) }
                        .buttonStyle(.bordered)
                }
                .font(.footnote)
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(.quaternary.opacity(0.6), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            }
        }
    }

    private var meta: String {
        guard let recipe else { return "" }
        var parts: [String] = []
        if let source = recipe.source, !source.isEmpty { parts.append(source) }
        if let servings = recipe.servings, !servings.isEmpty {
            parts.append(Int(servings) != nil ? "\(servings) servings" : servings)
        }
        if let total = recipe.totalTime, !total.isEmpty {
            parts.append(total)
        } else {
            if let prep = recipe.prepTime, !prep.isEmpty { parts.append("\(prep) prep") }
            if let cook = recipe.cookTime, !cook.isEmpty { parts.append("\(cook) cook") }
        }
        return parts.joined(separator: " · ")
    }

    /// The story, two lines unless expanded. "More" appears only when the text
    /// really is longer than two lines.
    private func story_(_ text: String) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(text)
                .lineLimit(expanded ? nil : 2)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: 620, alignment: .leading)
                .background {
                    // Measure the full text against the clamped one.
                    Text(text)
                        .fixedSize(horizontal: false, vertical: true)
                        .frame(maxWidth: 620, alignment: .leading)
                        .hidden()
                        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { full in
                            fullHeight = full
                        }
                }
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { shown in
                    shownHeight = shown
                }
            if truncated || expanded {
                Button(expanded ? "Less" : "More") {
                    withAnimation(.easeOut(duration: 0.25)) { expanded.toggle() }
                }
                .font(.body.weight(.semibold))
                .buttonStyle(.plain)
                .foregroundStyle(FondTheme.olive)
                .accessibilityValue(expanded ? "Expanded" : "Collapsed")
                .accessibilityHint(expanded ? "Shows two lines of the description" : "Shows the full description")
            }
        }
        .onChange(of: fullHeight) { _, _ in updateTruncated() }
        .onChange(of: shownHeight) { _, _ in updateTruncated() }
    }

    @State private var fullHeight: CGFloat = 0
    @State private var shownHeight: CGFloat = 0

    private func updateTruncated() {
        if !expanded { truncated = fullHeight > shownHeight + 1 }
    }
}

// MARK: - The fiche

/// The fiche with the pantry's coverage of the displayed revision (#189).
private struct CoveredFiche: View {
    let recipeID: String
    let revision: String
    let recipe: RecipeDto
    let wide: Bool
    @ObservedObject private var pantry: PantryModel
    @StateObject private var coverage: RecipeCoverageModel

    init(library: LibraryModel, recipeID: String, revision: String, recipe: RecipeDto, wide: Bool) {
        self.recipeID = recipeID
        self.revision = revision
        self.recipe = recipe
        self.wide = wide
        _pantry = ObservedObject(wrappedValue: library.pantry)
        _coverage = StateObject(wrappedValue: RecipeCoverageModel(library: library))
    }

    var body: some View {
        Fiche(recipeID: recipeID, recipe: recipe, wide: wide, revision: revision,
              coverage: coverage.coverage(recipeID: recipeID, revision: revision),
              pantryEmpty: pantry.loaded && pantry.items.isEmpty)
            .task(id: "\(recipeID)#\(revision)") {
                coverage.show(recipeID: recipeID, revision: revision)
            }
    }
}

private struct Fiche: View {
    let recipeID: String
    let recipe: RecipeDto
    let wide: Bool
    let revision: String
    let coverage: PantryCoverageDto?
    let pantryEmpty: Bool

    /// One layout that changes shape, so the ingredients panel (and the
    /// servings the cook chose) survives a reflow.
    var body: some View {
        let layout = wide
            ? AnyLayout(HStackLayout(alignment: .top, spacing: 36))
            : AnyLayout(VStackLayout(alignment: .leading, spacing: 32))
        layout {
            IngredientsPanel(recipeID: recipeID, recipe: recipe, revision: revision,
                             coverage: coverage, pantryEmpty: pantryEmpty)
                .frame(width: wide ? 330 : nil)
                .frame(maxWidth: wide ? nil : .infinity, alignment: .leading)
            MethodPanel(steps: recipe.steps)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

// MARK: - Ingredients and the servings control

private struct IngredientsPanel: View {
    let recipeID: String
    let recipe: RecipeDto
    /// The displayed revision; scaling follows it.
    let revision: String
    let coverage: PantryCoverageDto?
    let pantryEmpty: Bool
    @EnvironmentObject private var library: LibraryModel
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    #if DEBUG
    @Environment(\.scalePreview) private var scalePreview
    #endif

    @State private var servings: Int
    @State private var factor: Double = 1
    @State private var smart = false
    @State private var scaled: ScaledRecipeDto?
    @State private var scaleError: String?
    @State private var flashing: Set<Int> = []
    @State private var flashOn = false
    @State private var flashTask: Task<Void, Never>?
    @State private var scaleRequest = 0
    @State private var explaining: Int?
    @State private var reviewing: GroceryReviewRequest?
    @Environment(\.scaleMemory) private var memory
    @Environment(\.dynamicTypeSize) private var typeSize
    @Environment(\.groceriesAdded) private var groceriesAdded
    /// onChange callbacks a restore is about to cause; they don't rescale.
    @State private var restoredChanges = 0

    private let originalServings: Int?
    private static let factors: [Double] = [0.5, 1, 1.5, 2, 3]

    init(recipeID: String, recipe: RecipeDto, revision: String, coverage: PantryCoverageDto?, pantryEmpty: Bool) {
        self.recipeID = recipeID
        self.recipe = recipe
        self.revision = revision
        self.coverage = coverage
        self.pantryEmpty = pantryEmpty
        let parsed = recipe.servings.flatMap { Int($0.trimmingCharacters(in: .whitespaces)) }
            .flatMap { (1...99).contains($0) ? $0 : nil }
        originalServings = parsed
        _servings = State(initialValue: parsed ?? 1)
    }

    var body: some View {
        let marks = self.marks
        VStack(alignment: .leading, spacing: 10) {
            heading
            coverageSummary
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 12) {
                    smartToggle
                    Spacer(minLength: 8)
                    scaleControl
                }
                VStack(alignment: .leading, spacing: 8) {
                    scaleControl
                    smartToggle
                }
            }

            VStack(spacing: 0) {
                ForEach(Array(rows.enumerated()), id: \.offset) { index, row in
                    ingredientRow(index, row, marks?[index])
                    Divider()
                }
            }
            if rows.contains(where: { $0.explanation != nil }) {
                ruleLegend
            }
            notes
        }
        .onChange(of: servings) { _, _ in choiceChanged() }
        .onChange(of: factor) { _, _ in choiceChanged() }
        .onChange(of: smart) { _, _ in choiceChanged() }
        // An edit: keep the cook's saved choice (or take the new text's own
        // servings) and rescale the new text, quietly.
        .onChange(of: revision) { _, _ in revisionChanged() }
        .onAppear(perform: restoreChoice)
        .sheet(item: $reviewing) { request in
            GroceryReviewSheet(library: library, request: request) { groceriesAdded.wrappedValue = $0 }
        }
        #if DEBUG
        .task { await applyScalePreview() }
        #endif
    }

    #if DEBUG
    /// Design captures only: start scaled, optionally with the first rule's
    /// explanation open.
    private func applyScalePreview() async {
        guard let preview = scalePreview else { return }
        smart = preview.smart
        servings = preview.servings
        guard preview.explainFirstRule else { return }
        for _ in 0..<100 where !rows.contains(where: { $0.explanation != nil }) {
            try? await Task.sleep(for: .milliseconds(20))
        }
        explaining = rows.firstIndex { $0.explanation != nil }
    }
    #endif

    private var choice: ScaleMemory.Choice {
        .init(servings: originalServings == nil ? nil : servings, factor: factor, smart: smart)
    }

    private func choiceChanged() {
        if restoredChanges > 0 {
            restoredChanges -= 1
            return
        }
        let original = ScaleMemory.Choice(servings: originalServings, factor: 1, smart: false)
        #if DEBUG
        let remember = scalePreview == nil
        #else
        let remember = true
        #endif
        if remember { memory?.choices[recipeID] = choice == original ? nil : choice }
        Task { await rescale() }
    }

    /// Pick up where a rebuilt view left off, quietly (no flash).
    private func restoreChoice() {
        guard let saved = memory?.choices[recipeID], saved != choice else { return }
        apply(saved)
    }

    /// The text changed: the previous scaling result is for the old text, so
    /// drop it and scale the new one to the choice that carries over.
    private func revisionChanged() {
        scaled = nil
        let next = ScaleMemory.Choice.afterEdit(saved: memory?.choices[recipeID], originalServings: originalServings)
        if next == choice {
            Task { await rescale(quiet: true) }
        } else {
            apply(next)
        }
    }

    /// Set the controls to `next` without saving it or flashing, then rescale.
    private func apply(_ next: ScaleMemory.Choice) {
        let servingsChange = next.servings.map { $0 != servings } ?? false
        restoredChanges = [servingsChange, next.factor != factor, next.smart != smart].filter { $0 }.count
        if let s = next.servings { servings = s }
        factor = next.factor
        smart = next.smart
        Task { await rescale(quiet: true) }
    }

    private var smartToggle: some View {
        HStack(spacing: 8) {
            Text("Smart scaling")
                .font(.subheadline)
                .foregroundStyle(.secondary)
            Toggle("Smart scaling", isOn: $smart)
                .labelsHidden()
                .toggleStyle(.switch)
                .controlSize(.small)
        }
        .fixedSize()
        .accessibilityElement(children: .combine)
        .accessibilityHint("Leavening, salt, and fat follow kitchen rules instead of multiplying")
    }

    private var ruleLegend: some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            Circle()
                .fill(FondTheme.ember)
                .frame(width: 6, height: 6)
                .alignmentGuide(.firstTextBaseline) { d in d[VerticalAlignment.center] + 4 }
            #if os(macOS)
            Text("Adjusted by a rule. Click the dot for why.")
            #else
            Text("Adjusted by a rule. Tap the dot for why.")
            #endif
        }
        .font(.footnote)
        .foregroundStyle(.secondary)
        .padding(.top, 6)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Quantities with a dot were adjusted by a rule. The dot explains why.")
    }

    /// The head and Add to Groceries (#190), stacked at accessibility sizes.
    private var heading: some View {
        let layout = typeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 4))
            : AnyLayout(HStackLayout(alignment: .firstTextBaseline))
        return layout {
            Text("Ingredients")
                .font(.title2.weight(.bold))
                .accessibilityAddTraits(.isHeader)
            if recipe.ingredients.isEmpty {
                Text("This recipe lists none.").foregroundStyle(.secondary)
            } else {
                if !typeSize.isAccessibilitySize { Spacer(minLength: 8) }
                Button("Add to Groceries", systemImage: "cart.badge.plus") {
                    reviewing = GroceryReviewRequest(
                        recipeID: recipeID, revision: revision, title: recipe.title,
                        amount: originalServings == nil
                            ? (factor == 1 ? nil : Self.label(factor))
                            : "\(servings) \(servings == 1 ? "serving" : "servings")",
                        scale: factorValue, rules: smart)
                }
                .buttonStyle(.borderless)
            }
        }
    }

    /// Coverage per displayed ingredient, when it is for them.
    private var marks: [IngredientCoverageDto]? {
        CoverageRows.marks(coverage, for: recipe.ingredients)
    }

    /// "5 of 7 in stock · 71%" under the heading (#189); nothing until a
    /// result for this revision lands, or when no ingredient counts.
    @ViewBuilder
    private var coverageSummary: some View {
        if let coverage, let percent = coverage.percent, marks != nil {
            // The list can trail the vault for a moment; anything covered
            // means the pantry isn't empty.
            let empty = pantryEmpty && coverage.covered == 0
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 10) {
                    (Text("\(coverage.covered) of \(coverage.total)").fontWeight(.semibold)
                        + Text(" in stock · \(percent)%").foregroundStyle(.secondary))
                        .monospacedDigit()
                        .fixedSize(horizontal: false, vertical: true)
                        .layoutPriority(1)
                    CoverageMeter(fraction: Double(percent) / 100)
                        .frame(minWidth: 40, maxWidth: 120)
                }
                if empty {
                    Text(CoverageRows.emptyPantryHint)
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .font(.subheadline)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(CoverageRows.summaryLabel(coverage, percent: percent, pantryEmpty: empty))
        }
    }

    @ViewBuilder
    private var scaleControl: some View {
        if originalServings != nil {
            Stepper(value: $servings, in: 1...99) {
                Text("\(servings) \(servings == 1 ? "serving" : "servings")")
                    .monospacedDigit()
            }
            .fixedSize()
            .accessibilityLabel("Servings")
            .accessibilityValue("\(servings)")
        } else {
            Picker("Scale", selection: $factor) {
                ForEach(Self.factors, id: \.self) { f in
                    Text(Self.label(f)).tag(f)
                }
            }
            .pickerStyle(.menu)
            .fixedSize()
        }
    }

    // MARK: Rows

    private struct Row {
        let name: String
        let quantity: String
        let optional: Bool
        let changed: Bool
        let explanation: String?
        let linear: String?
        let warning: String?
    }

    private var rows: [Row] {
        let originals = recipe.ingredients
        // A reply for other ingredients (an edit landed while it ran) waits
        // for the rescale of the displayed revision.
        guard let scaled, CoverageRows.matches(scaled, originals) else {
            return originals.map {
                Row(name: $0.name, quantity: Self.compose($0.quantity, $0.unit), optional: $0.optional,
                    changed: false, explanation: nil, linear: nil, warning: nil)
            }
        }
        return scaled.ingredients.map { ing in
            let quantity = Self.compose(ing.scaledQuantity, ing.unit)
            return Row(
                name: ing.name,
                quantity: quantity,
                optional: ing.optional,
                changed: quantity != Self.compose(ing.originalQuantity, ing.unit),
                explanation: scaled.rulesApplied ? ing.explanation : nil,
                linear: ing.linearQuantity.map { Self.compose($0, ing.unit) },
                warning: ing.warning
            )
        }
    }

    private func ingredientRow(_ index: Int, _ row: Row, _ mark: IngredientCoverageDto?) -> some View {
        let stocked = mark?.matchedName != nil
        let need = mark != nil && !stocked && !row.optional
        let from = mark.flatMap(CoverageRows.differentName)
        let stock: String? = mark?.matchedName.map { "in your pantry as \($0)" } ?? (need ? "not in your pantry" : nil)
        return HStack(alignment: .firstTextBaseline, spacing: 6) {
            VStack(alignment: .leading, spacing: 2) {
                Text(row.name)
                    .accessibilityLabel(
                        [row.name, row.optional ? "optional" : nil,
                         row.quantity.isEmpty ? nil : KitchenNumerals.spoken(row.quantity), stock]
                            .compactMap { $0 }.joined(separator: ", "))
                if let from {
                    Text("from \(from)")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .accessibilityHidden(true)
                }
            }
            if row.optional {
                Text("optional").font(.caption).foregroundStyle(.secondary)
                    .accessibilityHidden(true)
                if stocked {
                    Text("· in stock").font(.caption.weight(.semibold)).foregroundStyle(FondTheme.olive)
                        .accessibilityHidden(true)
                }
            }
            if let explanation = row.explanation {
                RuleDot(ingredient: row.name, explanation: explanation, linear: row.linear,
                        isPresented: Binding(
                            get: { explaining == index },
                            set: { explaining = $0 ? index : nil }))
            }
            Spacer(minLength: 12)
            if need {
                Text("need")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.secondary)
                    .padding(.horizontal, 6)
                    .padding(.vertical, 1)
                    .overlay(Capsule().strokeBorder(.tertiary, lineWidth: 1))
                    .accessibilityHidden(true)
            }
            Text(row.quantity)
                .monospacedDigit()
                .fontWeight(row.changed ? .semibold : .regular)
                .foregroundStyle(row.changed ? FondTheme.olive : Color.secondary)
                .padding(.horizontal, 6)
                .padding(.vertical, 2)
                .background(
                    FondTheme.olive.opacity(flashing.contains(index) && flashOn ? 0.22 : 0),
                    in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                .multilineTextAlignment(.trailing)
                .accessibilityHidden(true)
        }
        .padding(.vertical, 9)
        .frame(minHeight: 44)
        .accessibilityElement(children: .contain)
    }

    @ViewBuilder
    private var notes: some View {
        let items: [String] = {
            var out: [String] = []
            if let scaleError { out.append(scaleError) }
            if let scaled, CoverageRows.matches(scaled, recipe.ingredients) {
                out += scaled.warnings.map { "\($0.ingredient): \($0.message)" }
                if let time = scaled.timeSuggestion { out.append(time) }
                if let pan = scaled.panNote { out.append(pan) }
            }
            return out
        }()
        if !items.isEmpty {
            VStack(alignment: .leading, spacing: 6) {
                ForEach(items, id: \.self) { note in
                    Label(note, systemImage: "info.circle")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
            }
            .padding(.top, 6)
        }
    }

    // MARK: Scaling

    private var factorValue: ScaleFactorDto? {
        if let originalServings {
            return servings == originalServings ? nil : .toServings(servings: UInt32(servings))
        }
        return factor == 1 ? nil : .multiplier(value: factor)
    }

    /// Scale to the current control values. A slower, older request never
    /// overwrites a newer one (results and errors alike).
    private func rescale(quiet: Bool = false) async {
        scaleRequest += 1
        let request = scaleRequest
        let before = rows.map(\.quantity)
        guard let value = factorValue else {
            scaled = nil
            scaleError = nil
            if !quiet { flash(before: before) }
            return
        }
        do {
            let result = try await library.scale(recipeID, factor: value, rules: smart)
            guard request == scaleRequest, let result else { return }
            scaled = result
            scaleError = nil
        } catch {
            guard request == scaleRequest else { return }
            scaleError = "This recipe couldn’t be scaled."
        }
        if !quiet { flash(before: before) }
    }

    /// Flash the quantities that changed, once.
    private func flash(before: [String]) {
        guard !reduceMotion else { return }
        let after = rows.map(\.quantity)
        let changed = Set(after.indices.filter { $0 >= before.count || before[$0] != after[$0] })
        guard !changed.isEmpty else { return }
        flashTask?.cancel()
        flashing = changed
        flashOn = true
        flashTask = Task { @MainActor in
            try? await Task.sleep(for: .milliseconds(60))
            guard !Task.isCancelled else { return }
            withAnimation(.easeOut(duration: 0.9)) { flashOn = false }
        }
    }

    static func compose(_ quantity: String?, _ unit: String?) -> String {
        [quantity.map(KitchenNumerals.typographic), unit].compactMap { $0?.isEmpty == false ? $0 : nil }.joined(separator: " ")
    }

    static func label(_ f: Double) -> String {
        switch f {
        case 0.5: return "×½"
        case 1.5: return "×1½"
        default: return "×\(Int(f))"
        }
    }
}

/// The ember dot on a rule-adjusted quantity: a real button that explains the
/// rule.
private struct RuleDot: View {
    #if os(iOS)
    static let target: CGFloat = 44
    #else
    static let target: CGFloat = 28
    #endif
    static let slop = (target - 8) / 2
    let ingredient: String
    let explanation: String
    let linear: String?
    @Binding var isPresented: Bool

    var body: some View {
        // Only the dot takes part in layout (rows keep their height); the
        // padding that is taken back keeps the full hit target.
        Button {
            isPresented = true
        } label: {
            Circle()
                .fill(FondTheme.ember)
                .frame(width: 8, height: 8)
                .padding(Self.slop)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .padding(-Self.slop)
        // Sit the dot at the name's x-height, not on the 44 pt target's floor.
        .alignmentGuide(.firstTextBaseline) { d in d[VerticalAlignment.center] + 4 }
        .accessibilityLabel("\(ingredient): adjusted by a rule")
        .accessibilityHint("Explains the adjustment")
        .popover(isPresented: $isPresented) {
            VStack(alignment: .leading, spacing: 8) {
                Label("Adjusted by a rule", systemImage: "circle.fill")
                    .labelStyle(EmberLabelStyle())
                    .font(.headline)
                Text(explanation)
                if let linear {
                    Text("Simple multiplying would give \(linear).")
                        .foregroundStyle(.secondary)
                        .accessibilityLabel("Simple multiplying would give \(KitchenNumerals.spoken(linear)).")
                }
            }
            .font(.callout)
            .fixedSize(horizontal: false, vertical: true)
            #if os(macOS)
            // Wrap, never truncate: macOS popovers don't size text to fit.
            .frame(width: 300, alignment: .leading)
            .padding()
            #else
            .padding()
            .frame(idealWidth: 300)
            #endif
            .presentationCompactAdaptation(.popover)
        }
    }
}

/// How much of the recipe the pantry covers, as a thin olive bar.
private struct CoverageMeter: View {
    let fraction: Double

    var body: some View {
        GeometryReader { proxy in
            ZStack(alignment: .leading) {
                Capsule().fill(.quaternary)
                Capsule().fill(FondTheme.olive)
                    .frame(width: proxy.size.width * min(max(fraction, 0), 1))
            }
        }
        .frame(height: 4)
        .accessibilityHidden(true)
    }
}

private struct EmberLabelStyle: LabelStyle {
    func makeBody(configuration: Configuration) -> some View {
        HStack(spacing: 8) {
            Circle().fill(FondTheme.ember).frame(width: 8, height: 8)
            configuration.title
        }
    }
}

// MARK: - Method

private struct MethodPanel: View {
    let steps: [StepDto]

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Method")
                .font(.title2.weight(.bold))
                .accessibilityAddTraits(.isHeader)
            ForEach(Array(steps.enumerated()), id: \.offset) { index, step in
                if let section = step.section, !section.isEmpty,
                   index == 0 || steps[index - 1].section != step.section {
                    Text(section)
                        .font(.headline)
                        .foregroundStyle(.secondary)
                        .padding(.top, index == 0 ? 0 : 8)
                }
                StepRow(number: index + 1, step: step)
            }
        }
    }
}

private struct StepRow: View {
    let number: Int
    let step: StepDto

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 12) {
            Text("\(number)")
                .font(.body.weight(.bold))
                .monospacedDigit()
                .foregroundStyle(FondTheme.olive)
                .frame(minWidth: 22, alignment: .trailing)
            VStack(alignment: .leading, spacing: 6) {
                Text(step.body)
                    .fixedSize(horizontal: false, vertical: true)
                if !step.timers.isEmpty {
                    HStack(spacing: 6) {
                        ForEach(Array(step.timers.enumerated()), id: \.offset) { _, timer in
                            Label(timer.duration ?? timer.name ?? "Timer", systemImage: "timer")
                                .font(.caption.weight(.medium))
                                .foregroundStyle(FondTheme.olive)
                                .padding(.horizontal, 8)
                                .padding(.vertical, 3)
                                .background(FondTheme.olive.opacity(0.12), in: Capsule())
                        }
                    }
                }
            }
        }
        .accessibilityElement(children: .combine)
    }
}

/// A recipe whose text didn't parse, shown exactly as written.
private struct RawText: View {
    let text: String

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Label("fond couldn’t read this recipe’s format, so it’s shown as written.", systemImage: "doc.plaintext")
                .font(.footnote)
                .foregroundStyle(.secondary)
            Text(text)
                .font(.body.monospaced())
                .textSelection(.enabled)
        }
    }
}

#if DEBUG
/// Design captures only (`DesignSnapshotTests`): open recipes already scaled.
struct ScalePreview {
    var servings: Int
    var smart: Bool
    var explainFirstRule = false
}

extension EnvironmentValues {
    @Entry var scalePreview: ScalePreview?
}
#endif

/// Kitchen-card numerals for displayed quantities.
enum KitchenNumerals {
    private static let glyphs: [String: String] = [
        "1/2": "½", "1/3": "⅓", "2/3": "⅔", "1/4": "¼", "3/4": "¾",
        "1/5": "⅕", "2/5": "⅖", "3/5": "⅗", "4/5": "⅘", "1/6": "⅙", "5/6": "⅚",
        "1/8": "⅛", "3/8": "⅜", "5/8": "⅝", "7/8": "⅞",
    ]

    /// Kitchen-card numerals: "1 1/2" → "1½", "5/8 to 3/4" → "⅝ to ¾".
    /// Fractions without a glyph stay as written.
    static func typographic(_ quantity: String) -> String {
        var words = quantity.split(separator: " ", omittingEmptySubsequences: false).map(String.init)
        var index = 0
        while index < words.count {
            if let glyph = glyphs[words[index]] {
                if index > 0, words[index - 1].allSatisfy(\.isNumber), !words[index - 1].isEmpty {
                    words[index - 1] += glyph
                    words.remove(at: index)
                    continue
                }
                words[index] = glyph
            }
            index += 1
        }
        return words.joined(separator: " ")
    }

    private static let spokenGlyphs: [Character: String] = [
        "½": "one half", "⅓": "one third", "⅔": "two thirds", "¼": "one quarter", "¾": "three quarters",
        "⅕": "one fifth", "⅖": "two fifths", "⅗": "three fifths", "⅘": "four fifths",
        "⅙": "one sixth", "⅚": "five sixths",
        "⅛": "one eighth", "⅜": "three eighths", "⅝": "five eighths", "⅞": "seven eighths",
    ]

    /// Words for VoiceOver, which reads fraction glyphs unreliably:
    /// "1½ tsp" → "1 and one half tsp", "⅝ to ¾ cup" → "five eighths to three quarters cup".
    static func spoken(_ display: String) -> String {
        var out = ""
        for char in display {
            guard let words = spokenGlyphs[char] else {
                out.append(char)
                continue
            }
            if let last = out.last, last.isNumber {
                out += " and "
            }
            out += words
        }
        return out
    }
}

/// How each recipe in one library window is scaled, so a rebuilt recipe view
/// (an iPad crossing size classes) keeps it. Not observed: views read it
/// when they appear.
final class ScaleMemory {
    struct Choice: Equatable {
        var servings: Int?
        var factor: Double
        var smart: Bool

        /// The choice once the recipe text changes: the one the cook saved,
        /// in the edited recipe's mode (servings when it now has a count, a
        /// multiplier when it doesn't), or else the edited recipe unscaled.
        static func afterEdit(saved: Choice?, originalServings: Int?) -> Choice {
            guard let saved else { return Choice(servings: originalServings, factor: 1, smart: false) }
            if let originalServings {
                return Choice(servings: saved.servings ?? originalServings, factor: 1, smart: saved.smart)
            }
            return Choice(servings: nil, factor: saved.servings == nil ? saved.factor : 1, smart: saved.smart)
        }
    }

    var choices: [String: Choice] = [:]
}

extension EnvironmentValues {
    @Entry var scaleMemory: ScaleMemory?
}
