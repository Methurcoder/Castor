import ArilsCore
import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif
#if CASTOR_RUST_CORE
import CCastorCore
#endif

/// Whether a caller should let Rust handle a local HTTP request (phase 5,
/// module C). Only loopback `http` on the shared URLSession is handled in
/// Rust; `https`, custom URLSessions (including fake test sessions) and
/// unusual request shapes stay with Swift URLSession from the start without
/// counting a fallback.
public nonisolated enum LocalChatSessionPolicy {
    /// True when the local chat module will use the Rust HTTP transport.
    public static var usesRust: Bool {
        #if CASTOR_RUST_CORE
        return CoreBackend.automatic.runsRust(.localChat)
        #else
        return false
        #endif
    }
}

/// Shared bridge for the phase 5 local HTTP transport. The blocking Rust call
/// waits on a dedicated Thread; Swift concurrency tasks only await the
/// continuation and receive results/errors back.
nonisolated enum LocalTransport {
    enum Module: Sendable {
        case localChat
        case neuralSpeech

        var runsRust: Bool {
            switch self {
            case .localChat: return CoreBackend.automatic.runsRust(.localChat)
            case .neuralSpeech: return CoreBackend.automatic.runsRust(.neuralSpeech)
            }
        }

        var hookModule: CoreModule {
            switch self {
            case .localChat: return .localChat
            case .neuralSpeech: return .neuralSpeech
            }
        }

        func recordRust() {
            switch self {
            case .localChat: RustCoreActivity.recordRust(.localChat)
            case .neuralSpeech: RustCoreActivity.recordRust(.neuralSpeech)
            }
        }

        func recordFallback() {
            switch self {
            case .localChat: RustCoreActivity.recordFallback(.localChat)
            case .neuralSpeech: RustCoreActivity.recordFallback(.neuralSpeech)
            }
        }
    }

    nonisolated static func isCancellation(_ error: Error) -> Bool {
        if error is CancellationError { return true }
        if let urlError = error as? URLError, urlError.code == .cancelled { return true }
        return false
    }

    /// Whether this module should use the Rust transport for this request.
    /// `allowRust` is explicit for callers that always pass a redirect-blocking
    /// `URLSession`; nil keeps the historical shared-session rule for tests
    /// that pass custom (fake) sessions.
    nonisolated static func shouldUseRust(_ module: Module, request: URLRequest, session: URLSession,
                                          allowRust: Bool? = nil) -> Bool {
        #if CASTOR_RUST_CORE
        guard module.runsRust else { return false }
        return eligible(request: request, session: session, allowRust: allowRust)
        #else
        _ = (module, request, session, allowRust)
        return false
        #endif
    }

    #if CASTOR_RUST_CORE
    nonisolated static func eligible(request: URLRequest, session: URLSession,
                                     allowRust: Bool? = nil) -> Bool {
        guard allowRust != false,
              allowRust == true || session === URLSession.shared,
              let url = request.url,
              let components = URLComponents(url: url, resolvingAgainstBaseURL: false),
              let scheme = components.scheme?.lowercased(), scheme == "http",
              components.user == nil, components.password == nil,
              components.fragment == nil,
              let rawHost = components.host?.lowercased(),
              ["127.0.0.1", "localhost", "::1", "[::1]"].contains(rawHost),
              components.port == nil || (1...65535).contains(components.port!),
              request.httpBodyStream == nil,
              (request.httpBody?.count ?? 0) <= 64 * 1024 * 1024,
              headersSupported(request.allHTTPHeaderFields ?? [:]),
              let path = encodedPath(components),
              !path.isEmpty
        else { return false }
        _ = url
        return true
    }

    nonisolated static func headersSupported(_ headers: [String: String]) -> Bool {
        if headers.count > 256 { return false }
        let forbidden: Set<String> = [
            "host", "connection", "content-length", "transfer-encoding", "accept-encoding",
            "cookie", "cookie2", "authorization", "proxy-authorization", "proxy-connection",
            "upgrade", "keep-alive", "te", "trailer",
        ]
        for (name, value) in headers {
            let lower = name.lowercased()
            if forbidden.contains(lower) { return false }
            if name.isEmpty || name.utf8.count > 256 { return false }
            let token = name.utf8.allSatisfy { byte in
                (byte >= 0x30 && byte <= 0x39) || (byte >= 0x41 && byte <= 0x5A)
                    || (byte >= 0x61 && byte <= 0x7A)
                    || [0x21, 0x23, 0x24, 0x25, 0x26, 0x27, 0x2A, 0x2B, 0x2D, 0x2E, 0x5E, 0x5F, 0x60, 0x7C, 0x7E].contains(byte)
            }
            if !token { return false }
            if value.utf8.contains(0x0D) || value.utf8.contains(0x0A) || value.utf8.contains(0x00) { return false }
        }
        // Packed headers must stay under the 64 KiB transport limit.
        let packedSize = 4 + headers.reduce(0) { $0 + 8 + $1.key.utf8.count + $1.value.utf8.count }
        return packedSize <= 64 * 1024
    }

    nonisolated static func encodedPath(_ components: URLComponents) -> String? {
        var path = components.percentEncodedPath
        if path.isEmpty { path = "/" }
        if !path.hasPrefix("/") { return nil }
        if let query = components.percentEncodedQuery, !query.isEmpty {
            path += "?" + query
        }
        guard path.utf8.allSatisfy({ $0 >= 0x21 && $0 <= 0x7E }) else { return nil }
        return path
    }
    #endif

    /// Sends a best-effort request (used for /v1/audio/cancel) without waiting:
    /// a dedicated Thread performs the Rust call and the result is ignored.
    /// No module activity or debug hook is consumed for this side request.
    nonisolated static func fireAndForget(request: URLRequest, session: URLSession,
                                         allowRust: Bool? = nil) {
        #if CASTOR_RUST_CORE
        guard eligible(request: request, session: session, allowRust: allowRust),
              let prepared = prepare(request: request, maxBody: 64 * 1024 * 1024) else { return }
        let cancel = RustCancelHandle()
        let thread = Thread {
            _ = rawRequest(prepared: prepared, cancel: cancel)
            cancel.close()
        }
        thread.start()
        #endif
    }

    /// Runs one non-streaming request. Returns the body and an HTTPURLResponse
    /// with the final status (3xx is returned, never followed). Rust failures
    /// before any byte is sent record one fallback and retry Swift; failures
    /// after sending record one fallback and throw networkConnectionLost
    /// without retrying. Cancellation records nothing.
    nonisolated static func request(
        module: Module,
        request: URLRequest,
        session: URLSession,
        allowRust: Bool? = nil,
        maxBody: Int,
        swift fallback: () async throws -> (Data, URLResponse)
    ) async throws -> (Data, URLResponse) {
        #if CASTOR_RUST_CORE
        guard shouldUseRust(module, request: request, session: session, allowRust: allowRust),
              let prepared = prepare(request: request, maxBody: maxBody) else {
            return try await fallback()
        }
        let failBefore = rustPhase5ShouldFail(module.hookModule)
            || rustPhase5ShouldFailSend(module.hookModule, stage: .beforeSending)
        let failAfter = !failBefore
            && rustPhase5ShouldFailSend(module.hookModule, stage: .afterSending)
        if failBefore {
            module.recordFallback()
            return try await fallback()
        }
        let cancel = RustCancelHandle()
        let raw = await withTaskCancellationHandler {
            await withCheckedContinuation { (continuation: CheckedContinuation<RawHTTPOutcome, Never>) in
                let thread = Thread {
                    let outcome = rawRequest(prepared: prepared, cancel: cancel)
                    cancel.close()
                    continuation.resume(returning: outcome)
                }
                thread.start()
            }
        } onCancel: {
            cancel.cancel()
        }
        if Task.isCancelled || raw.isCancelled {
            throw URLError(.cancelled)
        }
        switch raw {
        case .success(let response):
            if failAfter && response.sent {
                module.recordFallback()
                throw URLError(.networkConnectionLost)
            }
            module.recordRust()
            guard let url = request.url,
                  let http = HTTPURLResponse(url: url, statusCode: response.status,
                                            httpVersion: "HTTP/1.1", headerFields: nil) else {
                throw URLError(.cannotParseResponse)
            }
            return (response.body, http)
        case .network(let error, let sent):
            if failAfter && sent {
                module.recordFallback()
                throw URLError(.networkConnectionLost)
            }
            module.recordRust()
            throw error
        case .failure(let sent):
            if failAfter && sent {
                module.recordFallback()
                throw URLError(.networkConnectionLost)
            }
            module.recordFallback()
            if sent {
                throw URLError(.networkConnectionLost)
            }
            return try await fallback()
        case .unsupported:
            return try await fallback()
        case .cancelled:
            throw URLError(.cancelled)
        }
        #else
        return try await fallback()
        #endif
    }

    /// Runs one streaming request, returning the line stream and response as
    /// soon as the response head is read. A dedicated Thread pulls lines from
    /// Rust and yields them to the AsyncThrowingStream; cancellation triggers
    /// the Rust token and closes the connection.
    nonisolated static func lineStream(
        module: Module,
        request: URLRequest,
        session: URLSession,
        allowRust: Bool? = nil,
        maxBody: Int = 64 * 1024 * 1024,
        swift fallback: () async throws -> (AsyncThrowingStream<String, Error>, URLResponse)
    ) async throws -> (AsyncThrowingStream<String, Error>, URLResponse) {
        #if CASTOR_RUST_CORE
        guard shouldUseRust(module, request: request, session: session, allowRust: allowRust),
              let prepared = prepare(request: request, maxBody: maxBody) else {
            return try await fallback()
        }
        let failBefore = rustPhase5ShouldFail(module.hookModule)
            || rustPhase5ShouldFailSend(module.hookModule, stage: .beforeSending)
        let failAfter = !failBefore
            && rustPhase5ShouldFailSend(module.hookModule, stage: .afterSending)
        if failBefore {
            module.recordFallback()
            return try await fallback()
        }
        let cancel = RustCancelHandle()
        let headPromise = Promise<StreamHead>()
        let (lines, lineContinuation) = AsyncThrowingStream<String, Error>.makeStream()
        lineContinuation.onTermination = { termination in
            if case .cancelled = termination {
                cancel.cancel()
            }
        }
        let thread = Thread {
            runStreamWorker(
                prepared: prepared,
                cancel: cancel,
                headPromise: headPromise,
                lines: lineContinuation,
                module: module
            )
        }
        thread.start()
        let head = await withTaskCancellationHandler {
            await headPromise.wait()
        } onCancel: {
            cancel.cancel()
        }
        if Task.isCancelled {
            cancel.cancel()
            lineContinuation.finish(throwing: URLError(.cancelled))
            throw URLError(.cancelled)
        }
        switch head {
        case .head(let status, let sent):
            if failAfter && sent {
                cancel.cancel()
                module.recordFallback()
                lineContinuation.finish(throwing: URLError(.networkConnectionLost))
                throw URLError(.networkConnectionLost)
            }
            module.recordRust()
            guard let url = request.url,
                  let http = HTTPURLResponse(url: url, statusCode: status,
                                            httpVersion: "HTTP/1.1", headerFields: nil) else {
                cancel.cancel()
                lineContinuation.finish(throwing: URLError(.cannotParseResponse))
                throw URLError(.cannotParseResponse)
            }
            return (lines, http)
        case .end(let end):
            lineContinuation.finish()
            switch end {
            case .cancelled:
                throw URLError(.cancelled)
            case .network(let error):
                module.recordRust()
                throw error
            case .failure(let sent):
                module.recordFallback()
                if sent {
                    throw URLError(.networkConnectionLost)
                }
                return try await fallback()
            case .unsupported:
                return try await fallback()
            case .finished:
                module.recordFallback()
                throw URLError(.networkConnectionLost)
            }
        }
        #else
        return try await fallback()
        #endif
    }
}

#if CASTOR_RUST_CORE
nonisolated struct PreparedHTTPRequest: Sendable {
    let host: [UInt8]
    let port: UInt16
    let method: [UInt8]
    let path: [UInt8]
    let headers: [UInt8]
    let body: Data
    let timeoutMS: UInt32
    let maxBody: Int
}

nonisolated struct RustHTTPResponse: Sendable {
    let status: Int
    let body: Data
    let sent: Bool
}

nonisolated enum RawHTTPOutcome: @unchecked Sendable {
    case success(RustHTTPResponse)
    case network(URLError, sent: Bool)
    case cancelled
    case failure(sent: Bool)
    case unsupported

    var isCancelled: Bool {
        if case .cancelled = self { return true }
        return false
    }
}

nonisolated enum StreamHead: @unchecked Sendable {
    case head(status: Int, sent: Bool)
    case end(StreamEnd)
}

nonisolated enum StreamEnd: @unchecked Sendable {
    case finished
    case cancelled
    case network(URLError)
    case failure(sent: Bool)
    case unsupported
}

/// One-shot continuation wrapper filled by the dedicated transport thread.
nonisolated final class Promise<Value>: @unchecked Sendable {
    private let lock = NSLock()
    private var value: Value?
    private var continuation: CheckedContinuation<Value, Never>?

    func resolve(_ value: Value) {
        lock.lock()
        if let continuation {
            self.continuation = nil
            lock.unlock()
            continuation.resume(returning: value)
        } else {
            self.value = value
            lock.unlock()
        }
    }

    func wait() async -> Value {
        await withCheckedContinuation { continuation in
            lock.lock()
            if let value {
                self.value = nil
                lock.unlock()
                continuation.resume(returning: value)
            } else {
                self.continuation = continuation
                lock.unlock()
            }
        }
    }
}

/// Owns the Rust cancellation token. `cancel()` only stores an atomic flag
/// through the C ABI; `close()` frees the token after the blocking call
/// returned. The lock prevents a cancel racing with free.
nonisolated final class RustCancelHandle: @unchecked Sendable {
    private let lock = NSLock()
    private let pointer: OpaquePointer?
    private var closed = false

    init() {
        pointer = castor_conversation_net_cancel_create()
    }

    var rawPointer: OpaquePointer? { pointer }

    func cancel() {
        lock.lock()
        defer { lock.unlock() }
        if !closed, let pointer {
            castor_conversation_net_cancel_trigger(pointer)
        }
    }

    func close() {
        lock.lock()
        defer { lock.unlock() }
        if !closed, let pointer {
            castor_conversation_net_cancel_free(pointer)
            closed = true
        }
    }
}

extension LocalTransport {
    nonisolated static func prepare(request: URLRequest, maxBody: Int) -> PreparedHTTPRequest? {
        let body = request.httpBody ?? Data()
        guard maxBody > 0,
              body.count <= 64 * 1024 * 1024,
              maxBody <= Int(UInt32.max),
              let url = request.url,
              let components = URLComponents(url: url, resolvingAgainstBaseURL: false),
              let rawHost = components.host?.lowercased(),
              ["127.0.0.1", "localhost", "::1", "[::1]"].contains(rawHost),
              let path = encodedPath(components),
              let method = methodBytes(request),
              !method.isEmpty,
              let headers = packHeaders(request.allHTTPHeaderFields ?? [:])
        else { return nil }
        let hostString = rawHost == "[::1]" ? "::1" : rawHost
        let port = components.port ?? 80
        guard (1...65535).contains(port) else { return nil }
        let seconds = request.timeoutInterval.isFinite && request.timeoutInterval > 0
            ? request.timeoutInterval : 60
        let timeoutMS = UInt32(min(Double(UInt32.max), max(1, (seconds * 1000).rounded())))
        return PreparedHTTPRequest(
            host: Array(hostString.utf8),
            port: UInt16(port),
            method: Array(method),
            path: Array(path.utf8),
            headers: headers,
            body: body,
            timeoutMS: timeoutMS,
            maxBody: maxBody
        )
    }

    nonisolated static func methodBytes(_ request: URLRequest) -> [UInt8]? {
        let method = request.httpMethod ?? "GET"
        let bytes = Array(method.utf8)
        guard !bytes.isEmpty, bytes.count <= 16,
              bytes.allSatisfy({ $0 >= 0x41 && $0 <= 0x5A }) else { return nil }
        return bytes
    }

    nonisolated static func packHeaders(_ headers: [String: String]) -> [UInt8]? {
        var bytes: [UInt8] = []
        appendU32(&bytes, UInt32(headers.count))
        for (name, value) in headers.sorted(by: { $0.key < $1.key }) {
            guard let nameBytes = name.data(using: .utf8),
                  let valueBytes = value.data(using: .utf8) else { return nil }
            appendU32(&bytes, UInt32(nameBytes.count))
            bytes.append(contentsOf: nameBytes)
            appendU32(&bytes, UInt32(valueBytes.count))
            bytes.append(contentsOf: valueBytes)
        }
        return bytes
    }

    nonisolated static func appendU32(_ bytes: inout [UInt8], _ value: UInt32) {
        bytes.append(UInt8(value & 0xFF))
        bytes.append(UInt8((value >> 8) & 0xFF))
        bytes.append(UInt8((value >> 16) & 0xFF))
        bytes.append(UInt8((value >> 24) & 0xFF))
    }

    nonisolated static func readU32(_ bytes: UnsafeRawBufferPointer, _ offset: Int) -> UInt32 {
        UInt32(bytes[offset]) | (UInt32(bytes[offset + 1]) << 8)
            | (UInt32(bytes[offset + 2]) << 16) | (UInt32(bytes[offset + 3]) << 24)
    }

    nonisolated static func mapStatus(_ status: Int32, sent: Bool) -> RawHTTPOutcome {
        switch status {
        case 0: return .failure(sent: sent)
        case 1, 11: return sent ? .failure(sent: true) : .unsupported
        case 3, 5: return .failure(sent: sent)
        case 6: return .cancelled
        case 7: return .network(URLError(.cannotConnectToHost), sent: sent)
        case 8: return .network(URLError(.timedOut), sent: sent)
        case 9: return .network(URLError(.networkConnectionLost), sent: sent)
        case 10: return .network(URLError(.cannotParseResponse), sent: sent)
        default: return .failure(sent: sent)
        }
    }

    nonisolated static func rawRequest(prepared: PreparedHTTPRequest, cancel: RustCancelHandle) -> RawHTTPOutcome {
        guard let cancelPointer = cancel.rawPointer else {
            return .failure(sent: false)
        }
        var sent: UInt8 = 0
        var blob: UnsafeMutablePointer<UInt8>?
        var length = 0
        let status: Int32 = prepared.host.withUnsafeBufferPointer { host in
            prepared.method.withUnsafeBufferPointer { method in
                prepared.path.withUnsafeBufferPointer { path in
                    prepared.headers.withUnsafeBufferPointer { headers in
                        prepared.body.withUnsafeBytes { body in
                            castor_conversation_http_request(
                                cancelPointer,
                                host.baseAddress, host.count,
                                prepared.port, 0,
                                method.baseAddress, method.count,
                                path.baseAddress, path.count,
                                headers.baseAddress, headers.count,
                                body.bindMemory(to: UInt8.self).baseAddress, body.count,
                                prepared.timeoutMS, prepared.maxBody,
                                &sent,
                                &blob, &length
                            )
                        }
                    }
                }
            }
        }
        let sentFlag = sent != 0
        defer {
            if status == 0, let blob, length > 0 {
                castor_conversation_result_free(blob, length)
            }
        }
        guard status == 0 else {
            return mapStatus(status, sent: sentFlag)
        }
        guard let blob, length >= 20 else {
            return .failure(sent: sentFlag)
        }
        let bytes = UnsafeRawBufferPointer(start: blob, count: length)
        guard Array(bytes[0..<4]) == [0x43, 0x48, 0x54, 0x52], // CHTR
              readU32(bytes, 4) == 1 else {
            return .failure(sent: sentFlag)
        }
        let httpStatus = Int(readU32(bytes, 8))
        let bodyLength = UInt64(readU32(bytes, 12)) | (UInt64(readU32(bytes, 16)) << 32)
        guard bodyLength == UInt64(length - 20) else {
            return .failure(sent: sentFlag)
        }
        let body = Data(bytes[20..<length])
        return .success(RustHTTPResponse(status: httpStatus, body: body, sent: sentFlag))
    }

    nonisolated static func mapStreamOpenStatus(_ status: Int32, sent: Bool) -> StreamEnd {
        switch status {
        case 1, 11: return sent ? .failure(sent: true) : .unsupported
        case 3, 5: return .failure(sent: sent)
        case 6: return .cancelled
        case 7: return .network(URLError(.cannotConnectToHost))
        case 8: return .network(URLError(.timedOut))
        case 9: return .network(URLError(.networkConnectionLost))
        case 10: return .network(URLError(.cannotParseResponse))
        default: return .failure(sent: sent)
        }
    }

    nonisolated static func mapStreamNextStatus(_ status: Int32) -> StreamEnd {
        switch status {
        case 3, 5: return .failure(sent: true)
        case 6: return .cancelled
        case 7: return .network(URLError(.cannotConnectToHost))
        case 8: return .network(URLError(.timedOut))
        case 9: return .network(URLError(.networkConnectionLost))
        case 10: return .network(URLError(.cannotParseResponse))
        default: return .failure(sent: true)
        }
    }

    nonisolated static func runStreamWorker(
        prepared: PreparedHTTPRequest,
        cancel: RustCancelHandle,
        headPromise: Promise<StreamHead>,
        lines: AsyncThrowingStream<String, Error>.Continuation,
        module: Module
    ) {
        defer { cancel.close() }
        guard let cancelPointer = cancel.rawPointer else {
            headPromise.resolve(.end(.failure(sent: false)))
            lines.finish()
            return
        }
        var sent: UInt8 = 0
        var httpStatus: UInt16 = 0
        var stream: OpaquePointer?
        let openStatus: Int32 = prepared.host.withUnsafeBufferPointer { host in
            prepared.method.withUnsafeBufferPointer { method in
                prepared.path.withUnsafeBufferPointer { path in
                    prepared.headers.withUnsafeBufferPointer { headers in
                        prepared.body.withUnsafeBytes { body in
                            castor_conversation_http_stream_open(
                                cancelPointer,
                                host.baseAddress, host.count,
                                prepared.port, 0,
                                method.baseAddress, method.count,
                                path.baseAddress, path.count,
                                headers.baseAddress, headers.count,
                                body.bindMemory(to: UInt8.self).baseAddress, body.count,
                                prepared.timeoutMS, prepared.maxBody,
                                &sent, &httpStatus, &stream
                            )
                        }
                    }
                }
            }
        }
        let sentFlag = sent != 0
        guard openStatus == 0, let stream else {
            headPromise.resolve(.end(mapStreamOpenStatus(openStatus, sent: sentFlag)))
            lines.finish()
            return
        }
        defer { castor_conversation_http_stream_free(stream) }
        headPromise.resolve(.head(status: Int(httpStatus), sent: sentFlag))
        while true {
            var blob: UnsafeMutablePointer<UInt8>?
            var length = 0
            let next = castor_conversation_http_stream_next(stream, &blob, &length)
            if next == 0 {
                defer {
                    if let blob, length > 0 { castor_conversation_result_free(blob, length) }
                }
                guard let blob, length >= 8 else {
                    module.recordFallback()
                    lines.finish(throwing: URLError(.networkConnectionLost))
                    return
                }
                let bytes = UnsafeRawBufferPointer(start: blob, count: length)
                guard Array(bytes[0..<4]) == [0x43, 0x48, 0x4C, 0x4E], // CHLN
                      readU32(bytes, 4) == 1 else {
                    module.recordFallback()
                    lines.finish(throwing: URLError(.networkConnectionLost))
                    return
                }
                let text = String(decoding: bytes[8..<length], as: UTF8.self)
                lines.yield(text)
                continue
            }
            if next == 12 { // CASTOR_CONVERSATION_NET_EOF
                lines.finish()
                return
            }
            let end = mapStreamNextStatus(next)
            switch end {
            case .cancelled:
                lines.finish(throwing: URLError(.cancelled))
            case .network(let error):
                lines.finish(throwing: error)
            case .failure:
                module.recordFallback()
                lines.finish(throwing: URLError(.networkConnectionLost))
            default:
                module.recordFallback()
                lines.finish(throwing: URLError(.networkConnectionLost))
            }
            return
        }
    }
}
#endif
