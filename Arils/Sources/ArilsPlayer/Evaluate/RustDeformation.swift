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
        var table: [ParameterID: Int] = [:]
        var defaults: [Float] = []
        func index(_ id: ParameterID) -> UInt32 {
            if let existing = table[id] { return UInt32(existing) }
            table[id] = defaults.count
            defaults.append(0)
            return UInt32(defaults.count - 1)
        }
        // Descriptor defaults: the first descriptor of an id wins, as in Swift.
        for descriptor in rig.parameters where table[descriptor.id] == nil {
            _ = index(descriptor.id)
            defaults[defaults.count - 1] = descriptor.defaultValue
        }
        var blob = Data()
        func u8(_ v: UInt8) { blob.append(v) }
        func u32(_ v: UInt32) { withUnsafeBytes(of: v.littleEndian) { blob.append(contentsOf: $0) } }
        func i32(_ v: Int32) { withUnsafeBytes(of: v.littleEndian) { blob.append(contentsOf: $0) } }
        func i64(_ v: Int64) { withUnsafeBytes(of: v.littleEndian) { blob.append(contentsOf: $0) } }
        func f32(_ v: Float) { u32(v.bitPattern) }
        func f64(_ v: Double) { withUnsafeBytes(of: v.bitPattern.littleEndian) { blob.append(contentsOf: $0) } }
        func rect(_ r: CGRect) { f64(Double(r.origin.x)); f64(Double(r.origin.y)); f64(Double(r.size.width)); f64(Double(r.size.height)) }

        // Parts and ops first (they may add parameter-table entries), then the header.
        var body = Data()
        swap(&blob, &body)
        let firstIndexByID = Dictionary(rig.parts.enumerated().map { ($0.element.id, $0.offset) }, uniquingKeysWith: { first, _ in first })
        for part in rig.parts {
            u8(Self.kindCode(part.kind))
            i32(part.parentID.flatMap { firstIndexByID[$0] }.map(Int32.init) ?? -1)
            rect(part.rect)
            f32(part.pivot.x); f32(part.pivot.y)
            u32(UInt32(part.mesh.vertices.count))
            for v in part.mesh.vertices { f32(v.x); f32(v.y) }
            for d in part.mesh.depths { f32(d) }
            i64(Int64(part.mesh.columns)); i64(Int64(part.mesh.rows))
            u32(UInt32(part.deformations.count))
            for op in part.deformations {
                switch op {
                case let .translate(parameter, gainX, gainY):
                    u8(0); u32(index(parameter)); f32(gainX); f32(gainY)
                case let .rotate(parameter, pivot, degreesPerUnit):
                    u8(1); u32(index(parameter)); f32(pivot.x); f32(pivot.y); f32(degreesPerUnit)
                case let .rotate3D(parameter, axis, pivot, degreesPerUnit):
                    u8(2); u32(index(parameter))
                    u8(axis == .x ? 0 : axis == .y ? 1 : 2)
                    f32(pivot.x); f32(pivot.y); f32(pivot.z); f32(degreesPerUnit)
                case let .scale(parameter, pivot, gainX, gainY):
                    u8(3); u32(index(parameter)); f32(pivot.x); f32(pivot.y); f32(gainX); f32(gainY)
                case let .perspectiveShift(parameterX, parameterY, strength):
                    u8(4); u32(index(parameterX)); u32(index(parameterY)); f32(strength)
                case let .regionSway(parameter, region, axis, profile, gain):
                    u8(5); u32(index(parameter)); rect(region)
                    u8(axis == .horizontal ? 0 : 1)
                    u8(profile == .rampDown ? 0 : profile == .rampUp ? 1 : 2)
                    f32(gain)
                case let .warpKeyform(parameterX, parameterY, keys):
                    u8(6); u32(index(parameterX)); u32(index(parameterY)); u32(UInt32(keys.count))
                    for key in keys {
                        f32(key.parameterXValue); f32(key.parameterYValue)
                        u32(UInt32(key.vertexOffsets.count))
                        for o in key.vertexOffsets { f32(o.x); f32(o.y) }
                    }
                case let .clothPinch(pinch):
                    u8(7)
                    u32(index(pinch.heldX)); u32(index(pinch.heldY))
                    u32(index(pinch.pull)); u32(index(pinch.leanX)); u32(index(pinch.leanY))
                    f32(pinch.radius)
                    f32(pinch.gather.x); f32(pinch.gather.y)
                    f32(pinch.reach.x); f32(pinch.reach.y)
                    u32(UInt32(pinch.freedom.count))
                    for f in pinch.freedom { f32(f) }
                }
            }
        }
        swap(&blob, &body)
        blob.append(contentsOf: Array("CRIG".utf8)); u32(2)
        u32(UInt32(defaults.count))
        for d in defaults { f32(d) }
        i32(table[.angleY].map(Int32.init) ?? -1)
        u32(UInt32(rig.parts.count))
        blob.append(body)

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
        parameterIndex = table
        parameterCount = defaults.count
        layout = rig.parts.map { ($0.id, $0.mesh.vertices.count) }
        vertexTotal = castor_deformer_vertex_count(created)
    }

    deinit { castor_deformer_destroy(handle) }

    private static func kindCode(_ kind: PartKind) -> UInt8 {
        switch kind {
        case .body: 0
        case .head: 1
        case .hairBack: 2
        case .hairFront: 3
        case .eyeLeft: 4
        case .eyeRight: 5
        case .mouth: 6
        case .accessory: 7
        }
    }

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
