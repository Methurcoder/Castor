#if CASTOR_RUST_CORE
#if canImport(CoreGraphics)
import CoreGraphics
#endif
import CCastorCore
import Foundation

import ArilsCore

/// Owner of the Rust deformation evaluator (CastorCoreRS/castor-player).
/// The rig is written once into a little-endian blob (format version 2) that
/// `castor_player::rig::Rig::from_blob` reads; each frame then passes one
/// float per parameter (NaN = absent) and receives x, y, depth per vertex.
final class RustDeformation: @unchecked Sendable {
    private let handle: OpaquePointer
    /// Set once the core reports an error (including a caught panic); later
    /// calls skip Rust and the owner continues with its Swift evaluator.
    private(set) var failed = false
    #if DEBUG
    /// Test hook (Debug builds only): fail the next evaluate once, as a
    /// caught panic on the Rust handle would, so the Swift fallback runs.
    var debugFailNextEvaluate = false
    #endif
    private let parameterIndex: [ParameterID: Int]
    private let parameterCount: Int
    /// (part id, vertex count) in rig order.
    private let layout: [(String, Int)]
    private let vertexTotal: Int

    init?(rig: AvatarRig) {
        let encoded = RustRigBlob.encode(rig)
        let parameterIndex = encoded.parameterIndex
        let parameterCount = encoded.parameterCount
        let blob = encoded.data
        #if DEBUG
        // The linked Rust library is a Release build; tell it this Swift
        // binary uses Debug math (separate sin/cos calls), so rotations match.
        castor_core_set_swift_debug_math(1)
        #endif
        var created: OpaquePointer?
        let status = blob.withUnsafeBytes { raw in
            castor_deformer_create(raw.bindMemory(to: UInt8.self).baseAddress, raw.count, &created)
        }
        guard status == 0, let created else { return nil }
        handle = created
        self.parameterIndex = parameterIndex
        self.parameterCount = parameterCount
        layout = rig.parts.map { ($0.id, $0.mesh.vertices.count) }
        vertexTotal = castor_deformer_vertex_count(created)
    }

    deinit { castor_deformer_destroy(handle) }

    func evaluate(parameters: [ParameterID: Float]) -> [String: [SIMD3<Float>]]? {
        guard !failed else { return nil }
        #if DEBUG
        if debugFailNextEvaluate {
            debugFailNextEvaluate = false
            failed = true
            RustCoreActivity.recordFallback(.deformation)
            return nil
        }
        #endif
        var values = [Float](repeating: .nan, count: parameterCount)
        for (id, value) in parameters { if let i = parameterIndex[id] { values[i] = value } }
        var out = [Float](repeating: 0, count: vertexTotal * 3)
        let status = values.withUnsafeBufferPointer { v in
            out.withUnsafeMutableBufferPointer { o in
                castor_deformer_evaluate(handle, v.baseAddress, v.count, o.baseAddress, o.count)
            }
        }
        guard status == 0 else {
            failed = true
            RustCoreActivity.recordFallback(.deformation)
            return nil
        }
        var result: [String: [SIMD3<Float>]] = [:]
        result.reserveCapacity(layout.count)
        var at = 0
        for (id, count) in layout {
            var vertices = [SIMD3<Float>]()
            vertices.reserveCapacity(count)
            for i in 0..<count { vertices.append(SIMD3(out[at + i * 3], out[at + i * 3 + 1], out[at + i * 3 + 2])) }
            at += count * 3
            result[id] = vertices
        }
        RustCoreActivity.recordRust(.deformation)
        return result
    }
}
#endif
