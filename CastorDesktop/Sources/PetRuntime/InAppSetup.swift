import ArilsCore
import Foundation

/// How Castor for Mac asks its bundled, unsandboxed CastorSetup to install,
/// repair or remove something, and how it hears back.
///
/// Castor shows the whole UI itself. It writes one request into its own
/// container and opens CastorSetup, which takes the request, works without a
/// window and reports to a status file beside it. Opened by hand, CastorSetup
/// finds no request and shows its own window as before.
///
/// A request only names an action and a component. What is installed, and
/// where, is decided by `DesktopInstaller` from the published Release.
public enum InAppSetup {
    public enum Action: String, Codable, Sendable { case install, repair, remove }

    public struct Request: Codable, Equatable, Sendable {
        public let id: UUID
        public let parentPID: Int32
        public let action: Action
        /// nil is the Castor app itself.
        public let component: DesktopHelperComponent?
        public let createdAt: Date
        public init(id: UUID = UUID(), parentPID: Int32, action: Action, component: DesktopHelperComponent?, createdAt: Date = Date()) {
            self.id = id; self.parentPID = parentPID; self.action = action
            self.component = component; self.createdAt = createdAt
        }
    }

    public enum Phase: String, Codable, Sendable {
        case starting, downloading, verifying, extracting, reusing, finishing
        /// The new Castor is installed; it is put in place once Castor quits.
        case readyToRestart
        case finished, failed, cancelled
        public var isEnd: Bool { self == .finished || self == .failed || self == .cancelled }
    }

    /// Why it failed, for Castor to explain in the user's language.
    public enum Failure: String, Codable, Sendable {
        case noRelease, invalidManifest, download, offline, integrity, missingApp, busy, unsupported, unpack, noSpace, other
        public init(_ error: Error) {
            if let error = error as? DesktopInstaller.InstallError {
                switch error {
                case .noRelease: self = .noRelease
                case .invalidManifest: self = .invalidManifest
                case .downloadFailed: self = .download
                case .integrity: self = .integrity
                case .missingApp, .existing: self = .missingApp
                case .busy: self = .busy
                }
            } else if error is PackageZIP.ZIPError {
                self = .integrity
            } else if error is URLError {
                self = .offline
            } else if (error as? CocoaError)?.code == .fileWriteOutOfSpace || (error as? POSIXError)?.code == .ENOSPC {
                self = .noSpace
            } else {
                self = .other
            }
        }
    }

    public struct Status: Codable, Equatable, Sendable {
        public let id: UUID
        public var phase: Phase
        public var received: Int64
        public var total: Int64
        public var version: String?
        public var failure: Failure?
        /// Error domain and code only: no path or address.
        public var diagnostic: String?
        public init(id: UUID, phase: Phase, received: Int64 = 0, total: Int64 = 0, version: String? = nil,
                    failure: Failure? = nil, diagnostic: String? = nil) {
            self.id = id; self.phase = phase; self.received = received; self.total = total
            self.version = version; self.failure = failure; self.diagnostic = diagnostic
        }
        public init(id: UUID, progress: DesktopInstallProgress) {
            switch progress {
            case let .downloading(received, total): self.init(id: id, phase: .downloading, received: received, total: total)
            case .verifying: self.init(id: id, phase: .verifying)
            case .extracting: self.init(id: id, phase: .extracting)
            case .reusing: self.init(id: id, phase: .reusing)
            case .finishing: self.init(id: id, phase: .finishing)
            }
        }
        /// Download fraction while it is known.
        public var fraction: Double? {
            phase == .downloading && total > 0 ? min(max(Double(received) / Double(total), 0), 1) : nil
        }
    }

    // MARK: - Files

    /// A request older than this was left by a launch that did not happen.
    public static let requestLifetime: TimeInterval = 60

    public static func directory(applicationSupport: URL) -> URL {
        applicationSupport.appendingPathComponent("Castor/Setup", isDirectory: true)
    }
    private static func requestFile(_ directory: URL) -> URL { directory.appendingPathComponent("request.json") }
    private static func statusFile(_ directory: URL) -> URL { directory.appendingPathComponent("status.json") }
    private static func cancelFile(_ directory: URL, id: UUID) -> URL { directory.appendingPathComponent(id.uuidString + ".cancel") }

    private static func isLink(_ url: URL) -> Bool {
        (try? FileManager.default.destinationOfSymbolicLink(atPath: url.path)) != nil
    }
    private static func write(_ data: Data, to file: URL) throws {
        let directory = file.deletingLastPathComponent()
        #if os(Windows)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        #else
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        #endif
        guard !isLink(directory), !isLink(file) else { throw CocoaError(.fileWriteInvalidFileName) }
        try data.write(to: file, options: .atomic)
    }
    private static func read<Value: Decodable>(_ type: Value.Type, from file: URL) -> Value? {
        guard !isLink(file.deletingLastPathComponent()), !isLink(file),
              let attributes = try? FileManager.default.attributesOfItem(atPath: file.path),
              attributes[.type] as? FileAttributeType == .typeRegular,
              ((attributes[.size] as? NSNumber)?.intValue ?? .max) <= 8192,
              let data = try? Data(contentsOf: file) else { return nil }
        return try? JSONDecoder().decode(type, from: data)
    }

    /// Castor: leaves the request for the CastorSetup it opens next.
    public static func submit(_ request: Request, directory: URL, backend: CoreBackend = .automatic) throws {
        #if CASTOR_RUST_CORE
        if backend.runsRust(.inAppRecords) {
            if rustPhase5ShouldFail(.inAppRecords) {
                RustCoreActivity.recordFallback(.inAppRecords)
            } else if let data = try? JSONEncoder().encode(request) {
                let status = Phase5InstallRust.inAppSubmit(data, directory: directory.path)
                if status == 0 { RustCoreActivity.recordRust(.inAppRecords); return }
                if status == 7 { throw CocoaError(.fileWriteInvalidFileName) }
                if status != 4 && status != 6 { RustCoreActivity.recordFallback(.inAppRecords) }
            }
        }
        #endif
        try submitSwift(request, directory: directory)
    }
    private static func submitSwift(_ request: Request, directory: URL) throws {
        try write(JSONEncoder().encode(Status(id: request.id, phase: .starting)), to: statusFile(directory))
        try write(JSONEncoder().encode(request), to: requestFile(directory))
    }
    /// Castor: takes back a request that CastorSetup did not start on.
    public static func withdraw(directory: URL, backend: CoreBackend = .automatic) {
        #if CASTOR_RUST_CORE
        if backend.runsRust(.inAppRecords) {
            if rustPhase5ShouldFail(.inAppRecords) {
                RustCoreActivity.recordFallback(.inAppRecords)
            } else {
                let status = Phase5InstallRust.inAppWithdraw(directory: directory.path)
                if status == 0 { RustCoreActivity.recordRust(.inAppRecords); return }
                if status != 4 && status != 6 { RustCoreActivity.recordFallback(.inAppRecords) }
            }
        }
        #endif
        withdrawSwift(directory: directory)
    }
    private static func withdrawSwift(directory: URL) {
        try? FileManager.default.removeItem(at: requestFile(directory))
    }
    /// CastorSetup: takes the waiting request. It is removed at once, so
    /// opening CastorSetup later never repeats it.
    public static func takeRequest(directory: URL, now: Date = Date(), backend: CoreBackend = .automatic) -> Request? {
        #if CASTOR_RUST_CORE
        if backend.runsRust(.inAppRecords) {
            if rustPhase5ShouldFail(.inAppRecords) {
                RustCoreActivity.recordFallback(.inAppRecords)
            } else {
                switch Phase5InstallRust.inAppTakeRequest(directory: directory.path, now: now) {
                case .value(let data):
                    if let data, let request = try? JSONDecoder().decode(Request.self, from: data) {
                        RustCoreActivity.recordRust(.inAppRecords)
                        return request
                    }
                    if data == nil {
                        RustCoreActivity.recordRust(.inAppRecords)
                        return nil
                    }
                case .kernelFailure(let status):
                    if status != 4 && status != 6 && status != 7 { RustCoreActivity.recordFallback(.inAppRecords) }
                }
            }
        }
        #endif
        return takeRequestSwift(directory: directory, now: now)
    }
    private static func takeRequestSwift(directory: URL, now: Date) -> Request? {
        let file = requestFile(directory)
        let request = read(Request.self, from: file)
        if !isLink(directory) { try? FileManager.default.removeItem(at: file) }
        guard let request, request.parentPID > 1, abs(now.timeIntervalSince(request.createdAt)) <= requestLifetime else { return nil }
        return request
    }
    public static func report(_ status: Status, directory: URL, backend: CoreBackend = .automatic) throws {
        #if CASTOR_RUST_CORE
        if backend.runsRust(.inAppRecords) {
            if rustPhase5ShouldFail(.inAppRecords) {
                RustCoreActivity.recordFallback(.inAppRecords)
            } else if let data = try? JSONEncoder().encode(status) {
                let result = Phase5InstallRust.inAppReport(data, directory: directory.path)
                if result == 0 { RustCoreActivity.recordRust(.inAppRecords); return }
                if result == 7 { throw CocoaError(.fileWriteInvalidFileName) }
                if result != 4 && result != 6 { RustCoreActivity.recordFallback(.inAppRecords) }
            }
        }
        #endif
        try reportSwift(status, directory: directory)
    }
    private static func reportSwift(_ status: Status, directory: URL) throws {
        try write(JSONEncoder().encode(status), to: statusFile(directory))
    }
    /// The status of `id`; nil while the file still belongs to another request.
    public static func status(id: UUID, directory: URL, backend: CoreBackend = .automatic) -> Status? {
        #if CASTOR_RUST_CORE
        if backend.runsRust(.inAppRecords) {
            if rustPhase5ShouldFail(.inAppRecords) {
                RustCoreActivity.recordFallback(.inAppRecords)
            } else {
                switch Phase5InstallRust.inAppStatus(id: id, directory: directory.path) {
                case .value(let data):
                    if let data, let status = try? JSONDecoder().decode(Status.self, from: data) {
                        RustCoreActivity.recordRust(.inAppRecords)
                        return status
                    }
                    if data == nil {
                        RustCoreActivity.recordRust(.inAppRecords)
                        return nil
                    }
                case .kernelFailure(let code):
                    if code != 4 && code != 6 && code != 7 { RustCoreActivity.recordFallback(.inAppRecords) }
                }
            }
        }
        #endif
        return statusSwift(id: id, directory: directory)
    }
    private static func statusSwift(id: UUID, directory: URL) -> Status? {
        read(Status.self, from: statusFile(directory)).flatMap { $0.id == id ? $0 : nil }
    }
    public static func cancel(id: UUID, directory: URL, backend: CoreBackend = .automatic) throws {
        #if CASTOR_RUST_CORE
        if backend.runsRust(.inAppRecords) {
            if rustPhase5ShouldFail(.inAppRecords) {
                RustCoreActivity.recordFallback(.inAppRecords)
            } else {
                let status = Phase5InstallRust.inAppCancel(id: id, directory: directory.path)
                if status == 0 { RustCoreActivity.recordRust(.inAppRecords); return }
                if status == 7 { throw CocoaError(.fileWriteInvalidFileName) }
                if status != 4 && status != 6 { RustCoreActivity.recordFallback(.inAppRecords) }
            }
        }
        #endif
        try cancelSwift(id: id, directory: directory)
    }
    private static func cancelSwift(id: UUID, directory: URL) throws {
        try write(Data(), to: cancelFile(directory, id: id))
    }
    public static func isCancelled(id: UUID, directory: URL, backend: CoreBackend = .automatic) -> Bool {
        #if CASTOR_RUST_CORE
        if backend.runsRust(.inAppRecords) {
            if rustPhase5ShouldFail(.inAppRecords) {
                RustCoreActivity.recordFallback(.inAppRecords)
            } else {
                let result = Phase5InstallRust.inAppIsCancelled(id: id, directory: directory.path)
                if result.status == 0 {
                    RustCoreActivity.recordRust(.inAppRecords)
                    return result.cancelled
                }
                if result.status != 4 && result.status != 6 && result.status != 7 {
                    RustCoreActivity.recordFallback(.inAppRecords)
                }
            }
        }
        #endif
        return isCancelledSwift(id: id, directory: directory)
    }
    private static func isCancelledSwift(id: UUID, directory: URL) -> Bool {
        FileManager.default.fileExists(atPath: cancelFile(directory, id: id).path)
    }
    public static func clearCancel(id: UUID, directory: URL, backend: CoreBackend = .automatic) {
        #if CASTOR_RUST_CORE
        if backend.runsRust(.inAppRecords) {
            if rustPhase5ShouldFail(.inAppRecords) {
                RustCoreActivity.recordFallback(.inAppRecords)
            } else {
                let status = Phase5InstallRust.inAppClearCancel(id: id, directory: directory.path)
                if status == 0 { RustCoreActivity.recordRust(.inAppRecords); return }
                if status != 4 && status != 6 { RustCoreActivity.recordFallback(.inAppRecords) }
            }
        }
        #endif
        clearCancelSwift(id: id, directory: directory)
    }
    private static func clearCancelSwift(id: UUID, directory: URL) {
        try? FileManager.default.removeItem(at: cancelFile(directory, id: id))
    }

    // MARK: - Versions

    /// Whether the Release `tag` ("v1.2.0", "v1.1.1-a") is newer than the app
    /// version ("1.1.1", "1.1.1-a"). One letter after the number is a revision
    /// of it: 1.1.1 < 1.1.1-a < 1.1.1-b < 1.1.2. Any other ending
    /// ("v1.0.0-e-ui3") counts as its number alone.
    public static func isNewer(tag: String, than version: String, backend: CoreBackend = .automatic) -> Bool {
        #if CASTOR_RUST_CORE
        if backend.runsRust(.packageCheck) {
            if rustPhase5ShouldFail(.packageCheck) {
                RustCoreActivity.recordFallback(.packageCheck)
            } else {
                switch Phase5InstallRust.isNewer(tag: tag, than: version) {
                case .success(let newer):
                    RustCoreActivity.recordRust(.packageCheck)
                    return newer
                case .failed:
                    RustCoreActivity.recordFallback(.packageCheck)
                case .delegate, .invalid:
                    // Non-ASCII version strings use Swift's Character rules.
                    break
                }
            }
        }
        #endif
        return isNewerSwift(tag: tag, than: version)
    }
    static func isNewerSwift(tag: String, than version: String) -> Bool {
        guard let new = parsed(tag), let old = parsed(version) else { return false }
        for index in 0..<max(new.numbers.count, old.numbers.count) {
            let a = index < new.numbers.count ? new.numbers[index] : 0, b = index < old.numbers.count ? old.numbers[index] : 0
            if a != b { return a > b }
        }
        return new.revision > old.revision
    }

    /// "v1.1.1-a" as people read it: "v1.1.1 (a)".
    public static func displayName(_ version: String, backend: CoreBackend = .automatic) -> String {
        #if CASTOR_RUST_CORE
        if backend.runsRust(.packageCheck) {
            if rustPhase5ShouldFail(.packageCheck) {
                RustCoreActivity.recordFallback(.packageCheck)
            } else {
                switch Phase5InstallRust.displayName(version) {
                case .success(let name):
                    RustCoreActivity.recordRust(.packageCheck)
                    return name
                case .failed:
                    RustCoreActivity.recordFallback(.packageCheck)
                case .delegate, .invalid:
                    // Non-ASCII version strings use Swift's Character rules.
                    break
                }
            }
        }
        #endif
        return displayNameSwift(version)
    }
    static func displayNameSwift(_ version: String) -> String {
        guard let parsed = parsed(version), !parsed.revision.isEmpty else { return version }
        return version.prefix { $0 == "v" || $0.isNumber || $0 == "." } + " (\(parsed.revision))"
    }

    private static func parsed(_ value: String) -> (numbers: [Int], revision: String)? {
        let text = value.hasPrefix("v") ? value.dropFirst() : value[...]
        let core = text.prefix { $0.isNumber || $0 == "." }
        let numbers = core.split(separator: ".", omittingEmptySubsequences: false).map { Int($0) }
        guard !numbers.contains(where: { $0 == nil }) else { return nil }
        let ending = text.dropFirst(core.count)
        let letter = ending.hasPrefix("-") ? ending.dropFirst() : ending
        let isRevision = letter.count == 1 && letter.allSatisfy { ("a"..."z").contains($0) }
        return (numbers.compactMap { $0 }, isRevision ? String(letter) : "")
    }

    #if os(macOS)
    // MARK: - Putting an updated app in place

    /// Whether no such process is left. NSRunningApplication can keep saying
    /// that a process runs after it has gone, so both sides ask this as well.
    public static func hasQuit(_ pid: Int32) -> Bool { pid > 0 && kill(pid, 0) != 0 && errno == ESRCH }

    /// Whether a running Castor at `app` is a plain copy, for example in
    /// /Applications from the disk image, that an update should replace where
    /// it is. A copy Setup manages under `versionsRoot` is switched by its
    /// link instead, and a translocated one has no known place.
    public static func replacesInPlace(app: URL, versionsRoot: URL) -> Bool {
        let path = app.standardizedFileURL.resolvingSymlinksInPath().path
        return app.pathExtension == "app" && !path.contains("/AppTranslocation/")
            && !path.hasPrefix(versionsRoot.standardizedFileURL.resolvingSymlinksInPath().path + "/")
            && FileManager.default.isWritableFile(atPath: app.deletingLastPathComponent().path)
    }

    /// Replaces the app at `target` with a copy of `source`. The new copy is
    /// complete beside it before the old one goes to the Trash, and the old
    /// one comes back if the last step fails.
    public static func replace(app target: URL, with source: URL, trash: (URL) throws -> URL?) throws {
        let manager = FileManager.default
        let staged = target.deletingLastPathComponent().appendingPathComponent(".Castor-update-\(UUID().uuidString).app")
        defer { try? manager.removeItem(at: staged) }
        try manager.copyItem(at: source, to: staged)
        let old = try trash(target)
        do { try manager.moveItem(at: staged, to: target) } catch {
            if let old, !manager.fileExists(atPath: target.path) { try? manager.moveItem(at: old, to: target) }
            throw error
        }
    }
    #endif
}
