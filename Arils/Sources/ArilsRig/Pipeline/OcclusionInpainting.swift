import ArilsRigPortable
import CoreGraphics

/// The smallest replaceable boundary for ML-assisted backing repair.
///
/// `maskImage` is an opaque black/white image at the same size as
/// `sourceImage`; white pixels are the only pixels the provider may replace.
/// Arils treats the result as color guidance and restores alpha from the
/// original subject mask, so an RGB-only inpainting backend is sufficient.
public struct OcclusionInpaintingRequest: @unchecked Sendable {
    public let sourceImage: CGImage
    public let maskImage: CGImage
    /// The character's cut-out at the source size (1 = character), when the
    /// pipeline has one. Providers that look at the whole character (the part
    /// decomposer) use it to leave a background out; image inpainters ignore it.
    public let subjectMask: FloatPlane?

    public init(sourceImage: CGImage, maskImage: CGImage, subjectMask: FloatPlane? = nil) {
        self.sourceImage = sourceImage
        self.maskImage = maskImage
        self.subjectMask = subjectMask
    }
}

/// Optional one-shot image inpainting used while an avatar archive is built.
/// Rendering never calls this protocol and therefore never depends on an ML
/// service being online.
public protocol OcclusionInpaintingProviding: Sendable {
    func inpaint(_ request: OcclusionInpaintingRequest) async throws -> CGImage
}

/// Optional step after a single-picture character's layers are cut, before
/// the archive is made: it may change the layers and the rig (the 3D
/// component puts the hair on layers of its own and adds a depth warp).
/// Quality (two-view) builds never call it. Failure is non-fatal: the
/// pipeline keeps the build it had.
public protocol RigLayerRefining: Sendable {
    func refine(_ build: RigLayerBuild, source: Bitmap, subjectMask: FloatPlane) async throws -> RigLayerBuild
}
