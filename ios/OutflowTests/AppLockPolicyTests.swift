import Testing
@testable import Outflow

/// Port of the Android `AppLockPolicyTest` (JVM) — the same behaviors, on
/// the ScenePhase-shaped API. Timestamps are arbitrary monotonic millis.
struct AppLockPolicyTests {
    private let grace = AppLockPolicy.graceMillis

    @Test func coldStartIsLocked() {
        #expect(AppLockPolicy(lockedAtStart: true).isLocked)
    }

    @Test func unlockClearsTheLock() {
        var p = AppLockPolicy(lockedAtStart: true)
        p.unlocked()
        #expect(!p.isLocked)
    }

    @Test func quickHopStaysUnlocked() {
        var p = AppLockPolicy(lockedAtStart: true)
        p.unlocked()
        p.enteredBackground(now: 1_000)
        p.enteredForeground(now: 1_000 + grace) // exactly the grace — ">1 min", not "≥"
        #expect(!p.isLocked)
    }

    @Test func longBackgroundRelocks() {
        var p = AppLockPolicy(lockedAtStart: true)
        p.unlocked()
        p.enteredBackground(now: 1_000)
        p.enteredForeground(now: 1_000 + grace + 1)
        #expect(p.isLocked)
    }

    @Test func graceWindowRestartsAfterEachReturn() {
        var p = AppLockPolicy(lockedAtStart: true)
        p.unlocked()
        // Two back-to-back short hops must not accumulate into a relock.
        p.enteredBackground(now: 1_000)
        p.enteredForeground(now: 40_000)
        p.enteredBackground(now: 41_000)
        p.enteredForeground(now: 80_000)
        #expect(!p.isLocked)
    }

    @Test func doubleBackgroundKeepsTheEarliestTimestamp() {
        var p = AppLockPolicy(lockedAtStart: true)
        p.unlocked()
        p.enteredBackground(now: 1_000)
        p.enteredBackground(now: 50_000) // spurious second event
        p.enteredForeground(now: 1_000 + grace + 1)
        #expect(p.isLocked)
    }

    @Test func lockedStaysLockedThroughAQuickHop() {
        var p = AppLockPolicy(lockedAtStart: true)
        p.enteredBackground(now: 1_000)
        p.enteredForeground(now: 2_000)
        #expect(p.isLocked)
    }

    @Test func disabledStartIsUnlockedUntilToldOtherwise() {
        let p = AppLockPolicy(lockedAtStart: false)
        #expect(!p.isLocked)
    }
}
