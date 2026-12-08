import FondKit
import Foundation
import LocalAuthentication

/// Confirms it's the owner before the recovery kit is shown again.
protocol OwnerAuthenticator: Sendable {
    func authenticate(reason: String) async throws
}

struct DeviceOwnerAuthenticator: OwnerAuthenticator {
    func authenticate(reason: String) async throws {
        let context = LAContext()
        _ = try await context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason)
    }
}

/// Drives sync enrollment (#186, ADR-025 §7) and uploads (#187) for the
/// unlocked library.
///
/// The Rust engine decides everything and commits to the vault before it
/// asks for anything; this class performs the one action it asks for
/// (CloudKit, the Keychain, or a prompt) and feeds the result back. Each run
/// belongs to one unlock: relock ends it, and a late result from an ended run,
/// an older epoch, or another action is dropped (the engine checks too).
@MainActor
final class SyncController: ObservableObject {
    /// The recovery kit on screen, bound to the unlock it was shown in.
    struct KitPrompt: Identifiable, Equatable {
        let id = UUID()
        let session: UUID
        let kit: SyncKitDto
        /// For a new library: confirm with this, bound to the step that asked.
        let confirmation: (epoch: UInt64, actionID: UInt64, genesis: String)?

        static func == (a: KitPrompt, b: KitPrompt) -> Bool { a.id == b.id }
    }

    /// Asking the owner to type the kit.
    struct KitEntryPrompt: Identifiable, Equatable {
        let id = UUID()
        let session: UUID
        let epoch: UInt64
        let actionID: UInt64
        let problem: String?
    }

    @Published private(set) var step: SyncStepDto?
    /// The kit to show (a new library's, until confirmed; or shown again).
    @Published private(set) var kitPrompt: KitPrompt?
    /// The outstanding request to type the kit.
    @Published private(set) var kitEntry: KitEntryPrompt?
    /// Whether their sheets are up ("Not Now" and "Cancel" only hide them).
    @Published var presentingKit = false
    @Published var presentingKitEntry = false
    /// A problem to show (the vault couldn't be read, authentication failed).
    @Published private(set) var notice: String?
    @Published private(set) var isWorking = false

    /// Called after the engine may have changed the sync choice.
    var onOptInChanged: (() -> Void)?
    /// Called when a join brought a library into this vault.
    var onLibraryChanged: (() -> Void)?

    private let cloud: SyncCloud
    private let accountEvents: SyncAccountEvents
    private var accountWatch: Task<Void, Never>?
    private let keys: SyncKeyStore
    private let authenticator: OwnerAuthenticator
    private var vault: FondVault?
    private var engine: SyncEngine?
    private var session = UUID()
    /// The newest step applied, so an older one arriving late is dropped.
    private var lastApplied: (epoch: UInt64, action: UInt64) = (0, 0)
    /// Engine steps, in submission order (never the cooperative pool).
    private let stepQueue = DispatchQueue(label: "com.kafkade.fond.sync-steps", qos: .userInitiated)
    /// Admits one action's I/O; checked inside queued work too.
    private let gate = ActionGate()
    /// Bumped by every event that cancels enrollment work (Start, TurnOn,
    /// TurnOff, Forget, Stop, Abandon, account change, relock). A vault result
    /// or a re-show read from an older generation can't authorize anything.
    private let generation = ActionGate()

    init(
        cloud: SyncCloud = UnavailableCloud(),
        accountEvents: SyncAccountEvents = NoAccountEvents(),
        keys: SyncKeyStore = KeychainSyncKeyStore(),
        authenticator: OwnerAuthenticator = DeviceOwnerAuthenticator()
    ) {
        self.cloud = cloud
        self.accountEvents = accountEvents
        self.keys = keys
        self.authenticator = authenticator
    }

    var state: SyncStateDto { step?.state ?? .off }

    // MARK: - Session

    /// A freshly unlocked library: start a new run (it does nothing unless the
    /// owner opted in on this device).
    func attach(_ vault: FondVault) {
        detach()
        self.vault = vault
        engine = SyncEngine()
        let events = accountEvents.changes()
        accountWatch = Task { [weak self] in
            for await _ in events {
                await self?.accountChanged()
            }
        }
        Task { await send(.start) }
    }

    /// Relock: end the run and drop every prompt and secret on screen.
    func detach() {
        accountWatch?.cancel()
        accountWatch = nil
        session = UUID()
        gate.invalidate()
        generation.invalidate()
        lastApplied = (0, 0)
        KitPrinter.reset()
        vault = nil
        engine = nil
        step = nil
        kitPrompt = nil
        kitEntry = nil
        presentingKit = false
        presentingKitEntry = false
        notice = nil
        isWorking = false
    }

    // MARK: - Owner actions

    func turnOn() async { await send(.turnOn) }
    func turnOff() async { await send(.turnOff) }
    func forget() async { await send(.forget) }
    func stopCreating() async { await send(.stopCreating) }
    func abandonCreating() async { await send(.abandonCreating) }
    func checkAgain() async { await send(.reprobe) }
    func accountChanged() async { await send(.accountChanged) }

    /// The owner saved the kit for the library being created.
    func confirmKit(_ prompt: KitPrompt) async {
        // Only the kit on screen, from this unlock.
        guard prompt.session == session, kitPrompt?.id == prompt.id else { return }
        guard let c = prompt.confirmation else {
            dismissKit()
            return
        }
        dismissKit()
        await send(.reply(epoch: c.epoch, actionId: c.actionID, reply: .kitConfirmed(genesis: c.genesis)))
    }

    /// The owner typed the kit.
    func enterKit(_ prompt: KitEntryPrompt, code: String) async {
        guard prompt.session == session, kitEntry?.id == prompt.id else { return }
        kitEntry = nil
        presentingKitEntry = false
        await send(.reply(epoch: prompt.epoch, actionId: prompt.actionID, reply: .kitEntered(code: code)))
    }

    /// Show the kit again, after the owner authenticates.
    func showKitAgain() async {
        guard let vault, let shownIn = step, shownIn.hasEnrollment else { return }
        let session = self.session
        let ticket = generation.peek()
        let unchanged = { [weak self] () -> Bool in
            guard let self else { return false }
            return session == self.session && self.generation.isCurrent(ticket)
                && self.step?.epoch == shownIn.epoch && self.step?.state == shownIn.state
        }
        do {
            try await authenticator.authenticate(reason: "Show your fond recovery kit")
            // Nothing changed while the owner authenticated.
            guard unchanged() else { return }
            let keys = self.keys, generation = self.generation
            let kit = try await VaultController.blocking { () throws -> SyncKitDto? in
                guard generation.isCurrent(ticket) else { return nil }
                guard var payload = try keys.read() else { throw SyncControllerError.noKey }
                defer { payload.wipe() }
                return try vault.syncRecoveryKit(payload: payload)
            }
            // Turned off, paused, or relocked while reading: show nothing.
            guard let kit, unchanged() else { return }
            kitPrompt = KitPrompt(session: session, kit: kit, confirmation: nil)
            presentingKit = true
        } catch {
            guard session == self.session else { return }
            notice = Self.describe(error)
        }
    }

    // MARK: - Loop

    private func send(_ event: SyncEventDto) async {
        guard let vault, let engine else { return }
        let session = self.session
        // An event that cancels enrollment work supersedes whatever was in
        // flight. A reprobe doesn't: the engine coalesces it while I/O runs.
        switch event {
        case .reply, .reprobe:
            break
        default:
            gate.invalidate()
            generation.invalidate()
        }
        let submitted = generation.peek()
        // One serial queue: the vault sees steps in the order the owner acted.
        let result = await withCheckedContinuation { (done: CheckedContinuation<Result<SyncStepDto, Error>, Never>) in
            stepQueue.async {
                done.resume(returning: Result { try vault.syncStep(engine: engine, eventDto: event) })
            }
        }
        guard session == self.session else { return }
        // A result submitted before a cancellation can't authorize anything.
        guard generation.isCurrent(submitted) else { return }
        switch result {
        case .failure(let error):
            isWorking = false
            notice = Self.describe(error)
        case .success(let step):
            await apply(step, session: session)
        }
    }

    private func apply(_ step: SyncStepDto, session: UUID) async {
        guard !step.ignored else { return }
        // A step older than one already applied (two vault jobs raced).
        guard (step.epoch, step.actionId) >= lastApplied else { return }
        lastApplied = (step.epoch, step.actionId)
        let previous = self.step
        self.step = step
        if previous?.state == .joining, step.state == .active { onLibraryChanged?() }
        // A kit shown again leaves the screen when anything changes.
        if kitPrompt != nil, kitPrompt?.confirmation == nil, previous?.state != step.state || previous?.epoch != step.epoch {
            dismissKit()
        }
        notice = nil
        onOptInChanged?()
        if case .showKit = step.action {} else if kitPrompt?.confirmation != nil { dismissKit() }
        if case .askForKit = step.action {} else {
            kitEntry = nil
            presentingKitEntry = false
        }
        switch step.action {
        case .none:
            isWorking = false
        case .showKit(let kit, let genesis):
            isWorking = false
            kitPrompt = KitPrompt(session: session, kit: kit, confirmation: (step.epoch, step.actionId, genesis))
            presentingKit = true
        case .askForKit:
            isWorking = false
            let typedBefore = kitEntry != nil || step.state != .awaitingKey(kitError: nil)
            kitEntry = KitEntryPrompt(
                session: session, epoch: step.epoch, actionID: step.actionId, problem: Self.kitProblem(step.state))
            // Asked again after a typed kit: show the sheet with the problem.
            if typedBefore { presentingKitEntry = true }
        default:
            isWorking = true
            let ticket = gate.issue()
            guard let reply = await perform(step.action, ticket: ticket),
                  session == self.session, gate.isCurrent(ticket)
            else { return }
            await send(.reply(epoch: step.epoch, actionId: step.actionId, reply: reply))
        }
    }

    /// One I/O action. Never runs on the main thread's work, and never on
    /// Swift's small cooperative pool for blocking calls.
    /// Hide and forget the kit on screen.
    func dismissKit() {
        presentingKit = false
        kitPrompt = nil
    }

    /// One I/O action, admitted only while `ticket` is current: the check
    /// runs again inside queued work, right before each CloudKit or Keychain
    /// call, so a superseded action never writes. Returns `nil` when dropped.
    private func perform(_ action: SyncActionDto, ticket: UInt64) async -> SyncReplyDto? {
        let cloud = self.cloud, keys = self.keys, gate = self.gate
        guard gate.isCurrent(ticket) else { return nil }
        switch action {
        case .checkAccount:
            return .account(account: await cloud.account())
        case .probe(let account):
            let header = await cloud.fetchHeader(expectedAccount: account)
            if header == .accountChanged { return .accountChanged }
            let key = await VaultController.blocking { () -> SyncKeyItemDto? in
                guard gate.isCurrent(ticket) else { return nil }
                do {
                    guard let payload = try keys.read() else { return .absent }
                    return .present(payload: payload)
                } catch {
                    return .failed
                }
            }
            guard let key else { return nil }
            return .probed(header: Self.fetch(header), key: key)
        case .createHeader(let account, let bytes):
            guard gate.isCurrent(ticket) else { return nil }
            switch await cloud.createHeader(bytes, expectedAccount: account) {
            case .created: return .created(outcome: .created)
            case .alreadyExists: return .created(outcome: .alreadyExists)
            case .ambiguous: return .created(outcome: .ambiguous)
            case .accountChanged: return .accountChanged
            }
        case .refetchHeader(let account):
            let header = await cloud.fetchHeader(expectedAccount: account)
            if header == .accountChanged { return .accountChanged }
            return .refetched(header: Self.fetch(header))
        case .writeKey(let payload, let account):
            // The key goes only to the iCloud account it was verified under.
            guard case .available(let container, let user) = await cloud.account(),
                  syncAccountHash(containerId: container, userRecordName: user) == account
            else { return .accountChanged }
            let result = await VaultController.blocking { () -> SyncKeyWriteDto? in
                guard gate.isCurrent(ticket) else { return nil }
                switch try? keys.add(payload) {
                case .added?: return .added
                case .exists(let existing)?: return .exists(payload: existing)
                case nil: return .failed
                }
            }
            return result.map { .keyWritten(result: $0) }
        case .save(let account, let records):
            guard gate.isCurrent(ticket) else { return nil }
            switch await cloud.save(records, expectedAccount: account) {
            case .outcomes(let outcomes): return .saved(outcomes: outcomes)
            case .accountChanged: return .accountChanged
            }
        case .replace(let account, let record, let current):
            guard gate.isCurrent(ticket) else { return nil }
            switch await cloud.replace(record, current: current, expectedAccount: account) {
            case .replaced: return .replaced(outcome: .replaced)
            case .conflict(let held): return .replaced(outcome: .conflict(current: held))
            case .failed: return .replaced(outcome: .failed)
            case .accountChanged: return .accountChanged
            }
        case .fetchChanges(let account, let token):
            guard gate.isCurrent(ticket) else { return nil }
            switch await cloud.fetchChanges(since: token, expectedAccount: account) {
            case .changes(let records, let deleted, let token, let more):
                return .fetched(changes: .changes(records: records, deleted: deleted, token: token, more: more))
            case .tokenExpired: return .fetched(changes: .tokenExpired)
            case .failed: return .fetched(changes: .failed)
            case .accountChanged: return .accountChanged
            }
        case .fetchAssets(let account, let names):
            guard gate.isCurrent(ticket) else { return nil }
            switch await cloud.fetchAssets(names, expectedAccount: account) {
            case .records(let records): return .assetsFetched(records: records)
            case .failed: return .assetsFetched(records: nil)
            case .accountChanged: return .accountChanged
            }
        case .none, .showKit, .askForKit:
            return nil
        }
    }

    private static func fetch(_ fetch: CloudFetch) -> SyncFetchDto {
        switch fetch {
        case .absent: return .absent
        case .present(let bytes): return .present(bytes: bytes)
        case .failed, .accountChanged: return .failed
        }
    }

    private static func kitProblem(_ state: SyncStateDto) -> String? {
        switch state {
        case .awaitingKey(let error?):
            switch error {
            case .malformed: return "That isn’t a recovery kit. Check each character."
            case .badCheck: return "The kit has a typing error. Check each group."
            case .unsupportedGeneration: return "This kit is for a newer version of fond."
            }
        case .wrongKey(.kitForAnotherLibrary):
            return "This kit is for a different library."
        default:
            return nil
        }
    }

    nonisolated static func describe(_ error: Error) -> String {
        if let e = error as? SyncControllerError { return e.message }
        if let e = error as? LAError, e.code == .userCancel || e.code == .appCancel || e.code == .systemCancel {
            return "The recovery kit stays hidden until you confirm it’s you."
        }
        return VaultController.describe(error)
    }
}

enum SyncControllerError: Error {
    case noKey

    var message: String {
        switch self {
        case .noKey: return "The sync key isn’t on this device yet."
        }
    }
}

/// Admits the I/O of one action at a time. Thread-safe, so queued work can
/// check it right before it touches CloudKit or the Keychain.
final class ActionGate: @unchecked Sendable {
    private let lock = NSLock()
    private var current: UInt64 = 0

    func issue() -> UInt64 {
        lock.withLock {
            current += 1
            return current
        }
    }

    func invalidate() {
        lock.withLock { current += 1 }
    }

    func isCurrent(_ ticket: UInt64) -> Bool {
        lock.withLock { current == ticket }
    }

    /// The current value, without changing it.
    func peek() -> UInt64 {
        lock.withLock { current }
    }
}
