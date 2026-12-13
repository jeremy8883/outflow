import Testing
@testable import Outflow

/// Port of the Android `HostHistoryTest` (JVM) — same cases, same names.
struct HostHistoryTests {
    @Test func newHostGoesFirst() {
        #expect(
            HostHistory.add(["https://a.example.com"], "http://192.168.1.5:3847")
                == ["http://192.168.1.5:3847", "https://a.example.com"]
        )
    }

    @Test func revisitedHostMovesToFrontWithoutDuplicating() {
        #expect(
            HostHistory.add(["https://b.example.com", "https://a.example.com"], "https://a.example.com")
                == ["https://a.example.com", "https://b.example.com"]
        )
    }

    @Test func normalizesLikeBaseUrl() {
        #expect(
            HostHistory.add(["https://a.example.com"], "  https://a.example.com/  ")
                == ["https://a.example.com"]
        )
    }

    @Test func blankIsIgnored() {
        let history = ["https://a.example.com"]
        #expect(HostHistory.add(history, "   ") == history)
        #expect(HostHistory.add(history, nil) == history)
    }

    @Test func cappedAtMax() {
        let full = (1...HostHistory.maxCount).map { "https://h\($0).example.com" }
        let result = HostHistory.add(full, "https://new.example.com")
        #expect(result.count == HostHistory.maxCount)
        #expect(result.first == "https://new.example.com")
        #expect(Array(result.dropFirst()) == full.dropLast())
    }
}
