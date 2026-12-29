#if CASTOR_RUST_CORE && DEBUG && !os(Windows)
import ArilsCore
import CastorCore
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
@testable import PetRuntime

private var phase5StreamType: Int32 {
    #if canImport(Darwin)
    return SOCK_STREAM
    #else
    return Int32(SOCK_STREAM.rawValue)
    #endif
}

/// Loopback server that answers every request with a 307 to the supplied URL.
private final class Phase5RedirectServer: @unchecked Sendable {
    let port: UInt16
    private let fd: Int32
    private let destination: String
    private let lock = NSLock()
    private var stopped = false
    private var storedRequests: [String] = []
    private let done = DispatchSemaphore(value: 0)

    init(destination: String) {
        self.destination = destination
        let descriptor = socket(AF_INET, phase5StreamType, 0)
        precondition(descriptor >= 0, "socket failed")
        var reuse: Int32 = 1
        setsockopt(descriptor, SOL_SOCKET, SO_REUSEADDR, &reuse, socklen_t(MemoryLayout<Int32>.size))
        var address = sockaddr_in()
        #if canImport(Darwin)
        address.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        #endif
        address.sin_family = sa_family_t(AF_INET)
        address.sin_port = 0
        address.sin_addr = in_addr(s_addr: inet_addr("127.0.0.1"))
        let bound = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                bind(descriptor, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        }
        precondition(bound == 0, "bind failed")
        precondition(listen(descriptor, 8) == 0, "listen failed")
        var actual = sockaddr_in()
        var length = socklen_t(MemoryLayout<sockaddr_in>.size)
        _ = withUnsafeMutablePointer(to: &actual) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { getsockname(descriptor, $0, &length) }
        }
        port = UInt16(bigEndian: actual.sin_port)
        fd = descriptor
        let thread = Thread { [self] in
            while !isStopped {
                var entry = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
                let ready = poll(&entry, 1, 20)
                if ready <= 0 { continue }
                var clientAddress = sockaddr_in()
                var clientLength = socklen_t(MemoryLayout<sockaddr_in>.size)
                let client = withUnsafeMutablePointer(to: &clientAddress) {
                    $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                        accept(fd, $0, &clientLength)
                    }
                }
                if client < 0 { continue }
                handle(client)
            }
            done.signal()
        }
        thread.start()
    }

    private var isStopped: Bool {
        lock.lock(); defer { lock.unlock() }
        return stopped
    }

    var requestCount: Int {
        lock.lock(); defer { lock.unlock() }
        return storedRequests.count
    }

    private func handle(_ client: Int32) {
        var timeout = timeval(tv_sec: 2, tv_usec: 0)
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
            if headerEnd == nil, let range = data.range(of: Data("\r\n\r\n".utf8)) {
                headerEnd = range.upperBound
                let head = String(decoding: data[..<range.lowerBound], as: UTF8.self).lowercased()
                for line in head.split(separator: "\r\n") where line.hasPrefix("content-length:") {
                    contentLength = Int(line.dropFirst(15).trimmingCharacters(in: .whitespaces)) ?? 0
                }
            }
            if let end = headerEnd, data.count >= end + contentLength { break }
        }
        lock.lock()
        storedRequests.append(String(decoding: data, as: UTF8.self))
        lock.unlock()
        let reply = "HTTP/1.1 307 Temporary Redirect\r\nLocation: \(destination)\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        _ = Array(reply.utf8).withUnsafeBytes { raw in
            send(client, raw.baseAddress, raw.count, 0)
        }
        close(client)
    }

    func stop() {
        lock.lock()
        let already = stopped
        stopped = true
        lock.unlock()
        if !already {
            shutdown(fd, SHUT_RDWR)
            close(fd)
        }
        _ = done.wait(timeout: .now() + 2)
    }
}

/// Loopback listener that records if anything connects to it.
private final class Phase5CanaryServer: @unchecked Sendable {
    let port: UInt16
    private let fd: Int32
    private let lock = NSLock()
    private var stopped = false
    private var accepted = 0
    private let done = DispatchSemaphore(value: 0)

    init() {
        let descriptor = socket(AF_INET, phase5StreamType, 0)
        precondition(descriptor >= 0, "socket failed")
        var reuse: Int32 = 1
        setsockopt(descriptor, SOL_SOCKET, SO_REUSEADDR, &reuse, socklen_t(MemoryLayout<Int32>.size))
        var address = sockaddr_in()
        #if canImport(Darwin)
        address.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        #endif
        address.sin_family = sa_family_t(AF_INET)
        address.sin_port = 0
        address.sin_addr = in_addr(s_addr: inet_addr("127.0.0.1"))
        let bound = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                bind(descriptor, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        }
        precondition(bound == 0, "bind failed")
        precondition(listen(descriptor, 8) == 0, "listen failed")
        var actual = sockaddr_in()
        var length = socklen_t(MemoryLayout<sockaddr_in>.size)
        _ = withUnsafeMutablePointer(to: &actual) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { getsockname(descriptor, $0, &length) }
        }
        port = UInt16(bigEndian: actual.sin_port)
        fd = descriptor
        let thread = Thread { [self] in
            while !isStopped {
                var entry = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
                let ready = poll(&entry, 1, 20)
                if ready <= 0 { continue }
                var clientAddress = sockaddr_in()
                var clientLength = socklen_t(MemoryLayout<sockaddr_in>.size)
                let client = withUnsafeMutablePointer(to: &clientAddress) {
                    $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                        accept(fd, $0, &clientLength)
                    }
                }
                if client < 0 { continue }
                lock.lock(); accepted += 1; lock.unlock()
                close(client)
            }
            done.signal()
        }
        thread.start()
    }

    private var isStopped: Bool {
        lock.lock(); defer { lock.unlock() }
        return stopped
    }

    var connections: Int {
        lock.lock(); defer { lock.unlock() }
        return accepted
    }

    func stop() {
        lock.lock()
        let already = stopped
        stopped = true
        lock.unlock()
        if !already {
            shutdown(fd, SHUT_RDWR)
            close(fd)
        }
        _ = done.wait(timeout: .now() + 2)
    }
}

private func isHTTP307(_ error: Error) -> Bool {
    if let error = error as? LMStudioClientError {
        if case .httpError(let status, _) = error { return status == 307 }
    }
    if let error = error as? OllamaClientError {
        if case .httpError(let status, _) = error { return status == 307 }
    }
    return false
}

@Suite(.serialized)
struct Phase5LocalRedirectTests {
    private func preferences(port: UInt16) -> DesktopPreferences {
        var preferences = DesktopPreferences()
        preferences.provider = .lmStudio
        preferences.lmStudioEndpoint = "http://127.0.0.1:\(port)"
        preferences.lmStudioModel = "m"
        return preferences
    }

    @Test func desktopConversationReplyDoesNotFollowRedirect() async throws {
        for failBefore in [true, false] {
            let canary = Phase5CanaryServer()
            let server = Phase5RedirectServer(destination: "http://127.0.0.1:\(canary.port)/elsewhere")
            defer { server.stop(); canary.stop() }
            RustPhase5TestHooks.clear(.localChat)
            // The first hand-off is checkRunning's probe; the chat request is second.
            if failBefore {
                RustPhase5TestHooks.failNextSend(.localChat, after: 1, stage: .beforeSending)
            }
            defer { RustPhase5TestHooks.clear(.localChat) }
            let prefs = preferences(port: server.port)
            do {
                _ = try await DesktopConversation.reply(prompt: "hello", history: [], preferences: prefs)
                Issue.record("expected httpError(307) for reply failBefore=\(failBefore)")
            } catch {
                #expect(isHTTP307(error), "reply failBefore=\(failBefore): \(error)")
            }
            Thread.sleep(forTimeInterval: 0.15)
            #expect(canary.connections == 0, "reply failBefore=\(failBefore)")
            #expect(server.requestCount > 0)
        }
    }

    @Test func desktopConversationModelsDoesNotFollowRedirect() async throws {
        for failBefore in [true, false] {
            let canary = Phase5CanaryServer()
            let server = Phase5RedirectServer(destination: "http://127.0.0.1:\(canary.port)/elsewhere")
            defer { server.stop(); canary.stop() }
            RustPhase5TestHooks.clear(.localChat)
            if failBefore {
                RustPhase5TestHooks.failNextSend(.localChat, after: 0, stage: .beforeSending)
            }
            defer { RustPhase5TestHooks.clear(.localChat) }
            let prefs = preferences(port: server.port)
            do {
                _ = try await DesktopConversation.models(preferences: prefs)
                Issue.record("expected httpError(307) for models failBefore=\(failBefore)")
            } catch {
                #expect(isHTTP307(error), "models failBefore=\(failBefore): \(error)")
            }
            Thread.sleep(forTimeInterval: 0.15)
            #expect(canary.connections == 0, "models failBefore=\(failBefore)")
            #expect(server.requestCount > 0)
        }
    }

    @Test func arilsAILocalReviewModelsDoesNotFollowRedirect() async throws {
        for failBefore in [true, false] {
            let canary = Phase5CanaryServer()
            let server = Phase5RedirectServer(destination: "http://127.0.0.1:\(canary.port)/elsewhere")
            defer { server.stop(); canary.stop() }
            RustPhase5TestHooks.clear(.localChat)
            if failBefore {
                RustPhase5TestHooks.failNextSend(.localChat, after: 0, stage: .beforeSending)
            }
            defer { RustPhase5TestHooks.clear(.localChat) }
            do {
                _ = try await ArilsAILocalReview.models(provider: .lmStudio,
                                                        endpoint: "http://127.0.0.1:\(server.port)")
                Issue.record("expected httpError(307) for review models failBefore=\(failBefore)")
            } catch {
                #expect(isHTTP307(error), "review models failBefore=\(failBefore): \(error)")
            }
            Thread.sleep(forTimeInterval: 0.15)
            #expect(canary.connections == 0, "review models failBefore=\(failBefore)")
            #expect(server.requestCount > 0)
        }
    }

    @Test func arilsAILocalReviewSuggestDoesNotFollowRedirect() async throws {
        for failBefore in [true, false] {
            let canary = Phase5CanaryServer()
            let server = Phase5RedirectServer(destination: "http://127.0.0.1:\(canary.port)/elsewhere")
            defer { server.stop(); canary.stop() }
            RustPhase5TestHooks.clear(.localChat)
            if failBefore {
                RustPhase5TestHooks.failNextSend(.localChat, after: 0, stage: .beforeSending)
            }
            defer { RustPhase5TestHooks.clear(.localChat) }
            do {
                _ = try await ArilsAILocalReview.suggest(provider: .lmStudio,
                                                         endpoint: "http://127.0.0.1:\(server.port)",
                                                         model: "m", prompt: "p", png: Data([1, 2, 3]))
                Issue.record("expected httpError(307) for suggest failBefore=\(failBefore)")
            } catch {
                #expect(isHTTP307(error), "suggest failBefore=\(failBefore): \(error)")
            }
            Thread.sleep(forTimeInterval: 0.15)
            #expect(canary.connections == 0, "suggest failBefore=\(failBefore)")
            #expect(server.requestCount > 0)
        }
    }

    @Test func httpsLocalhostPassesRedirectBlockingSession() async {
        let lock = NSLock()
        var delegates: [URLSessionDelegate?] = []
        DesktopConversation.debugSessionObserver = { _, delegate in
            lock.lock(); delegates.append(delegate); lock.unlock()
        }
        defer { DesktopConversation.debugSessionObserver = nil }
        var prefs = preferences(port: 9)
        prefs.lmStudioEndpoint = "https://localhost:9"
        _ = try? await DesktopConversation.models(preferences: prefs)
        lock.lock(); let first = delegates; lock.unlock()
        #expect(first.count == 1)
        #expect(first.first.flatMap { $0 } is LocalRedirectPolicy)

        lock.lock(); delegates.removeAll(); lock.unlock()
        _ = try? await ArilsAILocalReview.models(provider: .lmStudio, endpoint: "https://localhost:9")
        lock.lock(); let second = delegates; lock.unlock()
        #expect(second.count == 1)
        #expect(second.first.flatMap { $0 } is LocalRedirectPolicy)
    }
}
#endif
