#if CASTOR_RUST_CORE
import CoreGraphics
import Foundation
import Testing
@testable import ArilsRigPortable

/// The Swift and Rust hole fillers must write identical bytes, both for a
/// region solved at full size and for one large enough to be downscaled.
@Test(arguments: [(48, 40, CGRect(x: 6, y: 5, width: 30, height: 26)),
                  (420, 300, CGRect(x: 10.4, y: 8.7, width: 390.2, height: 280.9))])
func rustAndSwiftHoleFillersMatch(size: (Int, Int, CGRect)) {
    let (width, height, region) = size
    var base = Bitmap(width: width, height: height)
    for y in 0..<height {
        for x in 0..<width {
            let a = (x * 7 + y * 3) % 11 == 0 ? 0.4 : 1
            base.setRGBA(x: x, y: y, SIMD4(Float(x) / Float(width) * Float(a), Float(y) / Float(height) * Float(a),
                                          Float((x * y) % 97) / 97 * Float(a), Float(a)))
        }
    }
    let cx = Float(region.width) / 2, cy = Float(region.height) / 2
    let hole: (Int, Int) -> Bool = { x, y in
        let dx = (Float(x) - cx) / (cx * 0.55), dy = (Float(y) - cy) / (cy * 0.4)
        return dx * dx + dy * dy <= 1 || (x % 37 == 3 && y % 5 == 0)
    }
    var swift = base, rust = base
    HoleFiller.fillHole(in: &swift, region: region, backend: .swift, hole: hole)
    HoleFiller.fillHole(in: &rust, region: region, backend: .rust, hole: hole)
    #expect(swift.pixels != base.pixels)
    #expect(swift.pixels == rust.pixels)
}
#endif
