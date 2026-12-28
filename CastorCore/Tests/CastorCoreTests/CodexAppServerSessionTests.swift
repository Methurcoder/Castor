import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif
#if canImport(Network)
import Network
#endif
import Testing
@testable import CastorCore

#if canImport(Network)
@MainActor
struct CodexAppServerSessionTests {
    @Test(.timeLimit(.minutes(1))) func cancellingBeforeTurnStartResponseInterruptsReturnedTurn() async throws {
        let server = try StubCodexWebSocketServer()
        defer { server.stop() }
        server.holdFirstTurnStartResponse = true
        let session = CodexAppServerSession(serviceProbe: { _ in true })
        let firstStatuses = LockedLog()
        let firstTask = Task { @MainActor in
            try await session.send(
                prompt: "first",
                serverURL: "ws://127.0.0.1:\(server.port)",
                workspacePath: "",
                personalityInstruction: "",
                onDelta: { _ in },
                onStatus: { firstStatuses.append($0) },
                onApproval: { _ in }
            )
        }

        let sawFirstTurnStart = await server.waitForRequest(method: "turn/start", count: 1)
        #expect(sawFirstTurnStart)
        #expect(server.requestCount(method: "turn/interrupt") == 0)

        // User cancels while turn/start is still in flight.
        firstTask.cancel()
        do {
            _ = try await firstTask.value
            Issue.record("expected CancellationError")
        } catch is CancellationError {
            // Expected.
        } catch {
            Issue.record("unexpected error: \(error)")
        }

        // Now the delayed turn/start response arrives with the server's turn ID.
        server.respondToHeldTurnStart(turnID: "turn-1")
        let interrupted = await server.waitForRequest(method: "turn/interrupt", count: 1)
        #expect(interrupted)
        let interruptParams = server.lastRequestParams(method: "turn/interrupt")
        #expect(interruptParams?["turnId"] as? String == "turn-1")
        #expect(interruptParams?["threadId"] as? String == "thread-1")
    }

    @Test(.timeLimit(.minutes(1))) func lateNotificationsFromInterruptedTurnDoNotDisturbNextTurn() async throws {
        let server = try StubCodexWebSocketServer()
        defer { server.stop() }
        server.holdFirstTurnStartResponse = true
        let session = CodexAppServerSession(serviceProbe: { _ in true })

        let firstTask = Task { @MainActor in
            try await session.send(
                prompt: "first",
                serverURL: "ws://127.0.0.1:\(server.port)",
                workspacePath: "",
                personalityInstruction: "",
                onDelta: { _ in },
                onStatus: { _ in },
                onApproval: { _ in }
            )
        }
        let sawFirstTurnStart = await server.waitForRequest(method: "turn/start", count: 1)
        #expect(sawFirstTurnStart)
        firstTask.cancel()
        do {
            _ = try await firstTask.value
            Issue.record("expected CancellationError")
        } catch is CancellationError {
            // Expected.
        } catch {
            Issue.record("unexpected error: \(error)")
        }
        server.respondToHeldTurnStart(turnID: "turn-1")
        let interrupted = await server.waitForRequest(method: "turn/interrupt", count: 1)
        #expect(interrupted)

        // Start the next turn. It gets turn-2 and announces turn/started.
        let secondDeltas = LockedLog()
        let secondStatuses = LockedLog()
        let secondTask = Task { @MainActor in
            try await session.send(
                prompt: "second",
                serverURL: "ws://127.0.0.1:\(server.port)",
                workspacePath: "",
                personalityInstruction: "",
                onDelta: { secondDeltas.append($0) },
                onStatus: { secondStatuses.append($0) },
                onApproval: { _ in }
            )
        }
        let sawSecondTurnStart = await server.waitForRequest(method: "turn/start", count: 2)
        #expect(sawSecondTurnStart)
        let thinking = await waitFor { secondStatuses.contains("Codex is thinking...") }
        #expect(thinking)

        // Late events from the interrupted first turn must be ignored.
        server.sendNotification(
            method: "item/agentMessage/delta",
            params: ["turnId": "turn-1", "delta": "stale"]
        )
        server.sendNotification(
            method: "turn/completed",
            params: ["turn": ["id": "turn-1", "status": "failed"]]
        )
        try await Task.sleep(for: .milliseconds(100))
        #expect(!secondTask.isCancelled)
        #expect(secondDeltas.values.isEmpty)

        // The active turn's own events still complete it normally.
        server.sendNotification(
            method: "item/agentMessage/delta",
            params: ["turnId": "turn-2", "delta": "fresh"]
        )
        server.sendNotification(
            method: "turn/completed",
            params: ["turn": ["id": "turn-2", "status": "completed"]]
        )
        let reply = try await secondTask.value
        #expect(reply == "fresh")
        #expect(secondDeltas.values == ["fresh"])
    }

    @Test(.timeLimit(.minutes(1))) func receivedMessagesLargerThanTheOneMiBDefaultAreDelivered() async throws {
        let server = try StubCodexWebSocketServer()
        defer { server.stop() }
        let session = CodexAppServerSession(serviceProbe: { _ in true })
        let statuses = LockedLog()
        let task = Task { @MainActor in
            try await session.send(
                prompt: "large",
                serverURL: "ws://127.0.0.1:\(server.port)",
                workspacePath: "",
                personalityInstruction: "",
                onDelta: { _ in },
                onStatus: { statuses.append($0) },
                onApproval: { _ in }
            )
        }
        #expect(await server.waitForRequest(method: "turn/start", count: 1))
        #expect(await waitFor { statuses.contains("Codex is thinking...") })

        // One WebSocket message just above URLSessionWebSocketTask's 1 MiB
        // default. Before maximumMessageSize was raised, the receive failed
        // and the whole turn ended disconnected.
        let large = String(repeating: "a", count: 1_048_600)
        server.sendNotification(
            method: "item/agentMessage/delta",
            params: ["turnId": "turn-1", "delta": large]
        )
        server.sendNotification(
            method: "turn/completed",
            params: ["turn": ["id": "turn-1", "status": "completed"]]
        )
        let reply = try await task.value
        #expect(reply == large)
        #expect(reply.utf8.count == 1_048_600)
    }

    private func waitFor(
        timeoutMilliseconds: Int = 2000,
        _ condition: () -> Bool
    ) async -> Bool {
        for _ in 0..<(timeoutMilliseconds / 10) {
            if condition() { return true }
            try? await Task.sleep(for: .milliseconds(10))
        }
        return condition()
    }
}
#endif

#if canImport(Network)
/// Minimal loopback Codex app-server stand-in for session tests.
private nonisolated final class StubCodexWebSocketServer: @unchecked Sendable {
    private(set) var port: UInt16 = 0
    var holdFirstTurnStartResponse = false

    private let queue = DispatchQueue(label: "castor.stub-codex-server")
    private let lock = NSLock()
    private var listener: NWListener
    private var connection: NWConnection?
    private var messages: [(method: String, params: [String: Any])] = []
    private var turnCount = 0
    private var heldTurnStart: (id: Any, turnID: String)?
    private var stopped = false

    init() throws {
        let parameters = NWParameters.tcp
        let webSocketOptions = NWProtocolWebSocket.Options()
        webSocketOptions.autoReplyPing = true
        parameters.defaultProtocolStack.applicationProtocols.insert(webSocketOptions, at: 0)
        let listener = try NWListener(using: parameters, on: .any)
        self.listener = listener

        let ready = DispatchSemaphore(value: 0)
        let boundPort = LockedValue<UInt16>(0)
        listener.stateUpdateHandler = { state in
            if case .ready = state {
                boundPort.withValue { $0 = listener.port?.rawValue ?? 0 }
                ready.signal()
            }
        }
        listener.newConnectionHandler = { [weak self] connection in
            self?.accept(connection)
        }
        listener.start(queue: queue)
        guard ready.wait(timeout: .now() + 5) == .success else {
            listener.cancel()
            throw StubServerError.notReady
        }
        let bound = boundPort.value
        guard bound != 0 else {
            listener.cancel()
            throw StubServerError.notReady
        }
        port = bound
    }

    func stop() {
        lock.lock()
        stopped = true
        lock.unlock()
        listener.cancel()
        connection?.cancel()
    }

    func requestCount(method: String) -> Int {
        lock.lock()
        defer { lock.unlock() }
        return messages.filter { $0.method == method }.count
    }

    func lastRequestParams(method: String) -> [String: Any]? {
        lock.lock()
        defer { lock.unlock() }
        return messages.last { $0.method == method }?.params
    }

    func waitForRequest(method: String, count: Int) async -> Bool {
        for _ in 0..<300 {
            if requestCount(method: method) >= count { return true }
            try? await Task.sleep(for: .milliseconds(10))
        }
        return requestCount(method: method) >= count
    }

    func respondToHeldTurnStart(turnID: String) {
        lock.lock()
        let held = heldTurnStart
        heldTurnStart = nil
        lock.unlock()
        guard let held else { return }
        sendResponse(id: held.id, result: ["turn": ["id": turnID]])
        sendTurnStarted(turnID: turnID)
    }

    func sendNotification(method: String, params: [String: Any]) {
        lock.lock()
        let connection = self.connection
        lock.unlock()
        guard let connection else { return }
        send(["method": method, "params": params], on: connection)
    }

    private func accept(_ connection: NWConnection) {
        lock.lock()
        self.connection = connection
        lock.unlock()
        connection.start(queue: queue)
        receive(on: connection)
    }

    private func receive(on connection: NWConnection) {
        connection.receiveMessage { [weak self] data, _, _, error in
            guard let self else { return }
            if let data, !data.isEmpty {
                self.handle(data: data, on: connection)
            }
            if error == nil {
                self.receive(on: connection)
            }
        }
    }

    private func handle(data: Data, on connection: NWConnection) {
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let method = object["method"] as? String else { return }
        let params = object["params"] as? [String: Any] ?? [:]
        let id = object["id"]

        if let id {
            lock.lock()
            messages.append((method, params))
            lock.unlock()
            switch method {
            case "initialize":
                sendResponse(id: id, result: [:])
            case "config/read":
                sendResponse(id: id, result: ["config": ["model": "stub-model"]])
            case "model/list":
                sendResponse(id: id, result: ["data": []])
            case "thread/start":
                sendResponse(id: id, result: ["thread": ["id": "thread-1"]])
            case "turn/start":
                lock.lock()
                turnCount += 1
                let current = turnCount
                let shouldHold = holdFirstTurnStartResponse && current == 1
                let turnID = "turn-\(current)"
                if shouldHold {
                    heldTurnStart = (id, turnID)
                }
                lock.unlock()
                if shouldHold { return }
                sendResponse(id: id, result: ["turn": ["id": turnID]])
                sendTurnStarted(turnID: turnID)
            case "turn/interrupt":
                sendResponse(id: id, result: [:])
            default:
                sendResponse(id: id, result: [:])
            }
        }
    }

    private func sendTurnStarted(turnID: String) {
        sendNotification(
            method: "turn/started",
            params: ["threadId": "thread-1", "turn": ["id": turnID]]
        )
    }

    private func sendResponse(id: Any, result: [String: Any]) {
        lock.lock()
        let connection = self.connection
        lock.unlock()
        guard let connection else { return }
        send(["id": id, "result": result], on: connection)
    }

    private func send(_ object: [String: Any], on connection: NWConnection) {
        guard let data = try? JSONSerialization.data(withJSONObject: object) else { return }
        let metadata = NWProtocolWebSocket.Metadata(opcode: .text)
        let context = NWConnection.ContentContext(identifier: "text", metadata: [metadata])
        connection.send(
            content: data,
            contentContext: context,
            isComplete: true,
            completion: .contentProcessed { _ in }
        )
    }
}

private enum StubServerError: Error {
    case notReady
}

private nonisolated final class LockedLog: @unchecked Sendable {
    private let lock = NSLock()
    private var storage: [String] = []

    func append(_ value: String) {
        lock.lock()
        storage.append(value)
        lock.unlock()
    }

    var values: [String] {
        lock.lock()
        defer { lock.unlock() }
        return storage
    }

    var last: String? { values.last }

    func contains(_ value: String) -> Bool {
        values.contains(value)
    }
}
#endif


private nonisolated final class LockedValue<Value>: @unchecked Sendable {
    private let lock = NSLock()
    private var storage: Value

    init(_ value: Value) {
        storage = value
    }

    var value: Value {
        withValue { $0 }
    }

    @discardableResult
    func withValue<T>(_ body: (inout Value) -> T) -> T {
        lock.lock()
        defer { lock.unlock() }
        return body(&storage)
    }
}
