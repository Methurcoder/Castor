import Arils
import CoreGraphics
import Foundation
import os

nonisolated private let logger = Logger(subsystem: "dev.pomegranate.prototype", category: "PartRepair")

/// Anything that reports how an optional hidden-region repair went, so the
/// build can say whether it was used or fell back to the standard repair.
protocol HiddenRepairReporting: AnyObject {
    var report: LaMaInpaintingReport { get }
}

extension LaMaInpaintingClient: HiddenRepairReporting {}

/// The 3D component's part decomposer (See-through's distilled iGPU engine),
/// run inside Castor with Core ML. Found where Castor Setup installs the
/// optional 3D component, or in `CASTOR_SEETHROUGH_PARTS` for development.
/// Loaded once, the first time a build uses it.
nonisolated enum PartRepairModel {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var cached: (directory: URL, decomposer: PartDecomposer)?
    nonisolated(unsafe) private static var cachedDepth: (directory: URL?, estimator: any PartDepthEstimating)?

    /// The installed files, or nil when the 3D component is not installed.
    static func installedFiles() -> PartModelFiles? {
        PartModelFiles.locate()
    }

    static var isInstalled: Bool { installedFiles() != nil }

    static func decomposer() throws -> PartDecomposer {
        guard let files = installedFiles() else { throw PartRepairError.notInstalled }
        lock.lock()
        defer { lock.unlock() }
        if let cached, cached.directory == files.directory { return cached.decomposer }
        let started = Date()
        let decomposer = try PartDecomposer.coreML(files: files)
        logger.info("Part decomposer ready in \(Date().timeIntervalSince(started), format: .fixed(precision: 2))s")
        cached = (files.directory, decomposer)
        return decomposer
    }

    /// How far back each part sits: the optional depth component when it is
    /// installed and fits, the fixed depths otherwise. Loaded once.
    static func depthEstimator(parts: PartModelDescription) -> any PartDepthEstimating {
        let directory = PartDepthFiles.locate(runtime: .coreML)?.directory
        lock.lock()
        defer { lock.unlock() }
        if let cachedDepth, cachedDepth.directory == directory { return cachedDepth.estimator }
        let estimator = PartDepth.installedOrFixed(parts: parts)
        logger.info("Part depth: \(String(describing: estimator.source), privacy: .public)")
        cachedDepth = (directory, estimator)
        return estimator
    }
}

nonisolated enum PartRepairError: LocalizedError {
    case notInstalled
    case unreadableImage

    var errorDescription: String? {
        switch self {
        case .notInstalled: "The 3D component is not installed."
        case .unreadableImage: "The picture could not be read for the part decomposer."
        }
    }
}

/// Thread-safe cancellation flag shared with the detached inference task so
/// cancelling the calling build stops its part decomposition/parallax work.
nonisolated private final class PartRepairCancellationFlag: @unchecked Sendable {
    private let lock = NSLock()
    private var cancelled = false

    var isCancelled: Bool {
        lock.withLock { cancelled }
    }

    func cancel() {
        lock.withLock { cancelled = true }
    }
}

/// The 3D component's parts in a character build. First the hidden-region
/// repair: the area a turning head reveals takes the colour of the parts
/// behind the head (back hair, neck, clothes). Then the 2.5D head turn
/// (`PartParallax`): front and back hair on layers of their own, and every
/// layer moved by its depth as the head turns. Runs on this Mac only; on any
/// failure Arils keeps its standard repair and layers.
nonisolated final class PartRepairInpainter: OcclusionInpaintingProviding, RigLayerRefining, HiddenRepairReporting,
    @unchecked Sendable {
    private let reportLock = NSLock()
    private var mutableReport = LaMaInpaintingReport()
    /// The parts of the picture the repair split, reused by `refine`.
    private var repairedParts: PartLayers?
    private var mutableParallax: PartParallax.Summary?

    var report: LaMaInpaintingReport { reportLock.withLock { mutableReport } }
    /// What the 2.5D step added, or nil when it did not run or failed.
    var parallax: PartParallax.Summary? { reportLock.withLock { mutableParallax } }

    func inpaint(_ request: OcclusionInpaintingRequest) async throws -> CGImage {
        try Task.checkCancellation()
        reportLock.withLock { mutableReport.attempts += 1 }
        let cancellation = PartRepairCancellationFlag()
        do {
            let (image, parts) = try await withTaskCancellationHandler {
                try await Task.detached(priority: .userInitiated) {
                    let decomposer = try PartRepairModel.decomposer()
                    guard let source = Bitmap(image: request.sourceImage),
                          let mask = Bitmap(image: request.maskImage) else { throw PartRepairError.unreadableImage }
                    let depth = PartRepairModel.depthEstimator(parts: decomposer.description)
                    let (repaired, parts) = try decomposer.repairBacking(
                        source: source, repairMask: mask,
                        subjectMask: request.subjectMask,
                        keepsDepthInput: depth.source == .model,
                        isCancelled: { cancellation.isCancelled || Task.isCancelled }
                    )
                    try Task.checkCancellation()
                    guard !cancellation.isCancelled else { throw CancellationError() }
                    let seconds = (parts.timings["total_ms"] ?? 0) / 1000
                    logger.info("Parts for the hidden-region repair in \(seconds, format: .fixed(precision: 2))s")
                    guard let image = repaired.cgImage() else { throw PartRepairError.unreadableImage }
                    return (image, parts)
                }.value
            } onCancel: {
                cancellation.cancel()
            }
            try Task.checkCancellation()
            guard !cancellation.isCancelled else { throw CancellationError() }
            reportLock.withLock {
                repairedParts = parts
                mutableReport.successes += 1
            }
            return image
        } catch {
            if error is CancellationError || cancellation.isCancelled || Task.isCancelled {
                throw CancellationError()
            }
            reportLock.withLock {
                mutableReport.failures += 1
                mutableReport.lastFailure = error.localizedDescription
            }
            logger.notice("Part repair failed: \(error.localizedDescription, privacy: .public)")
            throw error
        }
    }

    func refine(_ build: RigLayerBuild, source: Bitmap, subjectMask: FloatPlane) async throws -> RigLayerBuild {
        try Task.checkCancellation()
        let parts = reportLock.withLock { () -> PartLayers? in
            defer { repairedParts = nil }
            return repairedParts
        }
        let cancellation = PartRepairCancellationFlag()
        do {
            let result = try await withTaskCancellationHandler {
                try await Task.detached(priority: .userInitiated) {
                    let decomposer = try PartRepairModel.decomposer()
                    let started = Date()
                    // Parts from the repair are reused only when they are of this very picture.
                    let reusable = parts.flatMap {
                        $0.mapping.sourceWidth == source.width && $0.mapping.sourceHeight == source.height ? $0 : nil
                    }
                    guard let result = try decomposer.parallax(
                        build, source: source,
                        // A baked matte already carries the extraction mask in
                        // its alpha; don't multiply the raw mask a second time.
                        subjectMask: build.cleanedSource == nil ? subjectMask : nil,
                        parts: reusable,
                        depth: PartRepairModel.depthEstimator(parts: decomposer.description),
                        isCancelled: { cancellation.isCancelled || Task.isCancelled })
                    else { throw PartRepairError.unreadableImage }
                    try Task.checkCancellation()
                    guard !cancellation.isCancelled else { throw CancellationError() }
                    logger.info("""
                        Part layers \(result.summary.addedParts.joined(separator: ","), privacy: .public), depth \
                        \(String(describing: result.depthSource), privacy: .public), \
                        \(Date().timeIntervalSince(started), format: .fixed(precision: 2))s
                        """)
                    return result
                }.value
            } onCancel: {
                cancellation.cancel()
            }
            try Task.checkCancellation()
            guard !cancellation.isCancelled else { throw CancellationError() }
            reportLock.withLock { mutableParallax = result.summary }
            return result.build
        } catch {
            if error is CancellationError || cancellation.isCancelled || Task.isCancelled {
                throw CancellationError()
            }
            logger.notice("Part layers failed: \(error.localizedDescription, privacy: .public)")
            throw error
        }
    }
}
