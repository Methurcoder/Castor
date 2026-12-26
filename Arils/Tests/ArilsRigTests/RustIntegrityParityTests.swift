#if CASTOR_RUST_CORE
import CoreGraphics
import Foundation
import Testing
import ArilsCore
import ArilsPlayer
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

@Test func rustAndSwiftIntegrityAndPoseSweepMatch() {
    for (width, height) in [(180, 240), (123, 161)] {
        let (image, mask, plan) = character(width: width, height: height)
        let build = RigLayerBuilder.build(source: image, extractionMask: mask, plan: plan, maskIsAuthoritative: true)
        let rig = build.rig
        var sweep = PoseSweepPlan(yawDegrees: [-25, -12, 0, 12, 25], pitchDegrees: [-8, 0, 4, 8], rasterResolution: 96)
        sweep.thresholds = RigIntegrityThresholds(maximumHoleArea: 0.004, maximumGhostArea: 0.01)
        let a = PoseSweepValidator.validate(rig: rig, plan: sweep, alphaCoverageByPartID: build.alphaCoverage, backend: .swift)
        let b = PoseSweepValidator.validate(rig: rig, plan: sweep, alphaCoverageByPartID: build.alphaCoverage, backend: .rust)
        #expect(a.metricsByPose == b.metricsByPose)
        #expect(a.validatedPoseLimits == b.validatedPoseLimits && a.safetyPoseLimits == b.safetyPoseLimits)
        #expect(a.metricsByPose.values.contains { $0.holeArea > 0 || $0.ghostArea > 0 })
        // The 2D measure with unknown coverage and a missing part.
        let evaluator = DeformationEvaluator3D(rig: rig, backend: .swift)
        var evaluated = evaluator.evaluate(parameters: [.angleX: 18, .angleY: -5]).mapValues { $0.map { SIMD2($0.x, $0.y) } }
        evaluated.removeValue(forKey: "eyeLeft")
        let unknown = build.alphaCoverage.mapValues { plane -> FloatPlane in
            var p = plane
            for i in p.values.indices where i % 5 == 0 { p.values[i] *= 0.5 }
            return p
        }
        let c = RigIntegrityMetrics.measure(rig: rig, evaluatedVertices: evaluated, alphaCoverageByPartID: build.alphaCoverage,
                                            unknownCoverageByPartID: unknown, rasterResolution: 128, backend: .swift)
        let d = RigIntegrityMetrics.measure(rig: rig, evaluatedVertices: evaluated, alphaCoverageByPartID: build.alphaCoverage,
                                            unknownCoverageByPartID: unknown, rasterResolution: 128, backend: .rust)
        #expect(c == d)
        #expect(c.unknownExposure > 0)
    }
}
#endif
