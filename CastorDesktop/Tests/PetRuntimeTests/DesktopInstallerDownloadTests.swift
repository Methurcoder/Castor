import Foundation
import Testing
@testable import PetRuntime

#if canImport(Darwin)
import Darwin

/// A local TCP endpoint for exercising the real URLSession download path.
private final class LocalHTTPServer: @unchecked Sendable {
    typealias Handler = @Sendable (Int32, LocalHTTPServer) -> Void
    let port: UInt16
    private let fd: Int32
    private let handler: Handler
    private let lock = NSLock()
    private let finished = DispatchSemaphore(value: 0)
    private var stopped = false

    init(handler: @escaping Handler) throws {
        self.handler = handler
        let listener = socket(AF_INET, SOCK_STREAM, 0)
        guard listener >= 0 else { throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO) }
        var reuse: Int32 = 1
        setsockopt(listener, SOL_SOCKET, SO_REUSEADDR, &reuse, socklen_t(MemoryLayout<Int32>.size))
        var address = sockaddr_in()
        address.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        address.sin_family = sa_family_t(AF_INET)
        address.sin_port = 0
        address.sin_addr = in_addr(s_addr: inet_addr("127.0.0.1"))
        let bound = withUnsafePointer(to: &address) { pointer in
            pointer.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                bind(listener, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        }
        guard bound == 0, listen(listener, 8) == 0 else {
            close(listener)
            throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EADDRINUSE)
        }
        var actual = sockaddr_in()
        var length = socklen_t(MemoryLayout<sockaddr_in>.size)
        _ = withUnsafeMutablePointer(to: &actual) { pointer in
            pointer.withMemoryRebound(to: sockaddr.self, capacity: 1) { getsockname(listener, $0, &length) }
        }
        fd = listener
        port = UInt16(bigEndian: actual.sin_port)
        Thread.detachNewThread { [weak self] in self?.run() }
    }

    var url: URL { URL(string: "http://127.0.0.1:\(port)/castor-download")! }
    var isStopped: Bool { lock.withLock { stopped } }

    private func run() {
        defer { finished.signal() }
        while !isStopped {
            var descriptor = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
            let ready = poll(&descriptor, 1, 50)
            if ready <= 0 { continue }
            if isStopped { break }
            let client = accept(fd, nil, nil)
            guard client >= 0 else { continue }
            if isStopped { close(client); break }
            handler(client, self)
            close(client)
        }
    }

    func stop() {
        let first: Bool = lock.withLock {
            if stopped { return false }
            stopped = true
            return true
        }
        guard first else { return }
        shutdown(fd, SHUT_RDWR)
        _ = finished.wait(timeout: .now() + 2)
        close(fd)
    }
}

private func downloadDestination() -> URL {
    FileManager.default.temporaryDirectory.appendingPathComponent("castor-download-\(UUID().uuidString)")
}

@Test func downloadConnectionFailureBeforeHeadersSurfacesTheNetworkError() async throws {
    let server = try LocalHTTPServer { client, _ in
        // End the connection without any HTTP response headers.
        shutdown(client, SHUT_RDWR)
    }
    defer { server.stop() }
    let destination = downloadDestination()
    defer { try? FileManager.default.removeItem(at: destination) }
    do {
        try await DesktopInstaller.download(server.url, to: destination)
        Issue.record("A connection closed before headers must not succeed")
    } catch let error as URLError {
        #expect(error.code != .cancelled)
    } catch {
        Issue.record("Expected the underlying URLError, got \(error)")
    }
}

@Test func downloadHTTPErrorStatusIsReportedNotCancellation() async throws {
    let server = try LocalHTTPServer { client, _ in
        var request = [UInt8](repeating: 0, count: 1024)
        _ = recv(client, &request, request.count, 0)
        let response = Array("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".utf8)
        _ = response.withUnsafeBytes { send(client, $0.baseAddress, $0.count, 0) }
        Thread.sleep(forTimeInterval: 0.05)
    }
    defer { server.stop() }
    let destination = downloadDestination()
    defer { try? FileManager.default.removeItem(at: destination) }
    do {
        try await DesktopInstaller.download(server.url, to: destination)
        Issue.record("HTTP 404 must not succeed")
    } catch DesktopInstaller.InstallError.downloadFailed(let status) {
        #expect(status == 404)
    } catch {
        Issue.record("Expected downloadFailed(404), got \(error)")
    }
}

@Test func downloadCancellationBeforeHeadersIsCancellationError() async throws {
    let receivedRequest = DispatchSemaphore(value: 0)
    let server = try LocalHTTPServer { client, server in
        var request = [UInt8](repeating: 0, count: 1024)
        _ = recv(client, &request, request.count, 0)
        receivedRequest.signal()
        while !server.isStopped { Thread.sleep(forTimeInterval: 0.01) }
    }
    defer { server.stop() }
    let destination = downloadDestination()
    defer { try? FileManager.default.removeItem(at: destination) }
    let job = Task { try await DesktopInstaller.download(server.url, to: destination) }
    for _ in 0..<200 {
        if receivedRequest.wait(timeout: .now()) == .success { break }
        try await Task.sleep(for: .milliseconds(10))
    }
    job.cancel()
    do {
        try await job.value
        Issue.record("A cancelled download must not succeed")
    } catch is CancellationError {
        // The cancellation is reported as CancellationError, not HTTP 0.
    } catch {
        Issue.record("Expected CancellationError, got \(error)")
    }
}
#endif
