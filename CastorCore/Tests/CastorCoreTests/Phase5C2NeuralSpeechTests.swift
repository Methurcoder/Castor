#if CASTOR_RUST_CORE
import ArilsCore
import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif
import Testing
@testable import CastorCore

private func neuralSpeechCounts() -> (rust: Int, fallback: Int) {
    var rust = 0
    var fallback = 0
    for line in RustCoreActivity.lines() where line.hasPrefix("rust-core: neuralSpeech ") {
        let parts = line.split(separator: " ")
        for part in parts {
            if part.hasPrefix("rust=") { rust = Int(part.dropFirst(5)) ?? 0 }
            if part.hasPrefix("fallback=") { fallback = Int(part.dropFirst(9)) ?? 0 }
        }
    }
    return (rust, fallback)
}

private func neuralWAVFixture() -> Data {
    var bytes: [UInt8] = []
    func tag(_ text: String) { bytes += text.utf8 }
    func u16(_ value: Int) { bytes += [UInt8(truncatingIfNeeded: value), UInt8(truncatingIfNeeded: value >> 8)] }
    func u32(_ value: Int) {
        for shift in stride(from: 0, to: 32, by: 8) {
            bytes.append(UInt8(truncatingIfNeeded: value >> shift))
        }
    }
    let audio: [UInt8] = [0, 0, 255, 127]
    tag("RIFF"); u32(36 + audio.count); tag("WAVE"); tag("fmt "); u32(16)
    u16(1); u16(1); u32(24000); u32(48000); u16(2); u16(16)
    tag("data"); u32(audio.count); bytes += audio
    return Data(bytes)
}

private func neuralDataReply(status: Int, headers: [String: String] = [:], body: Data) -> Data {
    var text = "HTTP/1.1 \(status) OK\r\n"
    var all = headers
    all["Content-Length"] = String(body.count)
    all["Connection"] = "close"
    for (name, value) in all.sorted(by: { $0.key < $1.key }) {
        text += "\(name): \(value)\r\n"
    }
    text += "\r\n"
    return Data(text.utf8) + body
}

private func neuralWaitForRequests(_ server: LocalHTTPTestServer, count: Int, timeout: TimeInterval = 1.0) async -> Bool {
    let deadline = Date().addingTimeInterval(timeout)
    while Date() < deadline {
        if server.requests.count >= count { return true }
        try? await Task.sleep(nanoseconds: 10_000_000)
    }
    return server.requests.count >= count
}

#if !os(Windows)
@Suite(.serialized)
struct Phase5C2NeuralSpeechNetworkTests {
    @Test func neuralSpeechRustRoutesAudioAndStatusWithoutFetchingModel() async throws {
        var lastTimeout: Error?
        for _ in 0..<3 {
            do {
                try await neuralSpeechRustRoutesAudioAndStatusWithoutFetchingModelBody()
                return
            } catch let error as URLError where error.code == .timedOut {
                lastTimeout = error
                try? await Task.sleep(nanoseconds: 50_000_000)
            }
        }
        throw lastTimeout ?? URLError(.timedOut)
    }

    private func neuralSpeechRustRoutesAudioAndStatusWithoutFetchingModelBody() async throws {
        let wave = neuralWAVFixture()
        let server = LocalHTTPTestServer(
            replies: [
                LocalHTTPReply(neuralDataReply(status: 200, headers: ["Content-Type": "audio/wav"], body: wave)),
                LocalHTTPReply(localReply(200, headers: ["Content-Type": "application/json"],
                                          body: #"{"status":"idle","model":null}"#)),
                LocalHTTPReply(localReply(200, headers: ["Content-Type": "application/json"],
                                          body: #"{"status":"ready","model":"m"}"#)),
            ],
            expected: 3
        )
        defer { server.stop(); server.wait() }
        let before = neuralSpeechCounts()
        let transport = try NeuralSpeechTransport(
            endpoint: URL(string: "http://127.0.0.1:\(server.port)/v1/audio/speech")!, session: .shared)
        let payload = NeuralSpeechPayload(
            model: "m", input: "こんにちは", instruct: "", voice: "v", speed: 1, langCode: "ja")
        let audio = try await transport.audio(for: payload)
        #expect(audio == wave)
        #expect(try await transport.isServiceAvailable())
        #expect(try await transport.isModelReady(model: "m"))
        server.wait()
        let after = neuralSpeechCounts()
        #if DEBUG || CASTOR_RUST_COMPARE
        #expect(after.fallback == before.fallback)
        #expect(after.rust > before.rust)
        #endif
        let requests = server.requests
        #expect(requests.count == 3)
        #expect(requests[0].hasPrefix("POST /v1/audio/speech HTTP/1.1\r\n"))
        #expect(requests[0].lowercased().contains("x-castor-request-id:"))
        #expect(requests[0].lowercased().contains("content-type: application/json\r\n"))
        #expect(requests[1].hasPrefix("GET /v1/audio/status HTTP/1.1\r\n"))
        #expect(requests[2].hasPrefix("GET /v1/audio/status HTTP/1.1\r\n"))
        #expect(!requests[1].lowercased().contains("x-castor-request-id:"))
        #expect(!requests.joined().contains("/v1/audio/preload"))
        #expect(!requests[0].lowercased().contains("accept-encoding"))
    }

    @Test func neuralSpeechPreloadHappensOnlyWhenExplicitlyRequested() async throws {
        let server = LocalHTTPTestServer(
            replies: [
                LocalHTTPReply(localReply(200, headers: ["Content-Type": "application/json"],
                                          body: #"{"status":"idle","model":null}"#)),
                LocalHTTPReply(localReply(200, headers: ["Content-Type": "application/json"], body: "{}")),
            ],
            expected: 2
        )
        defer { server.stop(); server.wait() }
        let transport = try NeuralSpeechTransport(
            endpoint: URL(string: "http://127.0.0.1:\(server.port)/v1/audio/speech")!, session: .shared)
        #expect(try await transport.isServiceAvailable())
        _ = await neuralWaitForRequests(server, count: 1)
        #expect(server.requests.count == 1)
        #expect(!server.requests[0].contains("/v1/audio/preload"))
        try await transport.preload(model: "m")
        server.wait()
        #expect(server.requests.count == 2)
        #expect(server.requests[1].hasPrefix("POST /v1/audio/preload HTTP/1.1\r\n"))
        #expect(server.requests[1].lowercased().contains("x-castor-request-id:"))
        #expect(server.requests[1].contains("{\"model\":\"m\"}"))
    }

    @Test func neuralSpeechCancelSendsSameRequestIDWithoutWaiting() async throws {
        let server = LocalHTTPTestServer(
            replies: [
                LocalHTTPReply(Data(), hold: 4.0),
                LocalHTTPReply(localReply(200, headers: ["Content-Type": "application/json"], body: "{}")),
            ],
            expected: 2,
            timeout: 6
        )
        defer { server.stop(); server.wait() }
        let before = neuralSpeechCounts()
        let transport = try NeuralSpeechTransport(
            endpoint: URL(string: "http://127.0.0.1:\(server.port)/v1/audio/speech")!, session: .shared)
        let payload = NeuralSpeechPayload(
            model: "m", input: "WAIT", instruct: "", voice: "v", speed: 1, langCode: "ja")
        let task = Task { try await transport.audio(for: payload) }
        #expect(await neuralWaitForRequests(server, count: 1, timeout: 2.0))
        let cancelledAt = Date()
        task.cancel()
        let error: Error? = await {
            do {
                _ = try await task.value
                return nil
            } catch {
                return error
            }
        }()
        #expect(Date().timeIntervalSince(cancelledAt) < 1.0)
        #expect((error as? URLError)?.code == .cancelled)
        #expect(await neuralWaitForRequests(server, count: 2, timeout: 2.0))
        let requests = server.requests
        #expect(requests.count >= 2)
        let speech = requests[0]
        let cancel = requests[1]
        #expect(speech.hasPrefix("POST /v1/audio/speech HTTP/1.1\r\n"))
        let uuidPattern = try NSRegularExpression(pattern: "[0-9A-Fa-f]{8}(-[0-9A-Fa-f]{4}){3}-[0-9A-Fa-f]{12}")
        let speechHeader = speech.components(separatedBy: "\r\n").first {
            $0.lowercased().hasPrefix("x-castor-request-id:")
        } ?? ""
        let speechID = speechHeader.split(separator: ":", maxSplits: 1).last?
            .trimmingCharacters(in: .whitespaces) ?? ""
        #expect(uuidPattern.firstMatch(in: speechID, range: NSRange(speechID.startIndex..., in: speechID)) != nil)
        #expect(cancel.hasPrefix("POST /v1/audio/cancel HTTP/1.1\r\n"))
        #expect(!cancel.lowercased().contains("x-castor-request-id:"))
        let cancelBody = cancel.components(separatedBy: "\r\n\r\n").last ?? ""
        let object = try #require(JSONSerialization.jsonObject(with: Data(cancelBody.utf8)) as? [String: Any])
        #expect(object["request_id"] as? String == speechID)
        let after = neuralSpeechCounts()
        #if DEBUG || CASTOR_RUST_COMPARE
        #expect(after.fallback == before.fallback)
        #endif
    }

    @Test func neuralSpeechStatusLimitAfterSendCountsOneFallbackAndReportsDisconnect() async throws {
        let bigBody = Data(repeating: 0x20, count: 131073)
        let server = LocalHTTPTestServer(
            replies: [LocalHTTPReply(neuralDataReply(status: 200, headers: ["Content-Type": "application/json"], body: bigBody))],
            expected: 1
        )
        defer { server.stop(); server.wait() }
        let before = neuralSpeechCounts()
        let transport = try NeuralSpeechTransport(
            endpoint: URL(string: "http://127.0.0.1:\(server.port)/v1/audio/speech")!, session: .shared)
        do {
            _ = try await transport.isServiceAvailable()
            Issue.record("expected limit failure")
        } catch let error as URLError {
            #expect(error.code == .networkConnectionLost)
        } catch {
            Issue.record("unexpected error \(error)")
        }
        server.wait()
        let after = neuralSpeechCounts()
        #if DEBUG || CASTOR_RUST_COMPARE
        #expect(after.fallback == before.fallback + 1)
        #endif
        #expect(server.requests.count == 1)
    }

    @Test func neuralSpeechNonSharedSessionStaysSwiftWithoutFallbackCount() async throws {
        LocalChatStubURLProtocol.reset(port: 10)
        defer { LocalChatStubURLProtocol.reset(port: 10) }
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [LocalChatStubURLProtocol.self]
        let session = URLSession(configuration: configuration)
        defer { session.invalidateAndCancel() }
        let before = neuralSpeechCounts()
        let transport = try NeuralSpeechTransport(
            endpoint: URL(string: "http://127.0.0.1:10/v1/audio/speech")!, session: session)
        #expect(try await transport.isServiceAvailable())
        #expect(LocalChatStubURLProtocol.count(port: 10) == 1)
        let after = neuralSpeechCounts()
        #if DEBUG || CASTOR_RUST_COMPARE
        #expect(after.fallback == before.fallback)
        #endif
    }

    #if DEBUG
    @Test func neuralSpeechRustFailureBeforeSendFallsBackOnceAndRetriesSwift() async throws {
        let server = LocalHTTPTestServer(
            replies: [LocalHTTPReply(localReply(200, headers: ["Content-Type": "application/json"],
                                               body: #"{"status":"idle","model":null}"#))],
            expected: 1
        )
        defer {
            RustPhase5TestHooks.clear(.neuralSpeech)
            server.stop(); server.wait()
        }
        let before = neuralSpeechCounts()
        RustPhase5TestHooks.failNextSend(.neuralSpeech, stage: .beforeSending)
        let transport = try NeuralSpeechTransport(
            endpoint: URL(string: "http://127.0.0.1:\(server.port)/v1/audio/speech")!, session: .shared)
        #expect(try await transport.isServiceAvailable())
        server.wait()
        let after = neuralSpeechCounts()
        #if DEBUG || CASTOR_RUST_COMPARE
        #expect(after.fallback == before.fallback + 1)
        #endif
        #expect(server.requests.count == 1)
        let request = server.requests[0].lowercased()
        #expect(request.contains("accept-encoding") || request.contains("user-agent"))
    }

    @Test func neuralSpeechRustFailureAfterSendDoesNotRetryAndReportsDisconnect() async throws {
        let server = LocalHTTPTestServer(
            replies: [LocalHTTPReply(localReply(200, headers: ["Content-Type": "application/json"],
                                               body: #"{"status":"idle","model":null}"#))],
            expected: 1
        )
        defer {
            RustPhase5TestHooks.clear(.neuralSpeech)
            server.stop(); server.wait()
        }
        let before = neuralSpeechCounts()
        RustPhase5TestHooks.failNextSend(.neuralSpeech, stage: .afterSending)
        let transport = try NeuralSpeechTransport(
            endpoint: URL(string: "http://127.0.0.1:\(server.port)/v1/audio/speech")!, session: .shared)
        do {
            _ = try await transport.isServiceAvailable()
            Issue.record("expected connection-lost error")
        } catch let error as URLError {
            #expect(error.code == .networkConnectionLost)
        } catch {
            Issue.record("unexpected error \(error)")
        }
        server.wait()
        let after = neuralSpeechCounts()
        #if DEBUG || CASTOR_RUST_COMPARE
        #expect(after.fallback == before.fallback + 1)
        #endif
        #expect(server.requests.count == 1)
    }
    #endif
}
#endif
#endif
