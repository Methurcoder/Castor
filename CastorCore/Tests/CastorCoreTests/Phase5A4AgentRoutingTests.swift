import ArilsCore
import Foundation
import Testing
@testable import CastorCore

private struct RoutingRandom {
    var state: UInt64
    init(_ seed: UInt64) { state = seed }
    mutating func next() -> UInt64 {
        state &+= 0x9E3779B97F4A7C15
        var value = state
        value = (value ^ (value >> 30)) &* 0xBF58476D1CE4E5B9
        value = (value ^ (value >> 27)) &* 0x94D049BB133111EB
        return value ^ (value >> 31)
    }
    mutating func int(_ range: ClosedRange<Int>) -> Int {
        range.lowerBound + Int(next() % UInt64(range.count))
    }
    mutating func pick<T>(_ values: [T]) -> T { values[int(0...values.count - 1)] }
}

#if CASTOR_RUST_CORE
private func routingCapture(_ body: () -> Void) -> (rust: Int, fallback: Int) {
    RustCoreActivity.beginThreadCapture()
    defer { RustCoreActivity.endThreadCapture() }
    body()
    return RustCoreActivity.threadCounts(.agentRouting)
}

@Test func agentRoutingRustMatchesSwiftForFixedSeedInputs() {
    let parts = ["こんにちは", "ファイル", "フォルダ", "か\u{3099}", "が", "ターミナル", "コマンド",
                 "コマント\u{3099}", "実行して", "開いて", "クリック", "操作して", "修正して",
                 "実装して", "テストして", "Hello", "test", "test\u{301}", "te\u{301}st", "contest",
                 "latest", "news", "RUN", "run", "code", "codec", "repository", "repo", "my_repo",
                 "terminal", "command", "open", "click", "edit", "implement", "build", "debug",
                 "browser", "desktop", "desktops", "👍", "👨‍👩‍👧", " ", "  ", "\n", "\u{3000}",
                 "\u{200B}", "、", "。", ".", "_", "-", "ＡＢＣ", "İ", "Σ", "ß", "٣", "Ⅳ", "一", "三"]
    var random = RoutingRandom(0x4147_454E_5452_4F55)
    for _ in 0..<300 {
        var prompt = ""
        for _ in 0...random.int(0...7) { prompt += random.pick(parts) }
        let swift = CastorAgentPreferences.promptNeedsExternalAgent(prompt, backend: .swift)
        let rust = CastorAgentPreferences.promptNeedsExternalAgent(prompt, backend: .rust)
        #expect(swift == rust, "routing \(prompt.debugDescription)")
    }
    // Explicit Character semantics and canonical equivalence.
    #expect(!CastorAgentPreferences.promptNeedsExternalAgent("test\u{301}", backend: .rust))
    #expect(!CastorAgentPreferences.promptNeedsExternalAgent("te\u{301}st", backend: .rust))
    #expect(CastorAgentPreferences.promptNeedsExternalAgent("test", backend: .rust))
    #expect(CastorAgentPreferences.promptNeedsExternalAgent("フォルタ\u{3099}", backend: .rust))
    #expect(CastorAgentPreferences.promptNeedsExternalAgent("コマント\u{3099}", backend: .rust))
    #expect(!CastorAgentPreferences.promptNeedsExternalAgent("二テストフォルタ\u{3099}\u{200D}", backend: .rust))
    #expect(CastorAgentPreferences.promptNeedsExternalAgent("二テストフォルタ\u{3099}", backend: .rust))
    #expect(CastorAgentPreferences.promptNeedsExternalAgent("my_repo", backend: .rust))
    #expect(!CastorAgentPreferences.promptNeedsExternalAgent("running", backend: .rust))
    #expect(!CastorAgentPreferences.promptNeedsExternalAgent("latest news", backend: .rust))
    #expect(!CastorAgentPreferences.promptNeedsExternalAgent("", backend: .rust))
}

@Test func agentRoutingRecordsSuccessOnceAndLimitFallsBack() {
    var result = false
    let success = routingCapture {
        result = CastorAgentPreferences.promptNeedsExternalAgent("ファイルを開いて", backend: .rust)
    }
    #expect(result)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(success.rust == 1 && success.fallback == 0, "\(success)")
    #endif

    var none = true
    let empty = routingCapture {
        none = CastorAgentPreferences.promptNeedsExternalAgent("", backend: .rust)
    }
    #expect(!none)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(empty.rust == 1 && empty.fallback == 0, "\(empty)")
    #endif

    // Inputs over the 4 MiB limit fall back once and keep Swift's answer.
    let huge = String(repeating: "a", count: 4 * 1024 * 1024 + 1)
    var hugeResult = true
    let limited = routingCapture {
        hugeResult = CastorAgentPreferences.promptNeedsExternalAgent(huge, backend: .rust)
    }
    #expect(!hugeResult)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(limited.rust == 0 && limited.fallback == 1, "\(limited)")
    #endif

    // Swift backend never counts activity.
    let swiftCounts = routingCapture {
        _ = CastorAgentPreferences.promptNeedsExternalAgent("test", backend: .swift)
    }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(swiftCounts.rust == 0 && swiftCounts.fallback == 0, "\(swiftCounts)")
    #endif
}
#endif

#if DEBUG && CASTOR_RUST_CORE
@Test func agentRoutingHookFallsBackOnceAtSelectedCallIndex() {
    defer { RustPhase5TestHooks.clear(.agentRouting) }

    RustPhase5TestHooks.failNext(.agentRouting)
    var first = false
    let failed = routingCapture {
        first = CastorAgentPreferences.promptNeedsExternalAgent("test", backend: .rust)
    }
    #expect(first)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(failed.rust == 0 && failed.fallback == 1, "\(failed)")
    #endif

    RustPhase5TestHooks.failNext(.agentRouting, after: 1)
    var second = false
    let passed = routingCapture {
        second = CastorAgentPreferences.promptNeedsExternalAgent("test", backend: .rust)
    }
    #expect(second)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(passed.rust == 1 && passed.fallback == 0, "\(passed)")
    #endif
    var third = false
    let tripped = routingCapture {
        third = CastorAgentPreferences.promptNeedsExternalAgent("test", backend: .rust)
    }
    #expect(third)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(tripped.rust == 0 && tripped.fallback == 1, "\(tripped)")
    #endif

    // Swift backend leaves the hook unread for the next Rust call.
    RustPhase5TestHooks.failNext(.agentRouting)
    let swiftCounts = routingCapture {
        _ = CastorAgentPreferences.promptNeedsExternalAgent("test", backend: .swift)
    }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(swiftCounts.rust == 0 && swiftCounts.fallback == 0, "\(swiftCounts)")
    #endif
    let stillArmed = routingCapture {
        _ = CastorAgentPreferences.promptNeedsExternalAgent("test", backend: .rust)
    }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(stillArmed.rust == 0 && stillArmed.fallback == 1, "\(stillArmed)")
    #endif
}
#endif
