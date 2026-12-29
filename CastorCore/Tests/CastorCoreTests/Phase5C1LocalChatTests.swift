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

func localChatCounts() -> (rust: Int, fallback: Int) {
    var rust = 0
    var fallback = 0
    for line in RustCoreActivity.lines() where line.hasPrefix("rust-core: localChat ") {
        let parts = line.split(separator: " ")
        for part in parts {
            if part.hasPrefix("rust=") { rust = Int(part.dropFirst(5)) ?? 0 }
            if part.hasPrefix("fallback=") { fallback = Int(part.dropFirst(9)) ?? 0 }
        }
    }
    return (rust, fallback)
}

@Test func localChatEligibilityRejectsNonLoopbackHTTPSAndUnsupportedShapes() {
    let shared = URLSession.shared
    let custom = URLSession(configuration: .ephemeral)
    defer { custom.invalidateAndCancel() }
    let allowed = [
        "http://127.0.0.1:1234/api/tags",
        "http://localhost:1234/api/tags",
        "http://[::1]:1234/api/tags",
    ]
    for text in allowed {
        let request = URLRequest(url: URL(string: text)!)
        #expect(LocalTransport.eligible(request: request, session: shared), "\(text)")
        #expect(!LocalTransport.eligible(request: request, session: custom), "\(text)")
    }
    let rejected = [
        "https://127.0.0.1:1234/api/tags",
        "https://localhost:1234/api/tags",
        "http://localhost.evil.com:1234/api/tags",
        "http://127.0.0.1@evil.com:1234/api/tags",
        "http://[::ffff:127.0.0.1]:1234/api/tags",
        "http://127.0.0.2:1234/api/tags",
        "http://127.1:1234/api/tags",
        "http://0.0.0.0:1234/api/tags",
        "http://user:pass@127.0.0.1:1234/api/tags",
        "http://127.0.0.1:1234/api/tags#fragment",
    ]
    for text in rejected {
        guard let url = URL(string: text) else { continue }
        let request = URLRequest(url: url)
        #expect(!LocalTransport.eligible(request: request, session: shared), "\(text)")
    }
    var withCookie = URLRequest(url: URL(string: "http://127.0.0.1:1234/api/tags")!)
    withCookie.setValue("a=b", forHTTPHeaderField: "Cookie")
    #expect(!LocalTransport.eligible(request: withCookie, session: shared))
    var withEncoding = URLRequest(url: URL(string: "http://127.0.0.1:1234/api/tags")!)
    withEncoding.setValue("gzip", forHTTPHeaderField: "Accept-Encoding")
    #expect(!LocalTransport.eligible(request: withEncoding, session: shared))
}

#if !os(Windows)
struct LocalHTTPReply: @unchecked Sendable {
    let data: Data
    let hold: TimeInterval

    init(_ data: Data, hold: TimeInterval = 0) {
        self.data = data
        self.hold = hold
    }
}

/// Tiny fake HTTP server on an ephemeral 127.0.0.1 port used only by tests.
final class LocalHTTPTestServer: @unchecked Sendable {
    let port: UInt16
    private let lock = NSLock()
    private var storedRequests: [String] = []
    private var stopped = false
    private var acceptFinished = false
    private var activeHandlers = 0
    private var finishedFlag = false
    private let finished = DispatchSemaphore(value: 0)
    private var descriptor: Int32 = -1

    init(replies: [LocalHTTPReply], expected: Int, timeout: TimeInterval = 20) {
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
            let deadline = Date().addingTimeInterval(timeout)
            var served = 0
            while served < expected && Date() < deadline && !isStopped {
                var pollDescriptor = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
                let ready = poll(&pollDescriptor, 1, 20)
                if ready <= 0 { continue }
                var clientAddress = sockaddr_in()
                var clientLength = socklen_t(MemoryLayout<sockaddr_in>.size)
                let client = withUnsafeMutablePointer(to: &clientAddress) {
                    $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                        accept(fd, $0, &clientLength)
                    }
                }
                if client < 0 { continue }
                let index = served
                served += 1
                lock.lock()
                activeHandlers += 1
                lock.unlock()
                let worker = Thread { [self] in
                    let request = readRequest(client)
                    lock.lock()
                    storedRequests.append(request)
                    lock.unlock()
                    let reply = replies.isEmpty ? LocalHTTPReply(Data()) : replies[min(index, replies.count - 1)]
                    if reply.hold > 0 {
                        let until = Date().addingTimeInterval(reply.hold)
                        while Date() < until && !isStopped {
                            Thread.sleep(forTimeInterval: 0.01)
                        }
                    }
                    if !reply.data.isEmpty {
                        _ = reply.data.withUnsafeBytes { raw in
                            send(client, raw.baseAddress, raw.count, 0)
                        }
                    }
                    close(client)
                    handlerFinished()
                }
                worker.start()
            }
            lock.lock()
            acceptFinished = true
            closeListenerIfUnused()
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
        lock.lock()
        defer { lock.unlock() }
        return storedRequests
    }

    func wait() {
        lock.lock()
        let done = finishedFlag
        lock.unlock()
        if done { return }
        _ = finished.wait(timeout: .now() + 8)
    }

    func stop() {
        lock.lock()
        stopped = true
        closeListenerIfUnused()
        lock.unlock()
    }

    /// Call with the lock held. The accept thread may still be using the
    /// listener after `stop`, so the later of the two closes it.
    private func closeListenerIfUnused() {
        guard stopped, acceptFinished, descriptor >= 0 else { return }
        close(descriptor)
        descriptor = -1
    }

    deinit {
        stop()
    }

    private func readRequest(_ client: Int32) -> String {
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
}

func localReply(
    _ status: Int,
    reason: String = "OK",
    headers: [String: String] = [:],
    body: String = ""
) -> Data {
    var text = "HTTP/1.1 \(status) \(reason)\r\n"
    var all = headers
    all["Content-Length"] = String(body.utf8.count)
    all["Connection"] = "close"
    for (name, value) in all.sorted(by: { $0.key < $1.key }) {
        text += "\(name): \(value)\r\n"
    }
    text += "\r\n" + body
    return Data(text.utf8)
}

/// Counts requests per port: suites run in parallel, so every test that uses
/// this stub needs a port of its own.
final class LocalChatStubURLProtocol: URLProtocol, @unchecked Sendable {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var requestCounts: [Int: Int] = [:]

    static func reset(port: Int) {
        lock.lock()
        requestCounts[port] = nil
        lock.unlock()
    }

    static func count(port: Int) -> Int {
        lock.lock()
        defer { lock.unlock() }
        return requestCounts[port] ?? 0
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func startLoading() {
        Self.lock.lock()
        Self.requestCounts[request.url?.port ?? 0, default: 0] += 1
        Self.lock.unlock()
        let body = Data(#"{"models":[{"name":"stub-model"}]}"#.utf8)
        let response = HTTPURLResponse(
            url: request.url!, statusCode: 200, httpVersion: "HTTP/1.1",
            headerFields: ["Content-Type": "application/json", "Content-Length": "\(body.count)"]
        )!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: body)
        client?.urlProtocolDidFinishLoading(self)
    }
    override func stopLoading() {}
}

@Suite(.serialized)
struct Phase5C1LocalChatNetworkTests {
@Test func localChatRustPathUsesOneCloseDelimitedRequestWithoutCredentials() async throws {
    let server = LocalHTTPTestServer(
        replies: [LocalHTTPReply(localReply(200, headers: ["Content-Type": "application/json"],
                                           body: #"{"models":[{"name":"m1:7b"}]}"#))],
        expected: 1
    )
    defer { server.stop(); server.wait() }
    let before = localChatCounts()
    let client = OllamaClient(endpoint: URL(string: "http://127.0.0.1:\(server.port)")!, session: .shared)
    let models = try await client.models()
    #expect(models.map(\.name) == ["m1:7b"])
    server.wait()
    let after = localChatCounts()
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(after.fallback == before.fallback)
    #expect(after.rust > before.rust)
    #endif
    let requests = server.requests
    #expect(requests.count == 1)
    let request = requests[0]
    #expect(request.hasPrefix("GET /api/tags HTTP/1.1\r\n"))
    let lower = request.lowercased()
    #expect(lower.contains("connection: close\r\n"))
    #expect(!lower.contains("accept-encoding"))
    #expect(!lower.contains("cookie"))
    #expect(!lower.contains("authorization"))
}

@Test func localChatRedirectsAreReturnedNotFollowed() async throws {
    let server = LocalHTTPTestServer(
        replies: [LocalHTTPReply(localReply(307, reason: "Temporary Redirect",
                                           headers: ["Location": "http://192.0.2.1/elsewhere"]))],
        expected: 1
    )
    defer { server.stop(); server.wait() }
    let client = OllamaClient(endpoint: URL(string: "http://127.0.0.1:\(server.port)")!, session: .shared)
    do {
        _ = try await client.models()
        Issue.record("expected redirect to be rejected")
    } catch let error as OllamaClientError {
        if case .httpError(let status, _) = error {
            #expect(status == 307)
        } else {
            Issue.record("unexpected error \(error)")
        }
    } catch {
        Issue.record("unexpected error \(error)")
    }
    server.wait()
    let requests = server.requests
    #expect(requests.count == 1)
    #expect(requests[0].hasPrefix("GET /api/tags HTTP/1.1\r\n"))
    #expect(!requests[0].contains("/elsewhere"))
}

@Test func localChatProbeMapsNotRunningAndAnyHTTPAnswer() async throws {
    let closedPort = {
        let server = LocalHTTPTestServer(replies: [], expected: 0)
        let port = server.port
        server.stop()
        server.wait()
        return port
    }()
    #expect(await LocalServiceProbe.isRunning(
        URL(string: "http://127.0.0.1:\(closedPort)/api/version")!, timeout: 1, session: .shared) == false)
    let server = LocalHTTPTestServer(
        replies: [LocalHTTPReply(localReply(503, reason: "Service Unavailable"))],
        expected: 1
    )
    defer { server.stop(); server.wait() }
    #expect(await LocalServiceProbe.isRunning(
        URL(string: "http://127.0.0.1:\(server.port)/api/version")!, timeout: 2, session: .shared))
    server.wait()
    #expect(server.requests.count == 1)
}

@Test func localChatStreamDeliversLinesFromRust() async throws {
    let chunk = "data: a\r\n\r\ndata: b\n"
    let raw = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n"
        + String(format: "%x\r\n", chunk.utf8.count) + chunk + "\r\n0\r\n\r\n"
    let server = LocalHTTPTestServer(
        replies: [LocalHTTPReply(Data(raw.utf8))],
        expected: 1
    )
    defer { server.stop(); server.wait() }
    let before = localChatCounts()
    var request = URLRequest(url: URL(string: "http://127.0.0.1:\(server.port)/stream")!)
    request.timeoutInterval = 5
    let (lines, response) = try await HTTPLineStream.lines(for: request, session: .shared)
    #expect((response as? HTTPURLResponse)?.statusCode == 200)
    var received: [String] = []
    for try await line in lines {
        received.append(line)
    }
    #expect(received == ["data: a", "", "data: b"])
    server.wait()
    let after = localChatCounts()
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(after.fallback == before.fallback)
    #expect(after.rust > before.rust)
    #endif
}

@Test func localChatCancellationReturnsWithinOneSecondAndDoesNotCountFallback() async throws {
    let server = LocalHTTPTestServer(
        replies: [LocalHTTPReply(Data(), hold: 2.0)],
        expected: 1,
        timeout: 4
    )
    defer { server.stop(); server.wait() }
    let before = localChatCounts()
    let client = OllamaClient(endpoint: URL(string: "http://127.0.0.1:\(server.port)")!, session: .shared)
    let task = Task { try await client.models() }
    try await Task.sleep(nanoseconds: 120_000_000)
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
    let after = localChatCounts()
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(after.fallback == before.fallback)
    #endif
    server.stop()
    server.wait()
    #expect(server.requests.count == 1)
}

@Test func localChatNonSharedSessionStaysSwiftWithoutFallbackCount() async throws {
    LocalChatStubURLProtocol.reset(port: 9)
    defer { LocalChatStubURLProtocol.reset(port: 9) }
    let configuration = URLSessionConfiguration.ephemeral
    configuration.protocolClasses = [LocalChatStubURLProtocol.self]
    let session = URLSession(configuration: configuration)
    defer { session.invalidateAndCancel() }
    let before = localChatCounts()
    let client = OllamaClient(endpoint: URL(string: "http://127.0.0.1:9")!, session: session)
    let models = try await client.models()
    #expect(models.map(\.name) == ["stub-model"])
    #expect(LocalChatStubURLProtocol.count(port: 9) == 1)
    let after = localChatCounts()
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(after.fallback == before.fallback)
    #endif
}

#if DEBUG
@Test func localChatRustFailureBeforeSendFallsBackOnceAndRetriesSwift() async throws {
    let server = LocalHTTPTestServer(
        replies: [LocalHTTPReply(localReply(200, headers: ["Content-Type": "application/json"],
                                           body: #"{"models":[{"name":"retry-model"}]}"#))],
        expected: 1
    )
    defer {
        RustPhase5TestHooks.clear(.localChat)
        server.stop()
        server.wait()
    }
    let before = localChatCounts()
    RustPhase5TestHooks.failNextSend(.localChat, stage: .beforeSending)
    let client = OllamaClient(endpoint: URL(string: "http://127.0.0.1:\(server.port)")!, session: .shared)
    let models = try await client.models()
    #expect(models.map(\.name) == ["retry-model"])
    server.wait()
    let after = localChatCounts()
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(after.fallback == before.fallback + 1)
    #endif
    #expect(server.requests.count == 1)
    let request = server.requests[0].lowercased()
    // The retry was Swift URLSession, which sends its own headers; Rust path
    // uses Connection: close without an Accept-Encoding/User-Agent header.
    #expect(request.contains("accept-encoding") || request.contains("user-agent"))
}

@Test func localChatRustFailureAfterSendDoesNotRetryAndReportsDisconnect() async throws {
    let server = LocalHTTPTestServer(
        replies: [LocalHTTPReply(localReply(200, headers: ["Content-Type": "application/json"],
                                           body: #"{"models":[{"name":"sent-model"}]}"#))],
        expected: 1
    )
    defer {
        RustPhase5TestHooks.clear(.localChat)
        server.stop()
        server.wait()
    }
    let before = localChatCounts()
    RustPhase5TestHooks.failNextSend(.localChat, stage: .afterSending)
    let client = OllamaClient(endpoint: URL(string: "http://127.0.0.1:\(server.port)")!, session: .shared)
    do {
        _ = try await client.models()
        Issue.record("expected connection-lost error")
    } catch let error as URLError {
        #expect(error.code == .networkConnectionLost)
    } catch {
        Issue.record("unexpected error \(error)")
    }
    server.wait()
    let after = localChatCounts()
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(after.fallback == before.fallback + 1)
    #endif
    // The request reached the server exactly once; no Swift retry followed.
    #expect(server.requests.count == 1)
}
#endif
}
#endif
#endif
