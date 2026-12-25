import SwiftUI
import FondKit

/// The grocery list (#190, R-12): what to buy by store aisle, then what's in
/// the cart. On iPhone a Store Mode toggle makes rows bigger and keeps Clear
/// in reach; the items and actions are the same. Checkmarks mean "in the
/// cart" and belong here, not in the pantry.
///
/// At regular width the list is the content column and the selected line is
/// edited in the detail column; at compact width rows push the editor.
struct GroceryList: View {
    @ObservedObject var groceries: GroceryModel
    /// An item of the selected line at regular width; `nil` at compact width.
    var selection: Binding<String?>?
    /// Shown over a recipe, with Done.
    var inSheet = false
    @EnvironmentObject private var library: LibraryModel
    @Environment(\.dismiss) private var dismiss
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @StateObject private var clearing = GroceryClearFlow()
    @AppStorage("fond.groceries.storeMode") private var storeMode = false
    @State private var adding = false
    @State private var newName = ""
    @State private var newQuantity = ""
    @State private var newUnit = ""
    @State private var problem: String?

    /// Store Mode is for the phone in the store.
    private var offersStoreMode: Bool {
        #if os(iOS)
        selection == nil && UIDevice.current.userInterfaceIdiom == .phone
        #else
        false
        #endif
    }

    private var inStore: Bool { offersStoreMode && storeMode }

    var body: some View {
        list
            .listStyle(.plain)
            .animation(reduceMotion ? nil : .default, value: groceries.list)
            .navigationTitle("Groceries")
            .navigationSubtitle(groceries.summary)
            #if os(iOS)
            .navigationBarTitleDisplayMode(.large)
            #endif
            .toolbar { toolbar }
            .overlay { overlay }
            .safeAreaInset(edge: .bottom) { bottomBar }
            .alert("Add to Groceries", isPresented: $adding) {
                TextField("Name", text: $newName)
                TextField("Quantity (optional)", text: $newQuantity)
                TextField("Unit (optional)", text: $newUnit)
                Button("Add") { add() }
                    .disabled(newName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                Button("Cancel", role: .cancel) { clearDraft() }
            }
            .alert("Groceries", isPresented: Binding(
                get: { problem != nil || clearing.failed },
                set: { if !$0 { problem = nil; clearing.failed = false } }
            )) {
                Button("OK", role: .cancel) {}
            } message: {
                Text(problem ?? "The cart couldn’t be cleared.")
            }
            .sheet(item: $clearing.offer, onDismiss: { Task { await clearing.dismissed() } }) { _ in
                RestockSheet(flow: clearing)
            }
            .task(id: groceries.undo) {
                guard groceries.undo != nil else { return }
                try? await Task.sleep(for: .seconds(8))
                if !Task.isCancelled { groceries.undo = nil }
            }
            .onAppear { if !groceries.loaded { groceries.reload() } }
    }

    @ViewBuilder
    private var list: some View {
        if let selection {
            List(selection: selection) { sections }
        } else {
            List { sections }
        }
    }

    @ViewBuilder
    private var sections: some View {
        ForEach(groceries.list.toBuy, id: \.aisle) { aisle in
            Section {
                ForEach(aisle.lines) { row($0) }
            } header: {
                head(aisle.aisle.title)
            }
        }
        if !groceries.list.inCart.isEmpty {
            Section {
                ForEach(groceries.list.inCart) { row($0) }
            } header: {
                HStack {
                    head("In Cart · \(groceries.list.inCart.count)")
                    if !inStore {
                        Spacer()
                        Button("Clear", action: clear)
                            .buttonStyle(.borderless)
                            .foregroundStyle(FondTheme.olive)
                            .disabled(clearing.working)
                            .help("Take what’s in the cart off the list")
                            .accessibilityLabel("Clear Cart")
                    }
                }
            }
        }
        if groceries.list.hidden > 0 {
            Text(groceries.list.hidden == 1
                 ? "1 item from a deleted recipe is hidden. Restore the recipe to see it."
                 : "\(groceries.list.hidden) items from deleted recipes are hidden. Restore the recipes to see them.")
                .font(.footnote)
                .foregroundStyle(.secondary)
                .listRowSeparator(.hidden)
        }
    }

    @ViewBuilder
    private func head(_ title: String) -> some View {
        if inStore {
            Text(title).font(.title3.bold()).foregroundStyle(Color.primary)
        } else {
            Text(title)
        }
    }

    @ViewBuilder
    private func row(_ line: GroceryLineDto) -> some View {
        Group {
            if selection == nil {
                NavigationLink {
                    GroceryLineEditor(groceries: groceries, itemID: line.id)
                } label: {
                    GroceryRow(line: line, large: inStore) { setChecked(line, !line.checked) }
                }
                .navigationLinkIndicatorVisibility(.hidden)
                #if os(iOS)
                .listRowInsets(.vertical, inStore ? 6 : nil)
                #endif
            } else {
                GroceryRow(line: line, large: false) { setChecked(line, !line.checked) }
                    .tag(line.id)
            }
        }
        .swipeActions(edge: .trailing, allowsFullSwipe: false) {
            Button("Delete", systemImage: "trash", role: .destructive) { delete(line) }
        }
        .contextMenu {
            Button(line.checked ? "Move Back to List" : "Put in Cart",
                   systemImage: line.checked ? "arrow.uturn.backward" : "checkmark.circle") {
                setChecked(line, !line.checked)
            }
            Picker("Aisle", systemImage: "square.grid.2x2", selection: Binding(
                get: { line.aisle }, set: { move(line, to: $0) }
            )) {
                ForEach(groceryAisles(), id: \.self) { Text($0.title).tag($0) }
            }
            .pickerStyle(.menu)
            Divider()
            Button("Delete", systemImage: "trash", role: .destructive) { delete(line) }
        }
    }

    private var removeRecipeMenu: some View {
        Menu("Remove Recipe", systemImage: "book.closed") {
            ForEach(groceries.list.recipes) { recipe in
                Button(recipe.title) { remove(recipe) }
            }
        }
        .help("Take everything a recipe added off the list")
    }

    @ToolbarContentBuilder
    private var toolbar: some ToolbarContent {
        #if os(iOS)
        if offersStoreMode, !groceries.isEmpty {
            ToolbarItem(placement: .primaryAction) {
                storeModeButton
            }
            ToolbarSpacer(.fixed, placement: .primaryAction)
        }
        #endif
        ToolbarItem(placement: .primaryAction) {
            Button("Add Item", systemImage: "plus") { adding = true }
                .help("Add to Groceries")
        }
        if !groceries.list.recipes.isEmpty {
            // The system's own overflow menu ignores the olive tint, and on the
            // Mac shows this as a bare book icon.
            ToolbarItem(placement: .primaryAction) {
                Menu("More", systemImage: "ellipsis") { removeRecipeMenu }
                    .menuIndicator(.hidden)
                    #if os(iOS)
                    .tint(FondTheme.olive)
                    #endif
            }
        }
        if inSheet {
            ToolbarItem(placement: .cancellationAction) { Button("Done") { dismiss() } }
        }
    }

    #if os(iOS)
    @ViewBuilder
    private var storeModeButton: some View {
        // A toolbar drops a Label's title; this one says what it does.
        let button = Button { storeMode.toggle() } label: {
            HStack(spacing: 6) {
                Image(systemName: "cart").accessibilityHidden(true)
                Text("Store Mode")
            }
        }
        .accessibilityAddTraits(.isToggle)
        .accessibilityValue(storeMode ? "On" : "Off")
        .accessibilityHint("Bigger rows, with Clear at the bottom")
        if storeMode {
            button.buttonStyle(.borderedProminent)
        } else {
            button
        }
    }
    #endif

    @ViewBuilder
    private var overlay: some View {
        if groceries.loaded, groceries.isEmpty, groceries.list.hidden == 0 {
            ContentUnavailableView {
                Label("Nothing to buy", systemImage: "cart")
            } description: {
                Text("Add what you need by name, or choose Add to Groceries on a recipe.")
            } actions: {
                Button("Add Item") { adding = true }
            }
        }
    }

    /// Undo after a delete or clear; in Store Mode, the cart and Clear.
    @ViewBuilder
    private var bottomBar: some View {
        VStack(spacing: 8) {
            if let undo = groceries.undo {
                FloatingNotice(text: undo.message, action: "Undo") {
                    run("That couldn’t be undone.") { try await groceries.undoLast() }
                }
            }
            if inStore, !groceries.list.inCart.isEmpty {
                HStack(spacing: 12) {
                    Label("\(groceries.list.inCart.count) in cart", systemImage: "cart")
                        .monospacedDigit()
                    Spacer(minLength: 8)
                    Button("Clear", action: clear)
                        .buttonStyle(.borderedProminent)
                        .buttonBorderShape(.capsule)
                        .controlSize(.large)
                        .fontWeight(.semibold)
                        .foregroundStyle(Color.onOlive)
                        .disabled(clearing.working)
                        .accessibilityLabel("Clear Cart")
                }
                .padding(.leading, 20)
                .padding(.trailing, 6)
                .padding(.vertical, 6)
                .floatingBar()
                .padding(.horizontal, 12)
                .padding(.bottom, 4)
            }
        }
    }

    // MARK: - Actions

    private func run(_ failure: String, _ work: @escaping () async throws -> Void) {
        Task {
            do { try await work() } catch { problem = failure }
        }
    }

    private func clearDraft() {
        newName = ""
        newQuantity = ""
        newUnit = ""
    }

    private func add() {
        let (name, quantity, unit) = (newName, newQuantity, newUnit)
        clearDraft()
        run("That item couldn’t be added.") {
            if let id = try await groceries.add(name: name, quantity: quantity, unit: unit) {
                selection?.wrappedValue = id
            }
        }
    }

    private func clear() {
        let session = library.currentSession
        Task { await clearing.start(groceries, in: session) }
    }

    private func setChecked(_ line: GroceryLineDto, _ checked: Bool) {
        run("That change couldn’t be saved.") { try await groceries.setChecked(line, checked) }
    }

    private func move(_ line: GroceryLineDto, to aisle: AisleDto) {
        run("That change couldn’t be saved.") { try await groceries.move(line, to: aisle) }
    }

    private func delete(_ line: GroceryLineDto) {
        if let id = selection?.wrappedValue, line.itemIDs.contains(id) { selection?.wrappedValue = nil }
        run("That item couldn’t be deleted.") { try await groceries.delete(line.itemIDs) }
    }

    private func remove(_ recipe: GroceryRecipeDto) {
        run("That recipe’s items couldn’t be removed.") { try await groceries.removeRecipe(recipe.id) }
    }
}

private extension Color {
    /// Text on a filled olive button: white in light mode, black on the lighter
    /// olive of dark mode, as the toolbar's own filled buttons do.
    #if os(iOS)
    static let onOlive = Color(uiColor: .systemBackground)
    #else
    static let onOlive = Color(nsColor: .textBackgroundColor)
    #endif
}

private extension View {
    /// Solid, so list text never shows through the words on it.
    func floatingBar() -> some View {
        #if os(iOS)
        let fill = Color(uiColor: .secondarySystemGroupedBackground)
        #else
        let fill = Color(nsColor: .controlBackgroundColor)
        #endif
        return background { Capsule().fill(fill).shadow(color: .black.opacity(0.16), radius: 12, y: 4) }
    }
}

/// A short message with one action, floating over the content.
struct FloatingNotice: View {
    let text: String
    let action: String
    let perform: () -> Void

    var body: some View {
        HStack(spacing: 12) {
            Text(text).monospacedDigit()
            Spacer(minLength: 8)
            Button(action, action: perform)
                .buttonStyle(.borderless)
                .fontWeight(.semibold)
                .foregroundStyle(FondTheme.olive)
        }
        .padding(.horizontal, 20)
        .padding(.vertical, 12)
        .frame(maxWidth: 420, minHeight: 44)
        .floatingBar()
        .padding(.horizontal, 12)
        .padding(.bottom, 4)
        .accessibilityElement(children: .contain)
        .onAppear { AccessibilityNotification.Announcement(text).post() }
    }
}

/// One line: a ring to check, the name over its recipes, and the quantity.
/// At accessibility sizes the quantity moves under the name.
struct GroceryRow: View {
    let line: GroceryLineDto
    let large: Bool
    let toggle: () -> Void
    @Environment(\.dynamicTypeSize) private var typeSize

    private var quantity: String? { line.quantity.map(KitchenNumerals.typographic) }
    private var recipes: String { line.recipes.map(\.title).joined(separator: " · ") }

    var body: some View {
        HStack(spacing: 12) {
            Button(action: toggle) {
                Image(systemName: line.checked ? "checkmark.circle.fill" : "circle")
                    .font(large ? .title : .title3)
                    .foregroundStyle(line.checked ? FondTheme.olive : Color.secondary)
                    #if os(iOS)
                    // A 44 pt target that doesn't set the row's height.
                    .frame(minWidth: 44, minHeight: 44)
                    .contentShape(Rectangle())
                    .padding(.vertical, -10)
                    .padding(.horizontal, typeSize.isAccessibilitySize ? 0 : -8)
                    #endif
            }
            .buttonStyle(.borderless)
            .help(line.checked ? "Move Back to List" : "Put in Cart")
            VStack(alignment: .leading, spacing: 2) {
                Text(line.name)
                    .font(large ? .title3 : .body)
                    .strikethrough(line.checked, color: .secondary)
                    .foregroundStyle(line.checked ? .secondary : .primary)
                if typeSize.isAccessibilitySize, let quantity { amount(quantity) }
                if !recipes.isEmpty {
                    Text(recipes)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(typeSize.isAccessibilitySize ? nil : 1)
                }
            }
            if !typeSize.isAccessibilitySize, let quantity {
                Spacer(minLength: 8)
                amount(quantity).layoutPriority(1)
            }
        }
        .frame(minHeight: large ? 44 : nil)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(label)
        .accessibilityValue(line.checked ? "In cart" : "To buy")
        .accessibilityAction(named: line.checked ? "Move Back to List" : "Put in Cart", toggle)
    }

    private func amount(_ text: String) -> some View {
        Text(text)
            .font(large ? .body : .subheadline)
            .monospacedDigit()
            .foregroundStyle(.secondary)
            .multilineTextAlignment(typeSize.isAccessibilitySize ? .leading : .trailing)
    }

    private var label: String {
        [line.name, quantity.map(KitchenNumerals.spoken),
         line.recipes.isEmpty ? nil : "for \(line.recipes.map(\.title).joined(separator: ", "))"]
            .compactMap { $0 }.joined(separator: ", ")
    }
}

/// Editing one line: in the cart or not, its aisle, and each amount on it.
/// Every recipe keeps its own amount; choosing one edits its name, quantity,
/// and unit together.
struct GroceryLineEditor: View {
    @ObservedObject var groceries: GroceryModel
    /// Any item of the line.
    let itemID: String?
    @Environment(\.dismiss) private var dismiss
    @State private var editing: GroceryItemDto?
    @State private var newName = ""
    @State private var newQuantity = ""
    @State private var newUnit = ""
    @State private var problem: String?

    private var line: GroceryLineDto? { itemID.flatMap(groceries.line(containing:)) }

    var body: some View {
        if let line {
            form(line)
                .navigationTitle(line.name)
                #if os(iOS)
                .navigationSubtitle(status(line))
                #endif
                .alert("Edit Item", isPresented: Binding(
                    get: { editing != nil }, set: { if !$0 { editing = nil } }), presenting: editing
                ) { item in
                    TextField("Name", text: $newName)
                    TextField("Quantity (optional)", text: $newQuantity)
                    TextField("Unit (optional)", text: $newUnit)
                    Button("Save") { save(item) }
                        .disabled(newName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                    if line.items.count > 1 {
                        Button("Remove", role: .destructive) { run { try await groceries.delete([item.id]) } }
                    }
                    Button("Cancel", role: .cancel) {}
                } message: { item in
                    Text(owner(item))
                }
                .alert("Groceries", isPresented: Binding(get: { problem != nil }, set: { if !$0 { problem = nil } })) {
                    Button("OK", role: .cancel) {}
                } message: {
                    Text(problem ?? "")
                }
        } else {
            ContentUnavailableView(
                "Choose an item", systemImage: "cart",
                description: Text("Its aisle and amounts appear here."))
        }
    }

    private func form(_ line: GroceryLineDto) -> some View {
        Form {
            Section {
                Toggle("In Cart", isOn: Binding(get: { line.checked }, set: { value in
                    run { try await groceries.setChecked(line, value) }
                }))
                Picker("Aisle", selection: Binding(get: { line.aisle }, set: { aisle in
                    run { try await groceries.move(line, to: aisle) }
                })) {
                    ForEach(groceryAisles(), id: \.self) { Text($0.title).tag($0) }
                }
            } header: {
                #if os(macOS)
                // The Mac's detail column has no title bar of its own.
                VStack(alignment: .leading, spacing: 2) {
                    Text(line.name).font(.title2.bold()).foregroundStyle(.primary)
                    Text(status(line))
                        .font(.body).foregroundStyle(.secondary).monospacedDigit()
                }
                .textCase(nil)
                .padding(.bottom, 6)
                .accessibilityElement(children: .combine)
                .accessibilityAddTraits(.isHeader)
                #endif
            }
            Section {
                ForEach(line.items) { amountRow($0) }
            } footer: {
                #if os(macOS)
                Text(line.items.count == 1 ? "Click it to change the name or amount."
                     : "Each keeps its own amount. Click one to change it.")
                #else
                Text(line.items.count == 1 ? "Tap it to change the name or amount."
                     : "Each keeps its own amount. Tap one to change it.")
                #endif
            }
            Section {
                Button("Delete \(line.name)", role: .destructive) {
                    run {
                        try await groceries.delete(line.itemIDs)
                        dismiss()
                    }
                }
                #if os(macOS)
                // The olive tint otherwise wins over the destructive role.
                .tint(.red)
                #endif
            }
        }
        .formStyle(.grouped)
    }

    private func amountRow(_ item: GroceryItemDto) -> some View {
        let amount = [item.qty, item.unit].compactMap { $0?.isEmpty == false ? $0 : nil }.joined(separator: " ")
        return Button {
            newName = item.name
            newQuantity = item.qty ?? ""
            newUnit = item.unit ?? ""
            editing = item
        } label: {
            LabeledContent(owner(item)) {
                Text(amount.isEmpty ? "No amount" : KitchenNumerals.typographic(amount)).monospacedDigit()
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("\(owner(item)), \(amount.isEmpty ? "no amount" : KitchenNumerals.spoken(amount))")
        .accessibilityHint("Edits the name and amount")
    }

    private func owner(_ item: GroceryItemDto) -> String { item.recipe?.title ?? "Added by you" }

    private func status(_ line: GroceryLineDto) -> String {
        [line.checked ? "In cart" : "To buy", line.quantity.map(KitchenNumerals.typographic)]
            .compactMap { $0 }.joined(separator: " · ")
    }

    private func save(_ item: GroceryItemDto) {
        let name = newName == item.name ? nil : newName
        let (quantity, unit) = (edit(newQuantity, item.qty), edit(newUnit, item.unit))
        guard name != nil || quantity != .keep || unit != .keep else { return }
        run { try await groceries.edit(item.id, name: name, quantity: quantity, unit: unit) }
    }

    private func edit(_ typed: String, _ stored: String?) -> FieldEditDto {
        if typed == (stored ?? "") { return .keep }
        return typed.isEmpty ? .clear : .set(text: typed)
    }

    private func run(_ work: @escaping () async throws -> Void) {
        Task {
            do { try await work() } catch { problem = "That change couldn’t be saved." }
        }
    }
}

// MARK: - Restock after shopping

/// Clear found checked items that are out in the pantry (D4-A). Nothing is
/// selected; the pantry changes only for what the owner selects. Dismissing
/// clears without restocking.
struct RestockSheet: View {
    @ObservedObject var flow: GroceryClearFlow

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            VStack(alignment: .leading, spacing: 4) {
                Text("Back in stock?")
                    .font(.title2.bold())
                    .accessibilityAddTraits(.isHeader)
                Text(flow.refreshed
                     ? "Your pantry changed, so check these again. Nothing was cleared yet."
                     : "These are out in your pantry. Select what you bought.")
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .padding(.bottom, 8)
            ScrollView {
                VStack(spacing: 0) {
                    ForEach(flow.candidates, id: \.pantryId) { item in
                        SelectableRow(selected: flow.selected.contains(item.pantryId)) {
                            flow.toggle(item.pantryId)
                        } content: {
                            Text(item.name)
                        }
                        Divider()
                    }
                }
            }
            .scrollBounceBehavior(.basedOnSize)
            Button {
                Task { await flow.confirm() }
            } label: {
                Text(flow.selected.isEmpty ? "Clear" : "Clear and Restock \(flow.selected.count)")
                    .monospacedDigit()
                    .fontWeight(.semibold)
                    .foregroundStyle(Color.onOlive)
                    #if os(iOS)
                    .frame(maxWidth: .infinity)
                    #endif
            }
            .buttonStyle(.borderedProminent)
            .controlSize(.large)
            .keyboardShortcut(.defaultAction)
            .disabled(flow.working)
            #if os(macOS)
            .frame(maxWidth: .infinity, alignment: .trailing)
            #endif
            .padding(.top, 16)
        }
        .padding(20)
        .tint(FondTheme.olive)
        #if os(macOS)
        .frame(width: 400)
        .frame(minHeight: 220, maxHeight: 520)
        #else
        .padding(.top, 8)
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
        // Solid: over the list, glass leaves both hard to read.
        .presentationBackground(Color(uiColor: .systemBackground))
        #endif
    }
}

/// A row with a selection ring. The whole row toggles.
private struct SelectableRow<Content: View>: View {
    let selected: Bool
    let toggle: () -> Void
    @ViewBuilder let content: Content

    var body: some View {
        Button(action: toggle) {
            HStack(spacing: 12) {
                Image(systemName: selected ? "checkmark.circle.fill" : "circle")
                    .font(.title3)
                    .foregroundStyle(selected ? FondTheme.olive : Color.secondary)
                    .accessibilityHidden(true)
                content.frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(.vertical, 6)
            #if os(iOS)
            .frame(minHeight: 44)
            #endif
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

// MARK: - Add from a recipe

/// What to review: the recipe as its card shows it now.
struct GroceryReviewRequest: Identifiable {
    let id = UUID()
    let recipeID: String
    let revision: String
    let title: String
    /// "4 servings", "×2", or nothing.
    let amount: String?
    let scale: ScaleFactorDto?
    let rules: Bool
}

/// The review before a recipe joins the list (D3-A): To Buy is selected; what
/// the pantry has and what's optional are listed below, unselected.
struct GroceryReviewSheet: View {
    let request: GroceryReviewRequest
    let added: (Int) -> Void
    @StateObject private var review: GroceryReviewModel
    @Environment(\.dismiss) private var dismiss

    init(library: LibraryModel, request: GroceryReviewRequest, added: @escaping (Int) -> Void) {
        self.request = request
        self.added = added
        _review = StateObject(wrappedValue: GroceryReviewModel(
            library: library, recipeID: request.recipeID, revision: request.revision,
            scale: request.scale, rules: request.rules))
    }

    var body: some View {
        NavigationStack {
            content
                .navigationTitle("Add to Groceries")
                #if os(iOS)
                .navigationBarTitleDisplayMode(.inline)
                #endif
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                    ToolbarItem(placement: .confirmationAction) {
                        Button(review.selected.isEmpty ? "Add" : "Add \(review.selected.count)") { add() }
                            #if os(iOS)
                            .buttonStyle(.borderedProminent)
                            #endif
                            .disabled(review.phase != .ready || review.selected.isEmpty || review.adding)
                            .accessibilityLabel("Add \(review.selected.count) to Groceries")
                    }
                }
        }
        .tint(FondTheme.olive)
        #if os(macOS)
        .frame(width: 460)
        .frame(minHeight: 420, idealHeight: 560)
        #endif
        .task { await review.load() }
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
            List {
                Section {
                    VStack(alignment: .leading, spacing: 4) {
                        Text([request.title, request.amount].compactMap { $0 }.joined(separator: " · "))
                        if review.refreshed {
                            Text("This recipe changed, so these are its current ingredients.")
                        }
                        if review.toBuy.isEmpty, !review.inPantry.isEmpty {
                            Text("Your pantry has everything. Select anything you’re low on.")
                        }
                    }
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .listRowSeparator(.hidden)
                }
                section("To Buy", review.toBuy)
                section("In Your Pantry", review.inPantry)
                section("Optional", review.optional)
            }
            .listStyle(.plain)
        }
    }

    @ViewBuilder
    private func section(_ title: String, _ rows: [GroceryReviewModel.Row]) -> some View {
        if !rows.isEmpty {
            Section("\(title) · \(rows.count)") {
                ForEach(rows) { row in
                    SelectableRow(selected: review.selected.contains(row.id)) {
                        review.toggle(row.id)
                    } content: {
                        GroceryReviewRow(row: row.value)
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

private struct GroceryReviewRow: View {
    let row: GroceryReviewRowDto
    @Environment(\.dynamicTypeSize) private var typeSize

    private var quantity: String {
        [row.qty.map(KitchenNumerals.typographic), row.unit]
            .compactMap { $0?.isEmpty == false ? $0 : nil }.joined(separator: " ")
    }

    /// The pantry's own name when it reads differently, and whether the list
    /// has it.
    private var note: String {
        let pantry = row.matchedName.flatMap { name in
            CoverageRows.differentName(IngredientCoverageDto(
                name: row.name, optional: row.optional, matchedId: nil, matchedName: name))
        }
        return [pantry.map { "as \($0)" }, row.optional && row.matchedName != nil ? "In your pantry" : nil,
                row.onList ? "Already on your list" : nil]
            .compactMap { $0 }.joined(separator: " · ")
    }

    var body: some View {
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 2) {
                Text(row.name)
                if typeSize.isAccessibilitySize, !quantity.isEmpty { amount }
                if !note.isEmpty {
                    Text(note).font(.caption).foregroundStyle(.secondary)
                }
            }
            if !typeSize.isAccessibilitySize {
                Spacer(minLength: 8)
                amount.layoutPriority(1)
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(
            [row.name, quantity.isEmpty ? nil : KitchenNumerals.spoken(quantity), note.isEmpty ? nil : note]
                .compactMap { $0 }.joined(separator: ", "))
    }

    private var amount: some View {
        Text(quantity).monospacedDigit().foregroundStyle(.secondary)
    }
}

extension EnvironmentValues {
    /// Set to how many ingredients just joined the grocery list.
    @Entry var groceriesAdded: Binding<Int?> = .constant(nil)
}
