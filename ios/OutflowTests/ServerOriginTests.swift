import Foundation
import Testing
@testable import Outflow

/// Port of the Android `DeepLinkTest` / `ServerOriginTest` (JVM), plus the
/// iOS-only widget-URL parsing.
struct DeepLinkTests {
    private let base = "https://outflow.example.com"

    @Test func plainPathResolves() {
        #expect(
            DeepLink.resolve(baseUrl: base, path: "/transactions?category=none")?.absoluteString
                == "https://outflow.example.com/transactions?category=none"
        )
    }

    @Test func hostEscapesAreRejected() {
        for path in ["@evil.com", "@evil.com/x", ".evil.com/", "//evil.com", "/\\evil.com", ":8443/x", "/\t/evil.com", ""] {
            #expect(DeepLink.resolve(baseUrl: base, path: path) == nil, "\(path)")
        }
    }

    @Test func basePathPrefixIsKept() {
        #expect(
            DeepLink.resolve(baseUrl: "https://h.example.com/outflow/", path: "/transactions")?.absoluteString
                == "https://h.example.com/outflow/transactions"
        )
    }

    @Test func unusableBaseRejects() {
        #expect(DeepLink.resolve(baseUrl: "outflow.example.com", path: "/transactions") == nil)
    }

    @Test func widgetUrlYieldsPathAndQuery() {
        let url = URL(string: "outflow://widget/transactions?account=3&range=2026-12-01_2026-12-31")!
        #expect(DeepLink.path(from: url) == "/transactions?account=3&range=2026-12-01_2026-12-31")
    }

    @Test func foreignOrMalformedWidgetUrlsAreRejected() {
        for raw in [
            "outflow://evil/transactions",
            "outflow://widget@evil.com/transactions",
            "outflow://widget//evil.com",
            "outflow://widget",
            "https://widget/transactions",
        ] {
            #expect(DeepLink.path(from: URL(string: raw)!) == nil, "\(raw)")
        }
    }
}

struct ServerOriginTests {
    private let base = "https://outflow.example.com"

    @Test func sameOriginMatches() {
        #expect(ServerOrigin.matches(URL(string: "https://outflow.example.com/transactions?x=1"), baseUrl: base))
        #expect(ServerOrigin.matches(URL(string: "https://OUTFLOW.example.com:443/"), baseUrl: base))
        #expect(ServerOrigin.matches(URL(string: "blob:https://outflow.example.com/1234-abcd"), baseUrl: base))
    }

    @Test func otherOriginsDoNotMatch() {
        for raw in [
            "https://evil.com/",
            "http://outflow.example.com/",
            "https://outflow.example.com:8443/",
            "https://outflow.example.com.evil.com/",
            "https://outflow.example.com@evil.com/",
            "javascript:alert(1)",
        ] {
            #expect(!ServerOrigin.matches(URL(string: raw), baseUrl: base), "\(raw)")
        }
        #expect(!ServerOrigin.matches(nil, baseUrl: base))
        #expect(!ServerOrigin.matches(URL(string: base), baseUrl: nil))
    }

    @Test func securityOriginKeyMatchesUrlKey() {
        // WKSecurityOrigin reports port 0 for the scheme default.
        #expect(
            ServerOrigin.key(scheme: "https", host: "outflow.example.com", port: 0)
                == ServerOrigin.of(URL(string: base))
        )
    }

    @Test func cleartextToPublicHostWarns() {
        #expect(ServerOrigin.isInsecurePublic("http://outflow.example.com"))
        #expect(ServerOrigin.isInsecurePublic("http://8.8.8.8:3847"))
        #expect(ServerOrigin.isInsecurePublic("HTTP://172.32.0.1"))
    }

    @Test func cleartextToLanHostIsFine() {
        for raw in [
            "http://192.168.1.5:3847",
            "http://10.0.0.2",
            "http://172.20.1.1",
            "http://localhost:3847",
            "http://127.0.0.1",
            "http://homeassistant.local:8099",
        ] {
            #expect(!ServerOrigin.isInsecurePublic(raw), "\(raw)")
        }
    }

    @Test func httpsAndPartialInputNeverWarn() {
        #expect(!ServerOrigin.isInsecurePublic("https://outflow.example.com"))
        #expect(!ServerOrigin.isInsecurePublic("http://"))
        #expect(!ServerOrigin.isInsecurePublic("outflow.example.com"))
        #expect(!ServerOrigin.isInsecurePublic(""))
    }
}
