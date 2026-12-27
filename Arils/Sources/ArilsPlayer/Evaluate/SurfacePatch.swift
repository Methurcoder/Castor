import Foundation
#if canImport(simd)
import simd
#endif
import ArilsCore

/// A small 3D patch on one deformable layer in projected image coordinates.
public struct SurfacePatch {
    public struct Mesh {
        public let positions: [SIMD3<Float>]
        public let uvs: [SIMD2<Float>]
        public let indices: [UInt32]
        public let light: [Float]
        /// True when this mesh was computed by the Rust core (`surfacePatch`).
        public let usesRust: Bool

        init(positions: [SIMD3<Float>], uvs: [SIMD2<Float>], indices: [UInt32], light: [Float],
             usesRust: Bool) {
            self.positions = positions
            self.uvs = uvs
            self.indices = indices
            self.light = light
            self.usesRust = usesRust
        }
    }

    let center: SIMD2<Float>
    let radius: Float
    let pose: SurfacePose
    let projection: RenderProjectionContract
    /// Whether this patch was created on the Rust backend.
    public let usesRust: Bool
    private let backend: CoreBackend

    public init?(pose: SurfacePose, vertices: [String: [SIMD3<Float>]], projection: RenderProjectionContract,
                 backend: CoreBackend = .automatic) {
        var centerValue: SIMD2<Float>?
        var rustSelected = false
        #if CASTOR_RUST_CORE
        if backend.runsRust(.surfacePatch) {
            #if DEBUG
            let forcedFailure = RustSurfaceTestHooks.consumePatchOperation()
            #else
            let forcedFailure = false
            #endif
            if forcedFailure {
                RustCoreActivity.recordFallback(.surfacePatch)
            } else {
                switch RustSurfacePatchBridge.center(pose: pose, vertices: vertices, projection: projection) {
                case let .success(center):
                    RustCoreActivity.recordRust(.surfacePatch)
                    rustSelected = true
                    guard let center else { return nil }
                    centerValue = center
                case .failed:
                    RustCoreActivity.recordFallback(.surfacePatch)
                }
            }
        }
        #endif
        if centerValue == nil {
            guard pose.grip.usesPatch, let center = pose.grip.anchor(in: vertices, projection: projection),
                  center.x.isFinite, center.y.isFinite, projection.cameraDistance > 0 else { return nil }
            centerValue = center
        }
        guard let center = centerValue else { return nil }
        self.center = center
        self.projection = projection
        self.pose = pose
        radius = pose.grip.radius
        self.backend = backend
        self.usesRust = rustSelected
    }

    /// A sleeve cannot reshape the face, the other sleeve or the body underneath.
    func affects(_ partID: String) -> Bool { partID == pose.grip.partID }

    // Normalized distances. The zero slope at the rim keeps the surrounding
    // mesh pinned. The tail starts below the pinch, leaving the held point fixed.
    func motion(_ p: SIMD2<Float>) -> SIMD2<Float> {
        let r2 = simd_length_squared(p)
        guard r2 < 1 else { return .zero }
        let a = 1 - r2
        // A sideways pull tensions a fan of fabric back toward the seam.
        // Taper across the pull, leaving the along-pull gradient bounded.
        let motion = pose.translation
        let lateral = (p.y * motion.x - p.x * motion.y) / max(0.04, simd_length(motion))
        let taper = 1 - 0.94 * pose.grip.edge * (sqrt(lateral * lateral + 0.0036) - 0.06)
        let weight = a * a * a
        let gather = p * (pose.depth * 0.87)
        let tail = max(0, p.y)
        let sag = pose.drape * (tail * tail * 6 * a * a)
        return (motion * taper - gather) * weight + sag
    }

    func unproject(_ point: SIMD2<Float>) -> SIMD2<Float> {
        #if CASTOR_RUST_CORE
        if usesRust {
            #if DEBUG
            let forcedFailure = RustSurfaceTestHooks.consumePatchOperation()
            #else
            let forcedFailure = false
            #endif
            if !forcedFailure,
               let result = RustSurfacePatchBridge.unproject(pose: pose, center: center, radius: radius,
                                                             projection: projection, point: point) {
                RustCoreActivity.recordRust(.surfacePatch)
                return result
            }
            RustCoreActivity.recordFallback(.surfacePatch)
        }
        #endif
        let q = (point - center) / radius
        var x = q
        // Invert the bounded, smooth warp on a second press during recoil.
        for _ in 0..<14 { x = q - motion(x) }
        return center + x * radius
    }

    /// A raised, gathered cone. Folds turn with tension, and bend with the
    /// lagging mass below the pinch. Normals modulate the original art gently.
    func height(_ p: SIMD2<Float>) -> Float {
        let r2 = simd_length_squared(p)
        guard r2 < 1 else { return 0 }
        let r = sqrt(r2)
        let a = 1 - r2
        let falloff = a * a * a
        let slope = sqrt(r2 + 0.0064) - 0.08
        if pose.grip.response != .fabric { return pose.depth * falloff }
        let angle = atan2(p.y, p.x - pose.drape.x * max(0, p.y))
        let folds = sin(6 * angle + 1.4 * r + pose.translation.x * 2) + 0.44 * cos(9 * angle - r)
        let ripples = (0.25 + 0.15 * max(0, p.y)) * r2 * folds / (0.18 + r)
        return pose.depth * falloff * (1 / (1 + 2.3 * slope) + ripples)
    }

    func shade(_ p: SIMD2<Float>) -> Float {
        let dx = SIMD2<Float>(0.022, 0), dy = SIMD2<Float>(0, 0.022)
        let gx = (height(p + dx) - height(p - dx)) / 0.044
        let gy = (height(p + dy) - height(p - dy)) / 0.044
        let lit = (0.20 * gx + 0.29 * gy + 0.23) / sqrt(1 + gx * gx + gy * gy)
        let tip = 0.22 * pose.depth * exp(-simd_length_squared(p) * 64)
        return max(0.68, min(1.21, 0.77 + lit + tip))
    }

    /// Refine long edges just around the hand. Shared midpoint indices and
    /// an edge-only split criterion avoid cracks at changes of resolution.
    /// Work is bounded even for unusual, overlapping user meshes.
    public func deform(_ vertices: [SIMD3<Float>], partID: String,
                       uvs: [SIMD2<Float>], indices: [UInt32]) -> Mesh? {
        #if CASTOR_RUST_CORE
        if usesRust {
            #if DEBUG
            let forcedFailure = RustSurfaceTestHooks.consumePatchOperation()
            #else
            let forcedFailure = false
            #endif
            if !forcedFailure {
                switch RustSurfacePatchBridge.deform(pose: pose, center: center, radius: radius,
                                                     projection: projection, partID: partID,
                                                     vertices: vertices, uvs: uvs, indices: indices) {
                case let .success(mesh):
                    RustCoreActivity.recordRust(.surfacePatch)
                    return mesh
                case .failed:
                    break
                }
            }
            RustCoreActivity.recordFallback(.surfacePatch)
        }
        #endif
        guard affects(partID) else { return nil }
        guard !vertices.isEmpty, vertices.count == uvs.count else { return nil }
        var xy = [SIMD2<Float>]()
        var z = [Float]()
        var lo = SIMD2<Float>(repeating: .infinity), hi = -lo
        for v in vertices {
            let projected = projection.project(v)
            let p = (SIMD2(projected.x, projected.y) - center) / radius
            guard p.x.isFinite, p.y.isFinite, v.z.isFinite else { return nil }
            xy.append(p)
            z.append(v.z)
            lo = SIMD2(min(lo.x, p.x), min(lo.y, p.y))
            hi = SIMD2(max(hi.x, p.x), max(hi.y, p.y))
        }
        guard max(lo.x, lo.y) < 1, min(hi.x, hi.y) > -1 else { return nil }
        var uv = uvs
        var edges = [UInt64: Int]()
        var triangles = [UInt32]()
        let limit = vertices.count + 8192
        // A circle enclosing each edge must touch the patch. This also
        // catches a single large triangle covering the entire contact.
        func score(_ a: Int, _ b: Int) -> Float {
            let d2 = simd_distance_squared(xy[a], xy[b])
            guard d2 > 0.0064 else { return 0 }
            let mid2 = simd_length_squared((xy[a] + xy[b]) * 0.5)
            guard mid2 < 2 + d2 * 0.5 else { return 0 }
            let spacing: Float = mid2 < 0.18 ? 0.08 : (mid2 < 0.64 ? 0.115 : 0.175)
            return d2 > spacing * spacing ? d2 : 0
        }
        func refine(_ a: Int, _ b: Int, _ c: Int, _ level: Int) {
            let ab = score(a, b), bc = score(b, c), ca = score(c, a)
            let longest = max(ab, bc, ca)
            if longest > 0, level < 24, xy.count < limit {
                let (i, j, k) = longest == ab ? (a, b, c) : (longest == bc ? (b, c, a) : (c, a, b))
                let key = UInt64(min(i, j)) << 32 | UInt64(max(i, j))
                let m: Int
                if let existing = edges[key] {
                    m = existing
                } else {
                    m = xy.count
                    edges[key] = m
                    xy.append((xy[i] + xy[j]) * 0.5)
                    z.append((z[i] + z[j]) * 0.5)
                    uv.append((uv[i] + uv[j]) * 0.5)
                }
                refine(i, m, k, level + 1)
                refine(m, j, k, level + 1)
            } else {
                triangles.append(UInt32(a))
                triangles.append(UInt32(b))
                triangles.append(UInt32(c))
            }
        }
        for t in stride(from: 2, to: indices.count, by: 3) {
            let a = Int(indices[t-2]), b = Int(indices[t-1]), c = Int(indices[t])
            guard max(a, b, c) < vertices.count else { return nil }
            refine(a, b, c, 0)
        }
        guard !triangles.isEmpty, xy.count < limit else { return nil }
        var positions = vertices
        var light = [Float](repeating: 1, count: xy.count)
        for i in xy.indices {
            let p = xy[i]
            let inside = simd_length_squared(p) < 1
            if !inside && i < vertices.count { continue }
            let target = center + (p + motion(p)) * radius
            let depth = z[i] + height(p) * radius
            // Undo projection once so the renderer projects the new 3D
            // point exactly onto the pin, including during a head turn.
            let distance = projection.cameraDistance
            let factor = max(RenderProjectionContract.minimumCameraDenominator, distance - depth) / distance
            let world = projection.center + (target - projection.center) * factor
            let vertex = SIMD3(world.x, world.y, depth)
            if i < vertices.count { positions[i] = vertex } else { positions.append(vertex) }
            if inside { light[i] = shade(p) }
        }
        return Mesh(positions: positions, uvs: uv, indices: triangles, light: light, usesRust: false)
    }
}
