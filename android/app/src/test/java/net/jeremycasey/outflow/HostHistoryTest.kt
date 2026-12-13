package net.jeremycasey.outflow

import org.junit.Assert.assertEquals
import org.junit.Test

class HostHistoryTest {
    @Test
    fun newHostGoesFirst() {
        assertEquals(
            listOf("http://192.168.1.5:3847", "https://a.example.com"),
            HostHistory.add(listOf("https://a.example.com"), "http://192.168.1.5:3847"),
        )
    }

    @Test
    fun revisitedHostMovesToFrontWithoutDuplicating() {
        assertEquals(
            listOf("https://a.example.com", "https://b.example.com"),
            HostHistory.add(listOf("https://b.example.com", "https://a.example.com"), "https://a.example.com"),
        )
    }

    @Test
    fun normalizesLikeBaseUrl() {
        assertEquals(
            listOf("https://a.example.com"),
            HostHistory.add(listOf("https://a.example.com"), "  https://a.example.com/  "),
        )
    }

    @Test
    fun blankIsIgnored() {
        val history = listOf("https://a.example.com")
        assertEquals(history, HostHistory.add(history, "   "))
        assertEquals(history, HostHistory.add(history, null))
    }

    @Test
    fun cappedAtMax() {
        val full = (1..HostHistory.MAX).map { "https://h$it.example.com" }
        val result = HostHistory.add(full, "https://new.example.com")
        assertEquals(HostHistory.MAX, result.size)
        assertEquals("https://new.example.com", result.first())
        assertEquals(full.dropLast(1), result.drop(1))
    }
}
