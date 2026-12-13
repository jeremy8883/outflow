import Foundation

/// List logic for the remembered-servers dropdown: every host the app has ever
/// connected to (e.g. the production server vs. a LAN dev box), most recent
/// first, deduped, capped. Pure so it's unit-testable; persistence lives in
/// `AppPrefs.hostHistory`. Mirrors the Android `HostHistory` object.
nonisolated enum HostHistory {
    static let maxCount = 8

    /// The normalization shared with `AppPrefs.baseUrl`: trimmed, no trailing
    /// slashes. Nil/blank normalizes to "".
    static func normalize(_ url: String?) -> String {
        var host = (url ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        while host.hasSuffix("/") { host.removeLast() }
        return host
    }

    /// Returns `history` with `url` promoted to the front; blank is a no-op.
    static func add(_ history: [String], _ url: String?) -> [String] {
        let host = normalize(url)
        if host.isEmpty { return history }
        return Array(([host] + history.filter { $0 != host }).prefix(maxCount))
    }
}
