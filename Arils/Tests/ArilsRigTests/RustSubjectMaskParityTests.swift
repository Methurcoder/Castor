#if CASTOR_RUST_CORE
import CoreGraphics
import Foundation
import Testing
@testable import ArilsRigPortable

/// A character-like picture on a flat, slightly noisy background, with a
/// soft-edged body, a darker head and a hole that reaches the border colour.
private func picture(width: Int, height: Int, background: SIMD3<Float>) -> Bitmap {
    var bitmap = Bitmap(width: width, height: height)
    var g: UInt32 = 0xC0FFEE
    for y in 0..<height {
        for x in 0..<width {
            g ^= g << 13; g ^= g >> 17; g ^= g << 5
            let noise = Float(g % 7) / 255
            let dx = Float(x) / Float(width) - 0.5, dy = Float(y) / Float(height) - 0.55
            let body = dx * dx / 0.06 + dy * dy / 0.12
            let head = dx * dx + (dy + 0.25) * (dy + 0.25)
            var color = background + SIMD3(repeating: noise)
            if body < 1 { color = SIMD3(0.85, 0.45 + 0.2 * Float(y) / Float(height), 0.5) }
            if head < 0.02 { color = SIMD3(0.95, 0.8, 0.7) }
            if abs(dx) < 0.03, abs(dy) < 0.05 { color = background }
            let edge = body > 0.92 && body < 1.08
            let alpha: Float = edge ? 0.6 : 1
            bitmap.setRGBA(x: x, y: y, SIMD4(color.x * alpha, color.y * alpha, color.z * alpha, alpha))
        }
    }
    return bitmap
}

@Test func rustAndSwiftBorderMasksAndUpsamplingMatch() throws {
    for (width, height, background) in [(96, 128, SIMD3<Float>(0.97, 0.97, 0.95)), (64, 64, SIMD3<Float>(0.2, 0.6, 0.9))] {
        let full = picture(width: width * 3 + 1, height: height * 3 - 2, background: background)
        let low = full.downscaled(maxDimension: max(width, height))
        let context = AnalysisContext(originalImage: try #require(full.cgImage()), analysis: low, originalBitmap: full)
        let swift = BorderBackgroundSubjectMaskProvider(backend: .swift)
        let rust = BorderBackgroundSubjectMaskProvider(backend: .rust)
        let a = try #require(swift.analysisMask(for: context))
        let b = try #require(rust.analysisMask(for: context))
        #expect(a.values == b.values)
        let upA = SubjectMaskResampling.guidedUpsampled(a, lowResolutionGuide: low, fullResolutionGuide: full, backend: .swift)
        let upB = SubjectMaskResampling.guidedUpsampled(a, lowResolutionGuide: low, fullResolutionGuide: full, backend: .rust)
        #expect(upA.values.map(\.bitPattern) == upB.values.map(\.bitPattern))
        #expect(upA.values.contains { $0 > 0.01 && $0 < 0.99 })
    }
    // A busy border has no background mask on either side.
    var busy = Bitmap(width: 32, height: 32)
    for i in stride(from: 0, to: busy.pixels.count, by: 4) { busy.pixels[i] = UInt8(i % 251); busy.pixels[i + 3] = 255 }
    let context = AnalysisContext(originalImage: try #require(busy.cgImage()), analysis: busy, originalBitmap: busy)
    #expect(BorderBackgroundSubjectMaskProvider(backend: .rust).analysisMask(for: context) == nil)
    #expect(BorderBackgroundSubjectMaskProvider(backend: .swift).analysisMask(for: context) == nil)
}
#endif
