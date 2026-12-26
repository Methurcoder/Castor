import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif
import Testing
@testable import CastorCore

@MainActor
@Suite(.serialized)
struct AgentSessionCancellationTests {
    @Test(.timeLimit(.minutes(1))) func claudeCodeCancellationDuringStreamThrowsCancellationError() async throws {
        ClaudeBridgeStubURLProtocol.reset()
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [ClaudeBridgeStubURLProtocol.self]
        let urlSession = URLSession(configuration: configuration)
        let session = ClaudeCodeBridgeSession(session: urlSession)
        defer { urlSession.invalidateAndCancel() }

        let receivedDelta = LockedFlag()
        let task = Task { @MainActor in
            try await session.send(
                prompt: "hello",
                bridgeURL: "http://127.0.0.1:4510",
                workspacePath: "",
                personalityInstruction: "",
                onDelta: { _ in receivedDelta.set() },
                onStatus: { _ in },
                onApproval: { _ in }
            )
        }

        let streaming = await ClaudeBridgeStubURLProtocol.waitUntilTurnStreaming(receivedDelta)
        #expect(streaming)
        task.cancel()
        // The real bridge closes the response stream when it receives cancel.
        let cancelSent = await ClaudeBridgeStubURLProtocol.waitUntilCancelSent()
        #expect(cancelSent)
        await ClaudeBridgeStubURLProtocol.finishTurnStream()

        do {
            _ = try await task.value
            Issue.record("expected CancellationError")
        } catch is CancellationError {
            // Expected: user Stop cancels the turn.
        } catch {
            Issue.record("unexpected error: \(error)")
        }
    }

    @Test(.timeLimit(.minutes(1))) func claudeCodeDisconnectWithoutCancellationStillReportsDisconnect() async throws {
        ClaudeBridgeStubURLProtocol.reset()
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [ClaudeBridgeStubURLProtocol.self]
        let urlSession = URLSession(configuration: configuration)
        let session = ClaudeCodeBridgeSession(session: urlSession)
        defer { urlSession.invalidateAndCancel() }

        let receivedDelta = LockedFlag()
        let task = Task { @MainActor in
            try await session.send(
                prompt: "hello",
                bridgeURL: "http://127.0.0.1:4510",
                workspacePath: "",
                personalityInstruction: "",
                onDelta: { _ in receivedDelta.set() },
                onStatus: { _ in },
                onApproval: { _ in }
            )
        }

        let streaming = await ClaudeBridgeStubURLProtocol.waitUntilTurnStreaming(receivedDelta)
        #expect(streaming)
        // Let the stub close the stream normally without a result; the client
        // was not cancelled, so this is a real dropped connection.
        await ClaudeBridgeStubURLProtocol.finishTurnStream()

        do {
            _ = try await task.value
            Issue.record("expected disconnected error")
        } catch let error as ClaudeCodeBridgeError {
            guard case .disconnected = error else {
                Issue.record("unexpected error: \(error)")
                return
            }
        } catch {
            Issue.record("unexpected error: \(error)")
        }
    }

    @Test func codexNotificationTurnIDReadsProtocolShapes() {
        #expect(CodexAppServerSession.notificationTurnID(["turn": .object(["id": .string("turn-a")])]) == "turn-a")
        #expect(CodexAppServerSession.notificationTurnID(["turnId": .string("turn-b")]) == "turn-b")
        #expect(CodexAppServerSession.notificationTurnID(["turn_id": .string("turn-c")]) == "turn-c")
        #expect(CodexAppServerSession.notificationTurnID(["item": .object(["turnId": .string("turn-d")])]) == "turn-d")
        #expect(CodexAppServerSession.notificationTurnID(["delta": .string("hi")]) == nil)
        #expect(CodexAppServerSession.notificationTurnID(["turnId": .string("")]) == nil)
    }

    @Test func codexNotificationsFromOtherTurnsAreDropped() {
        let stale: Set<String> = ["old-turn"]
        let deltaA = CodexAppServerSession.shouldDeliverNotification(
            method: "item/agentMessage/delta",
            params: ["turnId": .string("old-turn"), "delta": .string("late")],
            activeTurnID: "new-turn",
            staleTurnIDs: stale
        )
        #expect(!deltaA)

        let completionA = CodexAppServerSession.shouldDeliverNotification(
            method: "turn/completed",
            params: ["turn": .object(["id": .string("old-turn")])],
            activeTurnID: "new-turn",
            staleTurnIDs: stale
        )
        #expect(!completionA)

        let deltaB = CodexAppServerSession.shouldDeliverNotification(
            method: "item/agentMessage/delta",
            params: ["turnId": .string("new-turn"), "delta": .string("hello")],
            activeTurnID: "new-turn",
            staleTurnIDs: stale
        )
        #expect(deltaB)

        let completionB = CodexAppServerSession.shouldDeliverNotification(
            method: "turn/completed",
            params: ["turn": .object(["id": .string("new-turn")])],
            activeTurnID: "new-turn",
            staleTurnIDs: stale
        )
        #expect(completionB)

        // A turn that has not been seen yet may announce itself while no turn
        // is active, but must not replace an already active turn.
        let startC = CodexAppServerSession.shouldDeliverNotification(
            method: "turn/started",
            params: ["turn": .object(["id": .string("turn-c")])],
            activeTurnID: nil,
            staleTurnIDs: stale
        )
        #expect(startC)
        let startWhileB = CodexAppServerSession.shouldDeliverNotification(
            method: "turn/started",
            params: ["turn": .object(["id": .string("turn-c")])],
            activeTurnID: "new-turn",
            staleTurnIDs: stale
        )
        #expect(!startWhileB)
        let staleStart = CodexAppServerSession.shouldDeliverNotification(
            method: "turn/started",
            params: ["turn": .object(["id": .string("old-turn")])],
            activeTurnID: nil,
            staleTurnIDs: stale
        )
        #expect(!staleStart)

        // Deltas/completions tagged with a turn ID are only accepted for the
        // active turn, never while no turn is active.
        let deltaWhileIdle = CodexAppServerSession.shouldDeliverNotification(
            method: "item/agentMessage/delta",
            params: ["turnId": .string("unknown-turn")],
            activeTurnID: nil,
            staleTurnIDs: stale
        )
        #expect(!deltaWhileIdle)
        let completionWhileIdle = CodexAppServerSession.shouldDeliverNotification(
            method: "turn/completed",
            params: ["turn": .object(["id": .string("unknown-turn")])],
            activeTurnID: nil,
            staleTurnIDs: stale
        )
        #expect(!completionWhileIdle)

        // Notifications without a turn ID are preserved for compatibility.
        #expect(CodexAppServerSession.shouldDeliverNotification(
            method: "item/agentMessage/delta",
            params: ["delta": .string("hello")],
            activeTurnID: "new-turn",
            staleTurnIDs: stale
        ))
        #expect(CodexAppServerSession.shouldDeliverNotification(
            method: "turn/completed",
            params: ["turn": .object(["status": .string("completed")])],
            activeTurnID: "new-turn",
            staleTurnIDs: stale
        ))
    }
}

private nonisolated final class ClaudeBridgeStubURLProtocol: URLProtocol, @unchecked Sendable {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var turnRequested = false
    nonisolated(unsafe) private static var deltaDelivered = false
    nonisolated(unsafe) private static var cancelSent = false
    nonisolated(unsafe) private static weak var openTurn: ClaudeBridgeStubURLProtocol?
    nonisolated(unsafe) private static var turnClosed = false

    private var isTurnStream = false
    private var finished = false

    override class func canInit(with request: URLRequest) -> Bool {
        request.url?.host == "127.0.0.1" && request.url?.port == 4510
    }

    override class func canonicalRequest(for request: URLRequest) -> URLRequest {
        request
    }

    override func startLoading() {
        let path = request.url?.path ?? ""
        let method = request.httpMethod ?? "GET"
        if path == "/health" {
            reply(statusCode: 200, body: Data("{}".utf8))
            return
        }
        if method == "POST", path == "/v1/turn" {
            Self.lock.lock()
            Self.turnRequested = true
            Self.turnClosed = false
            Self.openTurn = self
            Self.lock.unlock()

            let response = HTTPURLResponse(
                url: request.url!,
                statusCode: 200,
                httpVersion: nil,
                headerFields: ["Content-Type": "text/event-stream"]
            )!
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            isTurnStream = true
            // Stream one delta line, then leave the response open like a
            // running turn until the test closes it or the user cancels.
            client?.urlProtocol(self, didLoad: Data("{\"type\":\"delta\",\"text\":\"Hel\"}\n".utf8))
            Self.lock.lock()
            Self.deltaDelivered = true
            Self.lock.unlock()
            return
        }
        if method == "POST", path.hasPrefix("/v1/turn/"), path.hasSuffix("/cancel") {
            Self.lock.lock()
            Self.cancelSent = true
            Self.lock.unlock()
            reply(statusCode: 200, body: Data("{\"cancelled\":true}".utf8))
            return
        }
        reply(statusCode: 404, body: Data("{}".utf8))
    }

    override func stopLoading() {
        // Cancelled by URLSession tear-down or task cancellation. Completing
        // here would hide the cancellation path under test; the stub closes
        // the stream explicitly from the test.
    }

    private func reply(statusCode: Int, body: Data) {
        let response = HTTPURLResponse(
            url: request.url!,
            statusCode: statusCode,
            httpVersion: nil,
            headerFields: ["Content-Type": "application/json"]
        )!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: body)
        client?.urlProtocolDidFinishLoading(self)
    }

    private func finishStreamNormally() {
        guard isTurnStream, !finished else { return }
        finished = true
        client?.urlProtocolDidFinishLoading(self)
    }

    static func reset() {
        lock.lock()
        turnRequested = false
        deltaDelivered = false
        cancelSent = false
        openTurn = nil
        turnClosed = false
        lock.unlock()
    }

    private static func isTurnStreaming() -> Bool {
        lock.lock()
        defer { lock.unlock() }
        return turnRequested && deltaDelivered
    }

    private static func wasCancelSent() -> Bool {
        lock.lock()
        defer { lock.unlock() }
        return cancelSent
    }

    private static func takeOpenTurn() -> ClaudeBridgeStubURLProtocol? {
        lock.lock()
        defer { lock.unlock() }
        return openTurn
    }

    static func waitUntilTurnStreaming(_ receivedDelta: LockedFlag?) async -> Bool {
        for _ in 0..<300 {
            if isTurnStreaming(), receivedDelta == nil || receivedDelta?.isSet == true { return true }
            try? await Task.sleep(for: .milliseconds(10))
        }
        return false
    }

    static func waitUntilCancelSent() async -> Bool {
        for _ in 0..<200 {
            if wasCancelSent() { return true }
            try? await Task.sleep(for: .milliseconds(10))
        }
        return false
    }

    static func finishTurnStream() async {
        takeOpenTurn()?.finishStreamNormally()
    }
}


private nonisolated final class LockedFlag: @unchecked Sendable {
    private let lock = NSLock()
    private var value = false

    var isSet: Bool {
        lock.lock()
        defer { lock.unlock() }
        return value
    }

    func set() {
        lock.lock()
        value = true
        lock.unlock()
    }
}
