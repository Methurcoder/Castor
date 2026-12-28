import ArilsCore
import Foundation
#if CASTOR_RUST_CORE
import CCastorCore
#endif

public nonisolated struct OllamaModel: Codable, Equatable, Identifiable, Sendable {
    public let name: String
    /// Parameter count reported by the provider; absent in older saved data.
    public let parameterSize: String?

    public var id: String { name }

    public init(name: String, parameterSize: String? = nil) {
        self.name = name
        self.parameterSize = parameterSize
    }

    private struct ResolvedParameterScale {
        let scale: (label: String, billions: Double)?
        let fromParameterSize: Bool
    }

    public var parameterSizeLabel: String? { parameterSizeLabel(backend: .automatic) }
    public func parameterSizeLabel(backend: CoreBackend = .automatic) -> String? {
        let resolved = Self.resolvedScale(parameterSize: parameterSize, name: name, backend: backend)
        if resolved.fromParameterSize, let parameterSize {
            return parameterSize.trimmingCharacters(in: .whitespacesAndNewlines)
        }
        return resolved.scale.map { "\($0.label) (estimated)" }
    }

    public var parameterCountBillions: Double? { parameterCountBillions(backend: .automatic) }
    public func parameterCountBillions(backend: CoreBackend = .automatic) -> Double? {
        Self.resolvedScale(parameterSize: parameterSize, name: name, backend: backend).scale?.billions
    }

    /// A rough guidance threshold, not a measure of a model's accuracy.
    public var isSmallModel: Bool { isSmallModel(backend: .automatic) }
    public func isSmallModel(backend: CoreBackend = .automatic) -> Bool {
        Self.resolvedScale(parameterSize: parameterSize, name: name, backend: backend).scale.map { $0.billions < 7 } ?? false
    }

    private static func resolvedScale(parameterSize: String?, name: String, backend: CoreBackend) -> ResolvedParameterScale {
        #if CASTOR_RUST_CORE
        if backend.runsRust(.modelNames) {
            if rustPhase5ShouldFail(.modelNames) {
                RustCoreActivity.recordFallback(.modelNames)
            } else if let resolved = rustResolvedScale(parameterSize: parameterSize, name: name) {
                RustCoreActivity.recordRust(.modelNames)
                return resolved
            } else {
                RustCoreActivity.recordFallback(.modelNames)
            }
        }
        #endif
        return swiftResolvedScale(parameterSize: parameterSize, name: name)
    }

    private static func swiftResolvedScale(parameterSize: String?, name: String) -> ResolvedParameterScale {
        if let parameterSize, let scale = swiftParameterScale(in: parameterSize) {
            return ResolvedParameterScale(scale: scale, fromParameterSize: true)
        }
        return ResolvedParameterScale(scale: swiftParameterScale(in: name), fromParameterSize: false)
    }

    private static func swiftParameterScale(in text: String) -> (label: String, billions: Double)? {
        // Token boundaries keep version numbers, quantization (4bit), and MoE active
        // counts (A3B after a total count) from being mistaken for a model's size.
        let pattern = #"(?i)(?<![a-z0-9.])([0-9]+(?:\.[0-9]+)?)\s*([bmt])(?=$|[^a-z0-9])"#
        guard let regex = try? NSRegularExpression(pattern: pattern),
              let match = regex.firstMatch(in: text, range: NSRange(text.startIndex..., in: text)),
              let numberRange = Range(match.range(at: 1), in: text),
              let unitRange = Range(match.range(at: 2), in: text),
              let number = Double(text[numberRange]), number.isFinite, number > 0 else {
            return nil
        }
        let unit = text[unitRange].uppercased()
        let multiplier = unit == "M" ? 0.001 : (unit == "T" ? 1_000.0 : 1.0)
        return ("\(text[numberRange])\(unit)", number * multiplier)
    }

    #if CASTOR_RUST_CORE
    private enum RustParameterScale {
        case value((label: String, billions: Double)?)
        case failed
    }

    private static func rustParameterScale(in text: String) -> RustParameterScale {
        let bytes = Array(text.utf8)
        var pointer: UnsafeMutablePointer<UInt8>?
        var length = 0
        let status: Int32 = bytes.withUnsafeBufferPointer { buffer in
            if let base = buffer.baseAddress {
                return castor_conversation_model_scale(base, buffer.count, &pointer, &length)
            }
            var dummy: UInt8 = 0
            return withUnsafePointer(to: &dummy) {
                castor_conversation_model_scale($0, 0, &pointer, &length)
            }
        }
        guard status == Int32(CASTOR_CONVERSATION_OK), let pointer, length >= 24 else {
            return .failed
        }
        defer { castor_conversation_result_free(pointer, length) }
        let blob = UnsafeRawBufferPointer(start: pointer, count: length)
        func u32(_ offset: Int) -> UInt32 {
            UInt32(blob[offset]) | UInt32(blob[offset + 1]) << 8
                | UInt32(blob[offset + 2]) << 16 | UInt32(blob[offset + 3]) << 24
        }
        func u64(_ offset: Int) -> UInt64 {
            var value: UInt64 = 0
            for index in 0..<8 { value |= UInt64(blob[offset + index]) << UInt64(index * 8) }
            return value
        }
        guard blob[0] == 0x43, blob[1] == 0x4D, blob[2] == 0x44, blob[3] == 0x4C,
              u32(4) == 1 else { return .failed }
        let found = u32(8)
        let labelLength = Int(u32(20))
        guard found <= 1, Int(u32(20)) == labelLength, labelLength <= length - 24,
               labelLength + 24 == length else { return .failed }
        if found == 0 {
            return labelLength == 0 ? .value(nil) : .failed
        }
        let labelBytes = UnsafeRawBufferPointer(rebasing: blob[24..<(24 + labelLength)])
        guard let label = String(bytes: labelBytes, encoding: .utf8) else { return .failed }
        return .value((label, Double(bitPattern: u64(12))))
    }

    private static func rustResolvedScale(parameterSize: String?, name: String) -> ResolvedParameterScale? {
        if let parameterSize {
            switch rustParameterScale(in: parameterSize) {
            case .failed:
                return nil
            case .value(let scale?):
                return ResolvedParameterScale(scale: scale, fromParameterSize: true)
            case .value(nil):
                break
            }
        }
        switch rustParameterScale(in: name) {
        case .failed:
            return nil
        case .value(let scale):
            return ResolvedParameterScale(scale: scale, fromParameterSize: false)
        }
    }
    #endif
}

public nonisolated struct OllamaChatMessage: Codable, Equatable, Sendable {
    public nonisolated enum Role: String, Codable, Sendable {
        case system
        case user
        case assistant
    }

    public let role: Role
    public let content: String
    /// Ollama vision models accept base64-encoded images on a user message.
    /// Ordinary chat leaves this nil, so its existing wire format is unchanged.
    public var images: [String]? = nil

    public init(role: Role, content: String, images: [String]? = nil) {
        self.role = role
        self.content = content
        self.images = images
    }
}

public nonisolated struct OllamaReply: Equatable, Sendable {
    public let text: String
    public let motionState: MotionState
    public let speech: OllamaSpeechMetadata

    public init(text: String, motionState: MotionState, speech: OllamaSpeechMetadata) {
        self.text = text
        self.motionState = motionState
        self.speech = speech
    }
}

public nonisolated enum OllamaSpeechEmotion: String, Codable, CaseIterable, Equatable, Sendable {
    case neutral
    case happy
    case sad
    case angry
    case surprised
    case thoughtful
    case embarrassed
    /// Vexed at losing, missing, or one's own mistake (悔しさ).
    case frustrated
    /// Put out that attention went to someone or something else (嫉妬・やきもち).
    case jealous
}

public nonisolated struct OllamaSpeechMetadata: Equatable, Sendable {
    public static let fallback = OllamaSpeechMetadata(
        emotion: .neutral,
        intensity: 0.5,
        speakingRate: 1.0,
        performanceNote: nil
    )

    public let emotion: OllamaSpeechEmotion
    public let intensity: Double
    public let speakingRate: Double
    public let performanceNote: String?

    public init(
        emotion: OllamaSpeechEmotion,
        intensity: Double,
        speakingRate: Double,
        performanceNote: String?
    ) {
        self.emotion = emotion
        self.intensity = intensity
        self.speakingRate = speakingRate
        self.performanceNote = performanceNote
    }
}

public nonisolated enum OllamaResponseParser: Sendable {
    private nonisolated struct SpeechPayload: Decodable {
        let emotion: String?
        let intensity: Double?
        let speakingRate: Double?
        let performanceNote: String?

        enum CodingKeys: String, CodingKey {
            case emotion
            case intensity
            case speakingRate = "speaking_rate"
            case performanceNote = "performance_note"
        }

        init(from decoder: Decoder) throws {
            let container = try decoder.container(keyedBy: CodingKeys.self)
            emotion = try? container.decodeIfPresent(String.self, forKey: .emotion)
            intensity = try? container.decodeIfPresent(Double.self, forKey: .intensity)
            speakingRate = try? container.decodeIfPresent(Double.self, forKey: .speakingRate)
            performanceNote = try? container.decodeIfPresent(String.self, forKey: .performanceNote)
        }
    }

    private nonisolated struct Payload: Decodable {
        let response: String?
        let message: String?
        let motionState: String?
        let speech: SpeechPayload?

        enum CodingKeys: String, CodingKey {
            case response
            case message
            case motionState = "motion_state"
            case speech = "tts"
        }
    }

    public static func parse(_ content: String, fallback: MotionState = .idle, backend: CoreBackend = .automatic) -> OllamaReply {
        #if CASTOR_RUST_CORE
        if backend.runsRust(.replyParse) {
            if rustPhase5ShouldFail(.replyParse) {
                RustCoreActivity.recordFallback(.replyParse)
            } else {
                switch Self.rustParse(content, fallback: fallback) {
                case .success(let reply):
                    RustCoreActivity.recordRust(.replyParse)
                    return reply
                case .malformed:
                    // Inputs the strict shared reader rejects but Swift's
                    // decoder may accept: retry Swift without counting a fallback.
                    return Self.swiftParse(content, fallback: fallback)
                case .failed:
                    RustCoreActivity.recordFallback(.replyParse)
                }
            }
        }
        #endif
        return Self.swiftParse(content, fallback: fallback)
    }

    private static func swiftParse(_ content: String, fallback: MotionState) -> OllamaReply {
        guard let payload = decodePayload(from: content) else {
            return OllamaReply(
                text: content.trimmingCharacters(in: .whitespacesAndNewlines),
                motionState: fallback,
                speech: .fallback
            )
        }

        let text = payload.response ?? payload.message ?? content
        return OllamaReply(
            text: text.trimmingCharacters(in: .whitespacesAndNewlines),
            motionState: motionState(from: payload.motionState) ?? fallback,
            speech: speechMetadata(from: payload.speech)
        )
    }

    #if CASTOR_RUST_CORE
    private enum RustReplyResult {
        case success(OllamaReply)
        case malformed
        case failed
    }

    private static func rustMotionCode(_ state: MotionState) -> UInt32 {
        switch state {
        case .idle: 0
        case .thinking: 1
        case .listening: 2
        case .surprised: 3
        }
    }

    private static func motionState(code: UInt32) -> MotionState? {
        switch code {
        case 0: .idle
        case 1: .thinking
        case 2: .listening
        case 3: .surprised
        default: nil
        }
    }

    private static func speechEmotion(code: UInt32) -> OllamaSpeechEmotion? {
        let emotions: [OllamaSpeechEmotion] = [.neutral, .happy, .sad, .angry, .surprised,
                                                .thoughtful, .embarrassed, .frustrated, .jealous]
        let index = Int(code)
        return index < emotions.count ? emotions[index] : nil
    }

    private static func rustParse(_ content: String, fallback: MotionState) -> RustReplyResult {
        let bytes = Array(content.utf8)
        var pointer: UnsafeMutablePointer<UInt8>?
        var length = 0
        let status: Int32 = bytes.withUnsafeBufferPointer { buffer in
            if let base = buffer.baseAddress {
                return castor_conversation_reply_parse(base, buffer.count, rustMotionCode(fallback), &pointer, &length)
            }
            var dummy: UInt8 = 0
            return withUnsafePointer(to: &dummy) {
                castor_conversation_reply_parse($0, 0, rustMotionCode(fallback), &pointer, &length)
            }
        }
        if status == Int32(CASTOR_CONVERSATION_MALFORMED) { return .malformed }
        guard status == Int32(CASTOR_CONVERSATION_OK), let pointer, length >= 44 else {
            return .failed
        }
        defer { castor_conversation_result_free(pointer, length) }
        let blob = UnsafeRawBufferPointer(start: pointer, count: length)
        func u32(_ offset: Int) -> UInt32 {
            UInt32(blob[offset]) | UInt32(blob[offset + 1]) << 8
                | UInt32(blob[offset + 2]) << 16 | UInt32(blob[offset + 3]) << 24
        }
        func u64(_ offset: Int) -> UInt64 {
            var value: UInt64 = 0
            for index in 0..<8 { value |= UInt64(blob[offset + index]) << UInt64(index * 8) }
            return value
        }
        guard blob[0] == 0x43, blob[1] == 0x52, blob[2] == 0x50, blob[3] == 0x59,
              u32(4) == 1 else { return .failed }
        guard let state = motionState(code: u32(8)),
              let emotion = speechEmotion(code: u32(12)) else { return .failed }
        let intensity = Double(bitPattern: u64(16))
        let speakingRate = Double(bitPattern: u64(24))
        let notePresent = u32(32)
        let textLength = Int(u32(36))
        let noteLength = Int(u32(40))
        guard intensity.isFinite, speakingRate.isFinite, notePresent <= 1,
              textLength <= length - 44, noteLength <= length - 44 - textLength,
              textLength + noteLength == length - 44 else { return .failed }
        if notePresent == 0, noteLength != 0 { return .failed }
        let textBytes = UnsafeRawBufferPointer(rebasing: blob[44..<(44 + textLength)])
        guard String(bytes: textBytes, encoding: .utf8) != nil else { return .failed }
        // String(bytes:encoding:) strips a leading UTF-8 BOM; decoding preserves
        // every scalar of the Rust UTF-8 payload.
        let text = String(decoding: textBytes, as: UTF8.self)
        var note: String?
        if notePresent == 1 {
            let noteBytes = UnsafeRawBufferPointer(rebasing: blob[(44 + textLength)..<length])
            guard String(bytes: noteBytes, encoding: .utf8) != nil else { return .failed }
            note = String(decoding: noteBytes, as: UTF8.self)
        }
        let speech = OllamaSpeechMetadata(
            emotion: emotion,
            intensity: intensity,
            speakingRate: speakingRate,
            performanceNote: note
        )
        return .success(OllamaReply(text: text, motionState: state, speech: speech))
    }
    #endif

    public static func motionState(from value: String?) -> MotionState? {
        guard let value else {
            return nil
        }

        let normalized = value
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
            .replacingOccurrences(of: "-", with: "_")
            .replacingOccurrences(of: " ", with: "_")

        switch normalized {
        case "idle", "neutral", "calm":
            return .idle
        case "thinking", "think", "pondering":
            return .thinking
        case "listening", "listen", "attentive":
            return .listening
        case "surprised", "surprise", "startled":
            return .surprised
        default:
            return nil
        }
    }

    private static func speechMetadata(from payload: SpeechPayload?) -> OllamaSpeechMetadata {
        guard let payload else {
            return .fallback
        }

        let note = payload.performanceNote?
            .trimmingCharacters(in: .whitespacesAndNewlines)

        return OllamaSpeechMetadata(
            emotion: speechEmotion(from: payload.emotion) ?? .neutral,
            intensity: clamp(payload.intensity ?? OllamaSpeechMetadata.fallback.intensity, to: 0...1),
            speakingRate: clamp(payload.speakingRate ?? OllamaSpeechMetadata.fallback.speakingRate, to: 0.5...1.5),
            performanceNote: note?.isEmpty == false ? note : nil
        )
    }

    private static func speechEmotion(from value: String?) -> OllamaSpeechEmotion? {
        guard let value else {
            return nil
        }

        return OllamaSpeechEmotion(
            rawValue: value.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        )
    }

    private static func clamp(_ value: Double, to range: ClosedRange<Double>) -> Double {
        min(max(value, range.lowerBound), range.upperBound)
    }

    private static func decodePayload(from content: String) -> Payload? {
        let decoder = JSONDecoder()
        if let data = content.data(using: .utf8),
           let payload = try? decoder.decode(Payload.self, from: data),
           payloadScore(payload) > 0 {
            return payload
        }

        var bestMatch: (payload: Payload, score: Int)?
        for candidate in jsonObjectCandidates(in: content) {
            guard let data = candidate.data(using: .utf8),
                  let payload = try? decoder.decode(Payload.self, from: data) else {
                continue
            }

            let score = payloadScore(payload)
            if score > (bestMatch?.score ?? 0) {
                bestMatch = (payload, score)
            }
        }

        return bestMatch?.payload
    }

    private static func payloadScore(_ payload: Payload) -> Int {
        var score = 0
        if payload.response != nil {
            score += 100
        }
        if payload.message != nil {
            score += 90
        }
        if payload.motionState != nil {
            score += 10
        }
        if payload.speech != nil {
            score += 5
        }
        return score
    }

    private static func jsonObjectCandidates(in content: String) -> [String] {
        var candidates: [String] = []
        var objectStart: String.Index?
        var depth = 0
        var isInsideString = false
        var isEscaping = false

        for index in content.indices {
            let character = content[index]

            if depth == 0 {
                if character == "{" {
                    objectStart = index
                    depth = 1
                    isInsideString = false
                    isEscaping = false
                }
                continue
            }

            if isInsideString {
                if isEscaping {
                    isEscaping = false
                } else if character == "\\" {
                    isEscaping = true
                } else if character == "\"" {
                    isInsideString = false
                }
                continue
            }

            if character == "\"" {
                isInsideString = true
            } else if character == "{" {
                depth += 1
            } else if character == "}" {
                depth -= 1
                if depth == 0, let startIndex = objectStart {
                    candidates.append(String(content[startIndex...index]))
                    objectStart = nil
                }
            }
        }

        return candidates
    }
}
