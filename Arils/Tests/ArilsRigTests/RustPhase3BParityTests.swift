#if CASTOR_RUST_CORE
#if canImport(CoreGraphics)
import CoreGraphics
#endif
import Foundation
import Testing
import ArilsCore
import ArilsPlayer
@testable import ArilsRigPortable

/// Deterministic generator for the fixed-seed phase-3 B parity tests.
private struct Phase3BRandom {
    var state: UInt64
    mutating func next() -> UInt64 {
        state = state &* 6364136223846793005 &+ 1442695040888963407
        return state >> 11
    }
    mutating func unit() -> Double { Double(next() % 1_000_000) / 1_000_000 }
    mutating func range(_ lo: Double, _ hi: Double) -> Double { lo + (hi - lo) * unit() }
}

private func warpKeyformsBitEqual(_ a: [WarpKeyformKey], _ b: [WarpKeyformKey]) -> Bool {
    guard a.count == b.count else { return false }
    for (x, y) in zip(a, b) {
        guard x.parameterXValue.bitPattern == y.parameterXValue.bitPattern,
              x.parameterYValue.bitPattern == y.parameterYValue.bitPattern,
              x.vertexOffsets.count == y.vertexOffsets.count else { return false }
        for (p, q) in zip(x.vertexOffsets, y.vertexOffsets) {
            if p.x.bitPattern != q.x.bitPattern || p.y.bitPattern != q.y.bitPattern { return false }
        }
    }
    return true
}

private func rectBitEqual(_ a: CGRect, _ b: CGRect) -> Bool {
    a.origin.x.bitPattern == b.origin.x.bitPattern && a.origin.y.bitPattern == b.origin.y.bitPattern
        && a.size.width.bitPattern == b.size.width.bitPattern && a.size.height.bitPattern == b.size.height.bitPattern
}

private func bitmapEqual(_ a: Bitmap, _ b: Bitmap) -> Bool {
    a.width == b.width && a.height == b.height && a.pixels == b.pixels
}

private func pupilEqual(_ a: PupilSplit?, _ b: PupilSplit?) -> Bool {
    switch (a, b) {
    case (nil, nil):
        return true
    case let (a?, b?):
        return bitmapEqual(a.white, b.white) && bitmapEqual(a.iris, b.iris)
            && bitmapEqual(a.overlay, b.overlay)
            && a.travel.x.bitPattern == b.travel.x.bitPattern
            && a.travel.y.bitPattern == b.travel.y.bitPattern
    default:
        return false
    }
}

private func layersEqual(_ a: ExtractedLayers, _ b: ExtractedLayers) -> Bool {
    let left = [a.body, a.neckSeam, a.head, a.eyeLeft, a.eyeRight, a.mouth, a.mouthCavity]
    let right = [b.body, b.neckSeam, b.head, b.eyeLeft, b.eyeRight, b.mouth, b.mouthCavity]
    for i in left.indices where !bitmapEqual(left[i], right[i]) { return false }
    return pupilEqual(a.eyeLeftPupil, b.eyeLeftPupil) && pupilEqual(a.eyeRightPupil, b.eyeRightPupil)
}

@Test func phase3BMissingLandmarksParityTwentySeeds() {
    var random = Phase3BRandom(state: 0x51A7_0001)
    var hiddenCases = 0
    for trial in 0..<20 {
        let width = CGFloat(260 + trial * 13), height = CGFloat(360 + trial * 17)
        let x1 = CGFloat(random.range(-30, 40)), y1 = CGFloat(random.range(-20, 50))
        let size = CGFloat(random.range(120, 230))
        let box = [x1, y1, x1 + size, y1 + size * CGFloat(random.range(0.7, 1.25))]
        let leftHidden = trial % 3 == 0, rightHidden = trial % 3 == 1
        var keypoints: [[CGFloat]] = []
        for index in 0..<28 {
            let point = [box[0] + CGFloat(random.range(-0.05, 1.05)) * size,
                         box[1] + CGFloat(random.range(-0.05, 1.05)) * size]
            let score: CGFloat
            if (11...16).contains(index) {
                score = leftHidden ? CGFloat(random.range(0.30, 0.71)) : CGFloat(random.range(0.86, 1.0))
            } else if (17...22).contains(index) {
                score = rightHidden ? CGFloat(random.range(0.30, 0.71)) : CGFloat(random.range(0.86, 1.0))
            } else {
                score = CGFloat(random.range(0.55, 1.0))
            }
            keypoints.append(trial % 4 == 0 ? [point[0], point[1], score, 7] : [point[0], point[1], score])
        }
        let detections = [
            AnimeLandmarkLayout.Detection(bbox: box, score: 0.99, keypoints: keypoints),
            AnimeLandmarkLayout.Detection(bbox: [0, 0, 8], score: 0.1, keypoints: keypoints),
        ]
        let a = AnimeLandmarkLayout.layout(width: width, height: height, faces: detections,
                                           minimumDetectionScore: 0.5, backend: .swift)
        let b = AnimeLandmarkLayout.layout(width: width, height: height, faces: detections,
                                           minimumDetectionScore: 0.5, backend: .rust)
        #expect(a == b)
        if let a, let b {
            #expect(a.confidence.bitPattern == b.confidence.bitPattern)
            #expect(a.eyeLeftHidden == leftHidden && a.eyeRightHidden == rightHidden)
            #expect(a.eyeLeftLandmarks.count == (leftHidden ? 0 : 6))
            #expect(a.eyeRightLandmarks.count == (rightHidden ? 0 : 6))
            if a.eyeLeftHidden || a.eyeRightHidden { hiddenCases += 1 }
        } else {
            Issue.record("trial \(trial) produced no layout")
        }
    }
    #expect(hiddenCases == 14)
}

private func syntheticMask(width: Int, height: Int, crown: Bool) -> FloatPlane {
    var mask = FloatPlane(width: width, height: height)
    let top = crown ? 2 : height / 4
    for y in top..<height {
        for x in width / 5..<(width * 4 / 5) {
            let edge = (y - top < 3 && (x + y) % 4 == 0)
            mask[x, y] = edge ? 0.4 : 1
        }
    }
    return mask
}

@Test func phase3BPartPlanParityTwentySeeds() {
    var random = Phase3BRandom(state: 0x51A7_0002)
    var extended = 0, shrunken = 0
    for trial in 0..<20 {
        let width = 220 + trial * 3, height = 300 + trial * 5
        let w = CGFloat(width), h = CGFloat(height)
        let mask = syntheticMask(width: 64 + trial % 7, height: 80,
                                 crown: trial % 2 == 0)
        let head = CGRect(x: w * random.range(0.18, 0.28), y: h * random.range(0.12, 0.22),
                          width: w * random.range(0.42, 0.58), height: h * random.range(0.32, 0.44))
        let eyeY = head.midY + head.height * 0.15
        let eyeLeft = CGRect(x: head.minX + head.width * 0.18, y: eyeY,
                             width: head.width * 0.20, height: head.height * 0.10)
        let eyeRight = CGRect(x: head.maxX - head.width * 0.38, y: eyeY + CGFloat(random.range(-3, 3)),
                              width: head.width * 0.20, height: head.height * 0.10)
        let mouthWidth = trial % 3 == 0 ? w * 0.8 : head.width * 0.22
        let mouthHeight = trial % 4 == 0 ? h * 0.2 : head.height * 0.08
        let mouth = CGRect(x: head.midX - mouthWidth / 2, y: head.maxY - mouthHeight * 1.2,
                           width: mouthWidth, height: mouthHeight)
        var layout = FaceLayout(headRect: head, eyeLeftRect: eyeLeft, eyeRightRect: eyeRight,
                                mouthRect: mouth, confidence: 0.8)
        layout.eyeLeftHidden = trial % 5 == 0
        layout.eyeRightHidden = trial % 5 == 1
        let a = PartPlanner.plan(layout: layout, subjectMask: mask, imageWidth: width, imageHeight: height, backend: .swift)
        let b = PartPlanner.plan(layout: layout, subjectMask: mask, imageWidth: width, imageHeight: height, backend: .rust)
        #expect(a == b)
        #expect(a.eyeLeftHidden == layout.eyeLeftHidden && a.eyeRightHidden == layout.eyeRightHidden)
        if a.headRect.minY < head.minY { extended += 1 }
        if layout.mouthRect.width > b.headRect.width * 0.25
            && b.mouthRect.width <= b.headRect.width * 0.25 + 1e-9 { shrunken += 1 }
        // Empty / undersized masks exercise the fallback-template branches.
        if trial % 5 == 0 {
            let empty = FloatPlane(width: 4, height: 4)
            #expect(PartPlanner.plan(layout: layout, subjectMask: empty, imageWidth: width, imageHeight: height, backend: .swift)
                    == PartPlanner.plan(layout: layout, subjectMask: empty, imageWidth: width, imageHeight: height, backend: .rust))
        }
    }
    #expect(extended > 0)
    #expect(shrunken > 0)
}

@Test func phase3BMouthKeyformsParityTwentySeeds() {
    var random = Phase3BRandom(state: 0x51A7_0003)
    for trial in 0..<20 {
        let rect = CGRect(x: random.range(20, 120), y: random.range(30, 180),
                          width: random.range(18, 90), height: random.range(6, 40))
        let mesh = DeformableMesh.grid(rect: rect, columns: 1 + trial % 4, rows: 1 + trial % 3)
        let warpSwift = LayerFactory.mouthWarpKeyforms(mesh: mesh, backend: .swift)
        let warpRust = LayerFactory.mouthWarpKeyforms(mesh: mesh, backend: .rust)
        #expect(warpKeyformsBitEqual(warpSwift, warpRust))
        #expect(warpSwift.count == 4)
        #expect(warpSwift.map(\.parameterXValue) == [0, 0, 1, 1])
        #expect(warpSwift.map(\.parameterYValue) == [-1, 1, -1, 1])

        let plan = PartPlan(imageWidth: 320, imageHeight: 400, subjectRect: CGRect(x: 0, y: 0, width: 320, height: 400),
                            headRect: CGRect(x: 60, y: 40, width: 200, height: 220),
                            eyeLeftRect: CGRect(x: 90, y: 120, width: 45, height: 25),
                            eyeRightRect: CGRect(x: 185, y: 120, width: 45, height: 25),
                            mouthRect: rect, collarHeight: 30)
        let rectSwift = LayerFactory.mouthCavityRect(for: plan, backend: .swift)
        let rectRust = LayerFactory.mouthCavityRect(for: plan, backend: .rust)
        #expect(rectBitEqual(rectSwift, rectRust))
        let cavityMesh = DeformableMesh.grid(rect: rectSwift, columns: 1 + trial % 3, rows: 1 + trial % 4)
        let cavitySwift = LayerFactory.mouthCavityKeyforms(mesh: cavityMesh, backend: .swift)
        let cavityRust = LayerFactory.mouthCavityKeyforms(mesh: cavityMesh, backend: .rust)
        #expect(warpKeyformsBitEqual(cavitySwift, cavityRust))
        #expect(cavitySwift.count == 4)
    }
}

private struct SyntheticBCharacter {
    let source: Bitmap
    let mask: FloatPlane
    let plan: PartPlan
    let leftSplittable: Bool
    let rightSplittable: Bool
}

private func makeSyntheticBCharacter(trial: Int) -> SyntheticBCharacter {
    let width = 256, height = 220
    let eyeLeftRect = CGRect(x: 20, y: 50, width: 90, height: 50)
    let eyeRightRect = CGRect(x: 146, y: 50, width: 90, height: 50)
    let mouthRect = CGRect(x: 103, y: 152, width: 50, height: 18)
    let hiddenLeft = trial % 4 == 1
    let hiddenRight = trial % 4 == 2
    let fillIris = trial % 4 == 3
    let leftIrisRadius: CGFloat = fillIris ? 40 : 13
    let rightIrisRadius: CGFloat = 14
    var source = Bitmap(width: width, height: height)
    for y in 0..<height {
        for x in 0..<width {
            let shade = Float((x * 3 + y * 5 + trial * 7) % 19) / 255
            let topHair = y < 44
            let c = topHair ? SIMD3<Float>(0.34 + shade, 0.24 + shade, 0.28 + shade)
                            : SIMD3<Float>(0.94 + shade * 0.2, 0.83 + shade * 0.3, 0.76 + shade * 0.2)
            source.setRGBA(x: x, y: y, SIMD4(c.x, c.y, c.z, 1))
        }
    }
    func drawEye(_ rect: CGRect, irisRadius: CGFloat, irisShift: CGFloat) {
        let originX = Int(rect.minX), originY = Int(rect.minY)
        let center = CGPoint(x: rect.width / 2, y: rect.height / 2 + 0.5)
        for y in 0..<Int(rect.height) {
            for x in 0..<Int(rect.width) {
                let px = CGFloat(x) + 0.5, py = CGFloat(y) + 0.5
                let dx = (px - center.x) / 34, dy = (py - center.y) / 13
                let inOpening = dx * dx + dy * dy <= 1
                let lash = dx * dx + dy * dy <= 1.35 && py < center.y - 9
                let iris = hypot(px - center.x - irisShift, py - center.y) <= irisRadius
                let highlight = hypot(px - center.x - irisShift - 4, py - center.y + 5) <= 2.5
                var color = SIMD4<Float>(0.94, 0.83, 0.76, 1)
                if inOpening { color = SIMD4(0.97, 0.97, 0.98, 1) }
                if inOpening && iris { color = SIMD4(0.52, 0.24, 0.44, 1) }
                if inOpening && iris && highlight { color = SIMD4(1, 1, 1, 1) }
                if lash { color = SIMD4(0.12, 0.08, 0.08, 1) }
                source.setRGBA(x: originX + x, y: originY + y, color)
            }
        }
    }
    drawEye(eyeLeftRect, irisRadius: leftIrisRadius, irisShift: CGFloat(trial % 5 - 2) * 0.7)
    drawEye(eyeRightRect, irisRadius: rightIrisRadius, irisShift: CGFloat(2 - trial % 4) * 0.5)
    let mask = FloatPlane(width: width, height: height, fill: 1)
    let localLandmarks: [CGPoint] = [
        CGPoint(x: 15, y: 21), CGPoint(x: 45, y: 13), CGPoint(x: 75, y: 21),
        CGPoint(x: 18, y: 32), CGPoint(x: 45, y: 39), CGPoint(x: 72, y: 32),
    ]
    func landmarks(_ rect: CGRect) -> [CGPoint] {
        localLandmarks.map { CGPoint(x: rect.minX + $0.x, y: rect.minY + $0.y) }
    }
    var plan = PartPlan(
        imageWidth: width, imageHeight: height,
        subjectRect: CGRect(x: 0, y: 0, width: width, height: height),
        headRect: CGRect(x: 10, y: 15, width: 236, height: 180),
        eyeLeftRect: eyeLeftRect, eyeRightRect: eyeRightRect, mouthRect: mouthRect,
        collarHeight: 28,
        eyeLeftLandmarks: hiddenLeft ? [] : landmarks(eyeLeftRect),
        eyeRightLandmarks: hiddenRight ? [] : landmarks(eyeRightRect),
        eyeLeftHidden: hiddenLeft, eyeRightHidden: hiddenRight)
    plan.eyeLeftPupilTravel = nil
    plan.eyeRightPupilTravel = nil
    return SyntheticBCharacter(source: source, mask: mask, plan: plan,
                               leftSplittable: !fillIris, rightSplittable: true)
}

@Test func phase3BLayersParityTwentySeeds() {
    var splitCount = 0, hiddenCount = 0, bothSides = 0
    for trial in 0..<20 {
        let scene = makeSyntheticBCharacter(trial: trial)
        var scenePlan = scene.plan
        let sharpen = trial % 2 == 0
        let inpainted: Bitmap? = trial % 3 == 0 ? scene.source : nil
        let swift = LayerFactory.extract(source: scene.source, subjectMask: scene.mask, plan: scenePlan,
                                         sharpenMaskEdges: sharpen, inpaintedSource: inpainted, backend: .swift)
        let rust = LayerFactory.extract(source: scene.source, subjectMask: scene.mask, plan: scenePlan,
                                        sharpenMaskEdges: sharpen, inpaintedSource: inpainted, backend: .rust)
        #expect(layersEqual(swift, rust), "trial \(trial)")
        #expect(swift.mouthCavity.width >= 2 && swift.mouthCavity.height >= 2)
        #expect(layersEqual(swift, rust))
        // Layer shape: hidden eyes keep the same-size cropped rectangle but
        // every pixel must be transparent; visible eye layers are non-empty.
        func isZero(_ bitmap: Bitmap) -> Bool { bitmap.pixels.allSatisfy { $0 == 0 } }
        if scenePlan.eyeLeftHidden {
            #expect(isZero(swift.eyeLeft) && isZero(rust.eyeLeft))
            #expect(swift.eyeLeft.width == Int(scenePlan.eyeLeftRect.width))
            #expect(swift.eyeLeft.height == Int(scenePlan.eyeLeftRect.height))
            hiddenCount += 1
        } else {
            #expect(!isZero(swift.eyeLeft))
        }
        if scenePlan.eyeRightHidden {
            #expect(isZero(swift.eyeRight) && isZero(rust.eyeRight))
            #expect(swift.eyeRight.width == Int(scenePlan.eyeRightRect.width))
            #expect(swift.eyeRight.height == Int(scenePlan.eyeRightRect.height))
            hiddenCount += 1
        } else {
            #expect(!isZero(swift.eyeRight))
        }
        if scenePlan.eyeLeftHidden || scenePlan.eyeRightHidden {
            // One hidden eye still lets the visible eye split.
            if scenePlan.eyeLeftHidden {
                #expect(swift.eyeLeftPupil == nil && swift.eyeRightPupil != nil)
                #expect(swift.eyeRightPupil?.overlay.pixels == swift.eyeRight.pixels)
            } else {
                #expect(swift.eyeLeftPupil != nil && swift.eyeRightPupil == nil)
                #expect(swift.eyeLeftPupil?.overlay.pixels == swift.eyeLeft.pixels)
            }
        } else if scene.leftSplittable {
            // Both visible and split: both pupils exist and overlays replace
            // the eye layers.
            #expect(swift.eyeLeftPupil != nil && swift.eyeRightPupil != nil)
            #expect(swift.eyeLeftPupil?.overlay.pixels == swift.eyeLeft.pixels)
            #expect(swift.eyeRightPupil?.overlay.pixels == swift.eyeRight.pixels)
            bothSides += 1
        } else {
            // Both visible but one cannot split: neither may split.
            #expect(swift.eyeLeftPupil == nil && swift.eyeRightPupil == nil)
        }
        if swift.eyeLeftPupil != nil || swift.eyeRightPupil != nil { splitCount += 1 }
        scenePlan.eyeLeftPupilTravel = swift.eyeLeftPupil?.travel
        scenePlan.eyeRightPupilTravel = swift.eyeRightPupil?.travel
    }
    #expect(hiddenCount == 10)
    #expect(splitCount == 15)
    #expect(bothSides == 5)
}
#endif
