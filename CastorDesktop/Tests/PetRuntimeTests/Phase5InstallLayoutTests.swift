import ArilsCore
import Foundation
import Testing
@testable import PetRuntime
#if canImport(Darwin)
import Darwin
#endif

private func layoutTemp(_ label: String) throws -> URL {
    let raw = FileManager.default.temporaryDirectory
        .appendingPathComponent("castor-phase5-b5-\(label)-\(UUID().uuidString)", isDirectory: true)
    try FileManager.default.createDirectory(at: raw, withIntermediateDirectories: true)
    #if canImport(Darwin)
    return URL(fileURLWithPath: realpath(raw.path, nil).map { String(cString: $0) } ?? raw.path, isDirectory: true)
    #else
    return raw
    #endif
}

private func layoutRecord(_ folder: String, component: DesktopHelperComponent? = nil) -> DesktopInstalledApp {
    let version = folder.split(separator: "-").dropFirst().first.map(String.init) ?? "v1"
    let stem = component?.stem ?? "Castor"
    let app = "\(stem).app/Contents/MacOS/\(stem)"
    return DesktopInstalledApp(version: version, platform: "macos_arm64", folder: folder, component: component,
                               files: [app: String(repeating: "0", count: 64)])
}

private func layoutWriteApp(folder root: URL, app: DesktopInstalledApp) throws {
    let manager = FileManager.default
    let folder = root.appendingPathComponent(app.folder)
    let stem = app.component?.stem ?? "Castor"
    let executable = folder.appendingPathComponent("\(stem).app/Contents/MacOS/\(stem)")
    try manager.createDirectory(at: executable.deletingLastPathComponent(), withIntermediateDirectories: true)
    try Data("app".utf8).write(to: executable)
    try JSONEncoder().encode(app).write(to: folder.appendingPathComponent("CastorInstall.json"))
}

private func layoutSelect(root: URL, app: DesktopInstalledApp) throws {
    let meta = root.appendingPathComponent(".CastorInstaller")
    try FileManager.default.createDirectory(at: meta, withIntermediateDirectories: true)
    try JSONEncoder().encode(app).write(to: meta.appendingPathComponent("CurrentInstall.json"))
}

private func layoutErrorName(_ error: Error) -> String {
    if let layout = error as? DesktopInstallLayout.LayoutError { return "LayoutError.\(layout)" }
    if error is DesktopInstaller.InstallError { return "InstallError" }
    return "\(type(of: error))"
}

private func layoutTree(_ folder: URL) -> [String] {
    let manager = FileManager.default
    var lines: [String] = []
    for path in ((try? manager.subpathsOfDirectory(atPath: folder.path)) ?? []).sorted() {
        let full = folder.appendingPathComponent(path)
        if let link = try? manager.destinationOfSymbolicLink(atPath: full.path) {
            lines.append("\(path) -> \(link.replacingOccurrences(of: folder.path, with: "ROOT"))")
        } else if let attrs = try? manager.attributesOfItem(atPath: full.path) {
            if attrs[.type] as? FileAttributeType == .typeDirectory { lines.append("\(path)/") }
            else { lines.append("\(path) \(((try? Data(contentsOf: full))?.count) ?? 0)") }
        }
    }
    return lines
}

#if !os(Windows)
@Test func phase5InstallLayoutLinksAndRemovesMatchAcrossBackends() throws {
    for backend in [CoreBackend.swift, .rust] {
        let base = try layoutTemp("link-\(backend)")
        defer { try? FileManager.default.removeItem(at: base) }
        let root = base.appendingPathComponent("Versions"), launch = base.appendingPathComponent("Applications")
        let legacy = launch
        let app = layoutRecord("Castor-v1-macos_arm64")
        try layoutWriteApp(folder: root, app: app)
        try layoutSelect(root: root, app: app)
        let link = launch.appendingPathComponent("Castor.app")
        let target = root.appendingPathComponent(app.folder).appendingPathComponent("Castor.app")
        try DesktopInstallLayout.linkLaunchEntry(app, root: root, launchFolder: launch,
                                                  legacyRoots: [legacy], backend: backend)
        #expect(try FileManager.default.destinationOfSymbolicLink(atPath: link.path) == target.path)
        // Idempotent replacement.
        try DesktopInstallLayout.linkLaunchEntry(app, root: root, launchFolder: launch,
                                                  legacyRoots: [legacy], backend: backend)
        #expect(try FileManager.default.destinationOfSymbolicLink(atPath: link.path) == target.path)
        // A link to another version inside the versions root is replaceable.
        let other = root.appendingPathComponent("Castor-v0-macos_arm64/Castor.app")
        try FileManager.default.createDirectory(at: other, withIntermediateDirectories: true)
        try FileManager.default.removeItem(at: link)
        try FileManager.default.createSymbolicLink(at: link, withDestinationURL: other)
        try DesktopInstallLayout.linkLaunchEntry(app, root: root, launchFolder: launch,
                                                  legacyRoots: [legacy], backend: backend)
        #expect(try FileManager.default.destinationOfSymbolicLink(atPath: link.path) == target.path)
        // removeLaunchEntry removes exactly the matching link only.
        DesktopInstallLayout.removeLaunchEntry(app, root: root, launchFolder: launch, backend: backend)
        #expect(!FileManager.default.fileExists(atPath: link.path))
        try FileManager.default.createSymbolicLink(at: link, withDestinationURL: other)
        DesktopInstallLayout.removeLaunchEntry(app, root: root, launchFolder: launch, backend: backend)
        #expect(try FileManager.default.destinationOfSymbolicLink(atPath: link.path) == other.path)
        // A real directory/file is occupied and kept.
        try FileManager.default.removeItem(at: link)
        try FileManager.default.createDirectory(at: link, withIntermediateDirectories: false)
        try Data("mine".utf8).write(to: link.appendingPathComponent("mine.txt"))
        var occupied = false
        do { try DesktopInstallLayout.linkLaunchEntry(app, root: root, launchFolder: launch,
                                                      legacyRoots: [legacy], backend: backend) }
        catch let error as DesktopInstallLayout.LayoutError { occupied = error == .occupied }
        #expect(occupied)
        #expect(try Data(contentsOf: link.appendingPathComponent("mine.txt")) == Data("mine".utf8))
        // Link elsewhere is occupied.
        try FileManager.default.removeItem(at: link)
        let outside = base.appendingPathComponent("Elsewhere/Castor.app")
        try FileManager.default.createDirectory(at: outside.deletingLastPathComponent(), withIntermediateDirectories: true)
        try FileManager.default.createSymbolicLink(at: link, withDestinationURL: outside)
        do {
            try DesktopInstallLayout.linkLaunchEntry(app, root: root, launchFolder: launch,
                                                     legacyRoots: [legacy], backend: backend)
            Issue.record("outside link must be occupied")
        } catch let error as DesktopInstallLayout.LayoutError { #expect(error == .occupied) }
        #expect(try FileManager.default.destinationOfSymbolicLink(atPath: link.path) == outside.path)
    }
}

@Test func phase5InstallLayoutLegacyAndSelectionRulesMatchSwift() throws {
    let base = try layoutTemp("rules")
    defer { try? FileManager.default.removeItem(at: base) }
    let root = base.appendingPathComponent("Versions"), launch = base.appendingPathComponent("Applications")
    let app = layoutRecord("Castor-v1-macos_arm64")
    try layoutWriteApp(folder: root, app: app)
    try layoutSelect(root: root, app: app)
    let link = launch.appendingPathComponent("Castor.app")
    let target = root.appendingPathComponent(app.folder).appendingPathComponent("Castor.app")
    // Legacy folder with a matching record is replaceable.
    let legacyFolder = launch.appendingPathComponent("Castor-v0-macos_arm64")
    try FileManager.default.createDirectory(at: legacyFolder.appendingPathComponent("Castor.app"), withIntermediateDirectories: true)
    try JSONEncoder().encode(layoutRecord("Castor-v0-macos_arm64")).write(to: legacyFolder.appendingPathComponent("CastorInstall.json"))
    try FileManager.default.createSymbolicLink(at: link, withDestinationURL: legacyFolder.appendingPathComponent("Castor.app"))
    var results: [(CoreBackend, String)] = []
    for backend in [CoreBackend.swift, .rust] {
        // Reset the link before each backend attempt.
        try? FileManager.default.removeItem(at: link)
        try FileManager.default.createSymbolicLink(at: link, withDestinationURL: legacyFolder.appendingPathComponent("Castor.app"))
        do {
            try DesktopInstallLayout.linkLaunchEntry(app, root: root, launchFolder: launch,
                                                     legacyRoots: [launch], backend: backend)
            results.append((backend, "linked"))
            #expect(try FileManager.default.destinationOfSymbolicLink(atPath: link.path) == target.path)
        } catch { results.append((backend, layoutErrorName(error))) }
    }
    #expect(results[0].1 == results[1].1 && results[1].1 == "linked")
    // Legacy folder without a record is occupied on both.
    let unknown = launch.appendingPathComponent("Castor-v8-macos_arm64")
    try FileManager.default.createDirectory(at: unknown.appendingPathComponent("Castor.app"), withIntermediateDirectories: true)
    results = []
    for backend in [CoreBackend.swift, .rust] {
        try? FileManager.default.removeItem(at: link)
        try FileManager.default.createSymbolicLink(at: link, withDestinationURL: unknown.appendingPathComponent("Castor.app"))
        do {
            try DesktopInstallLayout.linkLaunchEntry(app, root: root, launchFolder: launch,
                                                     legacyRoots: [launch], backend: backend)
            results.append((backend, "linked"))
        } catch { results.append((backend, layoutErrorName(error))) }
        #expect(try FileManager.default.destinationOfSymbolicLink(atPath: link.path) == unknown.appendingPathComponent("Castor.app").path)
    }
    #expect(results[0].1 == results[1].1 && results[1].1 == "LayoutError.occupied")
    // Legacy folder already gone: compare backend results (Foundation may keep
    // /private path spellings different; both must agree).
    try? FileManager.default.removeItem(at: unknown.appendingPathComponent("Castor.app"))
    try? FileManager.default.removeItem(at: unknown)
    results = []
    for backend in [CoreBackend.swift, .rust] {
        try? FileManager.default.removeItem(at: link)
        try FileManager.default.createSymbolicLink(at: link, withDestinationURL: unknown.appendingPathComponent("Castor.app"))
        do {
            try DesktopInstallLayout.linkLaunchEntry(app, root: root, launchFolder: launch,
                                                     legacyRoots: [launch], backend: backend)
            results.append((backend, "linked"))
        } catch { results.append((backend, layoutErrorName(error))) }
    }
    #expect(results[0].1 == results[1].1, "\(results)")
    // Wrong selected app folder and invalid selection record.
    let wrongApp = layoutRecord("Castor-v9-macos_arm64")
    for backend in [CoreBackend.swift, .rust] {
        do {
            try DesktopInstallLayout.linkLaunchEntry(wrongApp, root: root, launchFolder: launch,
                                                     legacyRoots: [launch], backend: backend)
            Issue.record("notSelected expected")
        } catch let error as DesktopInstallLayout.LayoutError { #expect(error == .notSelected) }
    }
    try Data("{".utf8).write(to: root.appendingPathComponent(".CastorInstaller/CurrentInstall.json"))
    for backend in [CoreBackend.swift, .rust] {
        do {
            try DesktopInstallLayout.linkLaunchEntry(app, root: root, launchFolder: launch,
                                                     legacyRoots: [launch], backend: backend)
            Issue.record("invalidManifest expected")
        } catch { #expect(layoutErrorName(error) == "DecodingError") }
    }
}

@Test func phase5InstallLayoutSelectedRootAndRetireMatchAcrossBackends() throws {
    for backend in [CoreBackend.swift, .rust] {
        let base = try layoutTemp("retire-\(backend)")
        defer { try? FileManager.default.removeItem(at: base) }
        let root = base.appendingPathComponent("Versions"), legacy = base.appendingPathComponent("Applications")
        let bin = base.appendingPathComponent("Bin")
        try FileManager.default.createDirectory(at: bin, withIntermediateDirectories: true)
        let current = layoutRecord("Castor-v2-macos_arm64")
        try layoutWriteApp(folder: root, app: current)
        try layoutSelect(root: root, app: current)
        // selectedRoot: new root wins when selected.
        #expect(DesktopInstallLayout.selectedRoot(root: root, legacyRoot: legacy, backend: backend) == root)
        let old = layoutRecord("Castor-v1-macos_arm64")
        try layoutWriteApp(folder: legacy, app: old)
        try layoutSelect(root: legacy, app: old)
        #expect(DesktopInstallLayout.selectedRoot(root: root, legacyRoot: legacy, backend: backend) == root)
        // Without a new selection the legacy root wins while its folder exists.
        try FileManager.default.removeItem(at: root.appendingPathComponent(".CastorInstaller"))
        #expect(DesktopInstallLayout.selectedRoot(root: root, legacyRoot: legacy, backend: backend) == legacy)
        try layoutSelect(root: root, app: current)
        // Retire: trash leaves a folder once -> count 0 and stops before receipt/meta.
        var leave = true
        let trash: (URL) throws -> Void = { item in
            if leave { leave = false; return }
            try FileManager.default.moveItem(at: item, to: bin.appendingPathComponent(UUID().uuidString))
        }
        let first = try DesktopInstallLayout.retireLegacyVersions(legacyRoot: legacy, root: root, component: nil,
                                                                  emptyFolders: [], trash: trash, backend: backend)
        #expect(first == 0)
        #expect(FileManager.default.fileExists(atPath: legacy.appendingPathComponent(old.folder).path))
        // A real trash removes the version, receipt and metadata; foreign stays.
        try FileManager.default.createDirectory(at: legacy.appendingPathComponent("Foreign"), withIntermediateDirectories: true)
        let second = try DesktopInstallLayout.retireLegacyVersions(legacyRoot: legacy, root: root, component: nil,
                                                                   emptyFolders: [], trash: trash, backend: backend)
        #expect(second == 1)
        #expect(!FileManager.default.fileExists(atPath: legacy.appendingPathComponent(old.folder).path))
        #expect(!FileManager.default.fileExists(atPath: legacy.appendingPathComponent(".CastorInstaller").path))
        #expect(!FileManager.default.fileExists(atPath: legacy.appendingPathComponent("CurrentInstall.json").path))
        #expect(FileManager.default.fileExists(atPath: legacy.appendingPathComponent("Foreign").path))
    }
    // Empty folder cleanup with only .DS_Store is performed after meta trash.
    for backend in [CoreBackend.swift, .rust] {
        let base = try layoutTemp("empty-\(backend)")
        defer { try? FileManager.default.removeItem(at: base) }
        let root = base.appendingPathComponent("Versions"), legacy = base.appendingPathComponent("Helper")
        let current = layoutRecord("Castor-v2-macos_arm64")
        try layoutWriteApp(folder: root, app: current)
        try layoutSelect(root: root, app: current)
        let meta = legacy.appendingPathComponent(".CastorInstaller")
        try FileManager.default.createDirectory(at: meta, withIntermediateDirectories: true)
        try Data("{}".utf8).write(to: meta.appendingPathComponent("marker"))
        let extra = legacy.appendingPathComponent("Nested")
        try FileManager.default.createDirectory(at: extra, withIntermediateDirectories: true)
        try Data("x".utf8).write(to: extra.appendingPathComponent(".DS_Store"))
        let count = try DesktopInstallLayout.retireLegacyVersions(legacyRoot: legacy, root: root, component: nil,
                                                                  emptyFolders: [extra], trash: { _ in }, backend: backend)
        #expect(count == 0)
        #expect(!FileManager.default.fileExists(atPath: extra.path))
    }
}

@Test func phase5InstallLayoutRetireTrashErrorPropagatesSameError() throws {
    struct TrashFailure: Error {}
    for backend in [CoreBackend.swift, .rust] {
        let base = try layoutTemp("trashfail-\(backend)")
        defer { try? FileManager.default.removeItem(at: base) }
        let root = base.appendingPathComponent("Versions"), legacy = base.appendingPathComponent("Applications")
        let current = layoutRecord("Castor-v2-macos_arm64")
        try layoutWriteApp(folder: root, app: current)
        try layoutSelect(root: root, app: current)
        let old = layoutRecord("Castor-v1-macos_arm64")
        try layoutWriteApp(folder: legacy, app: old)
        try layoutSelect(root: legacy, app: old)
        try JSONEncoder().encode(old).write(to: legacy.appendingPathComponent("CurrentInstall.json"))
        do {
            _ = try DesktopInstallLayout.retireLegacyVersions(legacyRoot: legacy, root: root, component: nil,
                                                              emptyFolders: [], trash: { _ in throw TrashFailure() }, backend: backend)
            Issue.record("trash error must propagate")
        } catch is TrashFailure {}
        #expect(FileManager.default.fileExists(atPath: legacy.appendingPathComponent(old.folder).path))
        #expect(FileManager.default.fileExists(atPath: legacy.appendingPathComponent("CurrentInstall.json").path))
    }
}
#endif

#if DEBUG && CASTOR_RUST_CORE
@Test func phase5InstallLayoutCountsActivityAndUsesTheDebugHook() throws {
    let base = try layoutTemp("activity")
    defer { try? FileManager.default.removeItem(at: base) }
    let root = base.appendingPathComponent("Versions")
    var legacyRoot: URL? = nil
    func capture(_ body: () throws -> Void) rethrows -> (rust: Int, fallback: Int) {
        RustCoreActivity.beginThreadCapture()
        defer { RustCoreActivity.endThreadCapture() }
        try body()
        return RustCoreActivity.threadCounts(.installLayout)
    }
    var selected: URL?
    let read = try capture {
        selected = DesktopInstallLayout.selectedRoot(root: root, legacyRoot: legacyRoot, backend: .rust)
    }
    #expect(selected == root)
    #expect(read.rust == 1 && read.fallback == 0, "\(read)")
    #if DEBUG && !os(Windows)
    let app = layoutRecord("Castor-v1-macos_arm64")
    try layoutWriteApp(folder: root, app: app)
    try layoutSelect(root: root, app: app)
    let launch = base.appendingPathComponent("Applications")
    RustPhase5TestHooks.failNext(.installLayout)
    var counts: (rust: Int, fallback: Int)?
    try capture {
        try DesktopInstallLayout.linkLaunchEntry(app, root: root, launchFolder: launch,
                                                 legacyRoots: [launch], backend: .rust)
        counts = RustCoreActivity.threadCounts(.installLayout)
    }
    #expect(counts?.rust == 0 && counts?.fallback == 1, "\(String(describing: counts))")
    #expect(FileManager.default.fileExists(atPath: launch.appendingPathComponent("Castor.app").path))
    // The hook is consumed; the next Rust call works and counts one Rust run.
    let next = try capture {
        DesktopInstallLayout.removeLaunchEntry(app, root: root, launchFolder: launch, backend: .rust)
    }
    #expect(next.rust == 1 && next.fallback == 0, "\(next)")
    #expect(!FileManager.default.fileExists(atPath: launch.appendingPathComponent("Castor.app").path))
    #endif
    _ = legacyRoot
}
#endif
