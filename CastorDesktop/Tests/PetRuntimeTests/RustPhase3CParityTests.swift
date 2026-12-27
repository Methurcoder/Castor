#if CASTOR_RUST_CORE
import ArilsCore
import ArilsPlayer
import ArilsRigPortable
import Foundation
import Testing

/// Deterministic generator for the fixed-seed phase-3 C parity tests.
private struct Phase3CRandom {
    var state: UInt64
    mutating func next() -> UInt64 {
        state = state &* 6364136223846793005 &+ 1442695040888963407
        return state >> 11
    }
    mutating func unit() -> Double { Double(next() % 1_000_000) / 1_000_000 }
    mutating func range(_ lo: Double, _ hi: Double) -> Double { lo + (hi - lo) * unit() }
    mutating func f(_ lo: Float, _ hi: Float) -> Float { Float(range(Double(lo), Double(hi))) }
}

private func phase3CMatteScene(trial: Int, _ random: inout Phase3CRandom) -> (Bitmap, FloatPlane, PartPlan) {
    let width = 72 + trial * 3, height = 64 + trial * 2
    let cx = Float(width) * random.f(0.44, 0.56)
    let cy = Float(height) * random.f(0.48, 0.58)
    let rx = Float(width) * random.f(0.24, 0.36)
    let ry = Float(height) * random.f(0.28, 0.4)
    let bg = SIMD3<Float>(random.f(0.55, 0.9), random.f(0.55, 0.9), random.f(0.55, 0.9))
    let hair = SIMD3<Float>(random.f(0.12, 0.35), random.f(0.1, 0.28), random.f(0.1, 0.3))
    let skin = SIMD3<Float>(random.f(0.78, 0.98), random.f(0.66, 0.86), random.f(0.58, 0.78))
    var source = Bitmap(width: width, height: height)
    var mask = FloatPlane(width: width, height: height)
    for y in 0..<height {
        for x in 0..<width {
            let fx = Float(x) + 0.5, fy = Float(y) + 0.5
            let dx = (fx - cx) / rx, dy = (fy - cy) / ry
            let d = dx * dx + dy * dy
            var color = bg + SIMD3<Float>(repeating: Float(y) / Float(height) * 0.05)
            var alpha: Float = 0
            if d < 1.12 {
                color = hair
                alpha = d < 0.98 ? 1 : max(0, (1.12 - d) / 0.14)
            }
            if d < 0.78 {
                color = skin
                alpha = 1
            }
            // A few background-coloured gaps near the outline and soft fringe.
            let gap = (x * 7 + y * 11 + trial * 5) % 53 == 0 && d > 0.8 && d < 1.1
            if gap { color = bg; alpha = 0 }
            let shadow = SIMD3<Float>(repeating: 0.01) * Float((x * 3 + y * 5 + trial) % 7)
            let c = SIMD3<Float>(min(1, max(0, color.x + shadow.x)), min(1, max(0, color.y + shadow.y)), min(1, max(0, color.z + shadow.z)))
            source.setRGBA(x: x, y: y, SIMD4(c.x, c.y, c.z, 1))
            mask[x, y] = alpha
        }
    }
    let head = CGRect(x: Double(cx - rx), y: Double(cy - ry), width: Double(rx * 2), height: Double(ry * 1.7))
    let eyeW = max(4, Double(rx) * 0.34), eyeH = max(3, Double(ry) * 0.24)
    let eyeL = CGRect(x: head.minX + head.width * 0.18, y: head.minY + head.height * 0.38, width: eyeW, height: eyeH)
    let eyeR = CGRect(x: head.maxX - head.width * 0.18 - eyeW, y: head.minY + head.height * 0.38, width: eyeW, height: eyeH)
    let mouth = CGRect(x: head.midX - head.width * 0.1, y: head.minY + head.height * 0.66,
                       width: head.width * 0.2, height: head.height * 0.1)
    let layout = FaceLayout(headRect: head, eyeLeftRect: eyeL, eyeRightRect: eyeR, mouthRect: mouth,
                            confidence: 0.8)
    let plan = PartPlanner.plan(layout: layout, subjectMask: mask, imageWidth: width, imageHeight: height,
                                backend: .swift)
    return (source, mask, plan)
}

private func phase3CBitmapEqual(_ a: Bitmap, _ b: Bitmap) -> Bool {
    a.width == b.width && a.height == b.height && a.pixels == b.pixels
}

private func phase3CPlaneEqual(_ a: FloatPlane, _ b: FloatPlane) -> Bool {
    a.width == b.width && a.height == b.height
        && a.values.map(\.bitPattern) == b.values.map(\.bitPattern)
}

@Test func phase3CMatteCleanupParityTwentySeeds() {
    var random = Phase3CRandom(state: 0x51A7_C001)
    var changed = 0
    var bakedChanged = 0
    for trial in 0..<20 {
        let (source, mask, plan) = phase3CMatteScene(trial: trial, &random)
        let swift = MatteCleanup.apply(source: source, mask: mask, plan: plan, backend: .swift)
        let rust = MatteCleanup.apply(source: source, mask: mask, plan: plan, backend: .rust)
        #expect(phase3CBitmapEqual(swift.source, rust.source), "trial \(trial) source")
        #expect(phase3CPlaneEqual(swift.mask, rust.mask), "trial \(trial) mask")
        if !phase3CBitmapEqual(swift.source, source) || !phase3CPlaneEqual(swift.mask, mask) { changed += 1 }

        // Also exercise a mismatched-resolution mask through the public apply.
        let smallMask = mask.resized(width: max(8, mask.width / 2), height: max(8, mask.height / 2))
        let smallSwift = MatteCleanup.apply(source: source, mask: smallMask, plan: plan, backend: .swift)
        let smallRust = MatteCleanup.apply(source: source, mask: smallMask, plan: plan, backend: .rust)
        #expect(phase3CBitmapEqual(smallSwift.source, smallRust.source), "trial \(trial) small source")
        #expect(phase3CPlaneEqual(smallSwift.mask, smallRust.mask), "trial \(trial) small mask")

        let shortSweep = PoseSweepPlan(yawDegrees: [0], pitchDegrees: [0], rasterResolution: 24)
        let buildSwift = RigLayerBuilder.build(source: source, extractionMask: mask, plan: plan,
                                               maskIsAuthoritative: false, poseSweep: shortSweep, backend: .swift)
        let buildRust = RigLayerBuilder.build(source: source, extractionMask: mask, plan: plan,
                                              maskIsAuthoritative: false, poseSweep: shortSweep, backend: .rust)
        let bakedSwift = try! #require(buildSwift.cleanedSource)
        let bakedRust = try! #require(buildRust.cleanedSource)
        #expect(phase3CBitmapEqual(bakedSwift, bakedRust), "trial \(trial) baked")
        if !phase3CBitmapEqual(bakedSwift, source) { bakedChanged += 1 }
        #expect(phase3CBitmapEqual(buildSwift.layers["body"] ?? source, buildRust.layers["body"] ?? source))
    }
    #expect(changed > 0)
    #expect(bakedChanged > 0)
}
#endif
