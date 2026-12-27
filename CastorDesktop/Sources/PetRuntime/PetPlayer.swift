import ArilsCore
import ArilsMotion
import ArilsPlayer
import Foundation
#if canImport(simd)
import simd
#endif
#if CASTOR_RUST_CORE
import CCastorCore
#endif
#if canImport(OSLog)
import OSLog
#endif

#if canImport(OSLog)
private let petRasterLogger = Logger(subsystem: "dev.pomegranate.prototype", category: "RustCore")
#endif

/// Plays an Arils avatar without any platform UI: motion, deformation and a
/// CPU rasterizer into a premultiplied BGRA canvas. The platform shell owns
/// the window and only feeds pointer positions and blits the canvas.
///
/// Deformation and projection are the ones the macOS Metal renderer uses
/// (`DeformationEvaluator3D`, `RenderProjectionContract`), so a pet moves
/// the same way on every platform. Depth rigs use the same opaque/feather passes and depth bias as Metal.
/// Flat rigs retain their painter-order blend.
public final class PetPlayer {
    /// Which rasterizer draws the frame (`CoreBackend`, module `.raster`).
    /// Both write the same bytes; the Rust one (CastorCoreRS/castor-raster)
    /// exists only when CASTOR_RUST_CORE is set, and `.automatic` stays Swift
    /// until the module is verified and listed in `CoreModule.rustByDefault`.
    nonisolated(unsafe) public static var defaultRasterBackend: CoreBackend = .automatic

    public let rig: AvatarRig
    private let controller: MotionController
    private let evaluator: DeformationEvaluator3D
    private let projection: RenderProjectionContract
    private var textures: [String: PetTexture] = [:]
    private let drawOrder: [AvatarPart]
    private let headRect: CGRect
    private var accumulation: [Float] = []
    private var depthBuffer: [Float] = []
    private let usesDepth: Bool

    /// A registered image frame, in canvas coordinates. nil retains legacy bottom alignment.
    public var imageFrame: CGRect?
    public var viewAngleXOverride: Float?
    public var viewAngleYOverride: Float?
    public let poseLimits: ValidatedPoseLimits
    public var visualScale: Float = 1
    public var microphoneLevel: Float = 0
    public var microphoneEnabled = false
    public var isSpeaking = false
    public var playbackSpeechEnergy:Float?
    public var behavior: MotionBehavior = .idle
    private var textureScaleBucket = 0
    private let rasterBackend: CoreBackend
    #if CASTOR_RUST_CORE
    private var rust: RustRaster?
    #endif

    /// Whether frames are drawn by the shared Rust rasterizer.
    public var usesRustRasterizer: Bool {
        #if CASTOR_RUST_CORE
        return rust != nil
        #else
        return false
        #endif
    }

    /// How many times textures were rebuilt for a new scale (internal for tests).
    private(set) var texturePreparationCount = 0

    // Pointer state for gaze and petting.
    private var lastPointer: SIMD2<Float>?
    private var lastPointerTime: Double?
    private var pettingVelocity = SIMD2<Float>(repeating: 0)
    private var pettingPosition: SIMD2<Float>?
    private var pettingUpdatedAt: Double = -.infinity
    private var surface = SurfaceInteraction()
    private var lastParameters: [ParameterID: Float] = [:]
    private let pngs: [String: Data]

    /// Values that replace the motion output, e.g. a fixed head pose for
    /// checking how far a rig can turn.
    public var parameterOverrides: [ParameterID: Float] = [:]

    /// Matches the macOS app's "Wider head movement" beta.
    public static let wideHeadTurnGain: Float = 2

    /// `wideHeadMovement` lets the head turn about twice as far and the body
    /// follow (the macOS beta setting of the same name).
    /// `followingHair` adds the beta side hair layer (see `FollowingHair`) as the pet loads.
    public convenience init(archive: AvatarArchive, wideHeadMovement: Bool = false, followingHair: Bool = false) {
        self.init(archive: archive, wideHeadMovement: wideHeadMovement, followingHair: followingHair,
                  rasterBackend: Self.defaultRasterBackend)
    }

    public init(archive: AvatarArchive, wideHeadMovement: Bool = false, followingHair: Bool = false,
                rasterBackend: CoreBackend) {
        let archive = followingHair ? FollowingHairArchive.apply(to: archive) : archive
        let (rig, dropped) = archive.repairedRig()
        self.rig = rig
        usesDepth = rig.parts.contains { $0.mesh.depths.contains { abs($0) > 0.0001 } }
        poseLimits = wideHeadMovement ? rig.validatedPoseLimits.scaled(by: 1.5) : rig.validatedPoseLimits
        pngs = archive.texturePNGs.filter { !dropped.contains($0.key) }
        var configuration = MotionController.Configuration()
        configuration.headTurnGain = wideHeadMovement ? Self.wideHeadTurnGain : 1
        configuration.swayChannels = rig.physics.channels.map {
            SwayChannelSettings(
                output: $0.output, frequency: $0.frequency, dampingRatio: $0.dampingRatio,
                headDrive: $0.headDrive, breeze: $0.breeze
            )
        }
        controller = MotionController(descriptors: rig.parameters, configuration: configuration)
        evaluator = DeformationEvaluator3D(rig: rig)
        projection = RenderProjectionContract(imageWidth: rig.imageWidth, imageHeight: rig.imageHeight)
        drawOrder = rig.partsInDrawOrder
        headRect = rig.firstPart(ofKind: .head)?.rect
            ?? CGRect(x: 0, y: 0, width: rig.imageWidth, height: rig.imageHeight / 3)
        self.rasterBackend = rasterBackend
        #if CASTOR_RUST_CORE
        if rasterBackend.runsRust(.raster) {
            rust = RustRaster(parts: drawOrder)
            if rust == nil { RustCoreActivity.recordFallback(.raster) }
        }
        #endif
    }

    public var imageSize: SIMD2<Float> { SIMD2(Float(rig.imageWidth), Float(rig.imageHeight)) }

    /// Image → canvas placement: aspect-fit, centred horizontally, standing
    /// on the bottom edge.
    public func placement(canvasWidth: Int, canvasHeight: Int) -> (scale: Float, offset: SIMD2<Float>) {
        let baseScale: Float
        let baseOffset: SIMD2<Float>
        if let frame = imageFrame {
            baseScale = Float(frame.width) / imageSize.x
            baseOffset = SIMD2(Float(frame.minX), Float(frame.minY))
        } else {
            baseScale = min(Float(canvasWidth) / imageSize.x, Float(canvasHeight) / imageSize.y)
            baseOffset = SIMD2((Float(canvasWidth) - imageSize.x * baseScale) / 2, Float(canvasHeight) - imageSize.y * baseScale)
        }
        let factor = visualScale.isFinite ? min(max(visualScale, 0.5), 2) : 1
        let center = SIMD2(Float(canvasWidth), Float(canvasHeight)) * 0.5
        return (baseScale * factor, center + (baseOffset - center) * factor)
    }

    // MARK: - Input

    /// Pointer in canvas pixels (top-left origin), or nil when unknown.
    /// Drives gaze; moving over the head counts as petting.
    public func pointerMoved(to canvasPoint: SIMD2<Float>?, canvasWidth: Int, canvasHeight: Int, time: Double) {
        guard let canvasPoint else {
            lastPointer = nil
            lastPointerTime = nil
            return
        }
        let (scale, offset) = placement(canvasWidth: canvasWidth, canvasHeight: canvasHeight)
        let image = (canvasPoint - offset) / max(scale, 1e-6)
        surface.move(to: image)
        if surface.held?.onHead != false, let lastPointer, let lastPointerTime, time > lastPointerTime {
            let velocity = (image - lastPointer) / Float(time - lastPointerTime)
            let petZone = headRect.insetBy(dx: -headRect.width * 0.15, dy: -headRect.height * 0.15)
            if petZone.contains(CGPoint(x: CGFloat(image.x), y: CGFloat(image.y))), simd_length(velocity) > 20 {
                let half = SIMD2(Float(headRect.width) / 2, Float(headRect.height) / 2)
                pettingPosition = simd_clamp(
                    SIMD2((image.x - Float(headRect.midX)) / half.x, (Float(headRect.midY) - image.y) / half.y),
                    SIMD2(-1, -1), SIMD2(1, 1)
                )
                pettingVelocity = SIMD2(velocity.x / half.x, -velocity.y / half.y)
                pettingUpdatedAt = time
            }
        }
        lastPointer = image
        lastPointerTime = time
    }

    /// Test against the current pose and the same texture samples as the renderer.
    private func contact(at point: SIMD2<Float>, width: Int, height: Int) -> SurfaceGrip? {
        let image = imagePoint(point, canvasWidth: width, canvasHeight: height)
        prepareTextures(scale: placement(canvasWidth: width, canvasHeight: height).scale)
        #if CASTOR_RUST_CORE
        if let rust {
            return SurfaceGrip.hit(rig: rig, vertices: evaluator.evaluate(parameters: lastParameters),
                                   parameters: lastParameters, pose: surface.pose, at: image) { id, uv in
                rust.alpha(at: id, u: uv.x, v: uv.y) ?? 0
            }
        }
        #endif
        return SurfaceGrip.hit(rig: rig, vertices: evaluator.evaluate(parameters: lastParameters),
                               parameters: lastParameters, pose: surface.pose, at: image) { id, uv in
            guard let texture = textures[id] else { return 0 }
            return texture.sample(uv.x * Float(texture.width) - 0.5, uv.y * Float(texture.height) - 0.5).w
        }
    }

    @discardableResult
    public func pointerPressed(at canvasPoint: SIMD2<Float>, canvasWidth: Int, canvasHeight: Int) -> Bool {
        surface.begin(contact(at: canvasPoint, width: canvasWidth, height: canvasHeight))
        return surface.held != nil
    }

    public func canGrab(at canvasPoint: SIMD2<Float>, canvasWidth: Int, canvasHeight: Int) -> Bool {
        contact(at: canvasPoint, width: canvasWidth, height: canvasHeight) != nil
    }

    public func pointerReleased() { surface.end() }

    private func imagePoint(_ canvasPoint: SIMD2<Float>, canvasWidth: Int, canvasHeight: Int) -> SIMD2<Float> {
        let (scale, offset) = placement(canvasWidth: canvasWidth, canvasHeight: canvasHeight)
        return (canvasPoint - offset) / max(scale, 1e-6)
    }

    public var currentGazeTarget: SIMD2<Float>? {
        lastPointer.map { Self.gazeTarget(imagePoint: $0, headRect: headRect, imageSize: imageSize) }
    }

    private func inputs(at time: Double) -> MotionInputs {
        var inputs = MotionInputs()
        inputs.isSpeaking = isSpeaking
        if isSpeaking,let energy=playbackSpeechEnergy,energy.isFinite { inputs.lipSync=LipSyncFrame(open:max(0,min(1,energy)),form:0) }
        inputs.behavior = behavior
        if microphoneEnabled {
            inputs.listenerVoiceLevel=max(0,min(1,microphoneLevel))
            if behavior == .idle && microphoneLevel>0.18 {inputs.behavior = .listening}
        }
        if let point = lastPointer {
            inputs.pointer = Self.gazeTarget(imagePoint: point, headRect: headRect, imageSize: imageSize)
        }
        if let pitch = viewAngleYOverride, pitch.isFinite { inputs.headPitch = poseLimits.clampedPitch(pitch) }
        let staleness = Float(max(0, time - pettingUpdatedAt))
        if let pettingPosition, staleness < 0.35 {
            inputs.petting = PettingInput(position: pettingPosition, velocity: pettingVelocity * exp(-staleness * 8))
        }
        return inputs
    }

    /// The macOS engine's mapping: each direction normalized by its own
    /// distance from the head centre to the image edge.
    static func gazeTarget(imagePoint point: SIMD2<Float>, headRect: CGRect, imageSize: SIMD2<Float>) -> SIMD2<Float> {
        let center = SIMD2(Float(headRect.midX), Float(headRect.midY))
        let xSpan = point.x < center.x ? center.x : imageSize.x - center.x
        let ySpan = point.y < center.y ? center.y : imageSize.y - center.y
        return simd_clamp(
            SIMD2((point.x - center.x) / max(1, xSpan), (center.y - point.y) / max(1, ySpan)),
            SIMD2(-1, -1), SIMD2(1, 1)
        )
    }

    // MARK: - Frame

    /// Advances motion to `time` (seconds, monotonic) and draws into `canvas`.
    /// `opacity` scales the whole pet (see-through mode).
    public func render(into canvas: inout PetCanvas, time: Double, opacity: Float = 1) {
        let (scale, offset) = placement(canvasWidth: canvas.width, canvasHeight: canvas.height)
        prepareTextures(scale: scale)
        var parameters = controller.update(at: time, inputs: inputs(at: time))
        if let yaw = viewAngleXOverride, yaw.isFinite { parameters[.angleX] = poseLimits.clampedYaw(yaw) }
        surface.update(at: time)
        surface.pose?.applyPosture(to: &parameters)
        parameters.merge(parameterOverrides) { _, override in override }
        lastParameters = parameters
        let vertices = evaluator.evaluate(parameters: parameters)
        let patch = surface.pose.flatMap { SurfacePatch(pose: $0, vertices: vertices, projection: projection) }
        var refined = [String: SurfacePatch.Mesh]()

        // Project once; the opaque and feather passes use exactly the same vertices.
        let drawableParts = drawOrder.filter { hasTexture($0.id) }
        let projected: [String: [SIMD3<Float>]] = Dictionary(drawableParts.enumerated().compactMap { index, part in
            guard let original = vertices[part.id] else { return nil }
            let mesh = patch?.deform(original, partID: part.id, uvs: part.mesh.uvs, indices: part.mesh.indices)
            if let mesh { refined[part.id] = mesh }
            let points = mesh?.positions ?? original
            return (part.id, points.map { vertex in
                let p = projection.project(vertex, zBias: projection.zBias(forDrawOrderIndex: index))
                let xy = SIMD2(p.x, p.y) * scale + offset
                return SIMD3(xy.x, xy.y, p.z)
            })
        }, uniquingKeysWith: { first, _ in first })
        // Whole-view opacity is applied AFTER depth/alpha classification, as
        // NSView alpha / Windows click-through fades the complete pet.
        let viewOpacity = opacity.isFinite ? min(max(opacity, 0), 1) : 1
        #if CASTOR_RUST_CORE
        if let rust {
            if rust.render(parts: drawableParts, projected: projected, refined: refined,
                           parameters: parameters, usesDepth: usesDepth,
                           viewOpacity: viewOpacity, into: &canvas) {
                return
            }
            // The Rust rasterizer failed (a panic is reported as an error and
            // poisons its handle). Drop it and finish the frame with Swift;
            // textures were reduced inside the Rust rasterizer, so rebuild the
            // Swift copies at the current scale first.
            self.rust = nil
            RustCoreActivity.recordFallback(.raster)
            loadSwiftTextures(factor: textureScaleBucket)
            #if canImport(OSLog)
            petRasterLogger.notice("Rust rasterizer failed; switching this player to the Swift implementation")
            #endif
        }
        #endif
        let count = canvas.width * canvas.height * 4
        if accumulation.count != count { accumulation = [Float](repeating: 0, count: count) }
        for i in accumulation.indices { accumulation[i] = 0 }

        if depthBuffer.count != canvas.width * canvas.height {
            depthBuffer = [Float](repeating: 1, count: canvas.width * canvas.height)
        }
        for i in depthBuffer.indices { depthBuffer[i] = 1 }
        let passes: [RasterPass] = usesDepth ? [.opaque, .feather] : [.flat]
        for pass in passes {
            for part in drawableParts {
                guard let texture = textures[part.id], let screen = projected[part.id] else { continue }
                rasterize(part: part, refined: refined[part.id], screen: screen, texture: texture,
                          opacity: BlinkFade.opacity(base: part.opacity, parameter: BlinkFade.parameter(for: part),
                                                     parameters: parameters),
                          width: canvas.width, height: canvas.height, pass: pass)
            }
        }
        let opacity = viewOpacity
        for i in 0..<(canvas.width * canvas.height) {
            let a = min(1, max(0, accumulation[i * 4 + 3] * opacity))
            canvas.bgra[i * 4] = UInt8(min(1, max(0, accumulation[i * 4 + 2] * opacity)) * 255 + 0.5)
            canvas.bgra[i * 4 + 1] = UInt8(min(1, max(0, accumulation[i * 4 + 1] * opacity)) * 255 + 0.5)
            canvas.bgra[i * 4 + 2] = UInt8(min(1, max(0, accumulation[i * 4] * opacity)) * 255 + 0.5)
            canvas.bgra[i * 4 + 3] = UInt8(a * 255 + 0.5)
        }
    }

    #if DEBUG
    /// Test hook (Debug builds only): make this player's next Rust render fail
    /// once, so the Swift continuation can be tested without shared state.
    func debugFailNextRustRender() {
        #if CASTOR_RUST_CORE
        rust?.debugFailNextRender = true
        #endif
    }
    #endif

    /// Decodes the PNGs once per display scale, reduced so a texel is about
    /// half a screen pixel (sharp, without shimmer).
    private func prepareTextures(scale: Float) {
        let factor = max(1, Int((0.5 / max(scale, 1e-3)).rounded(.down)))
        // Scale 1 is still a valid bucket, and initial bucket 0 differs from it.
        // Do not retry a failed decode every frame: rebuild only on scale changes.
        guard factor != textureScaleBucket else { return }
        textureScaleBucket = factor
        texturePreparationCount += 1
        #if CASTOR_RUST_CORE
        if let rust {
            if rust.prepareTextures(pngs: pngs, factor: factor) { return }
            // Rust failed (panic reported as an error): switch this player to
            // Swift for the rest of its lifetime.
            self.rust = nil
            RustCoreActivity.recordFallback(.raster)
            #if canImport(OSLog)
            petRasterLogger.notice("Rust rasterizer failed while preparing textures; switching this player to the Swift implementation")
            #endif
        }
        #endif
        loadSwiftTextures(factor: factor)
    }

    /// Decodes and reduces every texture with the Swift/OS decoder. Also used
    /// when a Rust rasterizer fails mid-lifetime and its textures are gone.
    private func loadSwiftTextures(factor: Int) {
        textures = [:]
        for (id, png) in pngs {
            textures[id] = PetTexture(png: png)?.reduced(by: factor)
        }
    }

    private func hasTexture(_ id: String) -> Bool {
        #if CASTOR_RUST_CORE
        if let rust { return rust.hasTexture(id) }
        #endif
        return textures[id] != nil
    }

    private enum RasterPass { case flat, opaque, feather }

    private func rasterize(part: AvatarPart, refined: SurfacePatch.Mesh?, screen: [SIMD3<Float>], texture: PetTexture, opacity: Float,
                           width: Int, height: Int, pass: RasterPass) {
        let indices = refined?.indices ?? part.mesh.indices
        let uvs = refined?.uvs ?? part.mesh.uvs
        let textureSize = SIMD2(Float(texture.width), Float(texture.height))
        func edge(_ a: SIMD3<Float>, _ b: SIMD3<Float>, _ p: SIMD3<Float>) -> Float {
            (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x)
        }
        // Top-left fill rule: a shared mesh edge belongs to one triangle only.
        // Drawing it twice would darken translucent pixels along every diagonal.
        func covered(_ e: Float, _ a: SIMD3<Float>, _ b: SIMD3<Float>) -> Bool {
            e > 1e-6 || (abs(e) <= 1e-6 && (b.y < a.y || (b.y == a.y && b.x > a.x)))
        }
        var t = 0
        while t + 2 < indices.count {
            let i0 = Int(indices[t]); var i1 = Int(indices[t + 1]); var i2 = Int(indices[t + 2])
            t += 3
            guard [i0, i1, i2].allSatisfy({ $0 < screen.count && $0 < uvs.count }) else { continue }
            let p0 = screen[i0]; var p1 = screen[i1]; var p2 = screen[i2]
            var area = edge(p0, p1, p2)
            guard [p0.x, p0.y, p0.z, p1.x, p1.y, p1.z, p2.x, p2.y, p2.z].allSatisfy(\.isFinite), abs(area) > 1e-6 else { continue }
            if area < 0 { swap(&i1, &i2); swap(&p1, &p2); area = -area }
            // Clamp floating bounds before Int conversion, including offscreen profiles.
            let minX = Int(max(0, min(Float(width), min(p0.x, p1.x, p2.x).rounded(.down))))
            let maxX = Int(max(-1, min(Float(width - 1), max(p0.x, p1.x, p2.x).rounded(.up))))
            let minY = Int(max(0, min(Float(height), min(p0.y, p1.y, p2.y).rounded(.down))))
            let maxY = Int(max(-1, min(Float(height - 1), max(p0.y, p1.y, p2.y).rounded(.up))))
            guard minX <= maxX, minY <= maxY else { continue }
            let uv0 = uvs[i0] * textureSize, uv1 = uvs[i1] * textureSize, uv2 = uvs[i2] * textureSize
            for y in minY...maxY { for x in minX...maxX {
                let point = SIMD3(Float(x) + 0.5, Float(y) + 0.5, 0)
                let e0 = edge(p1, p2, point), e1 = edge(p2, p0, point), e2 = edge(p0, p1, point)
                guard covered(e0, p1, p2), covered(e1, p2, p0), covered(e2, p0, p1) else { continue }
                let w0 = e0 / area, w1 = e1 / area, w2 = e2 / area
                let uv = uv0 * w0 + uv1 * w1 + uv2 * w2
                var color = texture.sample(uv.x - 0.5, uv.y - 0.5) * opacity
                if let light = refined?.light {
                    let gain = light[i0] * w0 + light[i1] * w1 + light[i2] * w2
                    color.x = min(color.w, color.x * gain)
                    color.y = min(color.w, color.y * gain)
                    color.z = min(color.w, color.z * gain)
                }
                switch pass {
                case .flat: guard color.w > 0 else { continue }
                case .opaque: guard color.w >= RenderProjectionContract.opaqueAlphaThreshold else { continue }
                case .feather:
                    guard color.w > RenderProjectionContract.minimumVisibleAlpha,
                          color.w < RenderProjectionContract.opaqueAlphaThreshold else { continue }
                }
                let index = y * width + x
                if pass != .flat {
                    let depth = p0.z * w0 + p1.z * w1 + p2.z * w2
                    guard depth <= depthBuffer[index] else { continue }
                    if pass == .opaque { depthBuffer[index] = depth }
                }
                let o = index * 4, keep = 1 - color.w
                accumulation[o] = color.x + accumulation[o] * keep
                accumulation[o + 1] = color.y + accumulation[o + 1] * keep
                accumulation[o + 2] = color.z + accumulation[o + 2] * keep
                accumulation[o + 3] = color.w + accumulation[o + 3] * keep
            }}
        }
    }
}
