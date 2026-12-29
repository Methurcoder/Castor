import Foundation
import PetRuntime

// Everything happens in a new temporary folder. No network, no real install.

private let crcTable: [UInt32] = (0..<256).map { n in (0..<8).reduce(UInt32(n)) { c, _ in c & 1 == 1 ? 0xEDB88320 ^ (c >> 1) : c >> 1 } }
private func crc32(_ data: Data) -> UInt32 { ~data.reduce(~UInt32(0)) { crcTable[Int(($0 ^ UInt32($1)) & 255)] ^ ($0 >> 8) } }

/// Foundation compresses only on Apple platforms; elsewhere entries are stored.
private func deflated(_ data: Data) -> Data? {
    #if canImport(Darwin)
    return (try? (data as NSData).compressed(using: .zlib)) as Data?
    #else
    return nil
    #endif
}

struct ZipEntry { var name: String; var data = Data(); var mode = 0o100644; var stored = false; var flags = 0; var localName: String? = nil }
func makeZIP(_ entries: [ZipEntry], comment: Data = Data()) -> Data {
    var out = Data(), central = Data()
    func le(_ value: Int, _ count: Int, _ to: inout Data) { for i in 0..<count { to.append(UInt8(truncatingIfNeeded: value >> (i * 8))) } }
    for entry in entries {
        let name = Data(entry.name.utf8), local = Data((entry.localName ?? entry.name).utf8), offset = out.count
        let squeezed = entry.stored || entry.data.isEmpty ? nil : deflated(entry.data)
        let packed = squeezed ?? entry.data, method = squeezed == nil ? 0 : 8, crc = Int(crc32(entry.data))
        le(0x04034b50, 4, &out); le(20, 2, &out); le(entry.flags, 2, &out); le(method, 2, &out); le(0, 4, &out); le(crc, 4, &out)
        le(packed.count, 4, &out); le(entry.data.count, 4, &out); le(local.count, 2, &out); le(0, 2, &out); out.append(local); out.append(packed)
        le(0x02014b50, 4, &central); le(0x031e, 2, &central); le(20, 2, &central); le(entry.flags, 2, &central); le(method, 2, &central); le(0, 4, &central); le(crc, 4, &central)
        le(packed.count, 4, &central); le(entry.data.count, 4, &central); le(name.count, 2, &central); le(0, 6, &central); le(0, 2, &central); le(entry.mode << 16, 4, &central); le(offset, 4, &central); central.append(name)
    }
    let start = out.count; out.append(central)
    le(0x06054b50, 4, &out); le(0, 4, &out); le(entries.count, 2, &out); le(entries.count, 2, &out); le(central.count, 4, &out); le(start, 4, &out); le(comment.count, 2, &out); out.append(comment)
    return out
}

private final class Box<T>: @unchecked Sendable {
    private let lock = NSLock(); private var value: T
    init(_ value: T) { self.value = value }
    func change(_ body: (inout T) -> Void) { lock.lock(); body(&value); lock.unlock() }
    var now: T { lock.lock(); defer { lock.unlock() }; return value }
}

private func plain(_ text: String) -> String {
    text.replacingOccurrences(of: "[0-9A-Fa-f]{8}(-[0-9A-Fa-f]{4}){3}-[0-9A-Fa-f]{12}", with: "ID", options: .regularExpression)
}
/// Names, kinds, permissions and contents below `folder`; install records as any JSON reader sees them.
@MainActor private func snapshot(_ folder: URL) -> String {
    let manager = FileManager.default
    var lines: [String] = []
    for path in ((try? manager.subpathsOfDirectory(atPath: folder.path)) ?? []) {
        let full = folder.path + "/" + path
        guard let attributes = try? manager.attributesOfItem(atPath: full) else { continue }
        let mode = String((attributes[.posixPermissions] as? Int ?? 0) & 0o777, radix: 8)
        if let link = try? manager.destinationOfSymbolicLink(atPath: full) {
            lines.append("\(path) -> \(link.replacingOccurrences(of: folder.path, with: "ROOT"))")
        } else if attributes[.type] as? FileAttributeType == .typeDirectory { lines.append("\(path)/ \(mode)") } else {
            let data = (try? Data(contentsOf: URL(fileURLWithPath: full))) ?? Data()
            if path.hasSuffix("Install.json"), let object = try? JSONSerialization.jsonObject(with: data) {
                lines.append("\(path) \(mode) \(String(decoding: (try? JSONSerialization.data(withJSONObject: object, options: .sortedKeys)) ?? Data(), as: UTF8.self))")
            } else { lines.append("\(path) \(mode) \(data.count) \(crc32(data))") }
        }
    }
    return plain(lines.joined(separator: "\n")).split(separator: "\n").sorted().joined(separator: "\n")
}

private struct Injected: Error {}
/// As GitHub answers it: a Release is only ever read from JSON.
struct FakeAsset { var name: String, browser_download_url: String, size: Int64 }
func release(_ tag: String, draft: Bool = false, prerelease: Bool = false, _ assets: [FakeAsset]) -> DesktopRelease {
    let object: [String: Any] = ["tag_name": tag, "draft": draft, "prerelease": prerelease, "assets": assets.map { ["name": $0.name, "browser_download_url": $0.browser_download_url, "size": $0.size] }]
    return try! JSONDecoder().decode(DesktopRelease.self, from: JSONSerialization.data(withJSONObject: object))
}
private let hexDigits = Array("0123456789abcdef")

/// One published version: the files, its ZIPs, and the manifest and release that describe them.
private struct Published {
    let files: [String: Data], version: String, archives: [String: Data]
    let release: DesktopRelease, manifest: DesktopDownloadManifest

    init(_ files: [String: Data], runnable: Set<String>, previous: Published?, version: String, platform: String, component: DesktopHelperComponent?, _ r: inout Random) {
        self.files = files; self.version = version
        var archives: [String: Data] = [:]
        let hosted = component == .seeThrough
        let stem = "\(component?.stem ?? "Castor")-\(version)-\(platform)", asset = stem + ".zip"
        let entry = { (path: String) in ZipEntry(name: path, data: files[path]!, mode: runnable.contains(path) ? 0o100755 : 0o100644) }
        archives[asset] = makeZIP(files.keys.sorted().map(entry))
        var assets = [FakeAsset(name: asset, browser_download_url: Self.url(version, asset), size: Int64(archives[asset]!.count))]
        var inventory: DesktopDownloadManifest.UpdateFile?, patch: DesktopDownloadManifest.UpdateFile?
        if !hosted, r.chance(75) {
            let changed = files.keys.filter { previous?.files[$0] != files[$0] }.sorted(), modes = r.chance(80)
            let list: [String: Any] = ["schema": r.chance(97) ? 1 : 2, "patch": r.chance(95) ? changed : Array(changed.dropLast()), "files": files.mapValues { $0 }.reduce(into: [String: Any]()) { all, item in
                var value: [String: Any] = ["sha256": PackageIntegrity.sha256(item.value), "bytes": item.value.count]
                if modes { value["executable"] = runnable.contains(item.key) }
                all[item.key] = value
            }]
            func add(_ name: String, _ data: Data) -> DesktopDownloadManifest.UpdateFile {
                archives[name] = data
                assets.append(FakeAsset(name: name, browser_download_url: Self.url(version, name), size: Int64(data.count)))
                return try! JSONDecoder().decode(DesktopDownloadManifest.UpdateFile.self, from: Data("{\"asset\":\"\(name)\",\"sha256\":\"\(PackageIntegrity.sha256(data))\",\"bytes\":\(data.count)}".utf8))
            }
            inventory = add(stem + ".files.json", try! JSONSerialization.data(withJSONObject: list, options: .sortedKeys))
            if !changed.isEmpty { patch = add(stem + "-patch.zip", makeZIP(changed.map(entry))) }
        }
        let package = DesktopDownloadManifest.Package(asset: asset, sha256: PackageIntegrity.sha256(archives[asset]!), bytes: Int64(archives[asset]!.count), inventory: inventory, patch: patch,
            url: hosted ? "https://huggingface.co/Takenoko12345678/i-See-through/resolve/\(String(repeating: "a", count: 40))/castor/\(asset)" : nil)
        self.archives = archives
        release = TalkCompare.release(version, assets)
        manifest = DesktopDownloadManifest(schema: 1, version: version, platforms: component == nil ? [platform: package] : [:], components: component.map { [$0.rawValue: [platform: package]] })
    }
    static func url(_ version: String, _ asset: String) -> String { "https://github.com/Methurcoder/Castor/releases/download/\(version)/\(asset)" }
}

private func required(_ component: DesktopHelperComponent?, _ platform: String) -> ([String], runnable: Set<String>) {
    let mac = platform.hasPrefix("macos")
    switch component {
    case nil: return mac ? (["Castor.app/Contents/MacOS/Castor", "Castor.app/Contents/Info.plist"], ["Castor.app/Contents/MacOS/Castor"]) : (["CastorPet.exe", "swiftCore.dll"], [])
    case .neuralTTS: return mac ? (["CastorNeuralTTS.app/Contents/MacOS/CastorNeuralTTS"], ["CastorNeuralTTS.app/Contents/MacOS/CastorNeuralTTS"]) : (["CastorNeuralTTS.exe", "_internal/base_library.zip", "_internal/python312.dll"], [])
    case .feelings: return (["feelings.json", "tokenizer.json"] + (mac ? ["CastorFeelings.mlmodelc/model.mil"] : ["CastorFeelings.onnx"]), [])
    case .seeThrough: return (["parts.json"] + ["PartsBody", "PartsHead", "PartsRefiner"].map { mac ? "\($0).mlmodelc/model.mil" : "\($0).onnx" }, [])
    case .depth: return (["depth.json"] + (mac ? ["PartsDepth.mlmodelc/model.mil"] : ["PartsDepth.onnx"]), [])
    }
}
private func optional(_ component: DesktopHelperComponent?, _ platform: String) -> [String] {
    if component == nil, !platform.hasPrefix("macos") { return ["LICENSE", "UI/index.html", "UI/app.js", "SetupUI/setup.js", "models/AnimeFaceLandmarks.onnx", "Foundation.dll", "WebView2Loader.DLL", "licenses/a.txt"] }
    if component == nil { return ["LICENSE", "Castor.app/Contents/Resources/a.car", "Castor.app/Contents/Library/Helpers/Setup.app/Contents/MacOS/Setup", "Castor.app/Contents/Resources/日本語.lproj/x.strings", "THIRD_PARTY_NOTICES.md"] }
    return ["LICENSE", "THIRD_PARTY_NOTICES.md"]
}

private func ditto(_ archive: URL, _ destination: URL) throws {
    let process = Process(); process.executableURL = URL(fileURLWithPath: "/usr/bin/ditto"); process.arguments = ["-x", "-k", archive.path, destination.path]
    process.standardError = FileHandle.nullDevice
    try process.run(); process.waitUntilExit()
    guard process.terminationStatus == 0 else { throw Injected() }
}

@MainActor private func packageChecks(_ seed: Int, _ scratch: URL) throws {
    var r = Random(seed, "sha")
    let data = Data((0..<r.pick([0, 1, 55, 56, 63, 64, 65, 119, 120, 128, r.int(0...5000)])).map { _ in UInt8.random(in: 0...255, using: &r) }), file = scratch.appendingPathComponent("sha")
    try data.write(to: file)
    emit(seed, "sha-256", PackageIntegrity.sha256(data) + " " + (try PackageIntegrity.sha256(file: file)))

    r = Random(seed, "zip")
    let component = r.pick([nil, nil, .neuralTTS, .feelings, .seeThrough, .depth] as [DesktopHelperComponent?])
    let platform = r.pick(["windows_x86_64", "windows_x86_64", "macos_arm64", "macos_x86_64", "linux"])
    let odd = ["../x.dll", "a//b", "/LICENSE", "C:x.dll", "a\\b.dll", "CON.dll", "aux.dll", "licenses/nul.txt", "licenses/NUL.x.txt", "UI/", "UI/x.js", "licenses/", "licenses/A.TXT", "castorpet.EXE", "license", "é.dll", "e\u{301}.dll", "ß.dll", "SS.dll", "İ.dll", "i̇.dll", "x.dll.", "x .dll", "x?.dll", "x\u{1}.dll", "日本.dll", "_internal/com1.dll", "_internal/a/b.pyd", "Castor.app/", "Castor.app/a/../b", "Castor.app/a", ".hidden", "Castor.ico", "ﬁ.dll", "K.dll", "k.dll"]
    var entries = (required(component, platform).0 + optional(component, platform).filter { _ in r.chance(40) }).map { ZipEntry(name: $0, data: Data($0.utf8), stored: r.chance(30)) }
    if r.chance(50) { for _ in 0..<r.int(1...2) { entries.insert(ZipEntry(name: r.pick(odd), data: Data("x".utf8)), at: r.int(0...entries.count)) }; note("ZIP with an odd name") }
    if r.chance(6) { entries[0].mode = 0o120777 }; if r.chance(6) { entries[0].flags = r.pick([1, 8, 2048]) }; if r.chance(4) { entries[0].localName = "other" }
    var zip = makeZIP(entries, comment: r.chance(10) ? Data("hello".utf8) : Data())
    if r.chance(35) { for _ in 0..<r.int(1...2) { zip[r.chance(50) ? r.int(max(0, zip.count - 22 - 60 * entries.count)...zip.count - 1) : r.int(0...zip.count - 1)] ^= UInt8(1 << r.int(0...7)) }; note("ZIP with a changed bit") }
    if r.chance(5) { zip.removeLast(r.int(1...min(60, zip.count))) }; if r.chance(3) { zip.append(0) }
    do { try PackageZIP.validate(zip, platform: platform, component: component); note("ZIP accepted"); emit(seed, "ZIP check", "ok") } catch { emit(seed, "ZIP check", kind(error)) }

    r = Random(seed, "manifest")
    let version = r.chance(60) ? r.pick(["v1.2.0", "v1.1.1-a"]) : r.pick(["v1", "V_1", "", "-v1", "v1/2", String(repeating: "v", count: 64), String(repeating: "v", count: 65), "v1\n", "vé"])
    let stem = component?.stem ?? "Castor", asset = r.chance(95) ? "\(stem)-\(version)-\(platform).zip" : "x.zip", bytes = r.chance(80) ? 5000 : r.pick([1, 2_147_483_647, 2_147_483_648, 0, -1] as [Int64])
    var sha = String((0..<r.pick([64, 64, 64, 64, 64, 64, 63, 65])).map { _ in r.pick(hexDigits) }); if r.chance(4) { sha = sha.uppercased() }
    let link = r.chance(60) ? Published.url(version, asset) : r.pick( ["http://github.com/Methurcoder/Castor/releases/download/\(version)/\(asset)", "https://github.com:443/Methurcoder/Castor/releases/download/\(version)/\(asset)", Published.url(version, asset) + "?a=1", Published.url(version, asset) + "#x", "https://github.com.evil/Methurcoder/Castor/releases/download/\(version)/\(asset)", "https://u@github.com/Methurcoder/Castor/releases/download/\(version)/\(asset)", Published.url(version, "../" + asset), Published.url("v0", asset), "HTTPS://GitHub.com/Methurcoder/Castor/releases/download/\(version)/\(asset)"])
    let revision = String((0..<r.pick([40, 40, 40, 40, 40, 40, 39])).map { _ in r.pick(hexDigits) })
    let hosted = r.chance(60) ? "https://huggingface.co/Takenoko12345678/i-See-through/resolve/\(revision)/castor/\(asset)" : r.pick(["https://huggingface.co/Takenoko12345678/i-See-through/resolve/\(revision)/castor/\(asset)", "https://huggingface.co/Takenoko12345678/i-See-through/resolve/main/castor/\(asset)", "https://huggingface.co/other/i-See-through/resolve/\(revision)/castor/\(asset)", "https://huggingface.co/Takenoko12345678/i-See-through/resolve/\(revision)/castor/%2e%2e/\(asset)", "https://huggingface.co/Takenoko12345678/i-See-through/resolve/\(revision)/castor//\(asset)"])
    let package = DesktopDownloadManifest.Package(asset: asset, sha256: sha, bytes: bytes, url: r.chance(component == .seeThrough ? 85 : 4) ? hosted : nil)
    var assets = [FakeAsset(name: asset, browser_download_url: link, size: r.chance(95) ? bytes : bytes + 1)]; if r.chance(4) { assets.append(assets[0]) }
    let release = release(r.chance(95) ? version : "v9", draft: r.chance(3), prerelease: r.chance(3), assets)
    let manifest = DesktopDownloadManifest(schema: r.chance(97) ? 1 : 2, version: version, platforms: [platform: package], components: component.map { [$0.rawValue: [platform: package]] })
    do { let (_, url) = try manifest.package(platform: platform, release: release, component: component); note("package accepted"); emit(seed, "package link", url.absoluteString) } catch { emit(seed, "package link", kind(error)) }

    r = Random(seed, "versions")
    let samples = ["v1.2.0", "1.2.0", "1.1.1-a", "v1.1.1-b", "1.1.1a", "v1.0.0-e-ui3", "1.10", "1.9.9", "v1.1.1-", "1..2", "", "v", "vv1", "1.1.1-A", "1.1.1.0", "99999999999999999999.1", "１.２", "1.1.1-é", "٣.1", "v1.2.0-ab"]
    emit(seed, "newer version", (0..<8).map { _ in let a = r.pick(samples), b = r.pick(samples); return "\(a)>\(b) \(InAppSetup.isNewer(tag: a, than: b)) \(InAppSetup.displayName(a))" }.joined(separator: ","))
}

@MainActor private func requestFiles(_ seed: Int, _ scratch: URL) throws {
    var r = Random(seed, "requests")
    let folder = scratch.appendingPathComponent("Setup"), manager = FileManager.default, now = Date(timeIntervalSinceReferenceDate: 800_000_000)
    let id = UUID(uuidString: "12345678-1234-1234-1234-1234567890AB")!
    var log = ""
    for _ in 0..<5 {
        switch r.int(0...7) {
        case 0, 1:
            let request = InAppSetup.Request(id: id, parentPID: Int32(r.pick([0, 1, 2, 400])), action: r.pick([.install, .repair, .remove]), component: r.pick([nil, .seeThrough, .depth]), createdAt: now.addingTimeInterval(r.pick([0, -59, -60, -61, 60.5, 0.25])))
            do { try InAppSetup.submit(request, directory: folder); log += "submit " } catch { log += "refused " }
        case 2:
            try? manager.createDirectory(at: folder, withIntermediateDirectories: true)
            let text = r.pick(["{}", "", "{\"id\":\"12345678-1234-1234-1234-1234567890AB\",\"parentPID\":7,\"action\":\"install\",\"createdAt\":800000000}", "{\"id\":\"12345678-1234-1234-1234-1234567890ab\",\"parentPID\":7,\"action\":\"install\",\"component\":\"Other\",\"createdAt\":800000000}", "{\"id\":\"x\",\"parentPID\":7,\"action\":\"install\",\"createdAt\":800000000}", "{\"id\":\"12345678-1234-1234-1234-1234567890AB\",\"parentPID\":7.5,\"action\":\"install\",\"createdAt\":8e8}", "{\"id\":\"12345678-1234-1234-1234-1234567890AB\",\"parentPID\":7,\"action\":\"run\",\"createdAt\":8e8}", "{\"id\":\"12345678-1234-1234-1234-1234567890AB\",\"parentPID\":7,\"action\":\"remove\",\"createdAt\":8e8}" + String(repeating: " ", count: r.pick([8000, 8200]))])
            try Data(text.utf8).write(to: folder.appendingPathComponent("request.json"))
        case 3:
            guard manager.fileExists(atPath: folder.path), !manager.fileExists(atPath: folder.appendingPathComponent("request.json").path) else { continue }
            let target = scratch.appendingPathComponent("elsewhere.json"); try Data("{}".utf8).write(to: target)
            try manager.createSymbolicLink(at: folder.appendingPathComponent("request.json"), withDestinationURL: target); log += "link "
        case 4:
            let status = InAppSetup.Status(id: r.chance(70) ? id : UUID(uuidString: "00000000-0000-0000-0000-000000000001")!, phase: r.pick([.downloading, .failed, .finished]), received: Int64(r.int(0...9)), total: Int64(r.int(0...9)), version: r.chance(50) ? "v1" : nil, failure: r.pick([nil, .busy, .offline]))
            do { try InAppSetup.report(status, directory: folder); log += "report " } catch { log += "refused " }
        case 5: try? InAppSetup.cancel(id: id, directory: folder)
        case 6: InAppSetup.clearCancel(id: id, directory: folder)
        default: break
        }
        if r.chance(60) { log += InAppSetup.takeRequest(directory: folder, now: now).map { "\($0.parentPID) \($0.action) \($0.component?.rawValue ?? "app") \($0.createdAt.timeIntervalSinceReferenceDate);" } ?? "none;" }
        log += InAppSetup.status(id: id, directory: folder).map { "\($0.phase) \($0.received)/\($0.total) \($0.fraction.map(bits) ?? "-") \($0.version ?? "-") \($0.failure?.rawValue ?? "-")" } ?? "no status"
        log += InAppSetup.isCancelled(id: id, directory: folder) ? " cancelled\n" : "\n"
    }
    let names = ((try? manager.contentsOfDirectory(atPath: folder.path)) ?? []).sorted().joined(separator: ",")
    let mode = ((try? manager.attributesOfItem(atPath: folder.path))?[.posixPermissions] as? Int).map { String($0, radix: 8) } ?? "none"
    emit(seed, "setup requests", log + names + mode)
    let failures: [Error] = [DesktopInstaller.InstallError.downloadFailed(0), DesktopInstaller.InstallError.busy, URLError(.cancelled), URLError(.timedOut), CancellationError(), CocoaError(.fileWriteOutOfSpace), POSIXError(.ENOSPC), PackageZIP.ZIPError.invalid, DesktopInstaller.InstallError.existing]
    if seed % 50 == 0 { emit(seed, "failure words", failures.map { InAppSetup.Failure($0).rawValue }.joined(separator: ",")) }
}

@MainActor private func installRuns(_ seed: Int, _ scratch: URL) async throws {
    var r = Random(seed, "install")
    let manager = FileManager.default
    let component = r.pick([nil, nil, nil, .neuralTTS, .feelings, .seeThrough] as [DesktopHelperComponent?])
    let platform = component == .neuralTTS ? "macos_arm64" : r.pick(["windows_x86_64", "macos_arm64"])
    let home = scratch.appendingPathComponent("home"), base = DesktopInstallLayout.macVersionsRoot(home: home), launch = DesktopInstallLayout.macLaunchFolder(home: home)
    let newRoot = DesktopInstallLayout.installationRoot(base: base, component: component), legacy = DesktopInstallLayout.installationRoot(base: DesktopInstallLayout.macLegacyRoot(home: home), component: component)
    let bin = scratch.appendingPathComponent("bin")
    try manager.createDirectory(at: bin, withIntermediateDirectories: true)

    var published: [Published] = [], files: [String: Data] = [:]
    // Two files with the same content, one of them damaged: which one Swift reuses depends on
    // the order of a Dictionary, so that combination is left out until the order is fixed.
    var twins = false
    let (must, runnable) = required(component, platform)
    for number in 1...3 {
        for path in must + optional(component, platform).filter({ _ in r.chance(60) }) where files[path] == nil || r.chance(35) {
            files[path] = Data((0..<r.pick([12, 60, 3000])).map { _ in UInt8(r.int(97...104)) })
        }
        if r.chance(15), number > 1, let same = files.keys.sorted().last { files["LICENSE"] = files[same]; twins = true }
        if r.chance(4) { files.removeValue(forKey: must[0]) }
        published.append(Published(files, runnable: runnable, previous: published.last, version: "v1.\(number)", platform: platform, component: component, &r))
        if files[must[0]] == nil { files[must[0]] = Data("again".utf8) }
    }
    let trash: (URL) throws -> Void = { item in
        if item.lastPathComponent.contains("v1.1") && seed % 5 == 0 { return }
        try manager.moveItem(at: item, to: bin.appendingPathComponent(UUID().uuidString))
    }
    var installs = 0
    for step in 0..<r.int(3...7) {
        let root = r.chance(10) ? legacy : newRoot
        var line = ""
        switch installs == 0 && r.chance(85) ? 0 : r.int(0...11) {
        case 0...5:
            let item = r.chance(65) ? published[min(installs, 2)] : r.pick(published), repair = r.chance(20), fault = r.pick(["", "", "", "", "offline", "cancelled", "url cancelled", "task", "wrong bytes", "half", "failed 0", "failed 404", "extract", "partly extracted", "stamp", "extra file"])
            let asked = Box<[String]>([]), steps = Box<[String]>([]), stopAt = r.int(0...5), spare = r.int(0...2), archives = item.archives
            let holder = Box<Task<DesktopInstalledApp, Error>?>(nil)
            let download: @Sendable (URL, URL) async throws -> Void = { url, to in
                let data = archives[url.lastPathComponent] ?? Data(), have = (try? Data(contentsOf: to))?.count ?? 0
                asked.change { $0.append("\(url.lastPathComponent)@\(have)") }
                let count = asked.now.count
                if count == spare + 1 {
                    switch fault {
                    case "offline": throw URLError(.notConnectedToInternet)
                    case "cancelled": throw CancellationError()
                    case "url cancelled": throw URLError(.cancelled)
                    case "wrong bytes": try Data(data.reversed()).write(to: to); return
                    case "half": try data.prefix(data.count / 2).write(to: to); throw URLError(.networkConnectionLost)
                    case "failed 0": throw DesktopInstaller.InstallError.downloadFailed(0)
                    case "failed 404": throw DesktopInstaller.InstallError.downloadFailed(404)
                    default: break
                    }
                }
                try data.write(to: to)
            }
            let extract: @Sendable (URL, URL) async throws -> Void = { archive, to in
                if fault == "extract" { throw Injected() }
                #if CASTOR_PHASE5_EXTRACT
                try await PackageZIP.extract(archive, to: to, fallback: { try ditto($0, $1) })
                #else
                try ditto(archive, to)
                #endif
                if fault == "partly extracted", let first = try FileManager.default.subpathsOfDirectory(atPath: to.path).sorted().last { try FileManager.default.removeItem(at: to.appendingPathComponent(first)) }
                if fault == "extra file" { try Data("x".utf8).write(to: to.appendingPathComponent("extra")) }
            }
            let progress: @Sendable (DesktopInstallProgress) -> Void = { event in
                // How far a download is depends on timing; that one happened does not.
                let name = if case .downloading = event { "downloading" } else { "\(event)" }
                steps.change { if $0.last != name { $0.append(name) } }
                if fault == "task", steps.now.count > stopAt { holder.now?.cancel() }
            }
            let task = Task.detached { () async throws -> DesktopInstalledApp in
                while holder.now == nil { await Task.yield() }
                return try await DesktopInstaller.install(root: root, release: item.release, manifest: item.manifest, platform: platform, repair: repair, component: component,
                    extract: extract, stamp: { _ in if fault == "stamp" { throw Injected() } }, download: download, progress: progress)
            }
            holder.change { $0 = task }
            do { let app = try await task.value; installs += 1; note("installed"); if asked.now.contains(where: { $0.contains("-patch.zip") }) && !asked.now.contains(where: { $0.contains("\(platform).zip") }) { note("installed from a patch") }; line = "\(plain(app.folder)) \(app.files?.count ?? -1)" } catch { line = kind(error); note("stopped: " + (fault.isEmpty ? line : fault)) }
            line += "|\(item.version) repair=\(repair) \(fault)|\(asked.now)|\(steps.now)"
            // Launch links exist only on the Mac; Windows uses shortcuts.
            #if !os(Windows)
            if component?.isApp ?? true, platform.hasPrefix("macos"), r.chance(60), let app = try? DesktopInstaller.selected(root: root) {
                do { try DesktopInstallLayout.linkLaunchEntry(app, root: root, launchFolder: launch, legacyRoots: [legacy]); note("launch link made"); line += "|linked" } catch { line += "|" + kind(error) }
            }
            #endif
        case 6:
            line = "prune "; do { line += "\(try DesktopInstaller.pruneOldVersions(root: root, trash: trash))" } catch { line += kind(error) }
        case 7:
            line = "remove "
            if let app = try? DesktopInstaller.selected(root: root) {
                #if !os(Windows)
                DesktopInstallLayout.removeLaunchEntry(app, root: root, launchFolder: launch)
                #endif
                line += "\(DesktopInstaller.isIntact(app, root: root)) "
            }
            do { try DesktopInstaller.uninstall(root: root); line += "ok" } catch { line += kind(error) }
        case 8:
            line = "retire "; do { line += "\(try DesktopInstallLayout.retireLegacyVersions(legacyRoot: legacy, root: newRoot, component: component, emptyFolders: component == nil ? [] : [legacy, legacy.deletingLastPathComponent()], trash: trash))" } catch { line += kind(error) }
        default:
            // Someone or something else changes the folder.
            guard let app = try? DesktopInstaller.selected(root: root) else { line = "nothing selected"; break }
            let folder = root.appendingPathComponent(app.folder), picked = r.int(0...9), change = twins && picked < 2 ? 2 : picked, record = DesktopInstaller.selectionFile(root: root)
            line = "outside change \(change)"; note("changed from outside")
            switch change {
            case 0: try? Data("changed".utf8).write(to: folder.appendingPathComponent(must[0]))
            case 1: try? manager.removeItem(at: folder.appendingPathComponent(must.last!))
            case 2: try? manager.setAttributes([.posixPermissions: 0o644], ofItemAtPath: folder.appendingPathComponent(must[0]).path)
            case 3: try? Data("{".utf8).write(to: record)
            case 4: try? manager.createSymbolicLink(at: folder.appendingPathComponent("link"), withDestinationURL: bin)
            case 5: try? manager.createDirectory(at: root.appendingPathComponent(".castor-stage-old/payload"), withIntermediateDirectories: true); try? Data().write(to: DesktopInstaller.metadataRoot(root: root).appendingPathComponent(".tmp-old"))
            case 6: let next = published[2]; let zip = next.archives.first { $0.key.hasSuffix("\(platform).zip") }!.value, downloads = DesktopInstaller.metadataRoot(root: root).appendingPathComponent("Downloads")
                try? manager.createDirectory(at: downloads, withIntermediateDirectories: true); try? zip.prefix(r.pick([10, zip.count, 0])).write(to: downloads.appendingPathComponent(PackageIntegrity.sha256(zip) + ".zip")); try? Data("old".utf8).write(to: downloads.appendingPathComponent("old.zip"))
            case 7: // stopped after placing the new version but before selecting it
                try? manager.removeItem(at: record)
            case 8: try? manager.moveItem(at: record, to: root.appendingPathComponent("CurrentInstall.json"))
            default: try? Data("mine".utf8).write(to: folder.appendingPathComponent(".DS_Store")); try? Data("mine".utf8).write(to: root.appendingPathComponent("mine.txt"))
            }
        }
        let chosen = DesktopInstallLayout.selectedRoot(root: newRoot, legacyRoot: legacy) == legacy ? "legacy" : "new"
        emit(seed, "install step \(step)", line + "\n" + chosen + "\n" + snapshot(home).replacingOccurrences(of: scratch.path, with: "TEMP"))
    }
}

@MainActor func runInstall(_ seeds: Range<Int>) async throws {
    // Resolved, so that the links written into it read the same everywhere.
    #if os(Windows)
    let temporary = FileManager.default.temporaryDirectory.resolvingSymlinksInPath()
    #else
    let temporary = URL(fileURLWithPath: realpath(FileManager.default.temporaryDirectory.path, nil).map { p in defer { free(p) }; return String(cString: p) }!)
    #endif
    let base = temporary.appendingPathComponent("talk-compare-\(UUID().uuidString)")
    defer { try? FileManager.default.removeItem(at: base) }
    for seed in seeds {
        let scratch = base.appendingPathComponent("\(seed)")
        try FileManager.default.createDirectory(at: scratch, withIntermediateDirectories: true)
        try packageChecks(seed, scratch)
        try requestFiles(seed, scratch)
        try await installRuns(seed, scratch)
        try? FileManager.default.removeItem(at: scratch)
    }
}
