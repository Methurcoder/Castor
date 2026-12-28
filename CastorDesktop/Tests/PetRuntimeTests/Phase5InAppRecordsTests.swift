import ArilsCore
import Foundation
import Testing
@testable import PetRuntime

private func inAppTemp(_ label: String) throws -> URL {
    let root = FileManager.default.temporaryDirectory
        .appendingPathComponent("castor-phase5-b4-\(label)-\(UUID().uuidString)", isDirectory: true)
    try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    return root
}

private let inAppID = UUID(uuidString: "12345678-1234-1234-1234-1234567890AB")!
private let inAppOther = UUID(uuidString: "00000000-0000-0000-0000-000000000001")!
private let inAppNow = Date(timeIntervalSinceReferenceDate: 800_000_000)

private func inAppSnapshot(_ directory: URL) -> String {
    let manager = FileManager.default
    var lines: [String] = []
    for name in ((try? manager.contentsOfDirectory(atPath: directory.path)) ?? []).sorted() {
        let full = directory.appendingPathComponent(name)
        let attrs = try? manager.attributesOfItem(atPath: full.path)
        let mode = String((attrs?[.posixPermissions] as? Int ?? 0) & 0o777, radix: 8)
        if let data = try? Data(contentsOf: full), let object = try? JSONSerialization.jsonObject(with: data),
           let normalized = try? JSONSerialization.data(withJSONObject: object, options: [.sortedKeys]) {
            lines.append("\(name) \(mode) \(String(decoding: normalized, as: UTF8.self))")
        } else {
            let data = (try? Data(contentsOf: full)) ?? Data()
            lines.append("\(name) \(mode) \(data.count)")
        }
    }
    let attrs = try? manager.attributesOfItem(atPath: directory.path)
    let mode = String((attrs?[.posixPermissions] as? Int ?? 0) & 0o777, radix: 8)
    return "dir \(mode)\n" + lines.joined(separator: "\n")
}

private func inAppRun(_ backend: CoreBackend, base: URL) throws -> String {
    let directory = base.appendingPathComponent("Nested/Setup")
    let request = InAppSetup.Request(id: inAppID, parentPID: 42, action: .install, component: .seeThrough,
                                     createdAt: inAppNow.addingTimeInterval(-5))
    var log = ""
    try InAppSetup.submit(request, directory: directory, backend: backend)
    log += inAppSnapshot(base) + "\n"
    let status = InAppSetup.Status(id: inAppID, phase: .downloading, received: 25, total: 100, version: "v1.0.0",
                                   failure: .offline, diagnostic: "NSURLErrorDomain -1009")
    try InAppSetup.report(status, directory: directory, backend: backend)
    log += "status " + String(describing: InAppSetup.status(id: inAppID, directory: directory, backend: backend)) + "\n"
    log += "other " + String(describing: InAppSetup.status(id: inAppOther, directory: directory, backend: backend)) + "\n"
    try InAppSetup.cancel(id: inAppID, directory: directory, backend: backend)
    log += "cancelled \(InAppSetup.isCancelled(id: inAppID, directory: directory, backend: backend)) \(InAppSetup.isCancelled(id: inAppOther, directory: directory, backend: backend))\n"
    InAppSetup.clearCancel(id: inAppID, directory: directory, backend: backend)
    log += "cleared \(InAppSetup.isCancelled(id: inAppID, directory: directory, backend: backend))\n"
    let taken = InAppSetup.takeRequest(directory: directory, now: inAppNow, backend: backend)
    log += "taken \(String(describing: taken)) replay \(String(describing: InAppSetup.takeRequest(directory: directory, now: inAppNow, backend: backend)))\n"
    try InAppSetup.submit(request, directory: directory, backend: backend)
    InAppSetup.withdraw(directory: directory, backend: backend)
    log += inAppSnapshot(base)
    return log
}

@Test func phase5InAppRecordsLifecycleAndSnapshotsMatchOnBothBackends() throws {
    let swiftBase = try inAppTemp("swift"), rustBase = try inAppTemp("rust")
    defer { try? FileManager.default.removeItem(at: swiftBase); try? FileManager.default.removeItem(at: rustBase) }
    let swiftLog = try inAppRun(.swift, base: swiftBase)
    let rustLog = try inAppRun(.rust, base: rustBase)
    #expect(swiftLog == rustLog)
    // Fresh folder mode is 0700 on both backends.
    #expect(swiftLog.contains("Nested 700 0"))
}

@Test func phase5InAppRecordsRecordsAreReadableAcrossBackends() throws {
    let base = try inAppTemp("cross")
    defer { try? FileManager.default.removeItem(at: base) }
    let directory = base.appendingPathComponent("Setup")
    let request = InAppSetup.Request(id: inAppID, parentPID: 77, action: .repair, component: .depth,
                                     createdAt: inAppNow.addingTimeInterval(0.125))
    // Swift writes, Rust reads.
    try InAppSetup.submit(request, directory: directory, backend: .swift)
    let swiftWritten = try JSONDecoder().decode(InAppSetup.Request.self,
        from: Data(contentsOf: directory.appendingPathComponent("request.json")))
    #expect(swiftWritten == request)
    let rustTaken = try #require(InAppSetup.takeRequest(directory: directory, now: inAppNow, backend: .rust))
    #expect(rustTaken == request)
    #expect(!FileManager.default.fileExists(atPath: directory.appendingPathComponent("request.json").path))
    // Rust writes, Swift's decoder and reader accept it.
    try InAppSetup.submit(request, directory: directory, backend: .rust)
    let rustWritten = try JSONDecoder().decode(InAppSetup.Request.self,
        from: Data(contentsOf: directory.appendingPathComponent("request.json")))
    #expect(rustWritten == request)
    let starting = try #require(InAppSetup.status(id: inAppID, directory: directory, backend: .swift))
    #expect(starting.phase == .starting && starting.id == inAppID)
    let swiftTaken = try #require(InAppSetup.takeRequest(directory: directory, now: inAppNow, backend: .swift))
    #expect(swiftTaken == request)
    let status = InAppSetup.Status(id: inAppID, phase: .finished, received: 3, total: 3, version: "v2")
    try InAppSetup.report(status, directory: directory, backend: .rust)
    #expect(InAppSetup.status(id: inAppID, directory: directory, backend: .swift) == status)
    try InAppSetup.report(status, directory: directory, backend: .swift)
    #expect(InAppSetup.status(id: inAppID, directory: directory, backend: .rust) == status)
}

@Test func phase5InAppRecordsRefuseExpiredOversizedAndMalformedRequests() throws {
    let swiftBase = try inAppTemp("bad-swift"), rustBase = try inAppTemp("bad-rust")
    defer { try? FileManager.default.removeItem(at: swiftBase); try? FileManager.default.removeItem(at: rustBase) }
    let cases: [String] = [
        "{}", "",
        "{\"id\":\"12345678-1234-1234-1234-1234567890ab\",\"parentPID\":7,\"action\":\"install\",\"component\":\"Other\",\"createdAt\":800000000}",
        "{\"id\":\"x\",\"parentPID\":7,\"action\":\"install\",\"createdAt\":800000000}",
        "{\"id\":\"12345678-1234-1234-1234-1234567890AB\",\"parentPID\":7.5,\"action\":\"install\",\"createdAt\":8e8}",
        "{\"id\":\"12345678-1234-1234-1234-1234567890AB\",\"parentPID\":7,\"action\":\"run\",\"createdAt\":8e8}",
        "{\"id\":\"12345678-1234-1234-1234-1234567890AB\",\"parentPID\":7,\"action\":\"remove\",\"createdAt\":8e8}" + String(repeating: " ", count: 8200),
    ]
    for text in cases {
        for (base, backend) in [(swiftBase, CoreBackend.swift), (rustBase, CoreBackend.rust)] {
            let directory = base.appendingPathComponent("Setup")
            try? FileManager.default.removeItem(at: directory)
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
            let file = directory.appendingPathComponent("request.json")
            try Data(text.utf8).write(to: file)
            let taken = InAppSetup.takeRequest(directory: directory, now: inAppNow, backend: backend)
            #expect(taken == nil)
            #expect(!FileManager.default.fileExists(atPath: file.path))
        }
    }
    // Valid JSON written by Swift's default encoder is accepted by both.
    for backend in [CoreBackend.swift, .rust] {
        let directory = swiftBase.appendingPathComponent("Boundary-\(backend)")
        let request = InAppSetup.Request(id: inAppID, parentPID: 2, action: .remove, component: nil,
                                         createdAt: inAppNow.addingTimeInterval(-60))
        try InAppSetup.submit(request, directory: directory, backend: .swift)
        let taken = InAppSetup.takeRequest(directory: directory, now: inAppNow, backend: backend)
        #expect(taken == request)
        let expired = InAppSetup.Request(id: inAppID, parentPID: 2, action: .remove, component: nil,
                                         createdAt: inAppNow.addingTimeInterval(-60.001))
        try InAppSetup.submit(expired, directory: directory, backend: .swift)
        let past = InAppSetup.takeRequest(directory: directory, now: inAppNow, backend: backend)
        #expect(past == nil)
        let young = InAppSetup.Request(id: inAppID, parentPID: 1, action: .remove, component: nil, createdAt: inAppNow)
        try InAppSetup.submit(young, directory: directory, backend: .swift)
        let invalidPID = InAppSetup.takeRequest(directory: directory, now: inAppNow, backend: backend)
        #expect(invalidPID == nil)
        let plain = InAppSetup.Request(id: inAppID, parentPID: 7, action: .install, component: nil, createdAt: inAppNow)
        try InAppSetup.submit(plain, directory: directory, backend: .swift)
        let plainTaken = InAppSetup.takeRequest(directory: directory, now: inAppNow, backend: backend)
        #expect(plainTaken == plain)
    }
}

@Test func phase5InAppRecordsDoNotFollowSymlinksAndKeepModes() throws {
    #if !os(Windows)
    let base = try inAppTemp("links")
    defer { try? FileManager.default.removeItem(at: base) }
    let manager = FileManager.default
    let outside = base.appendingPathComponent("outside.json")
    try Data("keep".utf8).write(to: outside)
    for backend in [CoreBackend.swift, .rust] {
        let directory = base.appendingPathComponent("Direct-\(backend)")
        try manager.createDirectory(at: directory, withIntermediateDirectories: true)
        let request = directory.appendingPathComponent("request.json")
        try manager.createSymbolicLink(at: request, withDestinationURL: outside)
        #expect(InAppSetup.takeRequest(directory: directory, now: inAppNow, backend: backend) == nil)
        #expect(!manager.fileExists(atPath: request.path))
        #expect(try Data(contentsOf: outside) == Data("keep".utf8))
        // Symlinked folder: take leaves the target request untouched.
        let real = base.appendingPathComponent("Real-\(backend)")
        try manager.createDirectory(at: real, withIntermediateDirectories: true)
        let linked = base.appendingPathComponent("Linked-\(backend)")
        try manager.createSymbolicLink(at: linked, withDestinationURL: real)
        let item = InAppSetup.Request(id: inAppID, parentPID: 42, action: .install, component: nil, createdAt: inAppNow)
        try InAppSetup.submit(item, directory: real, backend: .swift)
        #expect(InAppSetup.takeRequest(directory: linked, now: inAppNow, backend: backend) == nil)
        #expect(manager.fileExists(atPath: real.appendingPathComponent("request.json").path))
        // Writing into a symlinked folder is refused with the same Cocoa error.
        var swiftCode: Int?
        do { try InAppSetup.submit(item, directory: linked, backend: .swift) } catch let error as CocoaError { swiftCode = error.code.rawValue } catch { Issue.record("\(error)") }
        do {
            try InAppSetup.submit(item, directory: linked, backend: backend)
            if backend == .rust { Issue.record("Rust submit must refuse a symlinked folder") }
        } catch let error as CocoaError {
            #expect(error.code.rawValue == swiftCode)
        } catch { Issue.record("\(error)") }
        #expect(manager.fileExists(atPath: real.appendingPathComponent("request.json").path))
    }
    // Symlinked status file is not read and writing refuses it.
    let directory = base.appendingPathComponent("StatusLink")
    try manager.createDirectory(at: directory, withIntermediateDirectories: true)
    try manager.createSymbolicLink(at: directory.appendingPathComponent("status.json"), withDestinationURL: outside)
    #expect(InAppSetup.status(id: inAppID, directory: directory, backend: .rust) == nil)
    #expect(try Data(contentsOf: outside) == Data("keep".utf8))
    #expect(throws: CocoaError.self) {
        try InAppSetup.report(.init(id: inAppID, phase: .failed), directory: directory, backend: .rust)
    }
    #expect(try Data(contentsOf: outside) == Data("keep".utf8))
    // New folders get 0700; an existing folder keeps its permissions.
    for backend in [CoreBackend.swift, .rust] {
        let fresh = base.appendingPathComponent("Fresh-\(backend)")
        try InAppSetup.submit(.init(id: inAppID, parentPID: 42, action: .install, component: nil),
                              directory: fresh, backend: backend)
        let mode = (try manager.attributesOfItem(atPath: fresh.path)[.posixPermissions] as? Int ?? 0) & 0o777
        #expect(mode == 0o700)
        let existing = base.appendingPathComponent("Existing-\(backend)")
        try manager.createDirectory(at: existing, withIntermediateDirectories: true)
        try manager.setAttributes([.posixPermissions: 0o755], ofItemAtPath: existing.path)
        try InAppSetup.submit(.init(id: inAppID, parentPID: 42, action: .install, component: nil),
                              directory: existing, backend: backend)
        let kept = (try manager.attributesOfItem(atPath: existing.path)[.posixPermissions] as? Int ?? 0) & 0o777
        #expect(kept == 0o755)
    }
    #endif
}

#if DEBUG && CASTOR_RUST_CORE
@Test func phase5InAppRecordsCountActivityAndUseTheDebugHook() throws {
    let base = try inAppTemp("activity")
    defer { try? FileManager.default.removeItem(at: base) }
    let directory = base.appendingPathComponent("Setup")
    let request = InAppSetup.Request(id: inAppID, parentPID: 42, action: .install, component: nil, createdAt: inAppNow)
    func capture(_ body: () throws -> Void) rethrows -> (rust: Int, fallback: Int) {
        RustCoreActivity.beginThreadCapture()
        defer { RustCoreActivity.endThreadCapture() }
        try body()
        return RustCoreActivity.threadCounts(.inAppRecords)
    }
    let written = try capture {
        try InAppSetup.submit(request, directory: directory, backend: .rust)
    }
    #expect(written.rust == 1 && written.fallback == 0, "\(written)")
    var taken: InAppSetup.Request?
    let read = try capture {
        taken = InAppSetup.takeRequest(directory: directory, now: inAppNow, backend: .rust)
    }
    #expect(taken == request)
    #expect(read.rust == 1 && read.fallback == 0, "\(read)")
    let rejected = try capture {
        #expect(InAppSetup.takeRequest(directory: directory, now: inAppNow, backend: .rust) == nil)
    }
    #expect(rejected.rust == 1 && rejected.fallback == 0, "\(rejected)")
    #if DEBUG
    RustPhase5TestHooks.failNext(.inAppRecords)
    var hooked: (rust: Int, fallback: Int)?
    try capture {
        try InAppSetup.submit(request, directory: directory, backend: .rust)
        hooked = RustCoreActivity.threadCounts(.inAppRecords)
    }
    #expect(hooked?.rust == 0 && hooked?.fallback == 1, "\(String(describing: hooked))")
    #expect(FileManager.default.fileExists(atPath: directory.appendingPathComponent("request.json").path))
    #endif
}
#endif
