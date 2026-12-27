#if CASTOR_RUST_CORE
import Foundation
import Testing
import ArilsCore
@testable import ArilsRigPortable

@Test func rustSilhouetteDepthCountsOnceAndOtherDepthCallersDoNotAddIt() throws {
    let mask = FloatPlane(width: 2, height: 2, values: [1, 1, 1, 1])
    #if DEBUG || CASTOR_RUST_COMPARE
    RustCoreActivity.beginThreadCapture()
    #endif
    let estimator = SilhouetteDepthEstimator(defaultThickness: 1, backend: .rust)
    let depth = estimator.estimate(frontMask: mask, sideThickness: nil)
    #expect(depth.values.count == 4)
    #if DEBUG || CASTOR_RUST_COMPARE
    let counts = RustCoreActivity.threadCounts(.silhouetteDepth)
    #expect(counts.rust == 1 && counts.fallback == 0, "\(counts)")
    RustCoreActivity.beginThreadCapture()
    #endif
    // A ribbon-depth strategy call must not be counted as silhouetteDepth.
    _ = RustDepth.estimate(strategy: 1, mask: mask, thickness: nil, defaultThickness: 1,
                           ribbon: 0, plan: nil, source: nil)
    #if DEBUG || CASTOR_RUST_COMPARE
    let after = RustCoreActivity.threadCounts(.silhouetteDepth)
    #expect(after.rust == 0 && after.fallback == 0, "\(after)")
    RustCoreActivity.endThreadCapture()
    #endif
}
#endif
