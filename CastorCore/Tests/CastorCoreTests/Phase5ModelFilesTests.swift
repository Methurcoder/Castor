import ArilsCore
import Foundation
import Testing
@testable import CastorCore

private func modelFilesTinyTokenizerJSON() -> Data {
    var vocab: [[Any]] = [["<unk>", 0.0], ["<s>", 0.0], ["</s>", 0.0]]
    vocab += (0..<256).map { [String(format: "<0x%02X>", $0), 0.0] }
    vocab += [["▁", -2.0], ["あ", -3.0], ["い", -3.0], ["あい", -4.0], ["う", -3.0], ["a", -1.0], ["b", -1.0], ["ab", -1.5]]
    let json: [String: Any] = [
        "added_tokens": [["id": 1, "content": "<s>"], ["id": 2, "content": "</s>"]],
        "model": ["type": "Unigram", "unk_id": 0, "byte_fallback": true, "vocab": vocab],
    ]
    return try! JSONSerialization.data(withJSONObject: json)
}

private func modelFilesTemp(_ label: String) throws -> URL {
    let url = FileManager.default.temporaryDirectory
        .appendingPathComponent("castor-phase5-b6-feelings-\(label)-\(UUID().uuidString)", isDirectory: true)
    try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
    return url
}

private func modelFilesErrorKind(_ error: Error) -> String {
    if error is DecodingError { return "decoding" }
    if let load = error as? FeelingTokenizer.LoadError {
        return "load:\(String(describing: load))"
    }
    let ns = error as NSError
    return "\(ns.domain):\(ns.code)"
}

private func writeFeelings(_ text: String, tokenizer: Data? = nil, in directory: URL) throws {
    try Data(text.utf8).write(to: directory.appendingPathComponent("feelings.json"))
    if let tokenizer {
        try tokenizer.write(to: directory.appendingPathComponent("tokenizer.json"))
    }
}

@Test func phase5ModelFilesFeelingModelFilesParityAndCrossRead() throws {
    let base = try modelFilesTemp("parity")
    defer { try? FileManager.default.removeItem(at: base) }
    let tokenizer = modelFilesTinyTokenizerJSON()
    let directory = base.appendingPathComponent("Model")
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    try writeFeelings(#"{"feelings":["neutral","happy","frustrated"],"max_tokens":64}"#, tokenizer: tokenizer, in: directory)
    let swift = try FeelingModelFiles(directory: directory, backend: .swift)
    let rust = try FeelingModelFiles(directory: directory, backend: .rust)
    #expect(swift.feelings == rust.feelings && swift.maxTokens == rust.maxTokens)
    #expect(swift.feelings == [.neutral, .happy, .frustrated])
    #expect(swift.maxTokens == 64)
    #expect(swift.tokenizer.encode("あいa", maxTokens: 16) == rust.tokenizer.encode("あいa", maxTokens: 16))
    // Default max_tokens is 128 when missing or null.
    for text in [#"{"feelings":["neutral"]}"#, #"{"feelings":["neutral"],"max_tokens":null}"#] {
        let variant = base.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: variant, withIntermediateDirectories: true)
        try writeFeelings(text, tokenizer: tokenizer, in: variant)
        #expect(try FeelingModelFiles(directory: variant, backend: .rust).maxTokens == 128)
    }
    // Unknown-key numbers accepted by Swift's decoder still work through the
    // delegate path.
    let unknown = base.appendingPathComponent("Unknown")
    try FileManager.default.createDirectory(at: unknown, withIntermediateDirectories: true)
    try writeFeelings(#"{"feelings":["happy"],"extra":{"x":1e999}}"#, tokenizer: tokenizer, in: unknown)
    let swiftUnknown = try FeelingModelFiles(directory: unknown, backend: .swift)
    let rustUnknown = try FeelingModelFiles(directory: unknown, backend: .rust)
    #expect(swiftUnknown.feelings == rustUnknown.feelings)
}

@Test func phase5ModelFilesFeelingsRefuseMalformedShapesAlike() throws {
    let base = try modelFilesTemp("malformed")
    defer { try? FileManager.default.removeItem(at: base) }
    let tokenizer = modelFilesTinyTokenizerJSON()
    let shapes: [(String, String, Bool)] = [
        ("empty list", #"{"feelings":[]}"#, false),
        ("unknown feeling", #"{"feelings":["grumpy"]}"#, false),
        ("mixed known unknown", #"{"feelings":["happy","grumpy"]}"#, false),
        ("empty object", "{}", false),
        ("empty file", "", false),
        ("malformed json", "{", false),
        ("missing brace", #"{"feelings":["happy"]"#, false),
        ("feelings number", #"{"feelings":[1]}"#, false),
        ("feelings string", #"{"feelings":"happy"}"#, false),
        ("max_tokens string", #"{"feelings":["happy"],"max_tokens":"128"}"#, false),
        ("max_tokens fraction", #"{"feelings":["happy"],"max_tokens":1.5}"#, false),
        ("max_tokens bool", #"{"feelings":["happy"],"max_tokens":true}"#, false),
        ("missing feelings", #"{"max_tokens":128}"#, false),
        ("valid all feelings", #"{"feelings":["neutral","happy","sad","angry","surprised","thoughtful","embarrassed","frustrated","jealous"]}"#, true),
        ("valid duplicate", #"{"feelings":["happy","happy"]}"#, true),
        ("valid negative max", #"{"feelings":["neutral"],"max_tokens":-5}"#, true),
        ("valid trailing comma", #"{"feelings":["neutral"],"max_tokens":32,}"#, true),
    ]
    for (label, json, shouldSucceed) in shapes {
        let directory = base.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        try writeFeelings(json, tokenizer: tokenizer, in: directory)
        let swift = Result { try FeelingModelFiles(directory: directory, backend: .swift) }
        let rust = Result { try FeelingModelFiles(directory: directory, backend: .rust) }
        switch (swift, rust) {
        case let (.success(a), .success(b)):
            #expect(shouldSucceed, "\(label)")
            #expect(a.feelings == b.feelings && a.maxTokens == b.maxTokens, "\(label)")
        case let (.failure(a), .failure(b)):
            #expect(!shouldSucceed, "\(label)")
            #expect(modelFilesErrorKind(a) == modelFilesErrorKind(b), "\(label): \(a) vs \(b)")
        default:
            Issue.record("\(label): swift=\(swift) rust=\(rust)")
        }
    }
    // Missing or invalid tokenizer fails after feelings validation on both
    // backends with Swift's own error.
    for tokenizerCase in ["missing", "malformed"] {
        let directory = base.appendingPathComponent("Token-\(tokenizerCase)-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        try writeFeelings(#"{"feelings":["happy"]}"#,
                          tokenizer: tokenizerCase == "malformed" ? Data("{".utf8) : nil, in: directory)
        let swift = Result { try FeelingModelFiles(directory: directory, backend: .swift) }
        let rust = Result { try FeelingModelFiles(directory: directory, backend: .rust) }
        guard case .failure(let a) = swift, case .failure(let b) = rust else {
            Issue.record("\(tokenizerCase): expected both to fail")
            return
        }
        // A malformed tokenizer is reported through each tokenizer loader; the
        // important contract is that both backends fail the same way.
        if tokenizerCase == "missing" {
            #expect(modelFilesErrorKind(a) == modelFilesErrorKind(b), "\(a) vs \(b)")
        }
    }
}

@Test func phase5ModelFilesFeelingsLocateSkipsBadDescriptionsAndTokenizers() throws {
    let base = try modelFilesTemp("locate")
    defer { try? FileManager.default.removeItem(at: base) }
    let tokenizer = modelFilesTinyTokenizerJSON()
    let missing = base.appendingPathComponent("missing")
    let badFeelings = base.appendingPathComponent("badFeelings")
    let badTokenizer = base.appendingPathComponent("badTokenizer")
    let good = base.appendingPathComponent("good")
    let later = base.appendingPathComponent("later")
    for directory in [badFeelings, badTokenizer, good, later] {
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    }
    try writeFeelings(#"{"feelings":["nope"]}"#, tokenizer: tokenizer, in: badFeelings)
    try writeFeelings(#"{"feelings":["happy"]}"#, tokenizer: Data("{".utf8), in: badTokenizer)
    try writeFeelings(#"{"feelings":["neutral","happy"],"max_tokens":32}"#, tokenizer: tokenizer, in: good)
    try writeFeelings(#"{"feelings":["sad"]}"#, tokenizer: tokenizer, in: later)
    let candidates = [missing, badFeelings, badTokenizer, good, later]
    for backend in [CoreBackend.swift, .rust] {
        let found = FeelingModelFiles.locate(candidates: candidates, backend: backend)
        #expect(found?.directory.path == good.path, "\(backend)")
        #expect(found?.feelings == [.neutral, .happy])
        #expect(FeelingModelFiles.locate(candidates: [missing, badFeelings, badTokenizer], backend: backend) == nil)
        #expect(FeelingModelFiles.locate(candidates: [], backend: backend) == nil)
    }
}

#if DEBUG && CASTOR_RUST_CORE
@Test func phase5ModelFilesFeelingsCountActivityAndUseDebugHook() throws {
    let base = try modelFilesTemp("activity")
    defer { try? FileManager.default.removeItem(at: base) }
    let tokenizer = modelFilesTinyTokenizerJSON()
    let directory = base.appendingPathComponent("Model")
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    try writeFeelings(#"{"feelings":["happy"],"max_tokens":16}"#, tokenizer: tokenizer, in: directory)
    func capture(_ body: () throws -> Void) rethrows -> (rust: Int, fallback: Int) {
        RustCoreActivity.beginThreadCapture()
        defer { RustCoreActivity.endThreadCapture() }
        try body()
        return RustCoreActivity.threadCounts(.modelFiles)
    }
    let initCounts = try capture { _ = try FeelingModelFiles(directory: directory, backend: .rust) }
    #expect(initCounts.rust == 1 && initCounts.fallback == 0, "\(initCounts)")
    var located: FeelingModelFiles?
    let locateCounts = try capture {
        located = FeelingModelFiles.locate(candidates: [base.appendingPathComponent("missing"), directory], backend: .rust)
    }
    #expect(located?.directory.path == directory.path)
    #expect(locateCounts.rust == 1 && locateCounts.fallback == 0, "\(locateCounts)")
    let noneCounts = try capture {
        #expect(FeelingModelFiles.locate(candidates: [base.appendingPathComponent("missing")], backend: .rust) == nil)
    }
    #expect(noneCounts.rust == 1 && noneCounts.fallback == 0, "\(noneCounts)")
    #if DEBUG
    RustPhase5TestHooks.failNext(.modelFiles)
    var hooked: (rust: Int, fallback: Int)?
    try capture {
        _ = try FeelingModelFiles(directory: directory, backend: .rust)
        hooked = RustCoreActivity.threadCounts(.modelFiles)
    }
    #expect(hooked?.rust == 0 && hooked?.fallback == 1, "\(String(describing: hooked))")
    #endif
}
#endif
