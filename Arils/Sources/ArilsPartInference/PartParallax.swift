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
protocol ParallaxCanvasOps {
    func layer(_ group: PartParallax.Group, source: Bitmap) throws -> (CGRect, Bitmap)?
    func pulledLayer(_ tag: String, source: Bitmap, body: Bitmap, bodyOrigin: (x: Int, y: Int),
                     xRange: ClosedRange<Float>?, minimumAreaDivisor: Float) throws -> (CGRect, Bitmap)?
    func removingHair(_ texture: Bitmap, origin: (x: Int, y: Int), source: Bitmap,
                      kind: PartParallax.Replacement, ownership: HeadRegionProfile?,
                      removingFront: Bool, removingBack: Bool, removingEyebrow: Bool) throws -> Bitmap
    mutating func limitPulledVisibility(_ tag: String, to ranges: [ClosedRange<Float>]) throws
    func removingPulled(_ texture: Bitmap, tags: Set<String>, origin: (x: Int, y: Int), source: Bitmap) throws -> Bitmap
    func depthBatch(_ group: PartParallax.Group, sourcePoints: [SIMD2<Float>], reach: Float) throws -> (z: [Float], weight: [Float])
    func exposedLegCoverBatch(at points: [SIMD2<Float>]) throws -> [Float]
}

public enum PartParallax {
    public static let hairFrontID = "hairFrontParts"
    public static let hairBackID = "hairBackParts"
    /// Clothing and accessories the pointer can pull and See-through can move:
    /// hem (skirt, shorts, trousers), each arm/sleeve, neckwear (ribbon/tie/scarf),
    /// wings, tail, hanging objects/charms, eyebrows and earwear.
    public static let hemID = "hemParts"
    public static let armLeftID = "armLeftParts"
    public static let armRightID = "armRightParts"
    public static let neckwearID = "neckwearParts"
    public static let wingsID = "wingsParts"
    public static let tailID = "tailParts"
    public static let objectsID = "objectsParts"
    public static let eyebrowID = "eyebrowParts"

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
    static let eyebrowTags: Set<String> = ["eyebrow"]
    /// Parts the standard head layer has cut out and repaired (they blink, open or lift).
    static let featureTags: Set<String> = ["eyewhite", "irides", "eyelash", "mouth", "eyebrow"]
    /// Parts that become body-attached clothing/accessory layers the pointer can pull.
    static let pulledTags: [String] = ["bottomwear", "handwear", "neckwear", "wings", "tail", "objects"]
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
                             backend: CoreBackend = .automatic,
                             poseSweep: PoseSweepPlan = .seeThroughHead) -> (build: RigLayerBuild, summary: Summary)? {
#if CASTOR_RUST_CORE
        if backend.runsRust(.partParallax) {
            do {
                let result = try rustApply(to: build, source: source, parts: parts, depth: depth,
                                           drawOrder: drawOrder, settings: settings, poseSweep: poseSweep)
                RustCoreActivity.recordRust(.partParallax)
                return result
            } catch {
                // RustInferFailure only; never let a Rust failure escape apply.
                RustCoreActivity.recordFallback(.partParallax)
            }
        }
#endif
        return applyInSwift(to: build, source: source, parts: parts, depth: depth,
                            drawOrder: drawOrder, settings: settings, poseSweep: poseSweep)
    }

    static func validInputs(to build: RigLayerBuild, source: Bitmap, parts: PartLayers)
        -> (head: AvatarPart, bodyID: String)? {
        guard parts.mapping.sourceWidth == source.width, parts.mapping.sourceHeight == source.height,
              build.rig.imageWidth == source.width, build.rig.imageHeight == source.height,
              let head = build.rig.firstPart(ofKind: .head), let bodyID = head.parentID,
              build.rig.part(withID: bodyID) != nil, build.rig.part(withID: hairFrontID) == nil,
              build.rig.part(withID: hairBackID) == nil else { return nil }
        return (head, bodyID)
    }

    private static func applyInSwift(to build: RigLayerBuild, source: Bitmap, parts: PartLayers, depth: PartDepthMap,
                                     drawOrder: [String], settings: Settings,
                                     poseSweep: PoseSweepPlan) -> (build: RigLayerBuild, summary: Summary)? {
        guard let inputs = validInputs(to: build, source: source, parts: parts) else { return nil }
        var canvas = CanvasPlanes(parts: parts, drawOrder: drawOrder, depth: depth)
        // CanvasPlanes operations do not throw; this cannot fail.
        return try! applyBody(canvas: &canvas, to: build, source: source, parts: parts, depth: depth,
                              drawOrder: drawOrder, settings: settings, poseSweep: poseSweep,
                              head: inputs.head, bodyID: inputs.bodyID)
    }

    static func applyBody<C: ParallaxCanvasOps>(
        canvas: inout C, to build: RigLayerBuild, source: Bitmap, parts: PartLayers, depth: PartDepthMap,
        drawOrder: [String], settings: Settings, poseSweep: PoseSweepPlan,
        head: AvatarPart, bodyID: String
    ) throws -> (build: RigLayerBuild, summary: Summary)? {
        let pivot = depth.means["face"] ?? FixedPartDepth.defaults["face"] ?? 0.5
        // A hair group too small to become its own layer must stay on the
        // standard layers: removing it there without adding a layer would
        // erase the strands completely.
        let eyebrowLayer = try canvas.layer(.eyebrow, source: source)
        let frontLayer = try canvas.layer(.front, source: source)
        let backLayer = try canvas.layer(.back, source: source)

        var layers = build.layers
        var rig = build.rig
        let followRig = rig
        let ownership = HeadRegionProfile(plan: build.plan)

        // 1. Take the hair off the standard layers.
        for part in rig.parts {
            guard let texture = layers[part.id], part.id != "mouthCavity" else { continue }
            let kind: Replacement = part.id == bodyID ? .body : part.id == head.id ? .head : .all
            layers[part.id] = try canvas.removingHair(texture, origin: origin(part.rect), source: source, kind: kind,
                                                      ownership: kind == .body ? ownership : nil,
                                                      removingFront: frontLayer != nil, removingBack: backLayer != nil,
                                                      removingEyebrow: kind == .head && eyebrowLayer != nil)
        }

        // 2. The hair layers (and See-through eyebrow layer behind front hair).
        var added: [String] = []
        if let (rect, texture) = eyebrowLayer {
            let mesh = gridMesh(rect, columns: 8)
            let travel = min(Float(head.rect.height) * 0.038, max(2, Float(rect.height) * 0.45))
            rig.parts.append(AvatarPart(
                id: eyebrowID, kind: .accessory, parentID: head.id, rect: rect, pivot: SIMD2(0.5, 0.5),
                zOrder: 35, mesh: mesh,
                deformations: [.translate(parameter: .eyebrowY, gainX: 0, gainY: -travel / Float(max(1, rect.height)))]))
            if !rig.parameters.contains(where: { $0.id == .eyebrowY }),
               let desc = StandardParameters.descriptor(for: .eyebrowY) {
                rig.parameters.append(desc)
            }
            layers[eyebrowID] = texture
            added.append(eyebrowID)
        }
        if let (rect, texture) = frontLayer {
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
        if let (rect, texture) = backLayer {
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

        // 3. Clothing & accessories the pointer can pull, cut from the body like the hair.
        added += try addPulledClothes(rig: &rig, layers: &layers, canvas: &canvas, source: source,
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
            let group: Group = part.id == hairFrontID ? .front : isBack ? .back : part.id == eyebrowID ? .eyebrow : .rest
            let reach = cellReach(part)
            let vertices = part.mesh.vertices
            let sampled = try canvas.depthBatch(group, sourcePoints: vertices, reach: reach)
            let shifts = vertices.indices.map { i -> Float in
                let z = sampled.z[i], weight = sampled.weight[i]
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

    /// Largest sideways swing of the hair and secondary layers, as a fraction of the head's width.
    static let frontSwing: Float = 0.048
    static let backSwing: Float = 0.12
    static let hemSwing: Float = 0.065
    static let neckwearSwing: Float = 0.055
    static let wingSwing: Float = 0.05
    static let tailSwing: Float = 0.085
    static let objectsSwing: Float = 0.06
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

    /// A pull pinches the cloth at the held spot and draws it toward the
    /// viewer (`ClothPinch`): the cloth around the spot gathers toward it,
    /// up to `hemGather` / `armGather` of the way across and down, and the
    /// spot leans after the hand. The hem: the pull reaches `hemSpread` of
    /// the hem's width around the spot, which leans up to `hemReach` of the
    /// width sideways and of the height down; the waist and the cloth over
    /// the legs stay. An arm: the pull reaches `armSpread` of the arm's
    /// length, the spot leans up to `armReach` of it; the shoulder, the cuff
    /// and the hand stay.
    static let hemReach = SIMD2<Float>(0.06, 0.05)
    static let hemSpread: Float = 0.14
    static let hemGather = SIMD2<Float>(0.5, 0.3)
    static let armReach: Float = 0.08
    static let armSpread: Float = 0.16
    static let armGather = SIMD2<Float>(0.5, 0.4)

    /// The hem, arms, neckwear, wings, tail and dangling objects layers, their
    /// pull/sway/rotation bindings, and the body without them (backed by
    /// See-through's inpainted layers underneath).
    static func addPulledClothes<C: ParallaxCanvasOps>(
        rig: inout AvatarRig, layers: inout [String: Bitmap], canvas: inout C,
        source: Bitmap, bodyID: String, head: CGRect
    ) throws -> [String] {
        guard let bodyIndex = rig.parts.firstIndex(where: { $0.id == bodyID }),
              let bodyTexture = layers[bodyID] else { return [] }
        let body = rig.parts[bodyIndex]
        let centre = Float(head.midX)
        var added: [String] = []
        var cut: Set<String> = []
        func ensureParameter(_ id: ParameterID) {
            guard !rig.parameters.contains(where: { $0.id == id }),
                  let descriptor = StandardParameters.descriptor(for: id) else { return }
            rig.parameters.append(descriptor)
        }
        func ensureSway(_ channel: SwayChannel) {
            ensureParameter(channel.output)
            guard !rig.physics.channels.contains(where: { $0.output == channel.output }) else { return }
            rig.physics.channels.append(channel)
        }
        func add(_ part: AvatarPart, _ texture: Bitmap) {
            rig.parts.append(part)
            layers[part.id] = texture
            for descriptor in ClothPullParameters.descriptors(part.id) where !rig.parameters.contains(where: { $0.id == descriptor.id }) {
                rig.parameters.append(descriptor)
            }
            added.append(part.id)
        }

        if let (rect, texture) = try canvas.pulledLayer("bottomwear", source: source, body: bodyTexture, bodyOrigin: origin(body.rect), xRange: nil, minimumAreaDivisor: 400) {
            let mesh = gridMesh(rect, columns: 24)
            let width = Float(rect.width), height = Float(max(1, rect.height))
            let spread = hemSpread * width
            let (opaqueTop, opaqueBottom) = texture.opaqueRowBounds()
            let topY = Float(rect.minY) + Float(opaqueTop)
            let opaqueHeight = Float(max(1, opaqueBottom - opaqueTop + 1))
            // Ramp from pinned waist to full freedom over at most ~28% of the
            // skirt or ~72% of head height, so long hanging ribbons/trains do
            // not freeze the main skirt ruffles above them.
            let waistRamp = max(6, min(opaqueHeight * 0.28, Float(head.height) * 0.72))
            // See-through paints the legs underneath on `body`, so opaque skirt
            // fabric over hidden thighs stays pullable. Only taper freedom where
            // legs actually show through a sheer skirt or leak past the hem.
            let exposedCover = try canvas.exposedLegCoverBatch(at: mesh.vertices)
            let hang = mesh.vertices.enumerated().map { i, vertex in
                let waistFree = Interpolation.smoothstep(waistRamp * 0.22, waistRamp, vertex.y - topY)
                let exposedLegs = exposedCover[i]
                return waistFree * (1 - Interpolation.smoothstep(0.25, 0.65, exposedLegs))
            }
            ensureSway(SwayChannel(output: .hemSway, frequency: 0.85, dampingRatio: 0.24, headDrive: 0.85, breeze: 0.22))
            add(AvatarPart(id: hemID, kind: .accessory, parentID: bodyID, rect: rect, pivot: SIMD2(0.5, 0),
                           zOrder: 2, mesh: mesh,
                           deformations: [
                            pinch(hemID, radius: spread, gather: hemGather,
                                  reach: SIMD2(width, height) * hemReach, freedom: hang),
                            .regionSway(parameter: .hemSway, region: CGRect(x: 0, y: 0.12, width: 1, height: 0.88),
                                        axis: .horizontal, profile: .rampDown,
                                        gain: swayGain(swing: hemSwing, head: head, layer: rect)),
                           ]),
                texture)
            cut.insert("bottomwear")
        }

        var extractedArmRanges: [ClosedRange<Float>] = []
        var extractedArmLeft = false
        var extractedArmRight = false
        for (id, side, sway, angleParam) in [(armLeftID, Float(-1), ParameterID.armLeftSway, ParameterID.armLeftAngle),
                                             (armRightID, Float(1), ParameterID.armRightSway, ParameterID.armRightAngle)] {
            let range: ClosedRange<Float> = side < 0 ? -Float.infinity...centre : centre...Float.infinity
            guard let (rect, texture) = try canvas.pulledLayer("handwear", source: source, body: bodyTexture, bodyOrigin: origin(body.rect), xRange: range, minimumAreaDivisor: 400) else { continue }
            let mesh = gridMesh(rect, columns: 16)
            // Shoulder to hand using the actual opaque bounds inside the padded rect.
            let rows = max(2, texture.height / 12)
            let (opaqueTop, opaqueBottom) = texture.opaqueRowBounds()
            let shoulder = SIMD2(Float(texture.centroidX(rows: rows, fromTop: true) ?? texture.width / 2) + Float(rect.minX),
                                 Float(rect.minY) + Float(opaqueTop))
            let hand = SIMD2(Float(texture.centroidX(rows: rows, fromTop: false) ?? texture.width / 2) + Float(rect.minX),
                             Float(rect.minY) + Float(opaqueBottom))
            let axis = hand - shoulder
            let length = max(1, simd_length(axis)), direction = axis / length
            let along = mesh.vertices.map { simd_dot($0 - shoulder, direction) / length }
            // Keep only the shoulder seam and fingertips firm; puffy sleeves
            // and cuffs stretch freely, while dragging the hand pivots the arm
            // around its shoulder joint within human range.
            let free = along.map {
                Interpolation.smoothstep(0.04, 0.20, $0) * (1 - Interpolation.smoothstep(0.76, 0.90, $0))
            }
            let shoulderPivot = SIMD2(
                Interpolation.clamp((shoulder.x - Float(rect.minX)) / Float(max(1, rect.width)), 0.1...0.9),
                Interpolation.clamp((shoulder.y - Float(rect.minY)) / Float(max(1, rect.height)), 0...0.35)
            )
            ensureParameter(angleParam)
            let bodyHeight = Float(body.rect.height), armHeight = Float(max(1, rect.height))
            add(AvatarPart(id: id, kind: .accessory, parentID: bodyID, rect: rect, pivot: shoulderPivot,
                           zOrder: 3, mesh: mesh,
                           deformations: [
                            .rotate(parameter: angleParam, pivot: shoulderPivot, degreesPerUnit: 1),
                            pinch(id, radius: armSpread * length, gather: armGather,
                                  reach: SIMD2(repeating: armReach * length), freedom: free),
                            // The idle drift the body's arm strips gave, and the shrug.
                            .regionSway(parameter: sway, region: CGRect(x: 0, y: 0, width: 1, height: 1),
                                        axis: .horizontal, profile: .rampDown, gain: 0.008 * Float(body.rect.width) * 0.28 / Float(max(1, rect.width))),
                            .translate(parameter: .shoulderY, gainX: 0, gainY: -0.012 * bodyHeight / armHeight),
                           ]),
                texture)
            extractedArmRanges.append(range)
            if id == armLeftID { extractedArmLeft = true } else if id == armRightID { extractedArmRight = true }
            cut.insert("handwear")
        }

        // Neckwear (collar ribbon, tie, scarf): hangs over See-through shirt/neck.
        if let (rect, texture) = try canvas.pulledLayer("neckwear", source: source, body: bodyTexture,
                                                    bodyOrigin: origin(body.rect), xRange: nil, minimumAreaDivisor: 1200) {
            let mesh = gridMesh(rect, columns: 12)
            let width = Float(rect.width), height = Float(max(1, rect.height))
            let free = mesh.vertices.map { Interpolation.smoothstep(0.05, 0.28, ($0.y - Float(rect.minY)) / height) }
            ensureSway(SwayChannel(output: .neckwearSway, frequency: 1.5, dampingRatio: 0.24, headDrive: 1.1, breeze: 0.3))
            add(AvatarPart(id: neckwearID, kind: .accessory, parentID: bodyID, rect: rect, pivot: SIMD2(0.5, 0),
                           zOrder: 4, mesh: mesh,
                           deformations: [
                            pinch(neckwearID, radius: max(4, 0.22 * max(width, height)), gather: armGather,
                                  reach: SIMD2(width, height) * 0.09, freedom: free),
                            .regionSway(parameter: .neckwearSway, region: CGRect(x: 0, y: 0.08, width: 1, height: 0.92),
                                        axis: .horizontal, profile: .rampDown,
                                        gain: swayGain(swing: neckwearSwing, head: head, layer: rect)),
                           ]),
                texture)
            cut.insert("neckwear")
        }

        // Wings behind back hair and body: gentle breathing motion + sway + pull.
        if let (rect, texture) = try canvas.pulledLayer("wings", source: source, body: bodyTexture,
                                                    bodyOrigin: origin(body.rect), xRange: nil, minimumAreaDivisor: 1000) {
            let mesh = gridMesh(rect, columns: 16)
            let width = Float(rect.width), height = Float(max(1, rect.height))
            let halfSpan = max(1, width * 0.5)
            let free = mesh.vertices.map { Interpolation.smoothstep(0.06, 0.30, abs($0.x - centre) / halfSpan) }
            ensureSway(SwayChannel(output: .wingSway, frequency: 0.75, dampingRatio: 0.26, headDrive: 0.6, breeze: 0.35))
            add(AvatarPart(id: wingsID, kind: .accessory, parentID: bodyID, rect: rect, pivot: SIMD2(0.5, 0.5),
                           zOrder: -12, mesh: mesh,
                           deformations: [
                            .scale(parameter: .breath, pivot: SIMD2(0.5, 0.5), gainX: 0.025, gainY: 0.014),
                            pinch(wingsID, radius: max(4, 0.18 * max(width, height)), gather: armGather,
                                  reach: SIMD2(width, height) * 0.08, freedom: free),
                            .regionSway(parameter: .wingSway, region: CGRect(x: 0, y: 0, width: 1, height: 1),
                                        axis: .vertical, profile: .bell,
                                        gain: swayGain(swing: wingSwing, head: head, layer: rect)),
                           ]),
                texture)
            cut.insert("wings")
        }

        // Tail behind body: wag/sway + pull.
        if let (rect, texture) = try canvas.pulledLayer("tail", source: source, body: bodyTexture,
                                                    bodyOrigin: origin(body.rect), xRange: nil, minimumAreaDivisor: 1200) {
            let mesh = gridMesh(rect, columns: 12)
            let width = Float(rect.width), height = Float(max(1, rect.height))
            let base = SIMD2(Interpolation.clamp(centre, Float(rect.minX)...Float(rect.maxX)), Float(rect.minY))
            let maxDist = max(1, hypot(width, height) * 0.75)
            let free = mesh.vertices.map { Interpolation.smoothstep(0.06, 0.30, simd_distance($0, base) / maxDist) }
            ensureSway(SwayChannel(output: .tailSway, frequency: 0.9, dampingRatio: 0.22, headDrive: 0.9, breeze: 0.45))
            add(AvatarPart(id: tailID, kind: .accessory, parentID: bodyID, rect: rect, pivot: SIMD2(0.5, 0.2),
                           zOrder: -8, mesh: mesh,
                           deformations: [
                            pinch(tailID, radius: max(4, 0.20 * max(width, height)), gather: armGather,
                                  reach: SIMD2(width, height) * 0.09, freedom: free),
                            .regionSway(parameter: .tailSway, region: CGRect(x: 0, y: 0, width: 1, height: 1),
                                        axis: .horizontal, profile: .rampDown,
                                        gain: swayGain(swing: tailSwing, head: head, layer: rect)),
                           ]),
                texture)
            cut.insert("tail")
        }

        // Dangling objects / charms / chains over the body: sway + pull.
        if let (rect, texture) = try canvas.pulledLayer("objects", source: source, body: bodyTexture,
                                                    bodyOrigin: origin(body.rect), xRange: nil, minimumAreaDivisor: 1200) {
            let mesh = gridMesh(rect, columns: 16)
            let width = Float(rect.width), height = Float(max(1, rect.height))
            let free = mesh.vertices.map { Interpolation.smoothstep(0.03, 0.20, ($0.y - Float(rect.minY)) / height) }
            ensureSway(SwayChannel(output: .objectsSway, frequency: 1.3, dampingRatio: 0.22, headDrive: 1.0, breeze: 0.3))
            add(AvatarPart(id: objectsID, kind: .accessory, parentID: bodyID, rect: rect, pivot: SIMD2(0.5, 0),
                           zOrder: 5, mesh: mesh,
                           deformations: [
                            pinch(objectsID, radius: max(4, 0.18 * max(width, height)), gather: armGather,
                                  reach: SIMD2(width, height) * 0.08, freedom: free),
                            .regionSway(parameter: .objectsSway, region: CGRect(x: 0, y: 0.05, width: 1, height: 0.95),
                                        axis: .horizontal, profile: .rampDown,
                                        gain: swayGain(swing: objectsSwing, head: head, layer: rect)),
                           ]),
                texture)
            cut.insert("objects")
        }

        guard !cut.isEmpty else { return [] }
        // Only the arms that actually became layers leave the body. If one
        // side was below the extraction threshold, its body pixels stay.
        var removalCanvas = canvas
        if cut.contains("handwear"), extractedArmRanges.count < 2 {
            try removalCanvas.limitPulledVisibility("handwear", to: extractedArmRanges)
        }
        layers[bodyID] = try removalCanvas.removingPulled(bodyTexture, tags: cut, origin: origin(body.rect), source: source)
        // An arm that moved to its own layer also leaves the body's arm strips.
        if cut.contains("handwear") {
            rig.parts[bodyIndex].deformations.removeAll {
                if case .regionSway(.armLeftSway, _, _, _, _) = $0 { return extractedArmLeft }
                if case .regionSway(.armRightSway, _, _, _, _) = $0 { return extractedArmRight }
                return false
            }
        }
        return added
    }

    /// A piece's pinch, on its own parameters.
    static func pinch(_ piece: String, radius: Float, gather: SIMD2<Float>, reach: SIMD2<Float>,
                      freedom: [Float]) -> DeformationOp {
        .clothPinch(ClothPinch(heldX: ClothPullParameters.grab(piece), heldY: ClothPullParameters.grabY(piece),
                               pull: ClothPullParameters.pull(piece), leanX: ClothPullParameters.pullX(piece),
                               leanY: ClothPullParameters.pullY(piece), radius: max(1, radius), gather: gather,
                               reach: reach, freedom: freedom))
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
    enum Group { case front, back, eyebrow, rest }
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
                                              drawOrder: description.drawOrder, settings: settings,
                                              backend: backend) else { return nil }
        return (result.build, result.summary, map.source)
    }
}

/// The parts composited on the decomposition canvas, once per picture.
struct CanvasPlanes {
    let width: Int
    let height: Int
    let mapping: PartCanvasMapping
    /// Premultiplied RGBA, 4 floats a pixel.
    var front: [Float], back: [Float], eyebrow: [Float]
    /// Everything but the hair; without the features the head layer cut out; only what is behind the head.
    var rest: [Float], restHead: [Float], restBacking: [Float]
    /// How much of the pixel's colour comes from the front hair, back hair, and eyebrows.
    var visibleFront: [Float], visibleBack: [Float], visibleEyebrow: [Float]
    /// 1 near what shows of the parts that are not hair, 0 further out: the
    /// parts guess wide under the hair (a cheek past the jaw line), and only a
    /// short reach of that guess looks right when the hair moves away.
    var nearShown: [Float]
    /// Per pulled part (`PartParallax.pulledTags`): how much of each pixel's
    /// colour it gives, and what lies behind it (premultiplied, without the
    /// hair, which has layers of its own).
    var pulledVisible: [String: [Float]] = [:]
    var pulledBehind: [String: [Float]] = [:]
    /// How much exposed or sheer-covered legs lie at each pixel, softened.
    /// Opaque skirt over hidden See-through thighs stays free; exposed/sheer
    /// legs remain protected.
    var exposedLegs: [Float]?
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
        let isEyebrow = order.map { PartParallax.eyebrowTags.contains($0) }
        let isFeature = order.map { PartParallax.featureTags.contains($0) }
        let excludedFromBodyBacking: Set<String> = ["wings", "tail"]
        let isBacking = order.map {
            !PartModelDescription.headParts.contains($0) && !excludedFromBodyBacking.contains($0)
        }
        front = [Float](repeating: 0, count: n * 4)
        back = front; eyebrow = front; rest = front; restHead = front; restBacking = front
        visibleFront = [Float](repeating: 0, count: n)
        visibleBack = visibleFront
        visibleEyebrow = visibleFront
        nearShown = visibleFront
        for i in 0..<n {
            var f = SIMD4<Float>.zero, b = f, eb = f, r = f, rh = f, rb = f
            for k in order.indices {
                let layer = layers[k]
                let a = Float(layer[i * 4 + 3]) / 255
                guard a > 0 else { continue }
                let p = SIMD4(Float(layer[i * 4]) / 255 * a, Float(layer[i * 4 + 1]) / 255 * a,
                              Float(layer[i * 4 + 2]) / 255 * a, a)
                if isFront[k] { f = p + f * (1 - a); continue }
                if isBack[k] { b = p + b * (1 - a); continue }
                if isEyebrow[k] { eb = p + eb * (1 - a) }
                r = p + r * (1 - a)
                if !isFeature[k] { rh = p + rh * (1 - a) }
                if isBacking[k] { rb = p + rb * (1 - a) }
            }
            for c in 0..<4 {
                front[i * 4 + c] = f[c]; back[i * 4 + c] = b[c]; eyebrow[i * 4 + c] = eb[c]
                rest[i * 4 + c] = r[c]; restHead[i * 4 + c] = rh[c]; restBacking[i * 4 + c] = rb[c]
            }
            var through: Float = 1, vf: Float = 0, vb: Float = 0, veb: Float = 0
            for k in order.indices.reversed() {
                let a = Float(layers[k][i * 4 + 3]) / 255
                guard a > 0 else { continue }
                if isFront[k] { vf += through * a }
                if isBack[k] { vb += through * a }
                if isEyebrow[k] { veb += through * a }
                through *= 1 - a
            }
            visibleFront[i] = vf
            visibleBack[i] = vb
            visibleEyebrow[i] = veb
            nearShown[i] = 1 - vf - vb - through > 0.5 ? 1 : 0
        }

        for tag in PartParallax.pulledTags {
            guard let kT = order.firstIndex(of: tag) else { continue }
            var visible = [Float](repeating: 0, count: n), behind = [Float](repeating: 0, count: n * 4)
            // A dress's skirt is often the top's: below the waist (where the
            // skirt starts), the top hangs with the skirt and is pulled with it.
            var alsoClaims: (k: Int, rows: [Float])?
            if tag == "bottomwear", let kTop = order.firstIndex(of: "topwear") {
                let w = width, h = height
                var rowSums = [Float](repeating: 0, count: h)
                for y in 0..<h { for x in 0..<w { rowSums[y] += Float(layers[kT][(y * w + x) * 4 + 3]) } }
                let most = rowSums.max() ?? 0
                if most > 0, let waist = rowSums.firstIndex(where: { $0 > most / 4 }) {
                    let fade = Float(max(2, h / 30))
                    var rows = [Float](repeating: 0, count: h)
                    for y in 0..<h { rows[y] = Interpolation.smoothstep(Float(waist), Float(waist) + fade, Float(y)) }
                    alsoClaims = (kTop, rows)
                }
            }
            let kAlso = alsoClaims?.k ?? -1, alsoRows = alsoClaims?.rows ?? []
            for i in 0..<n {
                let row = i / width
                let also: Float = kAlso >= 0 ? alsoRows[row] : 0
                guard layers[kT][i * 4 + 3] > 0 || (also > 0 && layers[kAlso][i * 4 + 3] > 0) else { continue }
                // Front to back: how much of what shows is the piece's.
                var through: Float = 1, mine: Float = 0
                for k in order.indices.reversed() {
                    let a = Float(layers[k][i * 4 + 3]) / 255
                    guard a > 0 else { continue }
                    let claim: Float = k == kT ? 1 : (k == kAlso ? also : 0)
                    mine += through * a * claim
                    through *= 1 - a
                }
                // Its share of what the parts give there: where the parts are
                // faint (a thin chain, a dangling jewel, an edge) and nothing
                // else claims the pixel, it is all the piece's, or a faint copy
                // stays behind when the piece moves. Then mostly one or the other.
                let share = mine / max(1 - through, 1e-3)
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
                for k in 0..<kT where !isFront[k] && !isBack[k] && !isEyebrow[k]
                    && !PartModelDescription.headParts.contains(order[k])
                    && !excludedFromBodyBacking.contains(order[k]) {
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
        let kBottom = order.firstIndex(of: "bottomwear")
        if !legs.isEmpty {
            // Only mark legs that are exposed (below the skirt or showing
            // through a sheer/semi-transparent skirt). Opaque skirt pixels over
            // hidden thighs have See-through legs painted behind them on `body`.
            let exposed = (0..<n).map { i -> Float in
                let legA = 1 - legs.reduce(Float(1)) { $0 * (1 - Float(layers[$1][i * 4 + 3]) / 255) }
                guard legA > 0.1 else { return 0 }
                let skirtA = kBottom.map { Float(layers[$0][i * 4 + 3]) / 255 } ?? 0
                return skirtA > 0.7 ? 0 : legA
            }
            exposedLegs = Self.boxBlur(exposed, width: width, height: height, channels: 1, radius: max(1, width / 160))
        }

        let reach = max(2, height / 28)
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
        var fs = [SIMD3<Float>](repeating: .zero, count: gn), bs = fs, ebs = fs, rs = fs
        for gy in 0..<gridHeight {
            for gx in 0..<gridWidth {
                let x = min(width - 1, Int((Float(gx) + 0.5) * Float(width) / Float(gridWidth)))
                let y = min(height - 1, Int((Float(gy) + 0.5) * Float(height) / Float(gridHeight)))
                let i = y * width + x, g = gy * gridWidth + gx
                var tf: Float = 1, tb: Float = 1, teb: Float = 1, tr: Float = 1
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
                        if isEyebrow[k] {
                            let w = teb * a; teb *= 1 - a
                            ebs[g] += SIMD3(w * z, w * weights[k], w)
                        }
                        let w = tr * a; tr *= 1 - a
                        rs[g] += SIMD3(w * z, w * weights[k], w)
                    }
                }
            }
        }
        stats = [.front: fs, .back: bs, .eyebrow: ebs, .rest: rs]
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
        guard radius > 0, width > 0, height > 0, channels > 0 else { return plane }
        var invX = [Float](repeating: 0, count: width)
        for x in 0..<width {
            let lo = max(0, x - radius), hi = min(width, x + radius + 1)
            invX[x] = 1 / Float(hi - lo)
        }
        var invY = [Float](repeating: 0, count: height)
        for y in 0..<height {
            let lo = max(0, y - radius), hi = min(height, y + radius + 1)
            invY[y] = 1 / Float(hi - lo)
        }
        let strideRow = width * channels
        let count = height * strideRow
        var rows = [Float](repeating: 0, count: count)
        var out = [Float](repeating: 0, count: count)
        if channels == 4 {
            // Four channels at a time: one SIMD4 sliding sum per row/column.
            plane.withUnsafeBufferPointer { srcP in
                rows.withUnsafeMutableBufferPointer { dstP in
                    invX.withUnsafeBufferPointer { invP in
                        let src = srcP.baseAddress!, dst = dstP.baseAddress!, inv = invP.baseAddress!
                        let firstHigh = min(width, radius + 1)
                        for y in 0..<height {
                            let rowBase = y * strideRow
                            var sum = SIMD4<Float>.zero
                            for x in 0..<firstHigh {
                                sum += UnsafeRawPointer(src + rowBase + x * 4).loadUnaligned(as: SIMD4<Float>.self)
                            }
                            let outBase = dst + rowBase
                            UnsafeMutableRawPointer(outBase).storeBytes(of: sum * inv[0], as: SIMD4<Float>.self)
                            for x in 1..<width {
                                let add = x + radius
                                if add < width {
                                    sum += UnsafeRawPointer(src + rowBase + add * 4).loadUnaligned(as: SIMD4<Float>.self)
                                }
                                let remove = x - radius - 1
                                if remove >= 0 {
                                    sum -= UnsafeRawPointer(src + rowBase + remove * 4).loadUnaligned(as: SIMD4<Float>.self)
                                }
                                UnsafeMutableRawPointer(outBase + x * 4).storeBytes(of: sum * inv[x], as: SIMD4<Float>.self)
                            }
                        }
                    }
                }
            }
            var columnSums = [SIMD4<Float>](repeating: .zero, count: width)
            rows.withUnsafeBufferPointer { srcP in
                out.withUnsafeMutableBufferPointer { dstP in
                    columnSums.withUnsafeMutableBufferPointer { sumsP in
                        invY.withUnsafeBufferPointer { invP in
                            let src = srcP.baseAddress!, dst = dstP.baseAddress!
                            let sums = sumsP.baseAddress!, inv = invP.baseAddress!
                            let firstHigh = min(height, radius + 1)
                            for y in 0..<firstHigh {
                                let base = y * strideRow
                                for x in 0..<width {
                                    sums[x] += UnsafeRawPointer(src + base + x * 4).loadUnaligned(as: SIMD4<Float>.self)
                                }
                            }
                            for y in 0..<height {
                                if y > 0 {
                                    let add = y + radius
                                    if add < height {
                                        let base = add * strideRow
                                        for x in 0..<width {
                                            sums[x] += UnsafeRawPointer(src + base + x * 4).loadUnaligned(as: SIMD4<Float>.self)
                                        }
                                    }
                                    let remove = y - radius - 1
                                    if remove >= 0 {
                                        let base = remove * strideRow
                                        for x in 0..<width {
                                            sums[x] -= UnsafeRawPointer(src + base + x * 4).loadUnaligned(as: SIMD4<Float>.self)
                                        }
                                    }
                                }
                                let w = inv[y], base = y * strideRow
                                for x in 0..<width {
                                    UnsafeMutableRawPointer(dst + base + x * 4).storeBytes(of: sums[x] * w, as: SIMD4<Float>.self)
                                }
                            }
                        }
                    }
                }
            }
            return out
        }
        plane.withUnsafeBufferPointer { src in
            rows.withUnsafeMutableBufferPointer { dst in
                invX.withUnsafeBufferPointer { inv in
                    let src = src.baseAddress!, dst = dst.baseAddress!, inv = inv.baseAddress!
                    for y in 0..<height {
                        let base = y * strideRow
                        for c in 0..<channels {
                            var sum: Float = 0
                            let firstHigh = min(width, radius + 1)
                            for x in 0..<firstHigh { sum += src[base + x * channels + c] }
                            dst[base + c] = sum * inv[0]
                            for x in 1..<width {
                                let add = x + radius
                                if add < width { sum += src[base + add * channels + c] }
                                let remove = x - radius - 1
                                if remove >= 0 { sum -= src[base + remove * channels + c] }
                                dst[base + x * channels + c] = sum * inv[x]
                            }
                        }
                    }
                }
            }
        }
        var columnSums = [Float](repeating: 0, count: strideRow)
        rows.withUnsafeBufferPointer { src in
            out.withUnsafeMutableBufferPointer { dst in
                columnSums.withUnsafeMutableBufferPointer { sums in
                    invY.withUnsafeBufferPointer { inv in
                        let src = src.baseAddress!, dst = dst.baseAddress!, sums = sums.baseAddress!, inv = inv.baseAddress!
                        let firstHigh = min(height, radius + 1)
                        for y in 0..<firstHigh {
                            let base = y * strideRow
                            for i in 0..<strideRow { sums[i] += src[base + i] }
                        }
                        for y in 0..<height {
                            if y > 0 {
                                let add = y + radius
                                if add < height {
                                    let base = add * strideRow
                                    for i in 0..<strideRow { sums[i] += src[base + i] }
                                }
                                let remove = y - radius - 1
                                if remove >= 0 {
                                    let base = remove * strideRow
                                    for i in 0..<strideRow { sums[i] -= src[base + i] }
                                }
                            }
                            let w = inv[y], base = y * strideRow
                            for i in 0..<strideRow { dst[base + i] = sums[i] * w }
                        }
                    }
                }
            }
        }
        return out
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
                      ownership: HeadRegionProfile?, removingFront: Bool = true, removingBack: Bool = true,
                      removingEyebrow: Bool = true) -> Bitmap {
        var out = texture
        for ty in 0..<texture.height {
            for tx in 0..<texture.width {
                let p = texture.rgba(x: tx, y: ty)
                guard p.w > 0 else { continue }
                let sx = origin.x + tx, sy = origin.y + ty
                let sourceAlpha = source.alpha(x: sx, y: sy)
                guard sourceAlpha > 0.02 else { continue }
                let c = canvasPoint(SIMD2(Float(sx) + 0.5, Float(sy) + 0.5))
                var v: Float = 0
                if removingFront { v += sample(visibleFront, channels: 1, c).x }
                if removingBack { v += sample(visibleBack, channels: 1, c).x }
                if kind == .head && removingEyebrow {
                    v += sample(visibleEyebrow, channels: 1, c).x
                }
                var behind: SIMD4<Float>
                let near = sample(nearShown, channels: 1, c).x
                switch kind {
                case .head: behind = sample(restHead, channels: 4, c) * near
                case .all: behind = sample(rest, channels: 4, c) * near
                case .body:
                    behind = sample(rest, channels: 4, c) * near
                    // Inside the head's area the body layer shows the full
                    // See-through neck and clothes behind the head, unclipped by
                    // the hair-border `near` mask so wider head tilts and nods
                    // reveal the real neck and shoulders without fading out.
                    let own = Interpolation.smoothstep(0.01, 0.10, ownership?.ownershipWeight(x: CGFloat(sx), y: CGFloat(sy)) ?? 0)
                    if own > 0 {
                        v += (1 - v) * own
                        behind += (sample(restBacking, channels: 4, c) - behind) * own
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

    /// A copy whose `pulledVisible[tag]` keeps only canvas columns mapping to
    /// the given picture-x ranges. Used when only one of two candidate pieces
    /// (an arm) qualified for its own layer, so the other stays on the body.
    func limitingPulledVisibility(_ tag: String, toPictureXRanges ranges: [ClosedRange<Float>]) -> CanvasPlanes {
        guard let visible = pulledVisible[tag], !ranges.isEmpty else { return self }
        let sx = Float(mapping.paddedWidth) / Float(mapping.canvasWidth)
        var limited = [Float](repeating: 0, count: visible.count)
        for x in 0..<width {
            let px = Float(x) * sx - Float(mapping.padX) + Float(mapping.cropX) + sx / 2
            guard ranges.contains(where: { $0.contains(px) }) else { continue }
            for y in 0..<height { limited[y * width + x] = visible[y * width + x] }
        }
        var copy = self
        copy.pulledVisible[tag] = limited
        return copy
    }

    /// `texture` with the pulled parts' share of every pixel replaced by what
    /// lies behind them, so pulling one away shows that.
    func removingPulled(_ texture: Bitmap, tags: Set<String>, origin: (x: Int, y: Int), source: Bitmap) -> Bitmap {
        // Process the planes in `pulledTags` order, not Set order: with three
        // or more overlapping pieces the floating-point sum must be the same
        // on every launch on every platform.
        let planes = PartParallax.pulledTags.filter { tags.contains($0) }.compactMap { tag in
            pulledVisible[tag].flatMap { v in pulledBehind[tag].map { (v, $0) } }
        }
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

    /// How much exposed/sheer legs lie at the picture point (0...1).
    func exposedLegCover(at point: SIMD2<Float>) -> Float {
        guard let exposedLegs else { return 0 }
        return min(max(sample(exposedLegs, channels: 1, canvasPoint(point)).x, 0), 1)
    }

    /// A pulled part as a layer: where it shows, the body layer's own pixels
    /// (`body`, placed at `bodyOrigin` in the picture), as much of them as the
    /// part gives; the body keeps the rest (`removingPulled`), so at rest the
    /// two show what the body showed. Only what shows: the parts in front of it
    /// stay on the body layer, so its hidden share would cover them.
    /// `xRange` keeps only that span of picture columns (one arm of the two).
    func pulledLayer(_ tag: String, source: Bitmap, body: Bitmap, bodyOrigin: (x: Int, y: Int),
                     xRange: ClosedRange<Float>? = nil, minimumAreaDivisor: Float = 400) -> (CGRect, Bitmap)? {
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
        guard maxX >= minX, total > Float(width * height) / minimumAreaDivisor else { return nil }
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

    /// The front hair, back hair, or eyebrow as a layer of the picture: its rectangle and texture.
    func layer(_ group: PartParallax.Group, source: Bitmap) -> (CGRect, Bitmap)? {
        let plane: [Float]
        let visible: [Float]
        let minMass: Float
        switch group {
        case .front:
            plane = front; visible = visibleFront; minMass = 64
        case .back:
            plane = back; visible = visibleBack; minMass = 64
        case .eyebrow:
            plane = eyebrow; visible = visibleEyebrow; minMass = 12
        case .rest:
            return nil
        }
        var minX = width, minY = height, maxX = -1, maxY = -1
        var total: Float = 0
        for y in 0..<height {
            for x in 0..<width where plane[(y * width + x) * 4 + 3] > 2.0 / 255 {
                minX = min(minX, x); maxX = max(maxX, x); minY = min(minY, y); maxY = max(maxY, y)
                total += plane[(y * width + x) * 4 + 3]
            }
        }
        // Too little hair/eyebrow to be worth a layer.
        guard maxX >= minX, total > minMass else { return nil }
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

extension CanvasPlanes: ParallaxCanvasOps {
    mutating func limitPulledVisibility(_ tag: String, to ranges: [ClosedRange<Float>]) {
        self = limitingPulledVisibility(tag, toPictureXRanges: ranges)
    }

    func depthBatch(_ group: PartParallax.Group, sourcePoints: [SIMD2<Float>], reach: Float) -> (z: [Float], weight: [Float]) {
        var z: [Float] = []
        var weight: [Float] = []
        z.reserveCapacity(sourcePoints.count)
        weight.reserveCapacity(sourcePoints.count)
        for point in sourcePoints {
            let sample = depth(group, sourcePoint: point, reach: reach)
            z.append(sample.z)
            weight.append(sample.weight)
        }
        return (z, weight)
    }

    func exposedLegCoverBatch(at points: [SIMD2<Float>]) -> [Float] {
        points.map { exposedLegCover(at: $0) }
    }
}

extension Bitmap {
    /// First and last rows containing a visible pixel (`alpha > 0.1`).
    func opaqueRowBounds() -> (top: Int, bottom: Int) {
        var top: Int?
        var bottom = max(0, height - 1)
        for y in 0..<height {
            for x in 0..<width where alpha(x: x, y: y) > 0.1 {
                if top == nil { top = y }
                bottom = y
                break
            }
        }
        return (top ?? 0, bottom)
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
