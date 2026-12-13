package net.jeremycasey.outflow.lock

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

private const val GRACE = AppLockPolicy.GRACE_MS

class AppLockPolicyTest {
    @Test
    fun disabledPrefNeverLocks() {
        val policy = AppLockPolicy()
        policy.activityStarted(0)
        assertFalse(policy.isLocked(enabled = false))
    }

    @Test
    fun coldStartIsLocked() {
        val policy = AppLockPolicy()
        policy.activityStarted(0)
        assertTrue(policy.isLocked(enabled = true))
    }

    @Test
    fun unlockClearsTheLock() {
        val policy = AppLockPolicy()
        policy.activityStarted(0)
        policy.noteUnlocked()
        assertFalse(policy.isLocked(enabled = true))
    }

    @Test
    fun quickBackgroundHopStaysUnlocked() {
        val policy = AppLockPolicy()
        policy.activityStarted(0)
        policy.noteUnlocked()
        policy.activityStopped(1_000)
        policy.activityStarted(1_000 + GRACE) // exactly the grace period away
        assertFalse(policy.isLocked(enabled = true))
    }

    @Test
    fun longBackgroundRelocks() {
        val policy = AppLockPolicy()
        policy.activityStarted(0)
        policy.noteUnlocked()
        policy.activityStopped(1_000)
        policy.activityStarted(1_001 + GRACE)
        assertTrue(policy.isLocked(enabled = true))
    }

    @Test
    fun backgroundWhileStillLockedStaysLocked() {
        val policy = AppLockPolicy()
        policy.activityStarted(0)
        policy.activityStopped(1_000)
        policy.activityStarted(2_000)
        assertTrue(policy.isLocked(enabled = true))
    }

    /** Main → Settings: the new activity starts before the old one stops, so
     *  the count never hits zero and the hop must not read as backgrounding —
     *  however long the user stays on the second screen. */
    @Test
    fun activityHopIsNotBackgrounding() {
        val policy = AppLockPolicy()
        policy.activityStarted(0)
        policy.noteUnlocked()
        policy.activityStarted(10) // settings opens…
        policy.activityStopped(20) // …then main stops
        policy.activityStarted(10 * GRACE) // long dwell; main restarts…
        policy.activityStopped(10 * GRACE + 10) // …then settings stops
        assertFalse(policy.isLocked(enabled = true))
    }

    @Test
    fun relockCycleRepeats() {
        val policy = AppLockPolicy()
        policy.activityStarted(0)
        policy.noteUnlocked()
        policy.activityStopped(1_000)
        policy.activityStarted(2_000 + GRACE)
        assertTrue(policy.isLocked(enabled = true))
        policy.noteUnlocked()
        assertFalse(policy.isLocked(enabled = true))
        policy.activityStopped(3_000 + GRACE)
        policy.activityStarted(5_000 + 2 * GRACE)
        assertTrue(policy.isLocked(enabled = true))
    }
}
