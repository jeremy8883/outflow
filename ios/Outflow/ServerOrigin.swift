import Foundation

/// Origin checks against the configured server URL (`AppPrefs.baseUrl`) — the
/// one host the WebView, the JS bridge and deep links are allowed to talk to.
/// Pure so it's unit-testable. Mirrors the Android `ServerOrigin`.
nonisolated enum ServerOrigin {
    /// `scheme://host:port`, lowercased, default ports filled in; nil unless
    /// http(s) with a host. Port 0 means "default" (WKSecurityOrigin's
    /// convention, and URL's nil).
    static func key(scheme: String?, host: String?, port: Int?) -> String? {
        guard let scheme = scheme?.lowercased(), scheme == "http" || scheme == "https",
              let host = host?.lowercased(), !host.isEmpty
        else { return nil }
        let explicit = port.flatMap { $0 == 0 ? nil : $0 }
        return "\(scheme)://\(host):\(explicit ?? (scheme == "https" ? 443 : 80))"
    }

    /// The origin key of `url`. A `blob:` URL is judged by the origin it
    /// wraps (the SPA's own object URLs).
    static func of(_ url: URL?) -> String? {
        guard var url else { return nil }
        if url.scheme?.lowercased() == "blob",
           let inner = URL(string: String(url.absoluteString.dropFirst("blob:".count))) {
            url = inner
        }
        return key(scheme: url.scheme, host: url.host(), port: url.port)
    }

    /// True when `url` is on the same scheme+host+port as `baseUrl`. Anything
    /// unparseable on either side is NOT same-origin.
    static func matches(_ url: URL?, baseUrl: String?) -> Bool {
        guard let base = of(baseUrl.flatMap { URL(string: $0) }) else { return false }
        return of(url) == base
    }

    /// True when `url` would send traffic unencrypted to a host that isn't on
    /// the LAN: `http://` to anything but localhost / a private IPv4 / a
    /// `.local`-style name. Cleartext stays allowed in web content (LAN dev
    /// boxes need it); this just drives a warning under the server-URL field.
    static func isInsecurePublic(_ url: String) -> Bool {
        let trimmed = url.trimmingCharacters(in: .whitespacesAndNewlines)
        guard trimmed.lowercased().hasPrefix("http://"),
              let host = URL(string: trimmed)?.host()?.lowercased(), !host.isEmpty
        else { return false } // https, or not a URL yet (mid-typing)
        return !isPrivateHost(host)
    }

    private static func isPrivateHost(_ host: String) -> Bool {
        if host == "localhost" || host == "::1" || host == "[::1]" { return true }
        if [".local", ".lan", ".home.arpa", ".internal"].contains(where: { host.hasSuffix($0) }) {
            return true
        }
        let parts = host.split(separator: ".", omittingEmptySubsequences: false)
        let octets = parts.compactMap { Int($0) }
        guard parts.count == 4, octets.count == 4, octets.allSatisfy({ (0...255).contains($0) })
        else { return false }
        let (a, b) = (octets[0], octets[1])
        return a == 10 || a == 127
            || (a == 172 && (16...31).contains(b))
            || (a == 192 && b == 168)
            || (a == 169 && b == 254)
    }
}

/// Widget taps arrive as `outflow://widget/<path>?<query>` — and any app or
/// web page can open an `outflow://` URL, so only a plain in-app path on the
/// configured server is ever followed.
nonisolated enum DeepLink {
    /// The SPA path+query carried by a widget URL, or nil when it isn't one:
    /// scheme `outflow`, host `widget`, a path starting with exactly one "/".
    static func path(from url: URL) -> String? {
        guard url.scheme?.lowercased() == "outflow", url.host()?.lowercased() == "widget",
              url.user() == nil, url.port == nil,
              let components = URLComponents(url: url, resolvingAgainstBaseURL: false)
        else { return nil }
        var path = components.percentEncodedPath
        if let query = components.percentEncodedQuery { path += "?\(query)" }
        return isPlainPath(path) ? path : nil
    }

    /// The URL to load for `path` under `baseUrl`, or nil unless `path` is a
    /// plain in-app path (one leading "/", no backslashes, whitespace or
    /// control characters) AND the built URL still lands on `baseUrl`'s
    /// origin — so "@evil.com/x" or ".evil.com/" can't re-point the host. A
    /// base with a path prefix (`https://host/outflow`) keeps it.
    static func resolve(baseUrl: String, path: String) -> URL? {
        guard isPlainPath(path),
              let url = URL(string: HostHistory.normalize(baseUrl) + path),
              ServerOrigin.matches(url, baseUrl: baseUrl)
        else { return nil }
        return url
    }

    private static func isPlainPath(_ path: String) -> Bool {
        path.hasPrefix("/") && !path.hasPrefix("//")
            && !path.unicodeScalars.contains {
                $0 == "\\" || CharacterSet.controlCharacters.contains($0)
                    || CharacterSet.whitespacesAndNewlines.contains($0)
            }
    }
}
