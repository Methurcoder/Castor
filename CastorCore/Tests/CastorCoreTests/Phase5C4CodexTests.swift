#if CASTOR_RUST_CORE
import ArilsCore
import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif
#if canImport(CryptoKit)
import CryptoKit
#endif
#if canImport(Darwin)
import Darwin
#elseif canImport(Glibc)
import Glibc
#endif
import Testing
@testable import CastorCore
#if !os(Windows)

private func codexCounts() -> (rust: Int, fallback: Int) {
    var rust = 0
    var fallback = 0
    for line in RustCoreActivity.lines() where line.hasPrefix("rust-core: codexServer ") {
        let parts = line.split(separator: " ")
        for part in parts {
            if part.hasPrefix("rust=") { rust = Int(part.dropFirst(5)) ?? 0 }
            if part.hasPrefix("fallback=") { fallback = Int(part.dropFirst(9)) ?? 0 }
        }
    }
    return (rust, fallback)
}

/// Loopback fake readyz HTTP server plus a minimal RFC 6455 WebSocket
/// endpoint for the Codex Rust-path tests. Server frames are unmasked;
/// client frames are read and validated as masked.
private nonisolated final class CodexFakeConnection: @unchecked Sendable {
    private let fd: Int32
    private let condition = NSCondition()
    private var lock: NSCondition { condition }
    /// Held while sending, so the descriptor cannot be closed (and its number
    /// reused by another test) in the middle of a write.
    private let sending = NSLock()
    private var socketOpen = true
    private var storedMessages: [String] = []
    private var control: [(UInt8, [UInt8])] = []
    private var closedFlag = false
    private var protocolViolation = false

    init(fd: Int32) {
        self.fd = fd
    }

    var messages: [String] {
        lock.lock(); defer { lock.unlock() }
        return storedMessages
    }

    var controlFrames: [(UInt8, [UInt8])] {
        lock.lock(); defer { lock.unlock() }
        return control
    }

    var sawProtocolViolation: Bool {
        lock.lock(); defer { lock.unlock() }
        return protocolViolation
    }

    func markClosed() {
        lock.lock(); closedFlag = true; condition.broadcast(); lock.unlock()
    }

    var isClosed: Bool {
        lock.lock(); defer { lock.unlock() }
        return closedFlag
    }

    func waitForMessage(containing needle: String, timeout: TimeInterval = 3) -> Bool {
        let deadline = Date().addingTimeInterval(timeout)
        condition.lock()
        defer { condition.unlock() }
        while !storedMessages.contains(where: { $0.contains(needle) }) && !closedFlag && Date() < deadline {
            if !condition.wait(until: deadline) { break }
        }
        return storedMessages.contains(where: { $0.contains(needle) })
    }

    func parsedMessages() -> [[String: Any]] {
        messages.compactMap {
            try? JSONSerialization.jsonObject(with: Data($0.utf8)) as? [String: Any]
        }
    }

    func methodCount(_ method: String) -> Int {
        parsedMessages().filter { ($0["method"] as? String) == method }.count
    }

    func waitForMethod(_ method: String, timeout: TimeInterval = 3) -> Bool {
        let deadline = Date().addingTimeInterval(timeout)
        while Date() < deadline {
            if methodCount(method) > 0 { return true }
            Thread.sleep(forTimeInterval: 0.01)
        }
        return methodCount(method) > 0
    }

    func waitForControl(opcode: UInt8, payload: String? = nil, timeout: TimeInterval = 3) -> Bool {
        let deadline = Date().addingTimeInterval(timeout)
        condition.lock()
        defer { condition.unlock() }
        while true {
            let found = control.contains { frame in
                frame.0 == opcode && (payload == nil || String(decoding: frame.1, as: UTF8.self) == payload)
            }
            if found { return true }
            if closedFlag || Date() >= deadline { return false }
            if !condition.wait(until: deadline) { return false }
        }
    }

    private static func sendAll(_ fd: Int32, _ bytes: [UInt8]) -> Bool {
        bytes.withUnsafeBytes { raw -> Bool in
            guard let base = raw.baseAddress else { return true }
            var sent = 0
            while sent < raw.count {
                let count = send(fd, base.advanced(by: sent), raw.count - sent, 0)
                if count <= 0 { return false }
                sent += count
            }
            return true
        }
    }

    @discardableResult
    func writeFrame(
        opcode: UInt8,
        payload: [UInt8],
        fin: Bool = true,
        masked: Bool = false,
        reservedBits: UInt8 = 0
    ) -> Bool {
        var frame: [UInt8] = []
        frame.append((fin ? 0x80 : 0) | ((reservedBits & 0x07) << 4) | (opcode & 0x0F))
        let maskBit: UInt8 = masked ? 0x80 : 0
        if payload.count < 126 {
            frame.append(maskBit | UInt8(payload.count))
        } else if payload.count <= 0xFFFF {
            frame.append(maskBit | 126)
            let length = UInt16(payload.count)
            frame.append(UInt8(length >> 8)); frame.append(UInt8(length & 0xFF))
        } else {
            frame.append(maskBit | 127)
            let length = UInt64(payload.count)
            for shift in stride(from: 56, through: 0, by: -8) {
                frame.append(UInt8((length >> UInt64(shift)) & 0xFF))
            }
        }
        if masked {
            let mask: [UInt8] = [0x11, 0x22, 0x33, 0x44]
            frame += mask
            for (index, byte) in payload.enumerated() {
                frame.append(byte ^ mask[index % 4])
            }
        } else {
            frame += payload
        }
        sending.lock()
        defer { sending.unlock() }
        guard socketOpen else { return false }
        return Self.sendAll(fd, frame)
    }

    func sendText(_ text: String, fragmented: Bool = false, pingBetween: Bool = false) {
        let bytes = Array(text.utf8)
        if !fragmented {
            _ = writeFrame(opcode: 0x01, payload: bytes)
            return
        }
        let third = max(1, bytes.count / 3)
        let first = Array(bytes[..<min(third, bytes.count)])
        let second = Array(bytes[min(third, bytes.count)..<min(2 * third, bytes.count)])
        let thirdPart = Array(bytes[min(2 * third, bytes.count)...])
        _ = writeFrame(opcode: 0x01, payload: first, fin: false)
        if pingBetween { _ = writeFrame(opcode: 0x09, payload: Array("p".utf8)) }
        _ = writeFrame(opcode: 0x00, payload: second, fin: false)
        if pingBetween { _ = writeFrame(opcode: 0x09, payload: Array("q".utf8)) }
        _ = writeFrame(opcode: 0x00, payload: thirdPart, fin: true)
    }

    func sendJSON(_ object: Any) {
        guard let data = try? JSONSerialization.data(withJSONObject: object) else { return }
        sendText(String(decoding: data, as: UTF8.self))
    }

    func sendPing(_ payload: String) {
        _ = writeFrame(opcode: 0x09, payload: Array(payload.utf8))
    }

    func sendClose(code: UInt16 = 1000, reason: String = "") {
        var payload: [UInt8] = [UInt8(code >> 8), UInt8(code & 0xFF)]
        payload += Array(reason.utf8)
        _ = writeFrame(opcode: 0x08, payload: payload)
    }

    /// Ends the connection from any thread. The handler thread wakes up and
    /// closes the descriptor, exactly once, in `releaseSocket`.
    func closeSocket() {
        lock.lock()
        if socketOpen { shutdown(fd, SHUT_RDWR) }
        lock.unlock()
        markClosed()
    }

    func releaseSocket() {
        markClosed()
        sending.lock()
        lock.lock()
        if socketOpen { close(fd) }
        socketOpen = false
        lock.unlock()
        sending.unlock()
    }

    private func readExact(_ count: Int, deadline: Date) -> [UInt8]? {
        if count == 0 { return [] }
        var out: [UInt8] = []
        out.reserveCapacity(count)
        var buffer = [UInt8](repeating: 0, count: 4096)
        while out.count < count {
            if isClosed || Date() >= deadline { return nil }
            let want = min(buffer.count, count - out.count)
            let got = buffer.withUnsafeMutableBytes { raw in
                recv(fd, raw.baseAddress, want, 0)
            }
            if got <= 0 {
                if got < 0 && (errno == EAGAIN || errno == EWOULDBLOCK || errno == EINTR) {
                    if Date() >= deadline { return nil }
                    continue
                }
                return nil
            }
            out.append(contentsOf: buffer[0..<got])
        }
        return out
    }

    private func readFrame(deadline: Date) -> (fin: Bool, opcode: UInt8, payload: [UInt8])? {
        guard let head = readExact(2, deadline: deadline) else { return nil }
        let fin = head[0] & 0x80 != 0
        if head[0] & 0x70 != 0 {
            lock.lock(); protocolViolation = true; lock.unlock()
        }
        let opcode = head[0] & 0x0F
        let masked = head[1] & 0x80 != 0
        if !masked {
            lock.lock(); protocolViolation = true; lock.unlock()
        }
        var length = UInt64(head[1] & 0x7F)
        if length == 126 {
            guard let ext = readExact(2, deadline: deadline) else { return nil }
            length = (UInt64(ext[0]) << 8) | UInt64(ext[1])
        } else if length == 127 {
            guard let ext = readExact(8, deadline: deadline) else { return nil }
            var value: UInt64 = 0
            for byte in ext { value = (value << 8) | UInt64(byte) }
            length = value
        }
        guard length <= 2_000_000 else { return nil }
        var mask: [UInt8] = []
        if masked {
            guard let readMask = readExact(4, deadline: deadline) else { return nil }
            mask = readMask
        }
        var payload: [UInt8] = []
        if length > 0 {
            guard let readPayload = readExact(Int(length), deadline: deadline) else { return nil }
            payload = readPayload
            if masked {
                for index in payload.indices { payload[index] ^= mask[index % 4] }
            }
        }
        return (fin, opcode, payload)
    }

    /// Reads one complete JSON text message, skipping and recording control
    /// frames. Returns nil on close or timeout.
    func readJSON(deadline: Date = Date().addingTimeInterval(60)) -> [String: Any]? {
        var messageBytes: [UInt8] = []
        var inMessage = false
        var messageOpcode: UInt8 = 0
        while Date() < deadline, !isClosed {
            guard let frame = readFrame(deadline: deadline) else { return nil }
            switch frame.opcode {
            case 0x8:
                return nil
            case 0x9, 0xA:
                lock.lock()
                control.append((frame.opcode, frame.payload))
                condition.broadcast()
                lock.unlock()
                if frame.opcode == 0x9 {
                    _ = writeFrame(opcode: 0xA, payload: frame.payload)
                }
                continue
            case 0x1, 0x2:
                if inMessage { return nil }
                messageBytes = frame.payload
                messageOpcode = frame.opcode
                inMessage = true
            case 0x0:
                if !inMessage { return nil }
                messageBytes += frame.payload
            default:
                return nil
            }
            if frame.fin {
                guard inMessage else { return nil }
                _ = messageOpcode
                let text = String(decoding: messageBytes, as: UTF8.self)
                lock.lock()
                storedMessages.append(text)
                condition.broadcast()
                lock.unlock()
                guard let object = try? JSONSerialization.jsonObject(with: Data(text.utf8)) as? [String: Any] else {
                    return nil
                }
                return object
            }
        }
        return nil
    }
}

private nonisolated final class CodexFakeServer: @unchecked Sendable {
    let port: UInt16
    private let descriptor: Int32
    private let lock = NSLock()
    private let condition = NSCondition()
    private var stopped = false
    private var acceptFinished = false
    private var activeHandlers = 0
    private var finishedFlag = false
    private let finished = DispatchSemaphore(value: 0)
    private let listenerClosed = DispatchSemaphore(value: 0)
    private var openConnections: [CodexFakeConnection] = []
    private var storedPaths: [String] = []
    /// Runs before the /readyz reply, to hold it.
    var beforeReadyzReply: (@Sendable () -> Void)?
    var readyzRedirect = false
    var readyzStatus = 200
    var rejectUpgradeStatus: Int?
    var wrongAccept = false
    var extraExtension: String?
    var onConnection: (@Sendable (CodexFakeConnection) -> Void)?

    init() {
        #if canImport(Darwin)
        let streamType = SOCK_STREAM
        #else
        let streamType = Int32(SOCK_STREAM.rawValue)
        #endif
        let fd = socket(AF_INET, streamType, 0)
        precondition(fd >= 0)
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
        precondition(bound == 0)
        precondition(listen(fd, 16) == 0)
        var actual = sockaddr_in()
        var length = socklen_t(MemoryLayout<sockaddr_in>.size)
        _ = withUnsafeMutablePointer(to: &actual) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { getsockname(fd, $0, &length) }
        }
        port = UInt16(bigEndian: actual.sin_port)
        descriptor = fd
        let thread = Thread { [weak self] in
            guard let self else { return }
            while !self.isStopped {
                var pollDescriptor = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
                let ready = poll(&pollDescriptor, 1, 20)
                if ready <= 0 { continue }
                var clientAddress = sockaddr_in()
                var clientLength = socklen_t(MemoryLayout<sockaddr_in>.size)
                let client = withUnsafeMutablePointer(to: &clientAddress) {
                    $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                        accept(self.descriptor, $0, &clientLength)
                    }
                }
                if client < 0 { continue }
                #if canImport(Darwin)
                var noPipe: Int32 = 1
                setsockopt(client, SOL_SOCKET, SO_NOSIGPIPE, &noPipe, socklen_t(MemoryLayout<Int32>.size))
                #endif
                var timeout = timeval(tv_sec: 0, tv_usec: 150_000)
                setsockopt(client, SOL_SOCKET, SO_RCVTIMEO, &timeout, socklen_t(MemoryLayout<timeval>.size))
                self.lock.lock()
                self.activeHandlers += 1
                self.lock.unlock()
                let worker = Thread { [weak self] in
                    self?.handle(client: client)
                    self?.handlerFinished()
                }
                worker.start()
            }
            // Only this thread uses the listener, so only it closes it.
            close(fd)
            self.listenerClosed.signal()
            self.lock.lock()
            self.acceptFinished = true
            let done = self.activeHandlers == 0 && !self.finishedFlag
            if done { self.finishedFlag = true }
            self.lock.unlock()
            if done { self.finished.signal() }
        }
        thread.start()
    }

    private var isStopped: Bool {
        lock.lock(); defer { lock.unlock() }
        return stopped
    }

    var paths: [String] {
        condition.lock(); defer { condition.unlock() }
        return storedPaths
    }

    private func recordPath(_ path: String) {
        condition.lock()
        storedPaths.append(path)
        condition.broadcast()
        condition.unlock()
    }

    func waitForPath(_ needle: String, timeout: TimeInterval = 3) -> Bool {
        let deadline = Date().addingTimeInterval(timeout)
        condition.lock()
        defer { condition.unlock() }
        while !storedPaths.contains(where: { $0.contains(needle) }) && !stopped && Date() < deadline {
            if !condition.wait(until: deadline) { break }
        }
        return storedPaths.contains(where: { $0.contains(needle) })
    }

    func latestConnection() -> CodexFakeConnection? {
        lock.lock(); defer { lock.unlock() }
        return openConnections.last
    }

    func allConnections() -> [CodexFakeConnection] {
        lock.lock(); defer { lock.unlock() }
        return openConnections
    }

    private func handle(client: Int32) {
        let request = Self.readRequest(client)
        let firstLine = request.split(separator: "\r\n").first.map(String.init) ?? ""
        let parts = firstLine.split(separator: " ")
        let path = parts.count > 1 ? String(parts[1]) : "/"
        recordPath(path)
        let lower = request.lowercased()
        if lower.contains("upgrade: websocket") {
            guard let keyLine = request.split(separator: "\r\n").first(where: {
                $0.lowercased().hasPrefix("sec-websocket-key:")
            }) else { close(client); return }
            let key = keyLine.split(separator: ":", maxSplits: 1).last?
                .trimmingCharacters(in: .whitespaces) ?? ""
            if let status = rejectUpgradeStatus {
                Self.writeHTTP(client, status: status, body: "")
                close(client)
                return
            }
            let accept = wrongAccept ? "AAAA" : Self.acceptValue(for: key)
            var head = "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: \(accept)\r\n"
            if let extraExtension { head += "Sec-WebSocket-Extensions: \(extraExtension)\r\n" }
            head += "\r\n"
            _ = head.withCString { _ in
                CodexFakeConnection.sendRaw(client, Array(head.utf8))
            }
            let connection = CodexFakeConnection(fd: client)
            lock.lock()
            openConnections.append(connection)
            lock.unlock()
            onConnection?(connection)
            connection.releaseSocket()
            return
        }
        // Plain HTTP probe (/readyz).
        beforeReadyzReply?()
        if readyzRedirect {
            let response = "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:\(port)/redirected\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            _ = CodexFakeConnection.sendRaw(client, Array(response.utf8))
        } else {
            Self.writeHTTP(client, status: readyzStatus, body: "{}")
        }
        close(client)
    }

    private static func readRequest(_ client: Int32) -> String {
        var data = Data()
        var buffer = [UInt8](repeating: 0, count: 4096)
        // The client may connect well before it sends on a busy machine.
        let deadline = Date().addingTimeInterval(20)
        while Date() < deadline {
            let count = buffer.withUnsafeMutableBytes { raw in
                recv(client, raw.baseAddress, raw.count, 0)
            }
            if count < 0 && (errno == EAGAIN || errno == EWOULDBLOCK || errno == EINTR) { continue }
            if count <= 0 { break }
            data.append(contentsOf: buffer[0..<count])
            if data.range(of: Data("\r\n\r\n".utf8)) != nil { break }
        }
        return String(decoding: data, as: UTF8.self)
    }

    private static func writeHTTP(_ client: Int32, status: Int, body: String) {
        let response = "HTTP/1.1 \(status) OK\r\nContent-Type: application/json\r\nContent-Length: \(body.utf8.count)\r\nConnection: close\r\n\r\n\(body)"
        _ = CodexFakeConnection.sendRaw(client, Array(response.utf8))
    }

    private static func acceptValue(for key: String) -> String {
        #if canImport(CryptoKit)
        let combined = key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
        let digest = Insecure.SHA1.hash(data: Data(combined.utf8))
        return Data(digest).base64EncodedString()
        #else
        return ""
        #endif
    }

    private func handlerFinished() {
        lock.lock()
        activeHandlers -= 1
        let done = acceptFinished && activeHandlers == 0 && !finishedFlag
        if done { finishedFlag = true }
        lock.unlock()
        if done { finished.signal() }
    }

    func stop() {
        lock.lock()
        let wasStopped = stopped
        stopped = true
        let connections = openConnections
        lock.unlock()
        if !wasStopped { _ = listenerClosed.wait(timeout: .now() + 2) }
        for connection in connections { connection.closeSocket() }
        condition.lock()
        condition.broadcast()
        condition.unlock()
        Thread.sleep(forTimeInterval: 0.05)
        lock.lock()
        let done = acceptFinished && activeHandlers == 0 && !finishedFlag
        if done { finishedFlag = true }
        lock.unlock()
        if done { finished.signal() }
    }

    func wait() {
        _ = finished.wait(timeout: .now() + 6)
    }
}

extension CodexFakeConnection {
    fileprivate nonisolated static func sendRaw(_ fd: Int32, _ bytes: [UInt8]) -> Bool {
        bytes.withUnsafeBytes { raw -> Bool in
            guard let base = raw.baseAddress else { return true }
            var sent = 0
            while sent < raw.count {
                let count = send(fd, base.advanced(by: sent), raw.count - sent, 0)
                if count <= 0 { return false }
                sent += count
            }
            return true
        }
    }
}

/// Scripted Codex app-server responder used by the Rust-path tests.
private nonisolated final class CodexDriver: @unchecked Sendable {
    let connection: CodexFakeConnection
    private var turnCount = 0
    private let lock = NSLock()
    var onTurnStart: (@Sendable (CodexDriver, String) -> Void)?
    var onReply: (@Sendable (CodexDriver, [String: Any]) -> Void)?

    init(_ connection: CodexFakeConnection) {
        self.connection = connection
    }

    func run() {
        while let object = connection.readJSON() {
            if let method = object["method"] as? String {
                guard let id = object["id"] else { continue }
                switch method {
                case "initialize":
                    connection.sendJSON(["id": id, "result": ["userAgent": "x"]])
                case "modelProvider/capabilities/read":
                    connection.sendJSON(["id": id, "result": ["imageGeneration": true]])
                case "config/read":
                    connection.sendJSON(["id": id, "result": ["config": ["model": "gpt-a"]]])
                case "model/list":
                    connection.sendJSON(["id": id, "result": ["data": [["model": "gpt-a", "isDefault": true]]]])
                case "thread/start":
                    connection.sendJSON(["id": id, "result": ["thread": ["id": "thread-1"]]])
                case "turn/start":
                    lock.lock()
                    let name = "turn-\(turnCount)"
                    turnCount += 1
                    lock.unlock()
                    connection.sendJSON(["id": id, "result": ["turn": ["id": name]]])
                    Thread.sleep(forTimeInterval: 0.004)
                    onTurnStart?(self, name)
                case "turn/interrupt":
                    connection.sendJSON(["id": id, "result": [:]])
                default:
                    connection.sendJSON(["id": id, "result": [:]])
                }
            } else if object["id"] != nil {
                onReply?(self, object)
            }
        }
    }
}

private nonisolated final class CodexEventFlags: @unchecked Sendable {
    private let lock = NSLock()
    private var flags: Set<String> = []
    func set(_ name: String) {
        lock.lock(); flags.insert(name); lock.unlock()
    }
    func contains(_ name: String) -> Bool {
        lock.lock(); defer { lock.unlock() }
        return flags.contains(name)
    }
}

private nonisolated final class CodexItemBox: @unchecked Sendable {
    private let lock = NSLock()
    private var items: [String] = []
    private var request: CodexApprovalRequest?
    func append(_ text: String) {
        lock.lock(); items.append(text); lock.unlock()
    }
    var all: [String] {
        lock.lock(); defer { lock.unlock() }
        return items
    }
    func setRequest(_ value: CodexApprovalRequest) {
        lock.lock(); request = value; lock.unlock()
    }
    var storedRequest: CodexApprovalRequest? {
        lock.lock(); defer { lock.unlock() }
        return request
    }
}

@Suite(.serialized)
struct Phase5C4CodexRustTests {
    @Test func codexRustTurnConnectsAndStreamsWithCorrectRequests() async throws {
        let server = CodexFakeServer()
        server.onConnection = { connection in
            let runner = CodexDriver(connection)
            runner.onTurnStart = { driverConnection, name in
                driverConnection.connection.sendJSON(["method": "turn/started", "params": ["turn": ["id": name]]])
                driverConnection.connection.sendJSON(["method": "item/agentMessage/delta", "params": ["turnId": name, "delta": "Hel"]])
                driverConnection.connection.sendJSON(["method": "item/agentMessage/delta", "params": ["turnId": name, "delta": "lo"]])
                driverConnection.connection.sendJSON(["method": "item/completed", "params": ["turnId": name, "item": ["type": "agentMessage", "phase": "final_answer", "text": "Final"]]])
                driverConnection.connection.sendJSON(["method": "turn/completed", "params": ["turn": ["id": name, "status": "completed"]]])
            }
            runner.run()
        }
        defer { server.stop(); server.wait() }
        let before = codexCounts()
        let session = CodexAppServerSession()
        let statuses = CodexItemBox()
        let deltas = CodexItemBox()
        let result = try await session.send(
            prompt: "hello", serverURL: "ws://127.0.0.1:\(server.port)",
            workspacePath: "/tmp", personalityInstruction: "p",
            onDelta: { deltas.append($0) }, onStatus: { statuses.append($0) }, onApproval: { _ in }
        )
        #expect(result == "Final")
        #expect(statuses.all.contains("Connecting to Codex App Server..."))
        #expect(statuses.all.contains("Connected to Codex."))
        #expect(statuses.all.contains("Codex is working..."))
        #expect(statuses.all.contains("Codex is thinking..."))
        #expect(deltas.all == ["Hel", "Hello", "Final"])
        let connection = server.latestConnection()
        #expect(connection?.waitForMessage(containing: "\"method\":\"initialize\"") == true)
        #expect(connection?.sawProtocolViolation == false)
        #expect(server.waitForPath("/readyz"))
        let messages = connection?.messages ?? []
        #expect(connection?.methodCount("initialized") == 1)
        #expect(connection?.methodCount("config/read") == 1)
        #expect(connection?.methodCount("model/list") == 1)
        #expect(connection?.methodCount("thread/start") == 1)
        #expect(connection?.methodCount("turn/start") == 1)
        #expect(connection?.methodCount("initialize") == 1)
        _ = messages
        #if DEBUG || CASTOR_RUST_COMPARE
        let after = codexCounts()
        if CodexBridgeTransport.usesRust(url: URL(string: "ws://127.0.0.1:\(server.port)")!, serviceProbeIsDefault: true) {
            #expect(after.rust > before.rust)
            #expect(after.fallback == before.fallback)
        }
        #endif
    }

    @Test func codexRustApprovalWaitsForExplicitMatchingAction() async throws {
        let server = CodexFakeServer()
        let flags = CodexEventFlags()
        let approvals = CodexItemBox()
        server.onConnection = { connection in
            let runner = CodexDriver(connection)
            runner.onTurnStart = { driver, name in
                driver.connection.sendJSON(["method": "turn/started", "params": ["turn": ["id": name]]])
                driver.connection.sendJSON([
                    "id": 500, "method": "item/commandExecution/requestApproval",
                    "params": ["command": "ls", "cwd": "/tmp", "reason": "見る"]
                ])
            }
            runner.onReply = { driver, reply in
                if let id = reply["id"] as? Int, id == 500,
                   let result = reply["result"] as? [String: Any] {
                    flags.set("reply-decision-\(result["decision"] as? String ?? "")")
                    driver.connection.sendJSON([
                        "method": "turn/completed",
                        "params": ["turn": ["id": "turn-0", "status": "completed"]]
                    ])
                } else {
                    flags.set("unexpected-reply")
                }
            }
            runner.run()
        }
        defer { server.stop(); server.wait() }
        let session = CodexAppServerSession()
        let statuses = CodexItemBox()
        let task = Task { @MainActor in
            try await session.send(
                prompt: "hello", serverURL: "ws://127.0.0.1:\(server.port)",
                workspacePath: "/tmp", personalityInstruction: "p",
                onDelta: { _ in }, onStatus: { statuses.append($0) },
                onApproval: { request in
                    guard let request else {
                        statuses.append("no approval")
                        return
                    }
                    approvals.setRequest(request)
                    approvals.append("approval \(request.requestID) \(request.kind) \(request.title) \(request.detail) \(request.requestedPermissions?.formattedForDisplay ?? "nil")")
                    Task { @MainActor in
                        // A different UI request object (new id) is a no-op.
                        let other = CodexApprovalRequest(
                            requestID: request.requestID, kind: request.kind,
                            title: request.title, detail: request.detail,
                            requestedPermissions: request.requestedPermissions)
                        do {
                            try await session.resolveApproval(other, approved: false)
                            approvals.append("other-ignored")
                        } catch { approvals.append("other-error \(error)") }
                        try? await Task.sleep(for: .milliseconds(120))
                        approvals.append("replied-before \(server.latestConnection()?.messages.filter { $0.contains("\"id\":500") && !$0.contains("\"method\"") }.count ?? -1)")
                        do {
                            try await session.resolveApproval(request, approved: true)
                            approvals.append("answered")
                        } catch { approvals.append("resolve-error \(error)") }
                    }
                }
            )
        }
        let result = try await task.value
        #expect(result == "")
        let deadline = Date().addingTimeInterval(3)
        while !flags.contains("reply-decision-accept") && Date() < deadline {
            try? await Task.sleep(for: .milliseconds(10))
        }
        let request = approvals.storedRequest
        #expect(request?.requestID == .number(500))
        #expect(request?.kind == .command)
        #expect(request?.title == "Allow this command?")
        #expect(request?.detail == "ls\nin /tmp\n見る")
        #expect(approvals.all.contains("other-ignored"))
        #expect(approvals.all.contains("replied-before 0"))
        #expect(approvals.all.contains("answered"))
        #expect(statuses.all.contains("Waiting for your approval..."))
        #expect(statuses.all.contains("Approved. Codex is continuing..."))
        #expect(flags.contains("reply-decision-accept"))
        #expect(session.pendingApproval == nil)
        let replies = server.latestConnection()?.messages.filter {
            $0.contains("\"id\":500") && !$0.contains("\"method\"")
        } ?? []
        #expect(replies.count == 1)
        #expect(replies.first?.contains("\"decision\":\"accept\"") == true)
    }

    @Test func codexRustUnknownRequestGetsMinus32601AndMalformedMessageDisconnects() async throws {
        // Unknown server request: reply with -32601, then complete the turn.
        let server = CodexFakeServer()
        server.onConnection = { connection in
            let runner = CodexDriver(connection)
            runner.onTurnStart = { driver, name in
                driver.connection.sendJSON(["method": "turn/started", "params": ["turn": ["id": name]]])
                driver.connection.sendJSON(["id": 901, "method": "account/login", "params": [:]])
                Task.detached {
                    let reply = driver.connection.waitForMessage(containing: "\"id\":901", timeout: 2)
                    if reply {
                        driver.connection.sendJSON([
                            "method": "turn/completed",
                            "params": ["turn": ["id": name, "status": "completed"]]
                        ])
                    }
                }
            }
            runner.run()
        }
        defer { server.stop(); server.wait() }
        let session = CodexAppServerSession()
        let result = try await session.send(
            prompt: "hello", serverURL: "ws://127.0.0.1:\(server.port)",
            workspacePath: "/tmp", personalityInstruction: "p",
            onDelta: { _ in }, onStatus: { _ in }, onApproval: { _ in }
        )
        #expect(result == "")
        let connection = server.latestConnection()
        let reply = connection?.messages.first { $0.contains("\"id\":901") && !$0.contains("\"method\"") } ?? ""
        #expect(reply.contains("\"code\":-32601"))
        #expect(reply.contains("Castor does not support this Codex request yet."))

        // A malformed JSON message disconnects the session.
        let malformed = CodexFakeServer()
        malformed.onConnection = { connection in
            let runner = CodexDriver(connection)
            runner.onTurnStart = { driver, _ in
                driver.connection.sendText("{broken not json")
            }
            runner.run()
        }
        defer { malformed.stop(); malformed.wait() }
        let badSession = CodexAppServerSession()
        do {
            _ = try await badSession.send(
                prompt: "hello", serverURL: "ws://127.0.0.1:\(malformed.port)",
                workspacePath: "/tmp", personalityInstruction: "p",
                onDelta: { _ in }, onStatus: { _ in }, onApproval: { _ in }
            )
            Issue.record("expected disconnected error")
        } catch let error as CodexAppServerError {
            guard case .disconnected = error else {
                Issue.record("unexpected error \(error)")
                return
            }
        } catch {
            Issue.record("unexpected error \(error)")
        }
        #if DEBUG || CASTOR_RUST_COMPARE
        let counts = codexCounts()
        if CodexBridgeTransport.usesRust(url: URL(string: "ws://127.0.0.1:\(malformed.port)")!, serviceProbeIsDefault: true) {
            #expect(counts.fallback == 0)
        }
        #endif
    }

    @Test func codexRustCancellationInterruptsTurnAnswersApprovalAndDropsLateMessages() async throws {
        let server = CodexFakeServer()
        let flags = CodexEventFlags()
        let session = CodexAppServerSession()
        let turnCounter = CodexItemBox()
        let statuses = CodexItemBox()
        let deltas = CodexItemBox()
        server.onConnection = { connection in
            let runner = CodexDriver(connection)
            runner.onTurnStart = { driver, name in
                turnCounter.append(name)
                driver.connection.sendJSON(["method": "turn/started", "params": ["turn": ["id": name]]])
                if name == "turn-0" {
                    driver.connection.sendJSON(["method": "item/agentMessage/delta", "params": ["turnId": name, "delta": "partial"]])
                    driver.connection.sendJSON([
                        "id": 777, "method": "item/fileChange/requestApproval",
                        "params": ["reason": "edit files"]
                    ])
                } else {
                    // Late notifications from the cancelled turn must be ignored.
                    driver.connection.sendJSON(["method": "item/agentMessage/delta", "params": ["turnId": "turn-0", "delta": "STALE"]])
                    driver.connection.sendJSON(["method": "turn/completed", "params": ["turn": ["id": "turn-0", "status": "completed"]]])
                    driver.connection.sendJSON(["method": "item/agentMessage/delta", "params": ["turnId": name, "delta": "fresh"]])
                    driver.connection.sendJSON(["method": "turn/completed", "params": ["turn": ["id": name, "status": "completed"]]])
                }
            }
            runner.onReply = { _, reply in
                if let id = reply["id"] as? Int, id == 777 {
                    let result = reply["result"] as? [String: Any]
                    flags.set("approval-cancel-\(result?["decision"] as? String ?? "")")
                } else if reply["id"] != nil, reply["method"] == nil, reply["error"] == nil {
                    flags.set("unexpected-reply")
                }
            }
            runner.run()
        }
        defer { server.stop(); server.wait() }
        let first = Task { @MainActor in
            try await session.send(
                prompt: "first", serverURL: "ws://127.0.0.1:\(server.port)",
                workspacePath: "/tmp", personalityInstruction: "p",
                onDelta: { _ in }, onStatus: { statuses.append($0) }, onApproval: { _ in }
            )
        }
        let deadline = Date().addingTimeInterval(3)
        while session.pendingApproval == nil && Date() < deadline {
            try? await Task.sleep(for: .milliseconds(10))
        }
        #expect(session.pendingApproval != nil)
        let cancelledAt = Date()
        first.cancel()
        let error: Error? = await {
            do {
                _ = try await first.value
                return nil
            } catch {
                return error
            }
        }()
        #expect(Date().timeIntervalSince(cancelledAt) < 1.0)
        #expect(error is CancellationError)
        let connection = server.latestConnection()
        let interruptDeadline = Date().addingTimeInterval(2)
        while !(connection?.parsedMessages().contains(where: {
            ($0["method"] as? String) == "turn/interrupt"
                && (($0["params"] as? [String: Any])?["turnId"] as? String) == "turn-0"
        }) ?? false) && Date() < interruptDeadline {
            try? await Task.sleep(for: .milliseconds(10))
        }
        #expect(flags.contains("approval-cancel-cancel"))
        #expect(connection?.parsedMessages().contains(where: {
            ($0["method"] as? String) == "turn/interrupt"
                && (($0["params"] as? [String: Any])?["turnId"] as? String) == "turn-0"
        }) == true)
        #expect(!flags.contains("unexpected-reply"))

        // Second turn on the same session: stale turn-0 notifications stay out.
        let result = try await session.send(
            prompt: "second", serverURL: "ws://127.0.0.1:\(server.port)",
            workspacePath: "/tmp", personalityInstruction: "p",
            onDelta: { deltas.append($0) }, onStatus: { _ in }, onApproval: { _ in }
        )
        #expect(result == "fresh")
        #expect(deltas.all == ["fresh"])
        #expect(turnCounter.all == ["turn-0", "turn-1"])
        #expect(connection?.sawProtocolViolation == false)
    }

    @Test func codexRustWebSocketFragmentPingAndLargeMessageAreAccepted() async throws {
        let server = CodexFakeServer()
        let large = String(repeating: "a", count: 1_048_600)
        server.onConnection = { connection in
            let runner = CodexDriver(connection)
            runner.onTurnStart = { driver, name in
                driver.connection.sendJSON(["method": "turn/started", "params": ["turn": ["id": name]]])
                let fragmented = "{\"method\":\"item/agentMessage/delta\",\"params\":{\"turnId\":\"\(name)\",\"delta\":\"Hi\"}}"
                driver.connection.sendText(fragmented, fragmented: true, pingBetween: true)
                driver.connection.sendJSON(["method": "item/agentMessage/delta", "params": ["turnId": name, "delta": large]])
                driver.connection.sendJSON(["method": "turn/completed", "params": ["turn": ["id": name, "status": "completed"]]])
            }
            runner.run()
        }
        defer { server.stop(); server.wait() }
        let session = CodexAppServerSession()
        let deltas = CodexItemBox()
        let result = try await session.send(
            prompt: "hello", serverURL: "ws://127.0.0.1:\(server.port)",
            workspacePath: "/tmp", personalityInstruction: "p",
            onDelta: { deltas.append($0) }, onStatus: { _ in }, onApproval: { _ in }
        )
        #expect(result.count == 1_048_602)
        #expect(result.hasSuffix(large))
        #expect(deltas.all.first == "Hi")
        let connection = server.latestConnection()
        #expect(connection?.waitForControl(opcode: 0x0A, payload: "p") == true)
        #expect(connection?.waitForControl(opcode: 0x0A, payload: "q") == true)
        #expect(connection?.sawProtocolViolation == false)
    }

    @Test func codexRustCancellationBeforeTurnStartResponseInterruptsReturnedTurn() async throws {
        let server = CodexFakeServer()
        let flags = CodexEventFlags()
        server.onConnection = { connection in
            var held: (id: Any, name: String)?
            while let object = connection.readJSON() {
                if let method = object["method"] as? String {
                    guard let id = object["id"] else { continue }
                    switch method {
                    case "initialize":
                        connection.sendJSON(["id": id, "result": ["userAgent": "x"]])
                    case "config/read":
                        connection.sendJSON(["id": id, "result": ["config": ["model": "gpt-a"]]])
                    case "model/list":
                        connection.sendJSON(["id": id, "result": ["data": [["model": "gpt-a", "isDefault": true]]]])
                    case "thread/start":
                        connection.sendJSON(["id": id, "result": ["thread": ["id": "thread-1"]]])
                    case "turn/start":
                        held = (id, "held-turn")
                        flags.set("turn-start-held")
                        Thread.sleep(forTimeInterval: 0.25)
                        if let pending = held {
                            held = nil
                            connection.sendJSON(["id": pending.id, "result": ["turn": ["id": pending.name]]])
                            connection.sendJSON(["method": "turn/started", "params": ["turn": ["id": pending.name]]])
                        }
                    case "turn/interrupt":
                        let params = object["params"] as? [String: Any] ?? [:]
                        flags.set("interrupt-\(params["turnId"] as? String ?? "")")
                        connection.sendJSON(["id": id, "result": [:]])
                    default:
                        connection.sendJSON(["id": id, "result": [:]])
                    }
                }
            }
        }
        defer { server.stop(); server.wait() }
        let session = CodexAppServerSession()
        let task = Task { @MainActor in
            try await session.send(
                prompt: "first", serverURL: "ws://127.0.0.1:\(server.port)",
                workspacePath: "/tmp", personalityInstruction: "p",
                onDelta: { _ in }, onStatus: { _ in }, onApproval: { _ in }
            )
        }
        let deadline = Date().addingTimeInterval(3)
        while !flags.contains("turn-start-held") && Date() < deadline {
            try? await Task.sleep(for: .milliseconds(10))
        }
        #expect(flags.contains("turn-start-held"))
        task.cancel()
        let error: Error? = await {
            do {
                _ = try await task.value
                return nil
            } catch {
                return error
            }
        }()
        #expect(error is CancellationError)
        let deadline2 = Date().addingTimeInterval(3)
        while !flags.contains("interrupt-held-turn") && Date() < deadline2 {
            try? await Task.sleep(for: .milliseconds(10))
        }
        #expect(flags.contains("interrupt-held-turn"))
        #expect(server.latestConnection()?.parsedMessages().contains(where: {
            ($0["method"] as? String) == "turn/interrupt"
                && (($0["params"] as? [String: Any])?["turnId"] as? String) == "held-turn"
        }) == true)
    }

    @Test func codexRustGenerateImageDecodesBase64Payload() async throws {
        let png = Data([137, 80, 78, 71, 13, 10, 26, 10]) + Data(repeating: 0x78, count: 16)
        let base64 = png.base64EncodedString()
        let server = CodexFakeServer()
        server.onConnection = { connection in
            let runner = CodexDriver(connection)
            runner.onTurnStart = { driver, name in
                driver.connection.sendJSON(["method": "turn/started", "params": ["turn": ["id": name]]])
                driver.connection.sendJSON([
                    "method": "item/completed",
                    "params": [
                        "turnId": name,
                        "item": [
                            "type": "imageGeneration",
                            "status": "completed",
                            "result": "data:image/png;base64," + base64
                        ]
                    ]
                ])
                driver.connection.sendJSON(["method": "turn/completed", "params": ["turn": ["id": name, "status": "completed"]]])
            }
            runner.run()
        }
        defer { server.stop(); server.wait() }
        let session = CodexAppServerSession()
        let statuses = CodexItemBox()
        let produced = try await session.generateImage(
            prompt: "p", serverURL: "ws://127.0.0.1:\(server.port)",
            workspacePath: "/tmp", localImagePath: "/tmp/a.png",
            onStatus: { statuses.append($0) }, onApproval: { _ in }
        )
        #expect(produced == png)
        #expect(statuses.all.contains("生成画像を確認しています…"))
        #expect(server.latestConnection()?.methodCount("modelProvider/capabilities/read") == 1)
    }

    @Test func codexRustRejectsNonLoopbackAndBadHandshakeWithoutFallback() async throws {
        #if canImport(CryptoKit)
        let urls = [
            "ws://127.0.0.1:1234",
            "ws://localhost:1234/x",
            "ws://[::1]:1234",
        ]
        for text in urls {
            #expect(CodexBridgeTransport.eligible(url: URL(string: text)!), "\(text)")
        }
        let rejected = [
            "wss://127.0.0.1:1234",
            "ws://localhost.evil.com:1234",
            "ws://127.0.0.1@evil.com:1234",
            "ws://[::ffff:127.0.0.1]:1234",
            "ws://127.0.0.2:1234",
            "ws://127.1:1234",
            "ws://0.0.0.0:1234",
            "ws://use:pass@127.0.0.1:1234",
            "ws://127.0.0.1:1234/#frag",
            "http://127.0.0.1:1234",
        ]
        for text in rejected {
            if let url = URL(string: text) {
                #expect(!CodexBridgeTransport.eligible(url: url), "\(text)")
            }
        }
        for text in ["ws://127.0.0.1:1234", "wss://localhost:4500/x"] {
            #expect(CodexAppServerSession.isAllowedServerURL(text))
        }
        for text in ["ws://evil.com", "http://127.0.0.1:1", "ws://127.0.0.1.evil.com", "ws://127.0.0.1@evil.com", ""] {
            #expect(!CodexAppServerSession.isAllowedServerURL(text), "\(text)")
        }

        // A wrong Sec-WebSocket-Accept is refused; no Swift fallback is counted.
        let server = CodexFakeServer()
        server.wrongAccept = true
        defer { server.stop(); server.wait() }
        let before = codexCounts()
        let session = CodexAppServerSession()
        do {
            _ = try await session.send(
                prompt: "hello", serverURL: "ws://127.0.0.1:\(server.port)",
                workspacePath: "/tmp", personalityInstruction: "p",
                onDelta: { _ in }, onStatus: { _ in }, onApproval: { _ in }
            )
            Issue.record("expected serverNotRunning for bad accept")
        } catch let error as CodexAppServerError {
            #expect(error == .serverNotRunning)
        } catch {
            Issue.record("unexpected error \(error)")
        }
        #if DEBUG || CASTOR_RUST_COMPARE
        let after = codexCounts()
        #expect(after.fallback == before.fallback)
        #endif

        // A server-selected WebSocket extension is also refused.
        let extensionServer = CodexFakeServer()
        extensionServer.extraExtension = "permessage-deflate"
        defer { extensionServer.stop(); extensionServer.wait() }
        let session2 = CodexAppServerSession()
        do {
            _ = try await session2.send(
                prompt: "hello", serverURL: "ws://127.0.0.1:\(extensionServer.port)",
                workspacePath: "/tmp", personalityInstruction: "p",
                onDelta: { _ in }, onStatus: { _ in }, onApproval: { _ in }
            )
            Issue.record("expected serverNotRunning for selected extension")
        } catch let error as CodexAppServerError {
            #expect(error == .serverNotRunning)
        } catch {
            Issue.record("unexpected error \(error)")
        }
        #endif
    }

    @Test func codexRustRedirectOnReadyzIsNotFollowedAndMainActorIsNotBlocked() async throws {
        let server = CodexFakeServer()
        server.readyzRedirect = true
        let flags = CodexEventFlags()
        // Hold the /readyz reply until the main actor has done other work.
        // Order, not elapsed time: tests in other suites share the main actor.
        server.beforeReadyzReply = {
            let deadline = Date().addingTimeInterval(10)
            while !flags.contains("main-actor-ran") && Date() < deadline {
                Thread.sleep(forTimeInterval: 0.005)
            }
            if flags.contains("main-actor-ran") { flags.set("ran-while-held") }
        }
        server.onConnection = { connection in
            let runner = CodexDriver(connection)
            runner.onTurnStart = { driver, name in
                driver.connection.sendJSON(["method": "turn/started", "params": ["turn": ["id": name]]])
                driver.connection.sendJSON(["method": "turn/completed", "params": ["turn": ["id": name, "status": "completed"]]])
            }
            runner.run()
        }
        defer { server.stop(); server.wait() }
        let session = CodexAppServerSession()
        let completed = CodexItemBox()
        let task = Task { @MainActor in
            let text = try await session.send(
                prompt: "hi", serverURL: "ws://127.0.0.1:\(server.port)",
                workspacePath: "/tmp", personalityInstruction: "p",
                onDelta: { _ in }, onStatus: { _ in }, onApproval: { _ in }
            )
            completed.append("done")
            return text
        }
        let deadline = Date().addingTimeInterval(10)
        while !server.paths.contains(where: { $0.contains("/readyz") }) && Date() < deadline {
            try await Task.sleep(for: .milliseconds(5))
        }
        #expect(completed.all.isEmpty)
        await MainActor.run { flags.set("main-actor-ran") }
        _ = try await task.value
        #expect(flags.contains("ran-while-held"))
        #expect(completed.all == ["done"])
        #expect(server.waitForPath("/readyz"))
        #expect(!server.paths.contains { $0.contains("/redirected") })
    }

    @Test func codexRustDisconnectClearsStateAndClosesSocket() async throws {
        let server = CodexFakeServer()
        let flags = CodexEventFlags()
        server.onConnection = { connection in
            let runner = CodexDriver(connection)
            runner.onTurnStart = { driver, name in
                driver.connection.sendJSON(["method": "turn/started", "params": ["turn": ["id": name]]])
                driver.connection.sendJSON([
                    "id": 42, "method": "item/commandExecution/requestApproval",
                    "params": ["command": "sleep 1"]
                ])
                flags.set("approval-sent")
            }
            runner.onReply = { _, reply in
                if let result = reply["result"] as? [String: Any], result["decision"] as? String == "cancel" {
                    flags.set("approval-cancel")
                }
            }
            runner.run()
        }
        defer { server.stop(); server.wait() }
        let session = CodexAppServerSession()
        let task = Task { @MainActor in
            try await session.send(
                prompt: "hi", serverURL: "ws://127.0.0.1:\(server.port)",
                workspacePath: "/tmp", personalityInstruction: "p",
                onDelta: { _ in }, onStatus: { _ in }, onApproval: { _ in }
            )
        }
        let deadline = Date().addingTimeInterval(3)
        while session.pendingApproval == nil && Date() < deadline {
            try? await Task.sleep(for: .milliseconds(10))
        }
        #expect(flags.contains("approval-sent"))
        #expect(session.isConnected)
        session.disconnect()
        #expect(!session.isConnected)
        #expect(session.pendingApproval == nil)
        let error: Error? = await {
            do {
                _ = try await task.value
                return nil
            } catch {
                return error
            }
        }()
        guard case .some(let error) = error, let codexError = error as? CodexAppServerError,
              case .disconnected = codexError else {
            Issue.record("expected disconnected error, got \(String(describing: error))")
            return
        }
    }

    #if DEBUG
    @Test func codexRustFailureBeforeSendFallsBackOnceToSwift() async throws {
        let server = CodexFakeServer()
        server.onConnection = { connection in
            let runner = CodexDriver(connection)
            runner.onTurnStart = { driver, name in
                driver.connection.sendJSON(["method": "turn/started", "params": ["turn": ["id": name]]])
                driver.connection.sendJSON(["method": "item/agentMessage/delta", "params": ["turnId": name, "delta": "swift"]])
                driver.connection.sendJSON(["method": "turn/completed", "params": ["turn": ["id": name, "status": "completed"]]])
            }
            runner.run()
        }
        defer {
            RustPhase5TestHooks.clear(.codexServer)
            server.stop(); server.wait()
        }
        let before = codexCounts()
        RustPhase5TestHooks.failNextSend(.codexServer, stage: .beforeSending)
        let session = CodexAppServerSession()
        let result = try await session.send(
            prompt: "hi", serverURL: "ws://127.0.0.1:\(server.port)",
            workspacePath: "/tmp", personalityInstruction: "p",
            onDelta: { _ in }, onStatus: { _ in }, onApproval: { _ in }
        )
        #expect(result == "swift")
        #if DEBUG || CASTOR_RUST_COMPARE
        let after = codexCounts()
        #expect(after.fallback == before.fallback + 1)
        #endif
        let connection = server.latestConnection()
        #expect(connection?.waitForMethod("turn/start") == true)
        #expect(connection?.methodCount("turn/start") == 1)
    }

    @Test func codexRustFailureAfterSendDoesNotRetryAndReportsDisconnect() async throws {
        let server = CodexFakeServer()
        server.onConnection = { connection in
            let runner = CodexDriver(connection)
            runner.onTurnStart = { driver, name in
                driver.connection.sendJSON(["method": "turn/started", "params": ["turn": ["id": name]]])
                driver.connection.sendJSON(["method": "turn/completed", "params": ["turn": ["id": name, "status": "completed"]]])
            }
            runner.run()
        }
        defer {
            RustPhase5TestHooks.clear(.codexServer)
            server.stop(); server.wait()
        }
        let before = codexCounts()
        RustPhase5TestHooks.failNextSend(.codexServer, stage: .afterSending)
        let session = CodexAppServerSession()
        do {
            _ = try await session.send(
                prompt: "hi", serverURL: "ws://127.0.0.1:\(server.port)",
                workspacePath: "/tmp", personalityInstruction: "p",
                onDelta: { _ in }, onStatus: { _ in }, onApproval: { _ in }
            )
            Issue.record("expected disconnected error")
        } catch let error as CodexAppServerError {
            guard case .disconnected = error else {
                Issue.record("unexpected error \(error)")
                return
            }
        } catch {
            Issue.record("unexpected error \(error)")
        }
        #if DEBUG || CASTOR_RUST_COMPARE
        let after = codexCounts()
        #expect(after.fallback == before.fallback + 1)
        #endif
        let connection = server.latestConnection()
        #expect(connection?.waitForMethod("initialize") == true)
        #expect(connection?.methodCount("turn/start") == 0)
    }

    @Test func codexRustApprovalAfterLongerThanWriteTimeoutIsDeliveredOnce() async throws {
        let server = CodexFakeServer()
        server.onConnection = { connection in
            let runner = CodexDriver(connection)
            runner.onTurnStart = { driver, name in
                driver.connection.sendJSON(["method": "turn/started", "params": ["turn": ["id": name]]])
                driver.connection.sendJSON(["id": 777, "method": "item/commandExecution/requestApproval", "params": ["command": "ls"]])
            }
            runner.onReply = { driver, reply in
                if reply["id"] as? Int == 777 {
                    driver.connection.sendJSON(["method": "turn/completed", "params": ["turn": ["id": "turn-0", "status": "completed"]]])
                }
            }
            runner.run()
        }
        defer { server.stop(); server.wait() }
        CodexRustTestSettings.setWriteTimeout(milliseconds: 200)
        defer { CodexRustTestSettings.setWriteTimeout(milliseconds: 60_000) }
        let session = CodexAppServerSession()
        var resolved = false
        var resolveError: Error?
        let result = try await session.send(
            prompt: "hi", serverURL: "ws://127.0.0.1:\(server.port)",
            workspacePath: "/tmp", personalityInstruction: "p",
            onDelta: { _ in }, onStatus: { _ in },
            onApproval: { request in
                guard let request else { return }
                Task { @MainActor in
                    // Wait longer than the shortened writer idle timeout before approving.
                    try? await Task.sleep(for: .milliseconds(500))
                    do {
                        try await session.resolveApproval(request, approved: true)
                    } catch {
                        resolveError = error
                    }
                    resolved = true
                }
            }
        )
        let deadline = Date().addingTimeInterval(3)
        while !resolved && Date() < deadline {
            try? await Task.sleep(for: .milliseconds(10))
        }
        #expect(resolved)
        #expect(resolveError == nil)
        #expect(result == "")
        let replies = server.latestConnection()?.messages.filter {
            $0.contains("\"id\":777") && !$0.contains("\"method\"")
        } ?? []
        #expect(replies.count == 1)
    }

    @Test func codexRustApprovalFailureHooksFollowBeforeAndAfterRules() async throws {
        // Before-send hook: one fallback, approval delivered exactly once.
        let server = CodexFakeServer()
        server.onConnection = { connection in
            let runner = CodexDriver(connection)
            runner.onTurnStart = { driver, name in
                driver.connection.sendJSON(["method": "turn/started", "params": ["turn": ["id": name]]])
                driver.connection.sendJSON(["id": 600, "method": "item/commandExecution/requestApproval", "params": ["command": "ls"]])
            }
            runner.onReply = { driver, reply in
                if reply["id"] as? Int == 600 {
                    driver.connection.sendJSON(["method": "turn/completed", "params": ["turn": ["id": "turn-0", "status": "completed"]]])
                }
            }
            runner.run()
        }
        defer {
            RustPhase5TestHooks.clear(.codexServer)
            server.stop(); server.wait()
        }
        let before = codexCounts()
        let session = CodexAppServerSession()
        var resolved = false
        var resolveError: Error?
        let result = try await session.send(
            prompt: "hi", serverURL: "ws://127.0.0.1:\(server.port)",
            workspacePath: "/tmp", personalityInstruction: "p",
            onDelta: { _ in }, onStatus: { _ in },
            onApproval: { request in
                guard let request else { return }
                Task { @MainActor in
                    RustPhase5TestHooks.failNextSend(.codexServer, stage: .beforeSending)
                    do {
                        try await session.resolveApproval(request, approved: true)
                        resolved = true
                    } catch { resolveError = error; resolved = true }
                }
            }
        )
        #expect(result == "")
        let deadline = Date().addingTimeInterval(3)
        while !resolved && Date() < deadline {
            try? await Task.sleep(for: .milliseconds(10))
        }
        #expect(resolved)
        #expect(resolveError == nil)
        let replies = server.latestConnection()?.messages.filter {
            $0.contains("\"id\":600") && !$0.contains("\"method\"")
        } ?? []
        #expect(replies.count == 1)
        #if DEBUG || CASTOR_RUST_COMPARE
        let after = codexCounts()
        #expect(after.fallback == before.fallback + 1)
        #endif

        // After-send hook: one fallback, approval sent once, resolve reports
        // the disconnect without a retry; the turn still completes from the
        // single reply.
        let server2 = CodexFakeServer()
        server2.onConnection = { connection in
            let runner = CodexDriver(connection)
            runner.onTurnStart = { driver, name in
                driver.connection.sendJSON(["method": "turn/started", "params": ["turn": ["id": name]]])
                driver.connection.sendJSON(["id": 601, "method": "item/commandExecution/requestApproval", "params": ["command": "ls"]])
            }
            runner.onReply = { driver, reply in
                if reply["id"] as? Int == 601 {
                    driver.connection.sendJSON(["method": "turn/completed", "params": ["turn": ["id": "turn-0", "status": "completed"]]])
                }
            }
            runner.run()
        }
        defer {
            RustPhase5TestHooks.clear(.codexServer)
            server2.stop(); server2.wait()
        }
        let session2 = CodexAppServerSession()
        var done = false
        var approvalError: Error?
        let result2 = try await session2.send(
            prompt: "hi", serverURL: "ws://127.0.0.1:\(server2.port)",
            workspacePath: "/tmp", personalityInstruction: "p",
            onDelta: { _ in }, onStatus: { _ in },
            onApproval: { request in
                guard let request else { return }
                Task { @MainActor in
                    RustPhase5TestHooks.failNextSend(.codexServer, stage: .afterSending)
                    do {
                        try await session2.resolveApproval(request, approved: true)
                    } catch { approvalError = error }
                    done = true
                }
            }
        )
        #expect(result2 == "")
        let deadline2 = Date().addingTimeInterval(3)
        while !done && Date() < deadline2 {
            try? await Task.sleep(for: .milliseconds(10))
        }
        guard case .some(let error) = approvalError, let codexError = error as? CodexAppServerError else {
            Issue.record("expected approval error, got \(String(describing: approvalError))")
            return
        }
        guard case .disconnected = codexError else {
            Issue.record("unexpected error \(codexError)")
            return
        }
        let replies2 = server2.latestConnection()?.messages.filter {
            $0.contains("\"id\":601") && !$0.contains("\"method\"")
        } ?? []
        #expect(replies2.count == 1)
        #if DEBUG || CASTOR_RUST_COMPARE
        let finalCounts = codexCounts()
        #expect(finalCounts.fallback == before.fallback + 2)
        #endif
    }
    #endif
}
#endif
#endif
