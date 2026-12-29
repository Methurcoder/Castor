import ArilsCore
import Foundation
import Testing
@testable import PetRuntime

private struct ExtractZipEntry {
    var name: String
    var data = Data()
    var mode: UInt32 = 0o100644
    var method: UInt16 = 0
    var flags: UInt16 = 0
}

private let extractCRCTable: [UInt32] = (0..<256).map { n in
    (0..<8).reduce(UInt32(n)) { c, _ in c & 1 == 1 ? 0xEDB88320 ^ (c >> 1) : c >> 1 }
}

private func extractCRC32(_ data: Data) -> UInt32 {
    ~data.reduce(~UInt32(0)) { table, byte in extractCRCTable[Int((table ^ UInt32(byte)) & 255)] ^ (table >> 8) }
}

private func extractDeflate(_ data: Data) -> Data {
    #if canImport(Darwin)
    return ((try? (data as NSData).compressed(using: .zlib)) as Data?) ?? data
    #else
    // Foundation has no compressor here: raw deflate made of stored blocks.
    let bytes = [UInt8](data)
    var out = Data()
    var start = 0
    repeat {
        let end = min(start + 65_535, bytes.count)
        let count = UInt16(end - start)
        out.append(end == bytes.count ? 1 : 0)
        for value in [count, ~count] {
            out.append(UInt8(value & 255)); out.append(UInt8(value >> 8))
        }
        out.append(contentsOf: bytes[start..<end])
        start = end
    } while start < bytes.count
    return out
    #endif
}

private func makeExtractZIP(_ entries: [ExtractZipEntry], comment: Data = Data()) -> Data {
    var out = Data(), central = Data()
    func le(_ value: UInt64, _ count: Int, _ target: inout Data) {
        for index in 0..<count { target.append(UInt8(truncatingIfNeeded: value >> UInt64(index * 8))) }
    }
    for entry in entries {
        let name = Data(entry.name.utf8)
        let offset = out.count
        let packed = entry.method == 8 && !entry.data.isEmpty ? extractDeflate(entry.data) : entry.data
        let method = entry.method == 8 && !entry.data.isEmpty ? UInt16(8) : UInt16(0)
        let crc = UInt64(extractCRC32(entry.data))
        le(0x0403_4b50, 4, &out); le(20, 2, &out); le(UInt64(entry.flags), 2, &out); le(UInt64(method), 2, &out)
        le(0, 4, &out); le(crc, 4, &out); le(UInt64(packed.count), 4, &out); le(UInt64(entry.data.count), 4, &out)
        le(UInt64(name.count), 2, &out); le(0, 2, &out)
        out.append(name); out.append(packed)
        le(0x0201_4b50, 4, &central); le(0x031e, 2, &central); le(20, 2, &central)
        le(UInt64(entry.flags), 2, &central); le(UInt64(method), 2, &central)
        le(0, 4, &central); le(crc, 4, &central)
        le(UInt64(packed.count), 4, &central); le(UInt64(entry.data.count), 4, &central)
        le(UInt64(name.count), 2, &central); le(0, 2, &central); le(0, 2, &central)
        le(0, 2, &central); le(0, 2, &central)
        le(UInt64(entry.mode) << 16, 4, &central); le(UInt64(offset), 4, &central)
        central.append(name)
    }
    let centralOffset = out.count
    out.append(central)
    le(0x0605_4b50, 4, &out); le(0, 2, &out); le(0, 2, &out)
    le(UInt64(entries.count), 2, &out); le(UInt64(entries.count), 2, &out)
    le(UInt64(central.count), 4, &out); le(UInt64(centralOffset), 4, &out)
    le(UInt64(comment.count), 2, &out); out.append(comment)
    return out
}

private func extractCentralOffsets(_ data: Data) -> [Int] {
    let bytes = [UInt8](data)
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

private func extractU16(_ data: Data, _ offset: Int) -> Int {
    Int(data[data.startIndex + offset]) | Int(data[data.startIndex + offset + 1]) << 8
}

private func extractU32(_ data: Data, _ offset: Int) -> UInt32 {
    let bytes = [UInt8](data[offset..<offset + 4])
    return UInt32(bytes[0]) | UInt32(bytes[1]) << 8 | UInt32(bytes[2]) << 16 | UInt32(bytes[3]) << 24
}

private func extractPutU16(_ data: inout Data, _ offset: Int, _ value: UInt16) {
    let start = data.startIndex + offset
    data[start] = UInt8(truncatingIfNeeded: value)
    data[start + 1] = UInt8(truncatingIfNeeded: value >> 8)
}

private func extractPutU32(_ data: inout Data, _ offset: Int, _ value: UInt32) {
    let start = data.startIndex + offset
    for index in 0..<4 { data[start + index] = UInt8(truncatingIfNeeded: value >> UInt32(index * 8)) }
}

private func freshExtractDirectory(_ label: String) throws -> URL {
    let root = FileManager.default.temporaryDirectory
        .appendingPathComponent("castor-phase5-b2-\(label)-\(UUID().uuidString)", isDirectory: true)
    try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    return root
}

private func removeWritableTree(_ root: URL) {
    let manager = FileManager.default
    if let enumerator = manager.enumerator(at: root, includingPropertiesForKeys: [.isDirectoryKey]) {
        for case let item as URL in enumerator {
            if (try? item.resourceValues(forKeys: [.isDirectoryKey]).isDirectory) == true {
                try? manager.setAttributes([.posixPermissions: 0o700], ofItemAtPath: item.path)
            }
        }
    }
    try? manager.setAttributes([.posixPermissions: 0o700], ofItemAtPath: root.path)
    try? manager.removeItem(at: root)
}

private func extractTreeSnapshot(_ root: URL) -> [String] {
    let manager = FileManager.default
    guard let enumerator = manager.enumerator(at: root, includingPropertiesForKeys: nil) else { return [] }
    let prefix = root.standardizedFileURL.path.hasSuffix("/") ? root.standardizedFileURL.path : root.standardizedFileURL.path + "/"
    var lines: [String] = []
    for case let item as URL in enumerator {
        let full = item.standardizedFileURL.path
        guard full.hasPrefix(prefix) else { continue }
        let relative = String(full.dropFirst(prefix.count))
        guard let attributes = try? manager.attributesOfItem(atPath: item.path) else { continue }
        let mode = String((attributes[.posixPermissions] as? Int ?? 0) & 0o777, radix: 8)
        if attributes[.type] as? FileAttributeType == .typeDirectory {
            lines.append("\(relative)/ \(mode)")
        } else {
            let data = (try? Data(contentsOf: item)) ?? Data()
            lines.append("\(relative) \(mode) \(data.count) \(extractCRC32(data))")
        }
    }
    return lines.sorted()
}

private struct ExtractFallbackInjected: Error {}

private final class ExtractProbe: @unchecked Sendable {
    private let lock = NSLock()
    private var values: [String] = []
    func record(_ value: String) {
        lock.lock(); values.append(value); lock.unlock()
    }
    var count: Int {
        lock.lock(); defer { lock.unlock() }; return values.count
    }
    var observations: [String] {
        lock.lock(); defer { lock.unlock() }; return values
    }
}

private func destinationState(_ destination: URL) -> String {
    let manager = FileManager.default
    guard manager.fileExists(atPath: destination.path) else { return "ABSENT" }
    return extractTreeSnapshot(destination).joined(separator: "|")
}

#if os(macOS)
@discardableResult
private func runDitto(_ archive: URL, _ destination: URL) throws -> Int32 {
    let process = Process()
    process.executableURL = URL(fileURLWithPath: "/usr/bin/ditto")
    process.arguments = ["-x", "-k", archive.path, destination.path]
    process.standardOutput = FileHandle.nullDevice
    process.standardError = FileHandle.nullDevice
    try process.run()
    process.waitUntilExit()
    return process.terminationStatus
}
#endif

#if CASTOR_RUST_CORE
private func zipExtractCapture(_ body: () async throws -> Void) async rethrows -> (rust: Int, fallback: Int) {
    RustCoreActivity.beginThreadCapture()
    defer { RustCoreActivity.endThreadCapture() }
    try await body()
    return RustCoreActivity.threadCounts(.zipExtract)
}
#endif

#if os(macOS)
@Test func packageZIPExtractMatchesDittoForContentAndPermissions() async throws {
    let archives: [[ExtractZipEntry]] = [
        [
            ExtractZipEntry(name: "a/b/c.txt", data: Data("hello deflate world hello deflate world".utf8), mode: 0o100640, method: 8),
            ExtractZipEntry(name: "stored.txt", data: Data("stored data".utf8), mode: 0o100755),
            ExtractZipEntry(name: "empty.txt", mode: 0o100640),
            ExtractZipEntry(name: "rw/y.txt", data: Data("rw".utf8), mode: 0o104750), // setuid stripped to 0750
            ExtractZipEntry(name: "zero-mode.txt", data: Data("zero".utf8), mode: 0),
            ExtractZipEntry(name: "no-type-mode.txt", data: Data("type0".utf8), mode: 0o600),
            ExtractZipEntry(name: "ro/", mode: 0o040555),
            ExtractZipEntry(name: "ro/x.txt", data: Data("read only".utf8), mode: 0o100444),
            ExtractZipEntry(name: "rw/", mode: 0o040700),
            ExtractZipEntry(name: "d0/", mode: 0o040000),
            ExtractZipEntry(name: "seven/", mode: 0o040700),
            ExtractZipEntry(name: "seven/long.txt", data: Data(repeating: 0x41, count: 200_003), mode: 0o100755, method: 8),
        ],
        [
            ExtractZipEntry(name: "dir/nested/file.bin", data: Data((0..<5000).map { UInt8($0 % 251) }), mode: 0o100600, method: 8),
            ExtractZipEntry(name: "Castor.app/Contents/MacOS/Castor", data: Data("#!/bin/sh\n".utf8), mode: 0o100755),
            ExtractZipEntry(name: "LICENSE", data: Data("license text".utf8), mode: 0o100644),
        ],
    ]
    for (index, entries) in archives.enumerated() {
        let base = try freshExtractDirectory("ditto-\(index)")
        defer { removeWritableTree(base) }
        let archive = base.appendingPathComponent("archive-\(index).zip")
        try makeExtractZIP(entries).write(to: archive)
        let rustDestination = base.appendingPathComponent("rust")
        let dittoDestination = base.appendingPathComponent("ditto")
        try FileManager.default.createDirectory(at: rustDestination, withIntermediateDirectories: false)
        try FileManager.default.createDirectory(at: dittoDestination, withIntermediateDirectories: false)
        try await PackageZIP.extract(archive, to: rustDestination, backend: .rust, fallback: { archive, destination in
            guard try runDitto(archive, destination) == 0 else { throw ExtractFallbackInjected() }
        })
        #expect(try runDitto(archive, dittoDestination) == 0)
        let rustTree = extractTreeSnapshot(rustDestination)
        let dittoTree = extractTreeSnapshot(dittoDestination)
        #expect(rustTree == dittoTree, "archive \(index)\nrust: \(rustTree)\nditto: \(dittoTree)")
    }
}
#endif

#if CASTOR_RUST_CORE
@Test func packageZIPExtractRejectsUnsafeAndCorruptArchivesAndCleansUpBeforeFallback() async throws {
    let base = try freshExtractDirectory("fallback")
    defer { removeWritableTree(base) }
    func archive(_ name: String, _ data: Data) throws -> URL {
        let url = base.appendingPathComponent(name)
        try data.write(to: url)
        return url
    }
    let goodFirst = ExtractZipEntry(name: "first.txt", data: Data("first data".utf8), mode: 0o100644)
    let second = ExtractZipEntry(name: "second.bin", data: Data("second payload repeated second payload repeated".utf8), mode: 0o100644, method: 8)
    let clean = makeExtractZIP([goodFirst, second])
    let central = extractCentralOffsets(clean)
    let c1 = central[1]
    let l1 = Int(extractU32(clean, c1 + 42))

    var cases: [(String, URL)] = []
    var crcBad = clean
    let oldCRC = extractU32(crcBad, c1 + 16)
    extractPutU32(&crcBad, c1 + 16, oldCRC ^ 1)
    cases.append(("crc", try archive("crc.zip", crcBad)))
    var overrun = clean
    extractPutU32(&overrun, c1 + 24, 5)
    cases.append(("overrun", try archive("overrun.zip", overrun)))
    var underrun = clean
    extractPutU32(&underrun, c1 + 24, 10_000)
    cases.append(("underrun", try archive("underrun.zip", underrun)))
    var badDeflate = clean
    let dataStart = l1 + 30 + "second.bin".utf8.count
    badDeflate[dataStart] ^= 0xff
    badDeflate[dataStart + 1] ^= 0xff
    cases.append(("deflate", try archive("deflate.zip", badDeflate)))
    cases.append(("truncated", try archive("truncated.zip", clean.dropLast(5))))
    cases.append(("traversal", try archive("traversal.zip", makeExtractZIP([goodFirst, ExtractZipEntry(name: "../evil")]))))
    cases.append(("absolute", try archive("absolute.zip", makeExtractZIP([goodFirst, ExtractZipEntry(name: "/abs")]))))
    cases.append(("backslash", try archive("backslash.zip", makeExtractZIP([goodFirst, ExtractZipEntry(name: "a\\b")]))))
    cases.append(("case duplicate", try archive("duplicate.zip", makeExtractZIP([ExtractZipEntry(name: "A.txt"), ExtractZipEntry(name: "a.txt")]))))
    cases.append(("symlink", try archive("symlink.zip", makeExtractZIP([goodFirst, ExtractZipEntry(name: "link", mode: 0o120777)]))))
    cases.append(("fifo", try archive("fifo.zip", makeExtractZIP([goodFirst, ExtractZipEntry(name: "pipe", mode: 0o010644)]))))
    cases.append(("dir data", try archive("dirdata.zip", makeExtractZIP([ExtractZipEntry(name: "dir/", data: Data("x".utf8), mode: 0o040755)]))))
    cases.append(("non-ascii", try archive("nonascii.zip", makeExtractZIP([goodFirst, ExtractZipEntry(name: "Castor.app/日本語.txt", data: Data("x".utf8))]))))
    cases.append(("missing archive", base.appendingPathComponent("absent.zip")))

    for (label, archiveURL) in cases {
        for missingDestination in [false, true] {
            let destination = base.appendingPathComponent("dest-\(UUID().uuidString)")
            if !missingDestination { try FileManager.default.createDirectory(at: destination, withIntermediateDirectories: false) }
            let probe = ExtractProbe()
            do {
                try await PackageZIP.extract(archiveURL, to: destination, backend: .rust, fallback: { _, folder in
                    probe.record(destinationState(folder))
                    throw ExtractFallbackInjected()
                })
                Issue.record("\(label) should have invoked the throwing fallback")
            } catch is ExtractFallbackInjected {
                // expected
            }
            #expect(probe.count == 1, "\(label)")
            let expectedAtFallback = missingDestination ? "ABSENT" : ""
            #expect(probe.observations == [expectedAtFallback], "\(label) state at fallback: \(probe.observations)")
            if missingDestination {
                #expect(!FileManager.default.fileExists(atPath: destination.path), "\(label) removed created destination")
            } else {
                #expect(destinationState(destination) == "", "\(label) leaves empty destination")
            }
        }
    }

    // A succeeding fallback is used for corrupt input and returns normally.
    let fallbackDestination = base.appendingPathComponent("fallback-success")
    try FileManager.default.createDirectory(at: fallbackDestination, withIntermediateDirectories: false)
    try await PackageZIP.extract(cases[0].1, to: fallbackDestination, backend: .rust, fallback: { _, folder in
        try Data("from fallback".utf8).write(to: folder.appendingPathComponent("marker.txt"))
    })
    #expect(extractTreeSnapshot(fallbackDestination).count == 1)
    #expect(try Data(contentsOf: fallbackDestination.appendingPathComponent("marker.txt")) == Data("from fallback".utf8))
}

@Test func packageZIPExtractNeverOverwritesAndLeavesSymlinkTargetsAlone() async throws {
    let base = try freshExtractDirectory("no-overwrite")
    defer { removeWritableTree(base) }
    let archive = base.appendingPathComponent("overwrite.zip")
    try makeExtractZIP([ExtractZipEntry(name: "a.txt", data: Data("new content".utf8), mode: 0o100644)]).write(to: archive)
    let destination = base.appendingPathComponent("destination")
    try FileManager.default.createDirectory(at: destination, withIntermediateDirectories: false)
    try Data("original".utf8).write(to: destination.appendingPathComponent("a.txt"))
    let probe = ExtractProbe()
    do {
        try await PackageZIP.extract(archive, to: destination, backend: .rust, fallback: { _, _ in
            probe.record("called")
        })
        Issue.record("non-empty destination should be refused")
    } catch PackageZIP.ZIPError.invalid {
        // expected
    }
    #expect(probe.count == 0)
    #expect(try Data(contentsOf: destination.appendingPathComponent("a.txt")) == Data("original".utf8))
    #expect(extractTreeSnapshot(destination).count == 1)

    let plainFile = base.appendingPathComponent("plain")
    try Data("plain".utf8).write(to: plainFile)
    do {
        try await PackageZIP.extract(archive, to: plainFile, backend: .rust, fallback: { _, _ in probe.record("called") })
        Issue.record("a file destination should be refused")
    } catch PackageZIP.ZIPError.invalid {}
    #expect(probe.count == 0)
    #expect(try Data(contentsOf: plainFile) == Data("plain".utf8))

    #if os(macOS)
    let target = base.appendingPathComponent("empty-target")
    try FileManager.default.createDirectory(at: target, withIntermediateDirectories: false)
    let link = base.appendingPathComponent("dest-link")
    try FileManager.default.createSymbolicLink(at: link, withDestinationURL: target)
    do {
        try await PackageZIP.extract(archive, to: link, backend: .rust, fallback: { _, _ in probe.record("called") })
        Issue.record("a symlink destination should be refused")
    } catch PackageZIP.ZIPError.invalid {}
    #expect(probe.count == 0)
    #expect(extractTreeSnapshot(target).isEmpty)

    // A symlink entry inside the archive is refused and its target is untouched.
    let outside = base.appendingPathComponent("outside.txt")
    try Data("outside".utf8).write(to: outside)
    let symlinkArchive = base.appendingPathComponent("entry-link.zip")
    try makeExtractZIP([
        ExtractZipEntry(name: "first.txt", data: Data("ok".utf8)),
        ExtractZipEntry(name: "Castor.app/link", data: Data(outside.path.utf8), mode: 0o120777),
    ]).write(to: symlinkArchive)
    let cleanDestination = base.appendingPathComponent("symlink-destination")
    try FileManager.default.createDirectory(at: cleanDestination, withIntermediateDirectories: false)
    let symlinkProbe = ExtractProbe()
    do {
        try await PackageZIP.extract(symlinkArchive, to: cleanDestination, backend: .rust, fallback: { _, folder in
            symlinkProbe.record(destinationState(folder))
            throw ExtractFallbackInjected()
        })
    } catch is ExtractFallbackInjected {}
    #expect(symlinkProbe.observations == [""])
    #expect(try Data(contentsOf: outside) == Data("outside".utf8))
    #expect(!FileManager.default.fileExists(atPath: cleanDestination.appendingPathComponent("Castor.app").path))
    #endif

    // Reserved Windows device names are refused by packageCheck for windows_x86_64.
    let reservedZip = makeExtractZIP([ExtractZipEntry(name: "_internal/CON.dll", data: Data("x".utf8))])
    #expect(throws: PackageZIP.ZIPError.self) {
        try PackageZIP.validate(reservedZip, platform: "windows_x86_64", component: .neuralTTS, backend: .rust)
    }
#if os(Windows)
    let reservedDestination = base.appendingPathComponent("reserved-destination")
    try FileManager.default.createDirectory(at: reservedDestination, withIntermediateDirectories: false)
    let reservedArchive = base.appendingPathComponent("reserved.zip")
    try reservedZip.write(to: reservedArchive)
    let reservedProbe = ExtractProbe()
    do {
        try await PackageZIP.extract(reservedArchive, to: reservedDestination, backend: .rust, fallback: { _, folder in
            reservedProbe.record(destinationState(folder))
            throw ExtractFallbackInjected()
        })
    } catch is ExtractFallbackInjected {}
    #expect(reservedProbe.observations == [""] || reservedProbe.observations == ["ABSENT"])
#endif
}

#endif

#if CASTOR_RUST_CORE
@Test func zipExtractCountsRustAndFallbackForEveryOutcome() async throws {
    let base = try freshExtractDirectory("counts")
    defer { removeWritableTree(base) }
    let archiveURL = base.appendingPathComponent("good.zip")
    let entries = [
        ExtractZipEntry(name: "a/b.txt", data: Data("deflated payload deflated payload".utf8), mode: 0o100640, method: 8),
        ExtractZipEntry(name: "stored.txt", data: Data("stored".utf8), mode: 0o100755),
    ]
    try makeExtractZIP(entries).write(to: archiveURL)
    let goodDestination = base.appendingPathComponent("good-out")
    try FileManager.default.createDirectory(at: goodDestination, withIntermediateDirectories: false)
    let unlockedProbe = ExtractProbe()
    let counts = try await zipExtractCapture {
        try await PackageZIP.extract(archiveURL, to: goodDestination, backend: .rust, fallback: { _, _ in
            unlockedProbe.record("called")
        })
    }
    #expect(unlockedProbe.count == 0)
    #expect(try Data(contentsOf: goodDestination.appendingPathComponent("a/b.txt")) == Data("deflated payload deflated payload".utf8))
    #expect(try Data(contentsOf: goodDestination.appendingPathComponent("stored.txt")) == Data("stored".utf8))
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(counts.rust == 1 && counts.fallback == 0, "\(counts)")
    #endif

    // Non-ASCII names delegate to the fallback without counting.
    let nonASCIIArchive = base.appendingPathComponent("nonascii.zip")
    try makeExtractZIP([ExtractZipEntry(name: "Castor.app/日本語.txt", data: Data("x".utf8))]).write(to: nonASCIIArchive)
    let delegateDestination = base.appendingPathComponent("delegate-out")
    try FileManager.default.createDirectory(at: delegateDestination, withIntermediateDirectories: false)
    let delegateProbe = ExtractProbe()
    let delegateCounts = try await zipExtractCapture {
        do {
            try await PackageZIP.extract(nonASCIIArchive, to: delegateDestination, backend: .rust, fallback: { _, folder in
                delegateProbe.record(destinationState(folder))
                throw ExtractFallbackInjected()
            })
        } catch is ExtractFallbackInjected {}
    }
    #expect(delegateProbe.observations == [""])
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(delegateCounts.rust == 0 && delegateCounts.fallback == 0, "\(delegateCounts)")
    #endif

    // Corrupt CRC cleans up and calls the fallback without counting.
    var corrupt = makeExtractZIP([ExtractZipEntry(name: "first.txt", data: Data("first".utf8)), ExtractZipEntry(name: "second.txt", data: Data("second".utf8))])
    let secondCentral = extractCentralOffsets(corrupt)[1]
    extractPutU32(&corrupt, secondCentral + 16, extractU32(corrupt, secondCentral + 16) ^ 1)
    let corruptArchive = base.appendingPathComponent("corrupt.zip")
    try corrupt.write(to: corruptArchive)
    let corruptDestination = base.appendingPathComponent("corrupt-out")
    try FileManager.default.createDirectory(at: corruptDestination, withIntermediateDirectories: false)
    let corruptProbe = ExtractProbe()
    let corruptCounts = try await zipExtractCapture {
        do {
            try await PackageZIP.extract(corruptArchive, to: corruptDestination, backend: .rust, fallback: { _, folder in
                corruptProbe.record(destinationState(folder))
                throw ExtractFallbackInjected()
            })
        } catch is ExtractFallbackInjected {}
    }
    #expect(corruptProbe.observations == [""])
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(corruptCounts.rust == 0 && corruptCounts.fallback == 0, "\(corruptCounts)")
    #endif

    // Unsafe destination throws ZIPError.invalid without calling the fallback.
    let unsafeDestination = base.appendingPathComponent("unsafe-out")
    try FileManager.default.createDirectory(at: unsafeDestination, withIntermediateDirectories: false)
    try Data("keep".utf8).write(to: unsafeDestination.appendingPathComponent("keep.txt"))
    let unsafeProbe = ExtractProbe()
    let unsafeCounts = try await zipExtractCapture {
        do {
            try await PackageZIP.extract(archiveURL, to: unsafeDestination, backend: .rust, fallback: { _, _ in
                unsafeProbe.record("called")
            })
            Issue.record("unsafe destination should throw")
        } catch PackageZIP.ZIPError.invalid {}
    }
    #expect(unsafeProbe.count == 0)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(unsafeCounts.rust == 0 && unsafeCounts.fallback == 0, "\(unsafeCounts)")
    #endif

    // A plain Swift backend call runs the fallback directly without counting.
    let swiftDestination = base.appendingPathComponent("swift-out")
    try FileManager.default.createDirectory(at: swiftDestination, withIntermediateDirectories: false)
    let swiftProbe = ExtractProbe()
    let swiftCounts = try await zipExtractCapture {
        try await PackageZIP.extract(archiveURL, to: swiftDestination, backend: .swift, fallback: { _, _ in
            swiftProbe.record("called")
        })
    }
    #expect(swiftProbe.count == 1)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(swiftCounts.rust == 0 && swiftCounts.fallback == 0, "\(swiftCounts)")
    #endif
}
#endif

#if DEBUG && CASTOR_RUST_CORE
@Test func zipExtractDebugHookFallsBackOnceAndCleansUp() async throws {
    defer { RustPhase5TestHooks.clear(.zipExtract) }
    let base = try freshExtractDirectory("hook")
    defer { removeWritableTree(base) }
    let archiveURL = base.appendingPathComponent("good.zip")
    try makeExtractZIP([ExtractZipEntry(name: "a.txt", data: Data("a".utf8))]).write(to: archiveURL)

    // Simulated Rust failure before any write: fallback is invoked and succeeds.
    let destination = base.appendingPathComponent("hook-out")
    try FileManager.default.createDirectory(at: destination, withIntermediateDirectories: false)
    RustPhase5TestHooks.failNext(.zipExtract)
    let probe = ExtractProbe()
    let counts = try await zipExtractCapture {
        try await PackageZIP.extract(archiveURL, to: destination, backend: .rust, fallback: { _, folder in
            probe.record(destinationState(folder))
            try Data("fallback result".utf8).write(to: folder.appendingPathComponent("fallback.txt"))
        })
    }
    #expect(probe.observations == [""])
    #expect(try Data(contentsOf: destination.appendingPathComponent("fallback.txt")) == Data("fallback result".utf8))
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(counts.rust == 0 && counts.fallback == 1, "\(counts)")
    #endif

    // If the fallback itself throws, that error propagates and nothing partial remains.
    let failingDestination = base.appendingPathComponent("hook-throw")
    try FileManager.default.createDirectory(at: failingDestination, withIntermediateDirectories: false)
    RustPhase5TestHooks.failNext(.zipExtract)
    let failingProbe = ExtractProbe()
    let failingCounts = try await zipExtractCapture {
        do {
            try await PackageZIP.extract(archiveURL, to: failingDestination, backend: .rust, fallback: { _, folder in
                failingProbe.record(destinationState(folder))
                throw ExtractFallbackInjected()
            })
            Issue.record("fallback error should propagate")
        } catch is ExtractFallbackInjected {}
    }
    #expect(failingProbe.observations == [""])
    #expect(destinationState(failingDestination) == "")
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(failingCounts.rust == 0 && failingCounts.fallback == 1, "\(failingCounts)")
    #endif

    // after: 1 lets the first call pass and fails the second.
    RustPhase5TestHooks.failNext(.zipExtract, after: 1)
    let firstDestination = base.appendingPathComponent("hook-first")
    try FileManager.default.createDirectory(at: firstDestination, withIntermediateDirectories: false)
    let firstCounts = try await zipExtractCapture {
        try await PackageZIP.extract(archiveURL, to: firstDestination, backend: .rust, fallback: { _, _ in
            Issue.record("fallback should not run on the first call")
        })
    }
    #expect(firstCounts.rust == 1 && firstCounts.fallback == 0, "\(firstCounts)")
    let secondDestination = base.appendingPathComponent("hook-second")
    try FileManager.default.createDirectory(at: secondDestination, withIntermediateDirectories: false)
    let secondCounts = try await zipExtractCapture {
        try await PackageZIP.extract(archiveURL, to: secondDestination, backend: .rust, fallback: { _, folder in
            try Data("second fallback".utf8).write(to: folder.appendingPathComponent("fallback.txt"))
        })
    }
    #expect(secondCounts.rust == 0 && secondCounts.fallback == 1, "\(secondCounts)")
    #expect(try Data(contentsOf: secondDestination.appendingPathComponent("fallback.txt")) == Data("second fallback".utf8))

    // A Swift backend call leaves the hook armed; cancellation throws CancellationError without fallback/count.
    RustPhase5TestHooks.failNext(.zipExtract)
    let swiftDestination = base.appendingPathComponent("hook-swift")
    try FileManager.default.createDirectory(at: swiftDestination, withIntermediateDirectories: false)
    _ = try await zipExtractCapture {
        try await PackageZIP.extract(archiveURL, to: swiftDestination, backend: .swift, fallback: { _, _ in })
    }
    let armedDestination = base.appendingPathComponent("hook-armed")
    try FileManager.default.createDirectory(at: armedDestination, withIntermediateDirectories: false)
    let armedCounts = try await zipExtractCapture {
        try await PackageZIP.extract(archiveURL, to: armedDestination, backend: .rust, fallback: { _, folder in
            try Data("armed fallback".utf8).write(to: folder.appendingPathComponent("fallback.txt"))
        })
    }
    #expect(armedCounts.rust == 0 && armedCounts.fallback == 1, "\(armedCounts)")

    let cancelledDestination = base.appendingPathComponent("hook-cancelled")
    try FileManager.default.createDirectory(at: cancelledDestination, withIntermediateDirectories: false)
    let cancelledProbe = ExtractProbe()
    let task = Task {
        withUnsafeCurrentTask { $0?.cancel() }
        let counts = try await zipExtractCapture {
            try await PackageZIP.extract(archiveURL, to: cancelledDestination, backend: .rust, fallback: { _, _ in
                cancelledProbe.record("called")
            })
        }
        return counts
    }
    do {
        _ = try await task.value
        Issue.record("cancelled extraction should throw")
    } catch is CancellationError {}
    #expect(cancelledProbe.count == 0)
    #expect(destinationState(cancelledDestination) == "")
}
#endif

#if os(macOS) && CASTOR_RUST_CORE
@Test func packageZIPExtractInstallsAMacAppPackageInAFreshRoot() async throws {
    let base = try freshExtractDirectory("install")
    defer { removeWritableTree(base) }
    let entries = [
        ExtractZipEntry(name: "Castor.app/Contents/MacOS/Castor", data: Data("#!/bin/sh\n".utf8), mode: 0o100755, method: 8),
        ExtractZipEntry(name: "Castor.app/Contents/Info.plist", data: Data("<plist/>".utf8), mode: 0o100644),
        ExtractZipEntry(name: "LICENSE", data: Data("license".utf8), mode: 0o100644),
    ]
    let zip = makeExtractZIP(entries)
    let version = "v1.2.0", platform = "macos_arm64"
    let asset = "Castor-\(version)-\(platform).zip"
    let archive = base.appendingPathComponent(asset)
    try zip.write(to: archive)
    let releaseObject: [String: Any] = [
        "tag_name": version, "draft": false, "prerelease": false,
        "assets": [["name": asset, "browser_download_url": "https://github.com/Methurcoder/Castor/releases/download/\(version)/\(asset)", "size": zip.count]],
    ]
    let release = try JSONDecoder().decode(DesktopRelease.self, from: JSONSerialization.data(withJSONObject: releaseObject))
    let manifest = try JSONDecoder().decode(DesktopDownloadManifest.self, from: JSONSerialization.data(withJSONObject: [
        "schema": 1, "version": version,
        "platforms": [platform: ["asset": asset, "sha256": PackageIntegrity.sha256(zip), "bytes": zip.count]],
    ]))
    let root = base.appendingPathComponent("Versions")
    let installed = try await DesktopInstaller.install(
        root: root, release: release, manifest: manifest, platform: platform,
        extract: { archive, destination in
            try await PackageZIP.extract(archive, to: destination, backend: .rust, fallback: { archive, destination in
                guard try runDitto(archive, destination) == 0 else { throw ExtractFallbackInjected() }
            })
        },
        stamp: { _ in },
        download: { _, destination in try zip.write(to: destination) }
    )
    let folder = root.appendingPathComponent(installed.folder)
    #expect(try Data(contentsOf: folder.appendingPathComponent("Castor.app/Contents/MacOS/Castor")) == Data("#!/bin/sh\n".utf8))
    #expect(FileManager.default.isExecutableFile(atPath: folder.appendingPathComponent("Castor.app/Contents/MacOS/Castor").path))
    #expect(try Data(contentsOf: folder.appendingPathComponent("LICENSE")) == Data("license".utf8))
    #expect(FileManager.default.fileExists(atPath: folder.appendingPathComponent("CastorInstall.json").path))
}
#endif
