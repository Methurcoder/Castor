#if CASTOR_RUST_CORE
import CoreGraphics
import Foundation
import Testing
@testable import ArilsRigPortable

private struct ReviewRandom {
    var state: UInt64
    mutating func next() -> UInt64 {
        state = state &* 6364136223846793005 &+ 1442695040888963407
        return state >> 11
    }
    mutating func unit() -> Double { Double(next() % 1_000_000) / 1_000_000 }
    mutating func range(_ lo: Double, _ hi: Double) -> Double { lo + (hi - lo) * unit() }
}

private func noiseBitmap(width: Int, height: Int, seed: UInt64) -> Bitmap {
    var random = ReviewRandom(state: seed)
    var pixels = [UInt8](repeating: 0, count: width * height * 4)
    for i in stride(from: 0, to: pixels.count, by: 4) {
        let alpha = UInt8(truncatingIfNeeded: random.next())
        pixels[i + 3] = alpha
        for c in 0..<3 { pixels[i + c] = UInt8(truncatingIfNeeded: random.next() % (UInt64(alpha) + 1)) }
    }
    return Bitmap(width: width, height: height, pixels: pixels)
}

@Test func rustAndSwiftQualityColorStatisticsMatch() {
    var cases: [(Bitmap, FloatPlane)] = []
    for bitmap in [SyntheticCharacter.bitmap(), SyntheticCharacter.bitmapOnOpaqueBackground(), WideHairFace.bitmap()] {
        cases.append((bitmap, bitmap.alphaPlane()))
    }
    let noise = noiseBitmap(width: 97, height: 61, seed: 7)
    var random = ReviewRandom(state: 3)
    var values: [Float] = []
    for _ in 0..<(80 * 70) { values.append(Float(random.unit())) }
    cases.append((noise, FloatPlane(width: 80, height: 70, values: values)))
    cases.append((noise, FloatPlane(width: 97, height: 61, fill: 0)))
    for (bitmap, mask) in cases {
        let a = QualityPairInspector.colorStatistics(bitmap: bitmap, mask: mask, backend: .swift)
        let b = QualityPairInspector.colorStatistics(bitmap: bitmap, mask: mask, backend: .rust)
        #expect(a.0.map(\.bitPattern) == b.0.map(\.bitPattern))
        #expect(a.1.bitPattern == b.1.bitPattern)
    }
}

@Test func rustAndSwiftFaceLayoutReviewsMatch() {
    var random = ReviewRandom(state: 11)
    let bitmap = SyntheticCharacter.bitmap()
    let masks = [bitmap.alphaPlane(), FloatPlane(width: 40, height: 30, fill: 0)]
    var issueCount = 0
    for trial in 0..<600 {
        func rect(_ size: Double) -> CGRect {
            let w = random.range(trial % 7 == 0 ? -size : 0, size)
            let h = random.range(trial % 11 == 0 ? -size : 0, size)
            return CGRect(x: random.range(-20, 500), y: random.range(-20, 700), width: w, height: h)
        }
        let layout = FaceLayout(headRect: rect(400), eyeLeftRect: rect(60), eyeRightRect: rect(60),
                                mouthRect: rect(50), confidence: Float(random.range(0, 1.1)))
        let mask = masks[trial % masks.count]
        let width = Int(random.range(1, 900)), height = Int(random.range(1, 900))
        let a = FaceLayoutReviewer.review(layout: layout, subjectMask: mask, imageWidth: width, imageHeight: height, backend: .swift)
        let b = FaceLayoutReviewer.review(layout: layout, subjectMask: mask, imageWidth: width, imageHeight: height, backend: .rust)
        #expect(a == b)
        #expect(a.confidence.bitPattern == b.confidence.bitPattern)
        issueCount += a.issues.count
    }
    #expect(issueCount > 0)
}

@Test func rustAndSwiftLandmarkLayoutsMatch() {
    // Phase 0 parity: base 14d2755 added hidden-eye handling and excludes
    // hidden-eye landmarks from confidence; castor-rig still averages all
    // 28 landmarks and returns every landmark pair (phase 3 catches up).
    withKnownIssue("Rust landmark layout is the 70e21fa version: no hidden-eye handling or confidence exclusion") {
        var random = ReviewRandom(state: 29)
        var found = 0
        for trial in 0..<800 {
            let x1 = random.range(-80, 400), y1 = random.range(-80, 400)
            let size = random.range(trial % 13 == 0 ? 0 : 2, 260)
            var keypoints: [[CGFloat]] = []
            for index in 0..<AnimeLandmarkLayout.Landmarks.count {
                let x = x1 + random.range(-0.1, 1.1) * size, y = y1 + random.range(-0.1, 1.1) * size
                switch (trial % 17, index) {
                case (3, 5): keypoints.append([.nan, y])
                case (5, _): keypoints.append([x, y])
                case (7, 13): keypoints.append([x, y, 0.4, 9])
                case (9, 20): keypoints.append([x, y, 1, 1, 1])
                default: keypoints.append([x, y, random.range(-0.2, 1.1)])
                }
            }
            if trial % 19 == 0 { keypoints[24] = [keypoints[24][0], keypoints[25][1], 0.9] }
            let detections = [
                AnimeLandmarkLayout.Detection(bbox: [x1, y1, x1 + size, y1 + size * random.range(0.6, 1.3)],
                                              score: Float(random.range(0, 1)), keypoints: keypoints),
                AnimeLandmarkLayout.Detection(bbox: [0, 0, 10], score: 0.2, keypoints: keypoints),
            ]
            let width = CGFloat(random.range(trial % 23 == 0 ? -1 : 1, 600)), height = CGFloat(random.range(1, 600))
            let minimum = Float(random.range(0, 0.6))
            let a = AnimeLandmarkLayout.layout(width: width, height: height, faces: detections, minimumDetectionScore: minimum, backend: .swift)
            let b = AnimeLandmarkLayout.layout(width: width, height: height, faces: detections, minimumDetectionScore: minimum, backend: .rust)
            #expect(a == b)
            if let a, let b { #expect(a.confidence.bitPattern == b.confidence.bitPattern); found += 1 }
        }
        #expect(found > 100)
    }
}

@Test func rustAndSwiftAreaDownscalesMatch() {
    let sources = [noiseBitmap(width: 1201, height: 803, seed: 41), noiseBitmap(width: 37, height: 590, seed: 43),
                   noiseBitmap(width: 300, height: 300, seed: 47), SyntheticCharacter.bitmap()]
    for source in sources {
        for maxDimension in [256, 255, 97, 1, 0, 2000] {
            let a = source.downscaled(maxDimension: maxDimension, backend: .swift)
            let b = source.downscaled(maxDimension: maxDimension, backend: .rust)
            #expect(a.width == b.width && a.height == b.height && a.pixels == b.pixels)
        }
    }
}
#endif
