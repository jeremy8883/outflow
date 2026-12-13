package net.jeremycasey.outflow

import java.net.URI

/**
 * Origin checks against the configured server URL ([AppPrefs.baseUrl]) — the
 * one host the WebView, the JS bridge and deep links are allowed to talk to.
 * Pure (java.net.URI, not android.net.Uri) so it's JVM-testable.
 */
object ServerOrigin {
    /** `scheme://host:port`, lowercased, default ports filled in; null when
     *  [url] doesn't parse to an http(s) URL with a host. A `blob:` URL is
     *  judged by the origin it wraps (the SPA's own object URLs). */
    fun of(url: String?): String? {
        val raw = url?.trim()?.removePrefix("blob:") ?: return null
        val uri = runCatching { URI(raw) }.getOrNull() ?: return null
        val scheme = uri.scheme?.lowercase() ?: return null
        if (scheme != "http" && scheme != "https") return null
        val host = uri.host?.lowercase()?.takeIf { it.isNotEmpty() } ?: return null
        val port = if (uri.port != -1) uri.port else if (scheme == "https") 443 else 80
        return "$scheme://$host:$port"
    }

    /** True when [url] is on the same scheme+host+port as [baseUrl]. Anything
     *  unparseable on either side is NOT same-origin. */
    fun matches(url: String?, baseUrl: String?): Boolean {
        val base = of(baseUrl) ?: return false
        return of(url) == base
    }

    /**
     * True when [url] would send traffic unencrypted to a host that isn't on
     * the LAN: `http://` to anything but localhost / a private IPv4 / a
     * `.local`-style name. Cleartext stays allowed (LAN dev boxes need it);
     * this just drives a warning under the server-URL field.
     */
    fun isInsecurePublic(url: String?): Boolean {
        val trimmed = url?.trim().orEmpty()
        if (!trimmed.startsWith("http://", ignoreCase = true)) return false
        val host = runCatching { URI(trimmed).host }.getOrNull()?.lowercase()
            ?: return false // not a URL yet (mid-typing) — nothing to warn about
        return !isPrivateHost(host)
    }

    private fun isPrivateHost(host: String): Boolean {
        if (host == "localhost" || host == "[::1]") return true
        if (PRIVATE_SUFFIXES.any { host.endsWith(it) }) return true
        val octets = host.split('.').map { it.toIntOrNull() ?: return false }
        if (octets.size != 4 || octets.any { it !in 0..255 }) return false
        val (a, b) = octets
        return a == 10 || a == 127 ||
            (a == 172 && b in 16..31) ||
            (a == 192 && b == 168) ||
            (a == 169 && b == 254)
    }

    private val PRIVATE_SUFFIXES = listOf(".local", ".lan", ".home.arpa", ".internal")
}

/** Deep links (notification/widget taps) arrive as a path+query in an intent
 *  extra — and MainActivity is exported, so any app can send one. */
object DeepLink {
    /**
     * The URL to load for [path] under [baseUrl], or null when it's not a
     * plain in-app path: it must start with exactly one "/" (no "//"
     * protocol-relative trick, no backslashes or control characters), and the
     * built URL must still land on [baseUrl]'s origin — so "@evil.com/x" or
     * ".evil.com/" can't re-point the host. A base with a path prefix
     * (`https://host/outflow`) keeps it.
     */
    fun resolve(baseUrl: String?, path: String?): String? {
        if (baseUrl.isNullOrBlank() || path.isNullOrEmpty()) return null
        if (!path.startsWith("/") || path.startsWith("//")) return null
        if (path.any { it == '\\' || it.isISOControl() || it.isWhitespace() }) return null
        val url = baseUrl.trim().trimEnd('/') + path
        return url.takeIf { ServerOrigin.matches(it, baseUrl) }
    }
}
