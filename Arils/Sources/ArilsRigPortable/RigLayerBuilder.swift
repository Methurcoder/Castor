import Foundation
#if CASTOR_RUST_CORE
import CCastorCore
#endif

/// Decoded layers before the platform's PNG/CGImage conversion. Both hosts use
/// this exact construction path; no rendering, network or model dependency.
public struct RigLayerBuild: Sendable {
    public var rig: AvatarRig
    public let plan: PartPlan
    public let layers: [String: Bitmap]
    public let alphaCoverage: [String: FloatPlane]
    /// When the source was estimated from an opaque background, the matte
    /// cleaned/unmixed picture with the same capped alpha as the standard
    /// layers. Later per-part passes (Parallax) sample this rather than the
    /// raw source so background gaps and colour fringe do not return.
    public let cleanedSource: Bitmap?

    public init(rig: AvatarRig, plan: PartPlan, layers: [String: Bitmap], alphaCoverage: [String: FloatPlane],
                cleanedSource: Bitmap? = nil) {
        self.rig = rig
        self.plan = plan
        self.layers = layers
        self.alphaCoverage = alphaCoverage
        self.cleanedSource = cleanedSource
    }

    public func archive(encoding: (Bitmap) throws -> Data) throws -> AvatarArchive {
        let textures = try layers.mapValues(encoding)
        return AvatarArchive(rig: rig, texturePNGs: textures)
    }
}

public enum RigLayerBuilder {
    public static func build(source: Bitmap, analysisMask: FloatPlane, extractionMask: FloatPlane,
                             layout: FaceLayout, maskIsAuthoritative: Bool,
                             inpaintedSource: Bitmap? = nil, poseSweep: PoseSweepPlan = .supportedHead,
                             backend: CoreBackend = .automatic) -> RigLayerBuild {
        let plan = PartPlanner.plan(layout: layout, subjectMask: analysisMask,
                                    imageWidth: source.width, imageHeight: source.height)
        return build(source: source, extractionMask: extractionMask, plan: plan,
                     maskIsAuthoritative: maskIsAuthoritative, inpaintedSource: inpaintedSource,
                     poseSweep: poseSweep, backend: backend)
    }

    /// A host can prepare its optional inpainting request from this same plan.
    public static func build(source: Bitmap, extractionMask: FloatPlane, plan: PartPlan,
                             maskIsAuthoritative: Bool, inpaintedSource: Bitmap? = nil,
                             poseSweep: PoseSweepPlan = .supportedHead,
                             backend: CoreBackend = .automatic) -> RigLayerBuild {
        // An estimated cut-out of a picture on a background loses the gaps
        // and the colour fringe the background leaves behind.
        let preparedSource: Bitmap
        let preparedMask: FloatPlane
        let cleanedSource: Bitmap?
        if maskIsAuthoritative {
            preparedSource = source
            preparedMask = extractionMask
            cleanedSource = nil
        } else {
            let cleaned = MatteCleanup.apply(source: source, mask: extractionMask, plan: plan, backend: backend)
            preparedSource = cleaned.source
            preparedMask = cleaned.mask
            cleanedSource = Self.sourceBakingCleanedMask(cleaned.source, mask: cleaned.mask, backend: backend)
        }
        let cut = LayerFactory.extract(source: preparedSource, subjectMask: preparedMask, plan: plan,
                                       sharpenMaskEdges: !maskIsAuthoritative, inpaintedSource: inpaintedSource)
        var layers = ["body": cut.body, "neckSeam": cut.neckSeam, "head": cut.head,
                      "eyeLeft": cut.eyeLeft, "eyeRight": cut.eyeRight, "mouth": cut.mouth,
                      "mouthCavity": cut.mouthCavity]
        var plan = plan
        if let pupil = cut.eyeLeftPupil {
            layers[BindingSynthesizer.PupilPartID.leftWhite] = pupil.white
            layers[BindingSynthesizer.PupilPartID.leftIris] = pupil.iris
            plan.eyeLeftPupilTravel = pupil.travel
        }
        if let pupil = cut.eyeRightPupil {
            layers[BindingSynthesizer.PupilPartID.rightWhite] = pupil.white
            layers[BindingSynthesizer.PupilPartID.rightIris] = pupil.iris
            plan.eyeRightPupilTravel = pupil.travel
        }
        let alpha = layers.mapValues { $0.alphaPlane() }
        var rig = BindingSynthesizer.makeRig(plan: plan)
        rig.validatedPoseLimits = PoseSweepValidator.validate(rig: rig, plan: poseSweep,
                                                             alphaCoverageByPartID: alpha).validatedPoseLimits
        return RigLayerBuild(rig: rig, plan: plan, layers: layers, alphaCoverage: alpha, cleanedSource: cleanedSource)
    }

    /// Bakes the decoded mask (including the edge sharpening `extract` uses)
    /// into premultiplied source pixels so a later pass that only receives a
    /// `Bitmap` sees the same coverage as the cut layers.
    static func sourceBakingCleanedMask(_ source: Bitmap, mask: FloatPlane,
                                        backend: CoreBackend = .automatic) -> Bitmap {
        #if CASTOR_RUST_CORE
        if backend.runsRust(.matteCleanup) {
            var out = [UInt8](repeating: 0, count: source.width * source.height * 4)
            let status = rustRigStatus(.matteCleanup) {
                source.pixels.withUnsafeBufferPointer { p in
                    mask.values.withUnsafeBufferPointer { m in
                        out.withUnsafeMutableBufferPointer { o in
                            castor_rig_source_bake_cleaned_mask(
                                p.baseAddress, p.count, UInt32(source.width), UInt32(source.height),
                                m.baseAddress, m.count, UInt32(mask.width), UInt32(mask.height),
                                o.baseAddress, o.count)
                        }
                    }
                }
            }
            if status == 0, out.count == source.width * source.height * 4 {
                RustCoreActivity.recordRust(.matteCleanup)
                return Bitmap(width: source.width, height: source.height, pixels: out)
            }
            RustCoreActivity.recordFallback(.matteCleanup)
        }
        #endif
        guard mask.width == source.width, mask.height == source.height else { return source }
        var result = source
        for y in 0..<source.height {
            for x in 0..<source.width {
                let i = (y * source.width + x) * 4
                let oldAlpha = Float(result.pixels[i + 3]) / 255
                guard oldAlpha > 0 else { continue }
                let sharpened = Interpolation.smoothstep(0.55, 0.9, mask[x, y])
                let newAlpha = min(oldAlpha, min(max(sharpened, 0), 1))
                guard newAlpha < oldAlpha else { continue }
                let factor = newAlpha / oldAlpha
                for c in 0..<4 {
                    result.pixels[i + c] = UInt8((Float(result.pixels[i + c]) * factor).rounded())
                }
            }
        }
        return result
    }

    /// Adds the same front depth rig used by the Mac Quality pipeline. The
    /// profile image constrains thickness, never invents an opposite view.
    public static func addQualityDepth(front: RigLayerBuild, side: RigLayerBuild,
                                       frontSource: Bitmap, sideSource: Bitmap,
                                       frontMask: FloatPlane, sideMask: FloatPlane,
                                       strategy: QualityDepthStrategy = .faceAwareRibbon,
                                       headMeshResolution: Int = 24,
                                       poseSweep: PoseSweepPlan = .supportedHead) -> (front: RigLayerBuild, registration: QualityViewRegistration) {
        let registration = QualityViewRegistration.automatic(front: front.rig, side: side.rig)
        let thickness = ThicknessProfile.fromSideMask(sideMask).alignedToFront(rowCount: frontMask.height,
            frontImageHeight: frontSource.height, sideImageHeight: sideSource.height, registration: registration)
        let depth: DepthMap
        switch strategy {
        case .rowEllipse:
            depth = SilhouetteDepthEstimator().estimate(frontMask: frontMask, sideThickness: thickness)
        case .faceAwareRibbon:
            depth = FaceAwareRibbonDepthEstimator().estimate(frontMask: frontMask, sideThickness: thickness,
                                                            plan: front.plan, source: frontSource)
        }
        var result = front
        result.rig = BindingSynthesizer.makeDepthRig(plan: front.plan, depthMap: depth,
            depthScalePixels: Float(sideSource.width) * registration.sideScale,
            maximumHeadDepthPixels: BindingSynthesizer.recommendedHeadDepthCap(plan: front.plan),
            headMeshResolution: strategy == .faceAwareRibbon ? min(max(headMeshResolution, 12), 48) : 12)
        result.rig.validatedPoseLimits = PoseSweepValidator.validate(rig: result.rig, plan: poseSweep,
            alphaCoverageByPartID: result.alphaCoverage).validatedPoseLimits
        return (result, registration)
    }
}
