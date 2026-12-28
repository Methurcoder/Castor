import CastorCore
import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif
import PetRuntime

// Talks only to fake_local.py on 127.0.0.1. Never to a real model, agent or helper.

/// What went wrong, without the system's own words for a lost connection.
private func failure(_ error: Error) -> String {
    let text = kind(error)
    for name in ["disconnected", "connection"] where text.contains(".\(name)(") { return text.prefix(while: { $0 != "(" }) + "(…)" }
    return text
}
private func outcome<T>(_ body: () async throws -> T) async -> String {
    do { return "\(try await body())" } catch { return "! " + failure(error) }
}
/// Starts `body`, cancels it after a moment, and waits for it to stop.
@MainActor private func cancelled(_ body: @escaping @MainActor () async throws -> String) async -> String {
    let task = Task { @MainActor in try await body() }, start = Date()
    try? await Task.sleep(nanoseconds: 100_000_000)
    task.cancel()
    let result = await outcome { try await task.value }
    return result + (Date().timeIntervalSince(start) > 1 ? " TOO SLOW" : "")
}
private final class Pieces: @unchecked Sendable {
    private let lock = NSLock(); private var text = ""
    func add(_ piece: String) { lock.lock(); text += piece + "\u{1}"; lock.unlock() }
    var all: String { lock.lock(); defer { lock.unlock() }; return text }
}
private func describe(_ models: [OllamaModel]) -> String { models.map { "\($0.name) \($0.parameterSize ?? "nil")" }.joined(separator: ",") }

@MainActor func runLocal(_ seeds: Range<Int>, port: Int) async throws {
    let base = "http://127.0.0.1:\(port)", control = URLSession(configuration: .ephemeral)
    func ask(_ path: String) async throws -> String { String(decoding: try await control.data(from: URL(string: base + path)!).0, as: UTF8.self) }
    let uuid = "[0-9A-Fa-f]{8}(-[0-9A-Fa-f]{4}){3}-[0-9A-Fa-f]{12}"
    for seed in seeds {
        _ = try await ask("/__seed/\(seed)")
        var r = Random(seed, "local")
        let messages = [OllamaChatMessage(role: .system, content: randomText(&r, 5)), OllamaChatMessage(role: .user, content: randomText(&r, 8))]
        let waiting = [OllamaChatMessage(role: .user, content: "WAIT")]
        let web = URL(string: base)!, picture = Data([137, 80, 78, 71, 13, 10, 26, 10, UInt8(seed & 255)])

        let studio = LMStudioClient(endpoint: web), ollama = OllamaClient(endpoint: web)
        emit(seed, "lm models", await outcome { describe(try await studio.models()) })
        emit(seed, "lm vision models", await outcome { describe(try await studio.visionModels()) })
        emit(seed, "ollama models", await outcome { describe(try await ollama.models()) })
        for turn in 0..<2 {
            emit(seed, "lm chat \(turn)", await outcome { try await studio.chat(model: "m", messages: messages) })
            emit(seed, "ollama chat \(turn)", await outcome { try await ollama.chat(model: "m", messages: messages) })
            let one = Pieces(), two = Pieces()
            // When the connection breaks, the Mac may drop pieces that had already arrived.
            func streamed(_ result: String, _ pieces: Pieces) -> String { result.contains("URLError -1005") ? result : result + "|" + pieces.all }
            emit(seed, "lm stream \(turn)", streamed(await outcome { try await studio.chatStream(model: "m", messages: messages) { one.add($0) } }, one))
            emit(seed, "ollama stream \(turn)", streamed(await outcome { try await ollama.chatStream(model: "m", messages: messages) { two.add($0) } }, two))
        }
        emit(seed, "lm face", await outcome { try await studio.arilsFaceLayoutAdjustment(model: "m", prompt: "p", imageBase64: picture.base64EncodedString()) })
        emit(seed, "ollama face", await outcome { try await ollama.arilsFaceLayoutAdjustment(model: "m", prompt: "p", imageBase64: picture.base64EncodedString()) })

        var preferences = DesktopPreferences()
        preferences.provider = r.chance(50) ? .ollama : .lmStudio
        preferences.lmStudioEndpoint = base; preferences.ollamaEndpoint = base; preferences.lmStudioModel = "m"; preferences.ollamaModel = "m"
        let settings = preferences, prompt = r.chance(25) ? "REDIRECT" : randomText(&r, 6)
        if prompt == "REDIRECT" { note("redirect refused") }
        emit(seed, "conversation", await outcome { try await DesktopConversation.reply(prompt: prompt, history: messages, preferences: settings) })
        emit(seed, "conversation models", await outcome { describe(try await DesktopConversation.models(preferences: settings)) })
        emit(seed, "picture review", await outcome { try await ArilsAILocalReview.suggest(provider: settings.provider, endpoint: base, model: "m", prompt: "p", png: picture) })

        let speech = try NeuralSpeechTransport(endpoint: URL(string: base + "/v1/audio/speech")!)
        let payload = NeuralSpeechPayload(model: "m", input: randomText(&r, 9) + "a", instruct: "", voice: "v", speed: r.pick([1, 0.5, 2, 2.1]), langCode: "ja")
        emit(seed, "speech", await outcome { try await speech.audio(for: payload).base64EncodedString() })
        emit(seed, "speech status", await outcome { try await speech.isServiceAvailable() } + " " + outcome { try await speech.isModelReady(model: "m") })
        emit(seed, "speech preload", await outcome { try await speech.preload(model: "m"); return "ok" })

        if seed % 3 == 0 {
            note("cancelled requests")
            emit(seed, "lm cancel", await cancelled { try await studio.chat(model: "m", messages: waiting) })
            emit(seed, "lm stream cancel", await cancelled { try await studio.chatStream(model: "m", messages: waiting) { _ in } })
            emit(seed, "ollama cancel", await cancelled { try await ollama.chat(model: "m", messages: waiting) })
            emit(seed, "speech cancel", await cancelled { try await speech.audio(for: .init(model: "m", input: "WAIT", instruct: "", voice: "v", speed: 1, langCode: "ja")).base64EncodedString() })
        }

        // Three turns on one session each, so that what a turn leaves behind shows in the next.
        let claude = ClaudeCodeBridgeSession(), codex = CodexAppServerSession()
        for turn in 0..<3 {
            let stops = turn == 1 && r.chance(60), text = (stops ? "WAIT " : "") + randomText(&r, 5) + "?", approves = r.chance(60)
            let personality = r.chance(50) ? "" : randomText(&r, 5), seenByClaude = Pieces(), seenByCodex = Pieces(), answers = Pieces()
            if stops { note("cancelled agent turns") }
            let askClaude: @MainActor () async throws -> String = {
                try await claude.send(prompt: text, bridgeURL: base, workspacePath: "/tmp", personalityInstruction: personality,
                    onDelta: { seenByClaude.add($0) }, onStatus: { seenByClaude.add("status " + $0) }, onApproval: { request in
                        guard let request else { seenByClaude.add("no approval"); return }
                        note("Claude approvals")
                        seenByClaude.add("approval \(request.approvalID) \(request.toolName) \(request.title) \(request.detail)")
                        Task { @MainActor in answers.add(await outcome { try await claude.resolveApproval(request, approved: approves); return "answered" }) }
                    })
            }
            // What had arrived before a cancellation depends on timing, so only the outcome is compared then.
            if stops { emit(seed, "claude turn \(turn)", await cancelled(askClaude)) } else {
                let result = await outcome { try await askClaude() }
                emit(seed, "claude turn \(turn)", result + "|" + seenByClaude.all + "|\(claude.pendingApproval == nil)")
            }
            let picturePath = r.chance(30) ? "/tmp/a.png" : nil
            let askCodex: @MainActor () async throws -> String = {
                try await codex.send(prompt: text, serverURL: "ws://127.0.0.1:\(port)", workspacePath: "/tmp", personalityInstruction: personality, localImagePath: picturePath,
                    onDelta: { seenByCodex.add($0) }, onStatus: { seenByCodex.add("status " + $0) }, onApproval: { request in
                        guard let request else { seenByCodex.add("no approval"); return }
                        note("Codex approvals")
                        seenByCodex.add("approval \(request.requestID) \(request.kind) \(request.title) \(request.detail) \(request.requestedPermissions?.formattedForDisplay ?? "nil")")
                        Task { @MainActor in answers.add(await outcome { try await codex.resolveApproval(request, approved: approves); return "answered" }) }
                    })
            }
            if stops { emit(seed, "codex turn \(turn)", await cancelled(askCodex)) } else {
                let result = await outcome { try await askCodex() }
                emit(seed, "codex turn \(turn)", result + "|" + (result.contains("disconnected") ? "" : seenByCodex.all) + "|" + answers.all + "|\(codex.pendingApproval == nil)")
            }
        }
        emit(seed, "codex image", await outcome {
            try await codex.generateImage(prompt: "p", serverURL: "ws://127.0.0.1:\(port)", workspacePath: "/tmp", localImagePath: "/tmp/a.png", onStatus: { _ in }, onApproval: { request in
                if let request { Task { @MainActor in try? await codex.resolveApproval(request, approved: false) } }
            }).base64EncodedString()
        })
        codex.disconnect(); claude.disconnect()
        let log = try await ask("/__log").replacingOccurrences(of: uuid, with: "ID", options: .regularExpression)
        if log.contains("BAD ") || log.contains("/__redirected") { note("BROKEN PROTOCOL"); print("\(seed) the server refused a frame, a handshake or a redirect") }
        emit(seed, "requests", log)

        if seed % 25 == 0 {
            note("nothing listening")
            let nobody = URL(string: "http://127.0.0.1:1")!
            emit(seed, "nobody", await outcome { describe(try await LMStudioClient(endpoint: nobody).models()) } + outcome { try await LMStudioClient(endpoint: nobody).chat(model: "m", messages: messages) }
                + outcome { describe(try await OllamaClient(endpoint: nobody).models()) } + outcome { try await OllamaClient(endpoint: nobody).chatStream(model: "m", messages: messages) { _ in } }
                + outcome { try await claude.send(prompt: "p", bridgeURL: "http://127.0.0.1:1", workspacePath: "/tmp", personalityInstruction: "", onDelta: { _ in }, onStatus: { _ in }, onApproval: { _ in }) }
                + outcome { try await codex.send(prompt: "p", serverURL: "ws://127.0.0.1:1", workspacePath: "/tmp", personalityInstruction: "", onDelta: { _ in }, onStatus: { _ in }, onApproval: { _ in }) })
            let addresses = ["http://127.0.0.1", "http://localhost:9/", "https://[::1]:3", "http://127.0.0.1.evil.com", "http://127.1", "http://0.0.0.0", "http://[::ffff:127.0.0.1]", "http://u:p@127.0.0.1", "http://127.0.0.1@evil.com", "http://evil.com#@127.0.0.1", "http://localhost.", "http://LOCALHOST", "ws://127.0.0.1", "wss://localhost:4500/x", "ws://evil.com", "", "127.0.0.1", "http:///x", "http://127.0.0.1:99999", "http://127.0.0.1:0"]
            emit(seed, "allowed addresses", addresses.map { "\($0) \(ClaudeCodeBridgeSession.isAllowedBridgeURL($0)) \(CodexAppServerSession.isAllowedServerURL($0)) \((try? DesktopConversation.endpoint($0)) != nil)" }.joined(separator: ","))
        }
    }
}
