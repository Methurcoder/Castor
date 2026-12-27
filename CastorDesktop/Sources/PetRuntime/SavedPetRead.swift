import ArilsCore
import CastorCore
import Foundation
#if CASTOR_RUST_CORE
import CCastorCore
#endif

/// Values decoded from a saved `CastorPet.json` payload.
public struct SavedPetPayload: Sendable {
    public var document: RigDocument?
    public var imageData: Data?
    public var arilsArchiveData: Data?
    public var qualityArchiveData: Data?
    public var evasionStyle: EvasionStyle?

    public init(
        document: RigDocument? = nil,
        imageData: Data? = nil,
        arilsArchiveData: Data? = nil,
        qualityArchiveData: Data? = nil,
        evasionStyle: EvasionStyle? = nil
    ) {
        self.document = document
        self.imageData = imageData
        self.arilsArchiveData = arilsArchiveData
        self.qualityArchiveData = qualityArchiveData
        self.evasionStyle = evasionStyle
    }
}

/// One common Swift entry for reading saved `CastorPet.json` payloads, used
/// by Mac `PetCharacterStore` and `PetSource.loadAsset`.
///
/// When `savedPetRead` is selected for `backend` and the input looks like a
/// JSON object, the Rust reader runs first. `validatesEvasionStyle` chooses
/// Mac `SavedPetCharacter` semantics (known `EvasionStyle` required) or
/// `PetSource.SavedPet` semantics (the field is ignored). Any Rust, FFI or
/// decode failure returns nil after recording one fallback; the caller then
/// runs its existing Swift `JSONDecoder` so Swift's result or error is
/// authoritative. Non-JSON input returns nil without calling Rust or counting
/// anything.
public enum SavedPetRead {
    /// True when this build compiled and linked the shared Rust core.
    public static var isRustLinked: Bool {
        #if CASTOR_RUST_CORE
        true
        #else
        false
        #endif
    }

    public static func decodeRust(
        _ data: Data,
        validatesEvasionStyle: Bool,
        backend: CoreBackend = .automatic
    ) -> SavedPetPayload? {
        #if CASTOR_RUST_CORE
        guard backend.runsRust(.savedPetRead) else { return nil }
        guard looksLikeJSONObject(data) else { return nil }
        if let payload = RustSavedPetReader.read(
            data: data, validatesEvasionStyle: validatesEvasionStyle
        ) {
            RustCoreActivity.recordRust(.savedPetRead)
            return payload
        }
        RustCoreActivity.recordFallback(.savedPetRead)
        return nil
        #else
        _ = (data, validatesEvasionStyle, backend)
        return nil
        #endif
    }

    /// True for a JSON object after optional UTF-8 BOM and ASCII whitespace.
    /// XML plists, binary plists and plain text never enter the JSON reader.
    static func looksLikeJSONObject(_ data: Data) -> Bool {
        var index = data.startIndex
        let end = data.endIndex
        func byte(_ offset: Int) -> UInt8? {
            let position = data.index(index, offsetBy: offset)
            return position < end ? data[position] : nil
        }
        if byte(0) == 0xEF, byte(1) == 0xBB, byte(2) == 0xBF {
            index = data.index(index, offsetBy: 3)
        }
        while index < end {
            switch data[index] {
            case 0x20, 0x09, 0x0A, 0x0D:
                index = data.index(after: index)
            case 0x7B: // {
                return true
            default:
                return false
            }
        }
        return false
    }
}

#if CASTOR_RUST_CORE

#if DEBUG
enum RustSavedPetReadFault: String {
    /// Stand-in for a non-zero FFI status from malformed input.
    case ffiFailure
    /// Stand-in for the status returned after a caught Rust panic.
    case panicStatus
    /// Let the FFI call succeed, then corrupt the result blob version.
    case unknownVersion
    /// Let the FFI call succeed, then truncate the result blob.
    case truncatedBlob
}

enum RustSavedPetReadTestHooks {
    private static let key = "castor.savedPetRead.fault"

    static func failNext(_ fault: RustSavedPetReadFault) {
        Thread.current.threadDictionary[key] = fault.rawValue
    }

    static func take() -> RustSavedPetReadFault? {
        let dictionary = Thread.current.threadDictionary
        guard let raw = dictionary[key] as? String else { return nil }
        dictionary.removeObject(forKey: key)
        return RustSavedPetReadFault(rawValue: raw)
    }
}
#endif

/// Calls `castor_format_read_saved_pet` and rebuilds the Swift values from the
/// versioned result blob. Any status, bad magic/version/input length,
/// out-of-range field or trap possibility returns nil so the caller falls
/// back to Swift `JSONDecoder`.
enum RustSavedPetReader {
    static let blobMagic: UInt32 = 0x4A50_4643 // "CFPJ" little-endian
    static let blobVersion: UInt32 = 1
    static let maxParts = 100_000

    static func read(data: Data, validatesEvasionStyle: Bool) -> SavedPetPayload? {
        #if DEBUG
        if let fault = RustSavedPetReadTestHooks.take() {
            switch fault {
            case .ffiFailure, .panicStatus:
                return nil
            case .unknownVersion, .truncatedBlob:
                guard let blob = rawBlob(data: data, validatesEvasionStyle: validatesEvasionStyle)
                else { return nil }
                var damaged = blob
                if fault == .unknownVersion {
                    damaged[4] = 0xE7
                    damaged[5] = 0x03
                    damaged[6] = 0
                    damaged[7] = 0
                    return decode(
                        blob: damaged, inputCount: data.count,
                        validatesEvasionStyle: validatesEvasionStyle)
                }
                return decode(
                    blob: Data(damaged.prefix(12)), inputCount: data.count,
                    validatesEvasionStyle: validatesEvasionStyle)
            }
        }
        #endif
        let flags: UInt32 = validatesEvasionStyle
            ? UInt32(CASTOR_FORMAT_SAVED_PET_VALIDATE_EVASION_STYLE) : 0
        var pointer: UnsafeMutablePointer<UInt8>?
        var length = 0
        let status: Int32 = data.withUnsafeBytes { raw in
            if let base = raw.bindMemory(to: UInt8.self).baseAddress {
                return castor_format_read_saved_pet(
                    base, raw.count, flags, &pointer, &length)
            }
            var dummy: UInt8 = 0
            return withUnsafePointer(to: &dummy) {
                castor_format_read_saved_pet($0, 0, flags, &pointer, &length)
            }
        }
        guard status == Int32(CASTOR_FORMAT_OK), let pointer, length > 0 else {
            return nil
        }
        defer { castor_format_result_free(pointer, length) }
        let blob = UnsafeRawBufferPointer(start: pointer, count: length)
        return decode(
            blob: blob, inputCount: data.count,
            validatesEvasionStyle: validatesEvasionStyle)
    }

    #if DEBUG
    /// Copy the Rust blob for tests that corrupt it before decoding.
    static func rawBlob(data: Data, validatesEvasionStyle: Bool) -> Data? {
        let flags: UInt32 = validatesEvasionStyle
            ? UInt32(CASTOR_FORMAT_SAVED_PET_VALIDATE_EVASION_STYLE) : 0
        var pointer: UnsafeMutablePointer<UInt8>?
        var length = 0
        let status: Int32 = data.withUnsafeBytes { raw in
            if let base = raw.bindMemory(to: UInt8.self).baseAddress {
                return castor_format_read_saved_pet(
                    base, raw.count, flags, &pointer, &length)
            }
            var dummy: UInt8 = 0
            return withUnsafePointer(to: &dummy) {
                castor_format_read_saved_pet($0, 0, flags, &pointer, &length)
            }
        }
        guard status == Int32(CASTOR_FORMAT_OK), let pointer, length > 0 else {
            return nil
        }
        defer { castor_format_result_free(pointer, length) }
        return Data(bytes: pointer, count: length)
    }

    static func decode(
        blob: Data,
        inputCount: Int,
        validatesEvasionStyle: Bool
    ) -> SavedPetPayload? {
        blob.withUnsafeBytes { raw in
            decode(
                blob: raw, inputCount: inputCount,
                validatesEvasionStyle: validatesEvasionStyle)
        }
    }
    #endif

    private static func decode(
        blob: UnsafeRawBufferPointer,
        inputCount: Int,
        validatesEvasionStyle: Bool
    ) -> SavedPetPayload? {
        var reader = SavedPetBlobReader(bytes: blob)
        guard let magic = reader.u32(), magic == blobMagic,
              let version = reader.u32(), version == blobVersion,
              let inputLength = reader.u64(), inputLength == UInt64(inputCount),
              let hasDocument = reader.flag() else { return nil }

        var document: RigDocument?
        if hasDocument {
            guard let versionRaw = reader.i64(),
                  let version = Int(exactly: versionRaw),
                  let hasImageName = reader.flag() else { return nil }
            var imageName: String?
            if hasImageName {
                guard let name = reader.string() else { return nil }
                imageName = name
            }
            guard let width = reader.f64(), let height = reader.f64(),
                  let partCount = reader.count(minElementBytes: 68, maximum: maxParts)
            else { return nil }
            var parts = [RigPart]()
            parts.reserveCapacity(partCount)
            for _ in 0..<partCount {
                guard let idText = reader.string(),
                      let uuid = UUID(uuidString: idText),
                      let kindText = reader.string(),
                      let kind = RigPartKind(rawValue: kindText),
                      let x = reader.f64(), let y = reader.f64(),
                      let rectWidth = reader.f64(), let rectHeight = reader.f64(),
                      let shapeText = reader.string(),
                      let shape = RigPartShape(rawValue: shapeText),
                      let anchorX = reader.f64(), let anchorY = reader.f64(),
                      let zIndex = reader.f64() else { return nil }
                parts.append(RigPart(
                    id: uuid, kind: kind,
                    normalizedRect: CGRect(
                        x: x, y: y, width: rectWidth, height: rectHeight),
                    shape: shape,
                    anchorPoint: CGPoint(x: anchorX, y: anchorY),
                    zIndex: zIndex))
            }
            document = RigDocument(
                version: version, imageName: imageName,
                imageSize: CGSize(width: width, height: height), parts: parts)
        }

        guard let imageData = readOptionalData(&reader),
              let arilsArchiveData = readOptionalData(&reader),
              let qualityArchiveData = readOptionalData(&reader),
              let hasEvasionStyle = reader.flag() else { return nil }
        var evasionStyle: EvasionStyle?
        if hasEvasionStyle {
            guard validatesEvasionStyle, let raw = reader.string(),
                  let style = EvasionStyle(rawValue: raw) else { return nil }
            evasionStyle = style
        }
        guard reader.offset == blob.count else { return nil }
        return SavedPetPayload(
            document: document, imageData: imageData,
            arilsArchiveData: arilsArchiveData,
            qualityArchiveData: qualityArchiveData,
            evasionStyle: evasionStyle)
    }

    /// Returns `.some(nil)` for an absent field, `.some(data)` for a present
    /// field and `nil` for a corrupt presence flag or length.
    private static func readOptionalData(
        _ reader: inout SavedPetBlobReader
    ) -> Data?? {
        guard let present = reader.flag() else { return nil }
        if !present { return .some(nil) }
        guard let data = reader.data() else { return nil }
        return .some(data)
    }
}

/// Bounds-checked reader over the saved-pet result blob. Every count is
/// checked against the bytes remaining for its minimum element size before
/// reserving.
private struct SavedPetBlobReader {
    let bytes: UnsafeRawBufferPointer
    var offset = 0

    init(bytes: UnsafeRawBufferPointer) {
        self.bytes = bytes
    }

    var remaining: Int { bytes.count - offset }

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
        u64().map { Int64(bitPattern: $0) }
    }

    mutating func f64() -> Double? {
        u64().map { Double(bitPattern: $0) }
    }

    mutating func flag() -> Bool? {
        guard let value = u32(), value <= 1 else { return nil }
        return value == 1
    }

    mutating func string() -> String? {
        guard let length = u32().map({ Int($0) }), length <= remaining else {
            return nil
        }
        let slice = bytes[offset..<(offset + length)]
        offset += length
        return String(decoding: slice, as: UTF8.self)
    }

    mutating func data() -> Data? {
        guard let lengthRaw = u64(),
              lengthRaw <= UInt64(remaining),
              let length = Int(exactly: lengthRaw) else { return nil }
        if length == 0 { return Data() }
        guard let base = bytes.baseAddress else { return nil }
        let data = Data(bytes: base.advanced(by: offset), count: length)
        offset += length
        return data
    }

    mutating func count(minElementBytes: Int, maximum: Int) -> Int? {
        guard let value = u32().map({ Int($0) }) else { return nil }
        guard value <= maximum,
              value <= remaining / max(1, minElementBytes) else { return nil }
        return value
    }
}

#endif
