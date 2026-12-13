package net.jeremycasey.outflow.lock

import android.app.Activity
import android.content.Context
import android.hardware.biometrics.BiometricManager
import android.hardware.biometrics.BiometricPrompt
import android.os.CancellationSignal

/**
 * Thin wrapper over the framework BiometricPrompt. Deliberately not the
 * androidx.biometric library: that one requires a FragmentActivity (our
 * screens are ComponentActivity) and would be a new dependency; the platform
 * API needs neither, and minSdk 31 puts setAllowedAuthenticators (API 30)
 * unconditionally in reach.
 */
object BiometricUnlock {
    // Fingerprint first, device PIN/pattern/password as the fallback — which
    // is also what runs on a device with no enrolled biometrics.
    private const val AUTHENTICATORS =
        BiometricManager.Authenticators.BIOMETRIC_STRONG or
            BiometricManager.Authenticators.DEVICE_CREDENTIAL

    /** Whether the device can enforce the lock at all (some screen lock is
     *  set up). Gates the settings toggle. */
    fun available(context: Context): Boolean =
        context.getSystemService(BiometricManager::class.java)
            ?.canAuthenticate(AUTHENTICATORS) == BiometricManager.BIOMETRIC_SUCCESS

    /**
     * Shows the system unlock sheet. [onResult] gets true on success, false
     * on error or dismissal. A single failed fingerprint read keeps the sheet
     * open and reports nothing, so it isn't a callback case.
     */
    fun show(activity: Activity, title: String, onResult: (Boolean) -> Unit) {
        // DEVICE_CREDENTIAL forbids a negative button — dismissal arrives as
        // an authentication error instead.
        val prompt = BiometricPrompt.Builder(activity)
            .setTitle(title)
            .setAllowedAuthenticators(AUTHENTICATORS)
            .build()
        prompt.authenticate(
            CancellationSignal(),
            activity.mainExecutor,
            object : BiometricPrompt.AuthenticationCallback() {
                override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                    onResult(true)
                }

                override fun onAuthenticationError(errorCode: Int, errString: CharSequence?) {
                    onResult(false)
                }
            },
        )
    }
}
