#if CASTOR_RUST_CORE
import CCastorCore
import Foundation

/// Outcome of `castor_install_models_validate` (B-6 modelFiles).
public enum Phase5ModelValidation: Sendable {
    case valid
    case invalid(reason: String)
    case delegate
    case kernelFailure(Int32)
}

/// Outcome of `castor_install_models_locate` (B-6 modelFiles).
public enum Phase5ModelLocation: Sendable {
    case found(Int)
    case none
    case kernelFailure(Int32)
}

/// Small C-ABI wrapper shared by ArilsPartInference and CastorCore so both
/// call the same Rust model-file kernel. Candidate folders come from Swift's
/// environment/receipt search; Rust reads and validates the files.
public enum Phase5ModelFilesRust {
    private static func freeBlob(_ status: Int32, _ blob: UnsafeMutablePointer<UInt8>?, _ length: Int) {
        if status == 0, let blob, length > 0 { castor_install_result_free(blob, length) }
    }

    public static func validate(kind: UInt8, directory: String) -> Phase5ModelValidation {
        let bytes = Array(directory.utf8)
        var blob: UnsafeMutablePointer<UInt8>?
        var length = 0
        let status: Int32 = bytes.withUnsafeBufferPointer { buffer in
            castor_install_models_validate(kind, buffer.baseAddress, buffer.count, &blob, &length)
        }
        defer { freeBlob(status, blob, length) }
        guard status == 0 else { return .kernelFailure(status) }
        guard let blob, length >= 9 else { return .kernelFailure(3) }
        let raw = UnsafeRawBufferPointer(start: blob, count: length)
        let array = Array(raw)
        guard Array(array[0..<4]) == Array("CMDV".utf8) else { return .kernelFailure(3) }
        let version = UInt32(array[4]) | UInt32(array[5]) << 8 | UInt32(array[6]) << 16 | UInt32(array[7]) << 24
        guard version == 1 else { return .kernelFailure(3) }
        switch array[8] {
        case 0:
            return length == 9 ? .valid : .kernelFailure(3)
        case 1:
            guard length >= 13 else { return .kernelFailure(3) }
            let reasonLength = Int(UInt32(array[9]) | UInt32(array[10]) << 8 | UInt32(array[11]) << 16 | UInt32(array[12]) << 24)
            guard reasonLength + 13 == length,
                  let reason = String(bytes: array[13..<length], encoding: .utf8) else { return .kernelFailure(3) }
            return .invalid(reason: reason)
        case 2:
            return length == 9 ? .delegate : .kernelFailure(3)
        default:
            return .kernelFailure(3)
        }
    }

    public static func locate(kind: UInt8, candidates: [String], runtime: UInt8) -> Phase5ModelLocation {
        guard let request = try? JSONSerialization.data(withJSONObject: candidates, options: []) else {
            return .kernelFailure(3)
        }
        var blob: UnsafeMutablePointer<UInt8>?
        var length = 0
        let status: Int32 = request.withUnsafeBytes { raw in
            castor_install_models_locate(kind, raw.bindMemory(to: UInt8.self).baseAddress, raw.count,
                                         runtime, &blob, &length)
        }
        defer { freeBlob(status, blob, length) }
        guard status == 0 else { return .kernelFailure(status) }
        guard let blob, length >= 9 else { return .kernelFailure(3) }
        let array = Array(UnsafeBufferPointer(start: blob, count: length))
        guard Array(array[0..<4]) == Array("CMLC".utf8) else { return .kernelFailure(3) }
        let version = UInt32(array[4]) | UInt32(array[5]) << 8 | UInt32(array[6]) << 16 | UInt32(array[7]) << 24
        guard version == 1 else { return .kernelFailure(3) }
        if array[8] == 0 { return length == 9 ? .none : .kernelFailure(3) }
        guard array[8] == 1, length == 13 else { return .kernelFailure(3) }
        let index = Int(UInt32(array[9]) | UInt32(array[10]) << 8 | UInt32(array[11]) << 16 | UInt32(array[12]) << 24)
        return .found(index)
    }
}
#endif
