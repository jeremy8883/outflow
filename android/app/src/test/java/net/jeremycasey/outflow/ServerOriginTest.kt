package net.jeremycasey.outflow

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class DeepLinkTest {
    private val base = "https://outflow.example.com"

    @Test
    fun plainPathResolves() {
        assertEquals(
            "https://outflow.example.com/transactions?category=none",
            DeepLink.resolve(base, "/transactions?category=none"),
        )
    }

    @Test
    fun widgetRangeLinkResolves() {
        assertEquals(
            "https://outflow.example.com/transactions?account=3&range=2026-12-01_2026-12-31",
            DeepLink.resolve(base, "/transactions?account=3&range=2026-12-01_2026-12-31"),
        )
    }

    @Test
    fun hostEscapesAreRejected() {
        assertNull(DeepLink.resolve(base, "@evil.com"))
        assertNull(DeepLink.resolve(base, "@evil.com/x"))
        assertNull(DeepLink.resolve(base, ".evil.com/"))
        assertNull(DeepLink.resolve(base, "//evil.com"))
        assertNull(DeepLink.resolve(base, "/\\evil.com"))
        assertNull(DeepLink.resolve(base, ":8443/x"))
        assertNull(DeepLink.resolve(base, "/\t/evil.com"))
        assertNull(DeepLink.resolve(base, ""))
        assertNull(DeepLink.resolve(base, null))
    }

    @Test
    fun basePathPrefixIsKept() {
        assertEquals(
            "https://h.example.com/outflow/transactions",
            DeepLink.resolve("https://h.example.com/outflow/", "/transactions"),
        )
    }

    @Test
    fun lanBaseWithPortResolves() {
        assertEquals(
            "http://192.168.1.5:3847/transactions",
            DeepLink.resolve("http://192.168.1.5:3847", "/transactions"),
        )
    }

    @Test
    fun unusableBaseRejects() {
        assertNull(DeepLink.resolve(null, "/transactions"))
        assertNull(DeepLink.resolve("outflow.example.com", "/transactions"))
    }
}

class ServerOriginTest {
    private val base = "https://outflow.example.com"

    @Test
    fun sameOriginMatches() {
        assertTrue(ServerOrigin.matches("https://outflow.example.com/transactions?x=1", base))
        assertTrue(ServerOrigin.matches("https://OUTFLOW.example.com:443/", base))
        assertTrue(ServerOrigin.matches("blob:https://outflow.example.com/1234-abcd", base))
    }

    @Test
    fun otherOriginsDoNotMatch() {
        assertFalse(ServerOrigin.matches("https://evil.com/", base))
        assertFalse(ServerOrigin.matches("http://outflow.example.com/", base))
        assertFalse(ServerOrigin.matches("https://outflow.example.com:8443/", base))
        assertFalse(ServerOrigin.matches("https://outflow.example.com.evil.com/", base))
        assertFalse(ServerOrigin.matches("https://outflow.example.com@evil.com/", base))
        assertFalse(ServerOrigin.matches("intent://x#Intent;end", base))
        assertFalse(ServerOrigin.matches("javascript:alert(1)", base))
        assertFalse(ServerOrigin.matches(null, base))
        assertFalse(ServerOrigin.matches(base, null))
    }

    @Test
    fun cleartextToPublicHostWarns() {
        assertTrue(ServerOrigin.isInsecurePublic("http://outflow.example.com"))
        assertTrue(ServerOrigin.isInsecurePublic("http://8.8.8.8:3847"))
        assertTrue(ServerOrigin.isInsecurePublic("HTTP://172.32.0.1"))
    }

    @Test
    fun cleartextToLanHostIsFine() {
        assertFalse(ServerOrigin.isInsecurePublic("http://192.168.1.5:3847"))
        assertFalse(ServerOrigin.isInsecurePublic("http://10.0.0.2"))
        assertFalse(ServerOrigin.isInsecurePublic("http://172.20.1.1"))
        assertFalse(ServerOrigin.isInsecurePublic("http://localhost:3847"))
        assertFalse(ServerOrigin.isInsecurePublic("http://127.0.0.1"))
        assertFalse(ServerOrigin.isInsecurePublic("http://homeassistant.local:8099"))
    }

    @Test
    fun httpsAndPartialInputNeverWarn() {
        assertFalse(ServerOrigin.isInsecurePublic("https://outflow.example.com"))
        assertFalse(ServerOrigin.isInsecurePublic("http://"))
        assertFalse(ServerOrigin.isInsecurePublic("outflow.example.com"))
        assertFalse(ServerOrigin.isInsecurePublic(""))
    }
}
