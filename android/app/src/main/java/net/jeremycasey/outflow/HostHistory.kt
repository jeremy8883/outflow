package net.jeremycasey.outflow

/**
 * List logic for the remembered-servers dropdown: every host the app has ever
 * connected to (e.g. the production server vs. a LAN dev box), most recent
 * first, deduped, capped. Pure so it's JVM-testable; persistence lives in
 * [AppPrefs.hostHistory].
 */
object HostHistory {
    const val MAX = 8

    /** Returns [history] with [url] promoted to the front. Normalizes the same
     *  way as [AppPrefs.baseUrl] (trimmed, no trailing slash); blank is a no-op. */
    fun add(history: List<String>, url: String?): List<String> {
        val host = url?.trim()?.trimEnd('/').orEmpty()
        if (host.isEmpty()) return history
        return (listOf(host) + history.filter { it != host }).take(MAX)
    }
}
