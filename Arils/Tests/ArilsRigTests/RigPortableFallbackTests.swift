#if CASTOR_RUST_CORE && DEBUG
import CoreGraphics
import Foundation
import Testing
import ArilsCore
import ArilsPlayer
@testable import ArilsRigPortable

private func fixtureBitmap(width: Int = 24, height: Int = 24) -> Bitmap {
    var bitmap = Bitmap(width: width, height: height)
    for y in 0..<height {
        for x in 0..<width {
            let fx = Float(x) / Float(max(1, width - 1))
            let fy = Float(y) / Float(max(1, height - 1))
            let dx = fx - 0.5, dy = fy - 0.45
            let alpha: Float = dx * dx + dy * dy < 0.18 ? 1 : 0.35
            bitmap.setRGBA(x: x, y: y, SIMD4((0.2 + fx * 0.7) * alpha, (0.3 + fy * 0.5) * alpha,
                                            (0.8 - fx * 0.3) * alpha, alpha))
        }
    }
    return bitmap
}

private func flatBackgroundBitmap(width: Int = 32, height: Int = 32) -> Bitmap {
    var bitmap = Bitmap(width: width, height: height)
    for y in 0..<height {
        for x in 0..<width {
            let dx = Float(x) - Float(width) * 0.5, dy = Float(y) - Float(height) * 0.55
            let subject = dx * dx / 70 + dy * dy / 120 < 1
            bitmap.setRGBA(x: x, y: y, subject ? SIMD4(0.82, 0.35, 0.32, 1) : SIMD4(0.95, 0.95, 0.92, 1))
        }
    }
    return bitmap
}

private func fixtureMask(width: Int = 24, height: Int = 24) -> FloatPlane {
    var plane = FloatPlane(width: width, height: height)
    for y in 0..<height {
        for x in 0..<width {
            let fx = Float(x) / Float(max(1, width - 1))
            let fy = Float(y) / Float(max(1, height - 1))
            let dx = fx - 0.5, dy = fy - 0.5
            plane[x, y] = dx * dx / 0.09 + dy * dy / 0.13 < 1 ? 1 : 0
        }
    }
    return plane
}

private func fixturePlan(width: Int = 24, height: Int = 24) -> PartPlan {
    let w = CGFloat(width), h = CGFloat(height)
    let head = CGRect(x: w * 0.2, y: h * 0.08, width: w * 0.6, height: h * 0.5)
    let eyeLeft = CGRect(x: w * 0.28, y: h * 0.24, width: w * 0.16, height: h * 0.12)
    let eyeRight = CGRect(x: w * 0.56, y: h * 0.24, width: w * 0.16, height: h * 0.12)
    let mouth = CGRect(x: w * 0.42, y: h * 0.42, width: w * 0.16, height: h * 0.08)
    func lids(_ rect: CGRect) -> [CGPoint] {
        [CGPoint(x: rect.minX + rect.width * 0.2, y: rect.minY + rect.height * 0.4),
         CGPoint(x: rect.midX, y: rect.minY + rect.height * 0.25),
         CGPoint(x: rect.maxX - rect.width * 0.2, y: rect.minY + rect.height * 0.4),
         CGPoint(x: rect.minX + rect.width * 0.2, y: rect.maxY - rect.height * 0.35),
         CGPoint(x: rect.midX, y: rect.maxY - rect.height * 0.25),
         CGPoint(x: rect.maxX - rect.width * 0.2, y: rect.maxY - rect.height * 0.35)]
    }
    return PartPlan(imageWidth: width, imageHeight: height,
                    subjectRect: CGRect(x: 1, y: 1, width: w - 2, height: h - 2),
                    headRect: head, eyeLeftRect: eyeLeft, eyeRightRect: eyeRight, mouthRect: mouth,
                    collarHeight: h * 0.15,
                    eyeLeftLandmarks: lids(eyeLeft), eyeRightLandmarks: lids(eyeRight))
}

private func fixtureLayout(width: Int = 24, height: Int = 24) -> FaceLayout {
    let plan = fixturePlan(width: width, height: height)
    return FaceLayout(headRect: plan.headRect, eyeLeftRect: plan.eyeLeftRect, eyeRightRect: plan.eyeRightRect,
                      mouthRect: plan.mouthRect, confidence: 0.8,
                      eyeLeftLandmarks: plan.eyeLeftLandmarks, eyeRightLandmarks: plan.eyeRightLandmarks)
}

private func fixtureContext(_ bitmap: Bitmap) -> AnalysisContext {
    AnalysisContext(bitmap: bitmap, analysisMaxDimension: max(bitmap.width, bitmap.height))!
}

private func capture(_ module: CoreModule, _ body: () -> Void) -> (rust: Int, fallback: Int) {
    RustCoreActivity.beginThreadCapture()
    body()
    let counts = RustCoreActivity.threadCounts(module)
    RustCoreActivity.endThreadCapture()
    return counts
}

private func layersEqual(_ a: ExtractedLayers, _ b: ExtractedLayers) -> Bool {
    func same(_ x: Bitmap, _ y: Bitmap) -> Bool {
        x.width == y.width && x.height == y.height && x.pixels == y.pixels
    }
    func samePupil(_ x: PupilSplit?, _ y: PupilSplit?) -> Bool {
        switch (x, y) {
        case (nil, nil): return true
        case let (x?, y?):
            return same(x.white, y.white) && same(x.iris, y.iris) && same(x.overlay, y.overlay)
                && x.travel.x.bitPattern == y.travel.x.bitPattern && x.travel.y.bitPattern == y.travel.y.bitPattern
        default: return false
        }
    }
    return same(a.body, b.body) && same(a.neckSeam, b.neckSeam) && same(a.head, b.head)
        && same(a.eyeLeft, b.eyeLeft) && same(a.eyeRight, b.eyeRight) && same(a.mouth, b.mouth)
        && same(a.mouthCavity, b.mouthCavity)
        && samePupil(a.eyeLeftPupil, b.eyeLeftPupil) && samePupil(a.eyeRightPupil, b.eyeRightPupil)
}

@Test func rustRigImageModulesRecordFallbackOnFailure() {
    let base = fixtureBitmap()
    let mask = fixtureMask()

    RustRigTestHooks.failNext(.downscale)
    var downscaled: Bitmap?
    var counts = capture(.downscale) { downscaled = base.downscaled(maxDimension: 12, backend: .rust) }
    #expect(counts.rust == 0 && counts.fallback == 1, "downscale: \(counts)")
    let swiftDownscaled = base.downscaled(maxDimension: 12, backend: .swift)
    #expect(downscaled?.width == swiftDownscaled.width && downscaled?.pixels == swiftDownscaled.pixels)

    let flat = flatBackgroundBitmap()
    let context = fixtureContext(flat)
    let provider = BorderBackgroundSubjectMaskProvider(backend: .rust)
    RustRigTestHooks.failNext(.subjectMask)
    counts = capture(.subjectMask) { _ = provider.analysisMask(for: context) }
    #expect(counts.rust == 0 && counts.fallback == 1, "subjectMask analysis: \(counts)")
    let lowGuide = flat
    let fullGuide = flatBackgroundBitmap(width: 48, height: 48)
    let sourceMask = fixtureMask(width: 32, height: 32)
    RustRigTestHooks.failNext(.subjectMask)
    counts = capture(.subjectMask) {
        _ = SubjectMaskResampling.guidedUpsampled(sourceMask, lowResolutionGuide: lowGuide,
                                                  fullResolutionGuide: fullGuide, backend: .rust)
    }
    #expect(counts.rust == 0 && counts.fallback == 1, "subjectMask upsample: \(counts)")

    RustRigTestHooks.failNext(.maskRefinement)
    counts = capture(.maskRefinement) {
        _ = SubjectMaskBoundaryRefinement.refine(mask, image: base, backend: .rust)
    }
    #expect(counts.rust == 0 && counts.fallback == 1, "maskRefinement: \(counts)")

    var vision = mask
    for i in vision.values.indices where i % 7 == 0 { vision.values[i] = 0 }
    RustRigTestHooks.failNext(.maskFusion)
    counts = capture(.maskFusion) { _ = SubjectMaskFusion.fuse(vision: vision, model: mask, backend: .rust) }
    #expect(counts.rust == 0 && counts.fallback == 1, "maskFusion.fuse: \(counts)")
    RustRigTestHooks.failNext(.maskFusion)
    counts = capture(.maskFusion) { _ = SubjectMaskFusion.modelOnly(mask, backend: .rust) }
    #expect(counts.rust == 0 && counts.fallback == 1, "maskFusion.modelOnly: \(counts)")

    var candidatesMask = FloatPlane(width: 24, height: 24)
    for y in 2..<10 { for x in 2..<10 { candidatesMask[x, y] = 1 } }
    for y in 14..<22 { for x in 14..<22 { candidatesMask[x, y] = 1 } }
    RustRigTestHooks.failNext(.subjectCandidates)
    counts = capture(.subjectCandidates) { _ = SubjectCandidates.candidates(in: candidatesMask, backend: .rust) }
    #expect(counts.rust == 0 && counts.fallback == 1, "subjectCandidates probe: \(counts)")
    RustRigTestHooks.failNext(.subjectCandidates, after: 1)
    var candidateResult: [RiggingSubjectCandidate] = []
    counts = capture(.subjectCandidates) { candidateResult = SubjectCandidates.candidates(in: candidatesMask, backend: .rust) }
    #expect(counts.rust == 0 && counts.fallback == 1, "subjectCandidates fill: \(counts)")
    #expect(!candidateResult.isEmpty)
    RustRigTestHooks.failNext(.subjectCandidates)
    counts = capture(.subjectCandidates) {
        _ = SubjectCandidates.mask(in: candidatesMask, selecting: candidateResult.first?.id ?? 0, backend: .rust)
    }
    #expect(counts.rust == 0 && counts.fallback == 1, "subjectCandidates select: \(counts)")
    RustRigTestHooks.failNext(.subjectCandidates)
    counts = capture(.subjectCandidates) {
        _ = SubjectCandidates.extractionMask(candidatesMask, supportedBy: candidatesMask, backend: .rust)
    }
    #expect(counts.rust == 0 && counts.fallback == 1, "subjectCandidates extraction: \(counts)")

    RustRigTestHooks.failNext(.partPlan)
    var plan: PartPlan?
    counts = capture(.partPlan) {
        plan = PartPlanner.plan(layout: fixtureLayout(), subjectMask: mask, imageWidth: 24, imageHeight: 24, backend: .rust)
    }
    #expect(counts.rust == 0 && counts.fallback == 1, "partPlan: \(counts)")
    #expect(plan == PartPlanner.plan(layout: fixtureLayout(), subjectMask: mask, imageWidth: 24, imageHeight: 24, backend: .swift))

    RustRigTestHooks.failNext(.pairColor)
    var colorStats: ([Float], Float)?
    counts = capture(.pairColor) {
        colorStats = QualityPairInspector.colorStatistics(bitmap: base, mask: mask, backend: .rust)
    }
    #expect(counts.rust == 0 && counts.fallback == 1, "pairColor: \(counts)")
    let swiftStats = QualityPairInspector.colorStatistics(bitmap: base, mask: mask, backend: .swift)
    #expect(colorStats?.0 == swiftStats.0 && colorStats?.1 == swiftStats.1)
}

@Test func rustRigFaceAndLandmarkModulesRecordFallbackOnFailure() async throws {
    let context = fixtureContext(flatBackgroundBitmap())
    let mask = fixtureMask(width: 32, height: 32)
    let swiftLayout = await AnimeFaceEstimator(backend: .swift).estimateLayout(context: context, subjectMask: mask)
    RustCoreActivity.beginThreadCapture()
    RustRigTestHooks.failNext(.faceEstimate)
    let failedLayout = await AnimeFaceEstimator(backend: .rust).estimateLayout(context: context, subjectMask: mask)
    let faceCounts = RustCoreActivity.threadCounts(.faceEstimate)
    RustCoreActivity.endThreadCapture()
    #expect(faceCounts.rust == 0 && faceCounts.fallback == 1, "faceEstimate: \(faceCounts)")
    #expect(failedLayout == swiftLayout)

    let layout = fixtureLayout()
    let detection = AnimeLandmarkLayout.Detection(
        bbox: [layout.headRect.minX, layout.headRect.minY, layout.headRect.maxX, layout.headRect.maxY],
        score: 0.9,
        keypoints: (0..<28).map { k in
            let rect = k < 11 ? layout.headRect : (k < 23 ? layout.eyeLeftRect : layout.mouthRect)
            return [rect.midX, rect.midY, 0.95]
        })
    let swiftLandmark = AnimeLandmarkLayout.layout(width: 24, height: 24, faces: [detection],
                                                   minimumDetectionScore: 0.3, backend: .swift)
    RustRigTestHooks.failNext(.landmarkLayout)
    var landmark: FaceLayout?
    let landmarkCounts = capture(.landmarkLayout) {
        landmark = AnimeLandmarkLayout.layout(width: 24, height: 24, faces: [detection],
                                              minimumDetectionScore: 0.3, backend: .rust)
    }
    #expect(landmarkCounts.rust == 0 && landmarkCounts.fallback == 1, "landmarkLayout: \(landmarkCounts)")
    #expect(landmark != nil && landmark == swiftLandmark)

    RustRigTestHooks.failNext(.faceReview)
    var review: FaceLayoutReview?
    let reviewCounts = capture(.faceReview) {
        review = FaceLayoutReviewer.review(layout: layout, subjectMask: mask, imageWidth: 24, imageHeight: 24, backend: .rust)
    }
    #expect(reviewCounts.rust == 0 && reviewCounts.fallback == 1, "faceReview: \(reviewCounts)")
    #expect(review != nil)
}

@Test func holeFillerFallsBackToSwiftWithoutMutatingOnRustFailure() {
    let base = fixtureBitmap(width: 32, height: 32)
    let region = CGRect(x: 4, y: 4, width: 22, height: 22)
    let hole: (Int, Int) -> Bool = { x, y in
        let dx = Float(x) - 10, dy = Float(y) - 9
        return dx * dx + dy * dy <= 36
    }
    var swift = base
    HoleFiller.fillHole(in: &swift, region: region, backend: .swift, hole: hole)
    #expect(swift.pixels != base.pixels)
    var rust = base
    RustRigTestHooks.failNext(.holeFiller)
    let counts = capture(.holeFiller) {
        HoleFiller.fillHole(in: &rust, region: region, backend: .rust, hole: hole)
    }
    #expect(counts.rust == 0 && counts.fallback == 1, "holeFiller: \(counts)")
    #expect(rust.pixels == swift.pixels, "Rust failure must leave the original untouched for the Swift redo")
    #expect(rust.pixels != base.pixels)
}

@Test func layerFactoryMatchesSwiftWhenExtractionOrLayerReadFails() {
    let source = fixtureBitmap(width: 32, height: 32)
    let mask = fixtureMask(width: 32, height: 32)
    let plan = fixturePlan(width: 32, height: 32)
    let swift = LayerFactory.extract(source: source, subjectMask: mask, plan: plan, backend: .swift)
    #expect(swift.head.width > 0 && swift.mouth.width > 0 && swift.body.width > 0)

    RustRigTestHooks.failNext(.layers)
    var fallback: ExtractedLayers?
    var counts = capture(.layers) {
        fallback = LayerFactory.extract(source: source, subjectMask: mask, plan: plan, backend: .rust)
    }
    #expect(counts.rust == 0 && counts.fallback == 1, "layers extract: \(counts)")
    #expect(fallback != nil && layersEqual(fallback!, swift))
    #expect(fallback?.head.width == swift.head.width && fallback?.mouthCavity.width == swift.mouthCavity.width)

    RustRigTestHooks.failNextLayersGet()
    var layerReadFallback: ExtractedLayers?
    counts = capture(.layers) {
        layerReadFallback = LayerFactory.extract(source: source, subjectMask: mask, plan: plan, backend: .rust)
    }
    #expect(counts.rust == 0 && counts.fallback == 1, "layers get: \(counts)")
    #expect(layerReadFallback != nil && layersEqual(layerReadFallback!, swift))
    #expect(layerReadFallback?.head.width == swift.head.width && layerReadFallback?.head.height == swift.head.height)

    let swiftMask = LayerFactory.occlusionRepairMask(source: source, subjectMask: mask, plan: plan, backend: .swift)
    RustRigTestHooks.failNext(.layers)
    var repairMask: Bitmap?
    counts = capture(.layers) {
        repairMask = LayerFactory.occlusionRepairMask(source: source, subjectMask: mask, plan: plan, backend: .rust)
    }
    #expect(counts.rust == 0 && counts.fallback == 1, "layers repair mask: \(counts)")
    #expect(repairMask?.width == swiftMask?.width && repairMask?.height == swiftMask?.height)
    #expect(repairMask?.pixels == swiftMask?.pixels)

    let mesh = DeformableMesh.grid(rect: plan.mouthRect, columns: 4, rows: 4)
    let swiftKeys = LayerFactory.mouthWarpKeyforms(mesh: mesh, backend: .swift)
    RustRigTestHooks.failNext(.mouthKeyforms)
    var keys: [WarpKeyformKey] = []
    counts = capture(.mouthKeyforms) {
        keys = LayerFactory.mouthWarpKeyforms(mesh: mesh, backend: .rust)
    }
    #expect(counts.rust == 0 && counts.fallback == 1, "mouthKeyforms: \(counts)")
    #expect(keys.count == swiftKeys.count)
    for (a, b) in zip(keys, swiftKeys) {
        #expect(a.parameterXValue == b.parameterXValue && a.parameterYValue == b.parameterYValue)
        #expect(a.vertexOffsets.map(\.x.bitPattern) == b.vertexOffsets.map(\.x.bitPattern))
        #expect(a.vertexOffsets.map(\.y.bitPattern) == b.vertexOffsets.map(\.y.bitPattern))
    }

    let cavityRect = LayerFactory.mouthCavityRect(for: plan)
    let cavityMesh = DeformableMesh.grid(rect: cavityRect, columns: 4, rows: 4)
    let swiftCavityKeys = LayerFactory.mouthCavityKeyforms(mesh: cavityMesh, backend: .swift)
    RustRigTestHooks.failNext(.mouthKeyforms)
    var cavityKeys: [WarpKeyformKey] = []
    counts = capture(.mouthKeyforms) {
        cavityKeys = LayerFactory.mouthCavityKeyforms(mesh: cavityMesh, backend: .rust)
    }
    #expect(counts.rust == 0 && counts.fallback == 1, "mouthCavityKeyforms: \(counts)")
    #expect(cavityKeys.count == swiftCavityKeys.count)
    for (a, b) in zip(cavityKeys, swiftCavityKeys) {
        #expect(a.parameterXValue == b.parameterXValue && a.parameterYValue == b.parameterYValue)
        #expect(a.vertexOffsets.map(\.x.bitPattern) == b.vertexOffsets.map(\.x.bitPattern))
        #expect(a.vertexOffsets.map(\.y.bitPattern) == b.vertexOffsets.map(\.y.bitPattern))
    }

    let swiftCavityRect = LayerFactory.mouthCavityRect(for: plan, backend: .swift)
    RustRigTestHooks.failNext(.mouthKeyforms)
    var cavityRectFallback: CGRect?
    counts = capture(.mouthKeyforms) {
        cavityRectFallback = LayerFactory.mouthCavityRect(for: plan, backend: .rust)
    }
    #expect(counts.rust == 0 && counts.fallback == 1, "mouthCavityRect: \(counts)")
    #expect(cavityRectFallback == swiftCavityRect)
}

@Test func rustRigDepthAndBindingModulesRecordFallbackOnFailure() {
    let mask = fixtureMask(width: 16, height: 16)
    let source = fixtureBitmap(width: 32, height: 32)
    let plan = fixturePlan(width: 32, height: 32)

    let swiftDepth = SilhouetteDepthEstimator(defaultThickness: 0.4, backend: .swift)
        .estimate(frontMask: mask, sideThickness: nil)
    RustRigTestHooks.failNext(.silhouetteDepth)
    var depth: DepthMap?
    var counts = capture(.silhouetteDepth) {
        depth = SilhouetteDepthEstimator(defaultThickness: 0.4, backend: .rust)
            .estimate(frontMask: mask, sideThickness: nil)
    }
    #expect(counts.rust == 0 && counts.fallback == 1, "silhouetteDepth: \(counts)")
    #expect(depth?.values.map(\.bitPattern) == swiftDepth.values.map(\.bitPattern))

    let swiftRibbon = FaceAwareRibbonDepthEstimator(backend: .swift)
        .estimate(frontMask: mask, sideThickness: nil, plan: plan, source: source)
    RustRigTestHooks.failNext(.ribbonDepth)
    var ribbon: DepthMap?
    counts = capture(.ribbonDepth) {
        ribbon = FaceAwareRibbonDepthEstimator(backend: .rust)
            .estimate(frontMask: mask, sideThickness: nil, plan: plan, source: source)
    }
    #expect(counts.rust == 0 && counts.fallback == 1, "ribbonDepth estimate: \(counts)")
    #expect(ribbon?.values.map(\.bitPattern) == swiftRibbon.values.map(\.bitPattern))

    let swiftDiagnostics = FaceAwareRibbonDepthEstimator(backend: .swift)
        .diagnostics(depth: swiftRibbon, frontMask: mask, plan: plan, source: source)
    RustRigTestHooks.failNext(.ribbonDepth)
    var diagnostics: QualityDepthDiagnostics?
    counts = capture(.ribbonDepth) {
        diagnostics = FaceAwareRibbonDepthEstimator(backend: .rust)
            .diagnostics(depth: swiftRibbon, frontMask: mask, plan: plan, source: source)
    }
    #expect(counts.rust == 0 && counts.fallback == 1, "ribbonDepth diagnostics: \(counts)")
    #expect(diagnostics?.boundaryDepth.bitPattern == swiftDiagnostics.boundaryDepth.bitPattern)
    #expect(diagnostics?.fringeFaceSeparation.bitPattern == swiftDiagnostics.fringeFaceSeparation.bitPattern)
    #expect(diagnostics?.fringeCoverage.bitPattern == swiftDiagnostics.fringeCoverage.bitPattern)

    let depthMap = DepthMap(width: 16, height: 16, fill: 1)
    RustRigTestHooks.failNext(.bindingDepth)
    var rig: AvatarRig?
    counts = capture(.bindingDepth) {
        rig = BindingSynthesizer.makeDepthRig(plan: plan, depthMap: depthMap, backend: .rust)
    }
    #expect(counts.fallback == 1, "bindingDepth: \(counts)")
    #expect(rig != nil && !(rig?.parts.isEmpty ?? true))
    let swiftRig = BindingSynthesizer.makeDepthRig(plan: plan, depthMap: depthMap, backend: .swift)
    #expect(rig?.parts.map(\.id) == swiftRig.parts.map(\.id))
    #expect(rig?.parts.map { $0.mesh.depths.map(\.bitPattern) } == swiftRig.parts.map { $0.mesh.depths.map(\.bitPattern) })
}

@Test func rustRigIntegrityRecordsFallbackOnFailure() {
    let plan = fixturePlan(width: 24, height: 24)
    let rig = BindingSynthesizer.makeRig(plan: plan)
    let evaluated = Dictionary(uniqueKeysWithValues: rig.parts.map { ($0.id, $0.mesh.vertices) })
    let swift = RigIntegrityMetrics.measure(rig: rig, evaluatedVertices: evaluated,
                                            rasterResolution: 64, backend: .swift)
    RustRigTestHooks.failNext(.integrity)
    var measured: RigIntegrityMetrics?
    let counts = capture(.integrity) {
        measured = RigIntegrityMetrics.measure(rig: rig, evaluatedVertices: evaluated,
                                               rasterResolution: 64, backend: .rust)
    }
    #expect(counts.rust == 0 && counts.fallback == 1, "integrity: \(counts)")
    #expect(measured == swift)
}

@Test func rustRigMatteCleanupRecordsFallbackAndSuccessOnce() {
    let source = flatBackgroundBitmap(width: 48, height: 40)
    var mask = fixtureMask(width: 48, height: 40)
    for i in mask.values.indices where i % 9 == 0 { mask.values[i] = 0 }
    let plan = fixturePlan(width: 48, height: 40)
    let swift = MatteCleanup.apply(source: source, mask: mask, plan: plan, backend: .swift)
    RustRigTestHooks.failNext(.matteCleanup)
    var failed: (source: Bitmap, mask: FloatPlane)?
    var counts = capture(.matteCleanup) {
        failed = MatteCleanup.apply(source: source, mask: mask, plan: plan, backend: .rust)
    }
    #expect(counts.rust == 0 && counts.fallback == 1, "matteCleanup apply: \(counts)")
    #expect(failed != nil && failed!.source.pixels == swift.source.pixels)
    #expect(failed!.mask.width == swift.mask.width && failed!.mask.values == swift.mask.values)
    RustRigTestHooks.failNext(.matteCleanup)
    counts = capture(.matteCleanup) {
        _ = RigLayerBuilder.sourceBakingCleanedMask(swift.source, mask: swift.mask, backend: .rust)
    }
    #expect(counts.rust == 0 && counts.fallback == 1, "matteCleanup bake: \(counts)")
    counts = capture(.matteCleanup) {
        _ = MatteCleanup.apply(source: source, mask: mask, plan: plan, backend: .rust)
    }
    #expect(counts.rust == 1 && counts.fallback == 0)
    counts = capture(.matteCleanup) {
        _ = RigLayerBuilder.sourceBakingCleanedMask(swift.source, mask: swift.mask, backend: .rust)
    }
    #expect(counts.rust == 1 && counts.fallback == 0)
    counts = capture(.matteCleanup) {
        _ = MatteCleanup.apply(source: source, mask: mask, plan: plan, backend: .swift)
    }
    #expect(counts.rust == 0 && counts.fallback == 0)
}

private func mascotFixture() -> (Bitmap, FloatPlane) {
    let width = 180, height = 120
    var bitmap = Bitmap(width: width, height: height)
    var mask = FloatPlane(width: width, height: height)
    func ellipse(_ x: Int, _ y: Int, _ cx: Float, _ cy: Float, _ rx: Float, _ ry: Float) -> Float {
        let dx = (Float(x) + 0.5 - cx) / rx, dy = (Float(y) + 0.5 - cy) / ry
        return dx * dx + dy * dy
    }
    for y in 0..<height {
        for x in 0..<width {
            let d = ellipse(x, y, 90, 62, 72, 48)
            guard d <= 1 else { bitmap.setRGBA(x: x, y: y, SIMD4(0.93, 0.9, 0.88, 1)); continue }
            mask[x, y] = 1
            var color = d > 0.9 ? SIMD4<Float>(0.35, 0.22, 0.18, 1) : SIMD4(0.98, 0.95, 0.9, 1)
            if ellipse(x, y, 63, 57, 6, 7) <= 1 || ellipse(x, y, 117, 57, 6, 7) <= 1 {
                color = SIMD4(0.25, 0.15, 0.12, 1)
            }
            if ellipse(x, y, 90, 72, 6, 4) <= 1 { color = SIMD4(0.9, 0.5, 0.5, 1) }
            bitmap.setRGBA(x: x, y: y, color)
        }
    }
    return (bitmap, mask)
}

@Test func rustRigMascotFaceRecordsFallbackAndSuccessOnce() {
    let (bitmap, mask) = mascotFixture()
    let swift = MascotFaceEstimator.layout(bitmap: bitmap, subjectMask: mask, scaleToOriginal: 1.5,
                                           scaleYToOriginal: 1.4, imageWidth: 270, imageHeight: 168, backend: .swift)
    #expect(swift != nil)
    RustRigTestHooks.failNext(.mascotFace)
    var failed: FaceLayout?
    var counts = capture(.mascotFace) {
        failed = MascotFaceEstimator.layout(bitmap: bitmap, subjectMask: mask, scaleToOriginal: 1.5,
                                            scaleYToOriginal: 1.4, imageWidth: 270, imageHeight: 168, backend: .rust)
    }
    #expect(counts.rust == 0 && counts.fallback == 1, "mascotFace: \(counts)")
    #expect(failed == swift)
    counts = capture(.mascotFace) {
        _ = MascotFaceEstimator.layout(bitmap: bitmap, subjectMask: mask, scaleToOriginal: 1.5,
                                       scaleYToOriginal: 1.4, imageWidth: 270, imageHeight: 168, backend: .rust)
    }
    #expect(counts.rust == 1 && counts.fallback == 0)
    counts = capture(.mascotFace) {
        _ = MascotFaceEstimator.layout(bitmap: bitmap, subjectMask: mask, scaleToOriginal: 1.5,
                                       scaleYToOriginal: 1.4, imageWidth: 270, imageHeight: 168, backend: .swift)
    }
    #expect(counts.rust == 0 && counts.fallback == 0)
    // Nil is a successful Rust result, not a fallback.
    var empty = mask
    for i in empty.values.indices { empty.values[i] = 0 }
    counts = capture(.mascotFace) {
        #expect(MascotFaceEstimator.layout(bitmap: bitmap, subjectMask: empty, scaleToOriginal: 1,
                                           imageWidth: 180, imageHeight: 120, backend: .rust) == nil)
    }
    #expect(counts.rust == 1 && counts.fallback == 0)
}

private func followingHairFixture() -> (AvatarRig, [String: Bitmap]) {
    let plan = fixturePlan(width: 120, height: 160)
    let rig = BindingSynthesizer.makeRig(plan: plan)
    var full = Bitmap(width: 120, height: 160)
    for y in 0..<160 {
        for x in 0..<120 {
            let shade = Float((x * 3 + y * 5) % 17) / 200
            full.setRGBA(x: x, y: y, SIMD4(0.62 + shade, 0.45, 0.4, 1))
        }
    }
    let layers = ["head": full.cropped(to: plan.headRect), "body": full.cropped(to: plan.subjectRect)]
    return (rig, layers)
}

private func followingHairEqual(_ a: (rig: AvatarRig, layers: [String: Bitmap])?,
                                _ b: (rig: AvatarRig, layers: [String: Bitmap])?) -> Bool {
    switch (a, b) {
    case (nil, nil): return true
    case let (x?, y?):
        guard x.rig == y.rig, x.layers.keys.sorted() == y.layers.keys.sorted() else { return false }
        return x.layers.allSatisfy { key, bitmap in
            y.layers[key]?.width == bitmap.width && y.layers[key]?.height == bitmap.height
                && y.layers[key]?.pixels == bitmap.pixels
        }
    default: return false
    }
}

@Test func rustRigFollowingHairRecordsFallbackAndSuccessOnce() {
    let (rig, layers) = followingHairFixture()
    let swift = FollowingHair.apply(rig: rig, layers: layers, backend: .swift)
    #expect(swift != nil)
    RustRigTestHooks.failNext(.followingHair)
    var failed: (rig: AvatarRig, layers: [String: Bitmap])?
    var counts = capture(.followingHair) {
        failed = FollowingHair.apply(rig: rig, layers: layers, backend: .rust)
    }
    #expect(counts.rust == 0 && counts.fallback == 1, "followingHair: \(counts)")
    #expect(followingHairEqual(failed, swift))
    counts = capture(.followingHair) {
        _ = FollowingHair.apply(rig: rig, layers: layers, backend: .rust)
    }
    #expect(counts.rust == 1 && counts.fallback == 0)
    // Nil "nothing changed" is a successful Rust call, not a fallback.
    counts = capture(.followingHair) {
        #expect(FollowingHair.apply(rig: rig, layers: [:], backend: .rust) == nil)
    }
    #expect(counts.rust == 1 && counts.fallback == 0)
    if let applied = swift {
        counts = capture(.followingHair) {
            #expect(FollowingHair.apply(rig: applied.rig, layers: applied.layers, backend: .rust) == nil)
        }
        #expect(counts.rust == 1 && counts.fallback == 0)
    }
    counts = capture(.followingHair) {
        _ = FollowingHair.apply(rig: rig, layers: layers, backend: .swift)
    }
    #expect(counts.rust == 0 && counts.fallback == 0)
}

@Test func rustRigFollowingHairFallsBackOnceForOutOfRangeImageDimensions() {
    let (rig, _) = followingHairFixture()
    let huge = 1 << 33
    let cases: [(String, Int, Int)] = [
        ("width", huge, max(1, rig.imageHeight)),
        ("height", max(1, rig.imageWidth), huge),
        ("both", huge, huge),
    ]
    for (name, width, height) in cases {
        var broken = rig
        broken.imageWidth = width
        broken.imageHeight = height
        // Empty layers makes the Swift fallback exit before building a picture.
        let swift = FollowingHair.apply(rig: broken, layers: [:], backend: .swift)
        var rust: (rig: AvatarRig, layers: [String: Bitmap])?
        let counts = capture(.followingHair) {
            rust = FollowingHair.apply(rig: broken, layers: [:], backend: .rust)
        }
        #expect(counts.rust == 0 && counts.fallback == 1, "\(name): \(counts)")
        #expect(followingHairEqual(rust, swift), "\(name)")
    }
}

private func poseSweepFixture() -> (AvatarRig, PoseSweepPlan, [String: FloatPlane], [String: FloatPlane]) {
    let plan = fixturePlan(width: 32, height: 32)
    let rig = BindingSynthesizer.makeRig(plan: plan)
    let sweep = PoseSweepPlan(yawDegrees: [-10, 0, 10], pitchDegrees: [-6, 0, 6],
                              thresholds: RigIntegrityThresholds(maximumHoleArea: 0.02, maximumGhostArea: 0.05),
                              rasterResolution: 32)
    var coverage: [String: FloatPlane] = [:]
    var unknown: [String: FloatPlane] = [:]
    for (i, part) in rig.parts.enumerated() {
        var plane = FloatPlane(width: 8, height: 8, fill: 1)
        var u = plane
        for j in plane.values.indices where (j + i) % 5 == 0 { u.values[j] = 0.4 }
        for j in plane.values.indices where (j + i) % 5 == 0 { plane.values[j] = 0.6 }
        coverage[part.id] = plane
        unknown[part.id] = u
    }
    return (rig, sweep, coverage, unknown)
}

private func poseSweepEqual(_ a: PoseSweepValidationResult, _ b: PoseSweepValidationResult) -> Bool {
    guard a.validatedPoseLimits == b.validatedPoseLimits, a.safetyPoseLimits == b.safetyPoseLimits,
          a.metricsByPose == b.metricsByPose, a.dispositionsByPose == b.dispositionsByPose else { return false }
    return true
}

@Test func rustRigPoseSweepRecordsFallbackAndSuccessOnce() {
    let (rig, sweep, coverage, unknown) = poseSweepFixture()
    let swift = PoseSweepValidator.validate(rig: rig, plan: sweep, alphaCoverageByPartID: coverage,
                                            unknownCoverageByPartID: unknown, backend: .swift)
    RustRigTestHooks.failNext(.poseSweep)
    var failed: PoseSweepValidationResult?
    var counts = capture(.poseSweep) {
        failed = PoseSweepValidator.validate(rig: rig, plan: sweep, alphaCoverageByPartID: coverage,
                                             unknownCoverageByPartID: unknown, backend: .rust)
    }
    #expect(counts.rust == 0 && counts.fallback == 1, "poseSweep failure: \(counts)")
    #expect(failed != nil && poseSweepEqual(failed!, swift))
    RustCoreActivity.beginThreadCapture()
    let rust = PoseSweepValidator.validate(rig: rig, plan: sweep, alphaCoverageByPartID: coverage,
                                           unknownCoverageByPartID: unknown, backend: .rust)
    let all = Dictionary(uniqueKeysWithValues: CoreModule.allCases.map { ($0, RustCoreActivity.threadCounts($0)) })
    RustCoreActivity.endThreadCapture()
    #expect(all[.poseSweep]?.rust == 1 && all[.poseSweep]?.fallback == 0, "poseSweep success: \(String(describing: all[.poseSweep]))")
    #expect(all[.integrity]?.rust == 0 && all[.deformation]?.rust == 0)
    #expect(poseSweepEqual(rust, swift))
    counts = capture(.poseSweep) {
        _ = PoseSweepValidator.validate(rig: rig, plan: sweep, alphaCoverageByPartID: coverage,
                                        unknownCoverageByPartID: unknown, backend: .swift)
    }
    #expect(counts.rust == 0 && counts.fallback == 0)
}

@Test func rustRigBModulesRecordSuccessOnceAndManualSwiftBackendStaysSwift() {
    let source = fixtureBitmap(width: 32, height: 32)
    let mask = fixtureMask(width: 32, height: 32)
    let plan = fixturePlan(width: 32, height: 32)
    let layout = fixtureLayout(width: 32, height: 32)
    let detection = AnimeLandmarkLayout.Detection(
        bbox: [layout.headRect.minX, layout.headRect.minY, layout.headRect.maxX, layout.headRect.maxY],
        score: 0.9,
        keypoints: (0..<28).map { k in
            let rect = k < 11 ? layout.headRect : (k < 23 ? layout.eyeLeftRect : layout.mouthRect)
            return [rect.midX, rect.midY, k == 13 ? 0.2 : 0.95]
        })
    func landmark(_ backend: CoreBackend) -> FaceLayout? {
        AnimeLandmarkLayout.layout(width: 32, height: 32, faces: [detection], minimumDetectionScore: 0.3, backend: backend)
    }
    func partPlan(_ backend: CoreBackend) -> PartPlan {
        PartPlanner.plan(layout: layout, subjectMask: mask, imageWidth: 32, imageHeight: 32, backend: backend)
    }
    let mesh = DeformableMesh.grid(rect: plan.mouthRect, columns: 4, rows: 4)
    let cavityRect = LayerFactory.mouthCavityRect(for: plan, backend: .swift)
    let cavityMesh = DeformableMesh.grid(rect: cavityRect, columns: 4, rows: 4)
    func layers(_ backend: CoreBackend) -> ExtractedLayers {
        LayerFactory.extract(source: source, subjectMask: mask, plan: plan, backend: backend)
    }

    // Explicit .swift runs no Rust and records no fallback.
    var counts = capture(.landmarkLayout) { _ = landmark(.swift) }
    #expect(counts.rust == 0 && counts.fallback == 0)
    counts = capture(.partPlan) { _ = partPlan(.swift) }
    #expect(counts.rust == 0 && counts.fallback == 0)
    counts = capture(.mouthKeyforms) {
        _ = LayerFactory.mouthWarpKeyforms(mesh: mesh, backend: .swift)
        _ = LayerFactory.mouthCavityKeyforms(mesh: cavityMesh, backend: .swift)
        _ = LayerFactory.mouthCavityRect(for: plan, backend: .swift)
    }
    #expect(counts.rust == 0 && counts.fallback == 0)
    counts = capture(.layers) { _ = layers(.swift) }
    #expect(counts.rust == 0 && counts.fallback == 0)

    // Each successful Rust call records exactly once with no fallback.
    let swiftLandmark = landmark(.swift)
    counts = capture(.landmarkLayout) { _ = landmark(.rust) }
    #expect(counts.rust == 1 && counts.fallback == 0)
    #expect(landmark(.rust) == swiftLandmark && capture(.landmarkLayout) { _ = landmark(.rust) }.rust == 1)
    let swiftPlan = partPlan(.swift)
    counts = capture(.partPlan) { _ = partPlan(.rust) }
    #expect(counts.rust == 1 && counts.fallback == 0)
    #expect(partPlan(.rust) == swiftPlan)
    let swiftWarp = LayerFactory.mouthWarpKeyforms(mesh: mesh, backend: .swift)
    counts = capture(.mouthKeyforms) { _ = LayerFactory.mouthWarpKeyforms(mesh: mesh, backend: .rust) }
    #expect(counts.rust == 1 && counts.fallback == 0)
    #expect(LayerFactory.mouthWarpKeyforms(mesh: mesh, backend: .rust) == swiftWarp)
    counts = capture(.mouthKeyforms) { _ = LayerFactory.mouthCavityKeyforms(mesh: cavityMesh, backend: .rust) }
    #expect(counts.rust == 1 && counts.fallback == 0)
    counts = capture(.mouthKeyforms) { _ = LayerFactory.mouthCavityRect(for: plan, backend: .rust) }
    #expect(counts.rust == 1 && counts.fallback == 0)
    let swiftLayers = layers(.swift)
    counts = capture(.layers) { _ = layers(.rust) }
    #expect(counts.rust == 1 && counts.fallback == 0)
    #expect(layersEqual(swiftLayers, layers(.rust)))
}
#endif
