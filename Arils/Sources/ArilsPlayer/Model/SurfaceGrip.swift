import Foundation
#if canImport(simd)
import simd
#endif
import ArilsCore

/// A point on a *displayed* triangle. This works even on archives that predate
/// the cut-out skirt and sleeve layers. ClothPinch channels remain available
/// to clips that animate those layers explicitly.
public struct SurfaceGrip: Sendable {
    public let partID: String
    public let kind: PartKind
    public let start: SIMD2<Float>
    public let edge: Float
    public let radius: Float
    /// A hit can move the skeleton without stretching the drawing.
    enum Response: Sendable { case head, support, fabric, hair }
    let response: Response
    var usesPatch: Bool { response != .head && response != .support }

    var softness: Float {
        switch response {
        case .hair: return 0.46
        case .head, .support, .fabric: return 1
        }
    }
    let triangle: SIMD3<Int32>
    let weights: SIMD3<Float>

    func anchor(in vertices: [String: [SIMD3<Float>]], projection: RenderProjectionContract) -> SIMD2<Float>? {
        guard let points = vertices[partID] else { return nil }
        var result = SIMD2<Float>.zero
        for i in 0..<3 {
            let index = Int(triangle[i])
            guard points.indices.contains(index) else { return nil }
            let p = projection.project(points[index])
            result += SIMD2(p.x, p.y) * weights[i]
        }
        return result
    }

    public var onHead: Bool { response == .head }

    /// The arm mask can include the shirt or belt. Estimate the attached
    /// region from the body *under* that mask, even on an older saved rig.
    /// Work in the source image, before any head turn or body lean.
    private static func torsoClearance(body: AvatarPart, head: AvatarPart, rest: SIMD2<Float>,
                                       split: Bool, alpha: (String, SIMD2<Float>) -> Float) -> Float {
        let h = Float(body.rect.height), w = Float(body.rect.width)
        let neck = Float(head.rect.maxY), headX = Float(head.rect.midX)
        let waist = min(Float(body.rect.maxY),
                        neck + max(0.27 * (Float(body.rect.maxY) - neck), 0.75 * Float(head.rect.height)))
        let dy = max(0, rest.y - waist)
        // Without a separate sleeve the silhouette includes the arms too.
        var center = headX
        var halfWidth = max(0.145 * h, 0.48 * Float(head.rect.width))
        if split && dy < 0.15 * h {
            let row = (min(waist, rest.y) - Float(body.rect.minY)) / h
            var xs = [Float]()
            for col in 0..<80 {
                let u = (Float(col) + 0.5) / 80
                let x = Float(body.rect.minX) + u * w
                guard abs(x - headX) < 1.5 * halfWidth else { continue }
                // Ignore stray threads and small gaps in the cutout.
                var covered = 0
                for v in [row - 0.02, row, row + 0.02] where v >= 0 && v <= 1 {
                    if alpha(body.id, SIMD2(u, v)) > 0.35 { covered += 1 }
                }
                if covered >= 2 { xs.append(x) }
            }
            if xs.count >= 6 {
                let left = xs[xs.count / 20], right = xs[xs.count - 1 - xs.count / 20]
                let mid = (left + right) * 0.5
                // Never follow a disconnected island far from the neck.
                if abs(mid - headX) < 0.07 * h {
                    center = mid
                    halfWidth = max(0.085 * h, (right - left) * 0.5 + 0.018 * h)
                }
            }
        }
        return simd_length(SIMD2(max(0, abs(rest.x - center) - halfWidth), dy))
    }

    /// Classify the point in rest space so posture and pointer travel cannot
    /// change its response halfway through a gesture. Limit the radius before
    /// tessellation, keeping a smooth falloff near protected silhouettes.
    private static func response(rig: AvatarRig, part: AvatarPart, rest: SIMD2<Float>,
                                 freedom: Float?, radius: inout Float,
                                 alpha: (String, SIMD2<Float>) -> Float) -> Response {
        switch part.kind {
        case .head, .eyeLeft, .eyeRight, .mouth, .hairFront: return .head
        case .hairBack: return .hair
        case .body, .accessory: break
        }
        if part.id == "neckSeam" { return .support }
        if let freedom {
            // The rig pins the shoulder, cuff, waist and leg overlap.
            if freedom <= 0.08 { return .support }
            radius *= 0.48 + 0.52 * freedom
        }
        guard let body = rig.firstPart(ofKind: .body), let head = rig.firstPart(ofKind: .head),
              body.rect.height > 0, body.rect.width > 0 else { return .fabric }
        let h = Float(body.rect.height), w = Float(body.rect.width)
        let y = (rest.y - Float(body.rect.minY)) / h
        let neck = (Float(head.rect.maxY) - Float(body.rect.minY)) / h
        let belowNeck = y - neck
        if belowNeck < (freedom == nil ? 0.085 : 0.035) { return .support }
        let torso = torsoClearance(body: body, head: head, rest: rest, split: freedom != nil, alpha: alpha)
        if torso < max(2, 0.012 * h) { return .support }
        // Keep a nearby pinch clear of the torso even after projection.
        radius = min(radius, belowNeck * h, 0.9 * torso)

        // Old archives bake legs and trailing fabric into the same layer.
        // Estimate the support area from the foot silhouette, not the canvas
        // centre. The median tolerates isolated tips of a long train.
        if neck < 0.52, y > 0.42 {
            let hips = neck + (1 - neck) * 0.42
            var feet = [Float]()
            for row in [Float(0.96), 0.925, 0.89] {
                for col in 0..<80 {
                    let u = (Float(col) + 0.5) / 80
                    if alpha(body.id, SIMD2(u, row)) > 0.35 {
                        feet.append(Float(body.rect.minX) + u * w)
                    }
                }
            }
            feet.sort()
            let footX = feet.isEmpty ? Float(body.rect.midX) : feet[feet.count / 2]
            let progress = min(1, max(0, (y - hips) / max(0.01, 0.91 - hips)))
            let axis = footX + (Float(head.rect.midX) - footX) * (1 - progress) * 0.55
            var halfWidth = 0.093 * h
            if feet.count >= 6 {
                let spread = feet[feet.count * 9 / 10] - feet[feet.count / 10]
                halfWidth = min(0.15 * h, max(halfWidth, spread * 0.5 + 0.018 * h))
            }
            let horizontal = max(0, abs(rest.x - axis) - halfWidth)
            let vertical = max(0, hips - y) * h
            let clearance = simd_length(SIMD2(horizontal, vertical))
            if clearance < 0.018 * h {
                // A free garment layer can genuinely cover a leg.
                if (freedom ?? 0) < 0.35 { return .support }
                radius = min(radius, 0.055 * h)
            } else {
                radius = min(radius, clearance + 0.012 * h)
            }
        }
        return .fabric
    }

    /// Alpha is sampled in texture UVs, without applying blink or layer opacity.
    public static func hit(rig: AvatarRig, vertices: [String: [SIMD3<Float>]],
                           parameters: [ParameterID: Float], pose: SurfacePose?,
                           at point: SIMD2<Float>, alpha: (String, SIMD2<Float>) -> Float) -> SurfaceGrip? {
        guard point.x.isFinite, point.y.isFinite else { return nil }
        let projection = RenderProjectionContract(imageWidth: rig.imageWidth, imageHeight: rig.imageHeight)
        let patch = pose.flatMap { SurfacePatch(pose: $0, vertices: vertices, projection: projection) }
        let unwarped = patch?.unproject(point) ?? point
        let usesDepth = rig.parts.contains { $0.mesh.depths.contains { abs($0) > 0.0001 } }
        var best: (part: AvatarPart, uv: SIMD2<Float>, tri: SIMD3<Int32>, w: SIMD3<Float>)?
        var nearest = Float.infinity
        func cross(_ a: SIMD2<Float>, _ b: SIMD2<Float>) -> Float { a.x * b.y - a.y * b.x }
        for (order, part) in rig.partsInDrawOrder.enumerated() {
            let opacity = BlinkFade.opacity(base: part.opacity, parameter: BlinkFade.parameter(for: part),
                                            parameters: parameters)
            guard opacity > 0.01, let verts = vertices[part.id], verts.count == part.mesh.uvs.count else { continue }
            let p = patch?.affects(part.id) == true ? unwarped : point
            let bias = projection.zBias(forDrawOrderIndex: order)
            let screen = verts.map { projection.project($0, zBias: bias) }
            let indices = part.mesh.indices, uv = part.mesh.uvs
            for t in stride(from: 2, to: indices.count, by: 3) {
                let i = Int(indices[t-2]), j = Int(indices[t-1]), k = Int(indices[t])
                guard max(i, j, k) < screen.count else { continue }
                let a = screen[i], b = screen[j], c = screen[k]
                let ab = SIMD2(b.x - a.x, b.y - a.y), ac = SIMD2(c.x - a.x, c.y - a.y)
                let ap = p - SIMD2(a.x, a.y)
                let det = cross(ab, ac)
                guard abs(det) > 1e-6 else { continue }
                let v = cross(ap, ac) / det, w = cross(ab, ap) / det, u = 1 - v - w
                guard min(u, v, w) >= -0.00001 else { continue }
                let z = usesDepth ? a.z * u + b.z * v + c.z * w : -Float(order)
                guard z <= nearest else { continue }
                let coord = uv[i] * u + uv[j] * v + uv[k] * w
                guard coord.x.isFinite, coord.y.isFinite, alpha(part.id, coord) * opacity > 0.03 else { continue }
                nearest = z
                best = (part, coord, SIMD3(Int32(i), Int32(j), Int32(k)), SIMD3(u, v, w))
            }
        }
        guard let (part, uv, tri, weights) = best else { return nil }
        let size = SIMD2(Float(part.rect.width), Float(part.rect.height))
        guard size.x > 0, size.y > 0 else { return nil }
        // Probe the actual outline, not the bounding box. Two consecutive
        // uncovered samples reject isolated pinholes in a segmentation mask.
        let height = Float(rig.firstPart(ofKind: .body)?.rect.height ?? CGFloat(rig.imageHeight))
        let radius = max(4, min(Float(rig.imageWidth) * 0.29, height * 0.145))
        let band = radius * 0.36
        var distance = band
        for n in 0..<16 {
            let angle = Float(n) * .pi / 8
            let step = SIMD2(cos(angle), sin(angle)) * (band / 10) / size
            var gap = false
            for i in 1...11 {
                let q = uv + step * Float(i)
                let outside = min(q.x, q.y) < 0 || max(q.x, q.y) > 1 || alpha(part.id, q) < 0.16
                if gap && outside {
                    distance = min(distance, Float(i - 1) * band / 10)
                    break
                }
                gap = outside
            }
        }
        let proximity = min(1, (1 - distance / band) * 1.2)
        let edge = proximity * proximity * (3 - 2 * proximity)
        var rest = SIMD2<Float>.zero
        guard part.mesh.vertices.count == part.mesh.uvs.count else { return nil }
        for i in 0..<3 { rest += weights[i] * part.mesh.vertices[Int(tri[i])] }
        var freedom: Float?
        for operation in part.deformations {
            guard case .clothPinch(let pinch) = operation,
                  pinch.freedom.count == part.mesh.vertexCount else { continue }
            var f: Float = 0
            for i in 0..<3 { f += weights[i] * pinch.freedom[Int(tri[i])] }
            if f.isFinite { freedom = min(1, max(0, f)) }
        }
        var reach = radius * (0.76 + 0.24 * edge)
        let response = response(rig: rig, part: part, rest: rest, freedom: freedom,
                                radius: &reach, alpha: alpha)
        return SurfaceGrip(partID: part.id, kind: part.kind, start: point, edge: edge,
                           radius: max(1, reach), response: response,
                           triangle: tri, weights: weights)
    }
}

/// Transient motion snapshot. No changes to the rig, textures or saved parameters.
public struct SurfacePose: Sendable {
    public let grip: SurfaceGrip
    public let translation: SIMD2<Float>
    public let depth: Float
    public let drape: SIMD2<Float>

    /// Use the rig's foot and neck pivots on both rendering paths.
    public func applyPosture(to values: inout [ParameterID: Float]) {
        func add(_ id: ParameterID, _ delta: Float) {
            guard let descriptor = StandardParameters.descriptor(for: id) else { return }
            values[id] = descriptor.clamp((values[id] ?? descriptor.defaultValue) + delta)
        }
        switch grip.response {
        case .head:
            add(.angleZ, translation.x * 4)
            add(.bodyY, -translation.y * 0.5)
        case .support:
            add(.bodyAngleZ, translation.x * 7)
            add(.bodyY, -translation.y * 0.85)
        case .fabric, .hair:
            add(.bodyAngleZ, translation.x * 2.1)
        }
    }
}

/// The held point follows the pointer. A second, less damped mass below it
/// is loaded by gravity as cloth lifts off the resting surface. At release
/// the point also falls until tension returns it to the authored rest pose.
public struct SurfaceInteraction: Sendable {
    public private(set) var pose: SurfacePose?
    public private(set) var held: SurfaceGrip?
    private var grip: SurfaceGrip?
    private var hand = SIMD2<Float>.zero
    private var pin = SpringDamper2()
    private var lift = SpringDamper()
    private var skirt = SpringDamper2(frequency: 2.45, dampingRatio: 0.48)
    private var time: Double?

    public init() {}

    public mutating func begin(_ contact: SurfaceGrip?) {
        guard let contact else { end(); return }
        // A new press cannot inherit another limb's velocity.
        pin.snap(to: .zero)
        lift.snap(to: 0)
        skirt.snap(to: .zero)
        hand = .zero
        grip = contact
        held = contact
        pose = nil
    }

    public mutating func move(to point: SIMD2<Float>) {
        guard let held, point.x.isFinite, point.y.isFinite else { return }
        let d = (point - held.start) / held.radius
        let length = simd_length(d)
        guard length.isFinite else { return }
        // A stationary click, including subpixel pointer jitter, has no load.
        hand = d * (max(0, min(2, length - 0.012)) / max(length, 1e-6))
    }

    public mutating func end() {
        held = nil
        hand = .zero
    }

    public mutating func update(at now: Double) {
        guard now.isFinite else { return }
        let dt = Float(min(0.25, max(0, now - (time ?? now - 1/60))))
        time = now
        guard let grip else { return }
        let edge = grip.edge
        let lateral = grip.usesPatch
            ? SIMD2(0.09 + 0.33 * edge, 0.085 + 0.22 * edge)
            : SIMD2<Float>(0.38, 0.32)
        let d = hand / lateral
        // Follow short drags almost one-to-one along a free edge. Limit
        // travel smoothly before the compressed side can turn inside out.
        let stretch = simd_length_squared(d)
        let target = grip.softness * hand / sqrt(sqrt(1 + stretch * stretch))
        let tension = tanh(simd_length(hand) * 2.7) * grip.softness
        let depth = grip.usesPatch ? tension * (0.40 - 0.31 * edge) : 0
        let holding = held != nil
        pin.frequency = holding ? 6.6 : 2.9
        pin.dampingRatio = holding ? 0.92 : (grip.usesPatch ? 0.46 : 0.82)
        lift.frequency = holding ? 5.8 : 3.6
        lift.dampingRatio = holding ? 0.9 : 0.62
        // Integrate the two masses together. Gravity is in radii/s² and
        // applied as the equivalent spring equilibrium shift g / omega².
        var remaining = dt
        while remaining > 0 {
            let h = min(remaining, 1/120)
            remaining -= h
            let load = min(1, 2.4 * simd_length(pin.value) + 2.7 * max(0, lift.value))
            let gravity: Float = grip.usesPatch ? 24 * load : 0
            let drop = holding ? 0 : gravity / pow(2 * .pi * pin.frequency, 2)
            pin.step(toward: target + SIMD2(0, drop), deltaTime: h)
            lift.step(toward: depth, deltaTime: h)
            let sag = gravity / pow(2 * .pi * skirt.frequency, 2)
            if grip.usesPatch {
                skirt.step(toward: pin.value + SIMD2(0, sag), deltaTime: h)
            } else {
                skirt.snap(to: pin.value)
            }
        }
        let offset = pin.value * min(1, 0.425 / max(1e-6, simd_length(pin.value)))
        let trail = skirt.value - offset
        let drape = trail * min(1, 0.115 / max(1e-6, simd_length(trail)))
        let active = simd_length(offset) + abs(lift.value) + simd_length(drape) > 0.0006
            || simd_length(pin.velocity) + abs(lift.velocity) + simd_length(skirt.velocity) > 0.012
        pose = active ? SurfacePose(grip: grip, translation: offset, depth: max(0, min(0.4, lift.value)),
                                    drape: drape) : nil
        if !active && !holding { self.grip = nil }
    }
}
