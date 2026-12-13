import LocalAuthentication
import SwiftUI

/// Runtime side of the app lock (the pure decisions live in
/// `AppLockPolicy`): owns the lock state, feeds the policy scene-phase
/// transitions, and runs the Face ID / passcode prompt. The framework
/// `LAContext` with `.deviceOwnerAuthentication` is the counterpart of
/// Android's `BiometricPrompt` + device-credential fallback.
@Observable
final class AppLockController {
    private(set) var isLocked: Bool
    private var policy: AppLockPolicy
    private var authInProgress = false

    /// Read live so flipping the settings toggle takes effect without a
    /// relaunch (turning it ON still only locks from the next cold start /
    /// backgrounding — the user is obviously present right now).
    var enabled: Bool { AppPrefs.shared.appLockEnabled }

    init() {
        let locked = AppPrefs.shared.appLockEnabled
        policy = AppLockPolicy(lockedAtStart: locked)
        isLocked = locked
    }

    func scenePhaseChanged(_ phase: ScenePhase) {
        guard enabled else { return }
        switch phase {
        case .background:
            policy.enteredBackground(now: Self.monotonicNowMillis())
        case .active:
            policy.enteredForeground(now: Self.monotonicNowMillis())
            isLocked = policy.isLocked
        default:
            // .inactive (shade pulls, system prompts, app-switcher peeks)
            // never counts as backgrounding — Android's activity-hop rule.
            break
        }
    }

    /// Show the system unlock prompt (no-op while one is already up, so the
    /// lock screen's auto-prompt and its button can't stack sheets). Failure
    /// or cancel just stays locked — the button retries.
    func requestUnlock() {
        guard isLocked, !authInProgress else { return }
        authInProgress = true
        Task {
            defer { authInProgress = false }
            if (try? await Self.deviceAuth(reason: "Unlock Outflow")) == true {
                policy.unlocked()
                isLocked = false
            }
        }
    }

    /// One system prompt, biometrics with passcode fallback. Throws with a
    /// readable message when it can't run at all (e.g. no passcode set) —
    /// the settings toggle surfaces that.
    static func deviceAuth(reason: String) async throws -> Bool {
        try await LAContext().evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason)
    }

    /// Milliseconds on a clock that keeps counting through device sleep —
    /// `mach_continuous_time`, the analogue of Android's `elapsedRealtime`.
    /// (`mach_absolute_time`/`Date` won't do: the first pauses while the
    /// phone sleeps in a pocket, the second follows clock changes.)
    static func monotonicNowMillis() -> Int64 {
        var timebase = mach_timebase_info_data_t()
        mach_timebase_info(&timebase)
        let nanos = mach_continuous_time() * UInt64(timebase.numer) / UInt64(timebase.denom)
        return Int64(nanos / 1_000_000)
    }
}

/// The opaque screen composed OVER the live WebView while locked — the page
/// (and any widget deep-link navigation) stays alive underneath, exactly the
/// Android `LockScreen` arrangement.
struct LockScreenView: View {
    let onUnlock: () -> Void

    var body: some View {
        ZStack {
            Color(.systemBackground).ignoresSafeArea()
            VStack(spacing: 16) {
                Image(systemName: "lock.fill")
                    .font(.system(size: 40))
                    .foregroundStyle(.secondary)
                Text("Outflow is locked")
                    .font(.title3.bold())
                Button("Unlock", action: onUnlock)
                    .buttonStyle(.borderedProminent)
            }
        }
        // Prompt straight away on cold start; a cancel leaves the button.
        .onAppear(perform: onUnlock)
    }
}

/// Blank cover shown the moment the app leaves the foreground while the lock
/// is enabled, so the app-switcher snapshot never shows balances — the
/// counterpart of Android's recents-thumbnail suppression.
struct PrivacyCover: View {
    var body: some View {
        ZStack {
            Color(.systemBackground).ignoresSafeArea()
            Image(systemName: "lock.fill")
                .font(.system(size: 40))
                .foregroundStyle(.tertiary)
        }
    }
}
