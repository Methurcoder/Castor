#if CASTOR_RUST_CORE && DEBUG
import Foundation
import Testing
import ArilsCore
@testable import ArilsMotion

private func fallbackCapture(_ module: CoreModule, _ body: () -> Void) -> (rust: Int, fallback: Int) {
    RustCoreActivity.beginThreadCapture()
    body()
    let counts = RustCoreActivity.threadCounts(module)
    RustCoreActivity.endThreadCapture()
    return counts
}

@Test func rustLipSyncAnalyzerRecordsFallbackAndSuccessOnce() {
    let analyzer = LipSyncAnalyzer()
    let window = (0..<LipSyncAnalyzer.windowSize).map { index in
        Float(sin(2 * Double.pi * 220 * Double(index) / 48_000)) * 0.4
    }
    let swift = analyzer.analyze(window: window, sampleRate: 48_000, backend: .swift)
    LipSyncTestHooks.failNext(.lipSyncAnalyzer)
    var failed: LipSyncFrame?
    let fallbackCounts = fallbackCapture(.lipSyncAnalyzer) {
        failed = analyzer.analyze(window: window, sampleRate: 48_000, backend: .rust)
    }
    #expect(fallbackCounts.rust == 0 && fallbackCounts.fallback == 1)
    #expect(failed == swift)
    var rust: LipSyncFrame?
    let successCounts = fallbackCapture(.lipSyncAnalyzer) {
        rust = analyzer.analyze(window: window, sampleRate: 48_000, backend: .rust)
    }
    #expect(successCounts.rust == 1 && successCounts.fallback == 0)
    #expect(rust == analyzer.analyze(window: window, sampleRate: 48_000, backend: .swift))
    let swiftOnly = fallbackCapture(.lipSyncAnalyzer) {
        _ = analyzer.analyze(window: window, sampleRate: 48_000, backend: .swift)
    }
    #expect(swiftOnly.rust == 0 && swiftOnly.fallback == 0)
}

@Test func rustLipSyncTimelineRecordsFallbackAndSuccessOnce() {
    let samples = (0..<12_000).map { index in
        Float(sin(2 * Double.pi * 180 * Double(index) / 24_000)) * 0.35
    }
    let swift = LipSyncTimeline.analyze(samples: samples, sampleRate: 24_000, frameRate: 60, backend: .swift)
    LipSyncTestHooks.failNext(.lipSyncTimeline)
    var failed: LipSyncTimeline?
    let fallbackCounts = fallbackCapture(.lipSyncTimeline) {
        failed = LipSyncTimeline.analyze(samples: samples, sampleRate: 24_000, frameRate: 60, backend: .rust)
    }
    #expect(fallbackCounts.rust == 0 && fallbackCounts.fallback == 1)
    #expect(failed == swift)
    var rust: LipSyncTimeline?
    let successCounts = fallbackCapture(.lipSyncTimeline) {
        rust = LipSyncTimeline.analyze(samples: samples, sampleRate: 24_000, frameRate: 60, backend: .rust)
    }
    #expect(successCounts.rust == 1 && successCounts.fallback == 0)
    #expect(rust == swift)
    let swiftOnly = fallbackCapture(.lipSyncTimeline) {
        _ = LipSyncTimeline.analyze(samples: samples, sampleRate: 24_000, frameRate: 60, backend: .swift)
    }
    #expect(swiftOnly.rust == 0 && swiftOnly.fallback == 0)
    // Empty input stays an early Swift return, not a Rust call or fallback.
    let empty = fallbackCapture(.lipSyncTimeline) {
        _ = LipSyncTimeline.analyze(samples: [], sampleRate: 24_000, frameRate: 60, backend: .rust)
    }
    #expect(empty.rust == 0 && empty.fallback == 0)
}
#endif
