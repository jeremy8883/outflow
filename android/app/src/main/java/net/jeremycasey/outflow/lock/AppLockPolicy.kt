package net.jeremycasey.outflow.lock

/**
 * When the opt-in app lock (see AppPrefs.appLockEnabled) demands an unlock:
 * on cold start, and again whenever the whole app has been in the background
 * for longer than the grace period — a quick app-switch doesn't re-prompt.
 *
 * "In the background" is tracked with a started-activity count rather than
 * any single activity's lifecycle: hopping between the app's activities fires
 * the new one's onStart before the old one's onStop, so the count never hits
 * zero and the hop (however long the user stays) can't read as backgrounding.
 *
 * Timestamps are caller-supplied [android.os.SystemClock.elapsedRealtime]
 * millis — monotonic, so changing the wall clock can't unlock the app — which
 * also keeps this class JVM-testable.
 */
open class AppLockPolicy(private val graceMs: Long = GRACE_MS) {
    private var startedCount = 0
    private var backgroundedAt: Long? = null
    private var unlocked = false

    fun activityStarted(nowMs: Long) {
        startedCount++
        if (startedCount == 1) {
            val since = backgroundedAt
            if (since != null && nowMs - since > graceMs) unlocked = false
            backgroundedAt = null
        }
    }

    fun activityStopped(nowMs: Long) {
        startedCount--
        if (startedCount == 0) backgroundedAt = nowMs
    }

    fun noteUnlocked() {
        unlocked = true
    }

    /** True when the gate should cover the screen. [enabled] is the pref,
     *  passed per-call so toggling it needs no state reset here. */
    fun isLocked(enabled: Boolean): Boolean = enabled && !unlocked

    companion object {
        const val GRACE_MS = 60_000L
    }
}

/** The process-wide instance shared by every gated activity. */
object AppLock : AppLockPolicy()
