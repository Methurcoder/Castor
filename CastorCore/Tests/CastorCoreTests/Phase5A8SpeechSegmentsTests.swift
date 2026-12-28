import ArilsCore
import Foundation
import Testing
@testable import CastorCore

private struct SegmentRandom {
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

private let segmentPieces = [
    "こんにちは", "。", "！", "？", "、", "，", "；", "：", "は", "が", "を", "に", "で", "と",
    "か\u{3099}", "て\u{3099}", "テスト", "今日", "一", "三", "Hello", "it's", "test", "3.14",
    "v2.0", "e.g.", "a.b/c", "👍", "👨‍👩‍👧", "👍🏽", "🇯🇵", "❤️", "é", "e\u{301}", "Σ", "İ",
    "ＡＢＣ", " \u{301}", "\u{37e}", "\u{200b}", "\u{feff}", "\u{301}", "\u{200d}", "-", "(", ")",
    "「", "」", "】", "\"", "'", "”", " " , "  ", "\n", "\r\n", "\t", "\u{3000}", "\u{a0}", "\u{2028}",
    "\u{85}", "\u{1}",
]

private func randomSegmentText(_ r: inout SegmentRandom, maximum: Int = 70) -> String {
    var text = ""
    for _ in 0..<r.int(0...maximum) {
        text += r.pick(segmentPieces)
    }
    return text
}

#if CASTOR_RUST_CORE
private func segmentCapture(_ body: () -> Void) -> (rust: Int, fallback: Int) {
    RustCoreActivity.beginThreadCapture()
    defer { RustCoreActivity.endThreadCapture() }
    body()
    return RustCoreActivity.threadCounts(.speechSegments)
}

@Test func speechSegmentsRustMatchesSwiftForFixedSeedInputs() {
    var random = SegmentRandom(0x5350_4545_4348_5553)
    for caseIndex in 0..<180 {
        let text = randomSegmentText(&random, maximum: 90)
        let maximum = random.int(1...70)
        let target: Int? = random.int(0...1) == 0 ? nil : random.int(1...60)
        let shrink = random.int(0...1) == 1
        #expect(
            PetSpeechSegmenter.segments(
                from: text, targetLength: target, maximumLength: maximum,
                shrinkFirstSegment: shrink, backend: .swift)
            == PetSpeechSegmenter.segments(
                from: text, targetLength: target, maximumLength: maximum,
                shrinkFirstSegment: shrink, backend: .rust),
            "segments case \(caseIndex) \(text.debugDescription) target \(String(describing: target)) max \(maximum) shrink \(shrink)"
        )
        for first in [false, true] {
            #expect(
                PetSpeechSegmenter.spokenReplySegments(from: text, isFirstSpokenText: first, backend: .swift)
                == PetSpeechSegmenter.spokenReplySegments(from: text, isFirstSpokenText: first, backend: .rust),
                "spoken case \(caseIndex) first \(first)"
            )
        }
        let extended = text + (random.int(0...9) == 0 ? String(repeating: text, count: 9) : "")
        #expect(
            PetSpeechSegmenter.neuralReplySegments(from: extended, backend: .swift)
            == PetSpeechSegmenter.neuralReplySegments(from: extended, backend: .rust),
            "neural case \(caseIndex)"
        )
        let other = randomSegmentText(&random, maximum: 25)
        #expect(
            PetSpeechSegmenter.neuralJoin(text, other, backend: .swift)
            == PetSpeechSegmenter.neuralJoin(text, other, backend: .rust),
            "neuralJoin case \(caseIndex)"
        )
        let segments = PetSpeechSegmenter.spokenReplySegments(from: text, isFirstSpokenText: shrink, backend: .swift)
        let swiftLayout = PetReaderLines.layout(for: segments, backend: .swift)
        let rustLayout = PetReaderLines.layout(for: segments, backend: .rust)
        #expect(swiftLayout == rustLayout, "layout case \(caseIndex)")
        let segmentIndex = random.int(-1...(segments.count + 1))
        let progress = Double(random.int(0...1400)) / 1000.0 - 0.2
        #expect(
            PetReaderLines.currentLine(in: swiftLayout, segmentIndex: segmentIndex, progress: progress, backend: .swift)
            == PetReaderLines.currentLine(in: rustLayout, segmentIndex: segmentIndex, progress: progress, backend: .rust),
            "currentLine case \(caseIndex)"
        )
    }
}

@Test func speechSegmentsPreserveSwiftCharacterQuirks() {
    // Decomposed が/で and Greek question mark are canonical equivalents of
    // set members in Swift; long segments must break at the same positions.
    let text = "👍🏽 テスト½it's……test\u{37e}♪İ)v2.0Ⅳ 。İ ß 3.14it'sß👍🏽❤️三今日実行して"
    #expect(
        PetSpeechSegmenter.spokenReplySegments(from: text, isFirstSpokenText: false, backend: .swift)
        == PetSpeechSegmenter.spokenReplySegments(from: text, isFirstSpokenText: false, backend: .rust)
    )
    #expect(PetSpeechSegmenter.spokenReplySegments(from: text, isFirstSpokenText: false, backend: .rust).first == "👍🏽 テスト½it's……test\u{37e}")
    // CharacterSet(charactersIn: "...") contains literal "-" but not the
    // whole kana range, so "-👨‍👩‍👧】?" counts as readable content and keeps
    // its own segment.
    let dash = PetSpeechSegmenter.segments(from: "Hello. -👨‍👩‍👧】?", backend: .rust)
    #expect(dash == ["Hello.", "-👨‍👩‍👧】?"])
    #expect(dash == PetSpeechSegmenter.segments(from: "Hello. -👨‍👩‍👧】?", backend: .swift))
    // Family emoji counts as one Character: each "あ"+family unit is 2
    // Characters, so 10 units (20 Characters) split at 18 Characters, not at
    // a scalar count. Readable "あ" keeps the trailing piece from merging.
    let family = "👨‍👩‍👧"
    let unit = "あ" + family
    let emojiText = String(repeating: unit, count: 10)
    let parts = PetSpeechSegmenter.spokenReplySegments(from: emojiText, isFirstSpokenText: false, backend: .rust)
    #expect(parts == [String(repeating: unit, count: 9), unit])
    #expect(parts.first?.count == 18)
    #expect(parts == PetSpeechSegmenter.spokenReplySegments(from: emojiText, isFirstSpokenText: false, backend: .swift))
    // Shrinking only affects the first segment.
    let shrinkText = "はい、今日はとても天気が良いですね。次です。"
    let plain = PetSpeechSegmenter.segments(from: shrinkText, backend: .rust)
    let shrunk = PetSpeechSegmenter.segments(from: shrinkText, shrinkFirstSegment: true, backend: .rust)
    #expect(shrunk.first == "はい、")
    #expect(Array(shrunk.dropFirst(2)) == Array(plain.dropFirst(1)))
    // Neural 400-Character threshold.
    let sentence = String(repeating: "あいうえおかきくけこ、", count: 40) + "おわり。"
    let neural = PetSpeechSegmenter.neuralReplySegments(from: sentence + "次の文です。", backend: .rust)
    #expect(neural == PetSpeechSegmenter.neuralReplySegments(from: sentence + "次の文です。", backend: .swift))
    #expect(neural.count == 2)
}

@Test func speechSegmentsRecordRustAndLimitFallsBack() {
    var segments: [String] = []
    let success = segmentCapture {
        segments = PetSpeechSegmenter.segments(from: "こんにちは。元気です。", backend: .rust)
    }
    #expect(segments == ["こんにちは。", "元気です。"])
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(success.rust == 1 && success.fallback == 0, "\(success)")
    #endif
    let neural = PetSpeechSegmenter.neuralReplySegments(from: "こんにちは。元気です。", backend: .rust)
    #expect(neural == ["こんにちは。元気です。"])
    let joined = PetSpeechSegmenter.neuralJoin("Hello there.", "How are you?", backend: .rust)
    #expect(joined == "Hello there. How are you?")
    let nilJoin = PetSpeechSegmenter.neuralJoin(String(repeating: "あ", count: 400), "x", backend: .rust)
    #expect(nilJoin == nil)

    let layout = PetReaderLines.layout(for: ["こんにちは。", "元気です。"], backend: .rust)
    #expect(layout.lines == ["こんにちは。", "元気です。"])
    let line = PetReaderLines.currentLine(in: layout, segmentIndex: 1, progress: 0.3, backend: .rust)
    #expect(line == 1)

    // 4 MiB+1 inputs fall back once and keep Swift's result.
    let huge = String(repeating: " ", count: 4 * 1024 * 1024 + 1)
    var limitedResult: [String] = ["sentinel"]
    let limited = segmentCapture {
        limitedResult = PetSpeechSegmenter.segments(from: huge, backend: .rust)
    }
    #expect(limitedResult == [])
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(limited.rust == 0 && limited.fallback == 1, "\(limited)")
    #endif
    var limitedSpoken: [String] = ["sentinel"]
    let limitedSpokenCounts = segmentCapture {
        limitedSpoken = PetSpeechSegmenter.spokenReplySegments(from: huge, isFirstSpokenText: true, backend: .rust)
    }
    #expect(limitedSpoken == [])
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(limitedSpokenCounts.rust == 0 && limitedSpokenCounts.fallback == 1, "\(limitedSpokenCounts)")
    #endif
    var limitedJoin: String? = "sentinel"
    let limitedJoinCounts = segmentCapture {
        limitedJoin = PetSpeechSegmenter.neuralJoin(huge, "", backend: .rust)
    }
    #expect(limitedJoin == nil)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(limitedJoinCounts.rust == 0 && limitedJoinCounts.fallback == 1, "\(limitedJoinCounts)")
    #endif
    var limitedLayout: PetReaderLines.Layout?
    let limitedLayoutCounts = segmentCapture {
        limitedLayout = PetReaderLines.layout(for: [huge], backend: .rust)
    }
    #expect(limitedLayout?.lines == [huge])
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(limitedLayoutCounts.rust == 0 && limitedLayoutCounts.fallback == 1, "\(limitedLayoutCounts)")
    #endif
    let hugeLayout = PetReaderLines.Layout(lines: [huge], segmentOfLine: [0])
    var limitedLine = -1
    let limitedLineCounts = segmentCapture {
        limitedLine = PetReaderLines.currentLine(in: hugeLayout, segmentIndex: 0, progress: 0.5, backend: .rust)
    }
    #expect(limitedLine == 0)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(limitedLineCounts.rust == 0 && limitedLineCounts.fallback == 1, "\(limitedLineCounts)")
    #endif

    let swiftCounts = segmentCapture {
        let local = PetSpeechSegmenter.segments(from: "Swift.", backend: .swift)
        #expect(local == ["Swift."])
    }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(swiftCounts.rust == 0 && swiftCounts.fallback == 0, "\(swiftCounts)")
    #endif
}
#endif

#if DEBUG && CASTOR_RUST_CORE
@Test func speechSegmentsHookFallsBackOnceForEachEntry() {
    defer { RustPhase5TestHooks.clear(.speechSegments) }
    let text = "こんにちは。今日はとても天気が良いですね。"
    let swiftSegments = PetSpeechSegmenter.segments(from: text, backend: .swift)
    let swiftSpoken = PetSpeechSegmenter.spokenReplySegments(from: text, isFirstSpokenText: true, backend: .swift)
    let swiftNeural = PetSpeechSegmenter.neuralReplySegments(from: text, backend: .swift)
    let swiftJoin = PetSpeechSegmenter.neuralJoin("Hello there.", "How are you?", backend: .swift)
    let swiftLayout = PetReaderLines.layout(for: swiftSegments, backend: .swift)
    let swiftLine = PetReaderLines.currentLine(in: swiftLayout, segmentIndex: 0, progress: 0.5, backend: .swift)

    RustPhase5TestHooks.failNext(.speechSegments)
    var outSegments: [String] = []
    let c1 = segmentCapture { outSegments = PetSpeechSegmenter.segments(from: text, backend: .rust) }
    #expect(outSegments == swiftSegments)
    #expect(c1.rust == 0 && c1.fallback == 1, "\(c1)")

    RustPhase5TestHooks.failNext(.speechSegments)
    var outSpoken: [String] = []
    let c2 = segmentCapture {
        outSpoken = PetSpeechSegmenter.spokenReplySegments(from: text, isFirstSpokenText: true, backend: .rust)
    }
    #expect(outSpoken == swiftSpoken)
    #expect(c2.rust == 0 && c2.fallback == 1, "\(c2)")

    RustPhase5TestHooks.failNext(.speechSegments)
    var outNeural: [String] = []
    let c3 = segmentCapture {
        outNeural = PetSpeechSegmenter.neuralReplySegments(from: text, backend: .rust)
    }
    #expect(outNeural == swiftNeural)
    #expect(c3.rust == 0 && c3.fallback == 1, "\(c3)")

    RustPhase5TestHooks.failNext(.speechSegments)
    var outJoin: String?
    let c4 = segmentCapture {
        outJoin = PetSpeechSegmenter.neuralJoin("Hello there.", "How are you?", backend: .rust)
    }
    #expect(outJoin == swiftJoin)
    #expect(c4.rust == 0 && c4.fallback == 1, "\(c4)")

    RustPhase5TestHooks.failNext(.speechSegments)
    var outLayout: PetReaderLines.Layout?
    let c5 = segmentCapture {
        outLayout = PetReaderLines.layout(for: swiftSegments, backend: .rust)
    }
    #expect(outLayout == swiftLayout)
    #expect(c5.rust == 0 && c5.fallback == 1, "\(c5)")

    RustPhase5TestHooks.failNext(.speechSegments)
    var outLine = -1
    let c6 = segmentCapture {
        outLine = PetReaderLines.currentLine(in: swiftLayout, segmentIndex: 0, progress: 0.5, backend: .rust)
    }
    #expect(outLine == swiftLine)
    #expect(c6.rust == 0 && c6.fallback == 1, "\(c6)")

    // after: 1 lets one call pass and fails the second.
    RustPhase5TestHooks.failNext(.speechSegments, after: 1)
    let passed = segmentCapture {
        _ = PetSpeechSegmenter.segments(from: text, backend: .rust)
    }
    let tripped = segmentCapture {
        _ = PetSpeechSegmenter.segments(from: text, backend: .rust)
    }
    #expect(passed.rust == 1 && passed.fallback == 0, "\(passed)")
    #expect(tripped.rust == 0 && tripped.fallback == 1, "\(tripped)")

    // Swift backend leaves the armed hook alone.
    RustPhase5TestHooks.failNext(.speechSegments)
    let swiftCounts = segmentCapture {
        _ = PetSpeechSegmenter.segments(from: text, backend: .swift)
    }
    #expect(swiftCounts.rust == 0 && swiftCounts.fallback == 0, "\(swiftCounts)")
    let armed = segmentCapture {
        _ = PetSpeechSegmenter.segments(from: text, backend: .rust)
    }
    #expect(armed.rust == 0 && armed.fallback == 1, "\(armed)")
}
#endif
