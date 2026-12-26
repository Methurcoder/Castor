import Foundation
import Testing
@testable import PetRuntime

/// The request and status files between Castor and its bundled CastorSetup.
@Suite struct InAppSetupTests {
    private func folder() throws -> URL {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("in-app-setup-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        return url
    }

    @Test func aRequestIsTakenOnce() throws {
        let base = try folder(); defer { try? FileManager.default.removeItem(at: base) }
        let directory = InAppSetup.directory(applicationSupport: base)
        let request = InAppSetup.Request(parentPID: 42, action: .install, component: .seeThrough)
        try InAppSetup.submit(request, directory: directory)
        #expect(InAppSetup.status(id: request.id, directory: directory)?.phase == .starting)
        let taken = InAppSetup.takeRequest(directory: directory)
        #expect(taken?.id == request.id && taken?.component == .seeThrough && taken?.action == .install)
        #expect(InAppSetup.takeRequest(directory: directory) == nil)
    }

    @Test func oldDamagedOversizedAndLinkedRequestsAreRefused() throws {
        let base = try folder(); defer { try? FileManager.default.removeItem(at: base) }
        let directory = InAppSetup.directory(applicationSupport: base), file = directory.appendingPathComponent("request.json")
        try InAppSetup.submit(.init(parentPID: 42, action: .install, component: nil, createdAt: Date(timeIntervalSinceNow: -120)), directory: directory)
        #expect(InAppSetup.takeRequest(directory: directory) == nil)
        #expect(!FileManager.default.fileExists(atPath: file.path))
        try InAppSetup.submit(.init(parentPID: 1, action: .install, component: nil), directory: directory)
        #expect(InAppSetup.takeRequest(directory: directory) == nil)
        for data in [Data("{}".utf8), Data(#"{"action":"run"}"#.utf8), Data(repeating: 32, count: 9000)] {
            try data.write(to: file)
            #expect(InAppSetup.takeRequest(directory: directory) == nil)
        }
        #if !os(Windows)
        let outside = base.appendingPathComponent("outside.json")
        try JSONEncoder().encode(InAppSetup.Request(parentPID: 42, action: .install, component: nil)).write(to: outside)
        try FileManager.default.createSymbolicLink(at: file, withDestinationURL: outside)
        #expect(InAppSetup.takeRequest(directory: directory) == nil)
        #expect(FileManager.default.fileExists(atPath: outside.path))
        #endif
    }

    @Test func statusBelongsToItsRequestAndCancelIsPerRequest() throws {
        let base = try folder(); defer { try? FileManager.default.removeItem(at: base) }
        let directory = InAppSetup.directory(applicationSupport: base), id = UUID(), other = UUID()
        try InAppSetup.report(.init(id: id, progress: .downloading(received: 25, total: 100)), directory: directory)
        #expect(InAppSetup.status(id: id, directory: directory)?.fraction == 0.25)
        #expect(InAppSetup.status(id: other, directory: directory) == nil)
        try InAppSetup.cancel(id: id, directory: directory)
        #expect(InAppSetup.isCancelled(id: id, directory: directory) && !InAppSetup.isCancelled(id: other, directory: directory))
        InAppSetup.clearCancel(id: id, directory: directory)
        #expect(!InAppSetup.isCancelled(id: id, directory: directory))
    }

    @Test func anInstalledVersionIsOnlyIntactWhileItsFilesAreUnchanged() throws {
        let root = try folder(); defer { try? FileManager.default.removeItem(at: root) }
        let name = "Castor-v9.9.9-macos_arm64", place = root.appendingPathComponent(name)
        let app = place.appendingPathComponent("Castor.app")
        try FileManager.default.createDirectory(at: app, withIntermediateDirectories: true)
        let file = app.appendingPathComponent("main"); try Data("new".utf8).write(to: file)
        let installed = DesktopInstalledApp(version: "v9.9.9", platform: "macos_arm64", folder: name,
                                            files: ["Castor.app/main": try PackageIntegrity.sha256(file: file)])
        #expect(!DesktopInstaller.isIntact(installed, root: root))
        try JSONEncoder().encode(installed).write(to: place.appendingPathComponent("CastorInstall.json"))
        #expect(DesktopInstaller.isIntact(installed, root: root))
        try Data("old".utf8).write(to: file)
        #expect(!DesktopInstaller.isIntact(installed, root: root))
    }

    @Test func onlyHigherNumbersAreNewer() {
        for (tag, version, newer) in [("v1.1.2", "1.1.1", true), ("v1.2.0", "1.1.9", true), ("v1.10.0", "1.9.0", true), ("v2.0", "1.9.9", true),
                                      ("v1.1.1", "1.1.1", false), ("v1.1.0", "1.1.1", false), ("v1.0.0-e-ui3", "1.0.0", false),
                                      ("v1.1", "1.1.0", false), ("latest", "1.0.0", false), ("v1..2", "1.0.0", false),
                                      ("v1.1.1-a", "1.1.1", true), ("v1.1.1a", "1.1.1", true), ("v1.1.1-a", "1.1.1-a", false),
                                      ("v1.1.1-b", "1.1.1-a", true), ("v1.1.1", "1.1.1-a", false), ("v1.1.2", "1.1.1-a", true),
                                      ("v1.1.1-a", "1.1.2", false), ("v1.1.1-beta", "1.1.1", false)] {
            #expect(InAppSetup.isNewer(tag: tag, than: version) == newer, "\(tag) over \(version)")
        }
    }

    @Test func aRevisionIsShownInParentheses() {
        #expect(InAppSetup.displayName("v1.1.1-a") == "v1.1.1 (a)")
        #expect(InAppSetup.displayName("1.1.1-a") == "1.1.1 (a)")
        #expect(InAppSetup.displayName("v1.1.1") == "v1.1.1")
        #expect(InAppSetup.displayName("v1.0.0-e-ui3") == "v1.0.0-e-ui3")
    }

    #if os(macOS)
    private func app(_ url: URL, _ text: String) throws {
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        try Data(text.utf8).write(to: url.appendingPathComponent("mark"))
    }
    private func mark(_ url: URL) -> String? { try? String(contentsOf: url.appendingPathComponent("mark"), encoding: .utf8) }

    @Test func aProcessThatEndedIsNoticed() throws {
        let process = Process(); process.executableURL = URL(fileURLWithPath: "/bin/sleep"); process.arguments = ["30"]
        try process.run()
        #expect(!InAppSetup.hasQuit(process.processIdentifier))
        process.terminate(); process.waitUntilExit()
        #expect(InAppSetup.hasQuit(process.processIdentifier))
        #expect(!InAppSetup.hasQuit(0))
    }

    @Test func aCopyIsReplacedWhereItIsAndTheOldOneIsKept() throws {
        let base = try folder(); defer { try? FileManager.default.removeItem(at: base) }
        let target = base.appendingPathComponent("Apps/Castor.app"), source = base.appendingPathComponent("Versions/v2/Castor.app")
        let bin = base.appendingPathComponent("bin/Castor.app")
        try app(target, "old"); try app(source, "new")
        try FileManager.default.createDirectory(at: bin.deletingLastPathComponent(), withIntermediateDirectories: true)
        let versions = base.appendingPathComponent("Versions")
        #expect(InAppSetup.replacesInPlace(app: target, versionsRoot: versions))
        #expect(!InAppSetup.replacesInPlace(app: source, versionsRoot: versions))
        #expect(!InAppSetup.replacesInPlace(app: base.appendingPathComponent("AppTranslocation/x/d/Castor.app"), versionsRoot: versions))
        try InAppSetup.replace(app: target, with: source) { try FileManager.default.moveItem(at: $0, to: bin); return bin }
        #expect(mark(target) == "new" && mark(bin) == "old" && mark(source) == "new")
        #expect(try FileManager.default.contentsOfDirectory(atPath: target.deletingLastPathComponent().path) == ["Castor.app"])
    }

    @Test func aRefusedReplacementLeavesTheOldApp() throws {
        struct Refused: Error {}
        let base = try folder(); defer { try? FileManager.default.removeItem(at: base) }
        let target = base.appendingPathComponent("Apps/Castor.app"), source = base.appendingPathComponent("Versions/v2/Castor.app")
        try app(target, "old"); try app(source, "new")
        #expect(throws: Refused.self) { try InAppSetup.replace(app: target, with: source) { _ in throw Refused() } }
        #expect(mark(target) == "old")
        #expect(try FileManager.default.contentsOfDirectory(atPath: target.deletingLastPathComponent().path) == ["Castor.app"])
    }
    #endif
}
