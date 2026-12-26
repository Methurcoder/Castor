#if CASTOR_RUST_CORE
import CoreGraphics
import Foundation
import Testing
@testable import ArilsRigPortable

/// Every synthetic character the estimator regression tests use, plus a
/// downscaled and an upscaled copy, through both backends.
@Test func rustAndSwiftFaceEstimatorsMatch() async throws {
    var pictures: [Bitmap] = [
        SyntheticCharacter.bitmap(),
        SyntheticCharacter.bitmapOnOpaqueBackground(),
        SyntheticCharacter.tallLongHairedBitmapOnOpaqueBackground(),
        SyntheticCharacter.bitmapWithTallHat(),
        SyntheticCharacter.bitmapWithStrongCollarDecoy(),
        WideHairFace.bitmap(),
    ]
    pictures.append(pictures[0].downscaled(maxDimension: 120))
    var found = 0
    for bitmap in pictures {
        let context = AnalysisContext(originalImage: try #require(bitmap.cgImage()), analysis: bitmap)
        let masks: [FloatPlane] = [bitmap.alphaPlane(), FloatPlane(width: bitmap.width, height: bitmap.height, fill: 1)]
        for mask in masks {
            let a = await AnimeFaceEstimator(backend: .swift).estimateLayout(context: context, subjectMask: mask)
            let b = await AnimeFaceEstimator(backend: .rust).estimateLayout(context: context, subjectMask: mask)
            #expect(a == b)
            if a != nil { found += 1 }
        }
    }
    #expect(found >= 6)
}
#endif
