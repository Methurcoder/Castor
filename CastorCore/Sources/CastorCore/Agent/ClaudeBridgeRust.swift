import ArilsCore
import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif
#if CASTOR_RUST_CORE
import CCastorCore

/// Transport eligibility and blocking helpers for the Rust Claude bridge
/// state machine (phase 5, module C-3). Only plain loopback `http` with the
/// shared URLSession is handed to Rust; `https` and custom URLSessions
/// (including fake test sessions) stay in Swift without counting a fallback.
nonisolated enum ClaudeBridgeTransport {
    static func eligible(url: URL, session: URLSession) -> Bool {
        guard session === URLSession.shared,
              let components = URLComponents(url: url, resolvingAgainstBaseURL: false),
              let scheme = components.scheme?.lowercased(), scheme == "http",
              components.user == nil, components.password == nil,
              components.query == nil, components.fragment == nil,
              let host = components.host?.lowercased(),
              ["127.0.0.1", "localhost", "::1", "[::1]"].contains(host),
              components.port == nil || (1...65535).contains(components.port ?? 0)
        else { return false }
        let path = components.percentEncodedPath
        return path.isEmpty || path == "/"
    }

    static func usesRust(url: URL, session: URLSession) -> Bool {
        guard CoreBackend.automatic.runsRust(.claudeBridge) else { return false }
        return eligible(url: url, session: session)
    }
}

nonisolated struct ClaudeRustFailure: Error, Sendable {
    let sent: Bool
    let status: Int32
}

nonisolated enum ClaudeRustAction: Sendable {
    case status(String)
    case delta(String)
    case approval(approvalID: String, turnID: String, toolName: String, title: String, detail: String)
    case clearPendingAndNotify
}

nonisolated enum ClaudeRustOpenOutcome: Sendable {
    case streamReady
    case bridgeNotRunning
    case bridgeError(String)
    case malformedResponse
    case urlError(Int)
    case disconnected(String)
    case cancelled
}

nonisolated struct ClaudeRustOpenResult: Sendable {
    let actions: [ClaudeRustAction]
    let outcome: ClaudeRustOpenOutcome
    let generation: UInt64
    let sent: Bool
}

nonisolated enum ClaudeRustNextOutcome: Sendable {
    case action
    case completed(String)
    case disconnected(String)
    case bridgeError(String)
    case malformedResponse
    case urlError(Int)
    case cancelled
}

nonisolated struct ClaudeRustNextResult: Sendable {
    let actions: [ClaudeRustAction]
    let outcome: ClaudeRustNextOutcome
}

nonisolated enum ClaudeRustApprovalOutcome: Sendable {
    case noOp
    case success
    case bridgeError(String)
    case malformedResponse
    case urlError(Int)
    case cancelled
}

nonisolated struct ClaudeRustApprovalResult: Sendable {
    let actions: [ClaudeRustAction]
    let outcome: ClaudeRustApprovalOutcome
    let sent: Bool
}

/// Reads the little-endian action/outcome blobs produced by
/// `castor_conversation_claude_*`.
private nonisolated struct ClaudeBlobReader {
    let bytes: [UInt8]
    var offset = 0

    init(data: Data, magic: String, version: UInt32 = 1) throws {
        let all = [UInt8](data)
        guard all.count >= 8,
              String(decoding: all[0..<4], as: UTF8.self) == magic,
              ClaudeBlobReader.u32(all, 4) == version else {
            throw ClaudeBlobError.invalid
        }
        bytes = all
        offset = 8
    }

    static func u32(_ bytes: [UInt8], _ offset: Int) -> UInt32? {
        guard offset >= 0, offset + 4 <= bytes.count else { return nil }
        return UInt32(bytes[offset]) | (UInt32(bytes[offset + 1]) << 8)
            | (UInt32(bytes[offset + 2]) << 16) | (UInt32(bytes[offset + 3]) << 24)
    }

    mutating func u8() throws -> UInt8 {
        guard offset + 1 <= bytes.count else { throw ClaudeBlobError.invalid }
        let value = bytes[offset]
        offset += 1
        return value
    }

    mutating func u32() throws -> UInt32 {
        guard let value = ClaudeBlobReader.u32(bytes, offset) else { throw ClaudeBlobError.invalid }
        offset += 4
        return value
    }

    mutating func u64() throws -> UInt64 {
        guard offset + 8 <= bytes.count else { throw ClaudeBlobError.invalid }
        var value: UInt64 = 0
        for index in 0..<8 {
            value |= UInt64(bytes[offset + index]) << UInt64(index * 8)
        }
        offset += 8
        return value
    }

    mutating func i64() throws -> Int64 {
        Int64(bitPattern: try u64())
    }

    mutating func text() throws -> String {
        let length = Int(try u32())
        guard length >= 0, offset + length <= bytes.count else { throw ClaudeBlobError.invalid }
        let text = String(decoding: bytes[offset..<offset + length], as: UTF8.self)
        offset += length
        return text
    }

    mutating func actions() throws -> [ClaudeRustAction] {
        let count = Int(try u32())
        guard count <= bytes.count else { throw ClaudeBlobError.invalid }
        var actions: [ClaudeRustAction] = []
        actions.reserveCapacity(count)
        for _ in 0..<count {
            switch try u8() {
            case 0: actions.append(.status(try text()))
            case 1: actions.append(.delta(try text()))
            case 2:
                let approvalID = try text()
                let turnID = try text()
                let toolName = try text()
                let title = try text()
                let detail = try text()
                actions.append(.approval(approvalID: approvalID, turnID: turnID,
                                         toolName: toolName, title: title, detail: detail))
            case 3: actions.append(.clearPendingAndNotify)
            default: throw ClaudeBlobError.invalid
            }
        }
        return actions
    }

    mutating func finish() throws {
        guard offset == bytes.count else { throw ClaudeBlobError.invalid }
    }
}

private nonisolated enum ClaudeBlobError: Error {
    case invalid
}

/// Owns the Rust Claude bridge session handle. Blocking calls run on a
/// dedicated Thread and resume a continuation; Swift concurrency threads and
/// the main actor never block on the network.
nonisolated final class ClaudeRustBridge: @unchecked Sendable {
    private let handle: OpaquePointer

    init() {
        handle = castor_conversation_claude_create()
    }

    deinit {
        castor_conversation_claude_free(handle)
    }

    private static func blocking<T: Sendable>(_ body: @escaping @Sendable () -> T) async -> T {
        await withCheckedContinuation { continuation in
            let thread = Thread { continuation.resume(returning: body()) }
            thread.start()
        }
    }

    private static func withStringBytes<T>(_ string: String, _ body: (UnsafePointer<UInt8>?, Int) -> T) -> T {
        let bytes = Array(string.utf8)
        return bytes.withUnsafeBufferPointer { buffer in
            body(buffer.baseAddress, buffer.count)
        }
    }

    func openTurn(
        host: String,
        port: UInt16,
        baseURL: String,
        turnID: String,
        prompt: String,
        workspace: String,
        personality: String,
        cancel: RustCancelHandle
    ) async -> Result<ClaudeRustOpenResult, ClaudeRustFailure> {
        let handle = self.handle
        return await Self.blocking {
            guard let cancelPointer = cancel.rawPointer else {
                return .failure(ClaudeRustFailure(sent: false, status: 3))
            }
            var sent: UInt8 = 0
            var blob: UnsafeMutablePointer<UInt8>?
            var length = 0
            let status: Int32 = Self.withStringBytes(host) { hostPtr, hostLen in
                Self.withStringBytes(baseURL) { baseURLPtr, baseURLLen in
                    Self.withStringBytes(turnID) { turnIDPtr, turnIDLen in
                        Self.withStringBytes(prompt) { promptPtr, promptLen in
                            Self.withStringBytes(workspace) { workspacePtr, workspaceLen in
                                Self.withStringBytes(personality) { personalityPtr, personalityLen in
                                    castor_conversation_claude_turn_open(
                                        handle, cancelPointer,
                                        hostPtr, hostLen, port,
                                        baseURLPtr, baseURLLen,
                                        turnIDPtr, turnIDLen,
                                        promptPtr, promptLen,
                                        workspacePtr, workspaceLen,
                                        personalityPtr, personalityLen,
                                        &sent, &blob, &length
                                    )
                                }
                            }
                        }
                    }
                }
            }
            let sentFlag = sent != 0
            guard status == 0, let blob else {
                return .failure(ClaudeRustFailure(sent: sentFlag, status: status))
            }
            defer { castor_conversation_result_free(blob, length) }
            let data = Data(bytes: blob, count: length)
            do {
                var reader = try ClaudeBlobReader(data: data, magic: "CLTO")
                let outcomeCode = try reader.u32()
                let generation = try reader.u64()
                let outcome: ClaudeRustOpenOutcome
                switch outcomeCode {
                case 0: outcome = .streamReady
                case 1: outcome = .bridgeNotRunning
                case 2: outcome = .bridgeError(try reader.text())
                case 3: outcome = .malformedResponse
                case 4: outcome = .urlError(Int(try reader.i64()))
                case 5: outcome = .disconnected(try reader.text())
                case 6: outcome = .cancelled
                default: throw ClaudeBlobError.invalid
                }
                let actions = try reader.actions()
                try reader.finish()
                RustCoreActivity.recordRust(.claudeBridge)
                return .success(ClaudeRustOpenResult(
                    actions: actions, outcome: outcome, generation: generation, sent: sentFlag))
            } catch {
                return .failure(ClaudeRustFailure(sent: sentFlag, status: 3))
            }
        }
    }

    func nextAction(
        generation: UInt64,
        cancel: RustCancelHandle
    ) async -> Result<ClaudeRustNextResult, ClaudeRustFailure> {
        let handle = self.handle
        return await Self.blocking {
            guard let cancelPointer = cancel.rawPointer else {
                return .failure(ClaudeRustFailure(sent: false, status: 3))
            }
            var blob: UnsafeMutablePointer<UInt8>?
            var length = 0
            let status = castor_conversation_claude_turn_next(
                handle, generation, cancelPointer, &blob, &length)
            guard status == 0, let blob else {
                return .failure(ClaudeRustFailure(sent: true, status: status))
            }
            defer { castor_conversation_result_free(blob, length) }
            do {
                let data = Data(bytes: blob, count: length)
                var reader = try ClaudeBlobReader(data: data, magic: "CLNX")
                let outcomeCode = try reader.u32()
                let outcome: ClaudeRustNextOutcome
                switch outcomeCode {
                case 0: outcome = .action
                case 1: outcome = .completed(try reader.text())
                case 2: outcome = .disconnected(try reader.text())
                case 3: outcome = .bridgeError(try reader.text())
                case 4: outcome = .malformedResponse
                case 5: outcome = .urlError(Int(try reader.i64()))
                case 6: outcome = .cancelled
                default: throw ClaudeBlobError.invalid
                }
                let actions = try reader.actions()
                try reader.finish()
                RustCoreActivity.recordRust(.claudeBridge)
                return .success(ClaudeRustNextResult(actions: actions, outcome: outcome))
            } catch {
                return .failure(ClaudeRustFailure(sent: true, status: 3))
            }
        }
    }

    func resolveApproval(
        approvalID: String,
        turnID: String,
        approved: Bool,
        cancel: RustCancelHandle
    ) async -> Result<ClaudeRustApprovalResult, ClaudeRustFailure> {
        let handle = self.handle
        return await Self.blocking {
            guard let cancelPointer = cancel.rawPointer else {
                return .failure(ClaudeRustFailure(sent: false, status: 3))
            }
            var sent: UInt8 = 0
            var blob: UnsafeMutablePointer<UInt8>?
            var length = 0
            let status: Int32 = Self.withStringBytes(approvalID) { idPtr, idLen in
                Self.withStringBytes(turnID) { turnPtr, turnLen in
                    castor_conversation_claude_resolve_approval(
                        handle, cancelPointer,
                        idPtr, idLen, turnPtr, turnLen,
                        approved ? 1 : 0, &sent, &blob, &length)
                }
            }
            let sentFlag = sent != 0
            guard status == 0, let blob else {
                return .failure(ClaudeRustFailure(sent: sentFlag, status: status))
            }
            defer { castor_conversation_result_free(blob, length) }
            do {
                let data = Data(bytes: blob, count: length)
                var reader = try ClaudeBlobReader(data: data, magic: "CLAP")
                let outcomeCode = try reader.u32()
                let outcome: ClaudeRustApprovalOutcome
                switch outcomeCode {
                case 0: outcome = .noOp
                case 1: outcome = .success
                case 2: outcome = .bridgeError(try reader.text())
                case 3: outcome = .malformedResponse
                case 4: outcome = .urlError(Int(try reader.i64()))
                case 5: outcome = .cancelled
                default: throw ClaudeBlobError.invalid
                }
                let actions = try reader.actions()
                try reader.finish()
                RustCoreActivity.recordRust(.claudeBridge)
                return .success(ClaudeRustApprovalResult(
                    actions: actions, outcome: outcome, sent: sentFlag))
            } catch {
                return .failure(ClaudeRustFailure(sent: sentFlag, status: 3))
            }
        }
    }

    func noteResolved(approvalID: String, turnID: String) {
        _ = Self.withStringBytes(approvalID) { idPtr, idLen in
            Self.withStringBytes(turnID) { turnPtr, turnLen in
                castor_conversation_claude_note_resolved(handle, idPtr, idLen, turnPtr, turnLen)
            }
        }
    }

    func disconnect() {
        var cleared: UInt8 = 0
        _ = castor_conversation_claude_disconnect(handle, &cleared)
    }
}

/// `URLError.Code(rawValue:)` is failable in the Windows and Linux Foundation
/// and not on Apple platforms; this compiles as both.
nonisolated func bridgeURLError(_ code: Int) -> URLError {
    let known: URLError.Code? = URLError.Code(rawValue: code)
    return URLError(known ?? .unknown)
}
#endif
