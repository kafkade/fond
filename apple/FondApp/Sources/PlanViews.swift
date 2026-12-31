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

/// Open and Remove, on touch and hold or right-click.
private struct PlanEntryMenu: ViewModifier {
    @ObservedObject var plan: PlanModel
    let entry: PlanEntryDto
    let open: () -> Void
    let failed: (String) -> Void

    func body(content: Content) -> some View {
        content
            .contextMenu {
                Button("Open Recipe", systemImage: "book.closed", action: open)
                Divider()
                Button("Remove", systemImage: "trash", role: .destructive, action: remove)
            }
            .accessibilityAction(named: "Remove", remove)
    }

    private func remove() {
        Task {
            do { try await plan.remove(entry) } catch { failed("The meal couldn’t be removed.") }
        }
    }
}

/// The Undo notice for the last remove or move, gone after eight seconds.
private struct PlanUndoNotice: ViewModifier {
    @ObservedObject var plan: PlanModel
    let failed: (String) -> Void

    func body(content: Content) -> some View {
        content
            .safeAreaInset(edge: .bottom) {
                if let undo = plan.undo {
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
        compact ? "\(request.meal.title), \(PlanDay.weekday(request.date))" : "Add to \(PlanDay.weekday(request.date))"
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
                    .navigationSubtitle(PlanDay.short(request.date))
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
                .onSubmit { if let first = found?.first { add(first) } }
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
                .accessibilityHint("Adds it to \(request.meal.title.lowercased()), \(PlanDay.spoken(request.date))")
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
                try await plan.add(recipe.id, on: request.date, meal: request.meal)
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
            .modifier(PlanUndoNotice(plan: plan, failed: { problem = $0 }))
            .sheet(item: $adding) { request in
                PlanRecipePicker(plan: plan, request: request)
                    .presentationDetents([.large])
            }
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
            Text(n == 1 ? "1 meal from today" : "\(n) meals from today")
                .font(.subheadline)
                .foregroundStyle(.secondary)
                .padding(.top, 6)
        }
    }

    private func dayView(_ day: PlanDayDto) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(day.date == plan.today ? "Today, \(PlanDay.weekday(day.date))" : PlanDay.weekday(day.date))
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
        VStack(alignment: .leading, spacing: 10) {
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
                        .frame(minWidth: 44, minHeight: 44)
                }
            }
            ForEach(meal.entries, id: \.id) { entry in
                entryView(entry, meal: meal)
            }
        }
        .padding(.vertical, 4)
    }

    @ViewBuilder
    private func entryView(_ entry: PlanEntryDto, meal: PlanMealDto) -> some View {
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
            plan: plan, entry: entry, open: { path.append(PlanRecipeLink(id: entry.recipe)) },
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
                        Text(PlanDay.narrowWeekday(day.date))
                            .font(.caption.weight(.medium))
                            .foregroundStyle(.secondary)
                        Text(PlanDay.dayNumber(day.date))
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
        return [PlanDay.spoken(day.date), today ? "today" : nil, meals].compactMap { $0 }.joined(separator: ", ")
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

/// What is dragged onto the board: a recipe to plan.
enum PlanDrag {
    private static let prefix = "fond-plan-recipe:"

    static func recipe(_ id: String) -> String { prefix + id }
    static func recipeID(_ text: String) -> String? {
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
    @State private var problem: String?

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
                    ScrollViewReader { scroller in
                    ScrollView([.horizontal, .vertical]) {
                        Grid(horizontalSpacing: 0, verticalSpacing: 0) {
                            GridRow {
                                Color.clear.frame(width: Self.labelWidth, height: 1)
                                ForEach(plan.days) { header($0, width: column).id($0.date) }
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
                    // When the week doesn't fit, open on today's column.
                    .task(id: plan.week?.days.first?.date) {
                        guard plan.isThisWeek, column * 7 + Self.labelWidth > space.size.width else { return }
                        scroller.scrollTo(plan.today, anchor: .topLeading)
                    }
                    }
                }
            }
            .navigationTitle("Plan")
            .navigationSubtitle(plan.range)
            .toolbar {
                ToolbarItem {
                    ControlGroup {
                        Button("Previous Week", systemImage: "chevron.left") { plan.previousWeek() }
                        Button("This Week") { plan.showToday() }
                            .disabled(plan.isThisWeek)
                        Button("Next Week", systemImage: "chevron.right") { plan.nextWeek() }
                    }
                }
            }
            .navigationDestination(for: PlanRecipeLink.self) { RecipeView(recipeID: $0.id).id($0.id) }
            .modifier(PlanUndoNotice(plan: plan, failed: { problem = $0 }))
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
            Text(today ? "Today" : PlanDay.shortWeekday(day.date))
                .foregroundStyle(today ? FondTheme.olive : .secondary)
                .fontWeight(today ? .semibold : .regular)
            Text(PlanDay.dayNumber(day.date))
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
        .accessibilityLabel([PlanDay.spoken(day.date), today ? "today" : nil].compactMap { $0 }.joined(separator: ", "))
        .accessibilityAddTraits(.isHeader)
    }

    private func cell(_ day: PlanDayDto, key: String, meal: MealDto?, width: CGFloat) -> some View {
        let entries = day.meals.first { $0.key == key }?.entries ?? []
        let request = meal.map { PlanAddRequest(date: day.date, meal: $0) }
        let targeted = request != nil && target == request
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
                .accessibilityLabel("\(entry.title), \(key), \(PlanDay.spoken(day.date))")
                .modifier(PlanEntryMenu(
                    plan: plan, entry: entry, open: { path.append(PlanRecipeLink(id: entry.recipe)) },
                    failed: { problem = $0 }))
            }
            if let request {
                addButton(request, label: "Add to \(request.meal.title), \(PlanDay.spoken(day.date))")
            }
        }
        .padding(8)
        .frame(width: width, alignment: .topLeading)
        .frame(minHeight: 110, alignment: .topLeading)
        .background(day.date == plan.today ? FondTheme.olive.opacity(0.06) : .clear)
        .overlay {
            if targeted {
                RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .strokeBorder(FondTheme.olive, style: StrokeStyle(lineWidth: 2, dash: [5, 4]))
                    .padding(3)
            }
        }
        .dropDestination(for: String.self) { items, _ in
            guard let request, let id = items.compactMap(PlanDrag.recipeID).first else { return false }
            Task {
                do { try await plan.add(id, on: request.date, meal: request.meal) } catch {
                    problem = "The recipe couldn’t be planned."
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
