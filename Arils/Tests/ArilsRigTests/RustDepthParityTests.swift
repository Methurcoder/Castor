#if CASTOR_RUST_CORE
import CoreGraphics
import Foundation
import Testing
@testable import ArilsRigPortable

/// A drawn face: skin oval, dark fringe across the forehead, eyes, a small
/// nose shadow and a mouth, on a body silhouette.
private func faceScene(width: Int, height: Int) -> (Bitmap, FloatPlane, PartPlan) {
    var image = Bitmap(width: width, height: height)
    var mask = FloatPlane(width: width, height: height)
    let cx = Float(width) / 2, headY = Float(height) * 0.3, r = Float(width) * 0.28
    for y in 0..<height {
        for x in 0..<width {
            let dx = Float(x) - cx, dy = Float(y) - headY
            let head = dx * dx + dy * dy < r * r
            let body = abs(dx) < Float(width) * 0.32 && Float(y) > headY + r * 0.7
            guard head || body else { continue }
            mask[x, y] = 1
            var c = SIMD3<Float>(0.98, 0.86, 0.78)
            if body && !head { c = SIMD3(0.3, 0.35, 0.6) }
            if head && dy < -r * 0.35 { c = SIMD3(0.35, 0.22, 0.18) }
            if head && abs(dy - r * 0.15) < 2 && abs(dx) < 3 { c = SIMD3(0.8, 0.6, 0.55) }
            image.setRGBA(x: x, y: y, SIMD4(c.x, c.y, c.z, 1))
        }
    }
    let head = CGRect(x: Double(cx - r), y: Double(headY - r), width: Double(2 * r), height: Double(2 * r))
    let eyeL = CGRect(x: Double(cx - r * 0.55), y: Double(headY - r * 0.15), width: Double(r * 0.3), height: Double(r * 0.25))
    let eyeR = CGRect(x: Double(cx + r * 0.25), y: Double(headY - r * 0.15), width: Double(r * 0.3), height: Double(r * 0.25))
    let mouth = CGRect(x: Double(cx - r * 0.15), y: Double(headY + r * 0.45), width: Double(r * 0.3), height: Double(r * 0.12))
    let plan = PartPlan(imageWidth: width, imageHeight: height,
                        subjectRect: CGRect(x: 0, y: 0, width: width, height: height),
                        headRect: head, eyeLeftRect: eyeL, eyeRightRect: eyeR, mouthRect: mouth,
                        collarHeight: Double(r) * 0.3)
    return (image, mask, plan)
}

@Test func rustAndSwiftDepthMatch() {
    for (width, height) in [(160, 220), (97, 131)] {
        let (image, mask, plan) = faceScene(width: width, height: height)
        let small = mask.resized(width: width / 2, height: height / 2)
        for thickness in [nil, ThicknessProfile(rows: (0..<40).map { 0.2 + Float($0 % 7) * 0.02 })] {
            let a = SilhouetteDepthEstimator(backend: .swift).estimate(frontMask: mask, sideThickness: thickness)
            let b = SilhouetteDepthEstimator(backend: .rust).estimate(frontMask: mask, sideThickness: thickness)
            #expect(a.values.map(\.bitPattern) == b.values.map(\.bitPattern))
            for front in [mask, small] {
                let swift = FaceAwareRibbonDepthEstimator(backend: .swift)
                let rust = FaceAwareRibbonDepthEstimator(backend: .rust)
                let c = swift.estimate(frontMask: front, sideThickness: thickness, plan: plan, source: image)
                let d = rust.estimate(frontMask: front, sideThickness: thickness, plan: plan, source: image)
                #expect(c.values.map(\.bitPattern) == d.values.map(\.bitPattern))
                #expect(c != SilhouetteDepthEstimator(backend: .swift).estimate(frontMask: front, sideThickness: thickness))
                for fringe in [false, true] {
                    #expect(swift.diagnostics(depth: c, frontMask: front, plan: plan, source: image, sideThickness: thickness, includesFringeRelief: fringe)
                            == rust.diagnostics(depth: c, frontMask: front, plan: plan, source: image, sideThickness: thickness, includesFringeRelief: fringe))
                }
            }
        }
        let noseA = FaceAwareRibbonDepthEstimator.inferredNoseAnchor(source: image, plan: plan)
        #expect(noseA.confidence >= 0)
    }
}
#endif
