import Foundation

/// Pure lock-decision state machine behind the app lock — the iOS port of
/// the Android `AppLockPolicy`. Locked on cold start; relocks when the app
/// spent more than the grace window in the background. Timestamps are
/// milliseconds on a monotonic clock that keeps counting through device
/// sleep (`AppLockController.monotonicNowMillis`) — wall time would let a
/// clock change bypass the lock.
///
/// Android's version counts started activities so hops between its own
/// screens never read as backgrounding; the iOS analogue falls out of
/// ScenePhase for free — pull-down shades and system prompts only reach
/// `.inactive`, and this machine is fed `.background` transitions alone.
nonisolated struct AppLockPolicy {
    /// Relock after MORE than this long backgrounded (a quick app switch to
    /// check something else shouldn't cost a Face ID round-trip).
    static let graceMillis: Int64 = 60_000

    private(set) var isLocked: Bool
    private var backgroundedAt: Int64?

    /// Cold start is locked whenever the lock is enabled at all.
    init(lockedAtStart: Bool) {
        isLocked = lockedAtStart
    }

    /// A successful Face ID / passcode prompt.
    mutating func unlocked() {
        isLocked = false
        backgroundedAt = nil
    }

    mutating func enteredBackground(now: Int64) {
        // Keep the EARLIEST timestamp if backgrounded twice without a
        // foreground in between — the clock starts when the user left.
        if backgroundedAt == nil { backgroundedAt = now }
    }

    mutating func enteredForeground(now: Int64) {
        if let since = backgroundedAt, now - since > Self.graceMillis {
            isLocked = true
        }
        backgroundedAt = nil
    }
}
