import ArilsCore
import Foundation
#if CASTOR_RUST_CORE
import CCastorCore
#endif

/// Unigram (SentencePiece-style) tokenizer for the feeling classifier, read from
/// a Hugging Face `tokenizer.json`. Reproduces `tokenizers` for this model's
/// settings: no normalizer, Metaspace (spaces become "▁", nothing prepended, no
/// split), Viterbi over Unicode scalars with unknown characters falling back to
/// their UTF-8 bytes (`<0xNN>`), then `<s> … </s>`. Checked against the Python
/// tokenizer on ~1,000 lines (see FeelingTokenizerTests).
public nonisolated struct FeelingTokenizer: Sendable {
    public enum LoadError: Error, Sendable { case notUnigram, malformed(String) }

    private struct Piece: Sendable { let id: Int32; let score: Double }

    /// Immutable Swift implementation used as the authoritative fallback.
    private final class SwiftState: @unchecked Sendable {
        let pieces: [String: Piece]
        let maxPieceScalars: Int
        let unknownScore: Double
        let unknownID: Int32
        let byteIDs: [Int32?]
        let beginID: Int32
        let endID: Int32

        init(tokenizerJSON data: Data) throws {
            guard let root = try JSONSerialization.jsonObject(with: data) as? [String: Any],
                  let model = root["model"] as? [String: Any] else { throw LoadError.malformed("no model") }
            guard model["type"] as? String == "Unigram" else { throw LoadError.notUnigram }
            guard let vocab = model["vocab"] as? [[Any]], !vocab.isEmpty else { throw LoadError.malformed("no vocab") }
            var pieces: [String: Piece] = [:]
            pieces.reserveCapacity(vocab.count)
            var minScore = Double.greatestFiniteMagnitude
            var longest = 1
            for (index, entry) in vocab.enumerated() {
                guard entry.count == 2, let piece = entry[0] as? String, let score = (entry[1] as? NSNumber)?.doubleValue else {
                    throw LoadError.malformed("vocab entry \(index)")
                }
                // First occurrence wins, as in tokenizers' token_to_ids.
                if pieces[piece] == nil { pieces[piece] = Piece(id: Int32(index), score: score) }
                minScore = min(minScore, score)
                longest = max(longest, piece.unicodeScalars.count)
            }
            self.pieces = pieces
            maxPieceScalars = longest
            unknownScore = minScore - 10 // tokenizers' K_UNK_PENALTY
            unknownID = Int32((model["unk_id"] as? NSNumber)?.intValue ?? 0)
            byteIDs = (0..<256).map { byte in pieces[String(format: "<0x%02X>", byte)]?.id }
            let added = (root["added_tokens"] as? [[String: Any]]) ?? []
            func special(_ text: String) -> Int32? {
                if let token = added.first(where: { $0["content"] as? String == text }), let id = token["id"] as? NSNumber { return id.int32Value }
                return pieces[text]?.id
            }
            guard let begin = special("<s>"), let end = special("</s>") else { throw LoadError.malformed("no <s> or </s>") }
            beginID = begin
            endID = end
        }

        /// Token ids for `text`, wrapped in `<s> … </s>`, at most `maxTokens` long.
        func encode(_ text: String, maxTokens: Int = 128) -> [Int32] {
            var ids = pieceIDs(text)
            let room = max(0, maxTokens - 2)
            if ids.count > room { ids.removeLast(ids.count - room) }
            return [beginID] + ids + [endID]
        }

        /// The Viterbi segmentation of `text` into vocabulary ids (no specials).
        func pieceIDs(_ text: String) -> [Int32] {
            let scalars = Array(text.replacingOccurrences(of: " ", with: "\u{2581}").unicodeScalars)
            guard !scalars.isEmpty else { return [] }
            let count = scalars.count
            // best[i]: best path covering scalars[0..<i]
            var bestScore = [Double](repeating: 0, count: count + 1)
            var bestStart = [Int](repeating: -1, count: count + 1)
            var bestID = [Int32](repeating: 0, count: count + 1)
            bestStart[0] = 0
            var view = String.UnicodeScalarView()
            for start in 0..<count {
                let base = bestScore[start]
                var hasSingle = false
                view.removeAll(keepingCapacity: true)
                for end in (start + 1)...min(count, start + maxPieceScalars) {
                    view.append(scalars[end - 1])
                    guard let piece = pieces[String(view)] else { continue }
                    let candidate = base + piece.score
                    if bestStart[end] < 0 || candidate > bestScore[end] {
                        bestScore[end] = candidate; bestStart[end] = start; bestID[end] = piece.id
                    }
                    if end == start + 1 { hasSingle = true }
                }
                if !hasSingle {
                    let candidate = base + unknownScore
                    if bestStart[start + 1] < 0 || candidate > bestScore[start + 1] {
                        bestScore[start + 1] = candidate; bestStart[start + 1] = start; bestID[start + 1] = unknownID
                    }
                }
            }
            var spans: [(start: Int, end: Int, id: Int32)] = []
            var end = count
            while end > 0 {
                let start = bestStart[end]
                spans.append((start, end, bestID[end]))
                end = start
            }
            var ids: [Int32] = []
            for span in spans.reversed() {
                guard span.id == unknownID else { ids.append(span.id); continue }
                // Byte fallback: an unknown character becomes its UTF-8 bytes.
                var piece = String.UnicodeScalarView()
                piece.append(contentsOf: scalars[span.start..<span.end])
                let bytes = Array(String(piece).utf8)
                if bytes.allSatisfy({ byteIDs[Int($0)] != nil }) {
                    ids += bytes.map { byteIDs[Int($0)]! }
                } else {
                    ids.append(unknownID)
                }
            }
            return ids
        }
    }

    /// Lazily parses the Swift fallback state only if a loaded Rust tokenizer
    /// later needs to fall back for a segmentation or encode call.
    private final class LazySwiftState: @unchecked Sendable {
        private let data: Data
        private let lock = NSLock()
        private var cached: SwiftState?
        private var failed = false

        init(data: Data) { self.data = data }

        func state() -> SwiftState? {
            lock.lock()
            defer { lock.unlock() }
            if let cached { return cached }
            if failed { return nil }
            if let parsed = try? SwiftState(tokenizerJSON: data) {
                cached = parsed
                return parsed
            }
            failed = true
            return nil
        }
    }

    #if CASTOR_RUST_CORE
    private final class RustTokenizerHandle: @unchecked Sendable {
        let handle: OpaquePointer
        init(handle: OpaquePointer) { self.handle = handle }
        deinit { castor_conversation_handle_free(handle) }
    }
    #endif

    private let swiftState: SwiftState?
    private let lazySwift: LazySwiftState?
    #if CASTOR_RUST_CORE
    private let rustHandle: RustTokenizerHandle?
    #endif
    public let beginID: Int32
    public let endID: Int32

    public init(tokenizerJSON data: Data, backend: CoreBackend = .automatic) throws {
        #if CASTOR_RUST_CORE
        if backend.runsRust(.feelingTokens) {
            if rustPhase5ShouldFail(.feelingTokens) {
                RustCoreActivity.recordFallback(.feelingTokens)
            } else {
                switch Self.loadRust(data) {
                case .success(let handle, let begin, let end):
                    RustCoreActivity.recordRust(.feelingTokens)
                    rustHandle = RustTokenizerHandle(handle: handle)
                    swiftState = nil
                    lazySwift = LazySwiftState(data: data)
                    beginID = begin
                    endID = end
                    return
                case .malformed:
                    // Rust rejected the document. Retry Swift so invalid input
                    // throws the exact Swift error; if Swift accepts it, count
                    // one Rust fallback.
                    do {
                        let state = try SwiftState(tokenizerJSON: data)
                        RustCoreActivity.recordFallback(.feelingTokens)
                        rustHandle = nil
                        swiftState = state
                        lazySwift = nil
                        beginID = state.beginID
                        endID = state.endID
                        return
                    } catch {
                        throw error
                    }
                case .failed:
                    RustCoreActivity.recordFallback(.feelingTokens)
                }
            }
        }
        #endif
        let state = try SwiftState(tokenizerJSON: data)
        #if CASTOR_RUST_CORE
        rustHandle = nil
        #endif
        swiftState = state
        lazySwift = nil
        beginID = state.beginID
        endID = state.endID
    }

    /// Token ids for `text`, wrapped in `<s> … </s>`, at most `maxTokens` long.
    public func encode(_ text: String, maxTokens: Int = 128) -> [Int32] {
        #if CASTOR_RUST_CORE
        if let rustHandle {
            if rustPhase5ShouldFail(.feelingTokens) {
                RustCoreActivity.recordFallback(.feelingTokens)
            } else {
                switch Self.encodeRust(handle: rustHandle.handle, text: text, maxTokens: maxTokens) {
                case .success(let ids):
                    RustCoreActivity.recordRust(.feelingTokens)
                    return ids
                case .failed:
                    RustCoreActivity.recordFallback(.feelingTokens)
                }
            }
            if let state = lazySwift?.state() ?? swiftState {
                return state.encode(text, maxTokens: maxTokens)
            }
            return [beginID, endID]
        }
        #endif
        if let swiftState { return swiftState.encode(text, maxTokens: maxTokens) }
        return []
    }

    /// The Viterbi segmentation of `text` into vocabulary ids (no specials).
    public func pieceIDs(_ text: String) -> [Int32] {
        #if CASTOR_RUST_CORE
        if let rustHandle {
            if rustPhase5ShouldFail(.feelingTokens) {
                RustCoreActivity.recordFallback(.feelingTokens)
            } else {
                switch Self.pieceIDsRust(handle: rustHandle.handle, text: text) {
                case .success(let ids):
                    RustCoreActivity.recordRust(.feelingTokens)
                    return ids
                case .failed:
                    RustCoreActivity.recordFallback(.feelingTokens)
                }
            }
            if let state = lazySwift?.state() ?? swiftState {
                return state.pieceIDs(text)
            }
            return []
        }
        #endif
        if let swiftState { return swiftState.pieceIDs(text) }
        return []
    }

    #if CASTOR_RUST_CORE
    private enum RustLoadResult {
        case success(OpaquePointer, Int32, Int32)
        case malformed
        case failed
    }

    private enum RustTokenResult {
        case success([Int32])
        case failed
    }

    private static func loadRust(_ data: Data) -> RustLoadResult {
        var handle: OpaquePointer?
        var beginID: Int32 = 0
        var endID: Int32 = 0
        let status: Int32 = data.withUnsafeBytes { raw in
            if let base = raw.bindMemory(to: UInt8.self).baseAddress {
                return castor_conversation_feeling_load(base, raw.count, &handle, &beginID, &endID)
            }
            var dummy: UInt8 = 0
            return withUnsafePointer(to: &dummy) {
                castor_conversation_feeling_load($0, 0, &handle, &beginID, &endID)
            }
        }
        if status == Int32(CASTOR_CONVERSATION_MALFORMED) { return .malformed }
        guard status == Int32(CASTOR_CONVERSATION_OK), let handle else { return .failed }
        return .success(handle, beginID, endID)
    }

    private static func decodeTokens(
        _ pointer: UnsafeMutablePointer<UInt8>,
        _ length: Int
    ) -> [Int32]? {
        guard length >= 16 else { return nil }
        let blob = UnsafeRawBufferPointer(start: pointer, count: length)
        guard blob[0] == 0x43, blob[1] == 0x46, blob[2] == 0x54, blob[3] == 0x4B else { return nil }
        func u32(_ offset: Int) -> UInt32 {
            UInt32(blob[offset]) | UInt32(blob[offset + 1]) << 8
                | UInt32(blob[offset + 2]) << 16 | UInt32(blob[offset + 3]) << 24
        }
        guard u32(4) == 1 else { return nil }
        var count: UInt64 = 0
        for index in 0..<8 {
            count |= UInt64(blob[8 + index]) << UInt64(index * 8)
        }
        let payload = UInt64(length - 16)
        guard count <= payload / 4, count * 4 == payload else { return nil }
        let tokenCount = Int(count)
        var ids: [Int32] = []
        ids.reserveCapacity(tokenCount)
        var offset = 16
        for _ in 0..<tokenCount {
            let raw = UInt32(blob[offset]) | UInt32(blob[offset + 1]) << 8
                | UInt32(blob[offset + 2]) << 16 | UInt32(blob[offset + 3]) << 24
            ids.append(Int32(bitPattern: raw))
            offset += 4
        }
        return ids
    }

    private static func pieceIDsRust(handle: OpaquePointer, text: String) -> RustTokenResult {
        let bytes = Array(text.utf8)
        var pointer: UnsafeMutablePointer<UInt8>?
        var length = 0
        let status: Int32 = bytes.withUnsafeBufferPointer { buffer in
            if let base = buffer.baseAddress {
                return castor_conversation_feeling_piece_ids(handle, base, buffer.count, &pointer, &length)
            }
            var dummy: UInt8 = 0
            return withUnsafePointer(to: &dummy) {
                castor_conversation_feeling_piece_ids(handle, $0, 0, &pointer, &length)
            }
        }
        guard status == Int32(CASTOR_CONVERSATION_OK), let pointer else { return .failed }
        defer { castor_conversation_result_free(pointer, length) }
        guard let ids = decodeTokens(pointer, length) else { return .failed }
        return .success(ids)
    }

    private static func encodeRust(handle: OpaquePointer, text: String, maxTokens: Int) -> RustTokenResult {
        let bytes = Array(text.utf8)
        var pointer: UnsafeMutablePointer<UInt8>?
        var length = 0
        let status: Int32 = bytes.withUnsafeBufferPointer { buffer in
            if let base = buffer.baseAddress {
                return castor_conversation_feeling_encode(handle, base, buffer.count, Int64(maxTokens), &pointer, &length)
            }
            var dummy: UInt8 = 0
            return withUnsafePointer(to: &dummy) {
                castor_conversation_feeling_encode(handle, $0, 0, Int64(maxTokens), &pointer, &length)
            }
        }
        guard status == Int32(CASTOR_CONVERSATION_OK), let pointer else { return .failed }
        defer { castor_conversation_result_free(pointer, length) }
        guard let ids = decodeTokens(pointer, length) else { return .failed }
        return .success(ids)
    }
    #endif
}
