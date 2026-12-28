import ArilsCore
import Foundation
import Testing
@testable import PetRuntime

private struct FlowZipEntry {
    var name: String
    var data: Data
    var mode: UInt32 = 0o100644
}

private let flowCRCTable: [UInt32] = (0..<256).map { n in
    (0..<8).reduce(UInt32(n)) { c, _ in c & 1 == 1 ? 0xEDB88320 ^ (c >> 1) : c >> 1 }
}

private func flowCRC32(_ data: Data) -> UInt32 {
    ~data.reduce(~UInt32(0)) { table, byte in flowCRCTable[Int((table ^ UInt32(byte)) & 255)] ^ (table >> 8) }
}

/// Stored ZIP builder; sufficient for PackageZIP.validate and the install flow.
private func flowZIP(_ entries: [FlowZipEntry]) -> Data {
    var out = Data(), central = Data()
    func le(_ value: UInt64, _ count: Int, _ target: inout Data) {
        for index in 0..<count { target.append(UInt8(truncatingIfNeeded: value >> UInt64(index * 8))) }
    }
    for entry in entries {
        let name = Data(entry.name.utf8), offset = out.count, crc = UInt64(flowCRC32(entry.data))
        le(0x0403_4b50, 4, &out); le(20, 2, &out); le(0, 2, &out); le(0, 2, &out)
        le(0, 4, &out); le(crc, 4, &out); le(UInt64(entry.data.count), 4, &out); le(UInt64(entry.data.count), 4, &out)
        le(UInt64(name.count), 2, &out); le(0, 2, &out); out.append(name); out.append(entry.data)
        le(0x0201_4b50, 4, &central); le(0x031e, 2, &central); le(20, 2, &central)
        le(0, 2, &central); le(0, 2, &central); le(0, 4, &central); le(crc, 4, &central)
        le(UInt64(entry.data.count), 4, &central); le(UInt64(entry.data.count), 4, &central)
        le(UInt64(name.count), 2, &central); le(0, 2, &central); le(0, 2, &central)
        le(0, 2, &central); le(0, 2, &central); le(UInt64(entry.mode) << 16, 4, &central)
        le(UInt64(offset), 4, &central); central.append(name)
    }
    let centralOffset = out.count
    out.append(central)
    le(0x0605_4b50, 4, &out); le(0, 2, &out); le(0, 2, &out)
    le(UInt64(entries.count), 2, &out); le(UInt64(entries.count), 2, &out)
    le(UInt64(central.count), 4, &out); le(UInt64(centralOffset), 4, &out); le(0, 2, &out)
    return out
}

private enum FlowFailure: Error { case injected(UUID) }

private func flowTempRoot(_ label: String) throws -> URL {
    let root = FileManager.default.temporaryDirectory
        .appendingPathComponent("castor-phase5-b3-\(label)-\(UUID().uuidString)", isDirectory: true)
    try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    return root
}

private func flowAppFiles(_ version: String, marker: String = "run") -> [String: Data] {
    ["CastorPet.exe": Data("\(marker)-\(version)".utf8), "swiftCore.dll": Data("dll-\(version)".utf8)]
}

private struct FlowReleaseFixture {
    let archive: Data
    let extractByHash: [String: [String: Data]]
    let patchData: Data?
    let release: DesktopRelease
    let manifest: DesktopDownloadManifest
    let asset: String
}

private func flowFixture(
    version: String,
    files: [String: Data],
    previousFiles: [String: Data]? = nil,
    platform: String = "windows_x86_64",
    includeInventory: Bool = false,
    patchFiles: [String: Data]? = nil,
    corruptPatch: Bool = false
) throws -> FlowReleaseFixture {
    let asset = "Castor-\(version)-\(platform).zip"
    let archive = flowZIP(files.sorted { $0.key < $1.key }.map { FlowZipEntry(name: $0.key, data: $0.value) })
    var archives: [String: Data] = [asset: archive]
    var assets: [DesktopRelease.Asset] = [.init(name: asset,
        browser_download_url: "https://github.com/Methurcoder/Castor/releases/download/\(version)/\(asset)",
        size: Int64(archive.count))]
    var inventory: DesktopDownloadManifest.UpdateFile?
    var patch: DesktopDownloadManifest.UpdateFile?
    var patchData: Data?
    if includeInventory {
        let stem = "Castor-\(version)-\(platform)"
        let inventoryName = stem + ".files.json"
        let filesObject = files.reduce(into: [String: Any]()) { all, item in
            all[item.key] = ["sha256": PackageIntegrity.sha256(item.value), "bytes": item.value.count]
        }
        var inventoryObject: [String: Any] = ["schema": 1, "files": filesObject]
        if let patchFiles { inventoryObject["patch"] = patchFiles.keys.sorted() }
        let inventoryData = try JSONSerialization.data(withJSONObject: inventoryObject, options: [.sortedKeys])
        archives[inventoryName] = inventoryData
        assets.append(.init(name: inventoryName,
            browser_download_url: "https://github.com/Methurcoder/Castor/releases/download/\(version)/\(inventoryName)",
            size: Int64(inventoryData.count)))
        inventory = .init(asset: inventoryName, sha256: PackageIntegrity.sha256(inventoryData), bytes: Int64(inventoryData.count))
        if let patchFiles {
            let patchName = stem + "-patch.zip"
            let normal = flowZIP(patchFiles.sorted { $0.key < $1.key }.map { FlowZipEntry(name: $0.key, data: $0.value) })
            let bytes = corruptPatch ? Data(normal.reversed()) : normal
            archives[patchName] = bytes
            patchData = bytes
            assets.append(.init(name: patchName,
                browser_download_url: "https://github.com/Methurcoder/Castor/releases/download/\(version)/\(patchName)",
                size: Int64(bytes.count)))
            patch = .init(asset: patchName, sha256: PackageIntegrity.sha256(bytes), bytes: Int64(bytes.count))
        }
    }
    let release = DesktopRelease(tag_name: version, draft: false, prerelease: false, assets: assets)
    let package = DesktopDownloadManifest.Package(asset: asset, sha256: PackageIntegrity.sha256(archive),
        bytes: Int64(archive.count), inventory: inventory, patch: patch)
    let manifest = DesktopDownloadManifest(schema: 1, version: version, platforms: [platform: package])
    var extractByHash = [PackageIntegrity.sha256(archive) + ".zip": files]
    if let patchData, let patchFiles { extractByHash[PackageIntegrity.sha256(patchData) + ".zip"] = patchFiles }
    return FlowReleaseFixture(archive: archive, extractByHash: extractByHash, patchData: patchData, release: release, manifest: manifest, asset: asset)
}

private func flowSnapshot(_ root: URL) -> String {
    let manager = FileManager.default
    let uuid = try! NSRegularExpression(pattern: "[0-9A-Fa-f]{8}(-[0-9A-Fa-f]{4}){3}-[0-9A-Fa-f]{12}")
    func plain(_ text: String) -> String {
        uuid.stringByReplacingMatches(in: text, range: NSRange(text.startIndex..., in: text), withTemplate: "ID")
    }
    var lines: [String] = []
    for path in ((try? manager.subpathsOfDirectory(atPath: root.path)) ?? []) {
        let full = root.appendingPathComponent(path)
        guard let attrs = try? manager.attributesOfItem(atPath: full.path) else { continue }
        let mode = String((attrs[.posixPermissions] as? Int ?? 0) & 0o777, radix: 8)
        if let link = try? manager.destinationOfSymbolicLink(atPath: full.path) {
            lines.append("\(path) -> \(plain(link.replacingOccurrences(of: root.path, with: "ROOT")))")
        } else if attrs[.type] as? FileAttributeType == .typeDirectory {
            lines.append("\(path)/ \(mode)")
        } else {
            let data = (try? Data(contentsOf: full)) ?? Data()
            if path.hasSuffix("Install.json"), let object = try? JSONSerialization.jsonObject(with: data),
               let normalized = try? JSONSerialization.data(withJSONObject: object, options: [.sortedKeys]) {
                lines.append("\(plain(path)) \(mode) \(String(decoding: normalized, as: UTF8.self))")
            } else {
                lines.append("\(plain(path)) \(mode) \(data.count) \(flowCRC32(data))")
            }
        }
    }
    return plain(lines.sorted().joined(separator: "\n"))
}

private func flowDownload(_ archives: [String: Data]) -> @Sendable (URL, URL) async throws -> Void {
    { url, destination in
        guard let data = archives[url.lastPathComponent] else { throw FlowFailure.injected(UUID()) }
        try data.write(to: destination)
    }
}

private func flowExtract(_ fixture: FlowReleaseFixture, stripLast: String? = nil) -> @Sendable (URL, URL) async throws -> Void {
    { archive, destination in
        let bytes = try Data(contentsOf: archive)
        let key = PackageIntegrity.sha256(bytes) + ".zip"
        guard var payload = fixture.extractByHash[key] else { throw FlowFailure.injected(UUID()) }
        if let stripLast, !stripLast.isEmpty { payload.removeValue(forKey: stripLast) }
        for (path, data) in payload {
            let target = destination.appendingPathComponent(path)
            try FileManager.default.createDirectory(at: target.deletingLastPathComponent(), withIntermediateDirectories: true)
            try data.write(to: target)
        }
    }
}

private func flowInstall(_ fixture: FlowReleaseFixture, root: URL, archives: [String: Data],
                         backend: CoreBackend, repair: Bool = false,
                         download: (@Sendable (URL, URL) async throws -> Void)? = nil,
                         extract: (@Sendable (URL, URL) async throws -> Void)? = nil,
                         stamp: (@Sendable (URL) throws -> Void)? = nil,
                         progress: (@Sendable (DesktopInstallProgress) -> Void)? = nil) async throws -> DesktopInstalledApp {
    try await DesktopInstaller.install(root: root, release: fixture.release, manifest: fixture.manifest,
        platform: "windows_x86_64", repair: repair, extract: extract ?? flowExtract(fixture),
        stamp: stamp ?? { _ in }, download: download ?? flowDownload(archives), progress: progress, backend: backend)
}

@Test func phase5InstallFlowFullUpdateRepairPruneAndUninstallOnBothBackends() async throws {
    for backend in [CoreBackend.swift, .rust] {
        let root = try flowTempRoot("cycle-\(backend)")
        let bin = try flowTempRoot("bin")
        defer { try? FileManager.default.removeItem(at: root); try? FileManager.default.removeItem(at: bin) }
        let files1 = flowAppFiles("v1", marker: "one"), files2 = flowAppFiles("v2", marker: "two")
        let f1 = try flowFixture(version: "v1", files: files1), f2 = try flowFixture(version: "v2", files: files2)
        let archives = [f1.asset: f1.archive, f2.asset: f2.archive]
        let first = try await flowInstall(f1, root: root, archives: archives, backend: backend)
        #expect(first.version == "v1")
        try Data("user pet".utf8).write(to: root.appendingPathComponent("UserPet.json"))
        // Keep the previous version runnable as an independent marker file.
        let marker1 = root.appendingPathComponent(first.folder).appendingPathComponent("CastorPet.exe")
        #expect(try Data(contentsOf: marker1) == files1["CastorPet.exe"])
        let second = try await flowInstall(f2, root: root, archives: archives, backend: backend)
        #expect(second.version == "v2" && second.folder == "Castor-v2-windows_x86_64")
        #expect(try DesktopInstaller.selected(root: root)?.folder == second.folder)
        #expect(FileManager.default.fileExists(atPath: marker1.path))
        #expect(f1.release.tag_name == "v1")
        let repaired = try await flowInstall(f2, root: root, archives: archives, backend: backend, repair: true)
        #expect(repaired.folder.hasPrefix("Castor-v2-windows_x86_64-repair-"))
        let trash: (URL) throws -> Void = { item in
            try FileManager.default.moveItem(at: item, to: bin.appendingPathComponent(UUID().uuidString))
        }
        let pruned = try DesktopInstaller.pruneOldVersions(root: root, trash: trash, backend: backend)
        #expect(pruned == 1)
        #expect(!FileManager.default.fileExists(atPath: root.appendingPathComponent(first.folder).path))
        try DesktopInstaller.uninstall(root: root, backend: backend)
        #expect(try DesktopInstaller.selected(root: root) == nil)
        #expect(FileManager.default.fileExists(atPath: root.appendingPathComponent("UserPet.json").path))
        #expect(!FileManager.default.fileExists(atPath: root.appendingPathComponent(repaired.folder).path))
    }
}

@Test func phase5InstallFlowPatchOrderingAndCancellationNeverFetchesFull() async throws {
    let base = try flowTempRoot("patch")
    defer { try? FileManager.default.removeItem(at: base) }
    let files1 = flowAppFiles("v1"), changed = Data("two".utf8)
    let files2 = ["CastorPet.exe": Data("two".utf8), "swiftCore.dll": files1["swiftCore.dll"]!]
    let f1 = try flowFixture(version: "v1", files: files1)
    let f2 = try flowFixture(version: "v2", files: files2, previousFiles: files1,
                             includeInventory: true, patchFiles: ["CastorPet.exe": changed])
    var asked: [String] = []
    let tracker = FlowTracker()
    let download: @Sendable (URL, URL) async throws -> Void = { url, destination in
        let name = url.lastPathComponent
        tracker.record(name)
        if name.hasSuffix("-patch.zip") {
            throw CancellationError()
        }
        let data: Data
        if name == f2.asset { data = f2.archive }
        else if name.hasSuffix(".files.json") {
            data = try! JSONSerialization.data(withJSONObject: [
                "schema": 1,
                "patch": ["CastorPet.exe"],
                "files": files2.reduce(into: [String: Any]()) { all, item in
                    all[item.key] = ["sha256": PackageIntegrity.sha256(item.value), "bytes": item.value.count]
                },
            ], options: [.sortedKeys])
        } else if name.hasSuffix("-patch.zip") { data = Data() } else { throw FlowFailure.injected(UUID()) }
        try data.write(to: destination)
    }
    // The manifest's inventory URL is built from the actual fixture; install v1 first.
    let root = base.appendingPathComponent("root")
    let first = try await flowInstall(f1, root: root, archives: [f1.asset: f1.archive], backend: .swift)
    #expect(first.version == "v1")
    do {
        _ = try await flowInstall(f2, root: root, archives: [:], backend: .rust, download: download)
        Issue.record("Cancellation on patch download must abort")
    } catch is CancellationError {}
    #expect(try DesktopInstaller.selected(root: root)?.version == "v1")
    #expect(!tracker.names.contains(f2.asset))
    asked = tracker.names
    #expect(asked.first?.hasSuffix(".files.json") == true)
    #expect(asked.count == 2 && asked[1].hasSuffix("-patch.zip"))
    // Corrupt patch falls back to the full package in the same order.
    let tracker2 = FlowTracker()
    let root2 = base.appendingPathComponent("root2")
    let corrupt = try flowFixture(version: "v2", files: files2, previousFiles: files1,
                                  includeInventory: true, patchFiles: ["CastorPet.exe": changed], corruptPatch: true)
    _ = try await flowInstall(f1, root: root2, archives: [f1.asset: f1.archive], backend: .swift)
    let inventoryData = try JSONSerialization.data(withJSONObject: [
        "schema": 1,
        "patch": ["CastorPet.exe"],
        "files": files2.reduce(into: [String: Any]()) { all, item in
            all[item.key] = ["sha256": PackageIntegrity.sha256(item.value), "bytes": item.value.count]
        },
    ], options: [.sortedKeys])
    let patchAsset = "Castor-v2-windows_x86_64-patch.zip"
    let archives2: [String: Data] = [
        "Castor-v2-windows_x86_64.files.json": inventoryData,
        patchAsset: corrupt.patchData ?? Data(),
        corrupt.asset: corrupt.archive,
    ]
    let download2: @Sendable (URL, URL) async throws -> Void = { url, destination in
        tracker2.record(url.lastPathComponent)
        guard let data = archives2[url.lastPathComponent] else { throw FlowFailure.injected(UUID()) }
        try data.write(to: destination)
    }
    let installed = try await flowInstall(corrupt, root: root2, archives: archives2, backend: .rust, download: download2)
    #expect(installed.version == "v2")
    #expect(tracker2.names.count == 3)
    if tracker2.names.count >= 3 {
        #expect(tracker2.names[0].hasSuffix(".files.json"))
        #expect(tracker2.names[1].hasSuffix("-patch.zip"))
        #expect(tracker2.names[2] == corrupt.asset)
    }
}

private final class FlowTracker: @unchecked Sendable {
    private let lock = NSLock()
    private var values: [String] = []
    func record(_ value: String) { lock.lock(); values.append(value); lock.unlock() }
    var names: [String] { lock.lock(); defer { lock.unlock() }; return values }
}

@Test func phase5InstallFlowStopsAtCheckpointsKeepPreviousRunnableAndRecover() async throws {
    let base = try flowTempRoot("checkpoints")
    defer { try? FileManager.default.removeItem(at: base) }
    let files1 = flowAppFiles("v1", marker: "old"), files2 = flowAppFiles("v2", marker: "new")
    let f1 = try flowFixture(version: "v1", files: files1), f2 = try flowFixture(version: "v2", files: files2)
    for mode in ["download", "extract", "stamp"] {
        let root = base.appendingPathComponent(mode)
        let archives = [f1.asset: f1.archive, f2.asset: f2.archive]
        _ = try await flowInstall(f1, root: root, archives: archives, backend: .rust)
        let marker = root.appendingPathComponent("Castor-v1-windows_x86_64/CastorPet.exe")
        var failingDownload: (@Sendable (URL, URL) async throws -> Void)? = nil
        var failingExtract: (@Sendable (URL, URL) async throws -> Void)? = nil
        var failingStamp: (@Sendable (URL) throws -> Void)? = nil
        if mode == "download" { failingDownload = { _, _ in throw URLError(.notConnectedToInternet) } }
        if mode == "extract" { failingExtract = { _, _ in throw FlowFailure.injected(UUID()) } }
        if mode == "stamp" { failingStamp = { _ in throw FlowFailure.injected(UUID()) } }
        do {
            _ = try await flowInstall(f2, root: root, archives: archives, backend: .rust,
                download: failingDownload, extract: failingExtract, stamp: failingStamp)
        } catch {}
        #expect(try DesktopInstaller.selected(root: root)?.version == "v1", "\(mode)")
        #expect(try Data(contentsOf: marker) == files1["CastorPet.exe"], "\(mode)")
        let entries = (try? FileManager.default.contentsOfDirectory(atPath: root.path)) ?? []
        #expect(!entries.contains(where: { $0.hasPrefix(".castor-stage-") }), "\(mode): \(entries)")
        let recovered = try await flowInstall(f2, root: root, archives: archives, backend: .rust)
        #expect(recovered.version == "v2")
        #expect(try Data(contentsOf: marker) == files1["CastorPet.exe"])
    }
    // Stop after placing the complete new folder but before selecting it: the
    // next run selects it without downloading or extracting again.
    let placedRoot = base.appendingPathComponent("placed")
    let archives = [f1.asset: f1.archive, f2.asset: f2.archive]
    _ = try await flowInstall(f1, root: placedRoot, archives: archives, backend: .swift)
    let folder = "Castor-v2-windows_x86_64"
    let target = placedRoot.appendingPathComponent(folder)
    try FileManager.default.createDirectory(at: target, withIntermediateDirectories: true)
    var hashes: [String: String] = [:]
    for (path, data) in files2 {
        try data.write(to: target.appendingPathComponent(path))
        hashes[path] = PackageIntegrity.sha256(data)
    }
    let record = DesktopInstalledApp(version: "v2", platform: "windows_x86_64", folder: folder, files: hashes)
    try JSONEncoder().encode(record).write(to: target.appendingPathComponent("CastorInstall.json"))
    let calls = FlowTracker()
    let installed = try await flowInstall(f2, root: placedRoot, archives: archives, backend: .rust,
        download: { url, destination in calls.record(url.lastPathComponent); try await flowDownload(archives)(url, destination) })
    #expect(installed.folder == folder)
    #expect(calls.names.isEmpty)
    #expect(try DesktopInstaller.selected(root: placedRoot)?.folder == folder)
    let previous = try JSONDecoder().decode(DesktopInstalledApp.self,
        from: Data(contentsOf: DesktopInstaller.metadataRoot(root: placedRoot).appendingPathComponent("PreviousInstall.json")))
    #expect(previous.version == "v1")
}

@Test func phase5InstallFlowReadsSwiftRecordsAndSwiftReadsRustRecords() async throws {
    let root = try flowTempRoot("cross")
    defer { try? FileManager.default.removeItem(at: root) }
    let files1 = flowAppFiles("v1"), files2 = flowAppFiles("v2")
    let f1 = try flowFixture(version: "v1", files: files1), f2 = try flowFixture(version: "v2", files: files2)
    let archives = [f1.asset: f1.archive, f2.asset: f2.archive]
    // Swift writes the legacy receipt; Rust reads it as `previous` and migrates.
    let legacy = DesktopInstalledApp(version: "v1", platform: "windows_x86_64", folder: "Castor-v1-windows_x86_64",
        files: ["CastorPet.exe": PackageIntegrity.sha256(files1["CastorPet.exe"]!), "swiftCore.dll": PackageIntegrity.sha256(files1["swiftCore.dll"]!)])
    let legacyFolder = root.appendingPathComponent(legacy.folder)
    try FileManager.default.createDirectory(at: legacyFolder, withIntermediateDirectories: true)
    for (path, data) in files1 { try data.write(to: legacyFolder.appendingPathComponent(path)) }
    try JSONEncoder().encode(legacy).write(to: legacyFolder.appendingPathComponent("CastorInstall.json"))
    try JSONEncoder().encode(legacy).write(to: root.appendingPathComponent("CurrentInstall.json"))
    let second = try await flowInstall(f2, root: root, archives: archives, backend: .rust)
    #expect(second.version == "v2")
    #expect(!FileManager.default.fileExists(atPath: root.appendingPathComponent("CurrentInstall.json").path))
    let previous = try JSONDecoder().decode(DesktopInstalledApp.self,
        from: Data(contentsOf: DesktopInstaller.metadataRoot(root: root).appendingPathComponent("PreviousInstall.json")))
    #expect(previous.folder == legacy.folder)
    let swiftRead = try #require(try DesktopInstaller.selected(root: root))
    #expect(swiftRead.folder == second.folder && swiftRead.version == "v2")
    let rustRecord = try JSONDecoder().decode(DesktopInstalledApp.self,
        from: Data(contentsOf: root.appendingPathComponent(second.folder).appendingPathComponent("CastorInstall.json")))
    #expect(rustRecord.files == second.files)
}

@Test func phase5InstallFlowPruneUninstallAndFailureSemantics() throws {
    let root = try flowTempRoot("safety")
    defer { try? FileManager.default.removeItem(at: root) }
    let manager = FileManager.default
    // Build a selected v2, previous v1, a foreign folder, a modified old folder,
    // and a user file. Only the unchanged managed v1 may be trashed.
    func folder(_ name: String, version: String, files: [String: String]) throws {
        let path = root.appendingPathComponent(name)
        try manager.createDirectory(at: path, withIntermediateDirectories: true)
        var hashes: [String: String] = [:]
        for (key, value) in files {
            try Data(value.utf8).write(to: path.appendingPathComponent(key))
            hashes[key] = PackageIntegrity.sha256(Data(value.utf8))
        }
        let record = DesktopInstalledApp(version: version, platform: "windows_x86_64", folder: name, files: hashes)
        try JSONEncoder().encode(record).write(to: path.appendingPathComponent("CastorInstall.json"))
    }
    try folder("Castor-v1-windows_x86_64", version: "v1", files: ["CastorPet.exe": "one", "swiftCore.dll": "dll"])
    try folder("Castor-v0-windows_x86_64", version: "v0", files: ["CastorPet.exe": "zero", "swiftCore.dll": "dll"])
    try Data("changed".utf8).write(to: root.appendingPathComponent("Castor-v0-windows_x86_64/CastorPet.exe"))
    try folder("Other-v1-windows_x86_64", version: "v1", files: ["CastorPet.exe": "other", "swiftCore.dll": "dll"])
    try manager.createDirectory(at: root.appendingPathComponent("foreign"), withIntermediateDirectories: true)
    try Data("mine".utf8).write(to: root.appendingPathComponent("foreign/mine.txt"))
    let meta = DesktopInstaller.metadataRoot(root: root)
    try manager.createDirectory(at: meta, withIntermediateDirectories: true)
    let current = DesktopInstalledApp(version: "v2", platform: "windows_x86_64", folder: "Castor-v2-windows_x86_64")
    let previous = DesktopInstalledApp(version: "v1", platform: "windows_x86_64", folder: "Castor-v1-windows_x86_64")
    try JSONEncoder().encode(current).write(to: meta.appendingPathComponent("CurrentInstall.json"))
    try JSONEncoder().encode(previous).write(to: meta.appendingPathComponent("PreviousInstall.json"))
    let bin = try flowTempRoot("safety-bin")
    defer { try? manager.removeItem(at: bin) }
    // trash leaves a folder in place once: not counted, retried next time later.
    var leaveFirst = false
    let trashed = try DesktopInstaller.pruneOldVersions(root: root, trash: { item in
        if leaveFirst { leaveFirst = false; return }
        try manager.moveItem(at: item, to: bin.appendingPathComponent(UUID().uuidString))
    }, backend: .rust)
    // Previous v1 is kept; v0 was modified; foreign/other are not managed.
    #expect(trashed == 0)
    #expect(manager.fileExists(atPath: root.appendingPathComponent("Castor-v1-windows_x86_64").path))
    #expect(manager.fileExists(atPath: root.appendingPathComponent("Castor-v0-windows_x86_64").path))
    #expect(manager.fileExists(atPath: root.appendingPathComponent("Other-v1-windows_x86_64").path))
    #expect(manager.fileExists(atPath: root.appendingPathComponent("foreign/mine.txt").path))
    // Drop previous v1: now v1 becomes eligible; a trash that leaves it is not counted.
    try manager.removeItem(at: meta.appendingPathComponent("PreviousInstall.json"))
    leaveFirst = true
    #expect(try DesktopInstaller.pruneOldVersions(root: root, trash: { item in
        if leaveFirst { leaveFirst = false; return }
        try manager.moveItem(at: item, to: bin.appendingPathComponent(UUID().uuidString))
    }, backend: .rust) == 0)
    #expect(try DesktopInstaller.pruneOldVersions(root: root, trash: { item in
        try manager.moveItem(at: item, to: bin.appendingPathComponent(UUID().uuidString))
    }, backend: .rust) == 1)
    #expect(!manager.fileExists(atPath: root.appendingPathComponent("Castor-v1-windows_x86_64").path))
    #expect(manager.fileExists(atPath: root.appendingPathComponent("foreign/mine.txt").path))
    // Uninstall refuses when the marker does not match the selected record.
    let currentFolder = root.appendingPathComponent("Castor-v2-windows_x86_64")
    try manager.createDirectory(at: currentFolder, withIntermediateDirectories: true)
    let wrong = DesktopInstalledApp(version: "v9", platform: "windows_x86_64", folder: "Castor-v2-windows_x86_64")
    try JSONEncoder().encode(wrong).write(to: currentFolder.appendingPathComponent("CastorInstall.json"))
    #expect(throws: DesktopInstaller.InstallError.self) {
        try DesktopInstaller.uninstall(root: root, backend: .rust)
    }
    #expect(manager.fileExists(atPath: currentFolder.path))
    let right = DesktopInstalledApp(version: "v2", platform: "windows_x86_64", folder: "Castor-v2-windows_x86_64")
    try JSONEncoder().encode(right).write(to: currentFolder.appendingPathComponent("CastorInstall.json"))
    try DesktopInstaller.uninstall(root: root, backend: .rust)
    #expect(!manager.fileExists(atPath: currentFolder.path))
    #expect(try DesktopInstaller.selected(root: root) == nil)
    #expect(manager.fileExists(atPath: root.appendingPathComponent("foreign/mine.txt").path))
}

@Test func phase5InstallFlowDistinctDownloadErrorsAndNoFallbackCounts() async throws {
    let root = try flowTempRoot("errors")
    defer { try? FileManager.default.removeItem(at: root) }
    let files1 = flowAppFiles("v1"), files2 = flowAppFiles("v2")
    let f1 = try flowFixture(version: "v1", files: files1), f2 = try flowFixture(version: "v2", files: files2)
    let archives = [f1.asset: f1.archive, f2.asset: f2.archive]
    _ = try await flowInstall(f1, root: root, archives: archives, backend: .swift)
    for (label, error, expectCancellation) in [
        ("failed0", DesktopInstaller.InstallError.downloadFailed(0), false),
        ("http404", DesktopInstaller.InstallError.downloadFailed(404), false),
        ("urlcancelled", URLError(.cancelled), true),
        ("cancelled", CancellationError(), true),
        ("offline", URLError(.notConnectedToInternet), false),
    ] as [(String, Error, Bool)] {
        // Use a fresh root per case so a verified download is not reused.
        let caseRoot = root.appendingPathComponent(label)
        let base = try flowTempRoot("error-\(label)")
        defer { try? FileManager.default.removeItem(at: base) }
        _ = try await flowInstall(f1, root: caseRoot, archives: archives, backend: .swift)
        let count = FlowTracker()
        do {
            _ = try await flowInstall(f2, root: caseRoot, archives: archives, backend: .rust, download: { _, _ in
                count.record("attempt")
                throw error
            })
            Issue.record("\(label) must fail")
        } catch is CancellationError {
            #expect(expectCancellation, "\(label)")
        } catch let url as URLError {
            #expect(!expectCancellation && url.code == .notConnectedToInternet, "\(label): \(url)")
        } catch let install as DesktopInstaller.InstallError {
            #expect(!expectCancellation, "\(label): \(install)")
        } catch {
            Issue.record("unexpected \(label): \(error)")
        }
        #expect(try DesktopInstaller.selected(root: caseRoot)?.version == "v1", "\(label)")
        #expect(count.names.count == 1, "\(label)")
    }
}

#if DEBUG && CASTOR_RUST_CORE
private func installActivity(_ body: () async throws -> Void) async throws -> (rust: Int, fallback: Int) {
    RustCoreActivity.beginThreadCapture()
    defer { RustCoreActivity.endThreadCapture() }
    try await body()
    return RustCoreActivity.threadCounts(.installFlow)
}

@Test func phase5InstallFlowDebugHooksCountOneFallbackBeforeAndAfterSelection() async throws {
    let base = try flowTempRoot("hooks")
    defer { try? FileManager.default.removeItem(at: base) }
    let files1 = flowAppFiles("v1")
    let f1 = try flowFixture(version: "v1", files: files1)
    let archives = [f1.asset: f1.archive]
    // Failure before choosing: one fallback, Swift restarts and installs once.
    let entryRoot = base.appendingPathComponent("entry")
    let downloadCount = FlowTracker()
    let download: @Sendable (URL, URL) async throws -> Void = { url, destination in
        downloadCount.record("download")
        try await flowDownload(archives)(url, destination)
    }
    RustPhase5TestHooks.failNext(.installFlow)
    let entryCounts = try await installActivity {
        _ = try await flowInstall(f1, root: entryRoot, archives: archives, backend: .rust, download: download)
    }
    #expect(entryCounts.rust == 0 && entryCounts.fallback == 1, "\(entryCounts)")
    #expect(downloadCount.names.count == 1)
    #expect(try DesktopInstaller.selected(root: entryRoot)?.version == "v1")
    // Failure after choosing: one fallback, no restart (download/extract once), new version stays.
    let afterRoot = base.appendingPathComponent("after")
    let afterDownloads = FlowTracker()
    let afterDownload: @Sendable (URL, URL) async throws -> Void = { url, destination in
        afterDownloads.record("download")
        try await flowDownload(archives)(url, destination)
    }
    RustPhase5TestHooks.failNext(.installFlow, after: 1)
    var apps: [DesktopInstalledApp] = []
    let afterCounts = try await installActivity {
        apps.append(try await flowInstall(f1, root: afterRoot, archives: archives, backend: .rust, download: afterDownload))
    }
    #expect(afterCounts.rust == 0 && afterCounts.fallback == 1, "\(afterCounts)")
    #expect(afterDownloads.names.count == 1)
    #expect(apps.first?.version == "v1")
    #expect(try DesktopInstaller.selected(root: afterRoot)?.version == "v1")
}
#endif

private final class FlowTaskBox<T>: @unchecked Sendable {
    private let lock = NSLock()
    private var value: T?
    func set(_ value: T) { lock.lock(); self.value = value; lock.unlock() }
    var current: T? { lock.lock(); defer { lock.unlock() }; return value }
}

@Test func phase5InstallFlowTaskCancellationPropagatesWithoutFallbackCount() async throws {
    let root = try flowTempRoot("task-cancel")
    defer { try? FileManager.default.removeItem(at: root) }
    let files1 = flowAppFiles("v1"), files2 = flowAppFiles("v2")
    let f1 = try flowFixture(version: "v1", files: files1), f2 = try flowFixture(version: "v2", files: files2)
    let archives = [f1.asset: f1.archive, f2.asset: f2.archive]
    _ = try await flowInstall(f1, root: root, archives: archives, backend: .swift)
    let marker = root.appendingPathComponent("Castor-v1-windows_x86_64/CastorPet.exe")
    typealias FlowJob = Task<(Result<DesktopInstalledApp, Error>, (rust: Int, fallback: Int)), Never>
    let box = FlowTaskBox<FlowJob>()
    #if CASTOR_RUST_CORE
    let job: FlowJob = Task.detached { () -> (Result<DesktopInstalledApp, Error>, (rust: Int, fallback: Int)) in
        while box.current == nil { await Task.yield() }
        RustCoreActivity.beginThreadCapture()
        defer { RustCoreActivity.endThreadCapture() }
        let result: Result<DesktopInstalledApp, Error>
        do {
            let app = try await flowInstall(f2, root: root, archives: archives, backend: .rust, progress: { event in
                if case .extracting = event { box.current?.cancel() }
            })
            result = .success(app)
        } catch {
            result = .failure(error)
        }
        return (result, RustCoreActivity.threadCounts(.installFlow))
    }
    box.set(job)
    let (result, counts) = await job.value
    #expect(counts.rust == 0 && counts.fallback == 0, "\(counts)")
    switch result {
    case .success: Issue.record("cancelled install must not succeed")
    case .failure(let error):
        #expect(error is CancellationError, "\(error)")
    }
    #expect(try DesktopInstaller.selected(root: root)?.version == "v1")
    #expect(try Data(contentsOf: marker) == files1["CastorPet.exe"])
    let entries = (try? FileManager.default.contentsOfDirectory(atPath: root.path)) ?? []
    #expect(!entries.contains(where: { $0.hasPrefix(".castor-stage-") }))
    #endif
}
