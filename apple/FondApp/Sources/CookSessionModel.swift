import Combine
import Foundation
import FondKit

/// The phone's single source of truth for an in-progress cook session.
///
/// It couples the backward-scheduled timeline (`ScheduledTimelineDto` from the
/// Rust core) with the live `KitchenTimerModel` that drives the cook-mode UI.
/// (The Watch relay that used to mirror this state is dormant; see
/// apple/Shared/DORMANT.md.)
@MainActor
final class CookSessionModel: ObservableObject {
    @Published private(set) var schedule: ScheduledTimelineDto?
    @Published private(set) var isActive = false
    /// The vault recipe the session belongs to.
    private(set) var recipeID: String?

    /// The live countdown engine, shared with the on-phone cook-mode UI.
    let timers = KitchenTimerModel()

    private var cancellables = Set<AnyCancellable>()

    init() {
        // Re-emit the timers' per-second UI ticks through this model so views
        // observing the session (env object) still refresh live countdowns.
        timers.objectWillChange
            .sink { [weak self] in self?.objectWillChange.send() }
            .store(in: &cancellables)
    }

    // MARK: - Lifecycle

    /// Adopt a freshly (re)scheduled timeline. Switching recipes clears stale
    /// timers; rescheduling the same recipe (e.g. a new serve time) keeps
    /// running timers intact. Recipes are compared by ID: two recipes can share
    /// a slug.
    func activate(schedule: ScheduledTimelineDto, recipeID: String) {
        if self.recipeID != recipeID {
            timers.cancelAll()
        }
        self.recipeID = recipeID
        self.schedule = schedule
        isActive = true
    }

    /// On relock: drop the decrypted schedule (steps, labels, times) but keep
    /// the running countdowns, which the owner chose to keep through a lock.
    func dropScheduleForLock() {
        schedule = nil
        isActive = false
    }

    /// End the session and stop its timers.
    func end() {
        timers.cancelAll()
        isActive = false
        schedule = nil
        recipeID = nil
    }

    // MARK: - Timer operations

    func startTimer(stepId: UInt64, label: String, seconds: Int) {
        guard seconds > 0, !timers.hasActiveTimer(forStep: stepId) else { return }
        timers.start(label: label, seconds: seconds, stepId: stepId)
    }

    /// Start the next timed step that doesn't yet have a running timer.
    func advance() {
        guard let schedule else { return }
        for scheduled in schedule.nodes {
            let node = scheduled.node
            guard let seconds = node.duration?.seconds, seconds > 0 else { continue }
            if !timers.hasActiveTimer(forStep: node.id) {
                startTimer(stepId: node.id, label: node.label, seconds: Int(seconds))
                return
            }
        }
    }
}
