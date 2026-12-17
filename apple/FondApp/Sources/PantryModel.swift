import Foundation
import FondKit

/// The household pantry (#189, R-11): presence-first items, out of stock
/// first (the "Need first" design). Owned by `LibraryModel`, so every call
/// runs in the library's session: off the main thread, admitted under its
/// lock, and dropped on relock.
@MainActor
final class PantryModel: ObservableObject {
    /// Live items, sorted by name.
    @Published private(set) var items: [PantryItemDto] = []
    /// Deleted items, newest first.
    @Published private(set) var deleted: [PantryItemDto] = []
    @Published private(set) var loaded = false
    /// Advances when a pantry write commits in the live session, when a
    /// reload lands, and on relock, so a recipe's coverage refreshes.
    @Published private(set) var changeToken = 0

    private unowned let library: LibraryModel
    private var request = 0

    init(library: LibraryModel) {
        self.library = library
    }

    var out: [PantryItemDto] { items.filter { !$0.present } }
    var inStock: [PantryItemDto] { items.filter(\.present) }

    func item(_ id: String) -> PantryItemDto? {
        items.first { $0.id == id } ?? deleted.first { $0.id == id }
    }

    /// Relock: forget every item.
    func lockDown() {
        request += 1
        items = []
        deleted = []
        loaded = false
        changeToken += 1
    }

    func reload() {
        request += 1
        let current = request
        Task { [weak self] in
            guard let self else { return }
            let all = try? await library.perform { vault, _ in try vault.pantryItems(includeDeleted: true) }
            guard let all, current == request else { return }
            items = all.filter { !$0.deleted }
            deleted = all.filter(\.deleted).sorted { $0.updated > $1.updated }
            loaded = true
            changeToken += 1
        }
    }

    /// Add `name` in stock. `nil` when the library locked first.
    @discardableResult
    func add(_ name: String) async throws -> PantryAddDto? {
        try await change { try $0.pantryAdd(name: name) }
    }

    func setPresent(_ id: String, _ present: Bool) async throws {
        try await change { try $0.pantrySetPresent(id: id, present: present) }
    }

    func edit(_ id: String, _ edit: PantryEditDto) async throws {
        try await change { try $0.pantryEdit(id: id, edit: edit) }
    }

    func delete(_ id: String) async throws {
        try await change { try $0.pantryDelete(id: id) }
    }

    func restore(_ id: String) async throws {
        try await change { try $0.pantryRestore(id: id) }
    }

    func rename(_ id: String, to name: String) async throws -> PantryRenameDto? {
        try await change { try $0.pantryRename(id: id, newName: name) }
    }

    /// The reviewed post-cook update, in the session the offer was built in
    /// (never another vault). `nil` when that session ended.
    func applyUpdate(_ changes: [PantryChangeDto], in session: LibrarySession) async throws -> PantryUpdateDto? {
        try await change(in: session) { try $0.pantryApplyUpdate(changes: changes) }
    }

    /// One pantry write in the current session (or `session`), then the list
    /// reloads. The change is signalled as soon as it commits, even if the
    /// reload fails.
    private func change<T>(
        in requested: LibrarySession? = nil, _ work: @escaping @Sendable (FondVault) throws -> T
    ) async throws -> T? {
        guard let session = requested ?? library.currentSession, library.isLive(session) else { return nil }
        let value = try await library.perform(in: session) { vault, session in
            try session.admit { try work(vault) }
        }
        let result = value ?? nil
        if library.isLive(session) {
            if result != nil { changeToken += 1 }
            reload()
        }
        return result
    }
}

extension PantryItemDto {
    /// The use-by date for display ("Dec 20", or "Mar 2027" outside this
    /// year); `nil` without one.
    var useByText: String? {
        guard let date = useByDate else { return nil }
        let thisYear = Calendar.current.isDate(date, equalTo: .now, toGranularity: .year)
        return date.formatted(thisYear ? .dateTime.month(.abbreviated).day() : .dateTime.month(.abbreviated).year())
    }

    /// `expiry` (`YYYY-MM-DD`) at noon local time, so no time zone moves the day.
    var useByDate: Date? {
        guard let expiry else { return nil }
        let parts = expiry.split(separator: "-").compactMap { Int($0) }
        guard parts.count == 3 else { return nil }
        return Calendar.current.date(from: DateComponents(year: parts[0], month: parts[1], day: parts[2], hour: 12))
    }
}

/// `YYYY-MM-DD` for a calendar day.
func pantryDateText(_ date: Date) -> String {
    let c = Calendar.current.dateComponents([.year, .month, .day], from: date)
    return String(format: "%04d-%02d-%02d", c.year ?? 0, c.month ?? 0, c.day ?? 0)
}
