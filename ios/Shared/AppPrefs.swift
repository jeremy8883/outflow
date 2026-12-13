import Foundation
import Security

/// App-wide config shared by the WebView shell and (later) the widget:
/// - `baseUrl`: the server URL (e.g. https://outflow.example.com). Entered
///   on first run.
/// - `accessToken`: the login token. The WebView itself authenticates with a
///   cookie (persisted by the default WKWebsiteDataStore), but the widget will
///   make its own HTTP calls, so the web login hands the token to native via
///   the JS bridge (see `WebView`'s message handler) and we stash it in the
///   Keychain (`TokenKeychain`), shared with the widget via the App Group.
///
/// Everything else lives in the App Group's UserDefaults so the widget
/// extension can read it too. Nonisolated (UserDefaults and the Keychain are
/// thread-safe): the widget's timeline provider reads it off the main actor.
nonisolated final class AppPrefs {
    static let shared = AppPrefs()

    static let appGroupId = "group.net.jeremycasey.Outflow"

    /// The shared suite (used by `WidgetStore` too). The `.standard` fallback
    /// only triggers when the App Group entitlement is missing — better a
    /// widget that can't see the login than an app that crashes.
    static let groupDefaults: UserDefaults = UserDefaults(suiteName: appGroupId) ?? .standard

    private let defaults = AppPrefs.groupDefaults

    private init() {
        // One-time migration: phase 1 stored these in the standard defaults,
        // before the App Group existed.
        if defaults.string(forKey: Self.keyBaseUrl) == nil,
           let old = UserDefaults.standard.string(forKey: Self.keyBaseUrl) {
            defaults.set(old, forKey: Self.keyBaseUrl)
            defaults.set(UserDefaults.standard.stringArray(forKey: Self.keyHostHistory), forKey: Self.keyHostHistory)
        }
        migrateLegacyToken()
    }

    var baseUrl: String? {
        get { defaults.string(forKey: Self.keyBaseUrl) }
        set {
            let normalized = HostHistory.normalize(newValue)
            defaults.set(normalized.isEmpty ? nil : normalized, forKey: Self.keyBaseUrl)
            // Every host ever connected to feeds the server-URL dropdown, so
            // switching between servers (e.g. a LAN dev box) is a tap.
            hostHistory = HostHistory.add(hostHistory, normalized)
        }
    }

    /// Past server URLs, most recent first (see `HostHistory`).
    private(set) var hostHistory: [String] {
        get { defaults.stringArray(forKey: Self.keyHostHistory) ?? [] }
        set { defaults.set(newValue, forKey: Self.keyHostHistory) }
    }

    var accessToken: String? {
        get { TokenKeychain.read() ?? migrateLegacyToken() }
        set {
            TokenKeychain.write(newValue)
            removeLegacyToken()
        }
    }

    /// Earlier builds kept the token in plain UserDefaults (the group suite,
    /// and phase 1's standard defaults). Move it into the Keychain, then
    /// scrub both copies — but only once the Keychain holds one: the write
    /// fails before first unlock (a widget refresh after reboot), and losing
    /// the token there would sign the widget out. Returns the legacy token.
    @discardableResult
    private func migrateLegacyToken() -> String? {
        guard let legacy = defaults.string(forKey: Self.keyToken)
            ?? UserDefaults.standard.string(forKey: Self.keyToken)
        else { return nil }
        if TokenKeychain.read() != nil || TokenKeychain.write(legacy) {
            removeLegacyToken()
        }
        return legacy
    }

    private func removeLegacyToken() {
        defaults.removeObject(forKey: Self.keyToken)
        UserDefaults.standard.removeObject(forKey: Self.keyToken)
    }

    /// The opt-in app lock (Security toggle in app settings): Face ID /
    /// passcode on cold start and after >1 min in the background. Only ever
    /// set after a successful confirm prompt — see `AppSettingsView`.
    var appLockEnabled: Bool {
        get { defaults.bool(forKey: Self.keyAppLock) }
        set { defaults.set(newValue, forKey: Self.keyAppLock) }
    }

    private static let keyBaseUrl = "base_url"
    private static let keyHostHistory = "host_history"
    private static let keyToken = "access_token"
    private static let keyAppLock = "app_lock_enabled"
}

/// The session token's Keychain item. The access group is the App Group id —
/// on iOS an app's App Groups double as Keychain access groups, so the app
/// and the widget extension share the item with no extra entitlement (and no
/// Team-ID prefix to resolve at runtime). AfterFirstUnlock so the widget can
/// refresh while the phone is locked; ThisDeviceOnly so it never travels in a
/// backup or to a new device (log in again there).
nonisolated enum TokenKeychain {
    private static let service = "net.jeremycasey.Outflow.session"
    private static let account = "access_token"

    private static var query: [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecAttrAccessGroup as String: AppPrefs.appGroupId,
        ]
    }

    static func read() -> String? {
        var lookup = query
        lookup[kSecReturnData as String] = true
        lookup[kSecMatchLimit as String] = kSecMatchLimitOne
        var item: CFTypeRef?
        guard SecItemCopyMatching(lookup as CFDictionary, &item) == errSecSuccess,
              let data = item as? Data
        else { return nil }
        return String(data: data, encoding: .utf8)
    }

    /// Replaces the stored token; nil (sign-out) just deletes it. Returns
    /// whether the Keychain now holds `token`.
    @discardableResult
    static func write(_ token: String?) -> Bool {
        SecItemDelete(query as CFDictionary)
        guard let token, let data = token.data(using: .utf8) else { return true }
        var item = query
        item[kSecValueData as String] = data
        item[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        return SecItemAdd(item as CFDictionary, nil) == errSecSuccess
    }
}
