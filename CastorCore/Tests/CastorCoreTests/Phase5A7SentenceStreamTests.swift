import ArilsCore
import Foundation
import Testing
@testable import CastorCore

private func streamChunks() -> [String] {
    [
        "Hello", " there. Next", " sentence? 3", ".14 is", " ready! こんに",
        "ちは。She said, \"Stop.\"", " 最後", "です。  ",
    ]
}

#if CASTOR_RUST_CORE
private func streamCapture(_ body: () -> Void) -> (rust: Int, fallback: Int) {
    RustCoreActivity.beginThreadCapture()
    defer { RustCoreActivity.endThreadCapture() }
    body()
    return RustCoreActivity.threadCounts(.sentenceStream)
}

@Test func sentenceStreamRustMatchesSwiftForFixedChunks() {
    let cases: [[String]] = [
        streamChunks(),
        ["Version 3", ".", "14 is ready.", " Next."],
        ["It costs 5", ".", " Okay"],
        ["一", ".", " 次。", "e\u{301}", ".x", " end."],
        ["   ", "\n", "\t"],
        ["\u{feff}Hello.", "\u{200B}World\u{200B}"],
        ["", "A.", "", " B!", ""],
        ["She said, \"Give me a moment.\"", " Then she smiled!"],
    ]
    for (caseIndex, chunks) in cases.enumerated() {
        var swift = OllamaStreamingSentenceExtractor()
        var rust = OllamaStreamingSentenceExtractor()
        for (chunkIndex, chunk) in chunks.enumerated() {
            let swiftOut = swift.append(chunk, backend: .swift)
            let rustOut = rust.append(chunk, backend: .rust)
            #expect(swiftOut == rustOut, "case \(caseIndex) chunk \(chunkIndex)")
            #expect(swift.pendingText == rust.pendingText, "case \(caseIndex) chunk \(chunkIndex) pending")
        }
        #expect(swift.flushRemainder(backend: .swift) == rust.flushRemainder(backend: .rust),
                "case \(caseIndex) flush")
        #expect(swift.pendingText == rust.pendingText)
    }
    // Initial pending text is part of the state.
    var swift = OllamaStreamingSentenceExtractor(pendingText: "Already. Tail")
    var rust = OllamaStreamingSentenceExtractor(pendingText: "Already. Tail")
    #expect(swift.append(" more.", backend: .swift) == rust.append(" more.", backend: .rust))
    #expect(swift.pendingText == rust.pendingText)
    #expect(swift.flushRemainder(backend: .swift) == rust.flushRemainder(backend: .rust))
}

@Test func sentenceStreamRecordsRustAndLimitFallsBack() {
    var extractor = OllamaStreamingSentenceExtractor()
    var output: [String] = []
    let success = streamCapture {
        output += extractor.append("Hello there.", backend: .rust)
        output += extractor.append(" Next.", backend: .rust)
        if let rest = extractor.flushRemainder(backend: .rust) { output.append(rest) }
    }
    #expect(output == ["Hello there.", "Next."])
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(success.rust == 3 && success.fallback == 0, "\(success)")
    #endif

    // Over-limit delta falls back once, replays, and keeps Swift's output.
    let huge = String(repeating: "a", count: 4 * 1024 * 1024 + 1)
    var rust = OllamaStreamingSentenceExtractor()
    var swift = OllamaStreamingSentenceExtractor()
    var rustOut: [String] = []
    var swiftOut = swift.append("First. ", backend: .swift)
    let limited = streamCapture {
        rustOut += rust.append("First. ", backend: .rust)
        rustOut += rust.append(huge, backend: .rust)
    }
    swiftOut += swift.append(huge, backend: .swift)
    #expect(rustOut == swiftOut)
    #expect(rust.pendingText == swift.pendingText)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(limited.rust == 1 && limited.fallback == 1, "\(limited)")
    #endif
    // After fallback, later calls stay Swift without more Rust/fallback counts.
    let after = streamCapture {
        rustOut += rust.append(" tail.", backend: .rust)
    }
    swiftOut += swift.append(" tail.", backend: .swift)
    #expect(rustOut == swiftOut)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(after.rust == 0 && after.fallback == 0, "\(after)")
    #endif

    let swiftCounts = streamCapture {
        var local = OllamaStreamingSentenceExtractor()
        _ = local.append("Plain.", backend: .swift)
    }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(swiftCounts.rust == 0 && swiftCounts.fallback == 0, "\(swiftCounts)")
    #endif
}
#endif

#if DEBUG && CASTOR_RUST_CORE
@Test func sentenceStreamHookFailureFirstMiddleLastAndFlushNeverDuplicates() {
    defer { RustPhase5TestHooks.clear(.sentenceStream) }
    let chunks = streamChunks()
    var goldenEngine = OllamaStreamingSentenceExtractor()
    var goldenOutputs: [String] = []
    var goldenPending: [String] = []
    for chunk in chunks {
        goldenOutputs += goldenEngine.append(chunk, backend: .swift)
        goldenPending.append(goldenEngine.pendingText)
    }
    let goldenFlush = goldenEngine.flushRemainder(backend: .swift)
    let goldenFinal = goldenOutputs + (goldenFlush.map { [$0] } ?? [])
    #expect(Set(goldenFinal).count == goldenFinal.count, "golden sentences should be distinct")

    // Failure before append #0, in the middle, on the last append, and on flush.
    let failureIndices = [0, 1, 3, chunks.count - 1, chunks.count]
    for failIndex in failureIndices {
        RustPhase5TestHooks.failNext(.sentenceStream, after: failIndex)
        var extractor = OllamaStreamingSentenceExtractor()
        var outputs: [String] = []
        let counts = streamCapture {
            for (index, chunk) in chunks.enumerated() {
                outputs += extractor.append(chunk, backend: .rust)
                if index < goldenPending.count {
                    #expect(extractor.pendingText == goldenPending[index],
                            "pending mismatch at fail \(failIndex) chunk \(index)")
                }
            }
            if let remainder = extractor.flushRemainder(backend: .rust) {
                outputs.append(remainder)
            }
        }
        #expect(outputs == goldenFinal, "outputs mismatch when failing at \(failIndex)")
        #expect(extractor.pendingText == "")
        let expectedRust = failIndex
        #if DEBUG || CASTOR_RUST_COMPARE
        #expect(counts.rust == expectedRust && counts.fallback == 1,
                "counts at fail \(failIndex): \(counts)")
        #endif
    }

    // An empty delta returns early and does not consume an armed failure.
    RustPhase5TestHooks.failNext(.sentenceStream)
    var empty = OllamaStreamingSentenceExtractor()
    #expect(empty.append("", backend: .rust).isEmpty)
    let armed = streamCapture {
        #expect(empty.append("One.", backend: .rust) == ["One."])
    }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(armed.rust == 0 && armed.fallback == 1, "\(armed)")
    #endif

    // Swift backend leaves an armed hook for the next Rust extractor.
    RustPhase5TestHooks.failNext(.sentenceStream)
    let swiftCounts = streamCapture {
        var local = OllamaStreamingSentenceExtractor()
        _ = local.append("Swift.", backend: .swift)
    }
    #expect(swiftCounts.rust == 0 && swiftCounts.fallback == 0, "\(swiftCounts)")
    var hooked = OllamaStreamingSentenceExtractor()
    let hookedCounts = streamCapture {
        _ = hooked.append("Rust.", backend: .rust)
    }
    #expect(hookedCounts.rust == 0 && hookedCounts.fallback == 1, "\(hookedCounts)")
}
#endif
