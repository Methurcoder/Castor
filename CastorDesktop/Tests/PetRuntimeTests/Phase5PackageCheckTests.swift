import ArilsCore
import Foundation
import Testing
@testable import PetRuntime

private let checkHexSHA = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"

private func checkErrorKind(_ error: Error) -> String {
    if let zip = error as? PackageZIP.ZIPError {
        return "zip:\(zip)"
    }
    if let install = error as? DesktopInstaller.InstallError {
        return "install:\(install)"
    }
    let ns = error as NSError
    return "\(ns.domain):\(ns.code)"
}

private func freshCheckDirectory(_ label: String) throws -> URL {
    let root = FileManager.default.temporaryDirectory
        .appendingPathComponent("castor-phase5-b1-\(label)-\(UUID().uuidString)", isDirectory: true)
    try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    return root
}

#if CASTOR_RUST_CORE
private func packageCheckCapture(_ body: () throws -> Void) rethrows -> (rust: Int, fallback: Int) {
    RustCoreActivity.beginThreadCapture()
    defer { RustCoreActivity.endThreadCapture() }
    try body()
    return RustCoreActivity.threadCounts(.packageCheck)
}
#endif

// ------------------------------------------------------------------ SHA-256 ---

@Test func packageIntegritySHA256MatchesVectorsAndStreamsFilesOnBothBackends() throws {
    let vectors: [(Data, String)] = [
        (Data(), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"),
        (Data("abc".utf8), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"),
        (Data(repeating: 97, count: 1_000_000),
         "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"),
    ]
    for (data, expected) in vectors {
        #expect(PackageIntegrity.sha256(data, backend: .swift) == expected)
        #expect(PackageIntegrity.sha256(data, backend: .rust) == expected)
    }
    for length in [0, 1, 55, 56, 63, 64, 65, 119, 120, 128, 65_537, 1_048_681] {
        var bytes = [UInt8]()
        bytes.reserveCapacity(length)
        for index in 0..<length { bytes.append(UInt8(truncatingIfNeeded: index &* 31 &+ 7)) }
        let data = Data(bytes)
        #expect(PackageIntegrity.sha256(data, backend: .swift) == PackageIntegrity.sha256(data, backend: .rust), "length \(length)")
    }

    let root = try freshCheckDirectory("sha")
    defer { try? FileManager.default.removeItem(at: root) }
    let file = root.appendingPathComponent("payload.bin")
    var large = [UInt8](repeating: 0, count: 1_048_681)
    for index in large.indices { large[index] = UInt8(truncatingIfNeeded: index % 251) }
    let data = Data(large)
    try data.write(to: file)
    let expected = PackageIntegrity.sha256(data, backend: .swift)
    #expect(try PackageIntegrity.sha256(file: file, backend: .swift) == expected)
    #expect(try PackageIntegrity.sha256(file: file, backend: .rust) == expected)
    let empty = root.appendingPathComponent("empty")
    try Data().write(to: empty)
    #expect(try PackageIntegrity.sha256(file: empty, backend: .rust) == PackageIntegrity.sha256(Data(), backend: .swift))

    // A missing file throws the same Swift error on both backends.
    let missing = root.appendingPathComponent("missing")
    let swiftError: Error
    do { _ = try PackageIntegrity.sha256(file: missing, backend: .swift); Issue.record("missing file should throw"); return }
    catch { swiftError = error }
    #expect(throws: (any Error).self) {
        _ = try PackageIntegrity.sha256(file: missing, backend: .rust)
    }
    do { _ = try PackageIntegrity.sha256(file: missing, backend: .rust); Issue.record("missing file should throw") }
    catch { #expect(checkErrorKind(error) == checkErrorKind(swiftError)) }
}

// ------------------------------------------------------------------ Versions ---

@Test func packageCheckVersionOrderingAndDisplayNamesMatchSwift() {
    let samples = [
        "v1.2.0", "1.2.0", "1.1.1-a", "v1.1.1-b", "1.1.1a", "v1.0.0-e-ui3", "1.10", "1.9.9",
        "v1.1.1-", "1..2", "", "v", "vv1", "1.1.1-A", "1.1.1.0", "99999999999999999999.1",
        "１.２", "1.1.1-é", "٣.1", "v1.2.0-ab", "0001.0002.0", "01.2.3-b",
    ]
    for a in samples {
        #expect(InAppSetup.displayName(a, backend: .swift) == InAppSetup.displayName(a, backend: .rust), "name \(a)")
        for b in samples {
            #expect(InAppSetup.isNewer(tag: a, than: b, backend: .swift) == InAppSetup.isNewer(tag: a, than: b, backend: .rust), "\(a) > \(b)")
        }
    }
    #expect(InAppSetup.isNewer(tag: "1.1.1-a", than: "1.1.1", backend: .rust))
    #expect(!InAppSetup.isNewer(tag: "1.1.1", than: "1.1.1-a", backend: .rust))
    #expect(InAppSetup.isNewer(tag: "1.1.1-b", than: "1.1.1-a", backend: .rust))
    #expect(!InAppSetup.isNewer(tag: "1.1.1.0", than: "1.1.1", backend: .rust))
    #expect(!InAppSetup.isNewer(tag: "1..2", than: "1.0", backend: .rust))
    #expect(!InAppSetup.isNewer(tag: "99999999999999999999.1", than: "1.0", backend: .rust))
    #expect(!InAppSetup.isNewer(tag: "１.２", than: "1.0", backend: .rust))
    #expect(InAppSetup.displayName("1.1.1-a", backend: .rust) == "1.1.1 (a)")
    #expect(InAppSetup.displayName("v1.1.1-b", backend: .rust) == "v1.1.1 (b)")
    #expect(InAppSetup.displayName("1.1.1a", backend: .rust) == "1.1.1 (a)")
    #expect(InAppSetup.displayName("v1.0.0-e-ui3", backend: .rust) == "v1.0.0-e-ui3")
    #expect(InAppSetup.displayName("1.1.1-é", backend: .rust) == "1.1.1-é")
}

// ------------------------------------------------------------- Manifest/URLs ---

private func packageParityCase(
    _ label: String,
    platform: String = "windows_x86_64",
    component: DesktopHelperComponent? = nil,
    schema: Int = 1,
    manifestVersion: String = "v1.2.0",
    packageAsset: String? = nil,
    packageSHA: String = checkHexSHA,
    packageBytes: Int64 = 5000,
    hostedURL: String? = nil,
    releaseTag: String = "v1.2.0",
    draft: Bool = false,
    prerelease: Bool = false,
    releaseAssets: [(name: String, url: String, size: Int64)]? = nil,
    omitPackage: Bool = false
) throws {
    let stem = component?.stem ?? "Castor"
    let asset = packageAsset ?? "\(stem)-\(manifestVersion)-\(platform).zip"
    let defaultURL = "https://github.com/Methurcoder/Castor/releases/download/\(releaseTag)/\(asset)"
    let assets = releaseAssets ?? [(name: asset, url: defaultURL, size: packageBytes)]
    var pkg: [String: Any] = ["asset": asset, "sha256": packageSHA, "bytes": packageBytes]
    if let hostedURL { pkg["url"] = hostedURL }
    let releaseObject: [String: Any] = [
        "tag_name": releaseTag, "draft": draft, "prerelease": prerelease,
        "assets": assets.map { ["name": $0.name, "browser_download_url": $0.url, "size": $0.size] },
    ]
    let release = try JSONDecoder().decode(DesktopRelease.self, from: JSONSerialization.data(withJSONObject: releaseObject))
    var packages: [String: Any] = [:]
    if !omitPackage { packages[platform] = pkg }
    let manifestObject: [String: Any]
    if let component {
        manifestObject = ["schema": schema, "version": manifestVersion, "platforms": [:],
                          "components": [component.rawValue: packages]]
    } else {
        manifestObject = ["schema": schema, "version": manifestVersion, "platforms": packages]
    }
    let manifest = try JSONDecoder().decode(DesktopDownloadManifest.self, from: JSONSerialization.data(withJSONObject: manifestObject))
    let swift = Result { try manifest.package(platform: platform, release: release, component: component, backend: .swift) }
    let rust = Result { try manifest.package(platform: platform, release: release, component: component, backend: .rust) }
    switch (swift, rust) {
    case let (.success(a), .success(b)):
        #expect(a.0.asset == b.0.asset && a.0.sha256 == b.0.sha256 && a.0.bytes == b.0.bytes, "\(label)")
        #expect(a.1.absoluteString == b.1.absoluteString, "\(label): \(a.1) vs \(b.1)")
    case let (.failure(a), .failure(b)):
        #expect(checkErrorKind(a) == checkErrorKind(b), "\(label): \(a) vs \(b)")
    default:
        Issue.record("\(label): \(swift) vs \(rust)")
    }
}

@Test func packageCheckManifestURLRulesMatchSwift() throws {
    // Accepted shapes.
    try packageParityCase("app windows")
    try packageParityCase("app macos arm64", platform: "macos_arm64")
    try packageParityCase("app macos x86_64", platform: "macos_x86_64")
    try packageParityCase("app linux platform key", platform: "linux")
    for component in DesktopHelperComponent.allCases {
        try packageParityCase("component \(component.rawValue)", component: component)
        try packageParityCase("component \(component.rawValue) mac", platform: "macos_arm64", component: component)
    }
    let hostedAsset = "CastorSeeThrough-v1.2.0-macos_arm64.zip"
    let hosted = "https://huggingface.co/Takenoko12345678/i-See-through/resolve/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/castor/\(hostedAsset)"
    try packageParityCase("hosted seeThrough", platform: "macos_arm64", component: .seeThrough,
                          packageAsset: hostedAsset, hostedURL: hosted, releaseAssets: [])
    try packageParityCase("release url percent-encoded dot", releaseAssets: [
        (name: "Castor-v1.2.0-windows_x86_64.zip",
         url: "https://github.com/Methurcoder/Castor/releases/download/v1.2.0/Castor-v1.2.0-windows_x86_64%2Ezip",
         size: 5000),
    ])
    try packageParityCase("release url empty port", releaseAssets: [
        (name: "Castor-v1.2.0-windows_x86_64.zip",
         url: "https://github.com:/Methurcoder/Castor/releases/download/v1.2.0/Castor-v1.2.0-windows_x86_64.zip",
         size: 5000),
    ])
    try packageParityCase("release url percent-encoded host", releaseAssets: [
        (name: "Castor-v1.2.0-windows_x86_64.zip",
         url: "https://%67ithub.com/Methurcoder/Castor/releases/download/v1.2.0/Castor-v1.2.0-windows_x86_64.zip",
         size: 5000),
    ])

    // Refused manifest/package shapes.
    try packageParityCase("schema 2", schema: 2)
    try packageParityCase("manifest version differs", manifestVersion: "v1.2.1")
    try packageParityCase("release tag differs", releaseTag: "v1.2.1")
    for badVersion in ["", "-v1", "v1/2", String(repeating: "v", count: 65), "v1\n", "vé", "v 1"] {
        try packageParityCase("invalid version \(badVersion.debugDescription)", manifestVersion: badVersion, releaseTag: badVersion)
    }
    try packageParityCase("draft", draft: true)
    try packageParityCase("prerelease", prerelease: true)
    for badSHA in [String(checkHexSHA.dropLast()), checkHexSHA + "0", checkHexSHA.uppercased(),
                   "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdeg"] {
        try packageParityCase("sha \(badSHA.count) \(badSHA.suffix(4))", packageSHA: badSHA)
    }
    for badBytes in [Int64(0), -1, 2_147_483_648] {
        try packageParityCase("bytes \(badBytes)", packageBytes: badBytes)
    }
    try packageParityCase("asset name differs", packageAsset: "Castor-v1.2.1-windows_x86_64.zip")
    try packageParityCase("package missing", omitPackage: true)
    try packageParityCase("release asset missing", releaseAssets: [])
    try packageParityCase("release asset duplicate", releaseAssets: [
        (name: "Castor-v1.2.0-windows_x86_64.zip",
         url: "https://github.com/Methurcoder/Castor/releases/download/v1.2.0/Castor-v1.2.0-windows_x86_64.zip", size: 5000),
        (name: "Castor-v1.2.0-windows_x86_64.zip",
         url: "https://github.com/Methurcoder/Castor/releases/download/v1.2.0/Castor-v1.2.0-windows_x86_64.zip", size: 5000),
    ])
    try packageParityCase("release asset wrong size", releaseAssets: [
        (name: "Castor-v1.2.0-windows_x86_64.zip",
         url: "https://github.com/Methurcoder/Castor/releases/download/v1.2.0/Castor-v1.2.0-windows_x86_64.zip", size: 4999),
    ])
    try packageParityCase("release asset other name", releaseAssets: [
        (name: "other.zip", url: "https://github.com/Methurcoder/Castor/releases/download/v1.2.0/other.zip", size: 5000),
    ])

    let asset = "Castor-v1.2.0-windows_x86_64.zip"
    let base = "https://github.com/Methurcoder/Castor/releases/download/v1.2.0/\(asset)"
    let badURLs = [
        base.replacingOccurrences(of: "https://", with: "http://"),
        base.replacingOccurrences(of: "github.com", with: "github.com:443"),
        base + "?a=1", base + "#x", base + "?", base + "#",
        base.replacingOccurrences(of: "github.com", with: "github.com.evil"),
        base.replacingOccurrences(of: "https://", with: "https://u@"),
        base.replacingOccurrences(of: "https://", with: "https://u:p@"),
        base.replacingOccurrences(of: "v1.2.0/", with: "v1.2.0/../"),
        base.replacingOccurrences(of: "/v1.2.0/", with: "/v0/"),
        base.replacingOccurrences(of: "https://", with: "HTTPS://"),
        base.replacingOccurrences(of: "github.com", with: "GitHub.com"),
        base.replacingOccurrences(of: "github.com", with: "github.com%2e"),
        base.replacingOccurrences(of: "https://github.com/", with: "https:/github.com/"),
        base.replacingOccurrences(of: "https://", with: "https://"),
        " " + base, base + " ", base + "\n", base + "/extra",
        base.replacingOccurrences(of: ".zip", with: ".ZIP"),
        base.replacingOccurrences(of: "/Castor/", with: "/castor/"),
        base.replacingOccurrences(of: "https://", with: "https://github.com@evil/"),
    ]
    for (index, url) in badURLs.enumerated() {
        try packageParityCase("release url \(index)", releaseAssets: [(name: asset, url: url, size: 5000)])
    }

    // Hosted rules: exact component, pinned 40-hex revision, repository, folder and asset.
    try packageParityCase("hosted on app", hostedURL: hosted)
    try packageParityCase("hosted on feelings", component: .feelings, packageAsset: hostedAsset, hostedURL: hosted, releaseAssets: [])
    try packageParityCase("hosted on depth", component: .depth, packageAsset: hostedAsset, hostedURL: hosted, releaseAssets: [])
    let hostedVariants = [
        hosted.replacingOccurrences(of: "https://", with: "http://"),
        hosted.replacingOccurrences(of: "huggingface.co", with: "huggingface.co:443"),
        hosted.replacingOccurrences(of: "huggingface.co", with: "hf.co"),
        hosted.replacingOccurrences(of: "Takenoko12345678", with: "other"),
        hosted.replacingOccurrences(of: "i-See-through", with: "other"),
        hosted.replacingOccurrences(of: "/resolve/", with: "/blob/"),
        hosted.replacingOccurrences(of: "/resolve/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/", with: "/resolve/main/"),
        hosted.replacingOccurrences(of: "/resolve/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/", with: "/resolve/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/"),
        hosted.replacingOccurrences(of: "/resolve/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/", with: "/resolve/AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA/"),
        hosted.replacingOccurrences(of: "/resolve/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/", with: "/resolve/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaag/"),
        hosted.replacingOccurrences(of: "/castor/", with: "/Castor/"),
        hosted.replacingOccurrences(of: "/castor/", with: "/castor//"),
        hosted.replacingOccurrences(of: "/castor/", with: "/castor/%2e%2e/"),
        hosted + "?download=1", hosted + "#sha",
        hosted.replacingOccurrences(of: "https://", with: "https://u@"),
        hosted.replacingOccurrences(of: hostedAsset, with: "Other.zip"),
        hosted + "/extra",
    ]
    for (index, url) in hostedVariants.enumerated() {
        try packageParityCase("hosted url \(index)", platform: "macos_arm64", component: .seeThrough,
                              packageAsset: hostedAsset, hostedURL: url, releaseAssets: [])
    }
    // Hosted asset name must be `<stem>-<validVersion>-<platform>.zip`.
    try packageParityCase("hosted wrong platform asset", platform: "macos_arm64", component: .seeThrough,
                          packageAsset: "CastorSeeThrough-v1.2.0-windows_x86_64.zip", hostedURL: hosted, releaseAssets: [])
    try packageParityCase("hosted empty version asset", platform: "macos_arm64", component: .seeThrough,
                          packageAsset: "CastorSeeThrough--macos_arm64.zip",
                          hostedURL: hosted.replacingOccurrences(of: hostedAsset, with: "CastorSeeThrough--macos_arm64.zip"),
                          releaseAssets: [])
}

// -------------------------------------------------------------------- ZIP ---

private struct CheckZipEntry {
    var name: String
    var mode: UInt32 = 0o100644
    var flags: UInt16 = 0
    var method: UInt16 = 0
    var data = Data()
    var localName: String? = nil
    var localFlags: UInt16? = nil
    var localMethod: UInt16? = nil
}

private func checkZIPBytes(_ entries: [CheckZipEntry], comment: Data = Data()) -> [UInt8] {
    var out: [UInt8] = []
    var central: [UInt8] = []
    func appendLE(_ value: UInt64, _ count: Int, _ target: inout [UInt8]) {
        for index in 0..<count { target.append(UInt8(truncatingIfNeeded: value >> UInt64(index * 8))) }
    }
    for entry in entries {
        let name = Array(entry.name.utf8)
        let local = Array((entry.localName ?? entry.name).utf8)
        let offset = out.count
        let compressed = entry.method == 0 ? entry.data.count : 0
        let localFlags = entry.localFlags ?? entry.flags
        let localMethod = entry.localMethod ?? entry.method
        appendLE(0x0403_4b50, 4, &out); appendLE(20, 2, &out); appendLE(UInt64(localFlags), 2, &out)
        appendLE(UInt64(localMethod), 2, &out); appendLE(0, 4, &out)
        appendLE(0, 4, &out); appendLE(UInt64(compressed), 4, &out); appendLE(UInt64(entry.data.count), 4, &out)
        appendLE(UInt64(local.count), 2, &out); appendLE(0, 2, &out)
        out.append(contentsOf: local)
        if entry.method == 0 { out.append(contentsOf: entry.data) }
        appendLE(0x0201_4b50, 4, &central); appendLE(0x031e, 2, &central); appendLE(20, 2, &central)
        appendLE(UInt64(entry.flags), 2, &central); appendLE(UInt64(entry.method), 2, &central)
        appendLE(0, 4, &central); appendLE(0, 4, &central)
        appendLE(UInt64(compressed), 4, &central); appendLE(UInt64(entry.data.count), 4, &central)
        appendLE(UInt64(name.count), 2, &central); appendLE(0, 2, &central); appendLE(0, 2, &central)
        appendLE(0, 2, &central); appendLE(0, 2, &central)
        appendLE(UInt64(entry.mode) << 16, 4, &central); appendLE(UInt64(offset), 4, &central)
        central.append(contentsOf: name)
    }
    let centralOffset = out.count
    out.append(contentsOf: central)
    appendLE(0x0605_4b50, 4, &out); appendLE(0, 2, &out); appendLE(0, 2, &out)
    appendLE(UInt64(entries.count), 2, &out); appendLE(UInt64(entries.count), 2, &out)
    appendLE(UInt64(central.count), 4, &out); appendLE(UInt64(centralOffset), 4, &out)
    appendLE(UInt64(comment.count), 2, &out)
    out.append(contentsOf: comment)
    return out
}

private func zipFiles(_ names: [String], mode: UInt32 = 0o100644) -> [CheckZipEntry] {
    names.map { CheckZipEntry(name: $0, mode: mode) }
}

private func centralOffsets(_ bytes: [UInt8]) -> [Int] {
    var offsets: [Int] = []
    var index = 0
    while index + 4 <= bytes.count {
        if bytes[index] == 0x50, bytes[index + 1] == 0x4b, bytes[index + 2] == 0x01, bytes[index + 3] == 0x02 {
            let name = Int(bytes[index + 28]) | Int(bytes[index + 29]) << 8
            let extra = Int(bytes[index + 30]) | Int(bytes[index + 31]) << 8
            let comment = Int(bytes[index + 32]) | Int(bytes[index + 33]) << 8
            offsets.append(index)
            index += 46 + name + extra + comment
        } else {
            index += 1
        }
    }
    return offsets
}

private func readU16(_ bytes: [UInt8], _ offset: Int) -> UInt16 {
    UInt16(bytes[offset]) | UInt16(bytes[offset + 1]) << 8
}

private func readU32(_ bytes: [UInt8], _ offset: Int) -> UInt32 {
    UInt32(bytes[offset]) | UInt32(bytes[offset + 1]) << 8 | UInt32(bytes[offset + 2]) << 16 | UInt32(bytes[offset + 3]) << 24
}

private func putU16(_ bytes: inout [UInt8], _ offset: Int, _ value: UInt16) {
    bytes[offset] = UInt8(truncatingIfNeeded: value)
    bytes[offset + 1] = UInt8(truncatingIfNeeded: value >> 8)
}

private func putU32(_ bytes: inout [UInt8], _ offset: Int, _ value: UInt32) {
    for index in 0..<4 { bytes[offset + index] = UInt8(truncatingIfNeeded: value >> UInt32(index * 8)) }
}

private func expectZIPParity(_ bytes: [UInt8], platform: String, component: DesktopHelperComponent?, _ label: String) {
    let data = Data(bytes)
    let swift = Result { try PackageZIP.validate(data, platform: platform, component: component, backend: .swift) }
    let rust = Result { try PackageZIP.validate(data, platform: platform, component: component, backend: .rust) }
    switch (swift, rust) {
    case (.success, .success): break
    case let (.failure(a), .failure(b)):
        #expect(checkErrorKind(a) == checkErrorKind(b), "\(label): \(a) vs \(b)")
    default:
        Issue.record("\(label): swift=\(swift) rust=\(rust)")
    }
}

@Test func packageZIPValidationMatchesSwiftForNamesComponentsAndStructure() throws {
    // Shipped Windows/macOS layouts and component payloads.
    let shipped = [
        "CastorPet.exe", "CastorSetup.exe", "Castor.ico", "swiftCore.dll", "WebView2Loader.dll",
        "onnxruntime.dll", "UI/index.html", "UI/app.css", "UI/app.js", "SetupUI/index.html",
        "SetupUI/setup.css", "SetupUI/setup.js", "models/AnimeFaceFeatures.onnx",
        "models/AnimeFaceBoxHead.onnx", "models/AnimeFaceLandmarks.onnx",
        "models/AnimeSegmentation.onnx", "licenses/onnxruntime-1.30.0-LICENSE.txt", "LICENSE",
        "THIRD_PARTY_NOTICES.md", "Start-Castor.cmd", "Start-Castor.ps1",
    ]
    expectZIPParity(checkZIPBytes(zipFiles(shipped)), platform: "windows_x86_64", component: nil, "shipped windows")
    expectZIPParity(checkZIPBytes(zipFiles(["CastorPet.exe", "UI/", "models/", "licenses/"])), platform: "windows_x86_64", component: nil, "folder markers")
    expectZIPParity(checkZIPBytes(zipFiles(["Castor.app/Contents/MacOS/Castor"])), platform: "macos_arm64", component: nil, "mac app")
    expectZIPParity(checkZIPBytes(zipFiles(["Castor.app/Contents/MacOS/Castor"])), platform: "macos_x86_64", component: nil, "mac x86 app")
    expectZIPParity(checkZIPBytes(zipFiles(["Castor.app/x/"])), platform: "macos_arm64", component: nil, "mac folder marker")
    expectZIPParity(checkZIPBytes(zipFiles(shipped), comment: Data("hello".utf8)), platform: "windows_x86_64", component: nil, "comment")
    expectZIPParity(checkZIPBytes(zipFiles(["CastorPet.exe"]), comment: Data(repeating: 1, count: 200)), platform: "windows_x86_64", component: nil, "long comment")
    expectZIPParity(checkZIPBytes([]), platform: "windows_x86_64", component: nil, "zero entries")

    // All TalkCompare odd names, with app and helper bases on Windows and macOS.
    let odd = [
        "../x.dll", "a//b", "/LICENSE", "C:x.dll", "a\\b.dll", "CON.dll", "aux.dll",
        "licenses/nul.txt", "licenses/NUL.x.txt", "UI/", "UI/x.js", "licenses/", "licenses/A.TXT",
        "castorpet.EXE", "license", "é.dll", "e\u{301}.dll", "ß.dll", "SS.dll", "İ.dll", "i̇.dll",
        "x.dll.", "x .dll", "x?.dll", "x\u{1}.dll", "日本.dll", "_internal/com1.dll",
        "_internal/a/b.pyd", "Castor.app/", "Castor.app/a/../b", "Castor.app/a", ".hidden",
        "Castor.ico", "ﬁ.dll", "K.dll", "k.dll", "Castor.app/日本語.txt", "Castor.app/é.dll",
    ]
    for name in odd {
        expectZIPParity(checkZIPBytes(zipFiles(["CastorPet.exe", "swiftCore.dll", name])),
                        platform: "windows_x86_64", component: nil, "win app \(name.debugDescription)")
        expectZIPParity(checkZIPBytes(zipFiles(["CastorPet.exe", "swiftCore.dll", name])),
                        platform: "windows_x86_64", component: .neuralTTS, "win helper \(name.debugDescription)")
        expectZIPParity(checkZIPBytes(zipFiles(["CastorNeuralTTS.exe", name])),
                        platform: "windows_x86_64", component: .neuralTTS, "helper \(name.debugDescription)")
        expectZIPParity(checkZIPBytes(zipFiles(["Castor.app/Contents/MacOS/Castor", name])),
                        platform: "macos_arm64", component: nil, "mac app \(name.debugDescription)")
        expectZIPParity(checkZIPBytes(zipFiles(["CastorNeuralTTS.app/Contents/MacOS/CastorNeuralTTS", name])),
                        platform: "macos_arm64", component: .neuralTTS, "mac helper \(name.debugDescription)")
    }
    // Case-insensitive duplicate names and non-ASCII canonical duplicates.
    expectZIPParity(checkZIPBytes(zipFiles(["CastorNeuralTTS.exe", "_internal/A.dll", "_internal/a.DLL"])),
                    platform: "windows_x86_64", component: .neuralTTS, "case duplicate")
    expectZIPParity(checkZIPBytes(zipFiles(["Castor.app/a", "Castor.app/A"])),
                    platform: "macos_arm64", component: nil, "mac case duplicate")
    expectZIPParity(checkZIPBytes(zipFiles(["Castor.app/é", "Castor.app/e\u{301}"])),
                    platform: "macos_arm64", component: nil, "canonical duplicate")
    expectZIPParity(checkZIPBytes(zipFiles(["Castor.app/ß", "Castor.app/SS"])),
                    platform: "macos_arm64", component: nil, "sharp-s duplicate")
    expectZIPParity(checkZIPBytes(zipFiles(["Castor.app/İ", "Castor.app/i\u{307}"])),
                    platform: "macos_arm64", component: nil, "dotted I duplicate")

    // Component allowlists.
    let common = ["feelings.json", "tokenizer.json", "LICENSE", "THIRD_PARTY_NOTICES.md", "licenses/", "licenses/ruri-v3-70m-Apache-2.0-LICENSE.txt"]
    expectZIPParity(checkZIPBytes(zipFiles(common + ["CastorFeelings.mlmodelc/", "CastorFeelings.mlmodelc/model.mil", "CastorFeelings.mlmodelc/weights/weight.bin"])),
                    platform: "macos_arm64", component: .feelings, "feelings mac")
    expectZIPParity(checkZIPBytes(zipFiles(common + ["CastorFeelings.onnx"])),
                    platform: "windows_x86_64", component: .feelings, "feelings win")
    for (name, platform) in [("CastorFeelings.onnx", "macos_arm64"), ("CastorFeelings.mlmodelc/model.mil", "windows_x86_64"),
                             ("CastorPet.exe", "windows_x86_64"), ("CastorFeelings.app/Contents/MacOS/CastorFeelings", "macos_arm64"),
                             ("licenses/run.exe", "windows_x86_64"), ("tokenizer_fixtures.json", "macos_arm64")] {
        expectZIPParity(checkZIPBytes(zipFiles(common + [name])), platform: platform, component: .feelings, "feelings reject \(name)")
    }
    expectZIPParity(checkZIPBytes(zipFiles(["parts.json", "PartsBody.mlmodelc/model.mil", "PartsHead.mlmodelc/model.mil", "PartsRefiner.mlmodelc/model.mil", "LICENSE"])),
                    platform: "macos_arm64", component: .seeThrough, "seeThrough mac")
    expectZIPParity(checkZIPBytes(zipFiles(["parts.json", "PartsBody.onnx", "PartsHead.onnx", "PartsRefiner.onnx"])),
                    platform: "windows_x86_64", component: .seeThrough, "seeThrough win")
    expectZIPParity(checkZIPBytes(zipFiles(["parts.json", "PartsBody.mlmodelc/model.mil"])),
                    platform: "windows_x86_64", component: .seeThrough, "seeThrough cross-platform reject")
    expectZIPParity(checkZIPBytes(zipFiles(["depth.json", "PartsDepth.mlmodelc/model.mil"])),
                    platform: "macos_arm64", component: .depth, "depth mac")
    expectZIPParity(checkZIPBytes(zipFiles(["PartsDepth.onnx"])),
                    platform: "windows_x86_64", component: .depth, "depth win")
    expectZIPParity(checkZIPBytes(zipFiles(["PartsDepth.mlmodelc/model.mil"])),
                    platform: "windows_x86_64", component: .depth, "depth cross-platform reject")
    expectZIPParity(checkZIPBytes(zipFiles(["CastorNeuralTTS.exe", "_internal/python312.dll", "licenses/Qwen/LICENSE"])),
                    platform: "windows_x86_64", component: .neuralTTS, "helper win")
    expectZIPParity(checkZIPBytes(zipFiles(["CastorNeuralTTS.exe", "_internal/python312.dll", "licenses/Qwen/LICENSE"])),
                    platform: "windows_x86_64", component: nil, "helper is not app")
    expectZIPParity(checkZIPBytes(zipFiles(["CastorNeuralTTS.app/Contents/MacOS/CastorNeuralTTS"])),
                    platform: "macos_arm64", component: .neuralTTS, "helper mac")
    expectZIPParity(checkZIPBytes(zipFiles(["CastorNeuralTTS.exe", "_internal/../bad.dll"])),
                    platform: "windows_x86_64", component: .neuralTTS, "helper traversal")
    expectZIPParity(checkZIPBytes(zipFiles(["CastorNeuralTTS.exe", "_internal/CON.dll"])),
                    platform: "windows_x86_64", component: .neuralTTS, "helper reserved")
    expectZIPParity(checkZIPBytes(zipFiles(["CastorNeuralTTS.exe", "_internal/folder./bad.dll"])),
                    platform: "windows_x86_64", component: .neuralTTS, "helper trailing dot")
    expectZIPParity(checkZIPBytes(zipFiles(["CastorNeuralTTS.exe", "_internal/folder /bad.dll"])),
                    platform: "windows_x86_64", component: .neuralTTS, "helper trailing space")
    expectZIPParity(checkZIPBytes(zipFiles(["CastorNeuralTTS.exe", "_internal/x?.dll"])),
                    platform: "windows_x86_64", component: .neuralTTS, "helper bad char")
    expectZIPParity(checkZIPBytes(zipFiles(["CastorNeuralTTS.exe", "_internal/x .dll"])),
                    platform: "windows_x86_64", component: .neuralTTS, "helper inner space")
    expectZIPParity(checkZIPBytes(zipFiles(["CastorNeuralTTS.exe", "_internal/x.dll."])),
                    platform: "windows_x86_64", component: .neuralTTS, "helper trailing dot file")
    expectZIPParity(checkZIPBytes(zipFiles(["CastorNeuralTTS.exe", "_internal/com0.txt"])),
                    platform: "windows_x86_64", component: .neuralTTS, "helper com0")

    // Platforms and components.
    expectZIPParity(checkZIPBytes(zipFiles(["CastorPet.exe"])), platform: "linux", component: nil, "linux platform")
    expectZIPParity(checkZIPBytes(zipFiles(["CastorPet.exe"])), platform: "windows_x86_64", component: .feelings, "wrong component")
    expectZIPParity([], platform: "windows_x86_64", component: nil, "empty archive")

    // Structural flags, methods, modes and bounds.
    let base = checkZIPBytes([
        CheckZipEntry(name: "CastorPet.exe", data: Data("payload".utf8)),
        CheckZipEntry(name: "swiftCore.dll", data: Data("dll".utf8)),
    ])
    expectZIPParity(base, platform: "windows_x86_64", component: nil, "base")
    let central = centralOffsets(base)
    let c0 = central[0], c1 = central[1]
    let l0 = Int(readU32(base, c0 + 42))
    let eocd = base.count - 22
    for (flags, expectedIndex) in [(UInt16(1), 0), (8, 1), (2048, 2)] {
        var bytes = base
        putU16(&bytes, c0 + 8, flags); putU16(&bytes, l0 + 6, flags)
        expectZIPParity(bytes, platform: "windows_x86_64", component: nil, "flags \(expectedIndex)")
    }
    var variant = base
    putU16(&variant, c0 + 10, 12); putU16(&variant, l0 + 8, 12)
    expectZIPParity(variant, platform: "windows_x86_64", component: nil, "method 12")
    variant = base
    putU16(&variant, c0 + 10, 8); putU16(&variant, l0 + 8, 8)
    expectZIPParity(variant, platform: "windows_x86_64", component: nil, "method 8")
    variant = base
    putU16(&variant, l0 + 6, 1)
    expectZIPParity(variant, platform: "windows_x86_64", component: nil, "local flags mismatch")
    variant = base
    putU16(&variant, l0 + 8, 8)
    expectZIPParity(variant, platform: "windows_x86_64", component: nil, "local method mismatch")
    variant = base
    putU16(&variant, l0 + 26, 1)
    expectZIPParity(variant, platform: "windows_x86_64", component: nil, "local name length mismatch")
    variant = base
    putU16(&variant, l0 + 28, 1000)
    expectZIPParity(variant, platform: "windows_x86_64", component: nil, "local extra overruns")
    variant = base
    putU32(&variant, c0 + 20, UInt32.max)
    expectZIPParity(variant, platform: "windows_x86_64", component: nil, "compressed max")
    variant = base
    putU32(&variant, c0 + 24, UInt32.max)
    expectZIPParity(variant, platform: "windows_x86_64", component: nil, "uncompressed max")
    variant = base
    putU32(&variant, c0 + 42, UInt32(c0))
    expectZIPParity(variant, platform: "windows_x86_64", component: nil, "local offset into central")
    variant = base
    putU32(&variant, c0 + 42, UInt32(l0))
    expectZIPParity(variant, platform: "windows_x86_64", component: nil, "local offset shared")
    variant = base
    putU32(&variant, c0 + 42, UInt32(c1 - 1))
    expectZIPParity(variant, platform: "windows_x86_64", component: nil, "local offset unaligned")
    variant = base
    putU32(&variant, c0, 0xdeadbeef)
    expectZIPParity(variant, platform: "windows_x86_64", component: nil, "central signature")
    variant = base
    putU32(&variant, c0 + 20, 10_000)
    expectZIPParity(variant, platform: "windows_x86_64", component: nil, "data overlaps central")
    variant = base
    putU16(&variant, c0 + 32, 1)
    expectZIPParity(variant, platform: "windows_x86_64", component: nil, "entry comment shifts cursor")
    variant = base
    putU16(&variant, c0 + 28, 1)
    expectZIPParity(variant, platform: "windows_x86_64", component: nil, "name length mismatch")
    variant = base
    putU32(&variant, c0 + 38, 0o120777 << 16)
    expectZIPParity(variant, platform: "windows_x86_64", component: nil, "symlink mode")
    variant = base
    putU32(&variant, c0 + 38, 0o107755 << 16)
    expectZIPParity(variant, platform: "windows_x86_64", component: nil, "setuid mode accepted")
    variant = base
    putU32(&variant, c0 + 38, 0)
    expectZIPParity(variant, platform: "windows_x86_64", component: nil, "zero mode accepted")

    // EOCD variants.
    variant = base; putU16(&variant, eocd + 4, 1)
    expectZIPParity(variant, platform: "windows_x86_64", component: nil, "disk number")
    variant = base; putU16(&variant, eocd + 6, 1)
    expectZIPParity(variant, platform: "windows_x86_64", component: nil, "central disk")
    variant = base; putU16(&variant, eocd + 8, 1)
    expectZIPParity(variant, platform: "windows_x86_64", component: nil, "entries on disk")
    variant = base; putU16(&variant, eocd + 10, 0); putU16(&variant, eocd + 8, 0)
    expectZIPParity(variant, platform: "windows_x86_64", component: nil, "zero entries field")
    variant = base; putU16(&variant, eocd + 10, 65535)
    expectZIPParity(variant, platform: "windows_x86_64", component: nil, "entries 65535")
    variant = base; putU32(&variant, eocd + 12, 1)
    expectZIPParity(variant, platform: "windows_x86_64", component: nil, "central size")
    variant = base; putU32(&variant, eocd + 16, 1)
    expectZIPParity(variant, platform: "windows_x86_64", component: nil, "central offset")
    variant = base; putU16(&variant, eocd + 20, 1)
    expectZIPParity(variant, platform: "windows_x86_64", component: nil, "comment length")
    expectZIPParity(base + [0], platform: "windows_x86_64", component: nil, "trailing byte")
    for count in [1, 2, 10, 21] {
        expectZIPParity(Array(base.dropLast(count)), platform: "windows_x86_64", component: nil, "truncated \(count)")
    }
    expectZIPParity(Array(base.prefix(21)), platform: "windows_x86_64", component: nil, "short archive")

    // Declared expanded size: exactly 4 GiB passes, one more byte fails.
    var expanded = base
    for offset in central { putU32(&expanded, offset + 24, 0x8000_0000) }
    expectZIPParity(expanded, platform: "windows_x86_64", component: nil, "expanded exactly 4GiB")
    putU32(&expanded, c0 + 24, 0x8000_0001)
    expectZIPParity(expanded, platform: "windows_x86_64", component: nil, "expanded over 4GiB")
}

#if CASTOR_RUST_CORE
@Test func packageCheckRecordsRustAndFollowsFallbackRules() throws {
    let root = try freshCheckDirectory("counts")
    defer { try? FileManager.default.removeItem(at: root) }
    let file = root.appendingPathComponent("payload.bin")
    try Data("payload".utf8).write(to: file)
    let validZIP = Data(checkZIPBytes(zipFiles(["CastorPet.exe", "swiftCore.dll"])))
    let invalidZIP = Data(checkZIPBytes(zipFiles(["CastorPet.exe", "../evil"])))
    let nonASCIIName = Data(checkZIPBytes(zipFiles(["Castor.app/Contents/MacOS/Castor", "Castor.app/日本語.txt"])))
    let invalidNonASCII = Data(checkZIPBytes(zipFiles(["CastorPet.exe", "../é.dll"])))

    var shaValue = ""
    let shaCounts = try packageCheckCapture { shaValue = PackageIntegrity.sha256(Data("abc".utf8), backend: .rust) }
    #expect(shaValue == "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(shaCounts.rust == 1 && shaCounts.fallback == 0, "\(shaCounts)")
    #endif
    var fileHash = ""
    let fileCounts = try packageCheckCapture { fileHash = try PackageIntegrity.sha256(file: file, backend: .rust) }
    #expect(fileHash == PackageIntegrity.sha256Swift(Data("payload".utf8)))
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(fileCounts.rust == 1 && fileCounts.fallback == 0, "\(fileCounts)")
    #endif
    let missingCounts = try packageCheckCapture {
        #expect(throws: (any Error).self) { _ = try PackageIntegrity.sha256(file: root.appendingPathComponent("missing"), backend: .rust) }
    }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(missingCounts.rust == 0 && missingCounts.fallback == 0, "\(missingCounts)")
    #endif

    let zipCounts = try packageCheckCapture {
        try PackageZIP.validate(validZIP, platform: "windows_x86_64", component: nil, backend: .rust)
    }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(zipCounts.rust == 1 && zipCounts.fallback == 0, "\(zipCounts)")
    #endif
    let invalidZipCounts = try packageCheckCapture {
        #expect(throws: PackageZIP.ZIPError.self) {
            try PackageZIP.validate(invalidZIP, platform: "windows_x86_64", component: nil, backend: .rust)
        }
    }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(invalidZipCounts.rust == 0 && invalidZipCounts.fallback == 0, "\(invalidZipCounts)")
    #endif
    let delegateZipCounts = try packageCheckCapture {
        try PackageZIP.validate(nonASCIIName, platform: "macos_arm64", component: nil, backend: .rust)
    }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(delegateZipCounts.rust == 0 && delegateZipCounts.fallback == 0, "\(delegateZipCounts)")
    #endif
    let invalidDelegateCounts = try packageCheckCapture {
        #expect(throws: PackageZIP.ZIPError.self) {
            try PackageZIP.validate(invalidNonASCII, platform: "windows_x86_64", component: nil, backend: .rust)
        }
    }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(invalidDelegateCounts.rust == 0 && invalidDelegateCounts.fallback == 0, "\(invalidDelegateCounts)")
    #endif

    // Manifest package success and refusal counts.
    let asset = "Castor-v1.2.0-windows_x86_64.zip"
    let releaseObject: [String: Any] = ["tag_name": "v1.2.0", "draft": false, "prerelease": false,
        "assets": [["name": asset, "browser_download_url": "https://github.com/Methurcoder/Castor/releases/download/v1.2.0/\(asset)", "size": 5000]]]
    let release = try JSONDecoder().decode(DesktopRelease.self, from: JSONSerialization.data(withJSONObject: releaseObject))
    let goodManifest = try JSONDecoder().decode(DesktopDownloadManifest.self, from: JSONSerialization.data(withJSONObject: [
        "schema": 1, "version": "v1.2.0",
        "platforms": ["windows_x86_64": ["asset": asset, "sha256": checkHexSHA, "bytes": 5000]],
    ]))
    let badManifest = try JSONDecoder().decode(DesktopDownloadManifest.self, from: JSONSerialization.data(withJSONObject: [
        "schema": 1, "version": "v1.2.0",
        "platforms": ["windows_x86_64": ["asset": asset, "sha256": checkHexSHA, "bytes": 5001]],
    ]))
    let packageCounts = try packageCheckCapture {
        _ = try goodManifest.package(platform: "windows_x86_64", release: release, backend: .rust)
    }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(packageCounts.rust == 1 && packageCounts.fallback == 0, "\(packageCounts)")
    #endif
    let badPackageCounts = try packageCheckCapture {
        #expect(throws: DesktopInstaller.InstallError.self) {
            _ = try badManifest.package(platform: "windows_x86_64", release: release, backend: .rust)
        }
    }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(badPackageCounts.rust == 0 && badPackageCounts.fallback == 0, "\(badPackageCounts)")
    #endif

    // Version strings: ASCII uses Rust; non-ASCII is left to Swift without counting.
    let newerCounts = try packageCheckCapture {
        #expect(InAppSetup.isNewer(tag: "1.1.1-a", than: "1.1.1", backend: .rust))
    }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(newerCounts.rust == 1 && newerCounts.fallback == 0, "\(newerCounts)")
    #endif
    let nonASCIIVersionCounts = try packageCheckCapture {
        #expect(!InAppSetup.isNewer(tag: "１.２", than: "1.0", backend: .rust))
        #expect(InAppSetup.displayName("1.1.1-é", backend: .rust) == "1.1.1-é")
    }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(nonASCIIVersionCounts.rust == 0 && nonASCIIVersionCounts.fallback == 0, "\(nonASCIIVersionCounts)")
    #endif
    let displayCounts = try packageCheckCapture {
        #expect(InAppSetup.displayName("1.1.1-a", backend: .rust) == "1.1.1 (a)")
    }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(displayCounts.rust == 1 && displayCounts.fallback == 0, "\(displayCounts)")
    #endif
}
#endif

#if DEBUG && CASTOR_RUST_CORE
@Test func packageCheckHooksFallBackOnceForEveryEntry() throws {
    defer { RustPhase5TestHooks.clear(.packageCheck) }
    let root = try freshCheckDirectory("hooks")
    defer { try? FileManager.default.removeItem(at: root) }
    let file = root.appendingPathComponent("payload.bin")
    try Data("payload".utf8).write(to: file)
    let validZIP = Data(checkZIPBytes(zipFiles(["CastorPet.exe", "swiftCore.dll"])))
    let invalidZIP = Data(checkZIPBytes(zipFiles(["CastorPet.exe", "../evil"])))
    let expectedSHA = PackageIntegrity.sha256Swift(Data("abc".utf8))

    RustPhase5TestHooks.failNext(.packageCheck)
    var shaValue = ""
    let c1 = try packageCheckCapture { shaValue = PackageIntegrity.sha256(Data("abc".utf8), backend: .rust) }
    #expect(shaValue == expectedSHA)
    #expect(c1.rust == 0 && c1.fallback == 1, "\(c1)")

    RustPhase5TestHooks.failNext(.packageCheck)
    var fileSHA = ""
    let c2 = try packageCheckCapture { fileSHA = try PackageIntegrity.sha256(file: file, backend: .rust) }
    #expect(fileSHA == PackageIntegrity.sha256Swift(Data("payload".utf8)))
    #expect(c2.rust == 0 && c2.fallback == 1, "\(c2)")

    RustPhase5TestHooks.failNext(.packageCheck)
    let c3 = try packageCheckCapture {
        try PackageZIP.validate(validZIP, platform: "windows_x86_64", component: nil, backend: .rust)
    }
    #expect(c3.rust == 0 && c3.fallback == 1, "\(c3)")

    // A fallback retry that then rejects the archive still counts one fallback.
    RustPhase5TestHooks.failNext(.packageCheck)
    let c4 = try packageCheckCapture {
        #expect(throws: PackageZIP.ZIPError.self) {
            try PackageZIP.validate(invalidZIP, platform: "windows_x86_64", component: nil, backend: .rust)
        }
    }
    #expect(c4.rust == 0 && c4.fallback == 1, "\(c4)")

    let asset = "Castor-v1.2.0-windows_x86_64.zip"
    let release = try JSONDecoder().decode(DesktopRelease.self, from: JSONSerialization.data(withJSONObject: [
        "tag_name": "v1.2.0", "draft": false, "prerelease": false,
        "assets": [["name": asset, "browser_download_url": "https://github.com/Methurcoder/Castor/releases/download/v1.2.0/\(asset)", "size": 5000]],
    ]))
    let manifest = try JSONDecoder().decode(DesktopDownloadManifest.self, from: JSONSerialization.data(withJSONObject: [
        "schema": 1, "version": "v1.2.0",
        "platforms": ["windows_x86_64": ["asset": asset, "sha256": checkHexSHA, "bytes": 5000]],
    ]))
    RustPhase5TestHooks.failNext(.packageCheck)
    let c5 = try packageCheckCapture {
        let result = try manifest.package(platform: "windows_x86_64", release: release, backend: .rust)
        #expect(result.1.absoluteString == "https://github.com/Methurcoder/Castor/releases/download/v1.2.0/\(asset)")
    }
    #expect(c5.rust == 0 && c5.fallback == 1, "\(c5)")

    RustPhase5TestHooks.failNext(.packageCheck)
    let c6 = try packageCheckCapture {
        #expect(InAppSetup.isNewer(tag: "1.1.1-a", than: "1.1.1", backend: .rust))
    }
    #expect(c6.rust == 0 && c6.fallback == 1, "\(c6)")

    RustPhase5TestHooks.failNext(.packageCheck)
    let c7 = try packageCheckCapture {
        #expect(InAppSetup.displayName("1.1.1-a", backend: .rust) == "1.1.1 (a)")
    }
    #expect(c7.rust == 0 && c7.fallback == 1, "\(c7)")

    // after: 1 lets one call pass and fails the second.
    RustPhase5TestHooks.failNext(.packageCheck, after: 1)
    let passed = try packageCheckCapture { _ = PackageIntegrity.sha256(Data("abc".utf8), backend: .rust) }
    let tripped = try packageCheckCapture { _ = PackageIntegrity.sha256(Data("abc".utf8), backend: .rust) }
    #expect(passed.rust == 1 && passed.fallback == 0, "\(passed)")
    #expect(tripped.rust == 0 && tripped.fallback == 1, "\(tripped)")

    // A Swift-backend call leaves the hook armed for the next Rust call.
    RustPhase5TestHooks.failNext(.packageCheck)
    let swiftCounts = try packageCheckCapture { _ = PackageIntegrity.sha256(Data("abc".utf8), backend: .swift) }
    #expect(swiftCounts.rust == 0 && swiftCounts.fallback == 0, "\(swiftCounts)")
    let armed = try packageCheckCapture { _ = PackageIntegrity.sha256(Data("abc".utf8), backend: .rust) }
    #expect(armed.rust == 0 && armed.fallback == 1, "\(armed)")
}
#endif
