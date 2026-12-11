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

/// Hidden-region repair from the parts: the area a turning head reveals takes
/// the colour of the parts behind the head (back hair, neck, clothes). Runs on
/// this Mac only; on any failure Arils keeps its standard repair.
nonisolated final class PartRepairInpainter: OcclusionInpaintingProviding, HiddenRepairReporting, @unchecked Sendable {
    private let reportLock = NSLock()
    private var mutableReport = LaMaInpaintingReport()

    var report: LaMaInpaintingReport { reportLock.withLock { mutableReport } }

    func inpaint(_ request: OcclusionInpaintingRequest) async throws -> CGImage {
        reportLock.withLock { mutableReport.attempts += 1 }
        do {
            let image = try await Task.detached(priority: .userInitiated) {
                let decomposer = try PartRepairModel.decomposer()
                guard let source = Bitmap(image: request.sourceImage),
                      let mask = Bitmap(image: request.maskImage) else { throw PartRepairError.unreadableImage }
                let (repaired, parts) = try decomposer.repairBacking(source: source, repairMask: mask,
                                                                     subjectMask: request.subjectMask,
                                                                     isCancelled: { Task.isCancelled })
                let seconds = (parts.timings["total_ms"] ?? 0) / 1000
                logger.info("Parts for the hidden-region repair in \(seconds, format: .fixed(precision: 2))s")
                guard let image = repaired.cgImage() else { throw PartRepairError.unreadableImage }
                return image
            }.value
            reportLock.withLock { mutableReport.successes += 1 }
            return image
        } catch {
            reportLock.withLock {
                mutableReport.failures += 1
                mutableReport.lastFailure = error.localizedDescription
            }
            logger.notice("Part repair failed: \(error.localizedDescription, privacy: .public)")
            throw error
        }
    }
}
