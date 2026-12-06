import SwiftUI
import FondKit

// Notes, rating, and cook history on the recipe card (#183, R-07). Flat rows
// on the card's background, olive only, system text styles (DESIGN.md
// "Notes and cooks").

// MARK: - Rating

/// Five stars under the meta line. Tapping the current score clears it.
/// VoiceOver sees one adjustable "Rating" element with a Clear action.
struct StarRating: View {
    let rating: UInt8?
    let onChange: (UInt8?) -> Void
    @Environment(\.dynamicTypeSize) private var typeSize

    #if os(iOS)
    private let target: CGFloat = 44
    #else
    private let target: CGFloat = 28
    #endif

    var body: some View {
        HStack(spacing: 0) {
            ForEach(1...5, id: \.self) { star in
                Button {
                    let value = UInt8(star)
                    onChange(rating == value ? nil : value)
                } label: {
                    Image(systemName: star <= Int(rating ?? 0) ? "star.fill" : "star")
                        .font(.title3)
                        .foregroundStyle(star <= Int(rating ?? 0) ? AnyShapeStyle(FondTheme.olive) : AnyShapeStyle(.tertiary))
                        .frame(minWidth: target, minHeight: target)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .help(rating == UInt8(star) ? "Clear rating" : "Rate \(star) of 5")
            }
        }
        // The first star sits on the text's leading edge (at accessibility
        // sizes the star fills its target).
        .padding(.leading, typeSize.isAccessibilitySize ? 0 : -(target - 20) / 2)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Rating")
        .accessibilityValue(rating.map { "\($0) of 5 stars" } ?? "Not rated")
        .accessibilityAdjustableAction { direction in
            let current = Int(rating ?? 0)
            switch direction {
            case .increment: if current < 5 { onChange(UInt8(current + 1)) }
            case .decrement: onChange(current <= 1 ? nil : UInt8(current - 1))
            @unknown default: break
            }
        }
        .accessibilityAction(named: "Clear Rating") { onChange(nil) }
    }
}

// MARK: - Notes and cooks

/// What the owner deleted last, for Undo. Only the ID: no text is kept.
struct JournalUndo: Equatable {
    enum Kind { case note, cook }
    let kind: Kind
    let id: String
}

/// The owner's notes and cook history, after the method.
struct JournalSection: View {
    let recipeID: String
    let journal: RecipeJournalDto
    @EnvironmentObject private var library: LibraryModel
    @Environment(\.dynamicTypeSize) private var typeSize
    @State private var editingNote: NoteDraft?
    @State private var editingCook: CookDraft?
    @State private var undo: JournalUndo?
    @State private var failure: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 32) {
            if let undo { undoBar(undo) }
            notes
            cooks
            if let failure {
                Label(failure, systemImage: "exclamationmark.triangle")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            }
        }
        .sheet(item: $editingNote) { draft in
            // Bound to the unlock it was opened in.
            let session = library.currentSession
            NoteEditorSheet(draft: draft) { text in
                await save(in: session) {
                    if let id = draft.noteID {
                        _ = try $0.editNote(id: id, body: text)
                    } else {
                        _ = try $0.addNote(recipe: recipeID, body: text)
                    }
                }
            }
        }
        .sheet(item: $editingCook) { draft in
            let session = library.currentSession
            CookLogSheet(draft: draft) { result in
                await save(in: session) {
                    if let id = draft.logID {
                        _ = try $0.editCookLog(id: id, finished: result.finished, notes: result.noteChange)
                    } else {
                        _ = try $0.logCook(
                            id: draft.newID, recipe: recipeID,
                            input: CookLogInputDto(
                                started: result.finished ?? 0, finished: result.finished ?? 0,
                                stepsDone: nil, stepsTotal: nil, notes: result.note))
                    }
                }
            }
        }
        .task(id: undo) {
            guard undo != nil else { return }
            try? await Task.sleep(for: .seconds(8))
            if !Task.isCancelled { undo = nil }
        }
    }

    // MARK: Notes

    private var notes: some View {
        VStack(alignment: .leading, spacing: 0) {
            head("Notes", action: "Add Note") { editingNote = NoteDraft(noteID: nil, text: "") }
            if journal.notes.isEmpty {
                Text("No notes yet.")
                    .foregroundStyle(.secondary)
                    .padding(.vertical, 9)
            }
            ForEach(Array(journal.notes.enumerated()), id: \.element.id) { offset, note in
                if offset > 0 { Divider() }
                VStack(alignment: .leading, spacing: 4) {
                    Text(note.body)
                        .fixedSize(horizontal: false, vertical: true)
                        .textSelection(.enabled)
                    Text(JournalFormat.noteDate(note))
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
                .padding(.vertical, 9)
                .frame(maxWidth: 620, alignment: .leading)
                .contentShape(Rectangle())
                .contextMenu {
                    Button("Edit Note…", systemImage: "pencil") {
                        editingNote = NoteDraft(noteID: note.id, text: note.body)
                    }
                    Button("Delete Note", systemImage: "trash", role: .destructive) { deleteNote(note.id) }
                }
                .accessibilityElement(children: .combine)
                .accessibilityAction(named: "Edit Note") { editingNote = NoteDraft(noteID: note.id, text: note.body) }
                .accessibilityAction(named: "Delete Note") { deleteNote(note.id) }
            }
        }
    }

    // MARK: Cooks

    private var cooks: some View {
        VStack(alignment: .leading, spacing: 0) {
            head("Cooked", action: "Log a Cook") {
                editingCook = CookDraft(logID: nil, newID: newRecordId(), finished: Date(), note: "", started: nil)
            }
            if journal.cooks.isEmpty {
                Text("Not cooked yet.")
                    .foregroundStyle(.secondary)
                    .padding(.vertical, 9)
            }
            ForEach(Array(journal.cooks.enumerated()), id: \.element.id) { offset, cook in
                if offset > 0 { Divider() }
                VStack(alignment: .leading, spacing: 4) {
                    Text(JournalFormat.day(cook.finished))
                    let detail = JournalFormat.cookDetail(cook)
                    if !detail.isEmpty {
                        Text(detail)
                            .font(.subheadline)
                            .foregroundStyle(.secondary)
                            .monospacedDigit()
                    }
                    if let note = cook.notes, !note.isEmpty {
                        Text(note)
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                            .padding(.top, 2)
                    }
                }
                .padding(.vertical, 9)
                .frame(maxWidth: 620, alignment: .leading)
                .contentShape(Rectangle())
                .contextMenu {
                    Button("Edit…", systemImage: "pencil") { editingCook = CookDraft(cook) }
                    Button("Delete", systemImage: "trash", role: .destructive) { deleteCook(cook.id) }
                }
                .accessibilityElement(children: .combine)
                .accessibilityAction(named: "Edit") { editingCook = CookDraft(cook) }
                .accessibilityAction(named: "Delete") { deleteCook(cook.id) }
            }
        }
    }

    // MARK: Pieces

    /// A section head like Ingredients and Method, with its action; stacked
    /// at accessibility sizes.
    private func head(_ title: String, action: String, perform: @escaping () -> Void) -> some View {
        let layout = typeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 4))
            : AnyLayout(HStackLayout(alignment: .firstTextBaseline))
        return layout {
            Text(title)
                .font(.title2.weight(.bold))
                .accessibilityAddTraits(.isHeader)
            if !typeSize.isAccessibilitySize { Spacer() }
            Button(action, systemImage: "plus", action: perform)
                .buttonStyle(.borderless)
        }
        .padding(.bottom, 4)
    }

    private func undoBar(_ item: JournalUndo) -> some View {
        HStack {
            Text(item.kind == .note ? "Note deleted." : "Cook deleted.")
                .foregroundStyle(.secondary)
            Spacer()
            Button("Undo") {
                undo = nil
                Task {
                    await run {
                        switch item.kind {
                        case .note: _ = try await library.journalChange { try $0.restoreNote(id: item.id) }
                        case .cook: _ = try await library.journalChange { try $0.restoreCookLog(id: item.id) }
                        }
                    }
                }
            }
            .buttonStyle(.borderless)
        }
        .font(.subheadline)
        .accessibilityElement(children: .contain)
    }

    private func deleteNote(_ id: String) {
        Task {
            if await run({ _ = try await library.journalChange { try $0.deleteNote(id: id) } }) {
                undo = JournalUndo(kind: .note, id: id)
            }
        }
    }

    private func deleteCook(_ id: String) {
        Task {
            if await run({ _ = try await library.journalChange { try $0.deleteCookLog(id: id) } }) {
                undo = JournalUndo(kind: .cook, id: id)
            }
        }
    }

    /// Save from a sheet in the session it was opened in. Returns `nil` when
    /// saved, else what to show in the sheet (never the text).
    private func save(
        in session: LibrarySession?, _ work: @escaping @Sendable (FondVault) throws -> Void
    ) async -> String? {
        do {
            guard try await library.journalChange(in: session, work) != nil else {
                return "fond locked before this was saved."
            }
            failure = nil
            return nil
        } catch {
            return "This couldn’t be saved. The recipe may have been deleted."
        }
    }

    /// Run a change; on failure show a generic message (never the text).
    @discardableResult
    private func run(_ work: () async throws -> Void) async -> Bool {
        do {
            try await work()
            failure = nil
            return true
        } catch {
            failure = "That change couldn’t be saved."
            return false
        }
    }
}

// MARK: - Sheets

struct NoteDraft: Identifiable {
    /// `nil` for a new note.
    let noteID: String?
    var text: String
    var id: String { noteID ?? "new" }
}

/// A new or edited note: a text editor with Cancel and Save.
struct NoteEditorSheet: View {
    let draft: NoteDraft
    /// Returns `nil` when saved, else a message.
    let save: (String) async -> String?
    @Environment(\.dismiss) private var dismiss
    @State private var text = ""
    @State private var saving = false
    @State private var problem: String?

    /// The vault's limit (`MAX_JOURNAL_TEXT_BYTES`).
    static let maxBytes = 32 * 1024

    private var valid: Bool {
        !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && text.utf8.count <= Self.maxBytes
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextEditor(text: $text)
                        .frame(minHeight: 180)
                        .accessibilityLabel("Note")
                } footer: {
                    if let problem {
                        Text(problem)
                    } else if text.utf8.count > Self.maxBytes {
                        Text("This note is too long to save.")
                    } else {
                        Text("Only you see your notes. They sync with your encrypted library.")
                    }
                }
            }
            .formStyle(.grouped)
            .navigationTitle(draft.noteID == nil ? "New Note" : "Edit Note")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save") {
                        saving = true
                        Task {
                            problem = await save(text)
                            if problem == nil { dismiss() }
                            saving = false
                        }
                    }
                    .disabled(!valid || saving)
                }
            }
        }
        .onAppear { text = draft.text }
        .tint(FondTheme.olive)
        .interactiveDismissDisabled(text != draft.text)
        #if os(macOS)
        .frame(minWidth: 420, minHeight: 320)
        #endif
    }
}

struct CookDraft: Identifiable {
    /// `nil` for a new log.
    let logID: String?
    /// The ID a new log is saved under, chosen once for this sheet.
    let newID: String
    var finished: Date
    var note: String
    /// Set for an existing log (finish can't move before it).
    var started: Date?

    var id: String { logID ?? newID }
}

extension CookDraft {
    init(_ cook: CookLogDto) {
        self.init(
            logID: cook.id, newID: cook.id,
            finished: JournalFormat.date(cook.finished), note: cook.notes ?? "",
            started: JournalFormat.date(cook.started))
    }
}

/// What the cook sheet saves.
struct CookLogResult {
    /// `nil` when the time wasn't changed (an edit).
    let finished: Int64?
    let note: String?
    /// `.keep` when the note wasn't changed.
    let noteChange: NoteChangeDto
}

/// Log a cook by hand, or edit one: when, and a note.
struct CookLogSheet: View {
    let draft: CookDraft
    /// Returns `nil` when saved, else a message.
    let save: (CookLogResult) async -> String?
    @Environment(\.dismiss) private var dismiss
    @State private var finished = Date()
    @State private var note = ""
    @State private var saving = false
    @State private var problem: String?

    /// From the cook's start (if any) to now, always including the saved time
    /// (a clock that moved back must not make the range invalid).
    private var range: ClosedRange<Date> { Self.range(for: draft, now: Date()) }

    static func range(for draft: CookDraft, now: Date) -> ClosedRange<Date> {
        let lower = draft.started ?? .distantPast
        return lower...max(now, draft.finished, lower)
    }

    private var valid: Bool { note.utf8.count <= NoteEditorSheet.maxBytes }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    DatePicker("Cooked", selection: $finished, in: range)
                }
                Section {
                    TextEditor(text: $note)
                        .frame(minHeight: 120)
                        .accessibilityLabel("Note")
                } header: {
                    Text("Note")
                } footer: {
                    Text(problem ?? (note.utf8.count > NoteEditorSheet.maxBytes
                         ? "This note is too long to save." : "Optional. How it went, what to change."))
                }
            }
            .formStyle(.grouped)
            .navigationTitle(draft.logID == nil ? "Log a Cook" : "Edit Cook")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save") {
                        saving = true
                        let trimmed = note.trimmingCharacters(in: .whitespacesAndNewlines)
                        let isNew = draft.logID == nil
                        // An edit sends only what the owner changed, so it never
                        // undoes another window's change to the other field.
                        let timeChanged = isNew || finished != draft.finished
                        // By bytes: canonically equal spellings are still a change.
                        let noteChanged = isNew || !note.utf8.elementsEqual(draft.note.utf8)
                        let result = CookLogResult(
                            finished: timeChanged ? Int64(finished.timeIntervalSince1970.rounded(.down)) : nil,
                            note: trimmed.isEmpty ? nil : note,
                            noteChange: !noteChanged ? .keep : trimmed.isEmpty ? .clear : .set(text: note))
                        Task {
                            problem = await save(result)
                            if problem == nil { dismiss() }
                            saving = false
                        }
                    }
                    .disabled(!valid || saving)
                }
            }
        }
        .onAppear {
            finished = draft.finished
            note = draft.note
        }
        .tint(FondTheme.olive)
        #if os(macOS)
        .frame(minWidth: 420, minHeight: 360)
        #endif
    }
}

// MARK: - Formatting

enum JournalFormat {
    static func date(_ seconds: Int64) -> Date { Date(timeIntervalSince1970: TimeInterval(seconds)) }

    /// "Saturday, December 5"
    static func day(_ seconds: Int64) -> String {
        date(seconds).formatted(.dateTime.weekday(.wide).month(.wide).day())
    }

    /// "Dec 5", or "Dec 5, 2025" in another year.
    static func short(_ seconds: Int64) -> String {
        let d = date(seconds)
        let sameYear = Calendar.current.isDate(d, equalTo: Date(), toGranularity: .year)
        return sameYear
            ? d.formatted(.dateTime.month(.abbreviated).day())
            : d.formatted(.dateTime.month(.abbreviated).day().year())
    }

    static func noteDate(_ note: NoteDto) -> String {
        let written = short(note.created)
        return note.updated > note.created + 60
            ? "\(written) · edited \(short(note.updated))" : written
    }

    /// "6:04 PM · 1 hr, 12 min · 7 of 7 steps", only what was recorded.
    static func cookDetail(_ cook: CookLogDto) -> String {
        var parts = [date(cook.finished).formatted(date: .omitted, time: .shortened)]
        let length = cook.finished - cook.started
        if length >= 60 {
            parts.append(Duration.seconds(length).formatted(.units(allowed: [.hours, .minutes], width: .abbreviated)))
        }
        if let done = cook.stepsDone, let total = cook.stepsTotal, total > 0 {
            parts.append("\(done) of \(total) steps")
        }
        return parts.joined(separator: " · ")
    }
}
