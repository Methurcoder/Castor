#if CASTOR_RUST_CORE
import CoreGraphics
import Foundation
import Testing
import ArilsCore
@testable import ArilsPlayer

// Canonical bit dump of every stored value, in the same order as the
// format-swift reference tool. NaN bit patterns are folded to one canonical
// NaN so "both NaN" compares equal; every other bit (including -0 vs +0) is
// compared exactly.

struct ArchiveBitsDump {
    var data = Data()

    mutating func u32(_ value: UInt32) {
        withUnsafeBytes(of: value.littleEndian) { data.append(contentsOf: $0) }
    }
    mutating func u64(_ value: UInt64) {
        withUnsafeBytes(of: value.littleEndian) { data.append(contentsOf: $0) }
    }
    mutating func u32(_ value: Int) { u32(UInt32(truncatingIfNeeded: value)) }
    mutating func i64(_ value: Int) {
        withUnsafeBytes(of: Int64(value).littleEndian) { data.append(contentsOf: $0) }
    }
    static func canonical(_ value: Float) -> UInt32 {
        value.isNaN ? 0x7fc0_0000 : value.bitPattern
    }
    static func canonical(_ value: Double) -> UInt64 {
        value.isNaN ? 0x7ff8_0000_0000_0000 : value.bitPattern
    }
    mutating func f(_ value: Float) { u32(Self.canonical(value)) }
    mutating func g(_ value: Double) { u64(Self.canonical(value)) }
    mutating func s(_ value: String) {
        u32(value.utf8.count)
        data.append(contentsOf: Array(value.utf8))
    }
    mutating func b(_ value: Data) {
        u32(value.count)
        data.append(contentsOf: value)
    }
    mutating func rect(_ r: CGRect) {
        // Use size.width/height: rect.width/height standardizes negative sizes.
        g(Double(r.origin.x))
        g(Double(r.origin.y))
        g(Double(r.size.width))
        g(Double(r.size.height))
    }

    mutating func rig(_ r: AvatarRig) {
        i64(r.formatVersion)
        i64(r.imageWidth)
        i64(r.imageHeight)
        u32(r.parts.count)
        for part in r.parts {
            s(part.id)
            s(part.kind.rawValue)
            u32(part.parentID == nil ? 0 : 1)
            s(part.parentID ?? "")
            rect(part.rect)
            f(part.pivot.x)
            f(part.pivot.y)
            i64(part.zOrder)
            f(part.opacity)
            let mesh = part.mesh
            u32(mesh.vertices.count)
            for vertex in mesh.vertices { f(vertex.x); f(vertex.y) }
            u32(mesh.depths.count)
            for depth in mesh.depths { f(depth) }
            u32(mesh.uvs.count)
            for uv in mesh.uvs { f(uv.x); f(uv.y) }
            u32(mesh.indices.count)
            for index in mesh.indices { u32(UInt32(index)) }
            i64(mesh.columns)
            i64(mesh.rows)
            u32(part.deformations.count)
            for op in part.deformations {
                switch op {
                case let .translate(parameter, gainX, gainY):
                    s("translate"); s(parameter.rawValue); f(gainX); f(gainY)
                case let .rotate(parameter, pivot, degrees):
                    s("rotate"); s(parameter.rawValue); f(pivot.x); f(pivot.y); f(degrees)
                case let .rotate3D(parameter, axis, pivot, degrees):
                    s("rotate3D"); s(parameter.rawValue); s(axis.rawValue)
                    f(pivot.x); f(pivot.y); f(pivot.z); f(degrees)
                case let .scale(parameter, pivot, gainX, gainY):
                    s("scale"); s(parameter.rawValue); f(pivot.x); f(pivot.y); f(gainX); f(gainY)
                case let .perspectiveShift(parameterX, parameterY, strength):
                    s("perspectiveShift"); s(parameterX.rawValue); s(parameterY.rawValue); f(strength)
                case let .regionSway(parameter, region, axis, profile, gain):
                    s("regionSway"); s(parameter.rawValue); rect(region)
                    s(axis.rawValue); s(profile.rawValue); f(gain)
                case let .warpKeyform(parameterX, parameterY, keys):
                    s("warpKeyform"); s(parameterX.rawValue); s(parameterY.rawValue)
                    u32(keys.count)
                    for key in keys {
                        f(key.parameterXValue); f(key.parameterYValue)
                        u32(key.vertexOffsets.count)
                        for offset in key.vertexOffsets { f(offset.x); f(offset.y) }
                    }
                case let .clothPinch(pinch):
                    s("clothPinch")
                    for id in [pinch.heldX, pinch.heldY, pinch.pull, pinch.leanX, pinch.leanY] {
                        s(id.rawValue)
                    }
                    f(pinch.radius)
                    f(pinch.gather.x); f(pinch.gather.y)
                    f(pinch.reach.x); f(pinch.reach.y)
                    u32(pinch.freedom.count)
                    for value in pinch.freedom { f(value) }
                }
            }
        }
        u32(r.parameters.count)
        for parameter in r.parameters {
            s(parameter.id.rawValue)
            f(parameter.minimum); f(parameter.maximum); f(parameter.defaultValue)
        }
        u32(r.physics.channels.count)
        for channel in r.physics.channels {
            s(channel.output.rawValue)
            f(channel.frequency); f(channel.dampingRatio); f(channel.headDrive); f(channel.breeze)
        }
        let limits = r.validatedPoseLimits
        f(limits.minimumYawDegrees); f(limits.maximumYawDegrees)
        f(limits.minimumPitchDegrees); f(limits.maximumPitchDegrees)
    }

    mutating func archive(_ archive: AvatarArchive) {
        rig(archive.rig)
        u32(archive.texturePNGs.count)
        let keys = archive.texturePNGs.keys.sorted {
            Array($0.utf8).lexicographicallyPrecedes(Array($1.utf8))
        }
        for key in keys {
            s(key)
            b(archive.texturePNGs[key] ?? Data())
        }
    }

    mutating func quality(_ quality: QualityAvatarArchive) {
        i64(quality.formatVersion)
        archive(quality.front)
        archive(quality.side)
        s(quality.sideDirection.rawValue)
        f(quality.registration.frontNeck.x); f(quality.registration.frontNeck.y)
        f(quality.registration.sideNeck.x); f(quality.registration.sideNeck.y)
        f(quality.registration.sideScale)
        f(quality.assessment.sameCharacterConfidence)
        f(quality.assessment.faceReadabilityConfidence)
        u32(quality.assessment.warnings.count)
        for warning in quality.assessment.warnings {
            switch warning {
            case let .expressionNotReliable(confidence):
                s("expressionNotReliable"); f(confidence)
            case let .possibleDifferentCharacter(fileName, probability):
                s("possibleDifferentCharacter"); s(fileName); f(probability)
            }
        }
        s(quality.preferredPresentationMode.rawValue)
    }
}

let archiveReadFixtureNames: [String] = [
    "small-std.arils",
    "small-quality.arils",
    "small-std-no-parent.arils",
    "small-std-no-depths.arils",
    "small-std-no-physics.arils",
    "small-std-no-limits.arils",
    "small-std-legacy-all.arils",
    "small-std-neck-foreground.arils",
    "small-std-limits-special.arils",
    "small-std-negative-rect.arils",
    "small-std-extra-unknown.arils",
    "small-quality-no-preferred.arils",
    "small-quality-expression-confidence.arils",
    "small-quality-legacy-all.arils",
    "small-quality-both-confidences.arils",
    "small-quality-weird.arils",
]

func archiveReadFixtureData(_ name: String) throws -> Data {
    let url = URL(fileURLWithPath: #filePath)
        .deletingLastPathComponent()
        .appendingPathComponent("Fixtures")
        .appendingPathComponent(name)
    return try Data(contentsOf: url)
}

func archiveReadCanonicalDump(_ contents: AvatarArchiveContents) -> Data {
    var dump = ArchiveBitsDump()
    switch contents {
    case let .standard(archive):
        dump.u32(UInt32(0))
        dump.archive(archive)
    case let .quality(quality):
        dump.u32(UInt32(1))
        dump.quality(quality)
    }
    return dump.data
}

/// The existing Swift two-step reader (Quality first, then single), always
/// with the Swift backend so it never touches Rust or the activity counters.
func swiftArchiveRead(_ data: Data) -> AvatarArchiveContents? {
    if let quality = try? QualityAvatarArchive(data: data, backend: .swift) {
        return .quality(quality)
    }
    if let archive = try? AvatarArchive(data: data, backend: .swift) {
        return .standard(archive)
    }
    return nil
}

private func assertRustMatchesSwift(_ data: Data, fixture: String) {
    let swift = swiftArchiveRead(data)
    let rust = RustArchiveReader.read(data: data, accepting: .any)
    guard let swift else {
        Issue.record("\(fixture): Swift decoded nothing")
        #expect(rust == nil)
        return
    }
    guard let rust else {
        Issue.record("\(fixture): Rust rejected an archive Swift accepts")
        return
    }
    let swiftDump = archiveReadCanonicalDump(swift)
    let rustDump = archiveReadCanonicalDump(rust)
    #expect(rustDump == swiftDump, "\(fixture): Rust and Swift values differ")
    if case let .standard(archive) = rust {
        for (name, texture) in archive.texturePNGs {
            #expect(texture.startIndex == 0, "\(fixture): texture \(name) index is not 0")
        }
    }
    if case let .quality(quality) = rust {
        for (name, texture) in quality.front.texturePNGs {
            #expect(texture.startIndex == 0, "\(fixture): front texture \(name) index is not 0")
        }
        for (name, texture) in quality.side.texturePNGs {
            #expect(texture.startIndex == 0, "\(fixture): side texture \(name) index is not 0")
        }
    }
}

// ------------------------------------------------------------- parity ---

@Test func rustArchiveReadMatchesSwiftBitForBitOnAllFixtures() throws {
    for name in archiveReadFixtureNames {
        let data = try archiveReadFixtureData(name)
        let rust = RustArchiveReader.read(data: data, accepting: .any)
        guard let rust else {
            Issue.record("\(name): Rust rejected fixture")
            continue
        }
        if name.contains("quality") {
            guard case .quality = rust else {
                Issue.record("\(name): expected Quality")
                continue
            }
        } else {
            guard case .standard = rust else {
                Issue.record("\(name): expected single archive")
                continue
            }
        }
        assertRustMatchesSwift(data, fixture: name)
    }
}

@Test func rustArchiveReadRetainsNeckForegroundAndLegacyDefaults() throws {
    let neck = RustArchiveReader.read(
        data: try archiveReadFixtureData("small-std-neck-foreground.arils"),
        accepting: .standard)
    guard case let .standard(neckArchive)? = neck else {
        Issue.record("neckForeground fixture did not read")
        return
    }
    let part = try #require(neckArchive.rig.parts.first { $0.id == "neckForeground" })
    #expect(part.kind == .accessory)
    #expect(neckArchive.texturePNGs["neckForeground"] == Data([9, 8, 7, 6, 5]))
    let repaired = neckArchive.repairedRig()
    #expect(!repaired.rig.parts.contains { $0.id == "neckForeground" })
    #expect(repaired.droppedPartIDs == ["neckForeground"])

    let legacy = RustArchiveReader.read(
        data: try archiveReadFixtureData("small-std-legacy-all.arils"), accepting: .standard)
    guard case let .standard(legacyArchive)? = legacy else {
        Issue.record("legacy std fixture did not read")
        return
    }
    for part in legacyArchive.rig.parts {
        #expect(part.parentID == nil)
        #expect(part.mesh.depths == Array(repeating: 0, count: part.mesh.vertices.count))
    }
    #expect(legacyArchive.rig.physics.channels.isEmpty)
    #expect(legacyArchive.rig.validatedPoseLimits == .legacyDefault)

    let legacyQuality = RustArchiveReader.read(
        data: try archiveReadFixtureData("small-quality-legacy-all.arils"), accepting: .quality)
    guard case let .quality(quality)? = legacyQuality else {
        Issue.record("legacy quality fixture did not read")
        return
    }
    #expect(quality.preferredPresentationMode == .twoD)
    #expect(quality.assessment.faceReadabilityConfidence == 0.6)

    let both = RustArchiveReader.read(
        data: try archiveReadFixtureData("small-quality-both-confidences.arils"), accepting: .quality)
    guard case let .quality(bothQuality)? = both else {
        Issue.record("both-confidences fixture did not read")
        return
    }
    #expect(bothQuality.assessment.faceReadabilityConfidence == 0.6)
}

@Test func rustArchiveReadMatchesSwiftOnNaNAndSignedZeroValues() throws {
    for name in ["small-std-limits-special.arils", "small-std-negative-rect.arils",
                 "small-quality-weird.arils"] {
        let data = try archiveReadFixtureData(name)
        assertRustMatchesSwift(data, fixture: name)
    }
    let negative = RustArchiveReader.read(
        data: try archiveReadFixtureData("small-std-negative-rect.arils"), accepting: .standard)
    guard case let .standard(archive)? = negative else {
        Issue.record("negative rect fixture did not read")
        return
    }
    #expect(archive.rig.formatVersion == 99)
    #expect(archive.rig.imageWidth == -5)
    let part = try #require(archive.rig.parts.first)
    #expect(part.rect.size.width == -30)
    #expect(part.rect.size.height == -40)
    #expect(part.opacity.isNaN)

    let limits = RustArchiveReader.read(
        data: try archiveReadFixtureData("small-std-limits-special.arils"), accepting: .standard)
    guard case let .standard(limitsArchive)? = limits else {
        Issue.record("limits fixture did not read")
        return
    }
    let l = limitsArchive.rig.validatedPoseLimits
    #expect(l.minimumYawDegrees.bitPattern == (-Float(0)).bitPattern)
    #expect(l.maximumYawDegrees.bitPattern == Float(0).bitPattern)
    #expect(l.minimumPitchDegrees.bitPattern == Float(0).bitPattern)
    // maximumPitchDegrees was -5 in the file, which Swift clamps to 0.
    #expect(l.maximumPitchDegrees == 0)

    // NaN equals NaN in the canonical dump; -0 and +0 stay distinct.
    var minusZero = ArchiveBitsDump()
    minusZero.f(-0.0)
    var plusZero = ArchiveBitsDump()
    plusZero.f(0.0)
    #expect(minusZero.data != plusZero.data)
    var nanA = ArchiveBitsDump()
    nanA.f(Float(bitPattern: 0x7fc0_0001))
    var nanB = ArchiveBitsDump()
    nanB.f(Float(bitPattern: 0x7fff_ffff))
    #expect(nanA.data == nanB.data)
}

// ----------------------------------------------------------- mutation ---

private struct MutationLCG {
    var state: UInt64
    mutating func next(_ bound: Int) -> Int {
        state = state &* 6_364_136_223_846_793_005 &+ 1_442_695_040_888_963_407
        return Int((state >> 33) % UInt64(bound))
    }
}

private func mutatedArchive(_ base: Data, _ rng: inout MutationLCG) -> Data {
    let markers: [UInt8] = [0x22, 0x23, 0x10, 0x11, 0x13, 0x09, 0x08, 0x50, 0x5f,
                            0x62, 0x40, 0xa0, 0xa2, 0xd0, 0xd1]
    var bytes = [UInt8](base)
    let changes = 1 + rng.next(3)
    for _ in 0..<changes {
        let index = rng.next(bytes.count)
        switch rng.next(4) {
        case 0:
            bytes[index] = UInt8(rng.next(256))
        case 1:
            bytes[index] ^= UInt8(1 << rng.next(8))
        case 2:
            bytes[index] = bytes[rng.next(bytes.count)]
        default:
            bytes[index] = markers[rng.next(markers.count)]
        }
    }
    return Data(bytes)
}

@Test func rustArchiveReadMutationParityMatchesSwiftOnSmallSamples() throws {
    let samples: [(String, UInt64)] = [
        ("small-std.arils", 0x51A7_2026_0001),
        ("small-quality.arils", 0x51A7_2026_0002),
    ]
    for (name, seed) in samples {
        let base = try archiveReadFixtureData(name)
        var rng = MutationLCG(state: seed)
        var same = 0
        var bothRefuse = 0
        var rustStricter = 0
        var rustLooser = 0
        var different = 0
        var notes: [String] = []
        for iteration in 0..<2000 {
            let mutated = mutatedArchive(base, &rng)
            let swift = swiftArchiveRead(mutated)
            let rust = RustArchiveReader.read(data: mutated, accepting: .any)
            switch (swift, rust) {
            case let (swift?, rust?):
                if archiveReadCanonicalDump(swift) == archiveReadCanonicalDump(rust) {
                    same += 1
                } else {
                    different += 1
                    if notes.count < 3 {
                        notes.append("DIFFERENT iteration \(iteration) bytes \(mutated.count)")
                    }
                }
            case (nil, nil):
                bothRefuse += 1
            case (_?, nil):
                rustStricter += 1
            case (nil, _?):
                rustLooser += 1
                if notes.count < 3 {
                    notes.append("RUST_LOOSER iteration \(iteration) bytes \(mutated.count)")
                }
            }
        }
        #expect(rustLooser == 0, "\(name): Rust accepted files Swift rejects: \(notes)")
        #expect(different == 0, "\(name): Rust values differ from Swift: \(notes)")
        #expect(same + bothRefuse + rustStricter + rustLooser + different == 2000)
    }
}

// ------------------------------------------------- blob validation ---

@Test func rustArchiveReadHandlesDataSliceWithNonZeroStartIndex() throws {
    let data = try archiveReadFixtureData("small-std.arils")
    let padded = Data([0xAA, 0xBB, 0xCC]) + data
    let slice = padded.dropFirst(3)
    #expect(slice.startIndex == 3)
    guard let rust = RustArchiveReader.read(data: slice, accepting: .any) else {
        Issue.record("Rust rejected a Data slice")
        return
    }
    let swift = swiftArchiveRead(slice)
    #expect(swift != nil)
    if let swift {
        #expect(archiveReadCanonicalDump(rust) == archiveReadCanonicalDump(swift))
    }
    guard case let .standard(archive) = rust else {
        Issue.record("expected standard archive")
        return
    }
    #expect(archive.texturePNGs["head"] == Data([5]))
    #expect(archive.texturePNGs["体"] == Data([1, 2, 3, 4]))
    #expect(archive.texturePNGs.values.allSatisfy { $0.startIndex == 0 })
}

@Test func rustArchiveReadDecodeRejectsUnknownVersionAndOutOfRangeIndex() throws {
    let data = try archiveReadFixtureData("small-std.arils")
    let blob = try #require(RustArchiveReader.rawBlob(data: data))
    #expect(RustArchiveReader.decode(blob: blob, input: data, accepting: .any) != nil)
    #expect(RustArchiveReader.decode(blob: blob, input: data, accepting: .standard) != nil)
    #expect(RustArchiveReader.decode(blob: blob, input: data, accepting: .quality) == nil)

    var unknownVersion = blob
    unknownVersion[4] = 99
    #expect(RustArchiveReader.decode(blob: unknownVersion, input: data, accepting: .any) == nil)

    var unknownKind = blob
    unknownKind[8] = 7
    #expect(RustArchiveReader.decode(blob: unknownKind, input: data, accepting: .any) == nil)

    #expect(RustArchiveReader.decode(blob: Data(blob.prefix(blob.count - 1)),
                                     input: data, accepting: .any) == nil)
    #expect(RustArchiveReader.decode(blob: blob + Data([0]),
                                     input: data, accepting: .any) == nil)
    #expect(RustArchiveReader.decode(blob: blob, input: data + Data([0]),
                                     accepting: .any) == nil)
    #expect(RustArchiveReader.decode(blob: Data(), input: data, accepting: .any) == nil)

    // Body part indices are [0, 2, 1, 1, 2, 3] as little-endian u32 values.
    let indicesPattern = Data([0, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0])
    let range = try #require(blob.range(of: indicesPattern))
    var badIndex = blob
    badIndex.replaceSubrange(range.lowerBound..<(range.lowerBound + 4), with: [99, 0, 0, 0])
    #expect(RustArchiveReader.decode(blob: badIndex, input: data, accepting: .any) == nil)
}

@Test func rustArchiveReadPreservesLeadingBOMInStrings() throws {
    // A string beginning with U+FEFF must keep that character after the Rust
    // blob round trip, exactly as Swift's PropertyListDecoder does.
    var archive = try AvatarArchive(data: try archiveReadFixtureData("small-std.arils"), backend: .swift)
    let originalID = archive.rig.parts[0].id
    let bomID = "\u{FEFF}" + originalID
    archive.rig.parts[0].id = bomID
    let data = try archive.data()
    let swift = try AvatarArchive(data: data, backend: .swift)
    let rust = try AvatarArchive(data: data, backend: .rust)
    #expect(swift.rig.parts[0].id == bomID)
    #expect(rust.rig.parts[0].id == bomID)
    #expect(archiveReadCanonicalDump(.standard(swift)) == archiveReadCanonicalDump(.standard(rust)))
}
#endif
