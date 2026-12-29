import ArilsCore
import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif
#if CASTOR_RUST_CORE
import CCastorCore

/// Transport eligibility for the Rust Codex app-server state machine
/// (phase 5, module C-4). Only plain `ws` loopback URLs are handed to Rust;
/// `wss` and unusual shapes stay in Swift URLSession without counting a
/// fallback. Custom service probes (test seams) also keep the Swift path.
#if DEBUG
/// Debug-only hook used by the delayed-approval regression test.
nonisolated enum CodexRustTestSettings {
    static func setWriteTimeout(milliseconds: UInt32) {
        _ = castor_conversation_codex_set_write_timeout_ms(milliseconds)
    }
}
#endif

nonisolated enum CodexBridgeTransport {
    static func eligible(url: URL) -> Bool {
        guard let components = URLComponents(url: url, resolvingAgainstBaseURL: false),
              let scheme = components.scheme?.lowercased(), scheme == "ws",
              components.user == nil, components.password == nil,
              components.fragment == nil,
              let host = components.host?.lowercased(),
              ["127.0.0.1", "localhost", "::1", "[::1]"].contains(host),
              components.port == nil || (1...65535).contains(components.port ?? 0)
        else { return false }
        return requestPath(url: url) != nil
    }

    static func requestPath(url: URL) -> String? {
        guard let components = URLComponents(url: url, resolvingAgainstBaseURL: false) else { return nil }
        var path = components.percentEncodedPath
        if path.isEmpty { path = "/" }
        guard path.hasPrefix("/"), path.utf8.allSatisfy({ $0 >= 0x21 && $0 <= 0x7E }) else { return nil }
        if let query = components.percentEncodedQuery, !query.isEmpty {
            guard query.utf8.allSatisfy({ $0 >= 0x21 && $0 <= 0x7E }) else { return nil }
            path += "?" + query
        }
        return path
    }

    static func usesRust(url: URL, serviceProbeIsDefault: Bool) -> Bool {
        guard CoreBackend.automatic.runsRust(.codexServer), serviceProbeIsDefault else { return false }
        return eligible(url: url)
    }
}

nonisolated struct CodexRustFailure: Error, Sendable {
    let sent: Bool
    let status: Int32
}

nonisolated enum CodexRustAction: Sendable {
    case status(String)
    case delta(String)
    case approval(
        requestID: CodexJSONValue,
        kind: CodexApprovalRequest.Kind,
        title: String,
        detail: String,
        requestedPermissions: CodexJSONValue?
    )
    case clearPendingAndNotify
    /// kind 0: completed with message as final text; 1: turnFailed(message).
    case turnFinished(kind: UInt8, message: String)
}

nonisolated enum CodexRustConnectOutcome: Sendable {
    case ready
    case alreadyConnected
    case serverNotRunning
    case server(String)
    case malformedResponse
    case cancelled
}

nonisolated struct CodexRustConnectResult: Sendable {
    let actions: [CodexRustAction]
    let outcome: CodexRustConnectOutcome
    let generation: UInt64
    let sent: Bool
}

nonisolated enum CodexRustSendOutcome: Sendable {
    case sent
    case notConnected
    case disconnected(String)
}

nonisolated struct CodexRustSendResult: Sendable {
    let outcome: CodexRustSendOutcome
    let sent: Bool
}

nonisolated enum CodexRustReadOutcome: Sendable {
    case actions([CodexRustAction])
    case response(Data)
    case closed(armed: Bool, reason: String)
    case cancelled
    case stale
}

nonisolated enum CodexRustResolveOutcome: Sendable {
    case noOp
    case success
    case notConnected
    case disconnected(String)
    case cancelled
}

nonisolated struct CodexRustResolveResult: Sendable {
    let actions: [CodexRustAction]
    let outcome: CodexRustResolveOutcome
    let sent: Bool
}

/// Reads the little-endian blobs produced by `castor_conversation_codex_*`.
private nonisolated struct CodexBlobReader {
    let bytes: [UInt8]
    var offset = 0

    init(data: Data, magic: String, version: UInt32 = 1) throws {
        let all = [UInt8](data)
        guard all.count >= 8,
              String(decoding: all[0..<4], as: UTF8.self) == magic,
              CodexBlobReader.u32(all, 4) == version else {
            throw CodexBlobError.invalid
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
        guard offset + 1 <= bytes.count else { throw CodexBlobError.invalid }
        let value = bytes[offset]
        offset += 1
        return value
    }

    mutating func u32() throws -> UInt32 {
        guard let value = CodexBlobReader.u32(bytes, offset) else { throw CodexBlobError.invalid }
        offset += 4
        return value
    }

    mutating func u64() throws -> UInt64 {
        guard offset + 8 <= bytes.count else { throw CodexBlobError.invalid }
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
        guard length >= 0, offset + length <= bytes.count else { throw CodexBlobError.invalid }
        let text = String(decoding: bytes[offset..<offset + length], as: UTF8.self)
        offset += length
        return text
    }

    mutating func raw() throws -> Data {
        let length = Int(try u32())
        guard length >= 0, offset + length <= bytes.count else { throw CodexBlobError.invalid }
        let data = Data(bytes[offset..<offset + length])
        offset += length
        return data
    }

    static func jsonValue(_ text: String) throws -> CodexJSONValue {
        do {
            return try JSONDecoder().decode(CodexJSONValue.self, from: Data(text.utf8))
        } catch {
            throw CodexBlobError.invalid
        }
    }

    mutating func actions() throws -> [CodexRustAction] {
        let count = Int(try u32())
        guard count <= bytes.count else { throw CodexBlobError.invalid }
        var actions: [CodexRustAction] = []
        actions.reserveCapacity(count)
        for _ in 0..<count {
            switch try u8() {
            case 0:
                actions.append(.status(try text()))
            case 1:
                actions.append(.delta(try text()))
            case 2:
                let idJSON = try text()
                let kindCode = try u8()
                let title = try text()
                let detail = try text()
                let hasPermissions = try u8()
                let permissionsJSON = hasPermissions != 0 ? try text() : nil
                let kind: CodexApprovalRequest.Kind
                switch kindCode {
                case 0: kind = .command
                case 1: kind = .fileChange
                case 2: kind = .permissions
                default: throw CodexBlobError.invalid
                }
                actions.append(.approval(
                    requestID: try CodexBlobReader.jsonValue(idJSON),
                    kind: kind,
                    title: title,
                    detail: detail,
                    requestedPermissions: try permissionsJSON.map(CodexBlobReader.jsonValue)
                ))
            case 3:
                actions.append(.clearPendingAndNotify)
            case 4:
                let kind = try u8()
                let message = try text()
                actions.append(.turnFinished(kind: kind, message: message))
            default:
                throw CodexBlobError.invalid
            }
        }
        return actions
    }

    mutating func finish() throws {
        guard offset == bytes.count else { throw CodexBlobError.invalid }
    }
}

private nonisolated enum CodexBlobError: Error {
    case invalid
}

/// Owns the Rust Codex app-server handle and its WebSocket connection.
/// Blocking network calls run on dedicated Threads; result callbacks resume
/// Swift continuations.
nonisolated final class CodexRustBridge: @unchecked Sendable {
    private let handle: OpaquePointer

    init() {
        handle = castor_conversation_codex_create()
    }

    deinit {
        castor_conversation_codex_free(handle)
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

    func cancel() {
        castor_conversation_codex_cancel(handle)
    }

    func close() -> Bool {
        var armed: UInt8 = 0
        _ = castor_conversation_codex_close(handle, &armed)
        return armed != 0
    }

    func connect(
        host: String,
        port: UInt16,
        path: String,
        key: String
    ) async -> Result<CodexRustConnectResult, CodexRustFailure> {
        let handle = self.handle
        return await Self.blocking {
            var sent: UInt8 = 0
            var blob: UnsafeMutablePointer<UInt8>?
            var length = 0
            let status: Int32 = Self.withStringBytes(host) { hostPtr, hostLen in
                Self.withStringBytes(path) { pathPtr, pathLen in
                    Self.withStringBytes(key) { keyPtr, keyLen in
                        castor_conversation_codex_connect(
                            handle, hostPtr, hostLen, port, pathPtr, pathLen,
                            keyPtr, keyLen, &sent, &blob, &length)
                    }
                }
            }
            let sentFlag = sent != 0
            guard status == 0, let blob else {
                return .failure(CodexRustFailure(sent: sentFlag, status: status))
            }
            defer { castor_conversation_result_free(blob, length) }
            do {
                let data = Data(bytes: blob, count: length)
                var reader = try CodexBlobReader(data: data, magic: "CDXC")
                let outcomeCode = try reader.u32()
                let generation = try reader.u64()
                let outcome: CodexRustConnectOutcome
                switch outcomeCode {
                case 0: outcome = .ready
                case 1: outcome = .alreadyConnected
                case 2: outcome = .serverNotRunning
                case 3: outcome = .server(try reader.text())
                case 4: outcome = .malformedResponse
                case 5: outcome = .cancelled
                default: throw CodexBlobError.invalid
                }
                let actions = try reader.actions()
                try reader.finish()
                RustCoreActivity.recordRust(.codexServer)
                return .success(CodexRustConnectResult(
                    actions: actions, outcome: outcome, generation: generation, sent: sentFlag))
            } catch {
                return .failure(CodexRustFailure(sent: sentFlag, status: 3))
            }
        }
    }

    func nextRequestID() -> Int64? {
        let value = castor_conversation_codex_next_request_id(handle)
        return value > 0 ? value : nil
    }

    func sendRequest(
        id: Int64,
        method: String,
        paramsJSON: Data
    ) async -> Result<CodexRustSendResult, CodexRustFailure> {
        let handle = self.handle
        return await Self.blocking {
            var sent: UInt8 = 0
            var blob: UnsafeMutablePointer<UInt8>?
            var length = 0
            let status: Int32 = Self.withStringBytes(method) { methodPtr, methodLen in
                paramsJSON.withUnsafeBytes { raw in
                    castor_conversation_codex_send_request(
                        handle, id, methodPtr, methodLen,
                        raw.bindMemory(to: UInt8.self).baseAddress, raw.count,
                        &sent, &blob, &length)
                }
            }
            let sentFlag = sent != 0
            guard status == 0, let blob else {
                return .failure(CodexRustFailure(sent: sentFlag, status: status))
            }
            defer { castor_conversation_result_free(blob, length) }
            do {
                let data = Data(bytes: blob, count: length)
                var reader = try CodexBlobReader(data: data, magic: "CDXS")
                let outcomeCode = try reader.u32()
                let outcome: CodexRustSendOutcome
                switch outcomeCode {
                case 0: outcome = .sent
                case 1: outcome = .notConnected
                case 2: outcome = .disconnected(try reader.text())
                default: throw CodexBlobError.invalid
                }
                try reader.finish()
                RustCoreActivity.recordRust(.codexServer)
                return .success(CodexRustSendResult(outcome: outcome, sent: sentFlag))
            } catch {
                return .failure(CodexRustFailure(sent: sentFlag, status: 3))
            }
        }
    }

    func receiveNext(generation: UInt64) async -> Result<CodexRustReadOutcome, CodexRustFailure> {
        let handle = self.handle
        return await Self.blocking {
            var blob: UnsafeMutablePointer<UInt8>?
            var length = 0
            let status = castor_conversation_codex_receive_next(
                handle, generation, &blob, &length)
            guard status == 0, let blob else {
                return .failure(CodexRustFailure(sent: true, status: status))
            }
            defer { castor_conversation_result_free(blob, length) }
            do {
                let data = Data(bytes: blob, count: length)
                var reader = try CodexBlobReader(data: data, magic: "CDXR")
                let outcomeCode = try reader.u32()
                let outcome: CodexRustReadOutcome
                switch outcomeCode {
                case 0:
                    outcome = .actions(try reader.actions())
                case 1:
                    outcome = .response(try reader.raw())
                case 2:
                    let armed = try reader.u8() != 0
                    let reason = try reader.text()
                    outcome = .closed(armed: armed, reason: reason)
                case 3:
                    outcome = .cancelled
                case 4:
                    outcome = .stale
                default:
                    throw CodexBlobError.invalid
                }
                try reader.finish()
                RustCoreActivity.recordRust(.codexServer)
                return .success(outcome)
            } catch {
                return .failure(CodexRustFailure(sent: true, status: 3))
            }
        }
    }

    func resolveApproval(
        requestIDJSON: Data,
        approved: Bool
    ) async -> Result<CodexRustResolveResult, CodexRustFailure> {
        let handle = self.handle
        return await Self.blocking {
            var sent: UInt8 = 0
            var blob: UnsafeMutablePointer<UInt8>?
            var length = 0
            let status: Int32 = requestIDJSON.withUnsafeBytes { raw in
                castor_conversation_codex_resolve_approval(
                    handle,
                    raw.bindMemory(to: UInt8.self).baseAddress, raw.count,
                    approved ? 1 : 0, &sent, &blob, &length)
            }
            let sentFlag = sent != 0
            guard status == 0, let blob else {
                return .failure(CodexRustFailure(sent: sentFlag, status: status))
            }
            defer { castor_conversation_result_free(blob, length) }
            do {
                let data = Data(bytes: blob, count: length)
                var reader = try CodexBlobReader(data: data, magic: "CDXA")
                let outcomeCode = try reader.u32()
                let outcome: CodexRustResolveOutcome
                switch outcomeCode {
                case 0: outcome = .noOp
                case 1: outcome = .success
                case 2: outcome = .notConnected
                case 3: outcome = .disconnected(try reader.text())
                case 4: outcome = .cancelled
                default: throw CodexBlobError.invalid
                }
                let actions = try reader.actions()
                try reader.finish()
                RustCoreActivity.recordRust(.codexServer)
                return .success(CodexRustResolveResult(
                    actions: actions, outcome: outcome, sent: sentFlag))
            } catch {
                return .failure(CodexRustFailure(sent: sentFlag, status: 3))
            }
        }
    }

    func beginTurn(requiresImageGeneration: Bool) -> Int64? {
        let value = castor_conversation_codex_begin_turn(handle, requiresImageGeneration ? 1 : 0)
        return value > 0 ? value : nil
    }

    func armTurn(generation: Int64) -> Bool {
        var armed: UInt8 = 0
        let status = castor_conversation_codex_arm_turn(handle, generation, &armed)
        return status == 0 && armed != 0
    }

    func activateTurn(generation: Int64, turnID: String?, threadID: String) async -> Result<Void, CodexRustFailure> {
        let handle = self.handle
        return await Self.blocking {
            let status: Int32 = Self.withStringBytes(turnID ?? "") { turnPtr, turnLen in
                Self.withStringBytes(threadID) { threadPtr, threadLen in
                    castor_conversation_codex_activate_turn(
                        handle, generation, turnID == nil ? 0 : 1,
                        turnPtr, turnLen, threadPtr, threadLen)
                }
            }
            if status == 0 {
                RustCoreActivity.recordRust(.codexServer)
                return .success(())
            }
            return .failure(CodexRustFailure(sent: true, status: status))
        }
    }

    func failTurnStart(generation: Int64) async -> Result<Bool, CodexRustFailure> {
        let handle = self.handle
        return await Self.blocking {
            var blob: UnsafeMutablePointer<UInt8>?
            var length = 0
            let status = castor_conversation_codex_fail_turn_start(handle, generation, &blob, &length)
            guard status == 0, let blob else {
                return .failure(CodexRustFailure(sent: true, status: status))
            }
            defer { castor_conversation_result_free(blob, length) }
            do {
                let data = Data(bytes: blob, count: length)
                var reader = try CodexBlobReader(data: data, magic: "CDXF")
                let outcome = try reader.u32()
                try reader.finish()
                RustCoreActivity.recordRust(.codexServer)
                return .success(outcome == 1)
            } catch {
                return .failure(CodexRustFailure(sent: true, status: 3))
            }
        }
    }

    func interrupt(generation: Int64, threadID: String?) async -> Result<Bool, CodexRustFailure> {
        let handle = self.handle
        return await Self.blocking {
            var blob: UnsafeMutablePointer<UInt8>?
            var length = 0
            let status: Int32
            if let threadID, !threadID.isEmpty {
                status = Self.withStringBytes(threadID) { threadPtr, threadLen in
                    castor_conversation_codex_interrupt(
                        handle, generation, threadPtr, threadLen, &blob, &length)
                }
            } else {
                status = castor_conversation_codex_interrupt(
                    handle, generation, nil, 0, &blob, &length)
            }
            guard status == 0, let blob else {
                return .failure(CodexRustFailure(sent: true, status: status))
            }
            defer { castor_conversation_result_free(blob, length) }
            do {
                let data = Data(bytes: blob, count: length)
                var reader = try CodexBlobReader(data: data, magic: "CDXI")
                let outcome = try reader.u32()
                try reader.finish()
                RustCoreActivity.recordRust(.codexServer)
                return .success(outcome == 1)
            } catch {
                return .failure(CodexRustFailure(sent: true, status: 3))
            }
        }
    }

    func generatedImage() -> Data? {
        var blob: UnsafeMutablePointer<UInt8>?
        var length = 0
        let status = castor_conversation_codex_generated_image(handle, &blob, &length)
        guard status == 0, let blob, length > 0 else { return nil }
        defer { castor_conversation_result_free(blob, length) }
        return Data(bytes: blob, count: length)
    }
}
#endif
