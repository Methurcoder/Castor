import ArilsCore
import Foundation
#if CASTOR_RUST_CORE
import CCastorCore
#endif

/// What the answer reader shows while a reply is spoken. A neural voice reads
/// a whole reply as one segment, longer than the small reader can show, so
/// each spoken segment is cut into short lines and the reader follows the
/// line being spoken, estimated from how far playback has come.
public nonisolated enum PetReaderLines {
    /// Short enough for about two lines of the small reader.
    public static let targetLength = 16
    public static let maximumLength = 22

    public struct Layout: Equatable, Sendable {
        public let lines: [String]
        /// The spoken segment each line belongs to.
        public let segmentOfLine: [Int]
    }

    public static func layout(for segments: [String], backend: CoreBackend = .automatic) -> Layout {
        #if CASTOR_RUST_CORE
        if backend.runsRust(.speechSegments) {
            if rustPhase5ShouldFail(.speechSegments) {
                RustCoreActivity.recordFallback(.speechSegments)
            } else {
                switch Self.rustLayout(segments) {
                case .success(let layout):
                    RustCoreActivity.recordRust(.speechSegments)
                    return layout
                case .failed:
                    RustCoreActivity.recordFallback(.speechSegments)
                }
            }
        }
        #endif
        return Self.swiftLayout(for: segments)
    }

    private static func swiftLayout(for segments: [String]) -> Layout {
        var lines: [String] = []
        var owners: [Int] = []
        for (index, segment) in segments.enumerated() {
            var pieces = PetSpeechSegmenter.segments(
                from: segment,
                targetLength: targetLength,
                maximumLength: maximumLength,
                backend: .swift
            )
            if pieces.isEmpty { pieces = [segment] }
            lines += pieces
            owners += Array(repeating: index, count: pieces.count)
        }
        return Layout(lines: lines, segmentOfLine: owners)
    }

    /// The line being spoken: the line of `segmentIndex` holding the character
    /// that `progress` (0...1 of the segment's playback) has reached.
    public static func currentLine(
        in layout: Layout,
        segmentIndex: Int,
        progress: Double,
        backend: CoreBackend = .automatic
    ) -> Int {
        #if CASTOR_RUST_CORE
        if backend.runsRust(.speechSegments) {
            if rustPhase5ShouldFail(.speechSegments) {
                RustCoreActivity.recordFallback(.speechSegments)
            } else {
                switch Self.rustCurrentLine(layout, segmentIndex: segmentIndex, progress: progress) {
                case .success(let line):
                    RustCoreActivity.recordRust(.speechSegments)
                    return line
                case .failed:
                    RustCoreActivity.recordFallback(.speechSegments)
                }
            }
        }
        #endif
        return Self.swiftCurrentLine(layout, segmentIndex: segmentIndex, progress: progress)
    }

    private static func swiftCurrentLine(_ layout: Layout, segmentIndex: Int, progress: Double) -> Int {
        guard !layout.lines.isEmpty else { return 0 }
        guard let first = layout.segmentOfLine.firstIndex(where: { $0 >= segmentIndex }) else {
            return layout.lines.count - 1
        }
        guard layout.segmentOfLine[first] == segmentIndex else { return first }
        let last = layout.segmentOfLine.lastIndex(of: segmentIndex) ?? first
        let counts = (first...last).map { layout.lines[$0].count }
        let reached = min(max(progress, 0), 1) * Double(counts.reduce(0, +))
        var start = 0
        for (offset, count) in counts.enumerated() {
            if reached < Double(start + count) { return first + offset }
            start += count
        }
        return last
    }

    #if CASTOR_RUST_CORE
    private enum RustLayoutResult {
        case success(Layout)
        case failed
    }

    private enum RustLineResult {
        case success(Int)
        case failed
    }

    private static func appendLittleU32(_ value: UInt32, to data: inout Data) {
        var le = value.littleEndian
        withUnsafeBytes(of: &le) { data.append(contentsOf: $0) }
    }

    private static func appendLittleI32(_ value: Int32, to data: inout Data) {
        var le = value.littleEndian
        withUnsafeBytes(of: &le) { data.append(contentsOf: $0) }
    }

    private static func readU32(_ bytes: [UInt8], _ offset: Int) -> UInt32 {
        UInt32(bytes[offset]) | UInt32(bytes[offset + 1]) << 8
            | UInt32(bytes[offset + 2]) << 16 | UInt32(bytes[offset + 3]) << 24
    }

    private static func readI32(_ bytes: [UInt8], _ offset: Int) -> Int32 {
        Int32(bitPattern: readU32(bytes, offset))
    }

    private static func decodeRustUTF8(_ bytes: ArraySlice<UInt8>) -> String? {
        let data = Data(bytes)
        guard String(data: data, encoding: .utf8) != nil else { return nil }
        // String(data:encoding:) strips a leading UTF-8 BOM; decoding preserves
        // every scalar of the validated payload.
        return String(decoding: bytes, as: UTF8.self)
    }

    private static func rustLayout(_ segments: [String]) -> RustLayoutResult {
        guard segments.count <= Int(UInt32.max) else { return .failed }
        var packed = Data()
        appendLittleU32(UInt32(segments.count), to: &packed)
        for segment in segments {
            let utf8 = Array(segment.utf8)
            guard utf8.count <= Int(UInt32.max) else { return .failed }
            appendLittleU32(UInt32(utf8.count), to: &packed)
            packed.append(contentsOf: utf8)
        }
        var pointer: UnsafeMutablePointer<UInt8>?
        var length = 0
        let status: Int32 = packed.withUnsafeBytes { raw in
            if let base = raw.bindMemory(to: UInt8.self).baseAddress {
                return castor_conversation_reader_layout(base, raw.count, &pointer, &length)
            }
            var dummy: UInt8 = 0
            return withUnsafePointer(to: &dummy) {
                castor_conversation_reader_layout($0, 0, &pointer, &length)
            }
        }
        guard status == Int32(CASTOR_CONVERSATION_OK), let pointer, length >= 16 else {
            return .failed
        }
        defer { castor_conversation_result_free(pointer, length) }
        let raw = UnsafeRawBufferPointer(start: pointer, count: length)
        let bytes = Array(raw)
        guard bytes[0] == 0x43, bytes[1] == 0x4C, bytes[2] == 0x41, bytes[3] == 0x59,
              readU32(bytes, 4) == 1 else { return .failed }
        let lineCount = Int(readU32(bytes, 8))
        let ownerCount = Int(readU32(bytes, 12))
        guard lineCount == ownerCount, lineCount <= (length - 16) / 4 else { return .failed }
        var lines: [String] = []
        lines.reserveCapacity(lineCount)
        var offset = 16
        for _ in 0..<lineCount {
            guard offset + 4 <= length else { return .failed }
            let byteLength = Int(readU32(bytes, offset))
            offset += 4
            guard byteLength <= length - offset else { return .failed }
            guard let line = decodeRustUTF8(bytes[offset..<(offset + byteLength)]) else {
                return .failed
            }
            lines.append(line)
            offset += byteLength
        }
        guard offset + ownerCount * 4 == length else { return .failed }
        var owners: [Int] = []
        owners.reserveCapacity(ownerCount)
        for _ in 0..<ownerCount {
            owners.append(Int(readI32(bytes, offset)))
            offset += 4
        }
        return .success(Layout(lines: lines, segmentOfLine: owners))
    }

    private static func packLayoutForCurrentLine(_ layout: Layout) -> Data? {
        guard layout.lines.count == layout.segmentOfLine.count,
              layout.lines.count <= Int(UInt32.max) else { return nil }
        var data = Data()
        data.append(contentsOf: [0x43, 0x4C, 0x41, 0x59]) // CLAY
        appendLittleU32(1, to: &data)
        appendLittleU32(UInt32(layout.lines.count), to: &data)
        appendLittleU32(UInt32(layout.segmentOfLine.count), to: &data)
        for line in layout.lines {
            let utf8 = Array(line.utf8)
            guard utf8.count <= Int(UInt32.max) else { return nil }
            appendLittleU32(UInt32(utf8.count), to: &data)
            data.append(contentsOf: utf8)
        }
        for owner in layout.segmentOfLine {
            guard let value = Int32(exactly: owner) else { return nil }
            appendLittleI32(value, to: &data)
        }
        return data
    }

    private static func rustCurrentLine(_ layout: Layout, segmentIndex: Int, progress: Double) -> RustLineResult {
        guard let packed = packLayoutForCurrentLine(layout) else { return .failed }
        var line: Int64 = 0
        let status: Int32 = packed.withUnsafeBytes { raw in
            if let base = raw.bindMemory(to: UInt8.self).baseAddress {
                return castor_conversation_reader_current_line(
                    base, raw.count, Int64(segmentIndex), progress.bitPattern, &line)
            }
            var dummy: UInt8 = 0
            return withUnsafePointer(to: &dummy) {
                castor_conversation_reader_current_line(
                    $0, 0, Int64(segmentIndex), progress.bitPattern, &line)
            }
        }
        guard status == Int32(CASTOR_CONVERSATION_OK), let result = Int(exactly: line) else {
            return .failed
        }
        return .success(result)
    }
    #endif
}
