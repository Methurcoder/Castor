#if CASTOR_RUST_CORE
import ArilsCore
import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif
#if canImport(Darwin)
import Darwin
#elseif canImport(Glibc)
import Glibc
#endif
import Testing
@testable import CastorCore
#if !os(Windows)

private func claudeCounts() -> (rust: Int, fallback: Int) {
    var rust = 0
    var fallback = 0
    for line in RustCoreActivity.lines() where line.hasPrefix("rust-core: claudeBridge ") {
        let parts = line.split(separator: " ")
        for part in parts {
            if part.hasPrefix("rust=") { rust = Int(part.dropFirst(5)) ?? 0 }
            if part.hasPrefix("fallback=") { fallback = Int(part.dropFirst(9)) ?? 0 }
        }
    }
    return (rust, fallback)
}

/// Minimal loopback HTTP server for the Claude Rust-path tests. Each
/// connection runs the handler on its own thread so a streaming turn can
/// stay open while approvals or cancels arrive on another connection.
private nonisolated final class ClaudeScriptedServer: @unchecked Sendable {
    let port: UInt16
    private let descriptor: Int32
    private let lock = NSLock()
    private let condition = NSCondition()
    private var storedRequests: [String] = []
    private var stopped = false
    private var acceptFinished = false
    private var activeHandlers = 0
    private var finishedFlag = false
    private let finished = DispatchSemaphore(value: 0)
    private let listenerClosed = DispatchSemaphore(value: 0)
    var onRequest: (@Sendable (Int, String, Int32) -> Void)?

    init() {
        #if canImport(Darwin)
        let streamType = SOCK_STREAM
        #else
        let streamType = Int32(SOCK_STREAM.rawValue)
        #endif
        let fd = socket(AF_INET, streamType, 0)
        precondition(fd >= 0, "socket failed")
        var reuse: Int32 = 1
        setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &reuse, socklen_t(MemoryLayout<Int32>.size))
        var address = sockaddr_in()
        #if canImport(Darwin)
        address.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        #endif
        address.sin_family = sa_family_t(AF_INET)
        address.sin_port = 0
        address.sin_addr = in_addr(s_addr: inet_addr("127.0.0.1"))
        let bound = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                bind(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        }
        precondition(bound == 0, "bind failed")
        precondition(listen(fd, 8) == 0, "listen failed")
        var actual = sockaddr_in()
        var length = socklen_t(MemoryLayout<sockaddr_in>.size)
        _ = withUnsafeMutablePointer(to: &actual) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { getsockname(fd, $0, &length) }
        }
        port = UInt16(bigEndian: actual.sin_port)
        descriptor = fd
        let thread = Thread { [self] in
            var served = 0
            while !isStopped {
                var pollDescriptor = pollfd(fd: descriptor, events: Int16(POLLIN), revents: 0)
                let ready = poll(&pollDescriptor, 1, 20)
                if ready <= 0 { continue }
                var clientAddress = sockaddr_in()
                var clientLength = socklen_t(MemoryLayout<sockaddr_in>.size)
                let client = withUnsafeMutablePointer(to: &clientAddress) {
                    $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                        accept(descriptor, $0, &clientLength)
                    }
                }
                if client < 0 { continue }
                #if canImport(Darwin)
                var noPipe: Int32 = 1
                setsockopt(client, SOL_SOCKET, SO_NOSIGPIPE, &noPipe, socklen_t(MemoryLayout<Int32>.size))
                #endif
                let index = served
                served += 1
                lock.lock()
                activeHandlers += 1
                lock.unlock()
                let worker = Thread { [self] in
                    let request = Self.readRequest(client)
                    condition.lock()
                    storedRequests.append(request)
                    condition.broadcast()
                    condition.unlock()
                    onRequest?(index, request, client)
                    close(client)
                    handlerFinished()
                }
                worker.start()
            }
            // Only this thread uses the listener, so only it closes it.
            close(descriptor)
            listenerClosed.signal()
            lock.lock()
            acceptFinished = true
            let done = activeHandlers == 0 && !finishedFlag
            if done { finishedFlag = true }
            lock.unlock()
            if done { finished.signal() }
        }
        thread.start()
    }

    private func handlerFinished() {
        lock.lock()
        activeHandlers -= 1
        let done = acceptFinished && activeHandlers == 0 && !finishedFlag
        if done { finishedFlag = true }
        lock.unlock()
        if done { finished.signal() }
    }

    private var isStopped: Bool {
        lock.lock()
        defer { lock.unlock() }
        return stopped
    }

    var requests: [String] {
        condition.lock()
        defer { condition.unlock() }
        return storedRequests
    }

    var requestCount: Int { requests.count }

    func waitForRequests(_ count: Int, timeout: TimeInterval = 3) -> Bool {
        let deadline = Date().addingTimeInterval(timeout)
        condition.lock()
        defer { condition.unlock() }
        while storedRequests.count < count && !stopped && Date() < deadline {
            if !condition.wait(until: deadline) { break }
        }
        return storedRequests.count >= count
    }

    func waitForRequest(containing needle: String, timeout: TimeInterval = 3) -> Bool {
        let deadline = Date().addingTimeInterval(timeout)
        condition.lock()
        defer { condition.unlock() }
        while !storedRequests.contains(where: { $0.contains(needle) }) && !stopped && Date() < deadline {
            if !condition.wait(until: deadline) { break }
        }
        return storedRequests.contains(where: { $0.contains(needle) })
    }

    func stop() {
        lock.lock()
        let wasStopped = stopped
        stopped = true
        lock.unlock()
        if !wasStopped { _ = listenerClosed.wait(timeout: .now() + 2) }
        condition.lock()
        condition.broadcast()
        condition.unlock()
        lock.lock()
        let done = acceptFinished && activeHandlers == 0 && !finishedFlag
        if done { finishedFlag = true }
        lock.unlock()
        if done { finished.signal() }
    }

    func wait() {
        _ = finished.wait(timeout: .now() + 6)
    }

    private static func readRequest(_ client: Int32) -> String {
        var timeout = timeval(tv_sec: 20, tv_usec: 0)
        setsockopt(client, SOL_SOCKET, SO_RCVTIMEO, &timeout, socklen_t(MemoryLayout<timeval>.size))
        var data = Data()
        var buffer = [UInt8](repeating: 0, count: 4096)
        var headerEnd: Int?
        var contentLength = 0
        while true {
            let count = buffer.withUnsafeMutableBytes { raw in
                recv(client, raw.baseAddress, raw.count, 0)
            }
            if count <= 0 { break }
            data.append(contentsOf: buffer[0..<count])
            if headerEnd == nil {
                if let range = data.range(of: Data("\r\n\r\n".utf8)) {
                    headerEnd = range.upperBound
                    let head = String(decoding: data[..<range.lowerBound], as: UTF8.self).lowercased()
                    for line in head.split(separator: "\r\n") {
                        if line.hasPrefix("content-length:") {
                            contentLength = Int(line.dropFirst(15).trimmingCharacters(in: .whitespaces)) ?? 0
                        }
                    }
                }
            }
            if let end = headerEnd, data.count >= end + contentLength { break }
        }
        return String(decoding: data, as: UTF8.self)
    }

    static func write(_ client: Int32, _ text: String) {
        let data = Data(text.utf8)
        _ = data.withUnsafeBytes { raw -> Int in
            guard let base = raw.baseAddress else { return 0 }
            var sent = 0
            while sent < raw.count {
                let count = send(client, base.advanced(by: sent), raw.count - sent, 0)
                if count <= 0 { break }
                sent += count
            }
            return sent
        }
    }

    static func respond(_ client: Int32, status: Int = 200, body: String) {
        let header = "HTTP/1.1 \(status) OK\r\nContent-Type: application/json\r\nContent-Length: \(body.utf8.count)\r\nConnection: close\r\n\r\n"
        write(client, header + body)
    }

    static func beginChunked(_ client: Int32) {
        write(client, "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n")
    }

    static func sendChunk(_ client: Int32, _ text: String) {
        write(client, String(text.utf8.count, radix: 16) + "\r\n" + text + "\r\n")
    }

    static func endChunked(_ client: Int32) {
        write(client, "0\r\n\r\n")
    }
}

@Suite(.serialized)
struct Phase5C3ClaudeBridgeRustTests {
    @Test func claudeRustTurnSkipsUnreadableLinesAndStreamsCumulativeDeltas() async throws {
        let server = ClaudeScriptedServer()
        server.onRequest = { index, request, client in
            if index == 0 {
                ClaudeScriptedServer.respond(client, body: "{}")
            } else {
                ClaudeScriptedServer.beginChunked(client)
                ClaudeScriptedServer.sendChunk(client, "{\"type\":\"status\",\"message\":\"working\"}\n")
                ClaudeScriptedServer.sendChunk(client, "{broken\n\n")
                ClaudeScriptedServer.sendChunk(client, "{\"type\":\"delta\",\"text\":\"Hel\"}\n")
                ClaudeScriptedServer.sendChunk(client, "{\"type\":\"delta\",\"text\":\"lo\"}\n")
                ClaudeScriptedServer.sendChunk(client, "{\"type\":\"result\",\"text\":\"Final\"}\n")
                ClaudeScriptedServer.endChunked(client)
            }
        }
        defer { server.stop(); server.wait() }
        let before = claudeCounts()
        let session = ClaudeCodeBridgeSession()
        var statuses: [String] = []
        var deltas: [String] = []
        let result = try await session.send(
            prompt: "hello", bridgeURL: "http://127.0.0.1:\(server.port)",
            workspacePath: "/tmp", personalityInstruction: "p",
            onDelta: { deltas.append($0) }, onStatus: { statuses.append($0) }, onApproval: { _ in }
        )
        #expect(result == "Final")
        #expect(statuses == ["Connecting to Claude Code bridge...", "working"])
        #expect(deltas == ["Hel", "Hello", "Final"])
        #expect(session.pendingApproval == nil)
        #expect(server.waitForRequests(2))
        let requests = server.requests
        #expect(requests[0].hasPrefix("GET /health HTTP/1.1\r\n"))
        #expect(requests[1].hasPrefix("POST /v1/turn HTTP/1.1\r\n"))
        #expect(requests[1].lowercased().contains("content-type: application/json\r\n"))
        #expect(requests[1].contains("\"turn_id\":"))
        #expect(requests[1].contains("\\/tmp"))
        #if DEBUG || CASTOR_RUST_COMPARE
        let after = claudeCounts()
        if ClaudeBridgeTransport.usesRust(url: URL(string: "http://127.0.0.1:\(server.port)")!, session: .shared) {
            #expect(after.rust > before.rust)
            #expect(after.fallback == before.fallback)
        }
        #endif
    }

    @Test func claudeRustSendsApprovalOnlyForMatchingExplicitAction() async throws {
        let server = ClaudeScriptedServer()
        let approved = LockedFlag()
        server.onRequest = { index, request, client in
            if index == 0 {
                ClaudeScriptedServer.respond(client, body: "{}")
            } else if index == 1 {
                ClaudeScriptedServer.beginChunked(client)
                ClaudeScriptedServer.sendChunk(
                    client,
                    "{\"type\":\"approval\",\"approval_id\":\"a1\",\"tool_name\":\"Bash\",\"input\":{\"command\":\"ls -la /tmp\",\"説明\":\"x\",\"n\":[1,0.5,-3,1e21,true,null]}}\n"
                )
                let arrived = server.waitForRequest(containing: "/v1/approvals/", timeout: 3)
                if arrived {
                    ClaudeScriptedServer.sendChunk(client, "{\"type\":\"result\",\"text\":\"ok\"}\n")
                }
                ClaudeScriptedServer.endChunked(client)
            } else {
                #expect(request.hasPrefix("POST /v1/approvals/a1 HTTP/1.1\r\n"))
                let body = request.components(separatedBy: "\r\n\r\n").last ?? ""
                #expect(body.contains("\"turn_id\""))
                #expect(body.contains("\"approved\":true"))
                approved.set()
                ClaudeScriptedServer.respond(client, body: "{}")
            }
        }
        defer {
            #if DEBUG
            RustPhase5TestHooks.clear(.claudeBridge)
            #endif
            server.stop(); server.wait()
        }
        let session = ClaudeCodeBridgeSession()
        let before = claudeCounts()
        var statuses: [String] = []
        var approvalRequest: ClaudeCodeApprovalRequest?
        var answers: [String] = []
        let expectation = ApprovalHolder()
        let task = Task { @MainActor in
            try await session.send(
                prompt: "hello", bridgeURL: "http://127.0.0.1:\(server.port)",
                workspacePath: "/tmp", personalityInstruction: "p",
                onDelta: { _ in }, onStatus: { statuses.append($0) },
                onApproval: { request in
                    guard let request else {
                        statuses.append("no approval")
                        return
                    }
                    approvalRequest = request
                    statuses.append("approval \(request.approvalID) \(request.toolName)")
                    Task { @MainActor in
                        // A request object with the same approval ID but a
                        // different UI identity must be a no-op.
                        let other = ClaudeCodeApprovalRequest(
                            approvalID: request.approvalID, turnID: request.turnID,
                            toolName: request.toolName, title: request.title, detail: request.detail)
                        do {
                            try await session.resolveApproval(other, approved: false)
                            answers.append("mismatch-ignored")
                        } catch { answers.append("mismatch-error") }
                        // Wait briefly: no approval request may have been sent.
                        try? await Task.sleep(for: .milliseconds(80))
                        answers.append("before-resolve \(server.requests.filter { $0.contains("/v1/approvals/") }.count)")
                        do {
                            try await session.resolveApproval(request, approved: true)
                            answers.append("answered")
                        } catch { answers.append("resolve-error \(error)") }
                    }
                    expectation.set(request)
                }
            )
        }
        let result = try await task.value
        #expect(result == "ok")
        #expect(approvalRequest?.approvalID == "a1")
        #expect(approvalRequest?.toolName == "Bash")
        #expect(approvalRequest?.title == "Allow this command?")
        #expect(approvalRequest?.detail.contains("Claude Code wants to run a command.") == true)
        #expect(approvalRequest?.detail.contains("1e+21") == true)
        #expect(approvalRequest?.detail.contains("\\/tmp") == true)
        #expect(approved.isSet)
        let deadline = Date().addingTimeInterval(2)
        while !answers.contains("answered") && Date() < deadline {
            try? await Task.sleep(for: .milliseconds(10))
        }
        #expect(answers.contains("mismatch-ignored"))
        #expect(answers.contains("before-resolve 0"))
        #expect(answers.contains("answered"))
        #expect(statuses.contains("approval a1 Bash"))
        #expect(statuses.contains("Waiting for your approval..."))
        #expect(statuses.contains("Approved. Claude Code is continuing..."))
        #expect(session.pendingApproval == nil)
        #expect(server.requests.filter { $0.contains("/v1/approvals/") }.count == 1)
        #if DEBUG || CASTOR_RUST_COMPARE
        let after = claudeCounts()
        if ClaudeBridgeTransport.usesRust(url: URL(string: "http://127.0.0.1:\(server.port)")!, session: .shared) {
            #expect(after.rust > before.rust)
            #expect(after.fallback == before.fallback)
        }
        #endif
    }

    @Test func claudeRustApprovalIDsMustMatchInRustStateMachine() async throws {
        let server = ClaudeScriptedServer()
        server.onRequest = { index, request, client in
            if index == 0 {
                ClaudeScriptedServer.respond(client, body: "{}")
            } else if index == 1 {
                ClaudeScriptedServer.beginChunked(client)
                ClaudeScriptedServer.sendChunk(
                    client,
                    "{\"type\":\"approval\",\"approval_id\":\"a2\",\"tool_name\":\"Edit\",\"input\":{\"path\":\"x\"}}\n"
                )
                let arrived = server.waitForRequest(containing: "/v1/approvals/a2", timeout: 3)
                if arrived {
                    ClaudeScriptedServer.sendChunk(client, "{\"type\":\"result\",\"text\":\"done\"}\n")
                }
                ClaudeScriptedServer.endChunked(client)
            } else {
                ClaudeScriptedServer.respond(client, body: "{}")
            }
        }
        defer { server.stop(); server.wait() }
        let bridge = ClaudeRustBridge()
        let cancel = RustCancelHandle()
        defer { cancel.close() }
        let opened = await bridge.openTurn(
            host: "127.0.0.1", port: server.port,
            baseURL: "http://127.0.0.1:\(server.port)", turnID: "turn-a",
            prompt: "hi", workspace: "/tmp", personality: "", cancel: cancel
        )
        guard case .success(let open) = opened, case .streamReady = open.outcome else {
            Issue.record("rust turn did not start: \(opened)")
            return
        }
        let next = await bridge.nextAction(generation: open.generation, cancel: cancel)
        guard case .success(let action) = next, case .approval(let approvalID, let turnID, _, _, _) = action.actions.first else {
            Issue.record("missing approval action: \(next)")
            return
        }
        #expect(approvalID == "a2")
        #expect(turnID == "turn-a")
        // Wrong approval ID or wrong turn ID is a no-op in the Rust state
        // machine and never reaches the server.
        let wrongID = await bridge.resolveApproval(
            approvalID: "wrong", turnID: turnID, approved: true, cancel: cancel)
        guard case .success(let wrongIDResult) = wrongID, case .noOp = wrongIDResult.outcome else {
            Issue.record("expected noOp for wrong approval id: \(wrongID)")
            return
        }
        let wrongTurn = await bridge.resolveApproval(
            approvalID: approvalID, turnID: "turn-other", approved: true, cancel: cancel)
        guard case .success(let wrongTurnResult) = wrongTurn, case .noOp = wrongTurnResult.outcome else {
            Issue.record("expected noOp for wrong turn id: \(wrongTurn)")
            return
        }
        try? await Task.sleep(for: .milliseconds(80))
        #expect(server.requests.filter { $0.contains("/v1/approvals/") }.isEmpty)
        let good = await bridge.resolveApproval(
            approvalID: approvalID, turnID: turnID, approved: false, cancel: cancel)
        guard case .success(let goodResult) = good, case .success = goodResult.outcome else {
            Issue.record("expected approval success: \(good)")
            return
        }
        #expect(goodResult.actions.contains { if case .clearPendingAndNotify = $0 { return true }; return false })
        #expect(goodResult.actions.contains { if case .status(let text) = $0 { return text.contains("Declined") }; return false })
    }

    @Test func claudeRustCancellationReturnsWithinOneSecondAndSendsCancel() async throws {
        let server = ClaudeScriptedServer()
        server.onRequest = { index, request, client in
            if index == 0 {
                ClaudeScriptedServer.respond(client, body: "{}")
            } else if index == 1 {
                ClaudeScriptedServer.beginChunked(client)
                ClaudeScriptedServer.sendChunk(client, "{\"type\":\"status\",\"message\":\"started\"}\n")
                let arrived = server.waitForRequest(containing: "/cancel", timeout: 2)
                if arrived { ClaudeScriptedServer.endChunked(client) }
            } else {
                ClaudeScriptedServer.respond(client, body: "{}")
            }
        }
        defer { server.stop(); server.wait() }
        let session = ClaudeCodeBridgeSession()
        let started = LockedFlag()
        let task = Task { @MainActor in
            try await session.send(
                prompt: "WAIT", bridgeURL: "http://127.0.0.1:\(server.port)",
                workspacePath: "/tmp", personalityInstruction: "p",
                onDelta: { _ in }, onStatus: { text in
                    if text == "started" { started.set() }
                }, onApproval: { _ in }
            )
        }
        #expect(await waitFor { started.isSet })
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
        #expect(error is CancellationError)
        #expect(await waitFor { server.requests.contains { $0.contains("/cancel") } })
        let cancelRequest = server.requests.first { $0.contains("/cancel") } ?? ""
        #expect(cancelRequest.hasPrefix("POST /v1/turn/"))
        #expect(cancelRequest.contains("/cancel HTTP/1.1\r\n"))
        #expect(cancelRequest.hasSuffix("{}"))
        #expect(server.requests.filter { $0.contains("/cancel") }.count == 1)
    }

    @Test func claudeRustDisconnectClearsApprovalAndReportsDisconnected() async throws {
        let server = ClaudeScriptedServer()
        server.onRequest = { index, request, client in
            if index == 0 {
                ClaudeScriptedServer.respond(client, body: "{}")
            } else if index == 1 {
                ClaudeScriptedServer.beginChunked(client)
                ClaudeScriptedServer.sendChunk(client, "{\"type\":\"delta\",\"text\":\"partial\"}\n")
                let arrived = server.waitForRequest(containing: "/cancel", timeout: 2)
                if arrived { ClaudeScriptedServer.endChunked(client) }
            } else {
                ClaudeScriptedServer.respond(client, body: "{}")
            }
        }
        defer { server.stop(); server.wait() }
        let session = ClaudeCodeBridgeSession()
        let streaming = LockedFlag()
        let task = Task { @MainActor in
            try await session.send(
                prompt: "WAIT", bridgeURL: "http://127.0.0.1:\(server.port)",
                workspacePath: "/tmp", personalityInstruction: "p",
                onDelta: { _ in }, onStatus: { _ in }, onApproval: { _ in }
            )
        }
        #expect(await waitFor { streaming.isSet || server.requestCount >= 2 })
        session.disconnect()
        #expect(session.pendingApproval == nil)
        #expect(await waitFor { server.requests.contains { $0.contains("/cancel") } })
        let error: Error? = await {
            do {
                _ = try await task.value
                return nil
            } catch {
                return error
            }
        }()
        guard case .some(let error) = error, let bridgeError = error as? ClaudeCodeBridgeError,
              case .disconnected = bridgeError else {
            Issue.record("expected disconnected error, got \(String(describing: error))")
            return
        }
    }

    @Test func claudeRustNonSharedSessionAndHTTPSStaySwiftWithoutCount() throws {
        let shared = URLSession.shared
        let custom = URLSession(configuration: .ephemeral)
        defer { custom.invalidateAndCancel() }
        let valid = URL(string: "http://127.0.0.1:1234")!
        #expect(ClaudeBridgeTransport.eligible(url: valid, session: shared))
        #expect(!ClaudeBridgeTransport.eligible(url: valid, session: custom))
        #expect(!ClaudeBridgeTransport.eligible(url: URL(string: "https://127.0.0.1:1234")!, session: shared))
        #expect(!ClaudeBridgeTransport.eligible(url: URL(string: "http://localhost.evil.com:1234")!, session: shared))
        #expect(!ClaudeBridgeTransport.eligible(url: URL(string: "http://127.0.0.1@evil.com:1234")!, session: shared))
        #expect(!ClaudeBridgeTransport.eligible(url: URL(string: "http://[::ffff:127.0.0.1]:1234")!, session: shared))
        #expect(!ClaudeBridgeTransport.eligible(url: URL(string: "http://0.0.0.0:1234")!, session: shared))
        #expect(!ClaudeBridgeTransport.eligible(url: URL(string: "http://127.0.0.1:1234/remote")!, session: shared))
        #expect(!ClaudeCodeBridgeSession.isAllowedBridgeURL("http://127.0.0.1.evil.com"))
        #expect(!ClaudeCodeBridgeSession.isAllowedBridgeURL("http://127.1"))
        #expect(!ClaudeCodeBridgeSession.isAllowedBridgeURL("http://u:p@127.0.0.1"))
        #expect(!ClaudeCodeBridgeSession.isAllowedBridgeURL("http://127.0.0.1@evil.com"))
        #expect(!ClaudeCodeBridgeSession.isAllowedBridgeURL("ws://127.0.0.1"))
        #expect(!ClaudeCodeBridgeSession.isAllowedBridgeURL("wss://localhost:4500/x"))
        // HTTPS is a supported bridge URL for the Swift URLSession path.
        #expect(ClaudeCodeBridgeSession.isAllowedBridgeURL("https://localhost:4510"))

        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [LocalChatStubURLProtocol.self]
        let stubSession = URLSession(configuration: configuration)
        defer { stubSession.invalidateAndCancel() }
        // The existing custom-session cancellation tests keep using Swift;
        // this checks the wrapper's eligibility decision makes no Rust call.
        let before = claudeCounts()
        #expect(!ClaudeBridgeTransport.usesRust(url: valid, session: stubSession))
        #if DEBUG || CASTOR_RUST_COMPARE
        let after = claudeCounts()
        #expect(after.rust == before.rust)
        #expect(after.fallback == before.fallback)
        #endif
    }

    @Test func claudeRustDoesNotBlockMainActorWhileHealthIsSlow() async throws {
        let server = ClaudeScriptedServer()
        let mainActorRan = LockedFlag()
        let ranWhileHealthWasHeld = LockedFlag()
        server.onRequest = { index, request, client in
            if index == 0 {
                // Hold the health reply until the main actor has done other
                // work. Order, not elapsed time: tests in other suites share
                // the main actor and can keep it busy for a while.
                let deadline = Date().addingTimeInterval(10)
                while !mainActorRan.isSet && Date() < deadline {
                    Thread.sleep(forTimeInterval: 0.005)
                }
                if mainActorRan.isSet { ranWhileHealthWasHeld.set() }
                ClaudeScriptedServer.respond(client, body: "{}")
            } else {
                ClaudeScriptedServer.beginChunked(client)
                ClaudeScriptedServer.sendChunk(client, "{\"type\":\"result\",\"text\":\"ok\"}\n")
                ClaudeScriptedServer.endChunked(client)
            }
        }
        defer { server.stop(); server.wait() }
        let session = ClaudeCodeBridgeSession()
        let completed = LockedFlag()
        let task = Task { @MainActor in
            let text = try await session.send(
                prompt: "hi", bridgeURL: "http://127.0.0.1:\(server.port)",
                workspacePath: "/tmp", personalityInstruction: "p",
                onDelta: { _ in }, onStatus: { _ in }, onApproval: { _ in }
            )
            completed.set()
            return text
        }
        let deadline = Date().addingTimeInterval(10)
        while server.requestCount == 0 && Date() < deadline {
            try await Task.sleep(for: .milliseconds(5))
        }
        // The server still holds the health reply, but the main actor runs:
        // the blocking Rust call is on its own Thread.
        #expect(!completed.isSet)
        await MainActor.run { mainActorRan.set() }
        #expect(try await task.value == "ok")
        #expect(ranWhileHealthWasHeld.isSet)
        #expect(completed.isSet)
    }

    #if DEBUG
    @Test func claudeRustFailureBeforeSendFallsBackOnceAndRetriesSwift() async throws {
        let server = ClaudeScriptedServer()
        server.onRequest = { index, _request, client in
            if index == 0 {
                ClaudeScriptedServer.respond(client, body: "{}")
            } else {
                let body = "{\"type\":\"status\",\"message\":\"retry\"}\n{\"type\":\"result\",\"text\":\"swift\"}\n"
                ClaudeScriptedServer.write(
                    client,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nContent-Length: \(body.utf8.count)\r\nConnection: close\r\n\r\n" + body)
            }
        }
        defer {
            #if DEBUG
            RustPhase5TestHooks.clear(.claudeBridge)
            #endif
            server.stop(); server.wait()
        }
        let before = claudeCounts()
        RustPhase5TestHooks.failNextSend(.claudeBridge, stage: .beforeSending)
        let session = ClaudeCodeBridgeSession()
        let result = try await session.send(
            prompt: "hi", bridgeURL: "http://127.0.0.1:\(server.port)",
            workspacePath: "/tmp", personalityInstruction: "p",
            onDelta: { _ in }, onStatus: { _ in }, onApproval: { _ in }
        )
        #expect(result == "swift")
        #expect(server.waitForRequests(2))
        #expect(server.requestCount == 2)
        #if DEBUG || CASTOR_RUST_COMPARE
        let after = claudeCounts()
        #expect(after.fallback == before.fallback + 1)
        #endif
    }

    @Test func claudeRustFailureAfterSendFallsBackOnceWithoutRetry() async throws {
        let server = ClaudeScriptedServer()
        server.onRequest = { index, _request, client in
            if index == 0 {
                ClaudeScriptedServer.respond(client, body: "{}")
            } else {
                ClaudeScriptedServer.beginChunked(client)
                ClaudeScriptedServer.sendChunk(client, "{\"type\":\"result\",\"text\":\"ok\"}\n")
                ClaudeScriptedServer.endChunked(client)
            }
        }
        defer {
            #if DEBUG
            RustPhase5TestHooks.clear(.claudeBridge)
            #endif
            server.stop(); server.wait()
        }
        let before = claudeCounts()
        RustPhase5TestHooks.failNextSend(.claudeBridge, stage: .afterSending)
        let session = ClaudeCodeBridgeSession()
        do {
            _ = try await session.send(
                prompt: "hi", bridgeURL: "http://127.0.0.1:\(server.port)",
                workspacePath: "/tmp", personalityInstruction: "p",
                onDelta: { _ in }, onStatus: { _ in }, onApproval: { _ in }
            )
            Issue.record("expected connection-lost error")
        } catch let error as URLError {
            #expect(error.code == .networkConnectionLost)
        } catch {
            Issue.record("unexpected error \(error)")
        }
        #expect(server.waitForRequests(2))
        #expect(server.requestCount == 2)
        #if DEBUG || CASTOR_RUST_COMPARE
        let after = claudeCounts()
        #expect(after.fallback == before.fallback + 1)
        #endif
    }

    @Test func claudeRustApprovalFailureBeforeAndAfterSendRules() async throws {
        // First: before-sending hook falls back once and the Swift URLSession
        // approval retry is delivered; the turn completes normally.
        let server = ClaudeScriptedServer()
        server.onRequest = { index, request, client in
            if index == 0 {
                ClaudeScriptedServer.respond(client, body: "{}")
            } else if index == 1 {
                ClaudeScriptedServer.beginChunked(client)
                ClaudeScriptedServer.sendChunk(
                    client,
                    "{\"type\":\"approval\",\"approval_id\":\"a3\",\"tool_name\":\"Bash\",\"input\":{\"command\":\"ls\"}}\n"
                )
                let arrived = server.waitForRequest(containing: "/v1/approvals/a3", timeout: 3)
                if arrived {
                    ClaudeScriptedServer.sendChunk(client, "{\"type\":\"result\",\"text\":\"ok\"}\n")
                }
                ClaudeScriptedServer.endChunked(client)
            } else {
                #expect(request.hasPrefix("POST /v1/approvals/a3 HTTP/1.1\r\n"))
                ClaudeScriptedServer.respond(client, body: "{}")
            }
        }
        defer {
            #if DEBUG
            RustPhase5TestHooks.clear(.claudeBridge)
            #endif
            server.stop(); server.wait()
        }
        let before = claudeCounts()
        let session = ClaudeCodeBridgeSession()
        var resolved = false
        let result = try await session.send(
            prompt: "hi", bridgeURL: "http://127.0.0.1:\(server.port)",
            workspacePath: "/tmp", personalityInstruction: "p",
            onDelta: { _ in }, onStatus: { _ in },
            onApproval: { request in
                guard let request else { return }
                Task { @MainActor in
                    RustPhase5TestHooks.failNextSend(.claudeBridge, stage: .beforeSending)
                    do {
                        try await session.resolveApproval(request, approved: true)
                        resolved = true
                    } catch { resolved = false }
                }
            }
        )
        #expect(result == "ok")
        let deadline = Date().addingTimeInterval(2)
        while !resolved && Date() < deadline {
            try? await Task.sleep(for: .milliseconds(10))
        }
        #expect(resolved)
        #expect(server.requests.filter { $0.contains("/v1/approvals/a3") }.count == 1)
        #if DEBUG || CASTOR_RUST_COMPARE
        var after = claudeCounts()
        #expect(after.fallback == before.fallback + 1)
        #endif

        // Second: after-sending hook sends the approval once then reports the
        // disconnect without a retry.
        let server2 = ClaudeScriptedServer()
        server2.onRequest = { index, request, client in
            if index == 0 {
                ClaudeScriptedServer.respond(client, body: "{}")
            } else if index == 1 {
                ClaudeScriptedServer.beginChunked(client)
                ClaudeScriptedServer.sendChunk(
                    client,
                    "{\"type\":\"approval\",\"approval_id\":\"a4\",\"tool_name\":\"Bash\",\"input\":{\"command\":\"ls\"}}\n"
                )
                let arrived = server2.waitForRequest(containing: "/v1/approvals/a4", timeout: 3)
                if arrived {
                    ClaudeScriptedServer.sendChunk(client, "{\"type\":\"result\",\"text\":\"ok\"}\n")
                }
                ClaudeScriptedServer.endChunked(client)
            } else {
                ClaudeScriptedServer.respond(client, body: "{}")
            }
        }
        defer {
            #if DEBUG
            RustPhase5TestHooks.clear(.claudeBridge)
            #endif
            server2.stop(); server2.wait()
        }
        let session2 = ClaudeCodeBridgeSession()
        var approvalError: Error?
        let result2 = try await session2.send(
            prompt: "hi", bridgeURL: "http://127.0.0.1:\(server2.port)",
            workspacePath: "/tmp", personalityInstruction: "p",
            onDelta: { _ in }, onStatus: { _ in },
            onApproval: { request in
                guard let request else { return }
                Task { @MainActor in
                    RustPhase5TestHooks.failNextSend(.claudeBridge, stage: .afterSending)
                    do {
                        try await session2.resolveApproval(request, approved: true)
                    } catch {
                        approvalError = error
                    }
                }
            }
        )
        #expect(result2 == "ok")
        let deadline2 = Date().addingTimeInterval(2)
        while approvalError == nil && Date() < deadline2 {
            try? await Task.sleep(for: .milliseconds(10))
        }
        #expect((approvalError as? URLError)?.code == .networkConnectionLost)
        #expect(server2.requests.filter { $0.contains("/v1/approvals/a4") }.count == 1)
        #if DEBUG || CASTOR_RUST_COMPARE
        let after2 = claudeCounts()
        #expect(after2.fallback == before.fallback + 2)
        #endif
    }
    #endif
}

private nonisolated final class LockedFlag: @unchecked Sendable {
    private let lock = NSLock()
    private var value = false
    var isSet: Bool {
        lock.lock(); defer { lock.unlock() }
        return value
    }
    func set() {
        lock.lock(); value = true; lock.unlock()
    }
}

private nonisolated final class ApprovalHolder: @unchecked Sendable {
    private let lock = NSLock()
    private var stored: ClaudeCodeApprovalRequest?
    func set(_ value: ClaudeCodeApprovalRequest) {
        lock.lock(); stored = value; lock.unlock()
    }
}

private func waitFor(_ condition: @escaping () -> Bool, timeout: TimeInterval = 3) async -> Bool {
    let deadline = Date().addingTimeInterval(timeout)
    while Date() < deadline {
        if condition() { return true }
        try? await Task.sleep(for: .milliseconds(10))
    }
    return condition()
}
#endif
#endif
