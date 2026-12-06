import FondKit
import XCTest
@testable import Fond

/// A notification center whose calls can be held until released, to test
/// what happens when the owner acts while one is in flight.
@MainActor
private final class FakeCenter: TimerNotificationCenter {
    var allow = true
    var holdPermission = false
    var holdAdd = false
    var failAdd = false
    private(set) var pending: [String: TimerNotificationContent] = [:]
    private(set) var asked = 0
    private var waiting: [CheckedContinuation<Void, Never>] = []

    func permission(prompt: Bool) async -> AlertPermission {
        if prompt { asked += 1 }
        if holdPermission { await hold() }
        return allow ? .allowed : .off
    }

    func add(id: String, content: TimerNotificationContent, after seconds: TimeInterval) async throws {
        if holdAdd { await hold() }
        if failAdd { throw CancellationError() }
        pending[id] = content
    }

    func remove(id: String) { pending[id] = nil }

    var isHolding: Bool { !waiting.isEmpty }

    func release() {
        holdPermission = false
        holdAdd = false
        let all = waiting
        waiting.removeAll()
        all.forEach { $0.resume() }
    }

    private func hold() async {
        await withCheckedContinuation { waiting.append($0) }
    }
}

/// A clock the test moves by hand.
@MainActor
private final class TestClock {
    var now = Date(timeIntervalSince1970: 1_800_000_000)
    func advance(_ seconds: TimeInterval) { now.addTimeInterval(seconds) }
}

@MainActor
private func settle(_ what: String = "the notifications", _ condition: () -> Bool) async {
    let deadline = Date().addingTimeInterval(5)
    while !condition() {
        if Date() > deadline { return XCTFail("timed out waiting for \(what)") }
        try? await Task.sleep(for: .milliseconds(5))
    }
}

/// Kitchen timers and their notifications (#182).
@MainActor
final class KitchenTimerTests: XCTestCase {
    private var center: FakeCenter!
    private var clock: TestClock!
    private var alerts: TimerAlerts!
    private var timers: KitchenTimerModel!

    override func setUp() async throws {
        center = FakeCenter()
        clock = TestClock()
        let clock = clock!
        alerts = TimerAlerts(center: center, clock: { clock.now })
        timers = KitchenTimerModel(alerts: alerts, clock: { clock.now })
    }

    func testNotificationsSayOnlyTimerDoneAndTheTypedLabel() async throws {
        let step = try XCTUnwrap(timers.start(
            seconds: 600, source: .init(step: 2, timer: 0)))
        let free = try XCTUnwrap(timers.start(seconds: 60, label: "  Tea  "))
        await settle { self.center.pending.count == 2 }
        XCTAssertEqual(center.pending[step.uuidString], TimerNotificationContent(label: ""))
        XCTAssertEqual(center.pending[step.uuidString]?.title, "Timer done")
        XCTAssertEqual(center.pending[free.uuidString]?.body, "Tea")

        // The system request carries nothing else.
        let content = SystemTimerNotifications.notificationContent(.init(label: "Tea"))
        XCTAssertEqual(content.title, "Timer done")
        XCTAssertEqual(content.body, "Tea")
        XCTAssertTrue(content.userInfo.isEmpty)
        XCTAssertEqual(content.threadIdentifier, "")
        XCTAssertEqual(content.categoryIdentifier, "")
        XCTAssertEqual(content.interruptionLevel, .timeSensitive)
    }

    func testStopWhileTheNotificationIsBeingAddedLeavesNothingPending() async throws {
        center.holdAdd = true
        let id = try XCTUnwrap(timers.start(seconds: 300))
        await settle { self.center.isHolding }
        timers.stop(id)
        center.release()
        await settle { self.center.pending.isEmpty && !self.alerts.isArmed(id) }
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertTrue(center.pending.isEmpty)
    }

    func testStopWhileAskingPermissionNeverAdds() async throws {
        center.holdPermission = true
        let id = try XCTUnwrap(timers.start(seconds: 300))
        await settle { self.center.isHolding }
        timers.stop(id)
        center.release()
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertTrue(center.pending.isEmpty)
        XCTAssertFalse(alerts.isArmed(id))
    }

    func testPauseAndResumeDuringAnAddEndWithTheNewTime() async throws {
        center.holdAdd = true
        let id = try XCTUnwrap(timers.start(seconds: 300))
        await settle { self.center.isHolding }
        timers.pause(id)
        clock.advance(30)
        timers.resume(id)
        timers.rename(id, to: "Rice")
        center.release()
        await settle { self.alerts.isArmed(id) }
        XCTAssertEqual(center.pending[id.uuidString]?.body, "Rice")
        // A paused timer has nothing pending; renaming it adds nothing.
        timers.pause(id)
        await settle { self.center.pending.isEmpty }
        timers.rename(id, to: "Pasta")
        try await Task.sleep(for: .milliseconds(30))
        XCTAssertTrue(center.pending.isEmpty)
    }

    func testAFailedReplacementLeavesNoStaleAlert() async throws {
        let id = try XCTUnwrap(timers.start(seconds: 300))
        await settle { self.alerts.isArmed(id) }
        center.failAdd = true
        timers.addMinute(id)
        await settle { self.center.pending.isEmpty }
        XCTAssertFalse(alerts.isArmed(id))
    }

    func testTurningSoundOffDuringAnAddLeavesTheTimerUnarmed() async throws {
        let first = try XCTUnwrap(timers.start(seconds: 600))
        await settle { self.alerts.isArmed(first) }
        center.holdAdd = true
        let id = try XCTUnwrap(timers.start(seconds: 300))
        await settle { self.center.isHolding }
        center.allow = false
        await alerts.refreshNow()
        center.release()
        await settle { self.center.pending.isEmpty }
        XCTAssertFalse(alerts.isArmed(id))
        XCTAssertFalse(alerts.isArmed(first))
    }

    func testAlertDecisionsWaitForASettingsReadInProgress() async throws {
        let id = try XCTUnwrap(timers.start(seconds: 60))
        await settle { self.alerts.isArmed(id) }
        // Sound is turned off; fond reads the settings again on return, and a
        // tick finishes the timer before that read completes.
        center.allow = false
        center.holdPermission = true
        let refresh = Task { await alerts.refreshNow() }
        await settle { self.center.isHolding }
        clock.advance(61)
        var armedWhenDecided: Bool?
        timers.onFinish = { finished in
            self.alerts.whenCurrent { armedWhenDecided = self.alerts.isArmed(finished[0].id) }
        }
        timers.reconcile()
        XCTAssertNil(armedWhenDecided, "decided on stale settings")
        center.release()
        await refresh.value
        XCTAssertEqual(armedWhenDecided, false)
    }

    func testATickRightAfterActivationWaitsForTheSettings() async throws {
        let id = try XCTUnwrap(timers.start(seconds: 60))
        await settle { self.alerts.isArmed(id) }
        center.allow = false
        clock.advance(61)
        var armedWhenDecided: Bool?
        timers.onFinish = { finished in
            self.alerts.whenCurrent { armedWhenDecided = self.alerts.isArmed(finished[0].id) }
        }
        // Activation and a tick in the same turn, before the read starts.
        var reconciledAfter = false
        alerts.refresh { reconciledAfter = true }
        timers.reconcile()
        XCTAssertNil(armedWhenDecided, "decided before the settings were read")
        await settle { reconciledAfter }
        XCTAssertEqual(armedWhenDecided, false)
    }

    func testTurningNotificationsOnArmsRunningTimers() async throws {
        center.allow = false
        let id = try XCTUnwrap(timers.start(seconds: 300))
        await settle { self.alerts.permission == .off }
        XCTAssertFalse(alerts.isArmed(id))
        center.allow = true
        alerts.refresh()
        await settle { self.alerts.isArmed(id) }
        XCTAssertNotNil(center.pending[id.uuidString])
    }

    func testWithNotificationsOffTimersAreNotArmed() async throws {
        center.allow = false
        let id = try XCTUnwrap(timers.start(seconds: 300))
        await settle { self.alerts.permission == .off }
        XCTAssertTrue(center.pending.isEmpty)
        XCTAssertFalse(alerts.isArmed(id))
    }

    func testTimersCountDownFromTheClockAndRingOnce() throws {
        var rung: [KitchenTimer] = []
        timers.onFinish = { rung += $0 }
        let first = try XCTUnwrap(timers.start(seconds: 90))
        let second = try XCTUnwrap(timers.start(seconds: 600))
        XCTAssertEqual(timers.timers.map(\.number), [1, 2])
        XCTAssertEqual(timers.timers[1].genericLabel, "Timer 2")

        // Suspended for a while: the next reconcile catches up.
        clock.advance(95)
        timers.reconcile()
        XCTAssertEqual(rung.map(\.id), [first])
        XCTAssertEqual(timers.timers.first { $0.id == first }?.state, .finished)
        XCTAssertEqual(timers.timers.first { $0.id == second }?.secondsLeft(at: clock.now), 505)
        timers.reconcile()
        XCTAssertEqual(rung.count, 1)

        // An action on a timer that has run out finds it finished.
        clock.advance(600)
        timers.pause(second)
        XCTAssertEqual(timers.timers.first { $0.id == second }?.state, .finished)
        XCTAssertEqual(timers.ordered.first?.state, .finished)

        // One more minute brings a rung timer back.
        timers.addMinute(first)
        XCTAssertEqual(timers.timers.first { $0.id == first }?.state, .running)
        XCTAssertEqual(timers.timers.first { $0.id == first }?.secondsLeft(at: clock.now), 60)
    }
}

/// The cook session on a real keyed vault: planning, cooking, relock, and a
/// recipe that changes underneath (#182).
@MainActor
final class CookSessionTests: XCTestCase {
    private var directory: URL!
    private var vault: FondVault!
    private var library: LibraryModel!
    private var clock: TestClock!
    private var session: CookSessionModel!
    private var recipeID: String!

    private let text = """
        ---
        title: Rice
        servings: 2
        ---
        Rinse @rice{1%cup}.

        Simmer with @water{2%cups} for ~{18%minutes}.

        Rest for ~{5%minutes}.

        """

    override func setUp() async throws {
        directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("fond-cook-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        vault = try FondVault.open(dataDir: directory.path, key: Data(repeating: 6, count: 32))
        recipeID = try vault.importCookFile(fileName: "rice.cook", bytes: Data(text.utf8)).recipeId
        library = LibraryModel()
        library.attach(vault)
        await settle("the library") { self.library.phase == .ready }
        clock = TestClock()
        let clock = clock!
        session = CookSessionModel(clock: { clock.now })
    }

    override func tearDown() async throws {
        library.detach()
        vault?.close()
        try? FileManager.default.removeItem(at: directory)
    }

    private func plan() throws -> CookPlanDto { try XCTUnwrap(session.plan) }

    func testPlanThenCookStepByStepWithTheCardsScale() async throws {
        session.begin(recipeID: recipeID, scale: .toServings(servings: 4), smart: false, scene: "A")
        await session.load(using: library)
        var plan = try plan()
        XCTAssertEqual(plan.title, "Rice")
        XCTAssertEqual(plan.servings, "4")
        XCTAssertEqual(plan.startAt, CookSessionModel.seconds(clock.now))
        XCTAssertEqual(plan.serveAt - plan.startAt, 23 * 60)
        XCTAssertNil(plan.steps[0].start, "an untimed step never gets a time")
        XCTAssertEqual(plan.steps[1].ingredients.map(\.quantity), ["4"])
        XCTAssertTrue(session.canStart(in: library))

        // A serve time: Start waits for the matching plan.
        let dinner = clock.now.addingTimeInterval(3 * 3600)
        session.setServe(.at(dinner))
        XCTAssertFalse(session.canStart(in: library))
        await session.load(using: library)
        plan = try self.plan()
        XCTAssertEqual(plan.serveAt, CookSessionModel.seconds(dinner))
        XCTAssertTrue(session.canStart(in: library))

        session.start(in: library)
        XCTAssertEqual(session.phase, .cooking(step: 0))
        session.back()
        XCTAssertEqual(session.phase, .cooking(step: 0))
        session.next()
        session.next()
        session.next()
        XCTAssertEqual(session.phase, .finished)
    }

    func testRelockKeepsTheCookAndTimersButNoRecipeText() async throws {
        session.begin(recipeID: recipeID, scale: nil, smart: false, scene: "A")
        await session.load(using: library)
        session.start(in: library)
        await session.load(using: library)
        session.next()
        let step = try plan().steps[1]
        session.startTimer(step: step.index, timer: 0, seconds: try XCTUnwrap(step.timers[0].seconds))
        // The same step timer isn't started twice.
        session.startTimer(step: step.index, timer: 0, seconds: 60)
        XCTAssertEqual(session.timers.timers.count, 1)
        let timer = session.timers.timers[0]
        XCTAssertEqual(session.label(for: timer), "Step 2")

        library.detach()
        session.dropPlanForLock()
        XCTAssertNil(session.plan)
        XCTAssertEqual(session.recipeID, recipeID)
        XCTAssertEqual(session.phase, .cooking(step: 1))
        XCTAssertTrue(session.presented)
        XCTAssertEqual(session.ownerScene, "A")
        XCTAssertEqual(session.label(for: timer), "Timer 1")
        XCTAssertEqual(session.timers.timers.count, 1)

        // After unlock the cook comes back where it was.
        library.attach(vault)
        await settle("the library") { self.library.phase == .ready }
        await session.load(using: library)
        XCTAssertEqual(try plan().steps.count, 3)
        XCTAssertEqual(session.phase, .cooking(step: 1))
        XCTAssertEqual(session.label(for: timer), "Step 2")
    }

    func testARecipeEditedOrDeletedWhileCookingIsNeverSilentlyReplaced() async throws {
        session.begin(recipeID: recipeID, scale: nil, smart: false, scene: nil)
        await session.load(using: library)
        session.start(in: library)
        await session.load(using: library)
        let revision = try plan().revision
        _ = try vault.saveRecipeText(id: recipeID, baseRev: revision, text: "Toast @bread{}.\n")
        await session.load(using: library)
        guard case .changed = session.planState else { return XCTFail("expected changed") }
        session.startOver()
        await session.load(using: library)
        XCTAssertEqual(try plan().steps.count, 1)
        XCTAssertEqual(session.phase, .plan)

        session.start(in: library)
        _ = try vault.deleteRecipe(id: recipeID)
        await session.load(using: library)
        guard case .missing = session.planState else { return XCTFail("expected missing") }
        session.end()
        XCTAssertFalse(session.isActive)
    }

    func testALateResultForAnotherSceneOrRecipeIsDropped() async throws {
        session.begin(recipeID: recipeID, scale: nil, smart: false, scene: "A")
        let load = Task { await session.load(using: library) }
        // Let the load run up to its vault call (it then waits for the main
        // actor, which this test holds until its next await).
        for _ in 0..<100 where !session.reloading { await Task.yield() }
        XCTAssertTrue(session.reloading)
        // Another scene takes the cook over before the plan arrives.
        session.claim(scene: "B")
        await load.value
        XCTAssertNil(session.plan)
        await session.load(using: library)
        XCTAssertNotNil(session.plan)

        let late = Task { await session.load(using: library) }
        // Let the load run up to its vault call (it then waits for the main
        // actor, which this test holds until its next await).
        for _ in 0..<100 where !session.reloading { await Task.yield() }
        XCTAssertTrue(session.reloading)
        session.end()
        await late.value
        XCTAssertNil(session.plan)
        XCTAssertFalse(session.isActive)
    }

    func testALibraryChangeHoldsStartUntilThePlanIsReadAgain() async throws {
        session.begin(recipeID: recipeID, scale: nil, smart: false, scene: nil)
        await session.load(using: library)
        XCTAssertTrue(session.canStart(in: library))
        // Edited in another window.
        let revision = try plan().revision
        _ = try vault.saveRecipeText(id: recipeID, baseRev: revision, text: text + "\nServe.\n")
        library.reloadAll()
        XCTAssertFalse(session.canStart(in: library))
        await session.load(using: library)
        XCTAssertEqual(try plan().steps.count, 4)
        XCTAssertTrue(session.canStart(in: library))
    }

    func testAChangedScaleOrAnEmptyRecipeCantStart() async throws {
        session.begin(recipeID: recipeID, scale: nil, smart: false, scene: nil)
        await session.load(using: library)
        XCTAssertTrue(session.canStart(in: library))
        // The card was rescaled before Start: the plan must be read again.
        session.begin(recipeID: recipeID, scale: .toServings(servings: 6), smart: false, scene: nil)
        XCTAssertFalse(session.canStart(in: library))
        await session.load(using: library)
        XCTAssertEqual(try plan().servings, "6")
        XCTAssertTrue(session.canStart(in: library))

        let empty = try vault.importCookFile(fileName: "toast.cook", bytes: Data("---\ntitle: Toast\n---\n".utf8))
        session.end()
        session.begin(recipeID: empty.recipeId, scale: nil, smart: false, scene: nil)
        await session.load(using: library)
        XCTAssertEqual(try plan().steps.count, 0)
        XCTAssertFalse(session.canStart(in: library))
        session.start(in: library)
        XCTAssertEqual(session.phase, .plan)
    }

    func testTheCardsScaleBecomesAFactor() {
        XCTAssertNil(CookSessionModel.factor(nil, originalServings: 2))
        XCTAssertEqual(
            CookSessionModel.factor(.init(servings: 4, factor: 1, smart: false), originalServings: 2),
            .toServings(servings: 4))
        XCTAssertNil(CookSessionModel.factor(.init(servings: 2, factor: 1, smart: true), originalServings: 2))
        XCTAssertEqual(
            CookSessionModel.factor(.init(servings: nil, factor: 1.5, smart: false), originalServings: nil),
            .multiplier(value: 1.5))
    }
}
