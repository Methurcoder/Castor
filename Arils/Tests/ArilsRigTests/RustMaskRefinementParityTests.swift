#if CASTOR_RUST_CORE
import Foundation
import Testing
@testable import ArilsRigPortable

/// A loose mask around a figure on a flat background: a halo of background
/// inside the boundary, a background pocket between the arms, noise.
private func scene(width: Int, height: Int, noise: UInt32) -> (Bitmap, FloatPlane) {
    var image = Bitmap(width: width, height: height)
    var mask = FloatPlane(width: width, height: height)
    var g: UInt32 = 0x9E37_79B9 &+ noise
    for y in 0..<height {
        for x in 0..<width {
            g ^= g << 13; g ^= g >> 17; g ^= g << 5
            let n = Float(g % (noise + 1)) / 255
            let dx = Float(x - width / 2) / Float(width), dy = Float(y - height / 2) / Float(height)
            let figure = dx * dx / 0.04 + dy * dy / 0.09 < 1
            let pocket = abs(dx) < 0.03 && dy > 0.05 && dy < 0.15
            var c = SIMD3<Float>(0.93 + n, 0.94 + n, 0.9 + n)
            if figure && !pocket { c = SIMD3(0.7, 0.3 + Float(y % 9) / 40, 0.35) }
            image.setRGBA(x: x, y: y, SIMD4(c.x, c.y, c.z, 1))
            mask[x, y] = dx * dx / 0.046 + dy * dy / 0.102 < 1 ? 1 : (x % 11 == 0 ? 0.6 : 0)
        }
    }
    return (image, mask)
}

@Test func rustAndSwiftMaskRefinementMatch() {
    var acceptedCount = 0
    for (width, height, noise) in [(120, 160, 2), (90, 90, 0), (64, 100, 12)] as [(Int, Int, UInt32)] {
        let (image, mask) = scene(width: width, height: height, noise: noise)
        for options in [SubjectMaskBoundaryRefinement.Options(), {
            var o = SubjectMaskBoundaryRefinement.Options(); o.pocketColorShare = 0; o.colorTolerance = 0.2; return o
        }()] {
            let a = SubjectMaskBoundaryRefinement.refine(mask, image: image, options: options, backend: .swift)
            let b = SubjectMaskBoundaryRefinement.refine(mask, image: image, options: options, backend: .rust)
            #expect(a.mask.values.map(\.bitPattern) == b.mask.values.map(\.bitPattern))
            #expect(a.accepted == b.accepted && a.removedFraction == b.removedFraction && a.tolerance == b.tolerance)
            #expect(a.edgeAlignmentBefore == b.edgeAlignmentBefore && a.edgeAlignmentAfter == b.edgeAlignmentAfter)
            if a.accepted { acceptedCount += 1 }
        }
    }
    #expect(acceptedCount > 0)
}
#endif
