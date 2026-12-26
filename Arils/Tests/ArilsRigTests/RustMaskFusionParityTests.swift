#if CASTOR_RUST_CORE
import Foundation
import Testing
@testable import ArilsRigPortable

private func blobs(width: Int, height: Int, seed: Int) -> FloatPlane {
    var plane = FloatPlane(width: width, height: height)
    for y in 0..<height {
        for x in 0..<width {
            let a = hypot(Float(x - width / 3), Float(y - height / 2)) / Float(width) * 4
            let b = hypot(Float(x - width * 3 / 4), Float(y - height / 4 - seed)) / Float(width) * 7
            let stripe: Float = (x + seed) % 23 < 2 && y > height * 2 / 3 ? 0.9 : 0
            plane[x, y] = max(0, min(1, max(1.2 - a, 1 - b, stripe) + Float((x * 7 + y * 3 + seed) % 5) * 0.02))
        }
    }
    return plane
}

@Test func rustAndSwiftMaskFusionAndCandidatesMatch() throws {
    var fused = 0
    for (width, height, seed) in [(80, 120, 0), (64, 64, 5), (100, 70, 11)] {
        let vision = blobs(width: width, height: height, seed: seed)
        let model = blobs(width: width, height: height, seed: seed + 3)
        for options in [SubjectMaskFusion.Options(), { var o = SubjectMaskFusion.Options(); o.marginFraction = 0.08; o.maximumAdditionHalfThickness = 0.002; return o }()] {
            let a = SubjectMaskFusion.fuse(vision: vision, model: model, options: options, backend: .swift)
            let b = SubjectMaskFusion.fuse(vision: vision, model: model, options: options, backend: .rust)
            #expect(a?.mask.values.map(\.bitPattern) == b?.mask.values.map(\.bitPattern))
            #expect(a?.agreement == b?.agreement)
            if a != nil { fused += 1 }
            let c = SubjectMaskFusion.modelOnly(model, options: options, backend: .swift)
            let d = SubjectMaskFusion.modelOnly(model, options: options, backend: .rust)
            #expect(c?.values.map(\.bitPattern) == d?.values.map(\.bitPattern))
        }
        let swiftCandidates = SubjectCandidates.candidates(in: vision, backend: .swift)
        let rustCandidates = SubjectCandidates.candidates(in: vision, backend: .rust)
        #expect(swiftCandidates == rustCandidates)
        #expect(swiftCandidates.count >= 2)
        for id in -1...(swiftCandidates.count + 1) {
            let a = SubjectCandidates.mask(in: vision, selecting: id, backend: .swift)
            let b = SubjectCandidates.mask(in: vision, selecting: id, backend: .rust)
            #expect(a?.values == b?.values)
            if let a {
                let large = model.resized(width: width * 3, height: height * 2)
                #expect(SubjectCandidates.extractionMask(large, supportedBy: a, backend: .swift).values
                        == SubjectCandidates.extractionMask(large, supportedBy: a, backend: .rust).values)
            }
        }
    }
    #expect(fused > 0)
}
#endif
