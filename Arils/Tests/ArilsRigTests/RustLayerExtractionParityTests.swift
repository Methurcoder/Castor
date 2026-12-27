#if CASTOR_RUST_CORE
import CoreGraphics
import Foundation
import Testing
@testable import ArilsRigPortable

/// A painted character: hair, face, eyes, mouth, neck and body, with a soft
/// subject mask, so every layer and the underpaint run.
private func character(width: Int, height: Int) -> (Bitmap, FloatPlane, PartPlan) {
    var image = Bitmap(width: width, height: height)
    var mask = FloatPlane(width: width, height: height)
    let cx = Float(width) / 2, headY = Float(height) * 0.3, r = Float(width) * 0.27
    for y in 0..<height {
        for x in 0..<width {
            let dx = Float(x) - cx, dy = Float(y) - headY
            let head = dx * dx + dy * dy < r * r
            let hair = dx * dx + (dy + r * 0.1) * (dy + r * 0.1) < (r * 1.1) * (r * 1.1) && (dy < -r * 0.2 || abs(dx) > r * 0.75)
            let neck = abs(dx) < r * 0.25 && dy > 0 && dy < r * 1.3
            let body = abs(dx) < Float(width) * 0.36 && dy > r * 1.15
            guard head || hair || neck || body else { continue }
            var c = SIMD3<Float>(0.97, 0.85, 0.77)
            if hair { c = SIMD3(0.42, 0.25, 0.2 + Float(x % 13) / 100) }
            if body && !neck { c = SIMD3(0.25, 0.3, 0.55) }
            let edge = !head && !body && (x + y) % 3 == 0
            let alpha: Float = edge ? 0.7 : 1
            image.setRGBA(x: x, y: y, SIMD4(c.x * alpha, c.y * alpha, c.z * alpha, alpha))
            mask[x, y] = alpha
        }
    }
    let headRect = CGRect(x: Double(cx - r * 1.1), y: Double(headY - r * 1.2), width: Double(2.2 * r), height: Double(2.25 * r))
    let eyeL = CGRect(x: Double(cx - r * 0.55), y: Double(headY - r * 0.1), width: Double(r * 0.32), height: Double(r * 0.28))
    let eyeR = CGRect(x: Double(cx + r * 0.23), y: Double(headY - r * 0.1), width: Double(r * 0.32), height: Double(r * 0.28))
    let mouth = CGRect(x: Double(cx - r * 0.16), y: Double(headY + r * 0.48), width: Double(r * 0.32), height: Double(r * 0.15))
    var plan = PartPlan(imageWidth: width, imageHeight: height,
                        subjectRect: CGRect(x: 2, y: 1, width: width - 4, height: height - 2),
                        headRect: headRect, eyeLeftRect: eyeL, eyeRightRect: eyeR, mouthRect: mouth,
                        collarHeight: Double(r) * 0.35)
    for (index, eye) in [eyeL, eyeR].enumerated() {
        let points = [CGPoint(x: eye.minX + eye.width * 0.2, y: eye.minY + eye.height * 0.35),
                      CGPoint(x: eye.midX, y: eye.minY + eye.height * 0.25),
                      CGPoint(x: eye.maxX - eye.width * 0.2, y: eye.minY + eye.height * 0.35),
                      CGPoint(x: eye.minX + eye.width * 0.22, y: eye.maxY - eye.height * 0.3),
                      CGPoint(x: eye.midX, y: eye.maxY - eye.height * 0.25),
                      CGPoint(x: eye.maxX - eye.width * 0.22, y: eye.maxY - eye.height * 0.3)]
        if index == 0 { plan.eyeLeftLandmarks = points } else { plan.eyeRightLandmarks = points }
    }
    return (image, mask, plan)
}

private func same(_ x: Bitmap, _ y: Bitmap) -> Bool {
    x.width == y.width && x.height == y.height && x.pixels == y.pixels
}

private func same(_ x: PupilSplit?, _ y: PupilSplit?) -> Bool {
    switch (x, y) {
    case (nil, nil):
        return true
    case let (x?, y?):
        return same(x.white, y.white) && same(x.iris, y.iris) && same(x.overlay, y.overlay)
            && x.travel.x.bitPattern == y.travel.x.bitPattern
            && x.travel.y.bitPattern == y.travel.y.bitPattern
    default:
        return false
    }
}

private func same(_ a: ExtractedLayers, _ b: ExtractedLayers) -> Bool {
    let left: [Bitmap] = [a.body, a.neckSeam, a.head, a.eyeLeft, a.eyeRight, a.mouth, a.mouthCavity]
    let right: [Bitmap] = [b.body, b.neckSeam, b.head, b.eyeLeft, b.eyeRight, b.mouth, b.mouthCavity]
    for index in left.indices where !same(left[index], right[index]) { return false }
    return same(a.eyeLeftPupil, b.eyeLeftPupil) && same(a.eyeRightPupil, b.eyeRightPupil)
}

@Test func rustAndSwiftLayerExtractionMatch() {
    var layerPairs: [(ExtractedLayers, ExtractedLayers)] = []
    for (width, height) in [(180, 240), (123, 161)] {
        let (image, mask, plan) = character(width: width, height: height)
        var noLandmarks = plan
        noLandmarks.eyeLeftLandmarks = []
        let small = mask.resized(width: width / 2, height: height / 2)
        var inpainted = image
        for i in stride(from: 0, to: inpainted.pixels.count, by: 4) { inpainted.pixels[i] = 200; inpainted.pixels[i + 3] = 255 }
        for (p, m, sharpen, fill) in [(plan, mask, false, nil), (noLandmarks, small, true, nil), (plan, mask, false, inpainted)] as [(PartPlan, FloatPlane, Bool, Bitmap?)] {
            let a = LayerFactory.extract(source: image, subjectMask: m, plan: p, sharpenMaskEdges: sharpen, inpaintedSource: fill, backend: .swift)
            let b = LayerFactory.extract(source: image, subjectMask: m, plan: p, sharpenMaskEdges: sharpen, inpaintedSource: fill, backend: .rust)
            layerPairs.append((a, b))
            #expect(a.head.pixels.contains { $0 != 0 } && a.mouth.width > 0 && a.neckSeam.width > 0)
            // The occlusion-repair mask still matches exactly; only the
            // extracted layer pixels are a phase-0 parity gap.
            let ra = LayerFactory.occlusionRepairMask(source: image, subjectMask: m, plan: p, sharpenMaskEdges: sharpen, backend: .swift)
            let rb = LayerFactory.occlusionRepairMask(source: image, subjectMask: m, plan: p, sharpenMaskEdges: sharpen, backend: .rust)
            #expect(ra?.pixels == rb?.pixels)
            #expect(ra != nil)
        }
    }
    for (a, b) in layerPairs {
        #expect(same(a, b))
    }
}
#endif
