import SwiftUI
import FondKit

/// The pantry (#189, R-11): what you're out of first, ready to shop, then what
/// you have. Presence-first (ADR-009): an item is in stock or out; quantity,
/// unit, par, and use-by are optional. No checkmarks: those mean "done" and
/// belong to grocery lists.
///
/// At regular width the list is the content column and the selected item is
/// edited in the detail column; at compact width rows push the editor.
struct PantryList: View {
    @ObservedObject var pantry: PantryModel
    /// The selected item at regular width; `nil` at compact width.
    var selection: Binding<String?>?
    @State private var query = ""
    @State private var adding = false
    @State private var newName = ""
    @State private var renaming: PantryItemDto?
    @State private var showingDeleted = false
    @State private var problem: String?

    private func matches(_ item: PantryItemDto) -> Bool {
        query.isEmpty || item.name.localizedStandardContains(query.trimmingCharacters(in: .whitespaces))
    }

    /// Under the title on iPhone, where the bottom of the screen is the tab bar.
    private var searchPlacement: SearchFieldPlacement {
        #if os(iOS)
        selection == nil ? .navigationBarDrawer(displayMode: .always) : .automatic
        #else
        .automatic
        #endif
    }

    private var out: [PantryItemDto] { pantry.out.filter(matches) }
    private var inStock: [PantryItemDto] { pantry.inStock.filter(matches) }

    var body: some View {
        list
            .navigationTitle("Pantry")
            .navigationSubtitle(pantry.items.isEmpty ? "" : "\(pantry.inStock.count) in stock · \(pantry.out.count) out")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.large)
            #endif
            .searchable(text: $query, placement: searchPlacement, prompt: "Search pantry")
            .toolbar {
                ToolbarItem(placement: .primaryAction) {
                    Button("Add Item", systemImage: "plus") { adding = true }
                        .help("Add to Pantry")
                }
            }
            .overlay { overlay }
            .alert("Add to Pantry", isPresented: $adding) {
                TextField("Name", text: $newName)
                Button("Add") { add() }
                    .disabled(newName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                Button("Cancel", role: .cancel) { newName = "" }
            } message: {
                Text("It’s added in stock. A name you deleted comes back without its details.")
            }
            .pantryRename(item: $renaming, pantry: pantry, problem: $problem) { id in selection?.wrappedValue = id }
            .alert("Pantry", isPresented: Binding(get: { problem != nil }, set: { if !$0 { problem = nil } })) {
                Button("OK", role: .cancel) {}
            } message: {
                Text(problem ?? "")
            }
            .sheet(isPresented: $showingDeleted) {
                NavigationStack { PantryDeletedList(pantry: pantry, inSheet: true) }
                    .tint(FondTheme.olive)
                    #if os(macOS)
                    .frame(minWidth: 420, minHeight: 400)
                    #endif
            }
            .onAppear { if !pantry.loaded { pantry.reload() } }
    }

    @ViewBuilder
    private var list: some View {
        if let selection {
            List(selection: selection) { sections }
                .listStyle(.plain)
        } else {
            List { sections }
                .listStyle(.plain)
        }
    }

    @ViewBuilder
    private var sections: some View {
        if !out.isEmpty {
            Section("Out · \(out.count)") {
                ForEach(out) { row($0) }
            }
        }
        if !inStock.isEmpty {
            Section("In Stock · \(inStock.count)") {
                ForEach(inStock) { row($0) }
            }
        }
        if !pantry.deleted.isEmpty, query.isEmpty {
            Section {
                Button { showingDeleted = true } label: {
                    Label("Recently Deleted", systemImage: "trash")
                        .badge(pantry.deleted.count)
                }
                .foregroundStyle(FondTheme.olive)
                #if os(macOS)
                .buttonStyle(.plain)
                #endif
            }
        }
    }

    @ViewBuilder
    private func row(_ item: PantryItemDto) -> some View {
        Group {
            if selection == nil {
                NavigationLink { PantryItemEditor(pantry: pantry, id: item.id) } label: {
                    PantryRow(item: item, restock: { setPresent(item, true) }, markOut: { setPresent(item, false) })
                }
            } else {
                PantryRow(item: item, restock: { setPresent(item, true) }, markOut: { setPresent(item, false) })
                    .tag(item.id)
            }
        }
        .swipeActions(edge: .trailing, allowsFullSwipe: false) {
            Button("Delete", systemImage: "trash", role: .destructive) { delete(item) }
            if item.present {
                Button("Mark Out", systemImage: "minus.circle") { setPresent(item, false) }
                    .tint(.gray)
            }
        }
        .swipeActions(edge: .leading) {
            if !item.present {
                Button("Back in Stock", systemImage: "arrow.uturn.backward") { setPresent(item, true) }
                    .tint(FondTheme.olive)
            }
        }
        .contextMenu {
            if item.present {
                Button("Mark Out", systemImage: "minus.circle") { setPresent(item, false) }
            } else {
                Button("Back in Stock", systemImage: "arrow.uturn.backward") { setPresent(item, true) }
            }
            Button("Rename…", systemImage: "pencil") { renaming = item }
            Divider()
            Button("Delete", systemImage: "trash", role: .destructive) { delete(item) }
        }
    }

    @ViewBuilder
    private var overlay: some View {
        if pantry.loaded, pantry.items.isEmpty {
            ContentUnavailableView {
                Label("Nothing in the pantry yet", systemImage: "cabinet")
            } description: {
                Text("Add what’s in your kitchen by name. Quantities are optional.")
            } actions: {
                Button("Add Item") { adding = true }
            }
        } else if !query.isEmpty, out.isEmpty, inStock.isEmpty {
            ContentUnavailableView.search(text: query)
        }
    }

    private func add() {
        let name = newName
        newName = ""
        Task {
            do {
                if let added = try await pantry.add(name) { selection?.wrappedValue = added.id }
            } catch {
                problem = "That name couldn’t be added."
            }
        }
    }

    private func setPresent(_ item: PantryItemDto, _ present: Bool) {
        Task {
            do { try await pantry.setPresent(item.id, present) } catch { problem = "That change couldn’t be saved." }
        }
    }

    private func delete(_ item: PantryItemDto) {
        if selection?.wrappedValue == item.id { selection?.wrappedValue = nil }
        Task {
            do { try await pantry.delete(item.id) } catch { problem = "That item couldn’t be deleted." }
        }
    }
}

/// One pantry row. Out: the name, the par as "need …", and Back in Stock.
/// In stock: the name, its quantity in kitchen numerals, and its use-by date.
/// At accessibility sizes any details move under the name.
struct PantryRow: View {
    let item: PantryItemDto
    let restock: () -> Void
    let markOut: () -> Void
    @Environment(\.dynamicTypeSize) private var typeSize

    private var quantity: String? {
        let text = [item.qty, item.unit].compactMap { $0 }.joined(separator: " ")
        return text.isEmpty ? nil : KitchenNumerals.typographic(text)
    }

    private var hasDetails: Bool {
        item.present ? quantity != nil || item.useByText != nil : item.par != nil
    }

    var body: some View {
        Group {
            if typeSize.isAccessibilitySize, hasDetails {
                VStack(alignment: .leading, spacing: 4) {
                    Text(item.name)
                    HStack(alignment: .firstTextBaseline, spacing: 12) {
                        details
                        Spacer(minLength: 0)
                        if !item.present { restockButton }
                    }
                }
            } else {
                HStack(alignment: .firstTextBaseline, spacing: 12) {
                    Text(item.name)
                        .lineLimit(2)
                    Spacer(minLength: 8)
                    details
                    if !item.present { restockButton }
                }
            }
        }
        .monospacedDigit()
        .accessibilityElement(children: .combine)
        .accessibilityValue(item.present ? "In stock" : "Out of stock")
        .accessibilityActions {
            if item.present {
                Button("Mark Out", action: markOut)
            } else {
                Button("Back in Stock", action: restock)
            }
        }
    }

    @ViewBuilder
    private var details: some View {
        if item.present {
            if let quantity {
                Text(quantity).foregroundStyle(.secondary)
            }
            if let useBy = item.useByText {
                HStack(spacing: 3) {
                    Image(systemName: "calendar").imageScale(.small)
                    Text(useBy)
                }
                .font(.subheadline)
                .foregroundStyle(.secondary)
                .accessibilityElement(children: .ignore)
                .accessibilityLabel("Use by \(useBy)")
            }
        } else if let par = item.par {
            Text("need \(KitchenNumerals.typographic(par))").foregroundStyle(.secondary)
        }
    }

    private var restockButton: some View {
        Button(action: restock) {
            Image(systemName: "arrow.uturn.backward.circle")
                .imageScale(.large)
                #if os(iOS)
                // A 44 pt target that doesn't make Out rows taller than In Stock rows.
                .frame(minWidth: 44, minHeight: 44)
                .contentShape(Rectangle())
                .padding(.vertical, -10)
                #endif
        }
        .buttonStyle(.borderless)
        .foregroundStyle(FondTheme.olive)
        .help("Back in Stock")
        .accessibilityLabel("Back in Stock")
    }
}

/// Editing one item: stock, details, rename, and delete. Text fields save
/// when they lose focus or on Return; the switch and the date save at once.
struct PantryItemEditor: View {
    @ObservedObject var pantry: PantryModel
    let id: String
    @Environment(\.dismiss) private var dismiss
    @FocusState private var focus: Field?
    @State private var qty = ""
    @State private var unit = ""
    @State private var par = ""
    @State private var renaming: PantryItemDto?
    @State private var problem: String?

    enum Field: Hashable { case qty, unit, par }

    private var item: PantryItemDto? { pantry.item(id).flatMap { $0.deleted ? nil : $0 } }

    var body: some View {
        if let item {
            form(item)
                .navigationTitle(item.name)
                .onAppear { load(item) }
                .onChange(of: item) { _, new in load(new) }
                .onChange(of: focus) { old, _ in if let old { save(old) } }
                .onDisappear { if let focus { save(focus) } }
                .pantryRename(item: $renaming, pantry: pantry, problem: $problem) { _ in }
                .alert("Pantry", isPresented: Binding(get: { problem != nil }, set: { if !$0 { problem = nil } })) {
                    Button("OK", role: .cancel) {}
                } message: {
                    Text(problem ?? "")
                }
        } else {
            ContentUnavailableView(
                "Choose an item", systemImage: "cabinet",
                description: Text("Its stock, quantity, par level, and use-by date appear here."))
        }
    }

    private func form(_ item: PantryItemDto) -> some View {
        Form {
            Section {
                Toggle("In Stock", isOn: Binding(get: { item.present }, set: { value in
                    Task {
                        do { try await pantry.setPresent(id, value) } catch { problem = "That change couldn’t be saved." }
                    }
                }))
            } header: {
                #if os(macOS)
                // The Mac's detail column has no title bar of its own: name the item.
                VStack(alignment: .leading, spacing: 2) {
                    Text(item.name).font(.title2.bold()).foregroundStyle(.primary)
                    Text(item.present ? "In stock" : "Out of stock").font(.body).foregroundStyle(.secondary)
                }
                .textCase(nil)
                .padding(.bottom, 6)
                .accessibilityElement(children: .combine)
                .accessibilityAddTraits(.isHeader)
                #endif
            }
            Section {
                field("Quantity", $qty, .qty)
                field("Unit", $unit, .unit)
                field("Par Level", $par, .par)
                if let date = item.useByDate {
                    DatePicker("Use By", selection: Binding(get: { date }, set: { saveExpiry($0) }),
                               displayedComponents: .date)
                    Button("Remove Use-By Date") { saveExpiry(nil) }
                } else {
                    Button("Add Use-By Date") {
                        saveExpiry(Calendar.current.date(byAdding: .day, value: 7, to: .now))
                    }
                }
            } footer: {
                Text("Quantity, unit, and par are kept exactly as you type them.")
            }
            Section {
                Button("Rename…") { renaming = item }
                Button("Delete Item", role: .destructive) { delete() }
                    #if os(macOS)
                    // The olive tint otherwise wins over the destructive role.
                    .tint(.red)
                    #endif
            }
        }
        .formStyle(.grouped)
    }

    @ViewBuilder
    private func field(_ label: String, _ text: Binding<String>, _ which: Field) -> some View {
        #if os(iOS)
        LabeledContent(label) {
            TextField(label, text: text, prompt: Text("None"))
                .multilineTextAlignment(.trailing)
                .focused($focus, equals: which)
                .onSubmit { save(which) }
        }
        #else
        TextField(label, text: text, prompt: Text("None"))
            .focused($focus, equals: which)
            .onSubmit { save(which) }
        #endif
    }

    private func load(_ item: PantryItemDto) {
        if focus != .qty { qty = item.qty ?? "" }
        if focus != .unit { unit = item.unit ?? "" }
        if focus != .par { par = item.par ?? "" }
    }

    /// Save one text field when it differs from what's stored.
    private func save(_ which: Field) {
        guard let item else { return }
        let (typed, stored): (String, String?) = switch which {
        case .qty: (qty, item.qty)
        case .unit: (unit, item.unit)
        case .par: (par, item.par)
        }
        guard typed != (stored ?? "") else { return }
        let change: FieldEditDto = typed.isEmpty ? .clear : .set(text: typed)
        let edit = PantryEditDto(
            name: nil,
            qty: which == .qty ? change : .keep,
            unit: which == .unit ? change : .keep,
            par: which == .par ? change : .keep,
            expiry: .keep)
        Task {
            do { try await pantry.edit(id, edit) } catch { problem = "That change couldn’t be saved." }
        }
    }

    private func saveExpiry(_ date: Date?) {
        let change: FieldEditDto = date.map { .set(text: pantryDateText($0)) } ?? .clear
        let edit = PantryEditDto(name: nil, qty: .keep, unit: .keep, par: .keep, expiry: change)
        Task {
            do { try await pantry.edit(id, edit) } catch { problem = "That date couldn’t be saved." }
        }
    }

    private func delete() {
        Task {
            do {
                try await pantry.delete(id)
                dismiss()
            } catch {
                problem = "That item couldn’t be deleted."
            }
        }
    }
}

/// Deleted pantry items, newest first, with Restore.
struct PantryDeletedList: View {
    @ObservedObject var pantry: PantryModel
    var inSheet = false
    @Environment(\.dismiss) private var dismiss
    @State private var problem: String?

    var body: some View {
        List {
            ForEach(pantry.deleted) { item in
                HStack {
                    Text(item.name)
                    Spacer()
                    #if os(macOS)
                    Button("Restore") { restore(item) }
                    #endif
                }
                .swipeActions(edge: .trailing, allowsFullSwipe: false) {
                    Button("Restore", systemImage: "arrow.uturn.backward") { restore(item) }
                        .tint(FondTheme.olive)
                }
                .contextMenu {
                    Button("Restore", systemImage: "arrow.uturn.backward") { restore(item) }
                }
            }
        }
        .overlay {
            if pantry.deleted.isEmpty {
                ContentUnavailableView(
                    "No deleted items", systemImage: "trash",
                    description: Text("Pantry items you delete wait here so you can restore them."))
            }
        }
        .safeAreaInset(edge: .bottom) {
            Text(problem ?? "Restoring an item brings back its stock state and details.")
                .font(.footnote)
                .foregroundStyle(.secondary)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal)
                .padding(.vertical, 10)
                .background(.bar)
        }
        .navigationTitle("Recently Deleted")
        .toolbar {
            if inSheet {
                ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
            }
        }
    }

    private func restore(_ item: PantryItemDto) {
        Task {
            do { try await pantry.restore(item.id) } catch { problem = "That item couldn’t be restored." }
        }
    }
}

private extension View {
    /// The Rename alert: a live item already under the new name refuses it.
    func pantryRename(
        item: Binding<PantryItemDto?>, pantry: PantryModel, problem: Binding<String?>,
        renamed: @escaping (String) -> Void
    ) -> some View {
        modifier(PantryRenameAlert(item: item, pantry: pantry, problem: problem, renamed: renamed))
    }
}

private struct PantryRenameAlert: ViewModifier {
    @Binding var item: PantryItemDto?
    let pantry: PantryModel
    @Binding var problem: String?
    let renamed: (String) -> Void
    @State private var text = ""

    func body(content: Content) -> some View {
        content
            .alert("Rename", isPresented: Binding(get: { item != nil }, set: { if !$0 { item = nil } }),
                   presenting: item) { item in
                TextField("Name", text: $text)
                Button("Rename") { rename(item) }
                    .disabled(text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                Button("Cancel", role: .cancel) {}
            } message: { _ in
                Text("Its stock and details move to the new name.")
            }
            .onChange(of: item?.id) { _, _ in text = item?.name ?? "" }
    }

    private func rename(_ item: PantryItemDto) {
        let name = text
        Task {
            do {
                switch try await pantry.rename(item.id, to: name) {
                case .renamed(let id): renamed(id)
                case .targetExists: problem = "“\(name)” is already in your pantry. Delete one first."
                case nil: break
                }
            } catch {
                problem = "That item couldn’t be renamed."
            }
        }
    }
}
