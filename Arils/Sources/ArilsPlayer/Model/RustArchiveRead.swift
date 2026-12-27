import Foundation
#if canImport(simd)
import simd
#endif
import ArilsCore
#if CASTOR_RUST_CORE
import CCastorCore
#endif

/// Contents of one binary `.arils` archive, without having chosen between the
/// single-view and Quality shapes first.
public enum AvatarArchiveContents: Sendable {
    case standard(AvatarArchive)
    case quality(QualityAvatarArchive)
}

extension AvatarArchive {
    /// Reads either archive shape with one Rust call when `archiveRead` is
    /// selected. Returns nil when Rust is not selected or the Rust path fails
    /// (the caller then runs the Swift decoders). Records one Rust success per
    /// returned value, or one fallback on failure.
    public static func readContents(
        data: Data,
        backend: CoreBackend = .automatic
    ) -> AvatarArchiveContents? {
        #if CASTOR_RUST_CORE
        guard backend.runsRust(.archiveRead) else { return nil }
        if let contents = RustArchiveReader.read(data: data, accepting: .any) {
            RustCoreActivity.recordRust(.archiveRead)
            return contents
        }
        RustCoreActivity.recordFallback(.archiveRead)
        return nil
        #else
        _ = backend
        return nil
        #endif
    }
}

#if CASTOR_RUST_CORE

enum RustArchiveAcceptance {
    case any
    case standard
    case quality
}

#if DEBUG
enum RustArchiveReadFault: String {
    /// Stand-in for a non-zero FFI status from malformed input.
    case ffiFailure
    /// Stand-in for the status returned after a caught Rust panic.
    case panicStatus
    /// Let the FFI call succeed, then corrupt the result blob version so the
    /// Swift-side decoder rejects it.
    case unknownVersion
    /// Let the FFI call succeed, then truncate the result blob.
    case truncatedBlob
}

enum RustArchiveReadTestHooks {
    private static let key = "castor.archiveRead.fault"

    static func failNext(_ fault: RustArchiveReadFault) {
        Thread.current.threadDictionary[key] = fault.rawValue
    }

    static func take() -> RustArchiveReadFault? {
        let dictionary = Thread.current.threadDictionary
        guard let raw = dictionary[key] as? String else { return nil }
        dictionary.removeObject(forKey: key)
        return RustArchiveReadFault(rawValue: raw)
    }
}
#endif

/// Calls the single `castor_format_read_archive` entry point and rebuilds the
/// Swift model from the versioned result blob. Any status, missing/out-of-range
/// index, unknown version or truncated blob makes this return nil so the
/// caller falls back to `PropertyListDecoder`.
enum RustArchiveReader {
    static func read(data: Data, accepting: RustArchiveAcceptance) -> AvatarArchiveContents? {
        #if DEBUG
        if let fault = RustArchiveReadTestHooks.take() {
            switch fault {
            case .ffiFailure, .panicStatus:
                return nil
            case .unknownVersion, .truncatedBlob:
                guard let blob = rawBlob(data: data) else { return nil }
                let damaged = fault == .unknownVersion ? corruptVersion(blob) : blob.prefix(12)
                return decode(blob: Data(damaged), input: data, accepting: accepting)
            }
        }
        #endif
        guard let blob = rawBlob(data: data) else { return nil }
        return decode(blob: blob, input: data, accepting: accepting)
    }

    /// Raw FFI call; copies the owned Rust buffer into a fresh `Data` and
    /// releases it with `castor_format_result_free`.
    static func rawBlob(data: Data) -> Data? {
        var pointer: UnsafeMutablePointer<UInt8>?
        var length = 0
        let status: Int32 = data.withUnsafeBytes { raw in
            if let base = raw.bindMemory(to: UInt8.self).baseAddress {
                return castor_format_read_archive(base, raw.count, &pointer, &length)
            }
            var dummy: UInt8 = 0
            return withUnsafePointer(to: &dummy) {
                castor_format_read_archive($0, 0, &pointer, &length)
            }
        }
        guard status == Int32(CASTOR_FORMAT_OK), let pointer, length > 0 else { return nil }
        defer { castor_format_result_free(pointer, length) }
        return Data(bytes: pointer, count: length)
    }

    #if DEBUG
    private static func corruptVersion(_ blob: Data) -> Data {
        var damaged = blob
        if damaged.count >= 8 {
            damaged[4] = 0xE7
            damaged[5] = 0x03
            damaged[6] = 0x00
            damaged[7] = 0x00
        }
        return damaged
    }
    #endif

    static func decode(
        blob: Data,
        input: Data,
        accepting: RustArchiveAcceptance
    ) -> AvatarArchiveContents? {
        blob.withUnsafeBytes { raw -> AvatarArchiveContents? in
            var reader = BlobReader(bytes: raw)
            guard let contents = decodeContents(&reader, input: input) else { return nil }
            guard reader.offset == raw.count else { return nil }
            switch (accepting, contents) {
            case (.standard, .quality), (.quality, .standard):
                return nil
            default:
                return contents
            }
        }
    }

    private static func decodeContents(
        _ reader: inout BlobReader,
        input: Data
    ) -> AvatarArchiveContents? {
        guard let magic = reader.u32(), magic == 0x544D_4643, // "CFMT" little-endian
              let version = reader.u32(), version == 1,
              let kind = reader.u32(),
              let inputLength = reader.u64(),
              inputLength == UInt64(input.count) else {
            return nil
        }
        switch kind {
        case 0:
            guard let archive = parseArchive(&reader, input: input) else { return nil }
            return .standard(archive)
        case 1:
            guard let quality = parseQuality(&reader, input: input) else { return nil }
            return .quality(quality)
        default:
            return nil
        }
    }

    // ------------------------------------------------------ archives ---

    private static func parseArchive(_ reader: inout BlobReader, input: Data) -> AvatarArchive? {
        guard let rig = parseRig(&reader) else { return nil }
        guard let count = reader.count(minElementBytes: 20) else { return nil }
        var textures = [String: Data]()
        textures.reserveCapacity(count)
        for _ in 0..<count {
            guard let name = reader.string(),
                  let offset = reader.u64(),
                  let length = reader.u64() else { return nil }
            guard offset <= UInt64(input.count),
                  length <= UInt64(input.count) - offset,
                  textures[name] == nil else { return nil }
            // Offsets are relative to the input bytes, not Data.startIndex:
            // a caller may pass a Data slice with a non-zero start index.
            let start = input.index(input.startIndex, offsetBy: Int(offset))
            let end = input.index(start, offsetBy: Int(length))
            // Copy into a fresh Data so its indices start at 0.
            let bytes = Data(input[start..<end])
            guard bytes.startIndex == 0 else { return nil }
            textures[name] = bytes
        }
        return AvatarArchive(rig: rig, texturePNGs: textures)
    }

    private static func parseRig(_ reader: inout BlobReader) -> AvatarRig? {
        guard let formatVersionRaw = reader.i64(),
              let formatVersion = Int(exactly: formatVersionRaw),
              let imageWidthRaw = reader.i64(),
              let imageWidth = Int(exactly: imageWidthRaw),
              let imageHeightRaw = reader.i64(),
              let imageHeight = Int(exactly: imageHeightRaw),
              let partCount = reader.count(minElementBytes: 100) else { return nil }
        var parts = [AvatarPart]()
        parts.reserveCapacity(partCount)
        for _ in 0..<partCount {
            guard let part = parsePart(&reader) else { return nil }
            parts.append(part)
        }
        guard let parameterCount = reader.count(minElementBytes: 16) else { return nil }
        var parameters = [ParameterDescriptor]()
        parameters.reserveCapacity(parameterCount)
        for _ in 0..<parameterCount {
            guard let id = reader.string(),
                  let minimum = reader.f32(),
                  let maximum = reader.f32(),
                  let defaultValue = reader.f32() else { return nil }
            // Build with a valid placeholder first: the public initializer
            // traps when minimum > maximum and clamps defaultValue, while the
            // decoder preserves the stored values unchanged.
            var descriptor = ParameterDescriptor(
                id: ParameterID(rawValue: ""), minimum: 0, maximum: 0, defaultValue: 0)
            descriptor.id = ParameterID(rawValue: id)
            descriptor.minimum = minimum
            descriptor.maximum = maximum
            descriptor.defaultValue = defaultValue
            parameters.append(descriptor)
        }
        guard let channelCount = reader.count(minElementBytes: 20) else { return nil }
        var channels = [SwayChannel]()
        channels.reserveCapacity(channelCount)
        for _ in 0..<channelCount {
            guard let output = reader.string(),
                  let frequency = reader.f32(),
                  let dampingRatio = reader.f32(),
                  let headDrive = reader.f32(),
                  let breeze = reader.f32() else { return nil }
            channels.append(SwayChannel(
                output: ParameterID(rawValue: output), frequency: frequency,
                dampingRatio: dampingRatio, headDrive: headDrive, breeze: breeze))
        }
        guard let minYaw = reader.f32(),
              let maxYaw = reader.f32(),
              let minPitch = reader.f32(),
              let maxPitch = reader.f32() else { return nil }
        let limits = ValidatedPoseLimits(
            minimumYawDegrees: minYaw, maximumYawDegrees: maxYaw,
            minimumPitchDegrees: minPitch, maximumPitchDegrees: maxPitch)
        return AvatarRig(
            formatVersion: formatVersion, imageWidth: imageWidth, imageHeight: imageHeight,
            parts: parts, parameters: parameters, physics: PhysicsRig(channels: channels),
            validatedPoseLimits: limits)
    }

    private static func parsePart(_ reader: inout BlobReader) -> AvatarPart? {
        guard let id = reader.string(),
              let kindRaw = reader.string(),
              let kind = PartKind(rawValue: kindRaw),
              let hasParent = reader.u32(), hasParent <= 1,
              let parentString = reader.string() else { return nil }
        let parentID: String?
        if hasParent == 1 {
            parentID = parentString
        } else {
            guard parentString.isEmpty else { return nil }
            parentID = nil
        }
        guard let rect = parseRect(&reader),
              let pivotX = reader.f32(),
              let pivotY = reader.f32(),
              let zOrderRaw = reader.i64(),
              let zOrder = Int(exactly: zOrderRaw),
              let opacity = reader.f32(),
              let mesh = parseMesh(&reader),
              let deformationCount = reader.count(minElementBytes: 16) else { return nil }
        var deformations = [DeformationOp]()
        deformations.reserveCapacity(deformationCount)
        for _ in 0..<deformationCount {
            guard let op = parseOp(&reader) else { return nil }
            deformations.append(op)
        }
        return AvatarPart(
            id: id, kind: kind, parentID: parentID, rect: rect,
            pivot: SIMD2(pivotX, pivotY), zOrder: zOrder, opacity: opacity,
            mesh: mesh, deformations: deformations)
    }

    private static func parseRect(_ reader: inout BlobReader) -> CGRect? {
        guard let x = reader.f64(),
              let y = reader.f64(),
              let width = reader.f64(),
              let height = reader.f64() else { return nil }
        return CGRect(x: x, y: y, width: width, height: height)
    }

    private static func parseMesh(_ reader: inout BlobReader) -> DeformableMesh? {
        guard let vertexCount = reader.count(minElementBytes: 8) else { return nil }
        var vertices = [SIMD2<Float>]()
        vertices.reserveCapacity(vertexCount)
        for _ in 0..<vertexCount {
            guard let x = reader.f32(), let y = reader.f32(),
                  x.isFinite, y.isFinite else { return nil }
            vertices.append(SIMD2(x, y))
        }
        guard let depthCount = reader.count(minElementBytes: 4), depthCount == vertexCount else {
            return nil
        }
        var depths = [Float]()
        depths.reserveCapacity(depthCount)
        for _ in 0..<depthCount {
            guard let depth = reader.f32(), depth.isFinite else { return nil }
            depths.append(depth)
        }
        guard let uvCount = reader.count(minElementBytes: 8), uvCount == vertexCount else {
            return nil
        }
        var uvs = [SIMD2<Float>]()
        uvs.reserveCapacity(uvCount)
        for _ in 0..<uvCount {
            guard let u = reader.f32(), let v = reader.f32(),
                  u.isFinite, v.isFinite else { return nil }
            uvs.append(SIMD2(u, v))
        }
        guard let indexCount = reader.count(minElementBytes: 4), indexCount % 3 == 0 else {
            return nil
        }
        var indices = [UInt32]()
        indices.reserveCapacity(indexCount)
        for _ in 0..<indexCount {
            guard let index = reader.u32(), Int(index) < vertexCount else { return nil }
            indices.append(index)
        }
        guard let columnsRaw = reader.i64(),
              let columns = Int(exactly: columnsRaw), columns >= 0,
              let rowsRaw = reader.i64(),
              let rows = Int(exactly: rowsRaw), rows >= 0 else { return nil }
        // Start from an empty valid mesh so no precondition can fire on
        // crafted data; every field was validated above.
        var mesh = DeformableMesh(vertices: [], depths: [], uvs: [], indices: [], columns: 0, rows: 0)
        mesh.vertices = vertices
        mesh.depths = depths
        mesh.uvs = uvs
        mesh.indices = indices
        mesh.columns = columns
        mesh.rows = rows
        return mesh
    }

    private static func parseOp(_ reader: inout BlobReader) -> DeformationOp? {
        guard let name = reader.string() else { return nil }
        switch name {
        case "translate":
            guard let parameter = reader.string(),
                  let gainX = reader.f32(), let gainY = reader.f32() else { return nil }
            return .translate(parameter: ParameterID(rawValue: parameter), gainX: gainX, gainY: gainY)
        case "rotate":
            guard let parameter = reader.string(),
                  let x = reader.f32(), let y = reader.f32(),
                  let degrees = reader.f32() else { return nil }
            return .rotate(parameter: ParameterID(rawValue: parameter),
                           pivot: SIMD2(x, y), degreesPerUnit: degrees)
        case "rotate3D":
            guard let parameter = reader.string(),
                  let axisRaw = reader.string(),
                  let axis = Rotation3DAxis(rawValue: axisRaw),
                  let x = reader.f32(), let y = reader.f32(), let z = reader.f32(),
                  let degrees = reader.f32() else { return nil }
            return .rotate3D(parameter: ParameterID(rawValue: parameter), axis: axis,
                             pivot: SIMD3(x, y, z), degreesPerUnit: degrees)
        case "scale":
            guard let parameter = reader.string(),
                  let x = reader.f32(), let y = reader.f32(),
                  let gainX = reader.f32(), let gainY = reader.f32() else { return nil }
            return .scale(parameter: ParameterID(rawValue: parameter),
                          pivot: SIMD2(x, y), gainX: gainX, gainY: gainY)
        case "perspectiveShift":
            guard let parameterX = reader.string(), let parameterY = reader.string(),
                  let strength = reader.f32() else { return nil }
            return .perspectiveShift(parameterX: ParameterID(rawValue: parameterX),
                                     parameterY: ParameterID(rawValue: parameterY),
                                     strength: strength)
        case "regionSway":
            guard let parameter = reader.string(),
                  let region = parseRect(&reader),
                  let axisRaw = reader.string(), let axis = SwayAxis(rawValue: axisRaw),
                  let profileRaw = reader.string(), let profile = SwayProfile(rawValue: profileRaw),
                  let gain = reader.f32() else { return nil }
            return .regionSway(parameter: ParameterID(rawValue: parameter), region: region,
                               axis: axis, profile: profile, gain: gain)
        case "warpKeyform":
            guard let parameterX = reader.string(), let parameterY = reader.string(),
                  let keyCount = reader.count(minElementBytes: 12) else { return nil }
            var keys = [WarpKeyformKey]()
            keys.reserveCapacity(keyCount)
            for _ in 0..<keyCount {
                guard let xValue = reader.f32(), let yValue = reader.f32(),
                      let offsetCount = reader.count(minElementBytes: 8) else { return nil }
                var offsets = [SIMD2<Float>]()
                offsets.reserveCapacity(offsetCount)
                for _ in 0..<offsetCount {
                    guard let x = reader.f32(), let y = reader.f32() else { return nil }
                    offsets.append(SIMD2(x, y))
                }
                keys.append(WarpKeyformKey(
                    parameterXValue: xValue, parameterYValue: yValue, vertexOffsets: offsets))
            }
            return .warpKeyform(parameterX: ParameterID(rawValue: parameterX),
                                parameterY: ParameterID(rawValue: parameterY), keys: keys)
        case "clothPinch":
            guard let heldX = reader.string(), let heldY = reader.string(),
                  let pull = reader.string(), let leanX = reader.string(),
                  let leanY = reader.string(), let radius = reader.f32(),
                  let gatherX = reader.f32(), let gatherY = reader.f32(),
                  let reachX = reader.f32(), let reachY = reader.f32(),
                  let freedomCount = reader.count(minElementBytes: 4) else { return nil }
            var freedom = [Float]()
            freedom.reserveCapacity(freedomCount)
            for _ in 0..<freedomCount {
                guard let value = reader.f32() else { return nil }
                freedom.append(value)
            }
            return .clothPinch(ClothPinch(
                heldX: ParameterID(rawValue: heldX), heldY: ParameterID(rawValue: heldY),
                pull: ParameterID(rawValue: pull), leanX: ParameterID(rawValue: leanX),
                leanY: ParameterID(rawValue: leanY), radius: radius,
                gather: SIMD2(gatherX, gatherY), reach: SIMD2(reachX, reachY), freedom: freedom))
        default:
            return nil
        }
    }

    // ------------------------------------------------------- quality ---

    private static func parseQuality(
        _ reader: inout BlobReader,
        input: Data
    ) -> QualityAvatarArchive? {
        guard let formatVersionRaw = reader.i64(),
              let formatVersion = Int(exactly: formatVersionRaw),
              let front = parseArchive(&reader, input: input),
              let side = parseArchive(&reader, input: input),
              let directionRaw = reader.string(),
              let direction = QualitySideDirection(rawValue: directionRaw),
              let frontNeckX = reader.f32(), let frontNeckY = reader.f32(),
              let sideNeckX = reader.f32(), let sideNeckY = reader.f32(),
              let sideScale = reader.f32(),
              let sameCharacter = reader.f32(),
              let faceReadability = reader.f32(),
              let warningCount = reader.count(minElementBytes: 8) else { return nil }
        var warnings = [QualityPairWarning]()
        warnings.reserveCapacity(warningCount)
        for _ in 0..<warningCount {
            guard let name = reader.string() else { return nil }
            switch name {
            case "expressionNotReliable":
                guard let confidence = reader.f32() else { return nil }
                warnings.append(.expressionNotReliable(confidence: confidence))
            case "possibleDifferentCharacter":
                guard let fileName = reader.string(), let probability = reader.f32() else { return nil }
                warnings.append(.possibleDifferentCharacter(fileName: fileName, probability: probability))
            default:
                return nil
            }
        }
        guard let modeRaw = reader.string(),
              let mode = QualityPresentationMode(rawValue: modeRaw) else { return nil }
        let registration = QualityViewRegistration(
            frontNeck: SIMD2(frontNeckX, frontNeckY),
            sideNeck: SIMD2(sideNeckX, sideNeckY), sideScale: sideScale)
        let assessment = QualityPairAssessment(
            sameCharacterConfidence: sameCharacter, faceReadabilityConfidence: faceReadability,
            warnings: warnings)
        var quality = QualityAvatarArchive(
            front: front, side: side, sideDirection: direction, registration: registration,
            assessment: assessment, preferredPresentationMode: mode)
        // The public initializer stamps currentFormatVersion; restore the file's value.
        quality.formatVersion = formatVersion
        return quality
    }
}

/// Bounds-checked reader over the Rust result blob. Every count is checked
/// against the bytes remaining for its minimum element size before reserving.
private struct BlobReader {
    let bytes: UnsafeRawBufferPointer
    var offset = 0

    init(bytes: UnsafeRawBufferPointer) {
        self.bytes = bytes
    }

    private var remaining: Int { bytes.count - offset }

    mutating func u32() -> UInt32? {
        guard remaining >= 4 else { return nil }
        let value = bytes.loadUnaligned(fromByteOffset: offset, as: UInt32.self)
        offset += 4
        return UInt32(littleEndian: value)
    }

    mutating func u64() -> UInt64? {
        guard remaining >= 8 else { return nil }
        let value = bytes.loadUnaligned(fromByteOffset: offset, as: UInt64.self)
        offset += 8
        return UInt64(littleEndian: value)
    }

    mutating func i64() -> Int64? {
        guard let bits = u64() else { return nil }
        return Int64(bitPattern: bits)
    }

    mutating func f32() -> Float? {
        u32().map { Float(bitPattern: $0) }
    }

    mutating func f64() -> Double? {
        u64().map { Double(bitPattern: $0) }
    }

    mutating func string() -> String? {
        guard let length = u32().map({ Int($0) }), length <= remaining else { return nil }
        let slice = bytes[offset..<(offset + length)]
        offset += length
        return String(decoding: slice, as: UTF8.self)
    }

    mutating func count(minElementBytes: Int) -> Int? {
        guard let value = u32().map({ Int($0) }) else { return nil }
        guard value <= 8_000_000 else { return nil }
        guard value <= remaining / max(1, minElementBytes) else { return nil }
        return value
    }
}

#endif
