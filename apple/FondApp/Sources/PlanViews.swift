import SwiftUI
import FondKit

/// Meal planning (#191, R-13), as the owner chose it (plan Revisions, T014,
/// T015): on Mac and iPad a board of days by meals beside the recipes to drag
/// from; on iPhone one day at a time under a week strip. + beside a meal opens
/// a recipe picker with that day and meal set; touch and hold (or right-click)
/// an entry to open or remove it.

/// A recipe opened from the plan.
struct PlanRecipeLink: Hashable {
    let id: String
}

/// A day and meal to add a recipe to.
struct PlanAddRequest: Identifiable, Equatable {
    var date: String
    var meal: MealDto
    var id: String { "\(date):\(meal)" }
}

// MARK: - Shared pieces

/// An entry's photo, or its initial on a quiet olive tile.
private struct PlanEntryThumb: View {
    @ObservedObject var plan: PlanModel
    let entry: PlanEntryDto
    let side: CGFloat

    var body: some View {
        if let recipe = plan.recipe(entry.recipe) {
            RecipeThumbnail(recipe: recipe, side: side)
        } else {
            Text(entry.title.first.map { String($0).uppercased() } ?? "·")
                .font(.title3.weight(.semibold))
                .foregroundStyle(FondTheme.olive)
                .frame(width: side, height: side)
                .background(FondTheme.olive.opacity(0.12), in: RoundedRectangle(cornerRadius: side * 0.22, style: .continuous))
                .accessibilityHidden(true)
        }
    }
}

/// Move, Open, and Remove, on touch and hold or right-click, and as
/// VoiceOver actions.
private struct PlanEntryMenu: ViewModifier {
    @ObservedObject var plan: PlanModel
    let entry: PlanEntryDto
    let move: () -> Void
    let open: () -> Void
    let failed: (String) -> Void

    func body(content: Content) -> some View {
        content
            .contextMenu {
                Button("Move…", systemImage: "calendar", action: move)
                Button("Open Recipe", systemImage: "book.closed", action: open)
                Divider()
                Button("Remove", systemImage: "trash", role: .destructive, action: remove)
            }
            .accessibilityAction(named: "Move", move)
            .accessibilityAction(named: "Remove", remove)
    }

    private func remove() {
        Task {
            do { try await plan.remove(entry) } catch { failed("The meal couldn’t be removed.") }
        }
    }
}

/// The notice under the plan, gone after eight seconds: "8 items added."
/// with Show List after shopping for the week, otherwise Undo for the last
/// remove or move.
private struct PlanUndoNotice: ViewModifier {
    @ObservedObject var plan: PlanModel
    @Binding var added: Int?
    let failed: (String) -> Void
    @Environment(\.libraryActions) private var actions

    func body(content: Content) -> some View {
        content
            .safeAreaInset(edge: .bottom) {
                if let added {
                    FloatingNotice(text: "\(added) \(added == 1 ? "item" : "items") added.", action: "Show List") {
                        self.added = nil
                        actions.showGroceries()
                    }
                } else if let undo = plan.undo {
                    FloatingNotice(text: undo.message, action: "Undo") {
                        Task {
                            do { try await plan.undoLast() } catch { failed("That couldn’t be undone.") }
                        }
                    }
                }
            }
            .task(id: plan.undo) {
                guard plan.undo != nil else { return }
                try? await Task.sleep(for: .seconds(8))
                if !Task.isCancelled { plan.undo = nil }
            }
            .task(id: added) {
                guard added != nil else { return }
                try? await Task.sleep(for: .seconds(8))
                if !Task.isCancelled { added = nil }
            }
    }
}

/// "1 meal this week is hidden…", when a planned recipe was deleted.
private struct PlanHiddenNote: View {
    let hidden: UInt32

    var body: some View {
        if hidden > 0 {
            Text(hidden == 1
                 ? "1 meal this week is hidden because its recipe was deleted. Restore the recipe to see it."
                 : "\(hidden) meals this week are hidden because their recipes were deleted. Restore the recipes to see them.")
                .font(.footnote)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}

/// The plan's alert, for a change that failed.
private struct PlanProblemAlert: ViewModifier {
    @Binding var problem: String?

    func body(content: Content) -> some View {
        content.alert("Plan", isPresented: Binding(
            get: { problem != nil }, set: { if !$0 { problem = nil } }
        )) {
            Button("OK", role: .cancel) {}
        } message: {
            Text(problem ?? "")
        }
    }
}

// MARK: - Recipe picker

/// Choose a recipe for a day and meal: search and tags, one tap adds.
struct PlanRecipePicker: View {
    @ObservedObject var plan: PlanModel
    @State var request: PlanAddRequest
    /// The popover on the Mac: smaller, without the meal choice.
    var compact = false
    @EnvironmentObject private var library: LibraryModel
    @Environment(\.dismiss) private var dismiss
    @State private var query = ""
    @State private var tag: String?
    @State private var found: [VaultRecipeSummaryDto]?
    @State private var problem: String?

    private var title: String {
        compact ? "\(request.meal.title), \(CalendarDay.weekday(request.date))" : "Add to \(CalendarDay.weekday(request.date))"
    }

    var body: some View {
        Group {
            if compact {
                VStack(alignment: .leading, spacing: 8) {
                    Text(title).font(.headline)
                    searchField
                    results.frame(minHeight: 200, maxHeight: 320)
                }
                .padding(12)
                .frame(width: 300)
            } else {
                NavigationStack {
                    VStack(spacing: 10) {
                        Picker("Meal", selection: $request.meal) {
                            ForEach(MealDto.allCases) { Text($0.title).tag($0) }
                        }
                        .pickerStyle(.segmented)
                        searchField
                        tags
                        results
                    }
                    .padding(.horizontal)
                    .navigationTitle(title)
                    .navigationSubtitle(CalendarDay.short(request.date))
                    #if os(iOS)
                    .navigationBarTitleDisplayMode(.inline)
                    #endif
                    .toolbar {
                        ToolbarItem(placement: .cancellationAction) {
                            Button("Cancel", systemImage: "xmark") { dismiss() }
                        }
                    }
                }
            }
        }
        .tint(FondTheme.olive)
        .task(id: "\(query)\u{0}\(tag ?? "")") { await load() }
        .modifier(PlanProblemAlert(problem: $problem))
    }

    private var searchField: some View {
        HStack {
            Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
            TextField("Search", text: $query)
                .textFieldStyle(.plain)
                // Return adds only an unambiguous match; otherwise it just
                // closes the keyboard.
                .onSubmit {
                    if !query.trimmingCharacters(in: .whitespaces).isEmpty, let found, found.count == 1 {
                        add(found[0])
                    }
                }
                #if os(iOS)
                .submitLabel(.done)
                #endif
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 7)
        .background(.quaternary.opacity(0.6), in: Capsule())
    }

    @ViewBuilder
    private var tags: some View {
        if !library.tags.isEmpty {
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 6) {
                    chip("All", selected: tag == nil) { tag = nil }
                    ForEach(library.tags, id: \.name) { t in
                        chip(t.name, selected: tag == t.name) { tag = tag == t.name ? nil : t.name }
                    }
                }
            }
        }
    }

    private func chip(_ text: String, selected: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(text)
                .font(.subheadline)
                .padding(.horizontal, 12)
                .padding(.vertical, 6)
                .foregroundStyle(selected ? Color.white : .primary)
                .background(selected ? AnyShapeStyle(FondTheme.olive) : AnyShapeStyle(.quaternary.opacity(0.6)), in: Capsule())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }

    @ViewBuilder
    private var results: some View {
        if let found, found.isEmpty {
            ContentUnavailableView(
                query.isEmpty ? "No Recipes" : "No Matches", systemImage: "magnifyingglass",
                description: Text(query.isEmpty ? "Add a recipe to plan it." : "Try another word or tag."))
        } else {
            List(found ?? [], id: \.id) { recipe in
                Button { add(recipe) } label: {
                    HStack(spacing: 12) {
                        RecipeThumbnail(recipe: recipe, side: compact ? 32 : 48)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(recipe.title).foregroundStyle(.primary)
                            let time = RecipeFormat.duration(recipe.totalTimeMinutes, fallback: recipe.totalTime)
                            if !time.isEmpty {
                                Text(time).font(.caption).foregroundStyle(.secondary)
                            }
                        }
                        Spacer(minLength: 0)
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityHint("Adds it to \(request.meal.title.lowercased()), \(CalendarDay.spoken(request.date))")
            }
            .listStyle(.plain)
        }
    }

    private func load() async {
        let (text, tag) = (query.trimmingCharacters(in: .whitespacesAndNewlines), self.tag)
        let result = try? await library.perform { vault, _ in
            text.isEmpty ? try vault.listRecipes(tag: tag) : try vault.search(query: text, tag: tag)
        }
        if let result { found = result }
    }

    private func add(_ recipe: VaultRecipeSummaryDto) {
        let request = request
        Task {
            do {
                try await plan.addWithUndo(recipe.id, title: recipe.title, on: request.date, meal: request.meal)
                dismiss()
            } catch {
                problem = "\(recipe.title) couldn’t be planned."
            }
        }
    }
}

// MARK: - iPhone: one day at a time

/// The Plan tab on iPhone: the week strip, then the chosen day's meals.
struct PlanDayScreen: View {
    @ObservedObject var plan: PlanModel
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.dynamicTypeSize) private var typeSize
    @Environment(\.scenePhase) private var scenePhase
    @State private var adding: PlanAddRequest?
    @State private var path: [PlanRecipeLink] = []
    @State private var problem: String?
    @State private var shopping: PlanReviewRequest?
    @State private var added: Int?
    @State private var moving: PlanGridRequest?
    @EnvironmentObject private var library: LibraryModel

    var body: some View {
        NavigationStack(path: $path) {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    weekHeader
                    // Seven days in a row can't take accessibility sizes;
                    // VoiceOver reads each day in full.
                    WeekStrip(plan: plan)
                        .dynamicTypeSize(...DynamicTypeSize.xxLarge)
                        .gesture(DragGesture(minimumDistance: 30).onEnded { value in
                            guard abs(value.translation.width) > abs(value.translation.height) else { return }
                            value.translation.width < 0 ? plan.nextWeek() : plan.previousWeek()
                        })
                    summary
                    Divider().padding(.top, 10)
                    PlanHiddenNote(hidden: plan.week?.hidden ?? 0)
                        .padding(.top, 12)
                    if let day = plan.shownDay {
                        dayView(day)
                    }
                }
                .padding(.horizontal)
            }
            .navigationTitle("Plan")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.large)
            #endif
            .navigationDestination(for: PlanRecipeLink.self) { RecipeView(recipeID: $0.id).id($0.id) }
            .modifier(PlanUndoNotice(plan: plan, added: $added, failed: { problem = $0 }))
            .sheet(item: $adding) { request in
                PlanRecipePicker(plan: plan, request: request)
                    .presentationDetents([.large])
            }
            .sheet(item: $shopping) { request in
                PlanReviewSheet(library: library, request: request) { added = $0 }
            }
            .sheet(item: $moving) { request in PlanWeekGrid(plan: plan, request: request) }
            .modifier(PlanProblemAlert(problem: $problem))
            .animation(reduceMotion ? nil : .default, value: plan.week)
        }
        .onAppear { if !plan.loaded { plan.reload() } }
        .onReceive(NotificationCenter.default.publisher(for: .NSCalendarDayChanged)) { _ in plan.refreshToday() }
        .onChange(of: scenePhase) { _, phase in if phase == .active { plan.refreshToday() } }
    }

    private var weekHeader: some View {
        HStack(spacing: 16) {
            Text(plan.title).font(.headline)
            Spacer()
            if !plan.isThisWeek {
                Button("Today") { plan.showToday() }
            }
            Button("Previous Week", systemImage: "chevron.left") { plan.previousWeek() }
                .labelStyle(.iconOnly)
            Button("Next Week", systemImage: "chevron.right") { plan.nextWeek() }
                .labelStyle(.iconOnly)
        }
        .font(.headline)
        .padding(.bottom, 8)
    }

    @ViewBuilder
    private var summary: some View {
        if plan.isThisWeek || (plan.days.first?.date ?? "") > plan.today {
            let n = plan.mealsFromToday
            let layout = typeSize.isAccessibilitySize
                ? AnyLayout(VStackLayout(alignment: .leading, spacing: 6)) : AnyLayout(HStackLayout())
            layout {
                Text(n == 1 ? "1 meal from today" : "\(n) meals from today")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                if !typeSize.isAccessibilitySize { Spacer() }
                if let range = plan.reviewRange {
                    Button("Add to Groceries", systemImage: "cart.badge.plus") {
                        shopping = PlanReviewRequest(
                            from: range.from, to: range.to, dates: plan.entryDates, today: plan.today)
                    }
                    .font(.subheadline)
                }
            }
            .padding(.top, 6)
        }
    }

    private func dayView(_ day: PlanDayDto) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(day.date == plan.today ? "Today, \(CalendarDay.weekday(day.date))" : CalendarDay.weekday(day.date))
                .font(.title2.weight(.bold))
                .padding(.top, 16)
                .padding(.bottom, 4)
                .accessibilityAddTraits(.isHeader)
            ForEach(day.meals, id: \.key) { meal in
                mealView(meal, on: day.date)
                Divider()
            }
        }
    }

    private func mealView(_ meal: PlanMealDto, on date: String) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 10) {
                let layout = typeSize.isAccessibilitySize
                    ? AnyLayout(VStackLayout(alignment: .leading, spacing: 2))
                    : AnyLayout(HStackLayout(spacing: 10))
                layout {
                    Text(meal.title).font(.headline)
                        .accessibilityAddTraits(.isHeader)
                    if meal.entries.isEmpty {
                        Text("Nothing planned").foregroundStyle(.secondary)
                    }
                }
                Spacer()
                if let m = meal.meal {
                    Button("Add to \(m.title)", systemImage: "plus") { adding = PlanAddRequest(date: date, meal: m) }
                        .labelStyle(.iconOnly)
                        .font(.title3)
                        .frame(minWidth: 44, minHeight: 44, alignment: .trailing)
                }
            }
            ForEach(meal.entries, id: \.id) { entry in
                entryView(entry, meal: meal, on: date)
            }
        }
        .padding(.vertical, 4)
    }

    @ViewBuilder
    private func entryView(_ entry: PlanEntryDto, meal: PlanMealDto, on date: String) -> some View {
        let recipe = plan.recipe(entry.recipe)
        let time = recipe.map { RecipeFormat.duration($0.totalTimeMinutes, fallback: $0.totalTime) } ?? ""
        NavigationLink(value: PlanRecipeLink(id: entry.recipe)) {
            if let recipe, let photo = recipe.coverPhotoId, let asset = recipe.coverAssetId {
                VStack(alignment: .leading, spacing: 4) {
                    PlanPhoto(photoID: photo, assetID: asset)
                    Text(entry.title).font(.title3.weight(.semibold))
                    if !time.isEmpty { Text(time).font(.subheadline).foregroundStyle(.secondary) }
                }
            } else {
                HStack(spacing: 12) {
                    PlanEntryThumb(plan: plan, entry: entry, side: 52)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(entry.title).font(.body)
                        if !time.isEmpty { Text(time).font(.subheadline).foregroundStyle(.secondary) }
                    }
                    Spacer(minLength: 0)
                }
            }
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .combine)
        .accessibilityLabel("\(entry.title), \(meal.title.lowercased())")
        .modifier(PlanEntryMenu(
            plan: plan, entry: entry,
            move: { moving = PlanGridRequest(mode: .move(entry, from: date, meal: meal.key)) },
            open: { path.append(PlanRecipeLink(id: entry.recipe)) },
            failed: { problem = $0 }))
    }
}

/// A planned recipe's photo, wide, on the iPhone's day view.
private struct PlanPhoto: View {
    @EnvironmentObject private var library: LibraryModel
    let photoID: String
    let assetID: String
    @State private var image: CGImage?

    var body: some View {
        Color.clear
            .aspectRatio(2.4, contentMode: .fit)
            .overlay {
                if let image {
                    Image(decorative: image, scale: 1).resizable().aspectRatio(contentMode: .fill)
                } else {
                    FondTheme.olive.opacity(0.12)
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
            .accessibilityHidden(true)
            .task(id: assetID) { image = await library.photo(photoID, assetID: assetID, maxPixels: 1200) }
    }
}

/// Seven days: the chosen one filled, today in olive, a dot for each meal (up
/// to three).
private struct WeekStrip: View {
    @ObservedObject var plan: PlanModel

    var body: some View {
        HStack(spacing: 0) {
            ForEach(plan.days) { day in
                let chosen = day.date == plan.day
                let today = day.date == plan.today
                Button { plan.show(day.date) } label: {
                    VStack(spacing: 6) {
                        Text(CalendarDay.narrowWeekday(day.date))
                            .font(.caption.weight(.medium))
                            .foregroundStyle(.secondary)
                        Text(CalendarDay.dayNumber(day.date))
                            .font(.title3.weight(today || chosen ? .bold : .regular))
                            .monospacedDigit()
                            .foregroundStyle(chosen ? Color.white : today ? FondTheme.olive : .primary)
                            .frame(width: 44, height: 44)
                            .background(Circle().fill(chosen ? FondTheme.olive : .clear))
                        HStack(spacing: 3) {
                            ForEach(0..<min(day.entryCount, 3), id: \.self) { _ in
                                Circle().fill(FondTheme.olive).frame(width: 5, height: 5)
                            }
                        }
                        .frame(height: 5)
                    }
                    .frame(maxWidth: .infinity)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(label(day, today: today))
                .accessibilityAddTraits(chosen ? .isSelected : [])
            }
        }
    }

    private func label(_ day: PlanDayDto, today: Bool) -> String {
        let meals = day.entryCount == 0 ? "nothing planned" : day.entryCount == 1 ? "1 meal" : "\(day.entryCount) meals"
        return [CalendarDay.spoken(day.date), today ? "today" : nil, meals].compactMap { $0 }.joined(separator: ", ")
    }
}

// MARK: - Mac and iPad: the board

/// The recipes to drag onto the board, in the content column.
struct PlanRecipeSource: View {
    @ObservedObject var plan: PlanModel
    @State private var query = ""

    private var shown: [VaultRecipeSummaryDto] {
        let text = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return plan.recipes }
        return plan.recipes.filter { $0.title.localizedStandardContains(text) }
    }

    var body: some View {
        List(shown, id: \.id) { recipe in
            HStack(spacing: 10) {
                RecipeThumbnail(recipe: recipe, side: 40)
                VStack(alignment: .leading, spacing: 2) {
                    Text(recipe.title).lineLimit(2)
                    let time = RecipeFormat.duration(recipe.totalTimeMinutes, fallback: recipe.totalTime)
                    if !time.isEmpty { Text(time).font(.caption).foregroundStyle(.secondary) }
                }
            }
            .draggable(PlanDrag.recipe(recipe.id)) {
                Label(recipe.title, systemImage: "fork.knife").padding(8)
            }
        }
        .searchable(text: $query, placement: .sidebar)
        .navigationTitle("Recipes")
        .navigationSubtitle("Drag onto a day")
        .onAppear { if !plan.loaded { plan.reload() } }
    }
}

/// What is dragged onto the board: a recipe to plan, or a planned meal to
/// move.
enum PlanDrag {
    private static let recipePrefix = "fond-plan-recipe:"
    private static let entryPrefix = "fond-plan-entry:"

    static func recipe(_ id: String) -> String { recipePrefix + id }
    static func entry(_ id: String) -> String { entryPrefix + id }
    static func recipeID(_ text: String) -> String? { strip(recipePrefix, text) }
    static func entryID(_ text: String) -> String? { strip(entryPrefix, text) }

    private static func strip(_ prefix: String, _ text: String) -> String? {
        text.hasPrefix(prefix) ? String(text.dropFirst(prefix.count)) : nil
    }
}

/// The week as a board: a column for each day, a row for each meal.
struct PlanBoard: View {
    private static let labelWidth: CGFloat = 92
    @ObservedObject var plan: PlanModel
    @Environment(\.scenePhase) private var scenePhase
    @State private var path: [PlanRecipeLink] = []
    @State private var adding: PlanAddRequest?
    @State private var target: PlanAddRequest?
    @State private var hovered: String?
    @State private var problem: String?
    @State private var shopping: PlanReviewRequest?
    @State private var added: Int?
    @State private var moving: PlanGridRequest?
    @EnvironmentObject private var library: LibraryModel

    /// The four meals, then any other meal planned this week.
    private var rows: [(key: String, meal: MealDto?, title: String)] {
        var out: [(key: String, meal: MealDto?, title: String)] = MealDto.allCases.map {
            ($0.title.lowercased(), $0, $0.title)
        }
        for day in plan.days {
            for meal in day.meals where meal.meal == nil && !out.contains(where: { $0.key == meal.key }) {
                out.append((meal.key, nil, meal.title))
            }
        }
        return out
    }

    var body: some View {
        NavigationStack(path: $path) {
            VStack(alignment: .leading, spacing: 8) {
                PlanHiddenNote(hidden: plan.week?.hidden ?? 0)
                    .padding(.horizontal)
                GeometryReader { space in
                    // The week shares the width; narrower than 96 pt a day,
                    // it scrolls sideways instead.
                    let column = max(96, (space.size.width - Self.labelWidth) / 7)
                    ScrollView([.horizontal, .vertical]) {
                        Grid(horizontalSpacing: 0, verticalSpacing: 0) {
                            GridRow {
                                Color.clear.frame(width: Self.labelWidth, height: 1)
                                ForEach(plan.days) { header($0, width: column).id($0.date).scrollTargetLayout() }
                            }
                            ForEach(rows, id: \.key) { row in
                                Divider().gridCellUnsizedAxes(.horizontal)
                                GridRow(alignment: .top) {
                                    Text(row.title)
                                        .font(.subheadline.weight(.medium))
                                        .foregroundStyle(.secondary)
                                        .frame(width: Self.labelWidth - 12, alignment: .leading)
                                        .padding(.top, 10)
                                        .padding(.leading, 12)
                                        .accessibilityAddTraits(.isHeader)
                                    ForEach(plan.days) { day in
                                        cell(day, key: row.key, meal: row.meal, width: column)
                                    }
                                }
                            }
                        }
                    }
                    .defaultScrollAnchor(.topLeading)
                    // Narrower than the week, it scrolls a whole day at a time.
                    .scrollTargetBehavior(.viewAligned)
                }
            }
            .navigationTitle("Plan")
            .navigationSubtitle(plan.range)
            .toolbar {
                ToolbarItem {
                    ControlGroup {
                        Button("Previous Week", systemImage: "chevron.left") { plan.previousWeek() }
                        Button("This Week") { plan.showToday() }
                        Button("Next Week", systemImage: "chevron.right") { plan.nextWeek() }
                    }
                }
                ToolbarItem {
                    // Title and icon, which a toolbar would otherwise reduce to
                    // the icon on iPad.
                    Button {
                        if let range = plan.reviewRange {
                            shopping = PlanReviewRequest(
                                from: range.from, to: range.to, dates: plan.entryDates, today: plan.today)
                        }
                    } label: {
                        HStack(spacing: 6) {
                            Image(systemName: "cart.badge.plus")
                            Text("Add to Groceries")
                        }
                    }
                    .accessibilityLabel("Add to Groceries")
                    .disabled(plan.reviewRange == nil)
                    .help(plan.reviewRange == nil
                          ? "Plan meals from today on to shop for them" : "Add this week’s ingredients to the grocery list")
                }
            }
            .sheet(item: $shopping) { request in
                PlanReviewSheet(library: library, request: request) { added = $0 }
            }
            .sheet(item: $moving) { request in PlanWeekGrid(plan: plan, request: request) }
            .navigationDestination(for: PlanRecipeLink.self) { RecipeView(recipeID: $0.id).id($0.id) }
            .modifier(PlanUndoNotice(plan: plan, added: $added, failed: { problem = $0 }))
            #if os(iOS)
            .sheet(item: $adding) { request in PlanRecipePicker(plan: plan, request: request) }
            #endif
            .modifier(PlanProblemAlert(problem: $problem))
        }
        .onAppear { if !plan.loaded { plan.reload() } }
        .onReceive(NotificationCenter.default.publisher(for: .NSCalendarDayChanged)) { _ in plan.refreshToday() }
        .onChange(of: scenePhase) { _, phase in if phase == .active { plan.refreshToday() } }
    }

    private func header(_ day: PlanDayDto, width: CGFloat) -> some View {
        let today = day.date == plan.today
        return HStack(spacing: 6) {
            Text(today ? "Today" : CalendarDay.shortWeekday(day.date))
                .foregroundStyle(today ? FondTheme.olive : .secondary)
                .fontWeight(today ? .semibold : .regular)
            Text(CalendarDay.dayNumber(day.date))
                .fontWeight(.semibold)
                .monospacedDigit()
                .foregroundStyle(today ? Color.white : .primary)
                .padding(.horizontal, today ? 7 : 0)
                .padding(.vertical, today ? 2 : 0)
                .background(Capsule().fill(today ? FondTheme.olive : .clear))
        }
        .font(.subheadline)
        .frame(width: width - 10, alignment: .leading)
        .padding(.leading, 10)
        .padding(.vertical, 10)
        .background(today ? FondTheme.olive.opacity(0.06) : .clear)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel([CalendarDay.spoken(day.date), today ? "today" : nil].compactMap { $0 }.joined(separator: ", "))
        .accessibilityAddTraits(.isHeader)
    }

    private func cell(_ day: PlanDayDto, key: String, meal: MealDto?, width: CGFloat) -> some View {
        let entries = day.meals.first { $0.key == key }?.entries ?? []
        let request = meal.map { PlanAddRequest(date: day.date, meal: $0) }
        let targeted = request != nil && target == request
        // + only where there's room to plan: empty squares from today on.
        // Filled or past squares show it on hover (Mac); iPad keeps it on
        // filled ones, since touch has no hover. Every square has an Add
        // action for VoiceOver.
        #if os(macOS)
        let plus = (entries.isEmpty && day.date >= plan.today) || hovered == request?.id
        #else
        let plus = day.date >= plan.today || !entries.isEmpty
        #endif
        return VStack(alignment: .leading, spacing: 8) {
            ForEach(entries, id: \.id) { entry in
                Button { path.append(PlanRecipeLink(id: entry.recipe)) } label: {
                    VStack(alignment: .leading, spacing: 4) {
                        PlanEntryThumb(plan: plan, entry: entry, side: 56)
                        Text(entry.title)
                            .font(.callout)
                            .lineLimit(3)
                            .multilineTextAlignment(.leading)
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .help("Open \(entry.title)")
                .accessibilityLabel("\(entry.title), \(key), \(CalendarDay.spoken(day.date))")
                .draggable(PlanDrag.entry(entry.id)) {
                    Label(entry.title, systemImage: "fork.knife").padding(8)
                }
                .modifier(PlanEntryMenu(
                    plan: plan, entry: entry,
                    move: { moving = PlanGridRequest(mode: .move(entry, from: day.date, meal: key)) },
                    open: { path.append(PlanRecipeLink(id: entry.recipe)) },
                    failed: { problem = $0 }))
            }
            if let request {
                addButton(request, label: "Add to \(request.meal.title), \(CalendarDay.spoken(day.date))")
                    .opacity(plus ? 1 : 0)
                    .accessibilityHidden(!plus)
            }
        }
        .padding(8)
        .frame(width: width, alignment: .topLeading)
        .frame(minHeight: 110, maxHeight: .infinity, alignment: .topLeading)
        .contentShape(Rectangle())
        #if os(macOS)
        .onHover { inside in
            if inside { hovered = request?.id } else if hovered == request?.id { hovered = nil }
        }
        #endif
        .accessibilityAction(named: "Add") { if let request { adding = request } }
        .background(day.date == plan.today ? FondTheme.olive.opacity(0.06) : .clear)
        .overlay {
            if targeted {
                RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .strokeBorder(FondTheme.olive, style: StrokeStyle(lineWidth: 2, dash: [5, 4]))
                    .padding(3)
            }
        }
        .dropDestination(for: String.self) { items, _ in
            guard let request else { return false }
            if let id = items.compactMap(PlanDrag.recipeID).first {
                Task {
                    do { try await plan.add(id, on: request.date, meal: request.meal) } catch {
                        problem = "The recipe couldn’t be planned."
                    }
                }
                return true
            }
            guard let id = items.compactMap(PlanDrag.entryID).first,
                  let entry = plan.days.flatMap({ $0.meals.flatMap(\.entries) }).first(where: { $0.id == id })
            else { return false }
            Task {
                do { try await plan.move(entry, to: request.date, meal: request.meal) } catch {
                    problem = "The meal couldn’t be moved."
                }
            }
            return true
        } isTargeted: { inside in
            if inside { target = request } else if target == request { target = nil }
        }
    }

    @ViewBuilder
    private func addButton(_ request: PlanAddRequest, label: String) -> some View {
        #if os(macOS)
        Button(label, systemImage: "plus") { adding = request }
            .labelStyle(.iconOnly)
            .buttonStyle(.borderless)
            .foregroundStyle(.secondary)
            .popover(item: Binding(
                get: { adding == request ? adding : nil },
                set: { adding = $0 }
            )) { request in
                PlanRecipePicker(plan: plan, request: request, compact: true)
            }
        #else
        Button(label, systemImage: "plus") { adding = request }
            .labelStyle(.iconOnly)
            .buttonStyle(.borderless)
            .foregroundStyle(.secondary)
            .frame(minWidth: 44, minHeight: 44, alignment: .topLeading)
        #endif
    }
}

// MARK: - Shop for the week

/// The week's review to open: the days it covers.
struct PlanReviewRequest: Identifiable {
    let id = UUID()
    let from: String
    let to: String
    let dates: [String: String]
    let today: String
}

/// Add to Groceries for the week (D3-A), as the owner chose it (T026): one
/// combined list, To Buy selected, with the recipes a row away (iPhone) or
/// beside it (Mac, iPad) to leave one out or change its servings.
struct PlanReviewSheet: View {
    @StateObject private var review: PlanReviewModel
    private let library: LibraryModel
    let added: (Int) -> Void
    @Environment(\.dismiss) private var dismiss
    #if os(iOS)
    @Environment(\.horizontalSizeClass) private var sizeClass
    #endif

    init(library: LibraryModel, request: PlanReviewRequest, added: @escaping (Int) -> Void) {
        _review = StateObject(wrappedValue: PlanReviewModel(
            library: library, from: request.from, to: request.to, dates: request.dates, today: request.today))
        self.library = library
        self.added = added
    }

    private var sideBySide: Bool {
        #if os(iOS)
        sizeClass == .regular
        #else
        true
        #endif
    }

    var body: some View {
        NavigationStack {
            content
                .navigationTitle("Add to Groceries")
                .navigationSubtitle(CalendarDay.range(review.from, review.to))
                #if os(iOS)
                .navigationBarTitleDisplayMode(.inline)
                #endif
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                    ToolbarItem(placement: .confirmationAction) {
                        let n = review.selected.count
                        Button(n == 0 ? "Add" : "Add \(n)") { add() }
                            #if os(iOS)
                            .buttonStyle(.borderedProminent)
                            #endif
                            .disabled(review.phase != .ready || n == 0 || review.adding)
                            .accessibilityLabel("Add \(n) to Groceries")
                    }
                }
        }
        .tint(FondTheme.olive)
        #if os(macOS)
        .frame(width: 860, height: 560)
        #endif
        .task { await review.load() }
        .alert("Too many items to add at once", isPresented: $review.tooLarge) {
            Button("OK", role: .cancel) {}
        } message: {
            Text("Nothing was added. Leave out a recipe or two, then add those separately.")
        }
        .alert("Groceries", isPresented: $review.failed) {
            Button("OK", role: .cancel) {}
        } message: {
            Text("Those items couldn’t be added.")
        }
    }

    @ViewBuilder
    private var content: some View {
        switch review.phase {
        case .loading:
            ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
        case .unavailable(let message):
            ContentUnavailableView("Nothing to add", systemImage: "cart", description: Text(message))
        case .ready:
            if sideBySide {
                HStack(spacing: 0) {
                    PlanReviewRecipes(review: review, showsHint: false)
                        .frame(width: 360)
                    Divider()
                    lineList(withRecipesRow: false)
                }
            } else {
                lineList(withRecipesRow: true)
            }
        }
    }

    private func lineList(withRecipesRow: Bool) -> some View {
        List {
            if review.refreshed || withRecipesRow || (review.toBuy.isEmpty && !review.inPantry.isEmpty) {
                Section {
                    if review.refreshed {
                        Text("Your plan changed, so check this again. Nothing was added yet.")
                            .font(.subheadline)
                            .listRowSeparator(.hidden)
                    }
                    if withRecipesRow {
                        NavigationLink {
                            PlanReviewRecipes(review: review, showsHint: true)
                                .navigationTitle("Recipes")
                                .navigationSubtitle(CalendarDay.range(review.from, review.to))
                        } label: {
                            recipesSummary
                        }
                    }
                    if review.toBuy.isEmpty, !review.inPantry.isEmpty {
                        Text("Your pantry has everything. Select anything you’re low on.")
                            .font(.subheadline)
                            .foregroundStyle(.secondary)
                            .listRowSeparator(.hidden)
                    }
                }
            }
            section("To Buy", review.toBuy)
            section("In Your Pantry", review.inPantry)
            section("Optional", review.optional)
        }
        .listStyle(.plain)
    }

    private var recipesSummary: some View {
        HStack(spacing: 12) {
            HStack(spacing: 4) {
                ForEach(review.included.prefix(5), id: \.id) { recipe in
                    if let summary = library.plan.recipe(recipe.id) {
                        RecipeThumbnail(recipe: summary, side: 30)
                    } else {
                        Text(recipe.title.first.map { String($0).uppercased() } ?? "·")
                            .font(.footnote.weight(.semibold))
                            .foregroundStyle(FondTheme.olive)
                            .frame(width: 30, height: 30)
                            .background(FondTheme.olive.opacity(0.12), in: RoundedRectangle(cornerRadius: 7, style: .continuous))
                    }
                }
            }
            .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                let n = review.included.count
                Text(n == 1 ? "1 recipe" : "\(n) recipes").font(.headline)
                Text(review.leftOut == 0 ? "None left out" : "\(review.leftOut) left out")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
            }
            Spacer(minLength: 0)
        }
        .padding(10)
        .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .listRowSeparator(.hidden)
        .accessibilityElement(children: .combine)
        .accessibilityHint("Leave one out, or change servings")
    }

    @ViewBuilder
    private func section(_ title: String, _ lines: [PlanReviewLineDto]) -> some View {
        if !lines.isEmpty {
            Section("\(title) · \(lines.count)") {
                ForEach(lines, id: \.key) { line in
                    SelectableRow(selected: review.isSelected(line)) {
                        review.toggle(line)
                    } content: {
                        PlanReviewLineRow(line: line)
                    }
                    #if os(iOS)
                    .listRowInsets(.vertical, 0)
                    #endif
                }
            }
        }
    }

    private func add() {
        Task {
            if let count = await review.add() {
                added(count)
                dismiss()
            }
        }
    }
}

/// The planned recipes in the review: include each or leave it out, and
/// change its servings.
private struct PlanReviewRecipes: View {
    @ObservedObject var review: PlanReviewModel
    let showsHint: Bool

    var body: some View {
        List {
            if showsHint {
                Text("Leave one out, or change how many you’re cooking for. Amounts update as you go.")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .listRowSeparator(.hidden)
            }
            Section("Recipes · \(review.included.count)") {
                ForEach(review.recipes, id: \.id) { recipe in
                    row(recipe)
                }
            }
        }
        .listStyle(.plain)
    }

    private func row(_ recipe: PlanReviewRecipeDto) -> some View {
        HStack(spacing: 12) {
            SelectableRow(selected: recipe.included) {
                Task { await review.setIncluded(recipe, !recipe.included) }
            } content: {
                VStack(alignment: .leading, spacing: 2) {
                    Text(recipe.title).foregroundStyle(recipe.included ? .primary : .secondary)
                    Text(review.detail(recipe)).font(.caption).foregroundStyle(.secondary)
                }
            }
            if recipe.included, let servings = recipe.servings, recipe.baseServings != nil {
                Stepper(value: Binding(
                    get: { Int(servings) },
                    set: { new in Task { await review.setServings(recipe, UInt32(max(1, new))) } }
                ), in: 1...99) {
                    Text("\(servings)").monospacedDigit()
                }
                .fixedSize()
                .accessibilityLabel("Servings for \(recipe.title)")
                .accessibilityValue("\(servings)")
            }
        }
    }
}

/// One line of the review: the name over the recipes it's for, and the
/// combined amount.
private struct PlanReviewLineRow: View {
    let line: PlanReviewLineDto
    @Environment(\.dynamicTypeSize) private var typeSize

    private var quantity: String { line.quantity.map(KitchenNumerals.typographic) ?? "" }

    private var note: String {
        let pantry = line.matchedName.flatMap { name in
            name.compare(line.name, options: [.caseInsensitive, .diacriticInsensitive]) == .orderedSame ? nil : "as \(name)"
        }
        return ([pantry] + [line.recipes.map(\.title).joined(separator: " · ")]
                + [line.onList ? "Already on your list" : nil])
            .compactMap { $0?.isEmpty == false ? $0 : nil }.joined(separator: " · ")
    }

    var body: some View {
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 2) {
                Text(line.name)
                if typeSize.isAccessibilitySize, !quantity.isEmpty { amount }
                if !note.isEmpty {
                    Text(note).font(.caption).foregroundStyle(.secondary).lineLimit(2)
                }
            }
            if !typeSize.isAccessibilitySize {
                Spacer(minLength: 8)
                amount.layoutPriority(1)
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(
            [line.name, quantity.isEmpty ? nil : KitchenNumerals.spoken(quantity), note.isEmpty ? nil : note]
                .compactMap { $0 }.joined(separator: ", "))
    }

    private var amount: some View {
        Text(quantity).monospacedDigit().foregroundStyle(.secondary)
    }
}


// MARK: - The week grid

/// Moving a meal, or planning a recipe from its screen.
struct PlanGridRequest: Identifiable {
    enum Mode {
        /// A planned meal and the day and meal (stored key) it is in.
        case move(PlanEntryDto, from: String, meal: String)
        case add(recipe: String, title: String)
    }

    let id = UUID()
    let mode: Mode
}

/// One week of days by meals, showing what's planned: one tap on a square
/// moves the meal there, or plans the recipe, with Undo (plan Revisions, T015).
struct PlanWeekGrid: View {
    @ObservedObject var plan: PlanModel
    let request: PlanGridRequest
    /// Called with the Undo message after a recipe is planned.
    var planned: ((String) -> Void)?
    @EnvironmentObject private var library: LibraryModel
    @Environment(\.dismiss) private var dismiss
    @State private var day: String?
    @State private var week: PlanWeekDto?
    @State private var chosen: String?
    @State private var problem: String?
    @ScaledMetric(relativeTo: .subheadline) private var labelWidth: CGFloat = 52
    @ScaledMetric(relativeTo: .body) private var squareHeight: CGFloat = 48

    private var title: String {
        switch request.mode {
        case .move(let entry, _, _): "Move \(entry.title)"
        case .add: "Add to Plan"
        }
    }

    private var subtitle: String {
        switch request.mode {
        case .move(_, let date, let meal):
            let day = date == plan.today ? "today" : CalendarDay.weekday(date)
            return "From \(day) \(MealDto.allCases.first { $0.title.lowercased() == meal }?.title.lowercased() ?? meal)"
        case .add(_, let title): return title
        }
    }

    var body: some View {
        NavigationStack {
            VStack(alignment: .leading, spacing: 12) {
                HStack {
                    Text(range).font(.headline)
                    Spacer()
                    Button("Previous Week", systemImage: "chevron.left") { show(week?.previous) }
                        .labelStyle(.iconOnly)
                        .disabled(week?.previous == nil)
                    Button("Next Week", systemImage: "chevron.right") { show(week?.next) }
                        .labelStyle(.iconOnly)
                        .disabled(week?.next == nil)
                }
                .font(.title3)
                grid
                Spacer(minLength: 0)
            }
            .padding()
            .navigationTitle(title)
            .navigationSubtitle(subtitle)
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel", systemImage: "xmark") { dismiss() }
                }
            }
        }
        .tint(FondTheme.olive)
        #if os(macOS)
        .frame(width: 460, height: 520)
        #else
        .presentationDetents([.large])
        #endif
        .task(id: day) { await load() }
        .modifier(PlanProblemAlert(problem: $problem))
    }

    private var range: String {
        guard let first = week?.days.first?.date, let last = week?.days.last?.date else { return "" }
        return CalendarDay.range(first, last)
    }

    private var grid: some View {
        Grid(horizontalSpacing: 6, verticalSpacing: 6) {
            GridRow {
                Color.clear.frame(width: labelWidth, height: 1)
                ForEach(MealDto.allCases) { meal in
                    Text(meal.title).font(.caption).foregroundStyle(.secondary)
                        .frame(maxWidth: .infinity)
                }
            }
            ForEach(week?.days ?? []) { day in
                GridRow {
                    VStack(alignment: .leading, spacing: 0) {
                        Text(day.date == plan.today ? "Today" : CalendarDay.shortWeekday(day.date))
                            .font(.subheadline.weight(.semibold))
                            .foregroundStyle(day.date == plan.today ? FondTheme.olive
                                             : day.date < plan.today ? .secondary : .primary)
                        Text(CalendarDay.short(day.date)).font(.caption2).foregroundStyle(.secondary)
                    }
                    .frame(width: labelWidth, alignment: .leading)
                    .accessibilityHidden(true)
                    ForEach(MealDto.allCases) { meal in square(day, meal) }
                }
            }
        }
    }

    private func isOrigin(_ date: String, _ meal: MealDto) -> Bool {
        if case .move(_, let from, let key) = request.mode { return from == date && key == meal.title.lowercased() }
        return false
    }

    private func square(_ day: PlanDayDto, _ meal: MealDto) -> some View {
        let entries = day.meals.first { $0.meal == meal }?.entries ?? []
        let origin = isOrigin(day.date, meal)
        let key = "\(day.date):\(meal)"
        let picked = chosen == key
        return Button { choose(day.date, meal) } label: {
            ZStack {
                RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .fill(picked ? AnyShapeStyle(FondTheme.olive) : AnyShapeStyle(.quaternary.opacity(0.5)))
                if picked {
                    Image(systemName: "checkmark").font(.headline).foregroundStyle(.white)
                } else if origin {
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .strokeBorder(.secondary, style: StrokeStyle(lineWidth: 1.5, dash: [4, 3]))
                    Text("Here").font(.caption).foregroundStyle(.secondary)
                } else {
                    HStack(spacing: 2) {
                        ForEach(entries.prefix(2), id: \.id) { entry in
                            PlanEntryThumb(plan: plan, entry: entry, side: 26)
                        }
                    }
                }
            }
            .frame(height: squareHeight)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(origin || chosen != nil)
        .accessibilityLabel(label(day.date, meal, entries: entries.count, origin: origin))
    }

    private func label(_ date: String, _ meal: MealDto, entries: Int, origin: Bool) -> String {
        let planned = entries == 0 ? "nothing planned" : entries == 1 ? "1 meal planned" : "\(entries) meals planned"
        return [CalendarDay.spoken(date), date == plan.today ? "today" : nil, meal.title.lowercased(),
                origin ? "where it is now" : planned].compactMap { $0 }.joined(separator: ", ")
    }

    private func show(_ date: String?) {
        if let date { day = date }
    }

    private func load() async {
        let (day, first) = (day ?? start, plan.firstWeekday)
        if self.day == nil { self.day = day }
        let found = try? await library.perform { vault, _ in try vault.planWeek(day: day, firstWeekday: first) }
        if let found { week = found }
    }

    /// The meal's own week, or this week when adding.
    private var start: String {
        if case .move(_, let from, _) = request.mode { return from }
        return plan.today
    }

    private func choose(_ date: String, _ meal: MealDto) {
        chosen = "\(date):\(meal)"
        Task {
            do {
                switch request.mode {
                case .move(let entry, _, _):
                    try await plan.move(entry, to: date, meal: meal)
                case .add(let recipe, let title):
                    try await plan.addWithUndo(recipe, title: title, on: date, meal: meal)
                    if let message = plan.undo?.message { planned?(message) }
                }
                try? await Task.sleep(for: .milliseconds(250))
                dismiss()
            } catch {
                chosen = nil
                problem = "That couldn’t be saved."
            }
        }
    }
}
