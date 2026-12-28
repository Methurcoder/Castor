import Foundation
import Testing

/// Swift semantics the phase 5 text helpers must reproduce. Specific values
/// are pinned here so the generated Rust tables cannot drift silently.
@Test func swiftTextSemanticsBaseline() {
    #expect(Character("一").isNumber)
    #expect(Character("三").isNumber)
    #expect(CharacterSet.alphanumerics.contains("\u{3099}"))
    #expect(CharacterSet.whitespacesAndNewlines.contains("\u{200B}"))
    #expect(Character("か\u{3099}").isLetter)
    #expect(!Character("\u{3099}").isLetter)

    // Canonical equivalence applies to ==, contains, Set and dictionary keys.
    #expect("が" == "か\u{3099}")
    #expect("か\u{3099}" == "が")
    #expect("が".contains("か\u{3099}"))
    #expect("xxがyy".contains("か\u{3099}"))
    #expect(Set(["が", "ガ"]).contains("か\u{3099}"))
    let dictionary = ["が": 1]
    #expect(dictionary["か\u{3099}"] == 1)
    #expect("é" == "e\u{301}")

    // Whole-string lowercasing maps each sigma independently (no final ς).
    #expect("ΟΣ".lowercased() == "οσ")
    #expect("Σ".lowercased() == "σ")
    #expect("ΣΣ".lowercased() == "σσ")

    // Grapheme clusters: combining marks, emoji sequences and flags are one Character.
    #expect("か\u{3099}".count == 1)
    #expect("e\u{301}".count == 1)
    #expect("👨‍👩‍👧".count == 1)
    #expect("👍🏽".count == 1)
    #expect("🇯🇵".count == 1)
    #expect("क्ष".count == 1)
}

#if os(macOS)
/// Reads one generated Rust range table (`castor-conversation/src/text_tables.rs`).
private func generatedRustTable(_ name: String) throws -> (ranges: [(UInt32, UInt32)], declared: Int) {
    let root = URL(fileURLWithPath: #filePath)
        .deletingLastPathComponent()
        .deletingLastPathComponent()
        .deletingLastPathComponent()
        .deletingLastPathComponent()
    let source = try String(
        contentsOf: root.appendingPathComponent("CastorCoreRS/castor-conversation/src/text_tables.rs"),
        encoding: .utf8
    )
    let header = "static \(name): [(u32, u32); "
    guard let headerRange = source.range(of: header),
          let lineEnd = source[headerRange.upperBound...].firstIndex(of: "\n") else {
        throw NSError(domain: "Phase5TextTables", code: 1, userInfo: [NSLocalizedDescriptionKey: "missing table \(name)"])
    }
    let headerLine = String(source[headerRange.upperBound..<lineEnd])
    guard let close = headerLine.firstIndex(of: "]"),
          let declared = Int(headerLine[..<close]) else {
        throw NSError(domain: "Phase5TextTables", code: 2, userInfo: [NSLocalizedDescriptionKey: "bad table header \(name)"])
    }
    guard let bodyStart = source.range(of: "= [\n", range: headerRange.upperBound..<source.endIndex),
          let bodyEnd = source.range(of: "\n];", range: bodyStart.upperBound..<source.endIndex) else {
        throw NSError(domain: "Phase5TextTables", code: 3, userInfo: [NSLocalizedDescriptionKey: "bad table body \(name)"])
    }
    let body = String(source[bodyStart.upperBound..<bodyEnd.lowerBound])
    let regex = try NSRegularExpression(pattern: "\\(0x([0-9a-fA-F]+), 0x([0-9a-fA-F]+)\\)")
    let ns = body as NSString
    let matches = regex.matches(in: body, range: NSRange(location: 0, length: ns.length))
    let ranges: [(UInt32, UInt32)] = try matches.map { match in
        guard let start = UInt32(ns.substring(with: match.range(at: 1)), radix: 16),
              let end = UInt32(ns.substring(with: match.range(at: 2)), radix: 16) else {
            throw NSError(domain: "Phase5TextTables", code: 4, userInfo: [NSLocalizedDescriptionKey: "bad range in \(name)"])
        }
        return (start, end)
    }
    return (ranges, declared)
}

private func contains(_ ranges: [(UInt32, UInt32)], _ value: UInt32) -> Bool {
    var low = 0, high = ranges.count
    while low < high {
        let middle = low + (high - low) / 2
        let (start, end) = ranges[middle]
        if value < start { high = middle }
        else if value > end { low = middle + 1 }
        else { return true }
    }
    return false
}

/// Exhaustively checks every Unicode scalar in the four generated tables
/// against this Mac's Swift Foundation semantics. The tables are generated
/// from this Swift toolchain; other platforms can have other Unicode versions.
@Test func generatedTextTablesMatchSwiftForEveryScalar() throws {
    let letter = try generatedRustTable("LETTER")
    let number = try generatedRustTable("NUMBER")
    let alphanumeric = try generatedRustTable("ALPHANUMERIC")
    let trimmed = try generatedRustTable("TRIMMED")
    #expect(letter.declared == letter.ranges.count && letter.ranges.count == 766)
    #expect(number.declared == number.ranges.count && number.ranges.count == 235)
    #expect(alphanumeric.declared == alphanumeric.ranges.count && alphanumeric.ranges.count == 824)
    #expect(trimmed.declared == trimmed.ranges.count && trimmed.ranges.count == 10)

    let sets = CharacterSet.alphanumerics
    let whitespace = CharacterSet.whitespacesAndNewlines
    var mismatches: [String] = []
    var checked = 0
    for value in UInt32(0)...0x10FFFF {
        guard let scalar = Unicode.Scalar(value) else { continue }
        checked += 1
        let character = Character(scalar)
        let expectedLetter = character.isLetter
        let expectedNumber = character.isNumber
        let expectedAlphanumeric = sets.contains(scalar)
        let expectedTrimmed = whitespace.contains(scalar)
        if contains(letter.ranges, value) != expectedLetter
            || contains(number.ranges, value) != expectedNumber
            || contains(alphanumeric.ranges, value) != expectedAlphanumeric
            || contains(trimmed.ranges, value) != expectedTrimmed {
            if mismatches.count < 8 {
                mismatches.append("U+\(String(value, radix: 16, uppercase: true))")
            }
        }
    }
    #expect(checked == 0x110000 - 0x800)
    #expect(mismatches.isEmpty, "mismatched scalars: \(mismatches)")
}
#endif
