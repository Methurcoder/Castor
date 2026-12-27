#if CASTOR_RUST_CORE
import CCastorCore
import Foundation
#if canImport(simd)
import simd
#endif

import ArilsCore

/// Swift-side helpers for the Rust surface modules (`surfaceGrip`,
/// `surfacePatch`, `surfaceMotion`, and `ClothGrip.grab`). Every entry point
/// falls back to the existing Swift implementation on any FFI error.
func rustSurfacePrepareDebugMath() {
    #if DEBUG
    // The staged static library is a Release build; tell it this binary uses
    // Debug Swift math (separate sin/cos and powf instead of paired sincos
    // and x*x).
    castor_core_set_swift_debug_math(1)
    #endif
}

#if DEBUG
enum RustSurfaceTestHooks {
    // Thread-local one-shot failure switches so parallel tests do not consume
    // each other's injected failure.
    private static func key(_ name: String) -> String { "castor.surface.hook.\(name)" }
    private static func take(_ name: String) -> Bool {
        let dictionary = Thread.current.threadDictionary
        let value = (dictionary[key(name)] as? Bool) ?? false
        if value { dictionary.removeObject(forKey: key(name)) }
        return value
    }
    private static func put(_ name: String) {
        Thread.current.threadDictionary[key(name)] = true
    }

    static func consumeGripHit() -> Bool { take("grip") }
    static func consumePatchOperation() -> Bool { take("patch") }
    static func consumeInteractionOperation() -> Bool { take("interaction") }
    static func consumePosture() -> Bool { take("posture") }
    static func consumeClothGrab() -> Bool { take("cloth") }

    static func failNextGripHit() { put("grip") }
    static func failNextPatchOperation() { put("patch") }
    static func failNextInteractionOperation() { put("interaction") }
    static func failNextPosture() { put("posture") }
    static func failNextClothGrab() { put("cloth") }
}

func rustSurfaceDebugFailNextGripHit() { RustSurfaceTestHooks.failNextGripHit() }
func rustSurfaceDebugFailNextPatchOperation() { RustSurfaceTestHooks.failNextPatchOperation() }
func rustSurfaceDebugFailNextInteractionOperation() { RustSurfaceTestHooks.failNextInteractionOperation() }
func rustSurfaceDebugFailNextPosture() { RustSurfaceTestHooks.failNextPosture() }
func rustSurfaceDebugFailNextClothGrab() { RustSurfaceTestHooks.failNextClothGrab() }
#endif

extension SurfaceGrip.Response {
    var code: Int32 {
        switch self {
        case .head: 0
        case .support: 1
        case .fabric: 2
        case .hair: 3
        case .limbLeft: 4
        case .limbRight: 5
        }
    }

    init?(code: Int32) {
        switch code {
        case 0: self = .head
        case 1: self = .support
        case 2: self = .fabric
        case 3: self = .hair
        case 4: self = .limbLeft
        case 5: self = .limbRight
        default: return nil
        }
    }
}

// ------------------------------------------------------- rig blob ---

struct RustSurfaceRigData {
    let blob: Data
    let parameterNames: [ParameterID]
    let parameterIndex: [ParameterID: Int]

    init(rig: AvatarRig) {
        var names: [ParameterID] = []
        var index: [ParameterID: Int] = [:]
        func add(_ id: ParameterID) {
            if index[id] == nil {
                index[id] = names.count
                names.append(id)
            }
        }
        for descriptor in rig.parameters { add(descriptor.id) }
        for part in rig.parts {
            for op in part.deformations {
                switch op {
                case let .translate(parameter, _, _): add(parameter)
                case let .rotate(parameter, _, _): add(parameter)
                case let .rotate3D(parameter, _, _, _): add(parameter)
                case let .scale(parameter, _, _, _): add(parameter)
                case let .perspectiveShift(parameterX, parameterY, _): add(parameterX); add(parameterY)
                case let .regionSway(parameter, _, _, _, _): add(parameter)
                case let .warpKeyform(parameterX, parameterY, _): add(parameterX); add(parameterY)
                case let .clothPinch(pinch):
                    add(pinch.heldX); add(pinch.heldY); add(pinch.pull); add(pinch.leanX); add(pinch.leanY)
                }
            }
        }
        self.parameterNames = names
        self.parameterIndex = index

        var blob = Data()
        func u8(_ v: UInt8) { blob.append(v) }
        func u32(_ v: UInt32) { withUnsafeBytes(of: v.littleEndian) { blob.append(contentsOf: $0) } }
        func i64(_ v: Int64) { withUnsafeBytes(of: v.littleEndian) { blob.append(contentsOf: $0) } }
        func f32(_ v: Float) { u32(v.bitPattern) }
        func f64(_ v: Double) { withUnsafeBytes(of: v.bitPattern.littleEndian) { blob.append(contentsOf: $0) } }
        func rect(_ r: CGRect) {
            f64(Double(r.origin.x)); f64(Double(r.origin.y))
            f64(Double(r.size.width)); f64(Double(r.size.height))
        }
        func string(_ s: String) {
            let bytes = Array(s.utf8)
            u32(UInt32(bytes.count))
            blob.append(contentsOf: bytes)
        }
        func kindCode(_ kind: PartKind) -> UInt8 {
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

        blob.append(contentsOf: Array("CSUR".utf8))
        u32(1)
        i64(Int64(rig.imageWidth)); i64(Int64(rig.imageHeight))
        u32(UInt32(names.count))
        for name in names { string(name.rawValue) }
        u32(UInt32(rig.parts.count))
        for part in rig.parts {
            string(part.id)
            u8(kindCode(part.kind))
            rect(part.rect)
            i64(Int64(part.zOrder))
            f32(part.opacity)
            u32(UInt32(part.mesh.vertices.count))
            for v in part.mesh.vertices { f32(v.x); f32(v.y) }
            u32(UInt32(part.mesh.depths.count))
            for d in part.mesh.depths { f32(d) }
            u32(UInt32(part.mesh.uvs.count))
            for uv in part.mesh.uvs { f32(uv.x); f32(uv.y) }
            u32(UInt32(part.mesh.indices.count))
            for i in part.mesh.indices { u32(i) }
            u32(UInt32(part.deformations.count))
            for op in part.deformations {
                switch op {
                case let .rotate(parameter, _, _):
                    u8(1); u32(UInt32(index[parameter]!))
                case let .scale(parameter, _, _, gainY):
                    u8(2); u32(UInt32(index[parameter]!)); f32(gainY)
                case let .clothPinch(pinch):
                    u8(3)
                    u32(UInt32(index[pinch.heldX]!)); u32(UInt32(index[pinch.heldY]!))
                    u32(UInt32(index[pinch.pull]!)); u32(UInt32(index[pinch.leanX]!)); u32(UInt32(index[pinch.leanY]!))
                    f32(pinch.radius)
                    f32(pinch.gather.x); f32(pinch.gather.y)
                    f32(pinch.reach.x); f32(pinch.reach.y)
                    u32(UInt32(pinch.freedom.count))
                    for f in pinch.freedom { f32(f) }
                default:
                    u8(0)
                }
            }
        }
        self.blob = blob
    }

    func withHandle<R>(_ body: (OpaquePointer) -> R) -> R? {
        var handle: OpaquePointer?
        let status = blob.withUnsafeBytes { raw -> Int32 in
            guard let base = raw.bindMemory(to: UInt8.self).baseAddress else { return 1 }
            return castor_surface_rig_create(base, raw.count, &handle)
        }
        guard status == 0, let handle else { return nil }
        defer { castor_surface_rig_destroy(handle) }
        return body(handle)
    }

    func parameterArrays(_ parameters: [ParameterID: Float]) -> ([Float], [UInt8]) {
        var values = [Float](repeating: .nan, count: parameterNames.count)
        var present = [UInt8](repeating: 0, count: parameterNames.count)
        for (id, value) in parameters {
            if let index = parameterIndex[id] {
                values[index] = value
                present[index] = 1
            }
        }
        return (values, present)
    }
}

// --------------------------------------------------- conversions ---

func rustSurfaceGripToC(_ grip: SurfaceGrip) -> CastorSurfaceGrip {
    var c = CastorSurfaceGrip()
    c.found = 1
    c.part_index = -1
    c.response = grip.response.code
    c.separated = grip.separated ? 1 : 0
    c.uses_patch = grip.usesPatch ? 1 : 0
    c.start_x = grip.start.x
    c.start_y = grip.start.y
    c.edge = grip.edge
    c.radius = grip.radius
    c.triangle = (grip.triangle.x, grip.triangle.y, grip.triangle.z)
    c.weights = (grip.weights.x, grip.weights.y, grip.weights.z)
    return c
}

func rustSurfacePoseToC(_ pose: SurfacePose) -> CastorSurfacePose {
    var c = CastorSurfacePose()
    c.grip = rustSurfaceGripToC(pose.grip)
    c.translation_x = pose.translation.x
    c.translation_y = pose.translation.y
    c.depth = pose.depth
    c.drape_x = pose.drape.x
    c.drape_y = pose.drape.y
    return c
}

private func rustSurfaceGripFromC(_ c: CastorSurfaceGrip, rig: AvatarRig, usesRust: Bool) -> SurfaceGrip? {
    guard c.found != 0 else { return nil }
    let index = Int(c.part_index)
    guard index >= 0, index < rig.parts.count else { return nil }
    let part = rig.parts[index]
    guard let response = SurfaceGrip.Response(code: c.response) else { return nil }
    return SurfaceGrip(
        partID: part.id, kind: part.kind,
        start: SIMD2(c.start_x, c.start_y), edge: c.edge, radius: c.radius,
        response: response, separated: c.separated != 0,
        triangle: SIMD3(c.triangle.0, c.triangle.1, c.triangle.2),
        weights: SIMD3(c.weights.0, c.weights.1, c.weights.2),
        usesRust: usesRust)
}

private func rustSurfaceStringBytes(_ string: String) -> [UInt8] {
    Array(string.utf8)
}

private func withOptionalBytes<R>(_ bytes: [UInt8], _ body: (UnsafePointer<UInt8>?, Int) -> R) -> R {
    if bytes.isEmpty { return body(nil, 0) }
    return bytes.withUnsafeBufferPointer { body($0.baseAddress, $0.count) }
}

// ---------------------------------------------------- grip.hit ---

private final class SurfaceAlphaBox {
    let alpha: (String, SIMD2<Float>) -> Float
    init(_ alpha: @escaping (String, SIMD2<Float>) -> Float) { self.alpha = alpha }
}

private let surfaceAlphaCallback: @convention(c) (
    UnsafeMutableRawPointer?, UnsafePointer<UInt8>?, Int, Float, Float
) -> Float = { context, partID, partIDLength, u, v in
    guard let context else { return 0 }
    let box = Unmanaged<SurfaceAlphaBox>.fromOpaque(context).takeUnretainedValue()
    let id: String
    if partIDLength > 0, let partID {
        id = String(decoding: UnsafeBufferPointer(start: partID, count: partIDLength), as: UTF8.self)
    } else {
        id = ""
    }
    return box.alpha(id, SIMD2(u, v))
}

enum RustSurfaceHitOutcome {
    case failed
    case success(SurfaceGrip?)
}

enum RustSurfaceGripBridge {
    static func hit(
        rig: AvatarRig,
        vertices: [String: [SIMD3<Float>]],
        parameters: [ParameterID: Float],
        pose: SurfacePose?,
        point: SIMD2<Float>,
        alpha: @escaping (String, SIMD2<Float>) -> Float
    ) -> RustSurfaceHitOutcome {
        rustSurfacePrepareDebugMath()
        let rigData = RustSurfaceRigData(rig: rig)
        var vertexIDs: [UInt8] = []
        var idOffsets: [Int] = []
        var idLengths: [Int] = []
        var vertexOffsets: [Int] = []
        var vertexCounts: [Int] = []
        var verticesXYZ: [Float] = []
        for (id, list) in vertices {
            let bytes = Array(id.utf8)
            idOffsets.append(vertexIDs.count)
            idLengths.append(bytes.count)
            vertexIDs.append(contentsOf: bytes)
            vertexOffsets.append(verticesXYZ.count / 3)
            vertexCounts.append(list.count)
            for v in list {
                verticesXYZ.append(v.x); verticesXYZ.append(v.y); verticesXYZ.append(v.z)
            }
        }
        let (parameterValues, parameterPresent) = rigData.parameterArrays(parameters)
        let poseC: CastorSurfacePose = pose.map(rustSurfacePoseToC) ?? CastorSurfacePose()
        let poseBytes: [UInt8] = pose.map { rustSurfaceStringBytes($0.grip.partID) } ?? []
        var output = CastorSurfaceGrip()
        var failed = false
        let alphaBox = SurfaceAlphaBox(alpha)
        let alphaContext = Unmanaged.passRetained(alphaBox).toOpaque()
        defer { Unmanaged<SurfaceAlphaBox>.fromOpaque(alphaContext).release() }

        let handled: Void? = rigData.withHandle { handle in
            let performCall: (
                UnsafePointer<CastorSurfacePose>?, UnsafePointer<UInt8>?, Int,
                UnsafePointer<UInt8>?, UnsafePointer<Int>?, UnsafePointer<Int>?,
                UnsafePointer<Int>?, UnsafePointer<Int>?, Int,
                UnsafePointer<Float>?, Int,
                UnsafePointer<Float>?, UnsafePointer<UInt8>?, Int
            ) -> Int32 = { posePtr, poseID, poseIDLen, ids, idOff, idLen, vOff, vCount, partCount, xyz, xyzLen, pVals, pPres, pCount in
                castor_surface_grip_hit(
                    handle, ids, vertexIDs.count, idOff, idLen, vOff, vCount, partCount,
                    xyz, xyzLen, pVals, pPres, pCount,
                    posePtr, poseID, poseIDLen,
                    point.x, point.y,
                    surfaceAlphaCallback, alphaContext, &output)
            }
            var activePose = poseC
            let status: Int32
            if pose != nil {
                status = withUnsafePointer(to: &activePose) { posePtr in
                    withOptionalBytes(poseBytes) { poseID, poseIDLen in
                        vertexIDs.withUnsafeBufferPointer { ids in
                            idOffsets.withUnsafeBufferPointer { idOff in
                                idLengths.withUnsafeBufferPointer { idLen in
                                    vertexOffsets.withUnsafeBufferPointer { vOff in
                                        vertexCounts.withUnsafeBufferPointer { vCount in
                                            verticesXYZ.withUnsafeBufferPointer { xyz in
                                                parameterValues.withUnsafeBufferPointer { pVals in
                                                    parameterPresent.withUnsafeBufferPointer { pPres in
                                                        performCall(posePtr, poseID, poseIDLen,
                                                                    ids.baseAddress, idOff.baseAddress, idLen.baseAddress,
                                                                    vOff.baseAddress, vCount.baseAddress, idOffsets.count,
                                                                    xyz.baseAddress, verticesXYZ.count,
                                                                    pVals.baseAddress, pPres.baseAddress, parameterValues.count)
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            } else {
                status = vertexIDs.withUnsafeBufferPointer { ids in
                    idOffsets.withUnsafeBufferPointer { idOff in
                        idLengths.withUnsafeBufferPointer { idLen in
                            vertexOffsets.withUnsafeBufferPointer { vOff in
                                vertexCounts.withUnsafeBufferPointer { vCount in
                                    verticesXYZ.withUnsafeBufferPointer { xyz in
                                        parameterValues.withUnsafeBufferPointer { pVals in
                                            parameterPresent.withUnsafeBufferPointer { pPres in
                                                performCall(nil, nil, 0,
                                                            ids.baseAddress, idOff.baseAddress, idLen.baseAddress,
                                                            vOff.baseAddress, vCount.baseAddress, idOffsets.count,
                                                            xyz.baseAddress, verticesXYZ.count,
                                                            pVals.baseAddress, pPres.baseAddress, parameterValues.count)
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if status != 0 {
                failed = true
            }
        }
        if handled == nil { failed = true }
        if failed { return .failed }
        return .success(rustSurfaceGripFromC(output, rig: rig, usesRust: true))
    }
}

// ------------------------------------------------- patch bridge ---

enum RustSurfacePatchOutcome {
    case failed
    case success(SurfacePatch.Mesh?)
}

enum RustSurfacePatchCenterOutcome {
    case failed
    case success(SIMD2<Float>?)
}

enum RustSurfacePatchBridge {
    /// `SurfacePatch.init` validation and anchor center: `success(nil)` is a
    /// valid nil initializer result, not an error.
    static func center(
        pose: SurfacePose,
        vertices: [String: [SIMD3<Float>]],
        projection: RenderProjectionContract
    ) -> RustSurfacePatchCenterOutcome {
        rustSurfacePrepareDebugMath()
        var poseC = rustSurfacePoseToC(pose)
        let poseBytes = rustSurfaceStringBytes(pose.grip.partID)
        let points = vertices[pose.grip.partID] ?? []
        var xyz = [Float]()
        xyz.reserveCapacity(points.count * 3)
        for v in points { xyz.append(v.x); xyz.append(v.y); xyz.append(v.z) }
        var valid: Int32 = 0
        var centerX: Float = 0
        var centerY: Float = 0
        let status: Int32 = withUnsafePointer(to: &poseC) { posePtr in
            withOptionalBytes(poseBytes) { poseID, poseIDLen in
                xyz.withUnsafeBufferPointer { xyzPtr in
                    castor_surface_patch_anchor(
                        posePtr, poseID, poseIDLen,
                        xyzPtr.baseAddress, xyz.count,
                        projection.imageSize.x, projection.imageSize.y,
                        &valid, &centerX, &centerY)
                }
            }
        }
        guard status == 0 else { return .failed }
        return .success(valid != 0 ? SIMD2(centerX, centerY) : nil)
    }

    static func deform(
        pose: SurfacePose,
        center: SIMD2<Float>,
        radius: Float,
        projection: RenderProjectionContract,
        partID: String,
        vertices: [SIMD3<Float>],
        uvs: [SIMD2<Float>],
        indices: [UInt32]
    ) -> RustSurfacePatchOutcome {
        rustSurfacePrepareDebugMath()
        var poseC = rustSurfacePoseToC(pose)
        let poseBytes = rustSurfaceStringBytes(pose.grip.partID)
        let partBytes = rustSurfaceStringBytes(partID)
        var xyz = [Float]()
        xyz.reserveCapacity(vertices.count * 3)
        for v in vertices { xyz.append(v.x); xyz.append(v.y); xyz.append(v.z) }
        var uvFlat = [Float]()
        uvFlat.reserveCapacity(uvs.count * 2)
        for uv in uvs { uvFlat.append(uv.x); uvFlat.append(uv.y) }

        var out = CastorSurfacePatchMesh()
        let status: Int32 = withUnsafePointer(to: &poseC) { posePtr in
            withOptionalBytes(poseBytes) { poseID, poseIDLen in
                withOptionalBytes(partBytes) { partPtr, partLen in
                    xyz.withUnsafeBufferPointer { xyzPtr in
                        uvFlat.withUnsafeBufferPointer { uvPtr in
                            indices.withUnsafeBufferPointer { idxPtr in
                                castor_surface_patch_deform(
                                    posePtr, poseID, poseIDLen,
                                    center.x, center.y, radius,
                                    projection.imageSize.x, projection.imageSize.y,
                                    partPtr, partLen,
                                    xyzPtr.baseAddress, xyz.count,
                                    uvPtr.baseAddress, uvFlat.count,
                                    idxPtr.baseAddress, indices.count,
                                    &out)
                            }
                        }
                    }
                }
            }
        }
        guard status == 0 else { return .failed }
        defer { castor_surface_patch_mesh_free(&out) }
        guard out.present != 0 else { return .success(nil) }
        let positionFloats = out.position_count
        let uvFloats = out.uv_count
        let lightCount = out.light_count
        guard positionFloats % 3 == 0, uvFloats % 2 == 0,
              positionFloats / 3 == uvFloats / 2, lightCount == positionFloats / 3,
              qualityPointer(out.positions, positionFloats),
              qualityPointer(out.uvs, uvFloats),
              qualityPointer(out.light, lightCount),
              qualityPointer(out.indices, out.index_count) else {
            return .failed
        }
        let vertexCount = positionFloats / 3
        var positions = [SIMD3<Float>]()
        positions.reserveCapacity(vertexCount)
        if let base = out.positions {
            for i in 0..<vertexCount {
                positions.append(SIMD3(base[i * 3], base[i * 3 + 1], base[i * 3 + 2]))
            }
        }
        var parsedUVs = [SIMD2<Float>]()
        parsedUVs.reserveCapacity(vertexCount)
        if let base = out.uvs {
            for i in 0..<vertexCount {
                parsedUVs.append(SIMD2(base[i * 2], base[i * 2 + 1]))
            }
        }
        var parsedLight = [Float]()
        parsedLight.reserveCapacity(lightCount)
        if let base = out.light, lightCount > 0 {
            parsedLight.append(contentsOf: UnsafeBufferPointer(start: base, count: lightCount))
        }
        var parsedIndices = [UInt32]()
        parsedIndices.reserveCapacity(out.index_count)
        if let base = out.indices, out.index_count > 0 {
            parsedIndices.append(contentsOf: UnsafeBufferPointer(start: base, count: out.index_count))
        }
        return .success(SurfacePatch.Mesh(
            positions: positions, uvs: parsedUVs, indices: parsedIndices, light: parsedLight, usesRust: true))
    }

    static func unproject(
        pose: SurfacePose,
        center: SIMD2<Float>,
        radius: Float,
        projection: RenderProjectionContract,
        point: SIMD2<Float>
    ) -> SIMD2<Float>? {
        rustSurfacePrepareDebugMath()
        var poseC = rustSurfacePoseToC(pose)
        let poseBytes = rustSurfaceStringBytes(pose.grip.partID)
        var outX: Float = 0
        var outY: Float = 0
        let status: Int32 = withUnsafePointer(to: &poseC) { posePtr in
            withOptionalBytes(poseBytes) { poseID, poseIDLen in
                castor_surface_patch_unproject(
                    posePtr, poseID, poseIDLen,
                    center.x, center.y, radius,
                    projection.imageSize.x, projection.imageSize.y,
                    point.x, point.y, &outX, &outY)
            }
        }
        guard status == 0 else { return nil }
        return SIMD2(outX, outY)
    }
}

private func qualityPointer<T>(_ pointer: UnsafeMutablePointer<T>?, _ count: Int) -> Bool {
    count == 0 || pointer != nil
}

// ------------------------------------------------- motion state ---

struct RustSurfaceInteractionState {
    var raw: CastorSurfaceInteractionState

    init?() {
        rustSurfacePrepareDebugMath()
        var state = CastorSurfaceInteractionState()
        guard castor_surface_interaction_init(&state) == 0 else { return nil }
        raw = state
    }

    mutating func begin(_ contact: SurfaceGrip?) -> Bool {
        var state = raw
        let status: Int32
        if let contact {
            var c = rustSurfaceGripToC(contact)
            status = withUnsafePointer(to: &c) { pointer in
                castor_surface_interaction_begin(&state, pointer)
            }
        } else {
            status = castor_surface_interaction_begin(&state, nil)
        }
        guard status == 0 else { return false }
        raw = state
        return true
    }

    mutating func move(to point: SIMD2<Float>) -> Bool {
        var state = raw
        guard castor_surface_interaction_move(&state, point.x, point.y) == 0 else { return false }
        raw = state
        return true
    }

    mutating func end() -> Bool {
        var state = raw
        guard castor_surface_interaction_end(&state) == 0 else { return false }
        raw = state
        return true
    }

    mutating func update(at now: Double) -> CastorSurfacePoseResult? {
        var state = raw
        var result = CastorSurfacePoseResult()
        guard castor_surface_interaction_update(&state, now, &result) == 0 else { return nil }
        raw = state
        return result
    }
}

// ------------------------------------------------- posture bridge ---

enum RustSurfacePostureBridge {
    static let slots: [ParameterID] = [
        .angleX, .angleY, .angleZ, .bodyAngleX, .bodyAngleZ, .bodyY,
        .shoulderY, .armLeftAngle, .armRightAngle,
    ]

    static func apply(pose: SurfacePose, values: inout [ParameterID: Float]) -> Bool {
        rustSurfacePrepareDebugMath()
        var slotValues = [Float](repeating: 0, count: slots.count)
        var slotPresent = [UInt8](repeating: 0, count: slots.count)
        for (index, id) in slots.enumerated() {
            if let value = values[id] {
                slotValues[index] = value
                slotPresent[index] = 1
            }
        }
        var grip = rustSurfaceGripToC(pose.grip)
        let partBytes = rustSurfaceStringBytes(pose.grip.partID)
        let status: Int32 = withUnsafePointer(to: &grip) { gripPtr in
            withOptionalBytes(partBytes) { partPtr, partLen in
                slotValues.withUnsafeMutableBufferPointer { valuePtr in
                    slotPresent.withUnsafeMutableBufferPointer { presentPtr in
                        castor_surface_apply_posture(
                            gripPtr, partPtr, partLen,
                            pose.translation.x, pose.translation.y,
                            valuePtr.baseAddress, presentPtr.baseAddress, slots.count)
                    }
                }
            }
        }
        guard status == 0 else { return false }
        for (index, id) in slots.enumerated() where slotPresent[index] != 0 {
            values[id] = slotValues[index]
        }
        return true
    }
}

// ------------------------------------------------- cloth bridge ---

private final class SurfaceCoversBox {
    let rig: AvatarRig
    let covers: (AvatarPart, SIMD2<Float>) -> Bool
    init(rig: AvatarRig, covers: @escaping (AvatarPart, SIMD2<Float>) -> Bool) {
        self.rig = rig
        self.covers = covers
    }
}

private let surfaceCoversCallback: @convention(c) (
    UnsafeMutableRawPointer?, Int, Float, Float
) -> UInt8 = { context, partIndex, x, y in
    guard let context else { return 0 }
    let box = Unmanaged<SurfaceCoversBox>.fromOpaque(context).takeUnretainedValue()
    guard partIndex >= 0, partIndex < box.rig.parts.count else { return 0 }
    return box.covers(box.rig.parts[partIndex], SIMD2(x, y)) ? 1 : 0
}

enum RustSurfaceClothOutcome {
    case failed
    case success(ClothGrip?)
}

enum RustClothGripBridge {
    static func grab(
        rig: AvatarRig,
        point: SIMD2<Float>,
        covers: @escaping (AvatarPart, SIMD2<Float>) -> Bool
    ) -> RustSurfaceClothOutcome {
        rustSurfacePrepareDebugMath()
        let rigData = RustSurfaceRigData(rig: rig)
        let box = SurfaceCoversBox(rig: rig, covers: covers)
        let context = Unmanaged.passRetained(box).toOpaque()
        defer { Unmanaged<SurfaceCoversBox>.fromOpaque(context).release() }
        var output = CastorClothGrip()
        var failed = false
        let names = rigData.parameterNames
        let handled: Void? = rigData.withHandle { handle in
            let status = castor_surface_cloth_grip_grab(
                handle, point.x, point.y, surfaceCoversCallback, context, &output)
            if status != 0 {
                failed = true
                return
            }
            if output.found == 0 {
                return
            }
            guard output.part_index >= 0, Int(output.part_index) < rig.parts.count,
                  output.grab >= 0, Int(output.grab) < names.count,
                  output.grab_y >= 0, Int(output.grab_y) < names.count,
                  output.pull >= 0, Int(output.pull) < names.count,
                  output.pull_x >= 0, Int(output.pull_x) < names.count,
                  output.pull_y >= 0, Int(output.pull_y) < names.count else {
                failed = true
                return
            }
            failed = false
        }
        if handled == nil { failed = true }
        if failed { return .failed }
        guard output.found != 0 else { return .success(nil) }
        let part = rig.parts[Int(output.part_index)]
        let grip = ClothGrip(
            partID: part.id,
            grab: names[Int(output.grab)],
            grabY: names[Int(output.grab_y)],
            pull: names[Int(output.pull)],
            pullX: names[Int(output.pull_x)],
            pullY: names[Int(output.pull_y)],
            grabValue: SIMD2(output.grab_value_x, output.grab_value_y),
            start: SIMD2(output.start_x, output.start_y),
            reach: SIMD2(output.reach_x, output.reach_y),
            usesRust: true)
        return .success(grip)
    }
}
#endif
