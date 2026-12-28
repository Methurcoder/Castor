import ArilsCore
import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif
import Observation

public nonisolated struct ClaudeCodeApprovalRequest: Identifiable, Equatable, Sendable {
    public let id = UUID()
    public let approvalID: String
    public let turnID: String
    public let toolName: String
    public let title: String
    public let detail: String

    public init(
        approvalID: String,
        turnID: String,
        toolName: String,
        title: String,
        detail: String
    ) {
        self.approvalID = approvalID
        self.turnID = turnID
        self.toolName = toolName
        self.title = title
        self.detail = detail
    }
}

public nonisolated enum ClaudeCodeBridgeError: LocalizedError, Equatable {
    case invalidBridgeURL
    case nonLoopbackBridge
    case malformedResponse
    case bridge(String)
    case disconnected(String)
    /// Nothing answers at the bridge address: the bridge is not running.
    case bridgeNotRunning

    public var errorDescription: String? {
        switch self {
        case .invalidBridgeURL:
            "Enter a valid Claude Code bridge HTTP URL."
        case .nonLoopbackBridge:
            "For safety, Castor only connects to the Claude Code bridge on this device."
        case .malformedResponse:
            "The Claude Code bridge returned an unreadable response."
        case .bridge(let message), .disconnected(let message):
            message
        case .bridgeNotRunning:
            LocalServiceProbe.displayLanguageIsJapanese()
                ? "Claude Code につながりませんでした。Claude Code bridge が起動していません。設定の「Castor から Claude Code bridge を起動」をオンにするか、bridge を起動してから、もう一度話しかけてください。"
                : "Could not reach Claude Code: the Claude Code bridge is not running. Turn on “Start the Claude Code Bridge with Castor” in Settings, or start the bridge, then talk again."
        }
    }

    /// The bridge address refused or could not be reached at all.
    static func isNotRunning(_ error: Error) -> Bool {
        guard let code = (error as? URLError)?.code else { return false }
        return code == .cannotConnectToHost || code == .cannotFindHost
    }

}

@MainActor
@Observable
public final class ClaudeCodeBridgeSession {
    public private(set) var pendingApproval: ClaudeCodeApprovalRequest?

    private var activeTurnID: String?
    private var activeBridgeURL: URL?
    private var sessionID: String?
    private var sessionConfigurationKey: String?
    private var responseBuffer = ""

    private var deltaHandler: ((String) -> Void)?
    private var statusHandler: ((String) -> Void)?
    private var approvalHandler: ((ClaudeCodeApprovalRequest?) -> Void)?
    private let urlSession: URLSession
    #if CASTOR_RUST_CORE
    private var rustBridge: ClaudeRustBridge?
    private var activeTurnUsesRust = false
    #endif

    public nonisolated static func isAllowedBridgeURL(_ value: String) -> Bool {
        guard let components = URLComponents(string: value),
              components.scheme == "http" || components.scheme == "https",
              components.user == nil,
              components.password == nil,
              components.query == nil,
              components.fragment == nil else {
            return false
        }
        let host = components.host?.lowercased()
        let isLoopback = host == "127.0.0.1" || host == "localhost" || host == "::1" || host == "[::1]"
        let path = components.path
        return isLoopback && (path.isEmpty || path == "/")
    }

    public func send(
        prompt: String,
        bridgeURL: String,
        workspacePath: String,
        personalityInstruction: String,
        onDelta: @escaping (String) -> Void,
        onStatus: @escaping (String) -> Void,
        onApproval: @escaping (ClaudeCodeApprovalRequest?) -> Void
    ) async throws -> String {
        try Task.checkCancellation()
        guard let baseURL = URL(string: bridgeURL),
              baseURL.scheme == "http" || baseURL.scheme == "https" else {
            throw ClaudeCodeBridgeError.invalidBridgeURL
        }
        guard Self.isAllowedBridgeURL(bridgeURL) else {
            throw ClaudeCodeBridgeError.nonLoopbackBridge
        }

        deltaHandler = onDelta
        statusHandler = onStatus
        approvalHandler = onApproval
        responseBuffer = ""
        pendingApproval = nil

        let trimmedWorkspace = workspacePath.trimmingCharacters(in: .whitespacesAndNewlines)
        let configurationKey = "\(baseURL.absoluteString)|\(trimmedWorkspace)|\(personalityInstruction)"
        if sessionConfigurationKey != configurationKey {
            sessionID = nil
            sessionConfigurationKey = configurationKey
        }

        let turnID = UUID().uuidString
        activeTurnID = turnID
        activeBridgeURL = baseURL
        #if CASTOR_RUST_CORE
        let useRust = ClaudeBridgeTransport.usesRust(url: baseURL, session: urlSession)
        activeTurnUsesRust = useRust
        let rustCancel: RustCancelHandle? = useRust ? RustCancelHandle() : nil
        #else
        let useRust = false
        #endif

        do {
            let result: String
            do {
                result = try await withTaskCancellationHandler {
                    defer {
                        if activeTurnID == turnID {
                            activeTurnID = nil
                            pendingApproval = nil
                            approvalHandler?(nil)
                        }
                    }
                    #if CASTOR_RUST_CORE
                    if useRust, let rustCancel {
                        return try await performRustTurn(
                            turnID: turnID,
                            prompt: prompt,
                            baseURL: baseURL,
                            workspacePath: trimmedWorkspace,
                            personalityInstruction: personalityInstruction,
                            cancel: rustCancel
                        )
                    }
                    #endif
                    return try await performTurn(
                        turnID: turnID,
                        prompt: prompt,
                        baseURL: baseURL,
                        workspacePath: trimmedWorkspace,
                        personalityInstruction: personalityInstruction
                    )
                } onCancel: {
                    #if CASTOR_RUST_CORE
                    rustCancel?.cancel()
                    #endif
                    Task { @MainActor [weak self] in
                        await self?.cancelTurn(turnID: turnID, baseURL: baseURL, useRust: useRust)
                    }
                }
            } catch {
                #if CASTOR_RUST_CORE
                rustCancel?.close()
                #endif
                throw error
            }
            #if CASTOR_RUST_CORE
            rustCancel?.close()
            #endif
            return result
        } catch {
            // A cancelled turn can end with a cleanly closed stream or a
            // transport error ("cancelled"); report it as cancellation so
            // callers do not show a failure when the user pressed Stop.
            if error is CancellationError || Task.isCancelled {
                throw CancellationError()
            }
            throw error
        }
    }

    public func resolveApproval(_ request: ClaudeCodeApprovalRequest, approved: Bool) async throws {
        guard pendingApproval?.id == request.id,
              let baseURL = activeBridgeURL else {
            return
        }
        #if CASTOR_RUST_CORE
        if activeTurnUsesRust, let bridge = rustBridge {
            let cancel = RustCancelHandle()
            defer { cancel.close() }
            #if DEBUG
            let failBefore = rustPhase5ShouldFail(.claudeBridge)
                || rustPhase5ShouldFailSend(.claudeBridge, stage: .beforeSending)
            let failAfter = !failBefore
                && rustPhase5ShouldFailSend(.claudeBridge, stage: .afterSending)
            #else
            let failBefore = false
            let failAfter = false
            #endif
            if failBefore {
                RustCoreActivity.recordFallback(.claudeBridge)
                try await resolveApprovalSwift(request, approved: approved, notifyRust: true)
                return
            }
            let outcome = await bridge.resolveApproval(
                approvalID: request.approvalID,
                turnID: request.turnID,
                approved: approved,
                cancel: cancel
            )
            switch outcome {
            case .failure(let failure):
                RustCoreActivity.recordFallback(.claudeBridge)
                if failure.sent {
                    throw URLError(.networkConnectionLost)
                }
                try await resolveApprovalSwift(request, approved: approved, notifyRust: true)
                return
            case .success(let result):
                if failAfter && result.sent {
                    RustCoreActivity.recordFallback(.claudeBridge)
                    throw URLError(.networkConnectionLost)
                }
                applyRustActions(result.actions, fallbackTurnID: request.turnID)
                switch result.outcome {
                case .noOp, .success:
                    return
                case .bridgeError(let message):
                    throw ClaudeCodeBridgeError.bridge(message)
                case .malformedResponse:
                    throw ClaudeCodeBridgeError.malformedResponse
                case .urlError(let code):
                    throw URLError(URLError.Code(rawValue: code))
                case .cancelled:
                    throw CancellationError()
                }
            }
        }
        #endif
        try await resolveApprovalSwift(request, approved: approved, notifyRust: false)
    }

    private func resolveApprovalSwift(
        _ request: ClaudeCodeApprovalRequest,
        approved: Bool,
        notifyRust: Bool
    ) async throws {
        guard let baseURL = activeBridgeURL else { return }
        let endpoint = baseURL.appending(path: "v1/approvals/\(request.approvalID)")
        var urlRequest = URLRequest(url: endpoint)
        urlRequest.httpMethod = "POST"
        urlRequest.setValue("application/json", forHTTPHeaderField: "Content-Type")
        urlRequest.httpBody = try JSONEncoder().encode(
            ApprovalResponse(turnID: request.turnID, approved: approved)
        )
        let (data, response) = try await urlSession.data(for: urlRequest)
        try Self.validateHTTPResponse(response, data: data)
        #if CASTOR_RUST_CORE
        if notifyRust {
            rustBridge?.noteResolved(approvalID: request.approvalID, turnID: request.turnID)
        }
        #endif
        pendingApproval = nil
        approvalHandler?(nil)
        statusHandler?(approved ? "Approved. Claude Code is continuing..." : "Declined. Claude Code is continuing...")
    }

    public func disconnect() {
        #if CASTOR_RUST_CORE
        let wasRust = activeTurnUsesRust
        rustBridge?.disconnect()
        activeTurnUsesRust = false
        #else
        let wasRust = false
        #endif
        guard let turnID = activeTurnID, let baseURL = activeBridgeURL else {
            sessionID = nil
            sessionConfigurationKey = nil
            return
        }
        activeTurnID = nil
        pendingApproval = nil
        approvalHandler?(nil)
        sessionID = nil
        sessionConfigurationKey = nil
        Task { @MainActor [weak self] in
            await self?.cancelTurn(turnID: turnID, baseURL: baseURL, useRust: wasRust)
        }
    }

    public static func approvalDetail(toolName: String, input: CodexJSONValue) -> String {
        let friendlyAction: String
        switch toolName {
        case "Bash":
            friendlyAction = "Claude Code wants to run a command."
        case "Edit", "Write", "NotebookEdit":
            friendlyAction = "Claude Code wants to change files."
        default:
            friendlyAction = "Claude Code wants to use \(toolName)."
        }
        return "\(friendlyAction)\n\nRequested input:\n\(input.formattedForDisplay)"
    }

    #if CASTOR_RUST_CORE
    private func applyRustActions(_ actions: [ClaudeRustAction], fallbackTurnID: String) {
        for action in actions {
            switch action {
            case .status(let text):
                statusHandler?(text)
            case .delta(let text):
                responseBuffer = text
                deltaHandler?(text)
            case .approval(let approvalID, let turnID, let toolName, let title, let detail):
                let approval = ClaudeCodeApprovalRequest(
                    approvalID: approvalID,
                    turnID: turnID.isEmpty ? fallbackTurnID : turnID,
                    toolName: toolName,
                    title: title,
                    detail: detail
                )
                pendingApproval = approval
                approvalHandler?(approval)
            case .clearPendingAndNotify:
                pendingApproval = nil
                approvalHandler?(nil)
            }
        }
    }

    private func rustBridgeInstance() -> ClaudeRustBridge {
        if let existing = rustBridge { return existing }
        let bridge = ClaudeRustBridge()
        rustBridge = bridge
        return bridge
    }

    private func performRustTurn(
        turnID: String,
        prompt: String,
        baseURL: URL,
        workspacePath: String,
        personalityInstruction: String,
        cancel: RustCancelHandle
    ) async throws -> String {
        #if DEBUG
        let failBefore = rustPhase5ShouldFail(.claudeBridge)
            || rustPhase5ShouldFailSend(.claudeBridge, stage: .beforeSending)
        let failAfter = !failBefore
            && rustPhase5ShouldFailSend(.claudeBridge, stage: .afterSending)
        #else
        let failBefore = false
        let failAfter = false
        #endif
        if failBefore {
            RustCoreActivity.recordFallback(.claudeBridge)
            activeTurnUsesRust = false
            return try await performTurn(
                turnID: turnID, prompt: prompt, baseURL: baseURL,
                workspacePath: workspacePath, personalityInstruction: personalityInstruction)
        }
        guard let components = URLComponents(url: baseURL, resolvingAgainstBaseURL: false),
              let rawHost = components.host?.lowercased() else {
            throw ClaudeCodeBridgeError.invalidBridgeURL
        }
        let host = rawHost == "[::1]" ? "::1" : rawHost
        let port = UInt16(components.port ?? 80)
        let bridge = rustBridgeInstance()
        let opened = await bridge.openTurn(
            host: host, port: port, baseURL: baseURL.absoluteString,
            turnID: turnID, prompt: prompt, workspace: workspacePath,
            personality: personalityInstruction, cancel: cancel
        )
        let open: ClaudeRustOpenResult
        switch opened {
        case .failure(let failure):
            RustCoreActivity.recordFallback(.claudeBridge)
            if failure.sent {
                throw URLError(.networkConnectionLost)
            }
            activeTurnUsesRust = false
            return try await performTurn(
                turnID: turnID, prompt: prompt, baseURL: baseURL,
                workspacePath: workspacePath, personalityInstruction: personalityInstruction)
        case .success(let value):
            open = value
        }
        applyRustActions(open.actions, fallbackTurnID: turnID)
        if failAfter && open.sent {
            RustCoreActivity.recordFallback(.claudeBridge)
            throw URLError(.networkConnectionLost)
        }
        switch open.outcome {
        case .streamReady:
            break
        case .bridgeNotRunning:
            throw ClaudeCodeBridgeError.bridgeNotRunning
        case .bridgeError(let message):
            throw ClaudeCodeBridgeError.bridge(message)
        case .malformedResponse:
            throw ClaudeCodeBridgeError.malformedResponse
        case .urlError(let code):
            throw URLError(URLError.Code(rawValue: code))
        case .disconnected(let message):
            throw ClaudeCodeBridgeError.disconnected(message)
        case .cancelled:
            throw CancellationError()
        }
        while true {
            let next = await bridge.nextAction(generation: open.generation, cancel: cancel)
            switch next {
            case .failure:
                RustCoreActivity.recordFallback(.claudeBridge)
                throw URLError(.networkConnectionLost)
            case .success(let value):
                applyRustActions(value.actions, fallbackTurnID: turnID)
                switch value.outcome {
                case .action:
                    continue
                case .completed(let text):
                    responseBuffer = text
                    return text
                case .disconnected(let message):
                    throw ClaudeCodeBridgeError.disconnected(message)
                case .bridgeError(let message):
                    throw ClaudeCodeBridgeError.bridge(message)
                case .malformedResponse:
                    throw ClaudeCodeBridgeError.malformedResponse
                case .urlError(let code):
                    throw URLError(URLError.Code(rawValue: code))
                case .cancelled:
                    throw CancellationError()
                }
            }
        }
    }
    #endif

    private func performTurn(
        turnID: String,
        prompt: String,
        baseURL: URL,
        workspacePath: String,
        personalityInstruction: String
    ) async throws -> String {
        #if CASTOR_RUST_CORE
        activeTurnUsesRust = false
        #endif
        var request = URLRequest(url: baseURL.appending(path: "v1/turn"))
        request.httpMethod = "POST"
        request.timeoutInterval = 24 * 60 * 60
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try JSONEncoder().encode(
            TurnRequest(
                turnID: turnID,
                prompt: prompt,
                workspacePath: workspacePath,
                personalityInstruction: personalityInstruction,
                sessionID: sessionID
            )
        )

        statusHandler?("Connecting to Claude Code bridge...")
        try await Self.checkBridgeIsRunning(baseURL, session: urlSession)
        let lines: AsyncThrowingStream<String, Error>
        let response: URLResponse
        do {
            (lines, response) = try await HTTPLineStream.lines(for: request, session: urlSession)
        } catch where ClaudeCodeBridgeError.isNotRunning(error) {
            throw ClaudeCodeBridgeError.bridgeNotRunning
        }
        guard let httpResponse = response as? HTTPURLResponse else {
            throw ClaudeCodeBridgeError.malformedResponse
        }
        guard (200..<300).contains(httpResponse.statusCode) else {
            var body = ""
            for try await line in lines {
                body += line
            }
            let message = Self.bridgeErrorMessage(from: Data(body.utf8))
                ?? "Claude Code bridge returned HTTP \(httpResponse.statusCode)."
            throw ClaudeCodeBridgeError.bridge(message)
        }

        var receivedResult = false
        for try await line in lines {
            try Task.checkCancellation()
            guard !line.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                  let data = line.data(using: .utf8),
                  let event = try? JSONDecoder().decode(BridgeEvent.self, from: data) else {
                continue
            }
            switch event.type {
            case "status":
                if let message = event.message {
                    statusHandler?(message)
                }
            case "session":
                if let newSessionID = event.sessionID, !newSessionID.isEmpty {
                    sessionID = newSessionID
                }
            case "delta":
                if let text = event.text {
                    responseBuffer += text
                    deltaHandler?(responseBuffer)
                }
            case "approval":
                guard let approvalID = event.approvalID,
                      let toolName = event.toolName,
                      let input = event.input else {
                    throw ClaudeCodeBridgeError.malformedResponse
                }
                let approval = ClaudeCodeApprovalRequest(
                    approvalID: approvalID,
                    turnID: turnID,
                    toolName: toolName,
                    title: Self.approvalTitle(for: toolName),
                    detail: Self.approvalDetail(toolName: toolName, input: input)
                )
                pendingApproval = approval
                approvalHandler?(approval)
                statusHandler?("Waiting for your approval...")
            case "result":
                receivedResult = true
                let finalText = event.text ?? ""
                if !finalText.isEmpty {
                    responseBuffer = finalText
                    deltaHandler?(finalText)
                }
            case "error":
                throw ClaudeCodeBridgeError.bridge(event.message ?? "Claude Code could not complete the request.")
            default:
                continue
            }
        }

        // A cancelled turn's stream may finish normally (the bridge closes the
        // response on cancel) without a result event. That is cancellation,
        // not a dropped connection.
        try Task.checkCancellation()
        guard receivedResult else {
            throw ClaudeCodeBridgeError.disconnected("The Claude Code bridge connection closed before the turn completed.")
        }
        return responseBuffer
    }

    private func cancelTurn(turnID: String, baseURL: URL, useRust: Bool) async {
        var request = URLRequest(url: baseURL.appending(path: "v1/turn/\(turnID)/cancel"))
        request.httpMethod = "POST"
        request.httpBody = Data("{}".utf8)
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        #if CASTOR_RUST_CORE
        if useRust, ClaudeBridgeTransport.eligible(url: baseURL, session: urlSession) {
            LocalTransport.fireAndForget(request: request, session: .shared)
            return
        }
        #endif
        _ = try? await urlSession.data(for: request)
    }

    private static func approvalTitle(for toolName: String) -> String {
        switch toolName {
        case "Bash":
            "Allow this command?"
        case "Edit", "Write", "NotebookEdit":
            "Allow file changes?"
        default:
            "Allow \(toolName)?"
        }
    }

    /// Asks the bridge's /health with a short timeout before a turn, so a
    /// stopped bridge is reported in seconds on Windows too.
    static func checkBridgeIsRunning(_ baseURL: URL, session: URLSession = .shared) async throws {
        guard await LocalServiceProbe.isRunning(baseURL.appending(path: "health"), session: session) else {
            throw ClaudeCodeBridgeError.bridgeNotRunning
        }
    }

    private static func validateHTTPResponse(_ response: URLResponse, data: Data) throws {
        guard let httpResponse = response as? HTTPURLResponse else {
            throw ClaudeCodeBridgeError.malformedResponse
        }
        guard (200..<300).contains(httpResponse.statusCode) else {
            throw ClaudeCodeBridgeError.bridge(
                bridgeErrorMessage(from: data) ?? "Claude Code bridge returned HTTP \(httpResponse.statusCode)."
            )
        }
    }

    private static func bridgeErrorMessage(from data: Data) -> String? {
        (try? JSONDecoder().decode(BridgeErrorResponse.self, from: data))?.error
    }

    public init() {
        urlSession = .shared
    }

    init(session: URLSession) {
        urlSession = session
    }
}

private struct TurnRequest: Encodable {
    let turnID: String
    let prompt: String
    let workspacePath: String
    let personalityInstruction: String
    let sessionID: String?

    enum CodingKeys: String, CodingKey {
        case turnID = "turn_id"
        case prompt
        case workspacePath = "workspace_path"
        case personalityInstruction = "personality_instruction"
        case sessionID = "session_id"
    }
}

private struct ApprovalResponse: Encodable {
    let turnID: String
    let approved: Bool

    enum CodingKeys: String, CodingKey {
        case turnID = "turn_id"
        case approved
    }
}

private struct BridgeEvent: Decodable {
    let type: String
    let message: String?
    let text: String?
    let sessionID: String?
    let approvalID: String?
    let toolName: String?
    let input: CodexJSONValue?

    enum CodingKeys: String, CodingKey {
        case type
        case message
        case text
        case sessionID = "session_id"
        case approvalID = "approval_id"
        case toolName = "tool_name"
        case input
    }
}

private struct BridgeErrorResponse: Decodable {
    let error: String
}
