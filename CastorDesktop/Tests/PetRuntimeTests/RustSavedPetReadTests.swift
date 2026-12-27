#if CASTOR_RUST_CORE
import ArilsCore
import CastorCore
import Foundation
import Testing
@testable import PetRuntime

// ------------------------------------------------------------- helpers ---

private func savedPetFixtureURL(_ name: String) -> URL {
    URL(fileURLWithPath: #filePath)
        .deletingLastPathComponent()
        .appendingPathComponent("Fixtures")
        .appendingPathComponent(name)
}

private func savedPetFixture(_ name: String) throws -> Data {
    try Data(contentsOf: savedPetFixtureURL(name))
}

/// Mirrors Mac `SavedPetCharacter` (local so this target does not import the app).
private struct SwiftSavedPetCharacter: Decodable {
    var document: RigDocument?
    var imageData: Data?
    var arilsArchiveData: Data?
    var qualityArchiveData: Data?
    var evasionStyle: EvasionStyle?
}

/// Mirrors `PetSource.SavedPet`: ignores `evasionStyle`.
private struct SwiftSavedPetSource: Decodable {
    var arilsArchiveData: Data?
    var qualityArchiveData: Data?
    var document: RigDocument?
    var imageData: Data?
}

private func swiftStrictSavedPet(_ data: Data) -> SwiftSavedPetCharacter? {
    try? JSONDecoder().decode(SwiftSavedPetCharacter.self, from: data)
}

private func swiftLenientSavedPet(_ data: Data) -> SwiftSavedPetSource? {
    try? JSONDecoder().decode(SwiftSavedPetSource.self, from: data)
}

private func rustStrictSavedPet(_ data: Data) -> SavedPetPayload? {
    RustSavedPetReader.read(data: data, validatesEvasionStyle: true)
}

private func rustLenientSavedPet(_ data: Data) -> SavedPetPayload? {
    RustSavedPetReader.read(data: data, validatesEvasionStyle: false)
}

/// Canonical bit dump in the same order as the format-swift reference tool:
/// imageData, arilsArchiveData, qualityArchiveData, evasionStyle, document.
private struct SavedPetBitsDump {
    var data = Data()

    mutating func u32(_ value: Int) {
        withUnsafeBytes(of: UInt32(truncatingIfNeeded: value).littleEndian) {
            data.append(contentsOf: $0)
        }
    }
    mutating func i64(_ value: Int) {
        withUnsafeBytes(of: Int64(value).littleEndian) { data.append(contentsOf: $0) }
    }
    mutating func g(_ value: Double) {
        withUnsafeBytes(of: value.bitPattern.littleEndian) { data.append(contentsOf: $0) }
    }
    mutating func s(_ value: String) {
        u32(value.utf8.count)
        data.append(contentsOf: Array(value.utf8))
    }
    mutating func b(_ value: Data?) {
        u32(value == nil ? 0 : 1)
        let bytes = value ?? Data()
        u32(bytes.count)
        data.append(contentsOf: bytes)
    }
    mutating func evasion(_ style: EvasionStyle?) {
        u32(style == nil ? 0 : 1)
        s(style?.rawValue ?? "")
    }
    mutating func rect(_ rect: CGRect) {
        // Use size.width/height directly (rect.width standardizes negatives).
        g(Double(rect.origin.x))
        g(Double(rect.origin.y))
        g(Double(rect.size.width))
        g(Double(rect.size.height))
    }
    mutating func document(_ document: RigDocument?) {
        u32(document == nil ? 0 : 1)
        guard let document else { return }
        i64(document.version)
        u32(document.imageName == nil ? 0 : 1)
        s(document.imageName ?? "")
        g(Double(document.imageSize.width))
        g(Double(document.imageSize.height))
        u32(document.parts.count)
        for part in document.parts {
            s(part.id.uuidString)
            s(part.kind.rawValue)
            rect(part.normalizedRect)
            s(part.shape.rawValue)
            g(Double(part.anchorPoint.x))
            g(Double(part.anchorPoint.y))
            g(part.zIndex)
        }
    }
}

private func savedPetDump(
    document: RigDocument?,
    imageData: Data?,
    arilsArchiveData: Data?,
    qualityArchiveData: Data?,
    evasionStyle: EvasionStyle?
) -> Data {
    var dump = SavedPetBitsDump()
    dump.b(imageData)
    dump.b(arilsArchiveData)
    dump.b(qualityArchiveData)
    dump.evasion(evasionStyle)
    dump.document(document)
    return dump.data
}

private func savedPetDump(_ payload: SavedPetPayload) -> Data {
    savedPetDump(
        document: payload.document, imageData: payload.imageData,
        arilsArchiveData: payload.arilsArchiveData,
        qualityArchiveData: payload.qualityArchiveData,
        evasionStyle: payload.evasionStyle)
}

private func savedPetDump(_ payload: SwiftSavedPetCharacter) -> Data {
    savedPetDump(
        document: payload.document, imageData: payload.imageData,
        arilsArchiveData: payload.arilsArchiveData,
        qualityArchiveData: payload.qualityArchiveData,
        evasionStyle: payload.evasionStyle)
}

private func savedPetDump(_ payload: SwiftSavedPetSource) -> Data {
    savedPetDump(
        document: payload.document, imageData: payload.imageData,
        arilsArchiveData: payload.arilsArchiveData,
        qualityArchiveData: payload.qualityArchiveData,
        evasionStyle: nil)
}

private func savedPetActivity() -> (rust: Int, fallback: Int) {
    RustCoreActivity.threadCounts(.savedPetRead)
}

private struct SavedPetParityCounts {
    var same = 0
    var bothRefuse = 0
    var rustStricter = 0
    var rustLooser = 0
    var different = 0
    var total: Int { same + bothRefuse + rustStricter + rustLooser + different }
}

private func compareSavedPet(
    _ data: Data,
    strict: Bool,
    counts: inout SavedPetParityCounts,
    label: String,
    notes: inout [String]
) {
    let rust = RustSavedPetReader.read(data: data, validatesEvasionStyle: strict)
    let swiftDump: Data?
    if strict {
        swiftDump = swiftStrictSavedPet(data).map(savedPetDump)
    } else {
        swiftDump = swiftLenientSavedPet(data).map(savedPetDump)
    }
    switch (swiftDump, rust) {
    case let (swiftDump?, rust?):
        if swiftDump == savedPetDump(rust) {
            counts.same += 1
        } else {
            counts.different += 1
            if notes.count < 4 { notes.append("DIFFERENT \(label)") }
        }
    case (nil, nil):
        counts.bothRefuse += 1
    case (_?, nil):
        counts.rustStricter += 1
    case (nil, _?):
        counts.rustLooser += 1
        if notes.count < 4 { notes.append("RUST_LOOSER \(label)") }
    }
}

// ----------------------------------------------------------- fixtures ---

@Test func rustSavedPetReadMatchesSwiftOnCommittedFixtures() throws {
    let stdArchive = try savedPetFixture("small-std.arils")
    let qualityArchive = try savedPetFixture("small-quality.arils")
    for name in ["small-mac.json", "small-win.json"] {
        let data = try savedPetFixture(name)
        let swift = try JSONDecoder().decode(SwiftSavedPetCharacter.self, from: data)
        let rust = try #require(RustSavedPetReader.read(data: data, validatesEvasionStyle: true))
        #expect(savedPetDump(rust) == savedPetDump(swift), "\(name) strict")

        let swiftSource = try JSONDecoder().decode(SwiftSavedPetSource.self, from: data)
        let rustSource = try #require(
            RustSavedPetReader.read(data: data, validatesEvasionStyle: false))
        #expect(savedPetDump(rustSource) == savedPetDump(swiftSource), "\(name) lenient")
        for optional in [rust.imageData, rust.arilsArchiveData, rust.qualityArchiveData,
                         rustSource.imageData, rustSource.arilsArchiveData,
                         rustSource.qualityArchiveData] {
            if let value = optional { #expect(value.startIndex == 0) }
        }
    }

    let mac = try #require(RustSavedPetReader.read(
        data: try savedPetFixture("small-mac.json"), validatesEvasionStyle: true))
    #expect(mac.evasionStyle?.rawValue == "calm")
    #expect(mac.imageData == Data([9, 8, 7, 255, 254]))
    #expect(mac.arilsArchiveData == stdArchive)
    #expect(mac.qualityArchiveData == nil)
    let doc = try #require(mac.document)
    #expect(doc.version == 1)
    #expect(doc.imageName == "絵/a.png")
    #expect(doc.imageSize.width == 40 && doc.imageSize.height == 50)
    #expect(doc.parts.count == 6)
    #expect(doc.parts.map(\.kind.rawValue) == [
        "body", "head", "hair", "leftEye", "rightEye", "mouth",
    ])
    #expect(doc.parts[0].id.uuidString == "F23FFF3C-746E-4B4B-9B31-1833CF9AFACE")
    #expect(doc.parts[5].zIndex == 35)

    let lenient = try #require(RustSavedPetReader.read(
        data: try savedPetFixture("small-mac.json"), validatesEvasionStyle: false))
    #expect(lenient.evasionStyle == nil)
    #expect(lenient.document?.parts == doc.parts)
    #expect(lenient.arilsArchiveData == stdArchive)

    let win = try #require(RustSavedPetReader.read(
        data: try savedPetFixture("small-win.json"), validatesEvasionStyle: true))
    #expect(win.evasionStyle == nil)
    #expect(win.imageData == Data([9, 8]))
    #expect(win.arilsArchiveData == nil)
    #expect(win.qualityArchiveData == qualityArchive)
    #expect(win.document?.parts.count == 6)

    // Data slices with a non-zero start index work: FFI length is raw.count.
    let padded = Data([0xAA, 0xBB, 0xCC]) + (try savedPetFixture("small-mac.json"))
    let slice = padded.dropFirst(3)
    #expect(slice.startIndex == 3)
    let sliced = try #require(RustSavedPetReader.read(data: slice, validatesEvasionStyle: true))
    #expect(savedPetDump(sliced) == savedPetDump(mac))
}

@Test func rustSavedPetReadMatchesSwiftOnJsonOddInputs() throws {
    let namesData = try savedPetFixture("json-odd.names")
    let names = String(decoding: namesData, as: UTF8.self).split(separator: "\n").map(String.init)
    let bytes = [UInt8](try savedPetFixture("json-odd.bin"))
    var items: [(String, Data)] = []
    var at = 0
    for name in names {
        let n = Int(bytes[at]) | (Int(bytes[at + 1]) << 8)
            | (Int(bytes[at + 2]) << 16) | (Int(bytes[at + 3]) << 24)
        at += 4
        items.append((name, Data(bytes[at..<(at + n)])))
        at += n
    }
    #expect(at == bytes.count)
    #expect(items.count == 43)

    for strict in [true, false] {
        var counts = SavedPetParityCounts()
        var notes: [String] = []
        for (name, data) in items {
            compareSavedPet(
                data, strict: strict, counts: &counts, label: name, notes: &notes)
        }
        #expect(counts.rustLooser == 0, "strict=\(strict): \(notes)")
        #expect(counts.different == 0, "strict=\(strict): \(notes)")
        #expect(counts.total == 43)
        print("rust saved-pet json-odd strict=\(strict): same=\(counts.same) both=\(counts.bothRefuse) stricter=\(counts.rustStricter) looser=\(counts.rustLooser) different=\(counts.different)")
    }
}

// ---------------------------------------------- base64 and duplicates ---

@Test func rustSavedPetReadMatchesSwiftOnBase64AndDuplicateKeys() {
    let validBase64 = [
        "", "CQgH//4=", "AA==", "AAA=", "AAAA", "CR==", "AB==", "//++",
        "CQgH\\/\\/4=", "\\u0041AAA", "\\/\\/++",
    ]
    for text in validBase64 {
        let data = Data("{\"imageData\":\"\(text)\"}".utf8)
        let swift = swiftStrictSavedPet(data)
        let rust = rustStrictSavedPet(data)
        #expect(swift != nil && rust != nil, "\(text)")
        if let swift, let rust {
            #expect(savedPetDump(swift) == savedPetDump(rust), "\(text)")
        }
    }
    #expect(rustStrictSavedPet(Data("{\"imageData\":\"CR==\"}".utf8))?.imageData == Data([0x09]))
    #expect(rustStrictSavedPet(Data("{\"imageData\":\"\"}".utf8))?.imageData == Data())
    #expect(rustStrictSavedPet(Data("{\"imageData\":null}".utf8))?.imageData == nil)

    // Documented invalid base64: both Swift and Rust reject.
    let invalidBase64 = [
        "CQgH//4", "CQ", "AA", "AAA", "A", "_-__", "-AAA", "_AAA",
        "CQgH//4=\\n", "CQgH\\n//4=", "CQgH\\r\\n//4=", "CQgH\\t//4=",
        "CQ gH//4=", "QUJD\u{00e9}", ".AAA", "AA%3D",
    ]
    for text in invalidBase64 {
        let data = Data("{\"imageData\":\"\(text)\"}".utf8)
        #expect(swiftStrictSavedPet(data) == nil, "swift \(text)")
        #expect(rustStrictSavedPet(data) == nil, "rust \(text)")
    }
    // Padding forms Swift tolerates but Rust deliberately rejects (stricter).
    for text in ["AA=A", "A=AA", "AAAA=", "AAAA==", "====", "A===", "=", "AA=", "AAAAA", "CQ="] {
        let data = Data("{\"imageData\":\"\(text)\"}".utf8)
        #expect(rustStrictSavedPet(data) == nil, "rust \(text)")
        let swift = swiftStrictSavedPet(data)
        let rust = rustStrictSavedPet(data)
        #expect(rust == nil)
        if swift != nil { continue } // Swift tolerates -> Rust stricter is allowed.
    }
    for raw in ["{\"imageData\":5}", "{\"imageData\":true}", "{\"imageData\":[]}", "{\"imageData\":{}}"] {
        let data = Data(raw.utf8)
        #expect(rustStrictSavedPet(data) == nil, "\(raw)")
        #expect(swiftStrictSavedPet(data) == nil, "\(raw)")
    }

    let part = """
        {"id":"F23FFF3C-746E-4B4B-9B31-1833CF9AFACE","kind":"body",\
        "normalizedRect":[[0.28,0.54],[0.44,0.4]],"shape":"ellipse",\
        "anchorPoint":[0.5,0.5],"zIndex":0}
        """
    let duplicateKeys: [(String, String)] = [
        ("imageData", "{\"imageData\":\"AQID\",\"imageData\":\"BAUG\"}"),
        ("imageData null first", "{\"imageData\":null,\"imageData\":\"AQID\"}"),
        ("imageData invalid first", "{\"imageData\":5,\"imageData\":\"AQID\"}"),
        ("arilsArchiveData", "{\"arilsArchiveData\":\"AQID\",\"arilsArchiveData\":null}"),
        ("qualityArchiveData", "{\"qualityArchiveData\":\"AQID\",\"qualityArchiveData\":\"AQID\"}"),
        ("document", "{\"document\":null,\"document\":{\"version\":1,\"imageSize\":[1,2],\"parts\":[]}}"),
        ("evasionStyle", "{\"evasionStyle\":\"calm\",\"evasionStyle\":\"robot\"}"),
        ("evasionStyle null", "{\"evasionStyle\":null,\"evasionStyle\":\"calm\"}"),
        ("document version", "{\"document\":{\"version\":1,\"version\":2,\"imageSize\":[1,2],\"parts\":[]}}"),
        ("document imageName", "{\"document\":{\"version\":1,\"imageName\":null,\"imageName\":\"a\",\"imageSize\":[1,2],\"parts\":[]}}"),
        ("document imageSize", "{\"document\":{\"version\":1,\"imageSize\":[1,2],\"imageSize\":[3,4],\"parts\":[]}}"),
        ("document parts", "{\"document\":{\"version\":1,\"imageSize\":[1,2],\"parts\":[],\"parts\":[]}}"),
        ("part id", "{\"document\":{\"version\":1,\"imageSize\":[1,2],\"parts\":[\(part.replacingOccurrences(of: "\"id\":", with: "\"id\":\"F23FFF3C-746E-4B4B-9B31-1833CF9AFACE\",\"id\":"))]}}"),
        ("part zIndex", "{\"document\":{\"version\":1,\"imageSize\":[1,2],\"parts\":[\(part.replacingOccurrences(of: "\"zIndex\":0", with: "\"zIndex\":0,\"zIndex\":1"))]}}"),
    ]
    for (name, raw) in duplicateKeys {
        let data = Data(raw.utf8)
        // Swift decodes the first matching key (or rejects an invalid first
        // value); Rust rejects every duplicate matched key (stricter, falls
        // back to Swift).
        #expect(rustStrictSavedPet(data) == nil, "rust duplicate \(name)")
    }

    // PetSource ignores a duplicated/invalid evasionStyle and still decodes
    // the other fields; Swift and Rust agree.
    let lenientJSON = Data("{\"evasionStyle\":\"alien\",\"evasionStyle\":5,\"imageData\":\"AQID\"}".utf8)
    let swiftLenient = swiftLenientSavedPet(lenientJSON)
    let rustLenient = rustLenientSavedPet(lenientJSON)
    #expect(swiftLenient != nil && rustLenient != nil)
    if let swiftLenient, let rustLenient {
        #expect(savedPetDump(swiftLenient) == savedPetDump(rustLenient))
        #expect(rustLenient.imageData == Data([1, 2, 3]))
    }
}

// ------------------------------------------------------------ document ---

@Test func rustSavedPetReadMatchesSwiftRigDocumentRules() throws {
    let weird = """
        {"document":{"version":99,"imageName":"","imageSize":[-0.0,-0.0],"parts":[\
        {"id":"f23fff3c-746e-4b4b-9b31-1833cf9aface","kind":"head","normalizedRect":[[-5,-6],[-7,-8]],"shape":"rectangle","anchorPoint":[-0.0,1],"zIndex":-0.0},\
        {"id":"F23FFF3C-746E-4B4B-9B31-1833CF9AFACE","kind":"hair","normalizedRect":[[0,0],[1,1]],"shape":"ellipse","anchorPoint":[0,1],"zIndex":35}]}}
        """
    let data = Data(weird.utf8)
    let swift = try #require(swiftStrictSavedPet(data))
    let rust = try #require(rustStrictSavedPet(data))
    #expect(savedPetDump(swift) == savedPetDump(rust))
    let doc = try #require(rust.document)
    #expect(doc.version == 99)
    #expect(doc.imageSize.width.bitPattern == (-0.0).bitPattern)
    #expect(doc.imageSize.height.bitPattern == (-0.0).bitPattern)
    #expect(doc.parts.count == 2)
    #expect(doc.parts[0].id.uuidString == "F23FFF3C-746E-4B4B-9B31-1833CF9AFACE")
    #expect(doc.parts[1].id.uuidString == doc.parts[0].id.uuidString)
    #expect(doc.parts[0].zIndex.bitPattern == (-0.0).bitPattern)
    #expect(doc.parts[0].anchorPoint.x.bitPattern == (-0.0).bitPattern)
    #expect(doc.parts[1].zIndex == 35)

    // Extra array elements are ignored by Swift's unkeyed containers and by
    // Rust's matching readers (same values, not merely same accept/reject).
    let extraArrays = """
        {"document":{"version":1,"imageName":null,"imageSize":[40,50,9],"parts":[
        {"id":"F23FFF3C-746E-4B4B-9B31-1833CF9AFACE","kind":"mouth","normalizedRect":[[0.25,0.5,9],[0.5,0.25],"ignored"],"shape":"ellipse","anchorPoint":[0.5,0.5,9],"zIndex":3}]}}
        """
    let extraData = Data(extraArrays.utf8)
    let extraSwift = try #require(swiftStrictSavedPet(extraData))
    let extraRust = try #require(rustStrictSavedPet(extraData))
    #expect(savedPetDump(extraSwift) == savedPetDump(extraRust))
    #expect(extraRust.document?.imageSize.width == 40)
    #expect(extraRust.document?.parts[0].anchorPoint.x == 0.5)

    // Swift-only numeric/array-leniency is allowed to be stricter in Rust.
    for (name, raw) in [
        ("version 1.0", #"{"document":{"version":1.0,"imageSize":[1,2],"parts":[]}}"#),
        ("version 1.5", #"{"document":{"version":1.5,"imageSize":[1,2],"parts":[]}}"#),
        ("uuid braces", #"{"document":{"version":1,"imageSize":[1,2],"parts":[{"id":"{F23FFF3C-746E-4B4B-9B31-1833CF9AFACE}","kind":"body","normalizedRect":[[0,0],[1,1]],"shape":"ellipse","anchorPoint":[0,0],"zIndex":0}]}}"#),
        ("unknown kind", #"{"document":{"version":1,"imageSize":[1,2],"parts":[{"id":"F23FFF3C-746E-4B4B-9B31-1833CF9AFACE","kind":"tail","normalizedRect":[[0,0],[1,1]],"shape":"ellipse","anchorPoint":[0,0],"zIndex":0}]}}"#),
        ("zIndex huge", #"{"document":{"version":1,"imageSize":[1,2],"parts":[{"id":"F23FFF3C-746E-4B4B-9B31-1833CF9AFACE","kind":"body","normalizedRect":[[0,0],[1,1]],"shape":"ellipse","anchorPoint":[0,0],"zIndex":1e999}]}}"#),
    ] {
        let data = Data(raw.utf8)
        // Swift may accept some of these (integer-valued float version,
        // duplicate etc.); Rust rejecting is allowed and falls back to Swift.
        #expect(rustStrictSavedPet(data) == nil, "\(name)")
        _ = swiftStrictSavedPet(data)
    }
}

// --------------------------------------------------------- float stress ---

@Test func rustSavedPetReadFloatRoundtripMatchesSwiftBitForBit() throws {
    struct RNG {
        var state: UInt64
        mutating func next() -> UInt64 {
            state = state &* 6_364_136_223_846_793_005 &+ 1_442_695_040_888_963_407
            return state
        }
    }
    var rng = RNG(state: 0x5A17_2026_F10A_7001)
    var literals: [String] = []
    let locale = Locale(identifier: "en_US_POSIX")
    while literals.count < 500 {
        let bits = rng.next()
        let value = Double(bitPattern: bits)
        guard value.isFinite else { continue }
        literals.append(String(value))
    }
    while literals.count < 1000 {
        let bits = rng.next()
        let value = Double(bitPattern: bits)
        guard value.isFinite else { continue }
        literals.append(String(format: "%.17e", locale: locale, value))
    }
    while literals.count < 2000 {
        var text = rng.next() % 2 == 0 ? "-" : ""
        let wholeDigits = 1 + Int(rng.next() % 18)
        for index in 0..<wholeDigits {
            let digit = index == 0 ? 1 + rng.next() % 9 : rng.next() % 10
            text += String(digit)
        }
        if rng.next() % 3 == 0 {
            text += "."
            for _ in 0..<(1 + Int(rng.next() % 20)) { text += String(rng.next() % 10) }
        }
        if rng.next() % 2 == 0 {
            let exponent = Int(rng.next() % 60) - 30
            text += "e\(exponent)"
        }
        if let value = Double(text), value.isFinite { literals.append(text) }
    }
    literals += [
        "-0.0", "-0", "0", "0.0", "0.1", "0.1234567890123456789",
        "2.2250738585072014e-308", "5e-324", "1.7976931348623157e308",
        "-1.7976931348623157e308", "9007199254740993", "0.28000000000000000000000001",
    ]
    let parts = literals.map { literal in
        "{\"id\":\"F23FFF3C-746E-4B4B-9B31-1833CF9AFACE\",\"kind\":\"body\",\"normalizedRect\":[[0,0],[1,1]],\"shape\":\"ellipse\",\"anchorPoint\":[0,0],\"zIndex\":\(literal)}"
    }
    let json = Data(("{\"document\":{\"version\":1,\"imageSize\":[1,2],\"parts\":[" + parts.joined(separator: ",") + "]}}").utf8)
    let swift = try #require(swiftStrictSavedPet(json))
    let rust = try #require(rustStrictSavedPet(json))
    #expect(savedPetDump(swift) == savedPetDump(rust))
    #expect(swift.document?.parts.count == literals.count)
    #expect(rust.document?.parts.count == literals.count)
    for (index, literal) in literals.enumerated() {
        let expected = Double(literal)?.bitPattern
        #expect(rust.document?.parts[index].zIndex.bitPattern == expected, "\(literal)")
    }
}

// --------------------------------------------------------- evasion mode ---

@Test func rustSavedPetReadEvasionStyleSemanticsMatchMacAndPetSource() throws {
    let values = ["\"cute\"", "\"calm\"", "\"cool\"", "\"proud\"", "\"robot\"",
                  "\"alien\"", "\"\"", "5", "true", "null"]
    for raw in values {
        let data = Data("{\"evasionStyle\":\(raw)}".utf8)
        let swiftStrict = swiftStrictSavedPet(data)
        let rustStrict = rustStrictSavedPet(data)
        switch (swiftStrict, rustStrict) {
        case let (swift?, rust?):
            #expect(savedPetDump(swift) == savedPetDump(rust), "\(raw)")
        case (nil, nil):
            break
        case (_?, nil):
            break // Rust stricter is allowed.
        case (nil, _?):
            Issue.record("RUST_LOOSER strict evasionStyle \(raw)")
        }

        // PetSource ignores evasionStyle: both always decode and agree.
        let swiftLenient = try #require(swiftLenientSavedPet(data), "swift lenient \(raw)")
        let rustLenient = try #require(rustLenientSavedPet(data), "rust lenient \(raw)")
        #expect(savedPetDump(swiftLenient) == savedPetDump(rustLenient), "\(raw)")
        #expect(rustLenient.evasionStyle == nil)
    }
    // Known values strictly accepted with matching raw value.
    for value in ["cute", "calm", "cool", "proud", "robot"] {
        let data = Data("{\"evasionStyle\":\"\(value)\"}".utf8)
        #expect(rustStrictSavedPet(data)?.evasionStyle?.rawValue == value)
        #expect(rustLenientSavedPet(data)?.evasionStyle == nil)
    }
    // Unknown/non-string values fail the whole strict decode.
    for raw in ["\"alien\"", "\"\"", "\"Calm\"", "5", "true", "[]", "{}"] {
        let data = Data("{\"evasionStyle\":\(raw)}".utf8)
        #expect(rustStrictSavedPet(data) == nil, "\(raw)")
        #expect(swiftStrictSavedPet(data) == nil, "\(raw)")
        #expect(rustLenientSavedPet(data) != nil, "\(raw)")
        #expect(swiftLenientSavedPet(data) != nil, "\(raw)")
    }
    // Duplicate evasionStyle is rejected strictly (Swift uses the first) but
    // ignored by PetSource.
    let duplicate = Data("{\"evasionStyle\":\"calm\",\"evasionStyle\":\"robot\"}".utf8)
    #expect(rustStrictSavedPet(duplicate) == nil)
    let swiftLenient = try #require(swiftLenientSavedPet(duplicate))
    let rustLenient = try #require(rustLenientSavedPet(duplicate))
    #expect(savedPetDump(swiftLenient) == savedPetDump(rustLenient))
}

// ------------------------------------------------------------ mutation ---

private struct SavedPetMutationRNG {
    var state: UInt64
    mutating func next(_ bound: Int) -> Int {
        state = state &* 6_364_136_223_846_793_005 &+ 1_442_695_040_888_963_407
        return Int((state >> 33) % UInt64(bound))
    }
}

private let savedPetMutationChars: [UInt8] = Array("{}[]\",:0123456789.-+eEntfalsru\\/ \n\t".utf8)
    + [0x00, 0x1F, 0x7F, 0x80, 0xC3, 0xFF] + Array("=ABCz_".utf8)
private let savedPetMutationTokens: [[UInt8]] = [
    Array("null".utf8), Array("1e999".utf8), Array("-0".utf8), Array("01".utf8),
    Array("1.0".utf8), Array("\\ud800".utf8), Array("\\u0000".utf8), Array("true".utf8),
    Array("{}".utf8), Array("[]".utf8), Array("\"$null\"".utf8), Array("1E2".utf8),
    Array("\\/".utf8), Array("\\u003d".utf8),
]

private func mutatedSavedPet(
    _ base: Data,
    _ rng: inout SavedPetMutationRNG
) -> Data {
    var bytes = [UInt8](base)
    let changes = 1 + rng.next(3)
    for _ in 0..<changes {
        let index = rng.next(bytes.count)
        switch rng.next(5) {
        case 0:
            bytes[index] = savedPetMutationChars[rng.next(savedPetMutationChars.count)]
        case 1:
            bytes[index] ^= UInt8(1 << rng.next(8))
        case 2:
            bytes.remove(at: index)
        case 3:
            bytes.insert(savedPetMutationChars[rng.next(savedPetMutationChars.count)], at: index)
        default:
            let token = savedPetMutationTokens[rng.next(savedPetMutationTokens.count)]
            let end = min(index + rng.next(6), bytes.count)
            bytes.replaceSubrange(index..<end, with: token)
        }
    }
    return Data(bytes)
}

@Test func rustSavedPetReadMutationParityMatchesSwiftOnBothSamples() throws {
    let requested = ProcessInfo.processInfo.environment["CASTOR_SAVED_PET_MUTATION_ITERATIONS"]
        .flatMap(Int.init) ?? 2000
    let count = max(1, requested)
    let seedSalt = ProcessInfo.processInfo.environment["CASTOR_SAVED_PET_MUTATION_SEED"]
        .flatMap(UInt64.init) ?? 0
    let samples: [(String, UInt64)] = [
        ("small-mac.json", 0x51A7_2026_1001),
        ("small-win.json", 0x51A7_2026_1002),
    ]
    for (name, seed) in samples {
        let base = try savedPetFixture(name)
        for strict in [true, false] {
            var rng = SavedPetMutationRNG(state: seed ^ seedSalt)
            var counts = SavedPetParityCounts()
            var notes: [String] = []
            for iteration in 0..<count {
                let mutated = mutatedSavedPet(base, &rng)
                compareSavedPet(
                    mutated, strict: strict, counts: &counts,
                    label: "\(name)#\(iteration)", notes: &notes)
            }
            #expect(counts.rustLooser == 0,
                    "\(name) strict=\(strict): Rust accepted Swift-rejected input: \(notes)")
            #expect(counts.different == 0,
                    "\(name) strict=\(strict): Rust values differ from Swift: \(notes)")
            #expect(counts.total == count)
            print("rust saved-pet mutation \(name) strict=\(strict) n=\(count): same=\(counts.same) both=\(counts.bothRefuse) stricter=\(counts.rustStricter) looser=\(counts.rustLooser) different=\(counts.different)")
        }
    }
}

// ------------------------------------------- PetSource / activity / FFI ---

enum RustSavedPetReadPetSourceCases {
    static func rustSavedPetReadPetSourceUsesRustOnceForJSONSamples() throws {
        for name in ["small-mac.json", "small-win.json"] {
            let data = try savedPetFixture(name)
            let swiftAsset = try PetSource.loadAsset(data: data, backend: .swift)
            RustCoreActivity.beginThreadCapture()
            let rustAsset = try PetSource.loadAsset(data: data, backend: .rust)
            #expect(try rustAsset.data() == (try swiftAsset.data()), "\(name)")
            #if DEBUG || CASTOR_RUST_COMPARE
            let counts = savedPetActivity()
            #expect(counts.rust == 1 && counts.fallback == 0, "\(name): \(counts)")
            #endif
        }
    }

    static func rustSavedPetReadPetSourceAutomaticFollowsDefault() throws {
        let usesRust = CoreBackend.automatic.runsRust(.savedPetRead)
        let data = try savedPetFixture("small-mac.json")
        RustCoreActivity.beginThreadCapture()
        let asset = try PetSource.loadAsset(data: data)
        #expect(try asset.data() == (try PetSource.loadAsset(data: data, backend: .swift).data()))
        #if DEBUG || CASTOR_RUST_COMPARE
        let counts = savedPetActivity()
        if usesRust {
            #expect(counts.rust == 1 && counts.fallback == 0, "\(counts)")
        } else {
            #expect(counts.rust == 0 && counts.fallback == 0, "\(counts)")
        }
        #endif
    }

    static func rustSavedPetReadPetSourceDoesNotSendNonJSONOrBplistToSavedPetReader() throws {
        // Binary archive goes only to archiveRead.
        let binary = try savedPetFixture("small-std.arils")
        RustCoreActivity.beginThreadCapture()
        _ = try PetSource.loadAsset(data: binary, backend: .rust)
        #if DEBUG || CASTOR_RUST_COMPARE
        #expect(savedPetActivity().rust == 0 && savedPetActivity().fallback == 0)
        #endif

        // XML plist stays on the Swift archive path.
        let plist = try PropertyListSerialization.propertyList(from: binary, options: [], format: nil)
        let xml = try PropertyListSerialization.data(fromPropertyList: plist, format: .xml, options: 0)
        #expect(!xml.starts(with: Data("bplist00".utf8)))
        RustCoreActivity.beginThreadCapture()
        let xmlAsset = try PetSource.loadAsset(data: xml, backend: .rust)
        guard case .standard = xmlAsset else {
            Issue.record("XML archive did not load as standard")
            return
        }
        #if DEBUG || CASTOR_RUST_COMPARE
        #expect(savedPetActivity().rust == 0 && savedPetActivity().fallback == 0)
        #endif

        // Plain garbage and a JSON array are not CastorPet JSON objects.
        for garbage in [Data([1, 2, 3]), Data(), Data("[]".utf8), Data("not json".utf8)] {
            RustCoreActivity.beginThreadCapture()
            #expect(throws: (any Error).self) {
                _ = try PetSource.loadAsset(data: garbage, backend: .rust)
            }
            #if DEBUG || CASTOR_RUST_COMPARE
            #expect(savedPetActivity().rust == 0 && savedPetActivity().fallback == 0)
            #endif
        }
    }

    static func rustSavedPetReadPetSourceIgnoresUnknownEvasionStyleAndCountsRust() throws {
        let macText = String(decoding: try savedPetFixture("small-mac.json"), as: UTF8.self)
        #expect(macText.contains("\"evasionStyle\" : \"calm\""))
        let alien = Data(macText.replacingOccurrences(
            of: "\"evasionStyle\" : \"calm\"", with: "\"evasionStyle\" : \"alien\"").utf8)
        let swiftAsset = try PetSource.loadAsset(data: alien, backend: .swift)
        RustCoreActivity.beginThreadCapture()
        let rustAsset = try PetSource.loadAsset(data: alien, backend: .rust)
        #expect(try rustAsset.data() == (try swiftAsset.data()))
        #if DEBUG || CASTOR_RUST_COMPARE
        let counts = savedPetActivity()
        #expect(counts.rust == 1 && counts.fallback == 0, "\(counts)")
        #endif

        // The common entry exposes the two semantics directly.
        let calm = Data("{\"evasionStyle\":\"robot\",\"imageData\":\"AQID\"}".utf8)
        RustCoreActivity.beginThreadCapture()
        let strict = SavedPetRead.decodeRust(calm, validatesEvasionStyle: true, backend: .rust)
        #expect(strict?.evasionStyle?.rawValue == "robot")
        #expect(strict?.imageData == Data([1, 2, 3]))
        #if DEBUG || CASTOR_RUST_COMPARE
        #expect(savedPetActivity().rust == 1 && savedPetActivity().fallback == 0)
        #endif
        RustCoreActivity.beginThreadCapture()
        #expect(SavedPetRead.decodeRust(Data("{\"evasionStyle\":\"alien\"}".utf8),
                                        validatesEvasionStyle: true, backend: .rust) == nil)
        #if DEBUG || CASTOR_RUST_COMPARE
        #expect(savedPetActivity().rust == 0 && savedPetActivity().fallback == 1)
        #endif
        RustCoreActivity.beginThreadCapture()
        let lenient = SavedPetRead.decodeRust(Data("{\"evasionStyle\":\"alien\"}".utf8),
                                              validatesEvasionStyle: false, backend: .rust)
        #expect(lenient != nil && lenient?.evasionStyle == nil)
        #if DEBUG || CASTOR_RUST_COMPARE
        #expect(savedPetActivity().rust == 1 && savedPetActivity().fallback == 0)
        #endif
    }

    static func rustSavedPetReadRejectsSwiftOnlyLaxButFallsBack() throws {
        // Integer-valued float `version` (1.0) is rejected by Rust (stricter)
        // while Swift accepts it; PetSource still succeeds via fallback.
        let macText = String(decoding: try savedPetFixture("small-mac.json"), as: UTF8.self)
        #expect(macText.contains("\"version\" : 1"))
        let strictFloatVersion = Data(macText.replacingOccurrences(
            of: "\"version\" : 1", with: "\"version\" : 1.0").utf8)
        let swiftAsset = try PetSource.loadAsset(data: strictFloatVersion, backend: .swift)
        RustCoreActivity.beginThreadCapture()
        let rustAsset = try PetSource.loadAsset(data: strictFloatVersion, backend: .rust)
        #expect(try rustAsset.data() == (try swiftAsset.data()))
        #if DEBUG || CASTOR_RUST_COMPARE
        let counts = savedPetActivity()
        #expect(counts.rust == 0 && counts.fallback == 1, "\(counts)")
        #endif
    }

    #if DEBUG
    static func rustSavedPetReadFallsBackOnForcedFaultsAndPreservesSwiftErrors() throws {
        let data = try savedPetFixture("small-mac.json")
        let swiftAsset = try PetSource.loadAsset(data: data, backend: .swift)
        let swiftData = try swiftAsset.data()

        for fault in [RustSavedPetReadFault.ffiFailure, .panicStatus,
                      .unknownVersion, .truncatedBlob] {
            RustCoreActivity.beginThreadCapture()
            RustSavedPetReadTestHooks.failNext(fault)
            let loaded = try PetSource.loadAsset(data: data, backend: .rust)
            #expect(try loaded.data() == swiftData, "\(fault)")
            let counts = savedPetActivity()
            #expect(counts.rust == 0 && counts.fallback == 1, "\(fault): \(counts)")

            RustCoreActivity.beginThreadCapture()
            RustSavedPetReadTestHooks.failNext(fault)
            #expect(SavedPetRead.decodeRust(
                data, validatesEvasionStyle: true, backend: .rust) == nil, "\(fault)")
            let direct = savedPetActivity()
            #expect(direct.rust == 0 && direct.fallback == 1, "\(fault): \(direct)")
        }

        // Rust and Swift both refuse malformed JSON: the surfaced error must
        // be the same Swift error even on FFI failure/panic.
        let broken = Data(data.prefix(data.count / 2))
        let swiftError: any Error
        do {
            _ = try PetSource.loadAsset(data: broken, backend: .swift)
            Issue.record("broken JSON unexpectedly loaded")
            return
        } catch {
            swiftError = error
        }
        for fault in [RustSavedPetReadFault.ffiFailure, .panicStatus] {
            RustCoreActivity.beginThreadCapture()
            RustSavedPetReadTestHooks.failNext(fault)
            do {
                _ = try PetSource.loadAsset(data: broken, backend: .rust)
                Issue.record("\(fault): broken JSON unexpectedly loaded")
            } catch {
                #expect(String(describing: error) == String(describing: swiftError), "\(fault)")
                #expect(error.localizedDescription == swiftError.localizedDescription, "\(fault)")
                let counts = savedPetActivity()
                #expect(counts.rust == 0 && counts.fallback == 1, "\(fault): \(counts)")
            }
        }
        RustCoreActivity.beginThreadCapture()
        do {
            _ = try PetSource.loadAsset(data: broken, backend: .rust)
            Issue.record("broken JSON unexpectedly loaded")
        } catch {
            #expect(String(describing: error) == String(describing: swiftError))
            #expect(error.localizedDescription == swiftError.localizedDescription)
            let counts = savedPetActivity()
            #expect(counts.rust == 0 && counts.fallback == 1, "\(counts)")
        }
    }

    static func rustSavedPetReadDecodeRejectsCorruptBlobsWithoutTrapping() throws {
        let data = try savedPetFixture("small-mac.json")
        let blob = try #require(RustSavedPetReader.rawBlob(data: data, validatesEvasionStyle: true))
        let expected = try #require(rustStrictSavedPet(data))
        #expect(RustSavedPetReader.decode(blob: blob, inputCount: data.count,
                                         validatesEvasionStyle: true) != nil)
        var bad = blob
        bad[4] = 99
        #expect(RustSavedPetReader.decode(blob: bad, inputCount: data.count,
                                         validatesEvasionStyle: true) == nil)
        bad = blob
        bad[0] = 0
        #expect(RustSavedPetReader.decode(blob: bad, inputCount: data.count,
                                         validatesEvasionStyle: true) == nil)
        #expect(RustSavedPetReader.decode(blob: blob, inputCount: data.count + 1,
                                         validatesEvasionStyle: true) == nil)
        #expect(RustSavedPetReader.decode(blob: blob, inputCount: data.count - 1,
                                         validatesEvasionStyle: true) == nil)
        #expect(RustSavedPetReader.decode(blob: Data(blob.dropLast()), inputCount: data.count,
                                         validatesEvasionStyle: true) == nil)
        #expect(RustSavedPetReader.decode(blob: blob + Data([0]), inputCount: data.count,
                                         validatesEvasionStyle: true) == nil)
        #expect(RustSavedPetReader.decode(blob: Data(), inputCount: data.count,
                                         validatesEvasionStyle: true) == nil)
        bad = blob
        bad[16] = 2 // document presence must be 0 or 1
        #expect(RustSavedPetReader.decode(blob: bad, inputCount: data.count,
                                         validatesEvasionStyle: true) == nil)
        // A strict blob decoded in lenient mode carries an evasionStyle field
        // the lenient reader never writes; decode rejects the mismatch.
        #expect(RustSavedPetReader.decode(blob: blob, inputCount: data.count,
                                         validatesEvasionStyle: false) == nil)
        let lenientBlob = try #require(
            RustSavedPetReader.rawBlob(data: data, validatesEvasionStyle: false))
        let lenient = try #require(RustSavedPetReader.decode(
            blob: lenientBlob, inputCount: data.count, validatesEvasionStyle: false))
        var lenientExpected = expected
        lenientExpected.evasionStyle = nil
        #expect(savedPetDump(lenient) == savedPetDump(lenientExpected))
    }
    #endif
}

@Test func rustSavedPetReadPreservesLeadingBOMInStrings() throws {
    let raw = try savedPetFixture("small-mac.json")
    var object = try #require(JSONSerialization.jsonObject(with: raw) as? [String: Any])
    var document = try #require(object["document"] as? [String: Any])
    let bomName = "\u{FEFF}絵"
    document["imageName"] = bomName
    object["document"] = document
    let data = try JSONSerialization.data(withJSONObject: object)
    let swift = try #require(swiftStrictSavedPet(data))
    let rust = try #require(rustStrictSavedPet(data))
    #expect(swift.document?.imageName == bomName)
    #expect(rust.document?.imageName == bomName)
}
#endif
