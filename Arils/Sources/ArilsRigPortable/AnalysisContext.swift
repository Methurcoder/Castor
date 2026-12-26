import Foundation
#if canImport(CoreGraphics)
import CoreGraphics
#endif

/// Shared decoded pixels and analysis scale. The CGImage bridge only exists on Mac.
public struct AnalysisContext: @unchecked Sendable {
    public let originalBitmap: Bitmap?
    public let analysis: Bitmap
    /// Legacy uniform scale (the X scale). Prefer `scaleXToOriginal` and
    /// `scaleYToOriginal`: the downscaled analysis bitmap rounds its width and
    /// height independently, so the two axes can differ slightly.
    public let scaleToOriginal: CGFloat
    public let scaleXToOriginal: CGFloat
    public let scaleYToOriginal: CGFloat
    public let imageWidth: Int
    public let imageHeight: Int
#if canImport(CoreGraphics)
    public let originalImage: CGImage
    public init(originalImage: CGImage, analysis: Bitmap, originalBitmap: Bitmap? = nil) {
        self.originalImage = originalImage; self.originalBitmap = originalBitmap; self.analysis = analysis
        imageWidth = originalImage.width; imageHeight = originalImage.height
        let x = analysis.width > 0 ? CGFloat(imageWidth) / CGFloat(analysis.width) : 1
        let y = analysis.height > 0 ? CGFloat(imageHeight) / CGFloat(analysis.height) : 1
        scaleXToOriginal = x; scaleYToOriginal = y; scaleToOriginal = x
    }
#endif
    public init?(bitmap: Bitmap, analysisMaxDimension: Int = 256) {
        guard bitmap.width > 0, bitmap.height > 0, analysisMaxDimension > 0 else { return nil }
        let analysis = bitmap.downscaled(maxDimension: analysisMaxDimension)
#if canImport(CoreGraphics)
        guard let image = bitmap.cgImage() else { return nil }
        self.init(originalImage: image, analysis: analysis, originalBitmap: bitmap)
#else
        self.originalBitmap = bitmap; self.analysis = analysis
        imageWidth = bitmap.width; imageHeight = bitmap.height
        let x = CGFloat(imageWidth) / CGFloat(max(1, analysis.width))
        let y = CGFloat(imageHeight) / CGFloat(max(1, analysis.height))
        scaleXToOriginal = x; scaleYToOriginal = y; scaleToOriginal = x
#endif
    }
    public var decodedOriginalBitmap: Bitmap? {
        if let originalBitmap { return originalBitmap }
#if canImport(CoreGraphics)
        return Bitmap(image: originalImage)
#else
        return nil
#endif
    }
}
