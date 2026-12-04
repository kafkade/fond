// DORMANT (#174) — not compiled. The phone side of the Watch relay, removed from
// `CookSessionModel` when the watchOS companion went dormant (ADR-024 D-01). Kept
// as reference for reviving it; see apple/Shared/DORMANT.md. It relied on
// `CookSessionModel` members that were removed with it: `broadcaster`,
// `revision`, `sessionId`, and `timers.onChange = { self?.broadcast() }`.

import Foundation
import FondKit

/// Anything that can relay a cook-session snapshot to the Watch (and widget).
/// Implemented by `PhoneSessionRelay`; kept as a protocol so the session model
/// has no WatchConnectivity dependency and stays unit-reasonable.
@MainActor
protocol CookSessionBroadcaster: AnyObject {
    func broadcast(_ payload: CookSessionPayload)
}

extension CookSessionModel {
    // MARK: - Control from the wrist

    func handleControl(_ message: CookControlMessage) {
        switch message.action {
        case .startStepTimer:
            if let stepId = message.stepId,
               let scheduled = step(stepId),
               let seconds = scheduled.node.duration?.seconds {
                startTimer(stepId: stepId, label: scheduled.node.label, seconds: Int(seconds))
            }
        case .pauseTimer:
            if let id = uuid(message.timerId) { timers.pause(id) }
        case .resumeTimer:
            if let id = uuid(message.timerId) { timers.resume(id) }
        case .addMinute:
            if let id = uuid(message.timerId) { timers.addMinute(id) }
        case .cancelTimer:
            if let id = uuid(message.timerId) { timers.cancel(id) }
        case .advanceStep:
            advance()
        case .endSession:
            end()
        case .requestSync:
            broadcast()
        }
    }

    // MARK: - Broadcast

    func broadcast() {
        broadcaster?.broadcast(makePayload())
    }

    /// Lower the current schedule + live timers into the relayed payload.
    func makePayload() -> CookSessionPayload {
        revision += 1
        guard let schedule, isActive else { return .idle() }

        let steps = schedule.nodes.map { scheduled -> CookStepPayload in
            let node = scheduled.node
            return CookStepPayload(
                id: node.id,
                stepIndex: node.stepIndex,
                label: node.label,
                taskType: node.taskType.shared,
                scheduledStart: scheduled.scheduledStart,
                scheduledEnd: scheduled.scheduledEnd,
                durationSeconds: node.duration?.seconds
            )
        }

        let relayTimers = timers.timers.map { timer -> CookTimerPayload in
            CookTimerPayload(
                id: timer.id.uuidString,
                stepId: timer.stepId,
                label: timer.label,
                total: timer.total,
                state: timer.state.shared,
                deadline: timer.deadline,
                remaining: timer.displaySeconds
            )
        }

        return CookSessionPayload(
            id: sessionId,
            recipeSlug: schedule.recipeSlug,
            recipeTitle: schedule.recipeTitle,
            serveAt: schedule.serveAt,
            startAt: schedule.startAt,
            isActive: true,
            steps: steps,
            timers: relayTimers,
            revision: revision,
            updatedAt: Date()
        )
    }

    // MARK: - Helpers

    private func step(_ id: UInt64) -> ScheduledNodeDto? {
        schedule?.nodes.first { $0.node.id == id }
    }

    private func uuid(_ string: String?) -> UUID? {
        string.flatMap(UUID.init(uuidString:))
    }
}

}

// MARK: - FFI → shared payload mappings

extension TaskTypeDto {
    var shared: CookTaskType {
        switch self {
        case .activePrep: return .activePrep
        case .passivePrep: return .passivePrep
        case .activeCook: return .activeCook
        case .passiveCook: return .passiveCook
        case .rest: return .rest
        }
    }
}

extension KitchenTimer.State {
    var shared: CookTimerState {
        switch self {
        case .running: return .running
        case .paused: return .paused
        case .finished: return .finished
        }
    }
}
