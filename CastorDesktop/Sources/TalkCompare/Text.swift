import ArilsRigPortable
import CastorCore
import Foundation
import PetRuntime

// MARK: - Made-up text

private let words = ["こんにちは", "うん、", "ファイル", "フォルダ", "は", "が", "を", "今日", "一", "三", "二", "ｶﾞ", "テスト", "実行して", "Hello", "it's", "test",
    "contest", "RUN", "open", "code", "3.14", "3.", "v2.0", "No.1", "10", "٣", "Ⅳ", "½", "e.g.", "https://a.b/c?d=1", "👍", "👨‍👩‍👧", "👍🏽", "🇯🇵", "❤️", "é", "ß", "İ", "Σ", "ＡＢＣ", "１．５"]
private let marks = [".", "。", "!", "?", "！", "？", "…", ",", "、", "，", ";", "；", ":", "：", "\"", "'", "”", "’", "」", "』", "）", ")", "]", "】", "「", "(", "-", "_", "~", "♪", "*", "#", "`"]
private let spaces = [" ", "  ", "\n", "\r\n", "\t", "\u{3000}", "\u{a0}", "\u{2028}", "\u{85}"]
/// Rare on purpose: characters where Swift and Rust classify text differently.
private let odd = ["\u{200b}", "\u{feff}", "か\u{3099}", "て\u{3099}", "フォルタ\u{3099}", "は\u{309a}", ".\u{301}", "?\u{fe0f}", " \u{301}", "e\u{301}", "\u{37e}", "\u{301}", "\u{200d}", "\0", "\u{7f}", "\u{ad}", "가", "\u{1100}\u{1161}", "ก\u{e33}"]

@MainActor func randomText(_ r: inout Random, _ maximum: Int = 24, oddity: Int = 4) -> String {
    var text = ""
    for _ in 0..<r.int(0...maximum) {
        switch r.int(0...99) {
        case 0..<oddity: text += r.pick(odd); note("odd characters")
        case ..<62: text += r.pick(words)
        case ..<84: text += r.pick(marks)
        default: text += r.pick(spaces)
        }
    }
    return text
}

func jsonString(_ text: String, _ r: inout Random) -> String {
    var out = "\""
    for scalar in text.unicodeScalars {
        switch scalar {
        case "\"": out += "\\\""
        case "\\": out += "\\\\"
        case "\n": out += "\\n"
        case "\r": out += "\\r"
        case "\t": out += "\\t"
        default:
            // Line breaks other than LF are always escaped: the Mac line reader
            // splits on them today, which the Rust reader deliberately does not.
            if scalar.value < 32 || [0x7f, 0x85, 0x2028, 0x2029].contains(scalar.value) || r.chance(3) {
                for unit in String(scalar).utf16 { out += "\\u" + String(format: r.chance(50) ? "%04x" : "%04X", unit) }
            } else { out.unicodeScalars.append(scalar) }
        }
    }
    return out + "\""
}

private func number(_ r: inout Random) -> String {
    r.pick(["0", "1", "0.5", "-1", "-0", "2", "1.0", "1e0", "5E-1", "0.30000000000000004", "123456789", "9e3", String(r.unit()), String(r.unit() * 3)])
}

/// JSON the way small models write it: usually right, sometimes a little off.
@MainActor private func replyJSON(_ r: inout Random) -> String {
    func wrong(_ r: inout Random) -> String { r.pick(["null", "1", "true", "[]", "{}", "\"\"", "{\"x\":\"}\"}", "[1,{\"a\":2}]"]) }
    var fields: [String] = []
    func add(_ key: String, _ percent: Int, _ value: (inout Random) -> String) {
        guard r.chance(percent) else { return }
        let text = r.chance(8) ? wrong(&r) : value(&r)
        fields.append("\"\(key)\"\(r.pick(["", "", " "])):\(r.pick(["", " ", "\n "]))\(text)")
        if r.chance(3) { fields.append("\"\(key)\":\(value(&r))"); note("duplicate key") }
    }
    add("response", 80) { r in jsonString(randomText(&r), &r) }
    add("message", 15) { r in jsonString(randomText(&r), &r) }
    add("motion_state", 70) { r in jsonString(r.pick(["idle", "Thinking", " listen ", "SURPRISED", "neutral", "calm", "attentive", "start-led", "pondering", "dance", "", "\u{200b}idle"]), &r) }
    add("tts", 60) { r in
        var parts: [String] = []
        if r.chance(90) { parts.append("\"emotion\":" + (r.chance(8) ? wrong(&r) : jsonString(r.pick(["happy", "Sad", " angry", "jealous", "FRUSTRATED", "joy", "neutral "]), &r))) }
        if r.chance(80) { parts.append("\"intensity\":" + (r.chance(8) ? "\"0.4\"" : number(&r))) }
        if r.chance(80) { parts.append("\"speaking_rate\":" + (r.chance(8) ? wrong(&r) : number(&r))) }
        if r.chance(30) { parts.append("\"performance_note\":" + jsonString(randomText(&r, 6), &r)) }
        return "{" + parts.joined(separator: r.pick([",", ", "])) + (r.chance(5) ? "," : "") + "}"
    }
    add("extra", 15) { r in r.pick(["\"}\"", "\"\\\"{\"", "{\"response\":\"inner\"}", "[{},{}]", number(&r)]) }
    fields.shuffle(using: &r)
    var text = "{" + (r.chance(30) ? "\n" : "") + fields.joined(separator: r.pick([",", ", ", ",\n"]))
    if r.chance(6), !fields.isEmpty { text += ","; note("trailing comma") }
    text += r.chance(5) ? "" : "}"
    return text
}

@MainActor func modelReply(_ r: inout Random) -> String {
    switch r.int(0...9) {
    case 0, 1: return randomText(&r)
    case 2: note("reply in a code fence"); return "```json\n" + replyJSON(&r) + "\n```"
    case 3: note("two objects"); return randomText(&r, 4) + replyJSON(&r) + r.pick(["", "\n", "x"]) + replyJSON(&r)
    case 4: note("text around JSON"); return randomText(&r, 8) + replyJSON(&r) + randomText(&r, 8)
    case 5: return r.pick(["", " ", "\u{feff}"]) + replyJSON(&r) + r.pick(["", "\n", " "])
    case 6: note("cut JSON"); let t = replyJSON(&r); return String(t.unicodeScalars.prefix(r.int(0...t.unicodeScalars.count)))
    default: return replyJSON(&r)
    }
}

func describe(_ reply: OllamaReply) -> String {
    "\(reply.text)|\(reply.motionState)|\(reply.speech.emotion)|\(bits(reply.speech.intensity))|\(bits(reply.speech.speakingRate))|\(reply.speech.performanceNote ?? "nil")"
}
/// The kind of failure without its words, which name addresses and differ between systems.
func kind(_ error: Error) -> String {
    if error is CancellationError { return "cancelled" }
    if let url = error as? URLError { return "URLError \(url.code.rawValue)" }
    if error is DecodingError { return "decoding" }
    if type(of: error) is NSError.Type { return "\((error as NSError).domain) \((error as NSError).code)" }
    return "\(type(of: error)).\(error)"
}

// MARK: - Steps

private struct FakeRunner: FeelingModelRunning {
    let values: [Float]
    func probabilities(tokenIDs: [Int32]) throws -> [Float] { values }
}

@MainActor private func fakeTokenizer(_ r: inout Random) -> Data {
    var pieces = ["<s>", "</s>", "<unk>", "\u{2581}", "キャラ", "ユーザー", ":", "\u{2581}キャラ", "こ", "ん", "に", "ち", "は", "こんにちは", "今日", "は今日", "test", "te", "st", "s", "t", "が", "ガ", "👍", "e", "é", "\n", "。", ".", "3", "3.1"]
    if r.chance(75) { for byte in 0..<256 where !r.chance(1) { pieces.append(String(format: "<0x%02X>", byte)) } }
    for _ in 0..<r.int(0...30) { pieces.append(randomText(&r, 2)) }
    pieces.shuffle(using: &r)
    let vocab = pieces.map { "[\(jsonString($0, &r)),\(-r.unit() * 15)]" }.joined(separator: ",")
    let unknown = r.chance(90) ? "\"unk_id\":\(pieces.firstIndex(of: "<unk>") ?? 0)," : ""
    let added = r.chance(80) ? "[{\"id\":\(r.int(0...9)),\"content\":\"<s>\"},{\"id\":\(r.int(0...9)),\"content\":\"</s>\"}]" : "[]"
    return Data("{\"added_tokens\":\(added),\"model\":{\"type\":\"\(r.chance(96) ? "Unigram" : "BPE")\",\(unknown)\"vocab\":[\(vocab)]}}".utf8)
}

private func wave(_ r: inout Random) -> Data {
    func le(_ value: Int, _ count: Int) -> [UInt8] { (0..<count).map { UInt8(truncatingIfNeeded: value >> ($0 * 8)) } }
    let float = r.chance(30), bits = float ? 32 : r.pick([16, 24, 32, 8]), channels = r.pick([1, 1, 2, 3, 9]), rate = r.pick([8000, 22050, 24000, 48000, 7999, 192000])
    let align = channels * (bits / 8), extensible = r.chance(20)
    var body: [UInt8] = []
    for _ in 0..<(channels * r.int(0...40)) {
        if float { body += le(Int(Float(r.unit() * 2.4 - 1.2).bitPattern), 4) } else { body += (0..<bits / 8).map { _ in UInt8.random(in: 0...255, using: &r) } }
    }
    if float, r.chance(6), body.count >= 4 { body.replaceSubrange(0..<4, with: le(0x7fc00000, 4)) }
    var format = le(extensible ? 65534 : (float ? 3 : 1), 2) + le(channels, 2) + le(rate, 4) + le(rate * align, 4) + le(align, 2) + le(bits, 2)
    if extensible { format += le(22, 2) + le(bits, 2) + le(0, 4) + le(float ? 3 : 1, 2) + [0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113] }
    func chunk(_ tag: String, _ data: [UInt8]) -> [UInt8] { Array(tag.utf8) + le(data.count, 4) + data + (data.count % 2 == 1 ? [0] : []) }
    var inner = Array("WAVE".utf8)
    if r.chance(20) { inner += chunk("LIST", Array("abc".utf8)) }
    inner += chunk("fmt ", format) + chunk("data", body)
    var all = Array("RIFF".utf8) + le(inner.count, 4) + inner
    if r.chance(15) { all[r.int(0...all.count - 1)] ^= UInt8(1 << r.int(0...7)) }
    if r.chance(8) { all.removeLast(r.int(1...min(20, all.count))) }
    return Data(all)
}

@MainActor private func preferencesJSON(_ r: inout Random) -> String {
    func text(_ options: [String]) -> (inout Random) -> String { { r in jsonString(r.pick(options), &r) } }
    let flag: (inout Random) -> String = { r in r.pick(["true", "false"]) }
    let loopback = text(["http://127.0.0.1:1234", "http://localhost:11434", "https://[::1]:5000", "HTTP://127.0.0.1", "http://127.0.0.1:0", "http://example.com", "http://u:p@127.0.0.1", "http://127.0.0.1/?q", "", "http://127.0.0.1:99999", "http://localhost.evil.com"])
    let fields: [(String, (inout Random) -> String)] = [
        ("displayLanguage", text(["ja", "en", "fr"])), ("buttonDodgeEnabled", flag), ("microphoneEnabled", flag), ("microphoneSetupCompleted", flag),
        ("selectedBrain", text(["local", "codex", "claudeCode", "other"])), ("externalBrain", text(["codex", "claudeCode"])), ("automaticRouting", flag),
        ("codexEndpoint", text(["ws://127.0.0.1:4500", "wss://localhost:1", "ws://example.com", "http://127.0.0.1:1"])),
        ("claudeEndpoint", text(["http://127.0.0.1:4510", "http://127.0.0.1:4510/", "http://127.0.0.1:4510/x", "ftp://127.0.0.1"])),
        ("workspacePath", { r in jsonString(randomText(&r, 5), &r) }), ("provider", text(["lmStudio", "ollama", "LMSTUDIO"])),
        ("lmStudioEndpoint", loopback), ("ollamaEndpoint", loopback), ("lmStudioModel", { r in jsonString(randomText(&r, 3), &r) }), ("ollamaModel", text(["qwen:7b", ""])),
        ("personality", { r in jsonString(r.chance(4) ? String(repeating: r.pick(["あ", "👨‍👩‍👧", "a"]), count: r.pick([8000, 8001])) : randomText(&r), &r) }),
        ("widerHeadMovement", flag), ("naturalFaceMotion", flag), ("naturalFaceMotion2", flag), ("pinchOnDrag", flag), ("evasionEnabled", flag),
        ("evasionStyle", text(["cute", "calm", "cool", "proud", "robot", "none"])), ("automaticTurn", flag), ("qualityPresentationMode", text(["automatic", "threeD", "twoD"])),
        ("petOpacity", { r in r.pick(["1", "0.2", "0.19999", "0.35", "0.7", "1.0001", "null"]) }), ("scale", { r in r.pick(["1", "0.5", "3", "3.01", "1.25", "0.1"]) }),
        ("positionX", { r in r.pick(["0", "-1920", "2147483647", "2147483648", "1.5", "1.0", "null"]) }), ("positionY", { r in r.pick(["12", "null"]) }),
        ("systemTTSEnabled", flag), ("systemVoice", { r in jsonString(randomText(&r, 2), &r) }), ("neuralTTSEnabled", flag),
        ("neuralEndpoint", text(["http://127.0.0.1:8000/v1/audio/speech", "http://localhost:9/v1/audio/speech", "http://127.0.0.1:8000/", "bad url"])),
        ("neuralModel", text(["mlx-community/x", ""])), ("neuralVoice", text(["Ryan", ""])), ("neuralInstruction", { r in jsonString(randomText(&r), &r) }),
        ("neuralLanguage", text(["auto", "ja"])), ("neuralSpeed", { r in r.pick(["1", "0.5", "2", "2.1", "0.7999999999999999"]) }), ("futureSetting", { r in number(&r) }),
    ]
    var out: [String] = []
    // Mostly valid files: with every field drawn at random, nearly all would be refused.
    let careful = r.chance(60)
    for (key, value) in fields where r.chance(careful ? 12 : 30) {
        out.append("\"\(key)\":" + (!careful && r.chance(3) ? r.pick(["null", "[]", "\"\"", "7"]) : value(&r)))
    }
    out.shuffle(using: &r)
    return "{" + out.joined(separator: ",") + (r.chance(3) ? "," : "") + "}"
}

private func tree(_ folder: URL) -> [String] {
    ((try? FileManager.default.subpathsOfDirectory(atPath: folder.path)) ?? []).sorted()
}

@MainActor func runText(_ seeds: Range<Int>, tokenizer path: String?) throws {
    let real = try path.map { try FeelingTokenizer(tokenizerJSON: Data(contentsOf: URL(fileURLWithPath: $0))) }
    let scratch = FileManager.default.temporaryDirectory.appendingPathComponent("talk-compare-\(UUID().uuidString)")
    defer { try? FileManager.default.removeItem(at: scratch) }
    for seed in seeds {
        var r = Random(seed, "reply")
        let reply = modelReply(&r)
        let parsed = OllamaResponseParser.parse(reply, fallback: r.pick([.idle, .thinking, .listening, .surprised]))
        if parsed.text != reply.trimmingCharacters(in: .whitespacesAndNewlines) { note("reply read as JSON") }
        emit(seed, "reply", describe(parsed))

        r = Random(seed, "stream")
        let streamed = Array(randomText(&r, 60).unicodeScalars)
        var extractor = OllamaStreamingSentenceExtractor(), log = "", at = 0
        while at < streamed.count {
            let end = min(streamed.count, at + r.int(1...7))
            var piece = String.UnicodeScalarView(); piece.append(contentsOf: streamed[at..<end]); at = end
            log += extractor.append(String(piece)).joined(separator: "\u{1}") + "\u{2}" + extractor.pendingText + "\u{3}"
        }
        emit(seed, "sentence stream", log + (extractor.flushRemainder() ?? "nil"))

        r = Random(seed, "segments")
        let spoken = randomText(&r, r.pick([6, 30, 90]))
        let segments = PetSpeechSegmenter.spokenReplySegments(from: spoken, isFirstSpokenText: r.chance(50))
        if segments.count > 2 { note("three or more segments") }
        emit(seed, "spoken segments", segments.joined(separator: "\u{1}"))
        emit(seed, "neural segments", PetSpeechSegmenter.neuralReplySegments(from: spoken + (r.chance(10) ? String(repeating: spoken, count: 9) : "")).joined(separator: "\u{1}"))
        emit(seed, "free segments", PetSpeechSegmenter.segments(from: spoken, targetLength: r.chance(50) ? r.int(1...60) : nil, maximumLength: r.int(1...70), shrinkFirstSegment: r.chance(50)).joined(separator: "\u{1}"))
        let layout = PetReaderLines.layout(for: segments)
        emit(seed, "reader lines", layout.lines.joined(separator: "\u{1}") + "\(layout.segmentOfLine)" + (0..<6).map { _ in
            "\(PetReaderLines.currentLine(in: layout, segmentIndex: r.int(0...segments.count + 1), progress: r.unit() * 1.4 - 0.2))" }.joined(separator: ","))

        r = Random(seed, "model")
        let name = r.pick(["qwen", "Qwen3-", "gemma ", "llama3.1:", "mixtral-8x", "モデル", ""]) + r.pick(["7b", "0.5B", "70b-q4", "30B-A3B", "4bit", "1.7 b", "270m", "1T", "8X7B", "3.14.1b", "7bb", "0b", "b", "１２b"]) + r.pick(["", "-instruct", ":latest", "_x", " ", "é", "量子化"])
        let model = OllamaModel(name: name, parameterSize: r.chance(40) ? r.pick(["7B", " 1.5B ", "unknown", "", "270M", "7b x"]) : nil)
        if model.parameterCountBillions != nil { note("model size found") }
        emit(seed, "model size", "\(model.parameterSizeLabel ?? "nil")|\(model.parameterCountBillions.map(bits) ?? "nil")|\(model.isSmallModel)")

        r = Random(seed, "routing")
        let prompt = randomText(&r, 5, oddity: 12), external = CastorAgentPreferences.promptNeedsExternalAgent(prompt)
        if external { note("prompt for an agent") }
        emit(seed, "agent routing", "\(external)")

        r = Random(seed, "alignment")
        let size = CGSize(width: r.int(1...4096), height: r.int(1...4096))
        func box(_ x: Double, _ y: Double, _ w: Double, _ h: Double) -> String {
            let j = { (v: Double) -> String in r.chance(2) ? r.pick(["-0.1", "1.2", "\"0.3\"", "1e999", "0"]) : String(v + (r.unit() - 0.5) * 0.05) }
            return "{\"x\":\(j(x)),\"y\":\(j(y)),\"width\":\(j(w)),\"height\":\(j(h))}"
        }
        let answer = "{\"operation\":\"\(r.chance(95) ? "POME_ARILS_FACE_LAYOUT_V1" : "OTHER")\",\"head\":\(box(0.2, 0.1, 0.6, 0.7)),\"eye_left\":\(box(0.3, 0.35, 0.12, 0.1)),\"eye_right\":\(box(0.55, 0.35, 0.12, 0.1)),\"mouth\":\(box(0.42, 0.55, 0.15, 0.08)),\"confidence\":\(number(&r)),\"explanation\":\(jsonString(randomText(&r, 200), &r))\(r.chance(4) ? "," : "")}"
        let wrapped = r.pick(["", "", "Here: ", "```json\n", "{\"a\":1}\n", "\" { "]) + answer + r.pick(["", "\n```", " } ", "{"])
        do {
            let p = try ArilsAIAdjustmentParser.parse(wrapped, imageSize: size, provider: .codex)
            note("alignment accepted")
            let rects = [p.layout.headRect, p.layout.eyeLeftRect, p.layout.eyeRightRect, p.layout.mouthRect].map { "\(bits($0.minX)) \(bits($0.minY)) \(bits($0.width)) \(bits($0.height))" }
            emit(seed, "alignment", rects.joined(separator: "|") + "|\(p.layout.confidence.bitPattern)|\(bits(p.confidence))|\(p.explanation)")
            let review = FaceLayoutReview(confidence: Float(r.unit()), issues: r.chance(50) ? [] : [r.pick(FaceLayoutReviewIssue.allCases), r.pick(FaceLayoutReviewIssue.allCases)])
            emit(seed, "alignment request", ArilsAIAdjustmentParser.requestMarkdown(imageSize: size, currentLayout: p.layout, review: review))
        } catch { emit(seed, "alignment", "\(error)") }

        r = Random(seed, "feelings")
        let line = randomText(&r, 30, oddity: 10), user = r.chance(50) ? randomText(&r, 8) : nil, limit = r.pick([0, 1, 2, 3, 16, 128])
        emit(seed, "feeling input", FeelingClassifier.modelInput(reply: line, user: user))
        do {
            let fake = try FeelingTokenizer(tokenizerJSON: fakeTokenizer(&r))
            emit(seed, "feeling tokens", "\(fake.pieceIDs(line))|\(fake.encode(line, maxTokens: limit))|\(fake.beginID) \(fake.endID)")
            let labels = OllamaSpeechEmotion.allCases.shuffled(using: &r).prefix(r.int(1...9))
            var values = labels.map { _ in Float(r.unit()) }
            if r.chance(5) { values[0] = .nan }; if r.chance(5) { values.append(1) }
            let estimate = FeelingClassifier(tokenizer: fake, feelings: Array(labels), runner: FakeRunner(values: values)).estimate(reply: line, user: user)
            emit(seed, "feeling estimate", estimate.map { "\($0)" } == nil ? "nil" : labels.map { "\($0) \(bits(estimate!.probabilities[$0] ?? -1))" }.joined(separator: ","))
        } catch { emit(seed, "feeling tokens", "\(error)") }
        if let real { emit(seed, "real tokenizer", "\(real.encode(FeelingClassifier.modelInput(reply: line, user: user)))") }

        r = Random(seed, "wave")
        do { let w = try WavePCM(data: wave(&r)); note("wave accepted"); emit(seed, "wave", "\(w.channels) \(w.sampleRate) \(bits(w.duration)) \(w.samples)") } catch { emit(seed, "wave", "\(error)") }

        r = Random(seed, "preferences")
        let root = scratch.appendingPathComponent("\(seed)"), store = DesktopPreferenceStore(root: root)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        let saved = root.appendingPathComponent("Preferences.json"), before = Data(preferencesJSON(&r).utf8)
        try before.write(to: saved)
        let encoder = JSONEncoder(); encoder.outputFormatting = [.sortedKeys]
        do {
            var loaded = try store.load()
            note("preferences accepted")
            emit(seed, "preferences read", String(decoding: try encoder.encode(loaded), as: UTF8.self))
            loaded.personality = randomText(&r); loaded.petOpacity = r.pick([1, 0.35, 0.1]); loaded.scale = r.unit() * 3
            do { try store.save(loaded) } catch { note("save refused"); emit(seed, "preferences refused", kind(error)) }
            // Key order in the file is free; what a plain JSON reader and the old Swift reader get is not.
            let after = try Data(contentsOf: saved)
            let object = try JSONSerialization.jsonObject(with: after) as! [String: Any]
            emit(seed, "preferences written", object.keys.sorted().joined(separator: ",") + String(decoding: try encoder.encode(JSONDecoder().decode(DesktopPreferences.self, from: after)), as: UTF8.self))
        } catch { emit(seed, "preferences read", kind(error)); emit(seed, "preferences kept", "\(try Data(contentsOf: saved) == before)") }
        emit(seed, "preferences files", tree(root).map { $0.hasPrefix("PreferenceHistory/") ? "PreferenceHistory/*" : $0 }.joined(separator: ","))
        try FileManager.default.removeItem(at: root)
    }
}
