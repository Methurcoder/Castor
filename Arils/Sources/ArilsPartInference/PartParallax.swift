import ArilsRigPortable
#if canImport(CoreGraphics)
import CoreGraphics
#endif
import Foundation
#if canImport(simd)
import simd
#endif

/// The 2.5D head turn from the parts: the standard character keeps its layers,
/// blink, mouth and sway, and the parts add what a flat picture lacks.
///
/// - Front hair (with headwear) and back hair become layers of their own. The
///   pixels they covered on the standard layers take the colour of the parts
///   behind them (the face under the fringe, the shoulders behind the hair),
///   so a turn reveals what was hidden instead of a copy of the hair.
/// - The head's layers get a warp on the head turn that moves each point by
///   how far in front of or behind the face it sits, as the 3D lab's "follow"
///   view does (`lab/seethrough_site/static/app.js`, `glDraw`): the near
///   fringe moves with the turn, the back hair against it. The body keeps the
///   standard motion: in the app it turns after the head, on a spring of its
///   own, and a shift tied to the head would split it from that turn.
public enum PartParallax {
    public static let hairFrontID = "hairFrontParts"
    public static let hairBackID = "hairBackParts"
    /// Clothing the pointer can pull: the hem (skirt, shorts, trousers) and
    /// each arm with its sleeve (viewer's left and right, as `armLeftSway`).
    public static let hemID = "hemParts"
    public static let armLeftID = "armLeftParts"
    public static let armRightID = "armRightParts"

    public struct Settings: Sendable, Equatable {
        /// Shift at a full turn and one unit of depth, as a fraction of the canvas width.
        public var amplitude: Float = 0.07
        /// Vertical shift relative to the horizontal one.
        public var verticalRatio: Float = 0.6
        /// Depth difference from the face beyond which nothing moves further,
        /// so the back hair does not come loose.
        public var depthLimit: Float = 0.3
        /// Head angle (degrees) that counts as a full turn.
        public var fullTurnDegrees: Float = 30

        public init() {}

        /// How much of the turn a part follows: the head 1, the neck 0.6, the collar 0.4, the rest 0.2.
        public static func motionWeight(_ tag: String) -> Float {
            if headGroup.contains(tag) { return 1 }
            switch tag {
            case "neck": return 0.6
            case "neckwear": return 0.4
            default: return 0.2
            }
        }
    }

    static let headGroup: Set<String> = [
        "head", "ears", "earwear", "face", "nose", "mouth", "eyewhite", "irides", "eyelash", "eyebrow",
        "eyewear", "front hair", "headwear", "back hair",
    ]
    static let frontTags: Set<String> = ["front hair", "headwear"]
    static let backTags: Set<String> = ["back hair"]
    /// Parts the standard head layer has cut out and repaired (they blink or open).
    static let featureTags: Set<String> = ["eyewhite", "irides", "eyelash", "mouth"]
    /// Parts that become clothing layers the pointer can pull.
    static let pulledTags: [String] = ["bottomwear", "handwear"]
    /// Canvas pixels a pulled piece reaches past its own edge.
    static let pulledEdge = 2

    /// What changed, for logs and checks.
    public struct Summary: Sendable, Equatable {
        public var addedParts: [String]
        public var pivotDepth: Float
        /// Largest shift at a full turn, in picture pixels, per part ID.
        public var largestShift: [String: Float]
    }

    /// The build with the part layers and the depth warp, or nil when the
    /// parts do not fit it (the standard build should then be kept).
    public static func apply(to build: RigLayerBuild, source: Bitmap, parts: PartLayers, depth: PartDepthMap,
                             drawOrder: [String], settings: Settings = Settings(),
                             poseSweep: PoseSweepPlan = .supportedHead) -> (build: RigLayerBuild, summary: Summary)? {
        guard parts.mapping.sourceWidth == source.width, parts.mapping.sourceHeight == source.height,
              build.rig.imageWidth == source.width, build.rig.imageHeight == source.height,
              let head = build.rig.firstPart(ofKind: .head), let bodyID = head.parentID,
              build.rig.part(withID: bodyID) != nil, build.rig.part(withID: hairFrontID) == nil,
              build.rig.part(withID: hairBackID) == nil else { return nil }
        let canvas = CanvasPlanes(parts: parts, drawOrder: drawOrder, depth: depth)
        let pivot = depth.means["face"] ?? FixedPartDepth.defaults["face"] ?? 0.5

        var layers = build.layers
        var rig = build.rig
        let followRig = rig
        let ownership = HeadRegionProfile(plan: build.plan)

        // 1. Take the hair off the standard layers.
        for part in rig.parts {
            guard let texture = layers[part.id], part.id != "mouthCavity" else { continue }
            let kind: Replacement = part.id == bodyID ? .body : part.id == head.id ? .head : .all
            layers[part.id] = canvas.removingHair(texture, origin: origin(part.rect), source: source, kind: kind,
                                                  ownership: kind == .body ? ownership : nil)
        }

        // 2. The hair layers.
        var added: [String] = []
        if let (rect, texture) = canvas.layer(.front, source: source) {
            let mesh = gridMesh(rect)
            rig.parts.append(AvatarPart(
                id: hairFrontID, kind: .hairFront, parentID: head.id, rect: rect, pivot: SIMD2(0.5, 0.5),
                zOrder: 40, mesh: mesh,
                deformations: [.regionSway(parameter: .hairFrontSway, region: CGRect(x: 0, y: 0, width: 1, height: 1),
                                           axis: .horizontal, profile: .rampDown,
                                           gain: swayGain(swing: frontSwing, head: head.rect, layer: rect))]))
            layers[hairFrontID] = texture
            added.append(hairFrontID)
        }
        var backFollow: [Float] = []
        if let (rect, texture) = canvas.layer(.back, source: source) {
            let mesh = gridMesh(rect)
            let plan = build.plan
            // Next to the head the hair turns with it; toward the shoulders it stays with the body.
            let weights = mesh.vertices.map { point in
                1 - Interpolation.smoothstep(Float(plan.mouthRect.maxY), Float(plan.neckY + plan.headRect.height * 0.5),
                                             point.y)
            }
            backFollow = weights
            var deformations = BindingSynthesizer.headFollowKeyforms(rig: followRig, mesh: mesh, weights: weights) ?? []
            let neckV = Interpolation.clamp(Float((plan.neckY - rect.minY) / max(1, rect.height)), 0...0.9)
            deformations.append(.regionSway(parameter: .hairBackSway,
                                            region: CGRect(x: 0, y: CGFloat(neckV), width: 1, height: CGFloat(1 - neckV)),
                                            axis: .horizontal, profile: .rampDown,
                                            gain: swayGain(swing: backSwing, head: head.rect, layer: rect)))
            rig.parts.append(AvatarPart(id: hairBackID, kind: .hairBack, parentID: bodyID, rect: rect,
                                        pivot: SIMD2(0.5, 0.5), zOrder: -10, mesh: mesh, deformations: deformations))
            layers[hairBackID] = texture
            added.append(hairBackID)
        }
        // Hair on layers of its own can swing like hair: slower and heavier
        // than the strips of the standard character.
        if !added.isEmpty { rig.physics.channels = heavyHair }
        // The back hair now sways on its own layer, not as strips of the body.
        if let index = rig.parts.firstIndex(where: { $0.id == bodyID }) {
            rig.parts[index].deformations.removeAll {
                if case .regionSway(.hairBackSway, _, _, _, _) = $0 { true } else { false }
            }
        }

        // 3. Clothing the pointer can pull, cut from the body like the hair.
        added += addPulledClothes(rig: &rig, layers: &layers, canvas: canvas, source: source,
                                  bodyID: bodyID, head: head.rect)

        // 4. The depth warp on the head turn: on the head and its layers, and on
        //    the back hair as far as it turns with the head.
        let parents = Dictionary(rig.parts.map { ($0.id, $0.parentID) }, uniquingKeysWith: { first, _ in first })
        func onHead(_ id: String) -> Bool {
            var current: String? = id
            var steps = 0
            while let at = current, steps < 32 {
                if at == head.id { return true }
                current = parents[at] ?? nil
                steps += 1
            }
            return false
        }
        let amplitude = settings.amplitude * Float(parts.width) * Float(parts.mapping.paddedWidth)
            / Float(parts.mapping.canvasWidth)
        let descriptors = Dictionary(rig.parameters.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        func turnValues(_ id: ParameterID) -> [Float] {
            guard let d = descriptors[id], d.maximum > d.minimum else { return [-settings.fullTurnDegrees, 0, settings.fullTurnDegrees] }
            return Array(Set([d.minimum, d.defaultValue, d.maximum])).sorted()
        }
        let xs = turnValues(.angleX), ys = turnValues(.angleY)
        var largest: [String: Float] = [:]
        for index in rig.parts.indices {
            let part = rig.parts[index]
            let isBack = part.id == hairBackID
            guard layers[part.id] != nil, isBack || onHead(part.id) else { continue }
            let group: Group = part.id == hairFrontID ? .front : isBack ? .back : .rest
            let reach = cellReach(part)
            let shifts = part.mesh.vertices.enumerated().map { i, vertex -> Float in
                let (z, weight) = canvas.depth(group, sourcePoint: vertex, reach: reach)
                let follow: Float = isBack ? (i < backFollow.count ? backFollow[i] : 0) : 1
                return min(max(pivot - z, -settings.depthLimit), settings.depthLimit) * weight * follow * amplitude
            }
            largest[part.id] = shifts.map(abs).max() ?? 0
            guard shifts.contains(where: { abs($0) > 0.05 }) else { continue }
            let keys = xs.flatMap { x in
                ys.map { y in
                    let tx = x / settings.fullTurnDegrees, ty = y / settings.fullTurnDegrees
                    return WarpKeyformKey(parameterXValue: x, parameterYValue: y,
                                          vertexOffsets: shifts.map { SIMD2($0 * tx, -$0 * ty * settings.verticalRatio) })
                }
            }
            rig.parts[index].deformations.append(.warpKeyform(parameterX: .angleX, parameterY: .angleY, keys: keys))
        }

        let alpha = layers.mapValues { $0.alphaPlane() }
        rig.validatedPoseLimits = PoseSweepValidator.validate(rig: rig, plan: poseSweep,
                                                             alphaCoverageByPartID: alpha).validatedPoseLimits
        return (RigLayerBuild(rig: rig, plan: build.plan, layers: layers, alphaCoverage: alpha),
                Summary(addedParts: added, pivotDepth: pivot, largestShift: largest))
    }

    /// Largest sideways swing of the hair tips, as a fraction of the head's width.
    static let frontSwing: Float = 0.045
    static let backSwing: Float = 0.11
    /// The hair physics for the part layers: the back hair a slow, loose
    /// pendulum, the fringe a little quicker; both driven harder by the head.
    static let heavyHair: [SwayChannel] = [
        SwayChannel(output: .hairFrontSway, frequency: 1.35, dampingRatio: 0.22, headDrive: 1.2, breeze: 0.25),
        SwayChannel(output: .hairBackSway, frequency: 0.8, dampingRatio: 0.18, headDrive: 1.7, breeze: 0.35),
    ]

    /// `regionSway` gain (a fraction of the layer's width) for a swing that is
    /// a fraction of the head's width, whatever the layer's size.
    static func swayGain(swing: Float, head: CGRect, layer: CGRect) -> Float {
        min(0.25, swing * Float(head.width) / Float(max(1, layer.width)))
    }

    /// A pull stretches the cloth around the held spot, not the whole piece.
    /// The hem: the held spot moves up to `hemReach` of the hem's width
    /// sideways and of its height down, the cloth around it less the further
    /// it is (`hemSpread` of the width), the waist not at all. An arm: the
    /// sleeve around the held spot moves up to `armReach` of the arm's
    /// length (`armSpread` of it along the arm), the shoulder and the hand
    /// stay, and the arm turns only `armSwing` degrees about the shoulder,
    /// down to the elbow.
    static let hemReach = SIMD2<Float>(0.1, 0.08)
    static let hemSpread: Float = 0.14
    static let armReach: Float = 0.12
    static let armSpread: Float = 0.16
    static let armSwing: Float = 3
    /// Held spots a piece has keys for, end to end.
    static let grabKeys = 9

    /// The hem and arm layers, their pull keyforms, and the body without them.
    /// Nothing changes when the parts show no clothing worth a layer.
    static func addPulledClothes(rig: inout AvatarRig, layers: inout [String: Bitmap], canvas: CanvasPlanes,
                                 source: Bitmap, bodyID: String, head: CGRect) -> [String] {
        guard let bodyIndex = rig.parts.firstIndex(where: { $0.id == bodyID }),
              let bodyTexture = layers[bodyID] else { return [] }
        let body = rig.parts[bodyIndex]
        let centre = Float(head.midX)
        var added: [String] = []
        var cut: Set<String> = []
        func add(_ part: AvatarPart, _ texture: Bitmap) {
            rig.parts.append(part)
            layers[part.id] = texture
            for descriptor in ClothPullParameters.descriptors(part.id) where !rig.parameters.contains(where: { $0.id == descriptor.id }) {
                rig.parameters.append(descriptor)
            }
            added.append(part.id)
        }

        if let (rect, texture) = canvas.pulledLayer("bottomwear", source: source, body: bodyTexture, bodyOrigin: origin(body.rect)) {
            let mesh = gridMesh(rect, columns: 24)
            let width = Float(rect.width), height = Float(max(1, rect.height))
            let spread = hemSpread * width
            let cell = SIMD2(width / Float(max(1, mesh.columns)), height / Float(max(1, mesh.rows)))
            // How much each vertex hangs free: of the waist, and of the legs.
            // The parts often give the skirt the legs that show below it or in
            // front of a sheer one as well, so a vertex holds still when any
            // cell around it touches a leg: the cloth beside the legs may
            // stretch, the legs never.
            let hang = mesh.vertices.map { vertex in
                var legs: Float = 0
                for j in -2...2 {
                    for i in -2...2 { legs = max(legs, canvas.legCover(at: vertex + SIMD2(Float(i), Float(j)) * cell / 2)) }
                }
                return Interpolation.smoothstep(0.2, 1, (vertex.y - Float(rect.minY)) / height)
                    * (1 - Interpolation.smoothstep(0.1, 0.4, legs))
            }
            add(AvatarPart(id: hemID, kind: .accessory, parentID: bodyID, rect: rect, pivot: SIMD2(0.5, 0),
                           zOrder: 2, mesh: mesh,
                           deformations: pullKeyforms(hemID, mesh: mesh) { grab in
                               let x = Float(rect.minX) + grab * width
                               let w = mesh.vertices.indices.map { i -> Float in
                                   let d = (mesh.vertices[i].x - x) / spread
                                   return exp(-d * d) * hang[i]
                               }
                               return PullField(right: w.map { SIMD2(width * hemReach.x * $0, 0) },
                                                left: w.map { SIMD2(-width * hemReach.x * $0, 0) },
                                                down: w.map { SIMD2(0, height * hemReach.y * $0) })
                           }),
                texture)
            cut.insert("bottomwear")
        }

        for (id, side, sway) in [(armLeftID, Float(-1), ParameterID.armLeftSway),
                                 (armRightID, Float(1), ParameterID.armRightSway)] {
            let range: ClosedRange<Float> = side < 0 ? -Float.infinity...centre : centre...Float.infinity
            guard let (rect, texture) = canvas.pulledLayer("handwear", source: source, body: bodyTexture, bodyOrigin: origin(body.rect), xRange: range) else { continue }
            let mesh = gridMesh(rect, columns: 16)
            // Shoulder to hand: the middle of the arm's top rows and of its lowest rows.
            let rows = max(2, texture.height / 12)
            let shoulder = SIMD2(Float(texture.centroidX(rows: rows, fromTop: true) ?? texture.width / 2) + Float(rect.minX),
                                 Float(rect.minY))
            let hand = SIMD2(Float(texture.centroidX(rows: rows, fromTop: false) ?? texture.width / 2) + Float(rect.minX),
                             Float(rect.maxY))
            let axis = hand - shoulder
            let length = max(1, simd_length(axis)), direction = axis / length
            // Along the arm, 0 at the shoulder and 1 at the hand; only the sleeve
            // between them stretches.
            let along = mesh.vertices.map { simd_dot($0 - shoulder, direction) / length }
            // The cuff and the hand stay: the parts often give the fingers to
            // another layer, and a hand that moved would split from them.
            let free = along.map { Interpolation.smoothstep(0, 0.3, $0) * (1 - Interpolation.smoothstep(0.6, 0.82, $0)) }
            // Across the arm, -1 at its left edge and 1 at its right: a sleeve
            // pulled one way bulges on that side and stays round the arm on the other.
            let bodyHeight = Float(body.rect.height), armHeight = Float(max(1, rect.height))
            let extents = texture.rowExtents(threshold: 0.3)
            let across = mesh.vertices.map { vertex -> Float in
                let row = min(max(Int((vertex.y - Float(rect.minY)) * Float(texture.height) / armHeight), 0), texture.height - 1)
                guard let (x0, x1) = extents[row] else { return 0 }
                let left = Float(rect.minX) + Float(x0) * Float(rect.width) / Float(texture.width)
                let right = Float(rect.minX) + Float(x1 + 1) * Float(rect.width) / Float(texture.width)
                return Interpolation.clamp((vertex.x - (left + right) / 2) / max(1, (right - left) / 2), -1.5...1.5)
            }
            let towardRight = across.map { Interpolation.smoothstep(-0.8, 1, $0) }
            let towardLeft = across.map { Interpolation.smoothstep(-0.8, 1, -$0) }
            let reach = armReach * length, spread = armSpread
            // The arm follows a little: it turns about the shoulder down to the
            // elbow, and the forearm comes back so the hand stays.
            func swung(_ angle: Float) -> [SIMD2<Float>] {
                let c = cos(angle), s = sin(angle)
                return mesh.vertices.indices.map { i in
                    let d = mesh.vertices[i] - shoulder
                    let bend = Interpolation.smoothstep(0, 0.45, along[i]) * (1 - Interpolation.smoothstep(0.5, 0.85, along[i]))
                    return (SIMD2(c * d.x - s * d.y, s * d.x + c * d.y) - d) * bend
                }
            }
            let swing = armSwing * .pi / 180
            let swingRight = swung(-swing), swingLeft = swung(swing)
            add(AvatarPart(id: id, kind: .accessory, parentID: bodyID, rect: rect, pivot: SIMD2(0.5, 0),
                           zOrder: 3, mesh: mesh,
                           deformations: pullKeyforms(id, mesh: mesh) { grab in
                               let w = mesh.vertices.indices.map { i -> Float in
                                   let d = (along[i] - grab) / spread
                                   return reach * exp(-d * d) * free[i]
                               }
                               return PullField(right: w.indices.map { SIMD2(w[$0] * towardRight[$0], 0) + swingRight[$0] },
                                                left: w.indices.map { SIMD2(-w[$0] * towardLeft[$0], 0) + swingLeft[$0] },
                                                down: w.map { SIMD2(0, $0) })
                           } + [
                            // The idle drift the body's arm strips gave, and the shrug.
                            .regionSway(parameter: sway, region: CGRect(x: 0, y: 0, width: 1, height: 1),
                                        axis: .horizontal, profile: .rampDown, gain: 0.008 * Float(body.rect.width) * 0.28 / Float(max(1, rect.width))),
                            .translate(parameter: .shoulderY, gainX: 0, gainY: -0.012 * bodyHeight / armHeight),
                           ]),
                texture)
            cut.insert("handwear")
        }
        guard !cut.isEmpty else { return [] }
        layers[bodyID] = canvas.removingPulled(bodyTexture, tags: cut, origin: origin(body.rect), source: source)
        // The arms move on their own layers now, not as strips of the body.
        if cut.contains("handwear") {
            rig.parts[bodyIndex].deformations.removeAll {
                if case .regionSway(.armLeftSway, _, _, _, _) = $0 { return true }
                if case .regionSway(.armRightSway, _, _, _, _) = $0 { return true }
                return false
            }
        }
        return added
    }

    /// A piece's full pull at one held spot, per vertex: sideways each way
    /// and down.
    struct PullField {
        var right: [SIMD2<Float>]
        var left: [SIMD2<Float>]
        var down: [SIMD2<Float>]
    }

    /// A piece's pull keyforms: `field(grab)` at `grabKeys` held spots along
    /// the piece, linear in the pull in between.
    static func pullKeyforms(_ piece: String, mesh: DeformableMesh, field: (Float) -> PullField) -> [DeformationOp] {
        let zero = [SIMD2<Float>](repeating: .zero, count: mesh.vertexCount)
        var across: [WarpKeyformKey] = [], down: [WarpKeyformKey] = []
        for k in 0..<grabKeys {
            let grab = Float(k) / Float(grabKeys - 1)
            let f = field(grab)
            across += [WarpKeyformKey(parameterXValue: grab, parameterYValue: -1, vertexOffsets: f.left),
                       WarpKeyformKey(parameterXValue: grab, parameterYValue: 0, vertexOffsets: zero),
                       WarpKeyformKey(parameterXValue: grab, parameterYValue: 1, vertexOffsets: f.right)]
            down += [WarpKeyformKey(parameterXValue: grab, parameterYValue: 0, vertexOffsets: zero),
                     WarpKeyformKey(parameterXValue: grab, parameterYValue: 1, vertexOffsets: f.down)]
        }
        return [.warpKeyform(parameterX: ClothPullParameters.grab(piece), parameterY: ClothPullParameters.pullX(piece), keys: across),
                .warpKeyform(parameterX: ClothPullParameters.grab(piece), parameterY: ClothPullParameters.pullY(piece), keys: down)]
    }

    private static func origin(_ rect: CGRect) -> (x: Int, y: Int) {
        (max(0, Int(rect.minX)), max(0, Int(rect.minY)))
    }

    private static func gridMesh(_ rect: CGRect, columns: Int = 16) -> DeformableMesh {
        let rows = min(max(Int((16 * rect.height / max(1, rect.width)).rounded()), 4), 40)
        return .grid(rect: rect, columns: columns, rows: rows)
    }

    /// Half a mesh cell, the area a vertex's depth is averaged over.
    private static func cellReach(_ part: AvatarPart) -> Float {
        let columns = max(1, part.mesh.columns), rows = max(1, part.mesh.rows)
        return max(2, min(Float(part.rect.width) / Float(columns), Float(part.rect.height) / Float(rows)) / 2)
    }

    enum Replacement { case head, body, all }
    enum Group { case front, back, rest }
}

public extension PartDecomposer {
    /// `build` with the part layers and the depth warp (`PartParallax`).
    /// `parts` are reused when the hidden-area repair already split this
    /// picture (with `keepsDepthInput` for a depth model); a depth model that
    /// fails falls back to the fixed depths. Nil when the parts do not fit.
    func parallax(_ build: RigLayerBuild, source: Bitmap, subjectMask: FloatPlane?, parts: PartLayers? = nil,
                  depth: any PartDepthEstimating, settings: PartParallax.Settings = PartParallax.Settings(),
                  isCancelled: @Sendable () -> Bool = { false })
        throws -> (build: RigLayerBuild, summary: PartParallax.Summary, depthSource: PartDepthSource)? {
        let needsInput = depth.source == .model
        let parts = try parts.flatMap { needsInput && $0.depthInput == nil ? nil : $0 }
            ?? decompose(rgba: Self.straightRGBA(source, subjectMask: subjectMask), width: source.width,
                         height: source.height, keepsDepthInput: needsInput, isCancelled: isCancelled)
        let map = try (try? depth.estimate(parts)) ?? FixedPartDepth().estimate(parts)
        guard let result = PartParallax.apply(to: build, source: source, parts: parts, depth: map,
                                              drawOrder: description.drawOrder, settings: settings) else { return nil }
        return (result.build, result.summary, map.source)
    }
}

/// The parts composited on the decomposition canvas, once per picture.
struct CanvasPlanes {
    let width: Int
    let height: Int
    let mapping: PartCanvasMapping
    /// Premultiplied RGBA, 4 floats a pixel.
    var front: [Float], back: [Float]
    /// Everything but the hair; without the features the head layer cut out; only what is behind the head.
    var rest: [Float], restHead: [Float], restBacking: [Float]
    /// How much of the pixel's colour comes from the front and from the back hair.
    var visibleFront: [Float], visibleBack: [Float]
    /// 1 near what shows of the parts that are not hair, 0 further out: the
    /// parts guess wide under the hair (a cheek past the jaw line), and only a
    /// short reach of that guess looks right when the hair moves away.
    var nearShown: [Float]
    /// Per pulled part (`PartParallax.pulledTags`): how much of each pixel's
    /// colour it gives, and what lies behind it (premultiplied, without the
    /// hair, which has layers of its own).
    var pulledVisible: [String: [Float]] = [:]
    var pulledBehind: [String: [Float]] = [:]
    /// How much the legs (and feet) lie behind each pixel, softened. The parts often
    /// count legs that show between or through a skirt as the skirt; the
    /// cloth there must not move, or the legs move with it.
    var legCover: [Float]?
    /// Depth statistics on a coarser grid: per group, (Σ w·z, Σ w·weight, Σ w).
    let gridStep = 4
    let gridWidth: Int, gridHeight: Int
    var stats: [PartParallax.Group: [SIMD3<Float>]] = [:]
    var fallback: [PartParallax.Group: (z: Float, weight: Float)] = [:]

    init(parts: PartLayers, drawOrder: [String], depth: PartDepthMap) {
        width = parts.width
        height = parts.height
        mapping = parts.mapping
        let n = width * height
        let order = drawOrder.filter { $0 != "head" && parts.tags.contains($0) }
        let layers = Self.hiddenColoursFromShown(order.map { parts.layer($0)! }, width: width, height: height)
        let isFront = order.map { PartParallax.frontTags.contains($0) }
        let isBack = order.map { PartParallax.backTags.contains($0) }
        let isFeature = order.map { PartParallax.featureTags.contains($0) }
        let isBacking = order.map { !PartModelDescription.headParts.contains($0) }
        front = [Float](repeating: 0, count: n * 4)
        back = front; rest = front; restHead = front; restBacking = front
        visibleFront = [Float](repeating: 0, count: n)
        visibleBack = visibleFront
        nearShown = visibleFront
        for i in 0..<n {
            var f = SIMD4<Float>.zero, b = f, r = f, rh = f, rb = f
            for k in order.indices {
                let layer = layers[k]
                let a = Float(layer[i * 4 + 3]) / 255
                guard a > 0 else { continue }
                let p = SIMD4(Float(layer[i * 4]) / 255 * a, Float(layer[i * 4 + 1]) / 255 * a,
                              Float(layer[i * 4 + 2]) / 255 * a, a)
                if isFront[k] { f = p + f * (1 - a); continue }
                if isBack[k] { b = p + b * (1 - a); continue }
                r = p + r * (1 - a)
                if !isFeature[k] { rh = p + rh * (1 - a) }
                if isBacking[k] { rb = p + rb * (1 - a) }
            }
            for c in 0..<4 {
                front[i * 4 + c] = f[c]; back[i * 4 + c] = b[c]; rest[i * 4 + c] = r[c]
                restHead[i * 4 + c] = rh[c]; restBacking[i * 4 + c] = rb[c]
            }
            var through: Float = 1, vf: Float = 0, vb: Float = 0
            for k in order.indices.reversed() {
                let a = Float(layers[k][i * 4 + 3]) / 255
                guard a > 0 else { continue }
                if isFront[k] { vf += through * a }
                if isBack[k] { vb += through * a }
                through *= 1 - a
            }
            visibleFront[i] = vf
            visibleBack[i] = vb
            nearShown[i] = 1 - vf - vb - through > 0.5 ? 1 : 0
        }

        for tag in PartParallax.pulledTags {
            guard let kT = order.firstIndex(of: tag) else { continue }
            var visible = [Float](repeating: 0, count: n), behind = [Float](repeating: 0, count: n * 4)
            for i in 0..<n where layers[kT][i * 4 + 3] > 0 {
                var through: Float = 1, clear: Float = 1
                for k in order.indices {
                    let a = Float(layers[k][i * 4 + 3]) / 255
                    if k > kT { through *= 1 - a }
                    clear *= 1 - a
                }
                // Its share of what the parts give there: where the parts are
                // faint (a thin chain, a dangling jewel, an edge) and nothing
                // else claims the pixel, it is all the piece's, or a faint copy
                // stays behind when the piece moves. Then mostly one or the other.
                let share = through * Float(layers[kT][i * 4 + 3]) / 255 / max(1 - clear, 1e-3)
                visible[i] = Interpolation.smoothstep(0.3, 0.7, share)
            }
            // Specks of it far from its main pieces (a few pixels by the shoes
            // called an arm) stay with the body: in the piece they would move
            // with it, and stretch its extent.
            visible = Self.keepingMainRegions(visible, width: width, height: height)
            // The piece takes its edge (the line art around it) whole, or a
            // faint outline stays behind where it was.
            visible = Self.maxFiltered(visible, width: width, height: height, radius: PartParallax.pulledEdge)
            for i in 0..<n where visible[i] > 0 {
                var p = SIMD4<Float>.zero
                for k in 0..<kT where !isFront[k] && !isBack[k] {
                    let a = Float(layers[k][i * 4 + 3]) / 255
                    guard a > 0 else { continue }
                    p = SIMD4(Float(layers[k][i * 4]) / 255 * a, Float(layers[k][i * 4 + 1]) / 255 * a,
                              Float(layers[k][i * 4 + 2]) / 255 * a, a) + p * (1 - a)
                }
                for c in 0..<4 { behind[i * 4 + c] = p[c] }
            }
            pulledVisible[tag] = visible
            pulledBehind[tag] = behind
        }

        let legs = order.indices.filter { ["legwear", "footwear"].contains(order[$0]) }
        if !legs.isEmpty {
            let cover = (0..<n).map { i in 1 - legs.reduce(Float(1)) { $0 * (1 - Float(layers[$1][i * 4 + 3]) / 255) } }
            legCover = Self.boxBlur(cover, width: width, height: height, channels: 1, radius: max(2, width / 80))
        }

        let reach = max(2, height / 50)
        nearShown = Self.boxBlur(Self.dilated(nearShown, width: width, height: height, radius: reach),
                                 width: width, height: height, channels: 1, radius: max(1, reach / 2))

        // Depth: each group's visible parts, weighted by how much of them shows.
        gridWidth = (width + gridStep - 1) / gridStep
        gridHeight = (height + gridStep - 1) / gridStep
        let gn = gridWidth * gridHeight
        var planes: [[Float]] = []
        for tag in order {
            planes.append(depth.canvasPlane(tag, canvasWidth: gridWidth, canvasHeight: gridHeight)
                ?? [Float](repeating: depth.means[tag] ?? FixedPartDepth.unknownDepth, count: gn))
        }
        let weights = order.map(PartParallax.Settings.motionWeight)
        var fs = [SIMD3<Float>](repeating: .zero, count: gn), bs = fs, rs = fs
        for gy in 0..<gridHeight {
            for gx in 0..<gridWidth {
                let x = min(width - 1, Int((Float(gx) + 0.5) * Float(width) / Float(gridWidth)))
                let y = min(height - 1, Int((Float(gy) + 0.5) * Float(height) / Float(gridHeight)))
                let i = y * width + x, g = gy * gridWidth + gx
                var tf: Float = 1, tb: Float = 1, tr: Float = 1
                for k in order.indices.reversed() {
                    let a = Float(layers[k][i * 4 + 3]) / 255
                    guard a > 0 else { continue }
                    let z = planes[k][g]
                    if isFront[k] {
                        let w = tf * a; tf *= 1 - a
                        fs[g] += SIMD3(w * z, w * weights[k], w)
                    } else if isBack[k] {
                        let w = tb * a; tb *= 1 - a
                        bs[g] += SIMD3(w * z, w * weights[k], w)
                    } else {
                        let w = tr * a; tr *= 1 - a
                        rs[g] += SIMD3(w * z, w * weights[k], w)
                    }
                }
            }
        }
        stats = [.front: fs, .back: bs, .rest: rs]
        for (group, values) in stats {
            let sum = values.reduce(SIMD3<Float>.zero, +)
            fallback[group] = sum.z > 0 ? (sum.x / sum.z, sum.y / sum.z) : (FixedPartDepth.unknownDepth, 0.2)
        }
    }

    /// Continuous canvas pixel coordinates (centres at integers) of a picture point.
    func canvasPoint(_ p: SIMD2<Float>) -> SIMD2<Float> {
        SIMD2((p.x - Float(mapping.cropX) + Float(mapping.padX)) * Float(mapping.canvasWidth) / Float(mapping.paddedWidth) - 0.5,
              (p.y - Float(mapping.cropY) + Float(mapping.padY)) * Float(mapping.canvasHeight) / Float(mapping.paddedHeight) - 0.5)
    }

    /// Depth and motion weight of a group around a picture point (`reach` picture pixels).
    func depth(_ group: PartParallax.Group, sourcePoint: SIMD2<Float>, reach: Float) -> (z: Float, weight: Float) {
        let c = canvasPoint(sourcePoint)
        let scale = Float(mapping.canvasWidth) / Float(mapping.paddedWidth) / Float(gridStep)
        let gx = (c.x + 0.5) / Float(gridStep) - 0.5, gy = (c.y + 0.5) / Float(gridStep) - 0.5
        let r = max(0.5, reach * scale)
        let x0 = max(0, Int((gx - r).rounded(.down))), x1 = min(gridWidth - 1, Int((gx + r).rounded(.up)))
        let y0 = max(0, Int((gy - r).rounded(.down))), y1 = min(gridHeight - 1, Int((gy + r).rounded(.up)))
        let values = stats[group]!
        var sum = SIMD3<Float>.zero
        if x0 <= x1, y0 <= y1 {
            for y in y0...y1 { for x in x0...x1 { sum += values[y * gridWidth + x] } }
        }
        let fallback = fallback[group]!
        guard sum.z > 0.05 else { return fallback }
        // Thin coverage blends toward the group's own average.
        let t = min(1, sum.z / 1)
        return (fallback.z + (sum.x / sum.z - fallback.z) * t, fallback.weight + (sum.y / sum.z - fallback.weight) * t)
    }

    /// Each part's hidden area coloured like the same part where it shows
    /// nearby (a wide normalized blur of its visible colour). The parts' own
    /// guess for what is hidden leans toward what covers it: back hair behind
    /// the face comes out face-coloured, the neck under the chin blushes.
    static func hiddenColoursFromShown(_ layers: [[UInt8]], width: Int, height: Int) -> [[UInt8]] {
        let n = width * height
        var result = layers
        var through = [Float](repeating: 1, count: n)
        let radius = max(2, height / 24)
        // Front to back, so `through` is what reaches each part.
        for k in layers.indices.reversed() {
            let layer = layers[k]
            var shownFraction = [Float](repeating: 0, count: n)
            var weighted = [Float](repeating: 0, count: n * 4)
            var hidden = false
            for i in 0..<n {
                let a = Float(layer[i * 4 + 3]) / 255
                guard a > 0 else { continue }
                let f = through[i]
                shownFraction[i] = f
                through[i] *= 1 - a
                if f < 0.95 { hidden = true }
                guard f > 0.5 else { continue }
                let w = a * f
                for c in 0..<3 { weighted[i * 4 + c] = Float(layer[i * 4 + c]) / 255 * w }
                weighted[i * 4 + 3] = w
            }
            guard hidden else { continue }
            for _ in 0..<2 { weighted = boxBlur(weighted, width: width, height: height, channels: 4, radius: radius) }
            var out = layer
            for i in 0..<n where layer[i * 4 + 3] > 0 && shownFraction[i] < 0.999 {
                let w = weighted[i * 4 + 3]
                guard w > 0.001 else { continue }
                let f = shownFraction[i]
                for c in 0..<3 {
                    let own = Float(layer[i * 4 + c]) / 255, spread = weighted[i * 4 + c] / w
                    out[i * 4 + c] = UInt8(min(max((own * f + spread * (1 - f)) * 255 + 0.5, 0), 255))
                }
            }
            result[k] = out
        }
        return result
    }

    static func boxBlur(_ plane: [Float], width: Int, height: Int, channels: Int, radius: Int) -> [Float] {
        func pass(_ input: [Float], count: Int, lines: Int, index: (Int, Int) -> Int) -> [Float] {
            var out = input
            var prefix = [Float](repeating: 0, count: count + 1)
            for line in 0..<lines {
                for c in 0..<channels {
                    for i in 0..<count { prefix[i + 1] = prefix[i] + input[index(line, i) * channels + c] }
                    for i in 0..<count {
                        let lo = max(0, i - radius), hi = min(count, i + radius + 1)
                        out[index(line, i) * channels + c] = (prefix[hi] - prefix[lo]) / Float(hi - lo)
                    }
                }
            }
            return out
        }
        let rows = pass(plane, count: width, lines: height) { line, i in line * width + i }
        return pass(rows, count: height, lines: width) { line, i in i * width + line }
    }

    /// Largest value within a square of `radius`, rows then columns.
    /// `plane` without the regions (8-connected, above 0.05) that are small
    /// beside its largest and lie further than 4% of the canvas from every
    /// large one; what hangs close by (a jewel on a chain) stays.
    static func keepingMainRegions(_ plane: [Float], width: Int, height: Int) -> [Float] {
        var label = [Int32](repeating: -1, count: plane.count)
        var regions: [(area: Int, minX: Int, minY: Int, maxX: Int, maxY: Int)] = []
        var stack: [Int] = []
        for start in plane.indices where plane[start] > 0.05 && label[start] < 0 {
            let id = Int32(regions.count)
            var region = (area: 0, minX: width, minY: height, maxX: -1, maxY: -1)
            label[start] = id
            stack.append(start)
            while let i = stack.popLast() {
                let x = i % width, y = i / width
                region.area += 1
                region.minX = min(region.minX, x); region.maxX = max(region.maxX, x)
                region.minY = min(region.minY, y); region.maxY = max(region.maxY, y)
                for dy in -1...1 {
                    for dx in -1...1 where dx != 0 || dy != 0 {
                        let nx = x + dx, ny = y + dy
                        guard nx >= 0, ny >= 0, nx < width, ny < height else { continue }
                        let j = ny * width + nx
                        if plane[j] > 0.05, label[j] < 0 { label[j] = id; stack.append(j) }
                    }
                }
            }
            regions.append(region)
        }
        guard let largest = regions.map(\.area).max(), regions.count > 1 else { return plane }
        let large = regions.filter { $0.area * 5 >= largest }
        let reach = max(width, height) * 4 / 100
        let keep = regions.map { region in
            large.contains { other in
                max(other.minX - region.maxX, region.minX - other.maxX, 0) <= reach
                    && max(other.minY - region.maxY, region.minY - other.maxY, 0) <= reach
            }
        }
        guard keep.contains(false) else { return plane }
        var out = plane
        for i in out.indices where label[i] >= 0 && !keep[Int(label[i])] { out[i] = 0 }
        return out
    }

    static func maxFiltered(_ plane: [Float], width: Int, height: Int, radius: Int) -> [Float] {
        guard radius > 0 else { return plane }
        func pass(_ input: [Float], count: Int, lines: Int, index: (Int, Int) -> Int) -> [Float] {
            var out = input
            for line in 0..<lines {
                for i in 0..<count {
                    var m: Float = 0
                    for j in max(0, i - radius)...min(count - 1, i + radius) { m = max(m, input[index(line, j)]) }
                    out[index(line, i)] = m
                }
            }
            return out
        }
        let rows = pass(plane, count: width, lines: height) { line, i in line * width + i }
        return pass(rows, count: height, lines: width) { line, i in i * width + line }
    }

    /// Max filter (a square of `radius`), rows then columns.
    static func dilated(_ plane: [Float], width: Int, height: Int, radius: Int) -> [Float] {
        func pass(_ input: [Float], count: Int, lines: Int, index: (Int, Int) -> Int) -> [Float] {
            var out = input
            for line in 0..<lines {
                // Distance to the nearest set pixel, forward and back.
                var last = -Int.max / 2
                var nearest = [Int](repeating: Int.max / 2, count: count)
                for i in 0..<count {
                    if input[index(line, i)] > 0 { last = i }
                    nearest[i] = i - last
                }
                last = Int.max / 2
                for i in stride(from: count - 1, through: 0, by: -1) {
                    if input[index(line, i)] > 0 { last = i }
                    nearest[i] = min(nearest[i], last - i)
                }
                for i in 0..<count { out[index(line, i)] = nearest[i] <= radius ? 1 : 0 }
            }
            return out
        }
        let rows = pass(plane, count: width, lines: height) { line, i in line * width + i }
        return pass(rows, count: height, lines: width) { line, i in i * width + line }
    }

    private func sample(_ plane: [Float], channels: Int, _ c: SIMD2<Float>) -> SIMD4<Float> {
        guard c.x > -1, c.y > -1, c.x < Float(width), c.y < Float(height) else { return .zero }
        let x0 = Int(c.x.rounded(.down)), y0 = Int(c.y.rounded(.down))
        let fx = c.x - Float(x0), fy = c.y - Float(y0)
        var out = SIMD4<Float>.zero
        for (dy, wy) in [(0, 1 - fy), (1, fy)] {
            let yy = min(max(y0 + dy, 0), height - 1)
            for (dx, wx) in [(0, 1 - fx), (1, fx)] {
                let xx = min(max(x0 + dx, 0), width - 1)
                let w = wx * wy
                guard w > 0 else { continue }
                let i = (yy * width + xx) * channels
                for k in 0..<channels { out[k] += plane[i + k] * w }
            }
        }
        return out
    }

    /// `texture` (cut at `origin` of the picture) with the hair's share of
    /// every pixel replaced by what lies behind the hair.
    func removingHair(_ texture: Bitmap, origin: (x: Int, y: Int), source: Bitmap, kind: PartParallax.Replacement,
                      ownership: HeadRegionProfile?) -> Bitmap {
        var out = texture
        for ty in 0..<texture.height {
            for tx in 0..<texture.width {
                let p = texture.rgba(x: tx, y: ty)
                guard p.w > 0 else { continue }
                let sx = origin.x + tx, sy = origin.y + ty
                let sourceAlpha = source.alpha(x: sx, y: sy)
                guard sourceAlpha > 0.02 else { continue }
                let c = canvasPoint(SIMD2(Float(sx) + 0.5, Float(sy) + 0.5))
                var v = sample(visibleFront, channels: 1, c).x + sample(visibleBack, channels: 1, c).x
                var behind: SIMD4<Float>
                let near = sample(nearShown, channels: 1, c).x
                switch kind {
                case .head: behind = sample(restHead, channels: 4, c) * near
                case .all: behind = sample(rest, channels: 4, c) * near
                case .body:
                    behind = sample(rest, channels: 4, c) * near
                    // Inside the head's area the body layer shows only what the
                    // parts put behind the head (neck, clothes); the standard
                    // repair there (a blur of the hair) gives way to the back
                    // hair layer behind it.
                    let own = Interpolation.smoothstep(0.01, 0.10, ownership?.ownershipWeight(x: CGFloat(sx), y: CGFloat(sy)) ?? 0)
                    if own > 0 {
                        v += (1 - v) * own
                        behind += (sample(restBacking, channels: 4, c) * near - behind) * own
                    }
                }
                v = min(max(v, 0), 1)
                guard v > 0.002 else { continue }
                // The layer's own cut (feather, ownership) applies to the replacement too.
                let coverage = min(1, p.w / sourceAlpha)
                out.setRGBA(x: tx, y: ty, p * (1 - v) + behind * (v * coverage))
            }
        }
        return out
    }

    /// `texture` with the pulled parts' share of every pixel replaced by what
    /// lies behind them, so pulling one away shows that.
    func removingPulled(_ texture: Bitmap, tags: Set<String>, origin: (x: Int, y: Int), source: Bitmap) -> Bitmap {
        let planes = tags.compactMap { tag in pulledVisible[tag].flatMap { v in pulledBehind[tag].map { (v, $0) } } }
        guard !planes.isEmpty else { return texture }
        var out = texture
        for ty in 0..<texture.height {
            for tx in 0..<texture.width {
                let p = texture.rgba(x: tx, y: ty)
                guard p.w > 0 else { continue }
                let sx = origin.x + tx, sy = origin.y + ty
                let sourceAlpha = source.alpha(x: sx, y: sy)
                guard sourceAlpha > 0.02 else { continue }
                let c = canvasPoint(SIMD2(Float(sx) + 0.5, Float(sy) + 0.5))
                var share: Float = 0, behind = SIMD4<Float>.zero
                for (visible, under) in planes {
                    let v = sample(visible, channels: 1, c).x
                    guard v > 0.002 else { continue }
                    share += v
                    behind += sample(under, channels: 4, c) * v
                }
                guard share > 0.002 else { continue }
                if share > 1 { behind /= share; share = 1 }
                let coverage = min(1, p.w / sourceAlpha)
                out.setRGBA(x: tx, y: ty, p * (1 - share) + behind * coverage)
            }
        }
        return out
    }

    /// How much the legs lie behind the picture point (0...1).
    func legCover(at point: SIMD2<Float>) -> Float {
        guard let legCover else { return 0 }
        return min(max(sample(legCover, channels: 1, canvasPoint(point)).x, 0), 1)
    }

    /// A pulled part as a layer: where it shows, the body layer's own pixels
    /// (`body`, placed at `bodyOrigin` in the picture), as much of them as the
    /// part gives; the body keeps the rest (`removingPulled`), so at rest the
    /// two show what the body showed. Only what shows: the parts in front of it
    /// stay on the body layer, so its hidden share would cover them.
    /// `xRange` keeps only that span of picture columns (one arm of the two).
    func pulledLayer(_ tag: String, source: Bitmap, body: Bitmap, bodyOrigin: (x: Int, y: Int),
                     xRange: ClosedRange<Float>? = nil) -> (CGRect, Bitmap)? {
        guard let visible = pulledVisible[tag] else { return nil }
        let sx = Float(mapping.paddedWidth) / Float(mapping.canvasWidth)
        let sy = Float(mapping.paddedHeight) / Float(mapping.canvasHeight)
        func pictureX(_ x: Int) -> Float { Float(x) * sx - Float(mapping.padX) + Float(mapping.cropX) }
        func pictureY(_ y: Int) -> Float { Float(y) * sy - Float(mapping.padY) + Float(mapping.cropY) }
        var minX = width, minY = height, maxX = -1, maxY = -1
        var total: Float = 0
        for y in 0..<height {
            for x in 0..<width where visible[y * width + x] > 0.1 {
                if let xRange, !xRange.contains(pictureX(x) + sx / 2) { continue }
                minX = min(minX, x); maxX = max(maxX, x); minY = min(minY, y); maxY = max(maxY, y)
                total += visible[y * width + x]
            }
        }
        // Too small to be worth pulling.
        guard maxX >= minX, total > Float(width * height) / 400 else { return nil }
        var x0 = max(0, Int(pictureX(minX).rounded(.down)) - 2)
        var x1 = min(source.width, Int(pictureX(maxX + 1).rounded(.up)) + 2)
        if let xRange {
            x0 = max(x0, Int(max(xRange.lowerBound, 0).rounded(.down)))
            x1 = min(x1, Int(min(xRange.upperBound, Float(source.width)).rounded(.up)))
        }
        let y0 = max(0, Int(pictureY(minY).rounded(.down)) - 2)
        let y1 = min(source.height, Int(pictureY(maxY + 1).rounded(.up)) + 2)
        guard x1 - x0 >= 4, y1 - y0 >= 4 else { return nil }
        var texture = Bitmap(width: x1 - x0, height: y1 - y0)
        for y in 0..<texture.height {
            for x in 0..<texture.width {
                let bx = x0 + x - bodyOrigin.x, by = y0 + y - bodyOrigin.y
                guard bx >= 0, by >= 0, bx < body.width, by < body.height else { continue }
                let p = body.rgba(x: bx, y: by)
                // Where the body keeps the pixel whole (`removingPulled`), so does the piece.
                guard p.w > 0.002, source.alpha(x: x0 + x, y: y0 + y) > 0.02 else { continue }
                let c = canvasPoint(SIMD2(Float(x0 + x) + 0.5, Float(y0 + y) + 0.5))
                let v = min(max(sample(visible, channels: 1, c).x, 0), 1)
                guard v > 0.002 else { continue }
                texture.setRGBA(x: x, y: y, p * v)
            }
        }
        return (CGRect(x: x0, y: y0, width: x1 - x0, height: y1 - y0), texture)
    }

    /// The front or back hair as a layer of the picture: its rectangle and texture.
    func layer(_ group: PartParallax.Group, source: Bitmap) -> (CGRect, Bitmap)? {
        let plane = group == .front ? front : back
        let visible = group == .front ? visibleFront : visibleBack
        var minX = width, minY = height, maxX = -1, maxY = -1
        var total: Float = 0
        for y in 0..<height {
            for x in 0..<width where plane[(y * width + x) * 4 + 3] > 2.0 / 255 {
                minX = min(minX, x); maxX = max(maxX, x); minY = min(minY, y); maxY = max(maxY, y)
                total += plane[(y * width + x) * 4 + 3]
            }
        }
        // Too little hair to be worth a layer.
        guard maxX >= minX, total > 64 else { return nil }
        let sx = Float(mapping.paddedWidth) / Float(mapping.canvasWidth)
        let sy = Float(mapping.paddedHeight) / Float(mapping.canvasHeight)
        let x0 = max(0, Int((Float(minX) * sx - Float(mapping.padX) + Float(mapping.cropX)).rounded(.down)) - 2)
        let y0 = max(0, Int((Float(minY) * sy - Float(mapping.padY) + Float(mapping.cropY)).rounded(.down)) - 2)
        let x1 = min(source.width, Int((Float(maxX + 1) * sx - Float(mapping.padX) + Float(mapping.cropX)).rounded(.up)) + 2)
        let y1 = min(source.height, Int((Float(maxY + 1) * sy - Float(mapping.padY) + Float(mapping.cropY)).rounded(.up)) + 2)
        guard x1 - x0 >= 4, y1 - y0 >= 4 else { return nil }
        var texture = Bitmap(width: x1 - x0, height: y1 - y0)
        for y in 0..<texture.height {
            for x in 0..<texture.width {
                let c = canvasPoint(SIMD2(Float(x0 + x) + 0.5, Float(y0 + y) + 0.5))
                var p = sample(plane, channels: 4, c)
                guard p.w > 0.002 else { continue }
                // Where the hair shows, its colour comes from the picture at
                // full resolution; only the hidden part keeps the prediction.
                // Where the hair shows, its colour comes from the picture at
                // full resolution.
                let s = source.rgba(x: x0 + x, y: y0 + y)
                let shown = min(max(sample(visible, channels: 1, c).x / p.w, 0), 1)
                if s.w > 0.02, shown > 0 {
                    let predicted = SIMD3(p.x, p.y, p.z) / p.w, picture = SIMD3(s.x, s.y, s.z) / s.w
                    p = SIMD4((predicted + (picture - predicted) * shown) * p.w, p.w)
                }
                texture.setRGBA(x: x, y: y, p)
            }
        }
        return (CGRect(x: x0, y: y0, width: x1 - x0, height: y1 - y0), texture)
    }
}

extension Bitmap {
    /// Per row, the first and last column whose alpha passes `threshold`, or nil.
    func rowExtents(threshold: Float) -> [(Int, Int)?] {
        (0..<height).map { y in
            var first: Int?, last: Int?
            for x in 0..<width where alpha(x: x, y: y) > threshold {
                if first == nil { first = x }
                last = x
            }
            return first.flatMap { f in last.map { (f, $0) } }
        }
    }

    /// Mean column of what shows in the top (or lowest) `rows` rows that
    /// show anything, or nil when there are none.
    func centroidX(rows: Int, fromTop: Bool) -> Int? {
        var sum: Float = 0, weight: Float = 0
        var found = 0
        for y in fromTop ? Array(0..<height) : Array((0..<height).reversed()) where found < rows {
            var any = false
            for x in 0..<width {
                let a = alpha(x: x, y: y)
                guard a > 0.1 else { continue }
                sum += Float(x) * a; weight += a; any = true
            }
            if any { found += 1 }
        }
        return weight > 0 ? Int(sum / weight) : nil
    }
}
