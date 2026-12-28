import ArilsCore
import Foundation
#if CASTOR_RUST_CORE
import CCastorCore
#endif

/// Incrementally pulls out complete sentences from plain-text tokens streamed by Ollama, so the
/// on-device voice path can start text-to-speech on the first sentence before the whole reply has
/// finished generating.
///
/// This is intentionally separate from `OllamaResponseParser`/`PetSpeechSegmenter`: it only deals
/// with *plain* streamed text (no JSON schema), and it must be safe to call repeatedly as more
/// text arrives without ever emitting the same sentence twice or emitting a sentence that might
/// still grow (e.g. "3." inside "3.14" must not be treated as a sentence end).
///
/// Used only by the pipelined on-device streaming path added for TTFA. The structured JSON
/// fallback chain in `OllamaClient.chat(...)` and `OllamaResponseParser` are unrelated and
/// unchanged by this type.
public nonisolated struct OllamaStreamingSentenceExtractor {
    private static let sentenceEndings: Set<Character> = [".", "!", "?", "。", "！", "？"]
    private static let closingCharacters: Set<Character> = ["\"", "'", "”", "’", "」", "』", "）", ")", "]", "】"]

    /// Characters accumulated so far that have not yet been emitted as a completed sentence.
    public private(set) var pendingText: String = ""

    private var engine: SwiftSentenceEngine

    #if CASTOR_RUST_CORE
    private enum StreamEvent {
        case append(String)
        case flush
    }

    private final class RustStreamBox {
        var handle: OpaquePointer?
        deinit {
            if let handle { castor_conversation_handle_free(handle) }
        }
    }

    private var initialText: String
    private var rustBox: RustStreamBox?
    private var events: [StreamEvent] = []
    private var returnedCount = 0
    private var rustDisabled = false
    private var swiftStateAdvanced = false
    #endif

    /// Appends newly streamed text and returns any sentences that can now be safely emitted, in
    /// order. Whitespace inside a sentence is preserved as streamed; trimming happens per emitted
    /// sentence.
    public mutating func append(_ delta: String, backend: CoreBackend = .automatic) -> [String] {
        guard !delta.isEmpty else {
            return []
        }
        #if CASTOR_RUST_CORE
        if !rustDisabled && !swiftStateAdvanced && backend.runsRust(.sentenceStream) {
            events.append(.append(delta))
            if rustPhase5ShouldFail(.sentenceStream) {
                RustCoreActivity.recordFallback(.sentenceStream)
                return replayFallback()
            }
            if let handle = ensureRustHandle() {
                switch Self.rustAppend(handle, delta: delta) {
                case .success(let success):
                    RustCoreActivity.recordRust(.sentenceStream)
                    pendingText = success.pending
                    returnedCount += success.sentences.count
                    return success.sentences
                case .failed:
                    RustCoreActivity.recordFallback(.sentenceStream)
                    return replayFallback()
                }
            }
            RustCoreActivity.recordFallback(.sentenceStream)
            return replayFallback()
        }
        #endif
        let emitted = engine.append(delta)
        pendingText = engine.pendingText
        #if CASTOR_RUST_CORE
        swiftStateAdvanced = true
        #endif
        return emitted
    }

    /// Call once the stream has finished. Returns any leftover text as a final "sentence" (it may
    /// not end with punctuation, e.g. the model stopped mid-clause), or nil if nothing remains.
    public mutating func flushRemainder(backend: CoreBackend = .automatic) -> String? {
        #if CASTOR_RUST_CORE
        if !rustDisabled && !swiftStateAdvanced && backend.runsRust(.sentenceStream) {
            events.append(.flush)
            if rustPhase5ShouldFail(.sentenceStream) {
                RustCoreActivity.recordFallback(.sentenceStream)
                return replayFallback().first
            }
            if let handle = ensureRustHandle() {
                switch Self.rustFlush(handle) {
                case .success(let remainder):
                    RustCoreActivity.recordRust(.sentenceStream)
                    returnedCount += remainder == nil ? 0 : 1
                    pendingText = ""
                    return remainder
                case .failed:
                    RustCoreActivity.recordFallback(.sentenceStream)
                    return replayFallback().first
                }
            }
            RustCoreActivity.recordFallback(.sentenceStream)
            return replayFallback().first
        }
        #endif
        let remainder = engine.flushRemainder()
        pendingText = engine.pendingText
        #if CASTOR_RUST_CORE
        swiftStateAdvanced = true
        #endif
        return remainder
    }

    public init(pendingText: String = "") {
        self.pendingText = pendingText
        self.engine = SwiftSentenceEngine(pendingText: pendingText)
        #if CASTOR_RUST_CORE
        self.initialText = pendingText
        #endif
    }

    #if CASTOR_RUST_CORE
    private mutating func ensureRustHandle() -> OpaquePointer? {
        if let handle = rustBox?.handle {
            return handle
        }
        let bytes = Array(initialText.utf8)
        var pointer: OpaquePointer?
        let status: Int32 = bytes.withUnsafeBufferPointer { buffer in
            if let base = buffer.baseAddress {
                return castor_conversation_sentence_stream_create(base, buffer.count, &pointer)
            }
            var dummy: UInt8 = 0
            return withUnsafePointer(to: &dummy) {
                castor_conversation_sentence_stream_create($0, 0, &pointer)
            }
        }
        guard status == Int32(CASTOR_CONVERSATION_OK), let pointer else {
            return nil
        }
        let box = RustStreamBox()
        box.handle = pointer
        rustBox = box
        return pointer
    }

    /// Replays every received stream event from the start through the Swift engine,
    /// discarding the outputs already returned to the caller so no sentence is spoken
    /// twice. Returns the outputs belonging to the current call.
    private mutating func replayFallback() -> [String] {
        var replay = SwiftSentenceEngine(pendingText: initialText)
        var skipped = 0
        var produced: [String] = []
        func accept(_ output: String?) {
            guard let output else { return }
            if skipped < returnedCount {
                skipped += 1
            } else {
                produced.append(output)
            }
        }
        for event in events {
            switch event {
            case .append(let chunk):
                for sentence in replay.append(chunk) {
                    accept(sentence)
                }
            case .flush:
                accept(replay.flushRemainder())
            }
        }
        engine = replay
        pendingText = replay.pendingText
        returnedCount += produced.count
        events.removeAll()
        rustBox = nil
        rustDisabled = true
        return produced
    }

    private struct RustAppendSuccess {
        let sentences: [String]
        let pending: String
    }

    private enum RustAppendResult {
        case success(RustAppendSuccess)
        case failed
    }

    private enum RustFlushResult {
        case success(String?)
        case failed
    }

    private static func decodeUTF8(_ slice: UnsafeRawBufferPointer) -> String? {
        guard String(bytes: slice, encoding: .utf8) != nil else { return nil }
        // String(bytes:encoding:) strips a leading UTF-8 BOM; decoding keeps
        // every scalar of the validated UTF-8 payload.
        return String(decoding: slice, as: UTF8.self)
    }

    private static func rustAppend(
        _ handle: OpaquePointer,
        delta: String
    ) -> RustAppendResult {
        let bytes = Array(delta.utf8)
        var pointer: UnsafeMutablePointer<UInt8>?
        var length = 0
        let status: Int32 = bytes.withUnsafeBufferPointer { buffer in
            if let base = buffer.baseAddress {
                return castor_conversation_sentence_stream_append(
                    handle, base, buffer.count, &pointer, &length)
            }
            var dummy: UInt8 = 0
            return withUnsafePointer(to: &dummy) {
                castor_conversation_sentence_stream_append(handle, $0, 0, &pointer, &length)
            }
        }
        guard status == Int32(CASTOR_CONVERSATION_OK), let pointer, length >= 16 else {
            return .failed
        }
        defer { castor_conversation_result_free(pointer, length) }
        let blob = UnsafeRawBufferPointer(start: pointer, count: length)
        func u32(_ offset: Int) -> UInt32 {
            UInt32(blob[offset]) | UInt32(blob[offset + 1]) << 8
                | UInt32(blob[offset + 2]) << 16 | UInt32(blob[offset + 3]) << 24
        }
        guard blob[0] == 0x43, blob[1] == 0x53, blob[2] == 0x53, blob[3] == 0x54,
              u32(4) == 1 else { return .failed }
        let count = Int(u32(8))
        let pendingLength = Int(u32(12))
        guard count <= (length - 16) / 4 else { return .failed }
        var sentences: [String] = []
        sentences.reserveCapacity(count)
        var offset = 16
        for _ in 0..<count {
            guard offset + 4 <= length else { return .failed }
            let sentenceLength = Int(u32(offset))
            offset += 4
            guard sentenceLength <= length - offset else { return .failed }
            let slice = UnsafeRawBufferPointer(rebasing: blob[offset..<(offset + sentenceLength)])
            guard let sentence = decodeUTF8(slice) else { return .failed }
            sentences.append(sentence)
            offset += sentenceLength
        }
        guard pendingLength == length - offset else { return .failed }
        let pendingSlice = UnsafeRawBufferPointer(rebasing: blob[offset..<length])
        guard let pending = decodeUTF8(pendingSlice) else { return .failed }
        return .success(RustAppendSuccess(sentences: sentences, pending: pending))
    }

    private static func rustFlush(
        _ handle: OpaquePointer
    ) -> RustFlushResult {
        var pointer: UnsafeMutablePointer<UInt8>?
        var length = 0
        let status = castor_conversation_sentence_stream_flush(handle, &pointer, &length)
        guard status == Int32(CASTOR_CONVERSATION_OK), let pointer, length >= 16 else {
            return .failed
        }
        defer { castor_conversation_result_free(pointer, length) }
        let blob = UnsafeRawBufferPointer(start: pointer, count: length)
        func u32(_ offset: Int) -> UInt32 {
            UInt32(blob[offset]) | UInt32(blob[offset + 1]) << 8
                | UInt32(blob[offset + 2]) << 16 | UInt32(blob[offset + 3]) << 24
        }
        guard blob[0] == 0x43, blob[1] == 0x53, blob[2] == 0x46, blob[3] == 0x4C,
              u32(4) == 1 else { return .failed }
        let present = u32(8)
        let textLength = Int(u32(12))
        guard present <= 1, textLength == length - 16 else { return .failed }
        if present == 0 {
            return .success(nil)
        }
        let slice = UnsafeRawBufferPointer(rebasing: blob[16..<length])
        guard let text = decodeUTF8(slice) else { return .failed }
        return .success(text)
    }
    #endif
}

/// Pure Swift sentence extractor used directly for `.swift`/unlinked builds and
/// for replaying the accumulated stream after a Rust failure.
private struct SwiftSentenceEngine {
    private static let sentenceEndings: Set<Character> = [".", "!", "?", "。", "！", "？"]
    private static let closingCharacters: Set<Character> = ["\"", "'", "”", "’", "」", "』", "）", ")", "]", "】"]

    var pendingText: String = ""

    init(pendingText: String = "") {
        self.pendingText = pendingText
    }

    mutating func append(_ delta: String) -> [String] {
        guard !delta.isEmpty else {
            return []
        }
        pendingText += delta

        var emitted: [String] = []
        while let (sentence, remainder) = Self.extractLeadingSentence(from: pendingText) {
            let trimmed = sentence.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty {
                emitted.append(trimmed)
            }
            pendingText = remainder
        }
        return emitted
    }

    mutating func flushRemainder() -> String? {
        let trimmed = pendingText.trimmingCharacters(in: .whitespacesAndNewlines)
        pendingText = ""
        return trimmed.isEmpty ? nil : trimmed
    }

    private static func extractLeadingSentence(from text: String) -> (sentence: String, remainder: String)? {
        guard let terminatorIndex = firstUnambiguousTerminator(in: text) else {
            return nil
        }
        var boundary = text.index(after: terminatorIndex)
        while boundary < text.endIndex, closingCharacters.contains(text[boundary]) {
            boundary = text.index(after: boundary)
        }
        let sentence = String(text[text.startIndex..<boundary])
        let remainder = String(text[boundary...])
        return (sentence, remainder)
    }

    private static func firstUnambiguousTerminator(in text: String) -> String.Index? {
        for index in text.indices {
            let character = text[index]
            guard sentenceEndings.contains(character) else {
                continue
            }
            if isSentenceEnding(character, at: index, in: text) {
                return index
            }
        }
        return nil
    }

    private static func isSentenceEnding(
        _ character: Character,
        at index: String.Index,
        in text: String
    ) -> Bool {
        guard character == "." else {
            return true
        }
        let previousIndex: String.Index? = index > text.startIndex ? text.index(before: index) : nil
        let nextIndex = text.index(after: index)
        guard nextIndex < text.endIndex else {
            if let previousIndex, text[previousIndex].isNumber {
                return false
            }
            return true
        }
        let isEmbeddedBetweenReadableCharacters =
            previousIndex.map { text[$0].isLetter || text[$0].isNumber } == true
            && (text[nextIndex].isLetter || text[nextIndex].isNumber)
        return !isEmbeddedBetweenReadableCharacters
    }
}
