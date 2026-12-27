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
    enum Response: Sendable, Equatable { case head, support, fabric, hair, limbLeft, limbRight }
    let response: Response
    /// True when the hit layer is a separated See-through garment/accessory/hair
    /// layer whose backing already exists on the layers behind it.
    let separated: Bool
    var usesPatch: Bool { response == .fabric || response == .hair }

    var softness: Float {
        switch response {
        case .hair: return 0.92
        case .head, .support, .fabric, .limbLeft, .limbRight: return 1
        }
    }
    let triangle: SIMD3<Int32>
    let weights: SIMD3<Float>
    /// True when this grip was produced by the Rust core (`surfaceGrip`).
    public let usesRust: Bool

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

    /// Separated See-through layers that hang free over inpainted backing on
    /// `body` or `head` and must not inherit single-body torso/leg exclusion.
    private static let freeAccessoryIDs: Set<String> = [
        "neckwearParts", "wingsParts", "tailParts", "objectsParts", "earwearParts",
    ]
    private static let armIDs: Set<String> = ["armLeftParts", "armRightParts"]

    private static func isSeparatedLayer(_ part: AvatarPart) -> Bool {
        if part.kind == .hairBack || part.kind == .hairFront { return true }
        if part.id == "hemParts" || armIDs.contains(part.id) || freeAccessoryIDs.contains(part.id) { return true }
        return part.kind == .accessory && part.id != "neckSeam" && part.id != "eyebrowParts"
    }

    private static func hasShoulderPivot(_ part: AvatarPart) -> Bool {
        let target: ParameterID = part.id == "armLeftParts" ? .armLeftAngle : .armRightAngle
        return part.deformations.contains { op in
            if case let .rotate(parameter, _, _) = op, parameter == target { return true }
            return false
        }
    }

    /// Classify the point in rest space so posture and pointer travel cannot
    /// change its response halfway through a gesture. Limit the radius before
    /// tessellation, keeping a smooth falloff near protected silhouettes.
    private static func response(rig: AvatarRig, part: AvatarPart, rest: SIMD2<Float>,
                                 freedom: Float?, hitAlpha: Float, radius: inout Float,
                                 alpha: (String, SIMD2<Float>) -> Float) -> Response {
        let baseRadius = radius
        switch part.kind {
        case .head, .eyeLeft, .eyeRight, .mouth:
            return .head
        case .hairFront:
            // Keep the central crown/forehead as a head-pat & head-tilt zone;
            // hanging side locks, lower bangs, and outer ribbons pull as hair,
            // revealing the See-through face/ears underneath.
            if let head = rig.firstPart(ofKind: .head), head.rect.width > 0, head.rect.height > 0 {
                let crownY = Float(head.rect.minY) + Float(head.rect.height) * 0.48
                let crownHalfW = Float(head.rect.width) * 0.36
                if rest.y < crownY && abs(rest.x - Float(head.rect.midX)) < crownHalfW {
                    return .head
                }
                radius = max(radius * 0.78, Float(head.rect.width) * 0.28)
            }
            return .hair
        case .hairBack:
            return .hair
        case .body, .accessory:
            break
        }
        if part.id == "eyebrowParts" { return .head }
        if part.id == "neckSeam" { return .support }

        // Independent See-through accessories (neckwear ribbons/ties, wings,
        // tails, hanging charms/objects, earrings): their backing is already on
        // the body/head underneath, so torso/leg boxes must not block them.
        if freeAccessoryIDs.contains(part.id) {
            if let freedom {
                if freedom <= 0.04 { return .support }
                radius = max(baseRadius * 0.55, radius * (0.62 + 0.38 * freedom))
            }
            return .fabric
        }

        guard let body = rig.firstPart(ofKind: .body), let head = rig.firstPart(ofKind: .head),
              body.rect.height > 0, body.rect.width > 0 else { return .fabric }
        let h = Float(body.rect.height), w = Float(body.rect.width)
        let y = (rest.y - Float(body.rect.minY)) / h
        let neck = (Float(head.rect.maxY) - Float(body.rect.minY)) / h
        let belowNeck = y - neck

        // See-through separated skirt / dress hem: `body` already carries the
        // inpainted legs underneath, so pulling the skirt reveals them instead
        // of stretching the legs. Keep only the top waist seam anchored (and
        // genuine sheer/bare-leg pins from the rig).
        if part.id == "hemParts" {
            let rectH = max(1, Float(part.rect.height))
            let belowWaist = rest.y - Float(part.rect.minY)
            // Account for the few transparent padding pixels at the top of the
            // hem texture so the actual waist seam stays pinned.
            let waistBand = max(6, min(rectH * 0.18, Float(head.rect.height) * 0.32))
            if belowWaist < waistBand && (freedom ?? 1) <= 0.08 { return .support }
            // Legacy See-through archives baked a near-zero freedom over hidden
            // thighs and upper skirts with long ribbons. If the hit pixel is
            // clearly opaque skirt well below the waist, keep it pullable.
            let effectiveFreedom: Float
            if let freedom {
                if freedom <= 0.08 {
                    let inUpperSkirt = belowWaist >= waistBand && y < neck + (1 - neck) * 0.68
                    if inUpperSkirt && hitAlpha > 0.72 {
                        effectiveFreedom = 0.62
                    } else {
                        return .support
                    }
                } else {
                    effectiveFreedom = freedom
                }
            } else {
                effectiveFreedom = 1
            }
            radius = max(baseRadius * 0.52, radius * (0.58 + 0.42 * effectiveFreedom))
            radius = min(radius, max(baseRadius * 0.45, belowWaist + waistBand * 0.5))
            return .fabric
        }

        // See-through separated arms / sleeves: `body` already has the torso
        // behind the arm. Guard only the narrow inner chest core (where a shirt
        // can bleed into the arm mask) and the top shoulder seam. Puffy sleeves
        // pull as fabric; firmer hand/wrist tips pivot smoothly from the
        // shoulder when the rig carries shoulder rotation.
        if armIDs.contains(part.id) {
            let rectH = max(1, Float(part.rect.height))
            let alongY = (rest.y - Float(part.rect.minY)) / rectH
            if belowNeck < 0.025 || alongY < 0.06 { return .support }

            // Narrow inner-chest guard so mislabelled chest pixels do not
            // rubber-stretch the bodice, while loose sleeves right beside the
            // torso stay fully pullable.
            let torso = torsoClearance(body: body, head: head, rest: rest, split: true, alpha: alpha)
            let waist = min(Float(body.rect.maxY),
                            Float(head.rect.maxY) + max(0.27 * (Float(body.rect.maxY) - Float(head.rect.maxY)),
                                                        0.75 * Float(head.rect.height)))
            if rest.y < waist && torso == 0 {
                // Verify the point is genuinely inside the inner chest core,
                // not just a sleeve grazing the outer torso edge.
                let bodyU = (rest.x - Float(body.rect.minX)) / w
                let bodyV = (rest.y - Float(body.rect.minY)) / h
                let innerCore = abs(rest.x - Float(head.rect.midX)) < max(0.062 * h, 0.30 * Float(head.rect.width))
                if innerCore && bodyU >= 0 && bodyU <= 1 && bodyV >= 0 && bodyV <= 1
                    && alpha(body.id, SIMD2(bodyU, bodyV)) > 0.5 {
                    return .support
                }
            }

            let canPivot = hasShoulderPivot(part)
            let limbResponse: Response = part.id == "armLeftParts" ? .limbLeft : .limbRight
            if canPivot && alongY >= 0.88 {
                return limbResponse
            }
            if let freedom {
                if freedom <= 0.14 {
                    // On newer rigs (freedom pins only shoulder & fingertips),
                    // grabbing the hand/wrist pivots the arm from the shoulder.
                    // On older saved rigs (freedom dropped at 0.6..0.82, freezing
                    // puffed cuffs), still allow cuff cloth above the fingertips
                    // to pinch smoothly.
                    if alongY > 0.84 {
                        return canPivot ? limbResponse : .support
                    }
                    if alongY >= 0.14 && !canPivot {
                        radius = max(baseRadius * 0.55, radius * 0.72)
                        return .fabric
                    }
                    return canPivot ? limbResponse : .support
                }
                radius = max(baseRadius * 0.52, radius * (0.58 + 0.42 * freedom))
            }
            if torso > 0 {
                radius = min(radius, max(baseRadius * 0.52, torso + 0.025 * h))
            }
            return .fabric
        }

        // Legacy / single-layer body rig: keep conservative torso and leg
        // protection so belts, chests, and bare legs never rubber-stretch.
        if let freedom {
            if freedom <= 0.08 { return .support }
            radius *= 0.48 + 0.52 * freedom
        }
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
                           at point: SIMD2<Float>, backend: CoreBackend = .automatic,
                           alpha: (String, SIMD2<Float>) -> Float) -> SurfaceGrip? {
        #if CASTOR_RUST_CORE
        if backend.runsRust(.surfaceGrip) {
            #if DEBUG
            let forcedFailure = RustSurfaceTestHooks.consumeGripHit()
            #else
            let forcedFailure = false
            #endif
            if !forcedFailure {
                let outcome = withoutActuallyEscaping(alpha) { escapingAlpha in
                    RustSurfaceGripBridge.hit(rig: rig, vertices: vertices, parameters: parameters,
                                              pose: pose, point: point, alpha: escapingAlpha)
                }
                switch outcome {
                case let .success(grip):
                    RustCoreActivity.recordRust(.surfaceGrip)
                    return grip
                case .failed:
                    break
                }
            }
            RustCoreActivity.recordFallback(.surfaceGrip)
        }
        #endif
        return hitSwift(rig: rig, vertices: vertices, parameters: parameters, pose: pose, at: point, alpha: alpha)
    }

    private static func hitSwift(rig: AvatarRig, vertices: [String: [SIMD3<Float>]],
                                 parameters: [ParameterID: Float], pose: SurfacePose?,
                                 at point: SIMD2<Float>,
                                 alpha: (String, SIMD2<Float>) -> Float) -> SurfaceGrip? {
        guard point.x.isFinite, point.y.isFinite else { return nil }
        let projection = RenderProjectionContract(imageWidth: rig.imageWidth, imageHeight: rig.imageHeight)
        let patch = pose.flatMap { SurfacePatch(pose: $0, vertices: vertices, projection: projection) }
        let unwarped = patch?.unproject(point) ?? point
        let usesDepth = rig.parts.contains { $0.mesh.depths.contains { abs($0) > 0.0001 } }
        var best: (part: AvatarPart, uv: SIMD2<Float>, alpha: Float, tri: SIMD3<Int32>, w: SIMD3<Float>)?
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
                guard coord.x.isFinite, coord.y.isFinite else { continue }
                let sampledAlpha = alpha(part.id, coord)
                guard sampledAlpha * opacity > 0.03 else { continue }
                nearest = z
                best = (part, coord, sampledAlpha, SIMD3(Int32(i), Int32(j), Int32(k)), SIMD3(u, v, w))
            }
        }
        guard let (part, uv, hitAlpha, tri, weights) = best else { return nil }
        let size = SIMD2(Float(part.rect.width), Float(part.rect.height))
        guard size.x > 0, size.y > 0 else { return nil }
        // Probe the actual outline, not the bounding box. Two consecutive
        // uncovered samples reject isolated pinholes in a segmentation mask.
        let height = Float(rig.firstPart(ofKind: .body)?.rect.height ?? CGFloat(rig.imageHeight))
        let separated = isSeparatedLayer(part)
        let radius = max(4, min(Float(rig.imageWidth) * (separated ? 0.32 : 0.29),
                                height * (separated ? 0.165 : 0.145)))
        let band = radius * (separated ? 0.50 : 0.36)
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
        var reach = radius * ((separated ? 0.82 : 0.76) + (separated ? 0.18 : 0.24) * edge)
        let response = response(rig: rig, part: part, rest: rest, freedom: freedom,
                                hitAlpha: hitAlpha, radius: &reach, alpha: alpha)
        return SurfaceGrip(partID: part.id, kind: part.kind, start: point, edge: edge,
                           radius: max(1, reach), response: response, separated: separated,
                           triangle: tri, weights: weights, usesRust: false)
    }
}

/// Transient motion snapshot. No changes to the rig, textures or saved parameters.
public struct SurfacePose: Sendable {
    public let grip: SurfaceGrip
    public let translation: SIMD2<Float>
    public let depth: Float
    public let drape: SIMD2<Float>
    let backend: CoreBackend

    init(grip: SurfaceGrip, translation: SIMD2<Float>, depth: Float, drape: SIMD2<Float>,
         backend: CoreBackend = .automatic) {
        self.grip = grip
        self.translation = translation
        self.depth = depth
        self.drape = drape
        self.backend = backend
    }

    /// Use the rig's foot, shoulder and neck pivots on both rendering paths.
    public func applyPosture(to values: inout [ParameterID: Float]) {
        _ = applyPostureReportingRust(to: &values)
    }

    /// Returns true when the Rust `surfaceMotion` module performed the update.
    @discardableResult
    func applyPostureReportingRust(to values: inout [ParameterID: Float]) -> Bool {
        #if CASTOR_RUST_CORE
        if backend.runsRust(.surfaceMotion) {
            #if DEBUG
            let forcedFailure = RustSurfaceTestHooks.consumePosture()
            #else
            let forcedFailure = false
            #endif
            if !forcedFailure, RustSurfacePostureBridge.apply(pose: self, values: &values) {
                RustCoreActivity.recordRust(.surfaceMotion)
                return true
            }
            RustCoreActivity.recordFallback(.surfaceMotion)
        }
        #endif
        applyPostureSwift(to: &values)
        return false
    }

    private func applyPostureSwift(to values: inout [ParameterID: Float]) {
        func add(_ id: ParameterID, _ delta: Float) {
            guard let descriptor = StandardParameters.descriptor(for: id) else { return }
            values[id] = descriptor.clamp((values[id] ?? descriptor.defaultValue) + delta)
        }
        // Shoulder rotation within natural human range: outward opens further
        // than inward (the torso limits crossing inward).
        func addArm(_ id: ParameterID, isLeft: Bool, delta: Float) {
            guard let descriptor = StandardParameters.descriptor(for: id) else { return }
            let lo: Float = isLeft ? -6 : -15
            let hi: Float = isLeft ? 15 : 6
            let current = values[id] ?? descriptor.defaultValue
            values[id] = descriptor.clamp(min(max(current + delta, lo), hi))
        }
        switch grip.response {
        case .head:
            // Expressive human-range head tilt, turn and pitch when dragging the head.
            add(.angleZ, translation.x * 28)
            add(.angleX, translation.x * 18)
            add(.angleY, -translation.y * 16)
            add(.bodyAngleZ, translation.x * 5)
            add(.bodyY, -translation.y * 0.65)
        case .support:
            add(.bodyAngleZ, translation.x * 15)
            add(.bodyAngleX, translation.x * 6)
            add(.angleZ, translation.x * 7)
            add(.bodyY, -translation.y * 0.9)
        case .limbLeft:
            // Y-down rotation: positive angle swings viewer's-left arm outward (left).
            let lift: Float = max(0, -translation.y) * 14
            addArm(.armLeftAngle, isLeft: true, delta: -translation.x * 36 + lift)
            add(.bodyAngleZ, translation.x * 8)
            add(.shoulderY, -translation.y * 0.6)
        case .limbRight:
            // Negative angle swings viewer's-right arm outward (right).
            let lift: Float = max(0, -translation.y) * 14
            addArm(.armRightAngle, isLeft: false, delta: -translation.x * 36 - lift)
            add(.bodyAngleZ, translation.x * 8)
            add(.shoulderY, -translation.y * 0.6)
        case .hair:
            // Pulling hair gently tilts the head toward the tug.
            add(.angleZ, translation.x * 9)
            add(.bodyAngleZ, translation.x * 3)
        case .fabric:
            add(.bodyAngleZ, translation.x * 3.2)
            if grip.partID == "armLeftParts" {
                addArm(.armLeftAngle, isLeft: true, delta: -translation.x * 14)
            } else if grip.partID == "armRightParts" {
                addArm(.armRightAngle, isLeft: false, delta: -translation.x * 14)
            }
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
    private let backend: CoreBackend
    #if CASTOR_RUST_CORE
    private var rustState: RustSurfaceInteractionState?
    private var rustGrip: SurfaceGrip?
    #endif

    public init(backend: CoreBackend = .automatic) {
        self.backend = backend
        #if CASTOR_RUST_CORE
        self.rustState = nil
        self.rustGrip = nil
        if backend.runsRust(.surfaceMotion) {
            if let state = RustSurfaceInteractionState() {
                self.rustState = state
                RustCoreActivity.recordRust(.surfaceMotion)
            } else {
                RustCoreActivity.recordFallback(.surfaceMotion)
            }
        }
        #endif
    }

    /// Whether this interaction is actually running the Rust core right now.
    public var usesRust: Bool {
        #if CASTOR_RUST_CORE
        return rustState != nil
        #else
        return false
        #endif
    }

    #if CASTOR_RUST_CORE
    private mutating func adoptRustState() {
        guard let state = rustState else { return }
        let raw = state.raw
        if raw.has_grip != 0, let grip = rustGrip {
            self.grip = grip
        } else {
            self.grip = nil
        }
        held = raw.has_held != 0 ? grip : nil
        hand = SIMD2(raw.hand_x, raw.hand_y)
        pin = SpringDamper2(value: SIMD2(raw.pin_value_x, raw.pin_value_y),
                            frequency: raw.pin_frequency, dampingRatio: raw.pin_damping_ratio)
        pin.velocity = SIMD2(raw.pin_velocity_x, raw.pin_velocity_y)
        lift = SpringDamper(value: raw.lift_value, frequency: raw.lift_frequency,
                            dampingRatio: raw.lift_damping_ratio)
        lift.velocity = raw.lift_velocity
        skirt = SpringDamper2(value: SIMD2(raw.skirt_value_x, raw.skirt_value_y),
                              frequency: raw.skirt_frequency, dampingRatio: raw.skirt_damping_ratio)
        skirt.velocity = SIMD2(raw.skirt_velocity_x, raw.skirt_velocity_y)
        time = raw.has_time != 0 ? raw.time : nil
        rustState = nil
        rustGrip = nil
    }
    #endif

    public mutating func begin(_ contact: SurfaceGrip?) {
        #if CASTOR_RUST_CORE
        if rustState != nil {
            #if DEBUG
            let forcedFailure = RustSurfaceTestHooks.consumeInteractionOperation()
            #else
            let forcedFailure = false
            #endif
            if !forcedFailure, var state = rustState, state.begin(contact) {
                rustState = state
                if let contact {
                    rustGrip = contact
                    held = contact
                    pose = nil
                } else {
                    held = nil
                }
                RustCoreActivity.recordRust(.surfaceMotion)
                return
            }
            RustCoreActivity.recordFallback(.surfaceMotion)
            adoptRustState()
        }
        #endif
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
        #if CASTOR_RUST_CORE
        if rustState != nil {
            #if DEBUG
            let forcedFailure = RustSurfaceTestHooks.consumeInteractionOperation()
            #else
            let forcedFailure = false
            #endif
            if !forcedFailure, var state = rustState, state.move(to: point) {
                rustState = state
                RustCoreActivity.recordRust(.surfaceMotion)
                return
            }
            RustCoreActivity.recordFallback(.surfaceMotion)
            adoptRustState()
        }
        #endif
        guard let held, point.x.isFinite, point.y.isFinite else { return }
        let d = (point - held.start) / held.radius
        let length = simd_length(d)
        guard length.isFinite else { return }
        // A stationary click, including subpixel pointer jitter, has no load.
        hand = d * (max(0, min(2, length - 0.012)) / max(length, 1e-6))
    }

    public mutating func end() {
        #if CASTOR_RUST_CORE
        if rustState != nil {
            #if DEBUG
            let forcedFailure = RustSurfaceTestHooks.consumeInteractionOperation()
            #else
            let forcedFailure = false
            #endif
            if !forcedFailure, var state = rustState, state.end() {
                rustState = state
                held = nil
                RustCoreActivity.recordRust(.surfaceMotion)
                return
            }
            RustCoreActivity.recordFallback(.surfaceMotion)
            adoptRustState()
        }
        #endif
        held = nil
        hand = .zero
    }

    public mutating func update(at now: Double) {
        #if CASTOR_RUST_CORE
        if rustState != nil {
            #if DEBUG
            let forcedFailure = RustSurfaceTestHooks.consumeInteractionOperation()
            #else
            let forcedFailure = false
            #endif
            if !forcedFailure, var state = rustState, let result = state.update(at: now) {
                rustState = state
                RustCoreActivity.recordRust(.surfaceMotion)
                switch result.action {
                case 1:
                    if let grip = rustGrip {
                        pose = SurfacePose(grip: grip,
                                           translation: SIMD2(result.translation_x, result.translation_y),
                                           depth: result.depth,
                                           drape: SIMD2(result.drape_x, result.drape_y),
                                           backend: backend)
                    }
                case 2:
                    pose = nil
                default:
                    break
                }
                if result.grip_cleared != 0 { rustGrip = nil }
                return
            }
            RustCoreActivity.recordFallback(.surfaceMotion)
            adoptRustState()
        }
        #endif
        guard now.isFinite else { return }
        let dt = Float(min(0.25, max(0, now - (time ?? now - 1/60))))
        time = now
        guard let grip else { return }
        let edge = grip.edge
        let lateral: SIMD2<Float>
        if !grip.usesPatch {
            lateral = SIMD2<Float>(0.42, 0.36)
        } else if grip.separated || grip.response == .hair {
            // Separated See-through layers and hair have backing underneath,
            // so even interior grips respond visibly instead of feeling stuck.
            lateral = SIMD2(0.20 + 0.26 * edge, 0.18 + 0.20 * edge)
        } else {
            lateral = SIMD2(0.11 + 0.33 * edge, 0.095 + 0.23 * edge)
        }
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
                                    drape: drape, backend: backend) : nil
        if !active && !holding { self.grip = nil }
    }
}
