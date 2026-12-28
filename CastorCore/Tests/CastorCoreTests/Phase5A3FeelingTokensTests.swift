import ArilsCore
import Foundation
import Testing
@testable import CastorCore

private struct FeelingRandom {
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

private struct SyntheticTokenizer {
    let data: Data
    let ids: [String: Int32]
}

private func syntheticTokenizer() -> SyntheticTokenizer {
    var entries: [String] = []
    var ids: [String: Int32] = [:]
    func add(_ piece: String, _ score: String) {
        let id = Int32(entries.count)
        if ids[piece] == nil { ids[piece] = id }
        let escaped = piece.replacingOccurrences(of: "\\", with: "\\\\")
            .replacingOccurrences(of: "\"", with: "\\\"")
        entries.append("[\"\(escaped)\",\(score)]")
    }
    add("<unk>", "0.0")
    add("<s>", "0.0")
    add("</s>", "0.0")
    for byte in 0..<256 { add(String(format: "<0x%02X>", byte), "0.0") }
    add("▁", "-2.0")
    add("あ", "-3.0")
    add("い", "-3.0")
    add("あい", "-4.0")
    add("う", "-3.0")
    add("あいう", "-9.0")
    add("a", "-1.0")
    add("b", "-1.0")
    add("ab", "-1.5")
    add("が", "-1.0")
    // Canonically equivalent duplicate: the first entry must win.
    add("か\u{3099}", "100.0")
    add("dup", "1.0")
    add("dup", "50.0")
    add("test", "-1.0")
    add("\u{301}", "-5.0")
    add("👍", "-2.0")
    add("👨‍👩‍👧", "-2.0")
    let text = "{\"added_tokens\":[{\"id\":1,\"content\":\"<s>\"},{\"id\":2,\"content\":\"</s>\"}],"
        + "\"model\":{\"type\":\"Unigram\",\"unk_id\":0,\"byte_fallback\":true,\"vocab\":[\(entries.joined(separator: ","))]}}"
    return SyntheticTokenizer(data: Data(text.utf8), ids: ids)
}

private func jsonTokenizer(vocab: [[String]]) -> Data {
    let entries = vocab.map { "[\"\($0[0])\",\($0[1])]" }.joined(separator: ",")
    let text = "{\"added_tokens\":[{\"id\":1,\"content\":\"<s>\"},{\"id\":2,\"content\":\"</s>\"}],"
        + "\"model\":{\"type\":\"Unigram\",\"unk_id\":0,\"vocab\":[\(entries)]}}"
    return Data(text.utf8)
}

private func sameFeelingError(_ a: Error, _ b: Error) -> Bool {
    String(describing: a) == String(describing: b)
}

#if CASTOR_RUST_CORE
private func feelingCapture(_ body: () -> Void) -> (rust: Int, fallback: Int) {
    RustCoreActivity.beginThreadCapture()
    defer { RustCoreActivity.endThreadCapture() }
    body()
    return RustCoreActivity.threadCounts(.feelingTokens)
}

@Test func feelingTokensRustMatchesSwiftForFixedSeedInputs() throws {
    let fixture = syntheticTokenizer()
    let swift = try FeelingTokenizer(tokenizerJSON: fixture.data, backend: .swift)
    let rust = try FeelingTokenizer(tokenizerJSON: fixture.data, backend: .rust)
    #expect(swift.beginID == rust.beginID)
    #expect(swift.endID == rust.endID)
    #expect(rust.beginID == 1 && rust.endID == 2)

    let parts = ["こんにちは", "うん、", "ファイル", "は", "が", "か\u{3099}", "ｶﾞ", "Hello", "test",
                 "a", "b", "ab", "👍", "👨‍👩‍👧", "e\u{301}", "é", "😀", "猫", "一", " ", "  ", "\n",
                 "\u{200B}", "\t", "ＡＢＣ", "3.14", "", "\u{301}", "が", "テスト"]
    let maxTokensChoices = [0, 1, 2, 3, 5, 16, 128]
    var random = FeelingRandom(0x4645_454C_494E_4754)
    for _ in 0..<180 {
        var text = ""
        for _ in 0...random.int(0...8) { text += random.pick(parts) }
        let swiftIDs = swift.pieceIDs(text)
        let rustIDs = rust.pieceIDs(text)
        #expect(swiftIDs == rustIDs, "pieceIDs \(text.debugDescription)")
        for limit in [maxTokensChoices[random.int(0...maxTokensChoices.count - 1)], 0, 3, 128] {
            #expect(swift.encode(text, maxTokens: limit) == rust.encode(text, maxTokens: limit),
                    "encode \(text.debugDescription) limit \(limit)")
        }
    }
    // Explicit Swift-visible semantics.
    #expect(rust.pieceIDs("が") == [fixture.ids["が"]!])
    #expect(rust.pieceIDs("か\u{3099}") == [fixture.ids["が"]!])
    #expect(rust.pieceIDs("dup") == [fixture.ids["dup"]!])
    #expect(rust.pieceIDs("▁あ" + "い") == swift.pieceIDs("▁あ" + "い"))
    let catBytes: [Int32] = [0xE7, 0x8C, 0xAB].map { fixture.ids[String(format: "<0x%02X>", $0)]! }
    #expect(rust.pieceIDs("猫") == catBytes)
    #expect(rust.pieceIDs("") == [])
    #expect(rust.encode("", maxTokens: 128) == [1, 2])
    #expect(rust.encode("a b", maxTokens: 0) == [1, 2])
    #expect(rust.encode("a b", maxTokens: 3) == [1, fixture.ids["a"]!, 2])
}

@Test func feelingTokensSpecialCasesMatchSwift() throws {
    // Equal-score paths keep the first one found (`>`), and duplicate vocabulary
    // entries keep the first id.
    let tied = jsonTokenizer(vocab: [
        ["<unk>", "0"], ["<s>", "0"], ["</s>", "0"],
        ["a", "-1"], ["b", "-1"], ["ab", "-2"], ["a", "100"],
    ])
    let swift = try FeelingTokenizer(tokenizerJSON: tied, backend: .swift)
    let rust = try FeelingTokenizer(tokenizerJSON: tied, backend: .rust)
    #expect(swift.pieceIDs("a") == [3])
    #expect(rust.pieceIDs("a") == [3])
    #expect(swift.pieceIDs("ab") == [5])
    #expect(rust.pieceIDs("ab") == [5])

    // Unknown characters cost the vocabulary minimum minus 10.
    let unknown = jsonTokenizer(vocab: [
        ["<unk>", "0"], ["<s>", "0"], ["</s>", "0"], ["あ", "5"], ["あX", "-10"],
    ])
    let rustUnknown = try FeelingTokenizer(tokenizerJSON: unknown, backend: .rust)
    let swiftUnknown = try FeelingTokenizer(tokenizerJSON: unknown, backend: .swift)
    #expect(swiftUnknown.pieceIDs("あX") == [4])
    #expect(rustUnknown.pieceIDs("あX") == [4])

    // Canonical-equivalent vocabulary lookup is shared by both.
    let kana = jsonTokenizer(vocab: [
        ["<unk>", "0"], ["<s>", "0"], ["</s>", "0"], ["が", "1"],
    ])
    let swiftKana = try FeelingTokenizer(tokenizerJSON: kana, backend: .swift)
    let rustKana = try FeelingTokenizer(tokenizerJSON: kana, backend: .rust)
    #expect(swiftKana.pieceIDs("か\u{3099}") == [3])
    #expect(rustKana.pieceIDs("か\u{3099}") == [3])

    // Malformed documents throw the same Swift error and do not count fallback.
    let badInputs: [Data] = [
        Data("not json".utf8),
        Data("[]".utf8),
        Data(#"{"model":{"type":"BPE","vocab":[["<s>",0],["</s>",0]]}}"#.utf8),
        Data(#"{"model":{"type":"Unigram","vocab":[]}}"#.utf8),
        Data(#"{"model":{"type":"Unigram","vocab":[["<unk>",0]]}}"#.utf8),
    ]
    for data in badInputs {
        let swiftError: Error
        do {
            _ = try FeelingTokenizer(tokenizerJSON: data, backend: .swift)
            Issue.record("Swift unexpectedly accepted malformed tokenizer")
            continue
        } catch { swiftError = error }
        let rustError: Error
        do {
            _ = try FeelingTokenizer(tokenizerJSON: data, backend: .rust)
            Issue.record("Rust unexpectedly accepted malformed tokenizer")
            continue
        } catch { rustError = error }
        #expect(sameFeelingError(swiftError, rustError))
    }
}

@Test func feelingTokensInvalidDocumentDoesNotCountFallback() {
    let data = Data(#"{"model":{"type":"BPE","vocab":[["<s>",0],["</s>",0]]}}"#.utf8)
    let counts = feelingCapture {
        #expect(throws: FeelingTokenizer.LoadError.self) {
            _ = try FeelingTokenizer(tokenizerJSON: data, backend: .rust)
        }
    }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(counts.rust == 0 && counts.fallback == 0, "\(counts)")
    #endif
}

@Test func feelingTokensSwiftFoundationQuirksMatchRust() throws {
    let fixture = syntheticTokenizer()
    let swift = try FeelingTokenizer(tokenizerJSON: fixture.data, backend: .swift)
    let rust = try FeelingTokenizer(tokenizerJSON: fixture.data, backend: .rust)
    // A space followed by U+0301 keeps its scalar space in Swift's
    // replacingOccurrences; a space followed by U+0903 is replaced.
    #expect(swift.pieceIDs(" \u{301}") == rust.pieceIDs(" \u{301}"))
    #expect(swift.pieceIDs(" \u{903}") == rust.pieceIDs(" \u{903}"))
    #expect(swift.pieceIDs(" \u{301}") != swift.pieceIDs("\u{2581}\u{301}"))

    // JSONSerialization removes one leading U+FEFF from decoded strings; the
    // unified Rust reader matches that in the feeling tokenizer loader.
    let bomText = "{\"added_tokens\":[{\"id\":1,\"content\":\"<s>\"},{\"id\":2,\"content\":\"</s>\"}],"
        + "\"model\":{\"type\":\"Unigram\",\"unk_id\":0,\"vocab\":[[\"<unk>\",0],[\"<s>\",0],[\"</s>\",0],"
        + "[\"\u{FEFF}\",-1],[\"\u{FEFF}\u{FEFF}\",-2]]}}"
    let swiftBOM = try FeelingTokenizer(tokenizerJSON: Data(bomText.utf8), backend: .swift)
    let rustBOM = try FeelingTokenizer(tokenizerJSON: Data(bomText.utf8), backend: .rust)
    #expect(swiftBOM.pieceIDs("\u{FEFF}") == rustBOM.pieceIDs("\u{FEFF}"))
    #expect(rustBOM.pieceIDs("\u{FEFF}") == [4])
}

@Test func feelingClassifierModelFailuresStaySwiftWithoutFallback() throws {
    struct BrokenRunner: FeelingModelRunning {
        let values: [Float]
        func probabilities(tokenIDs: [Int32]) throws -> [Float] { values }
    }
    let fixture = syntheticTokenizer()
    let rust = try FeelingTokenizer(tokenizerJSON: fixture.data, backend: .rust)
    let order: [OllamaSpeechEmotion] = [.neutral, .happy]
    let nanClassifier = FeelingClassifier(tokenizer: rust, feelings: order,
                                          runner: BrokenRunner(values: [.nan, 0.5]))
    let counts = feelingCapture { #expect(nanClassifier.estimate(reply: "あ") == nil) }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(counts.rust == 1 && counts.fallback == 0, "\(counts)")
    #endif
    let shortClassifier = FeelingClassifier(tokenizer: rust, feelings: order,
                                            runner: BrokenRunner(values: [0.5]))
    let shortCounts = feelingCapture { #expect(shortClassifier.estimate(reply: "あ") == nil) }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(shortCounts.rust == 1 && shortCounts.fallback == 0, "\(shortCounts)")
    #endif
    let emptyCounts = feelingCapture { #expect(shortClassifier.estimate(reply: "   ") == nil) }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(emptyCounts.rust == 0 && emptyCounts.fallback == 0, "\(emptyCounts)")
    #endif
}

@Test func feelingTokensRecordsSuccessOnceForEachEntry() throws {
    let fixture = syntheticTokenizer()
    var tokenizer: FeelingTokenizer?
    let initCounts = feelingCapture {
        tokenizer = try? FeelingTokenizer(tokenizerJSON: fixture.data, backend: .rust)
    }
    let loaded = try #require(tokenizer)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(initCounts.rust == 1 && initCounts.fallback == 0, "\(initCounts)")
    #endif
    let pieceCounts = feelingCapture { _ = loaded.pieceIDs("あいう") }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(pieceCounts.rust == 1 && pieceCounts.fallback == 0, "\(pieceCounts)")
    #endif
    let encodeCounts = feelingCapture { _ = loaded.encode("あいう", maxTokens: 16) }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(encodeCounts.rust == 1 && encodeCounts.fallback == 0, "\(encodeCounts)")
    #endif
}
#endif

#if DEBUG && CASTOR_RUST_CORE
@Test func feelingTokensHookFallsBackOnceAtSelectedCallIndex() throws {
    let fixture = syntheticTokenizer()
    let swift = try FeelingTokenizer(tokenizerJSON: fixture.data, backend: .swift)

    // init failure: one fallback, tokenizer stays Swift afterwards.
    RustPhase5TestHooks.failNext(.feelingTokens)
    var fallbackTokenizer: FeelingTokenizer?
    let initFailed = feelingCapture {
        fallbackTokenizer = try? FeelingTokenizer(tokenizerJSON: fixture.data, backend: .rust)
    }
    let loaded = try #require(fallbackTokenizer)
    #expect(loaded.pieceIDs("あいう") == swift.pieceIDs("あいう"))
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(initFailed.rust == 0 && initFailed.fallback == 1, "\(initFailed)")
    #endif
    let later = feelingCapture { _ = loaded.pieceIDs("あいう") }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(later.rust == 0 && later.fallback == 0, "\(later)")
    #endif

    // Call index 1: init passes, pieceIDs fails once, the handle is retained
    // and the next call uses Rust again.
    RustPhase5TestHooks.failNext(.feelingTokens, after: 1)
    var tokenizer: FeelingTokenizer?
    var pieces: [Int32] = []
    let sequenced = feelingCapture {
        tokenizer = try? FeelingTokenizer(tokenizerJSON: fixture.data, backend: .rust)
        pieces = tokenizer?.pieceIDs("あいう") ?? []
    }
    let loadedSequenced = try #require(tokenizer)
    #expect(pieces == swift.pieceIDs("あいう"))
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(sequenced.rust == 1 && sequenced.fallback == 1, "\(sequenced)")
    #endif
    let recovered = feelingCapture { _ = loadedSequenced.encode("a b", maxTokens: 4) }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(recovered.rust == 1 && recovered.fallback == 0, "\(recovered)")
    #endif

    // encode failure falls back once and matches Swift.
    RustPhase5TestHooks.failNext(.feelingTokens)
    var encoded: [Int32] = []
    let encodeFailed = feelingCapture { encoded = loadedSequenced.encode("a b", maxTokens: 4) }
    #expect(encoded == swift.encode("a b", maxTokens: 4))
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(encodeFailed.rust == 0 && encodeFailed.fallback == 1, "\(encodeFailed)")
    #endif
    RustPhase5TestHooks.clear(.feelingTokens)
}
#endif
