import Foundation

/// Which implementation runs a shared kernel. `.automatic` uses the Rust core
/// (CastorCoreRS) only for modules enabled in `CoreModule.rustByDefault`
/// (plus Debug-only `CASTOR_RUST_MODULES`); `.swift` and `.rust` force one
/// implementation when the shared core is linked.
public enum CoreBackend: Sendable, Equatable {
    case automatic, swift, rust

    /// Whether this backend choice selects Rust for `module`.
    ///
    /// `.swift` is always Swift and `.rust` is always Rust. `.automatic` is
    /// Rust only when the module is listed in `CoreModule.rustByDefault`;
    /// Debug builds also honour the environment variable
    /// `CASTOR_RUST_MODULES=motion,gif` for comparison, Release never reads
    /// the environment. Calls into Rust are compiled only when the shared
    /// core is linked (`CASTOR_RUST_CORE`), so without it `.automatic` and
    /// the `#if CASTOR_RUST_CORE` branches leave every module on Swift.
    public func runsRust(_ module: CoreModule) -> Bool {
        switch self {
        case .swift:
            return false
        case .rust:
            return true
        case .automatic:
            if CoreModule.rustByDefault.contains(module) { return true }
            #if DEBUG
            return CoreModule.debugOverrides.contains(module)
            #else
            return false
            #endif
        }
    }
}

/// One independent part of the shared core that can move to Rust at its own
/// pace. The module list is the switchboard for the migration: `.automatic`
/// stays on Swift until a module is verified and added to `rustByDefault`.
public enum CoreModule: String, CaseIterable, Sendable {
    case spring, sway, motion, lipSyncAnalyzer, lipSyncTimeline
    case deformation, raster, gif
    case subjectMask, maskRefinement, maskFusion, subjectCandidates, downscale
    case holeFiller, layers, mouthKeyforms, partPlan
    case silhouetteDepth, ribbonDepth, bindingDepth
    case integrity, poseSweep
    case faceEstimate, landmarkLayout, faceReview, pairColor

    /// フェーズ0では空。比較テストに通ったものだけを足していく。
    public static let rustByDefault: Set<CoreModule> = []

    #if DEBUG
    /// Debug-only switchboard: `CASTOR_RUST_MODULES=motion,gif` adds modules
    /// for automatic backends without changing the default. Release never
    /// reads the environment.
    static let debugOverrides: Set<CoreModule> = {
        modules(fromEnvironment: ProcessInfo.processInfo.environment["CASTOR_RUST_MODULES"])
    }()

    /// Parses a comma-separated list, ignoring unknown names and whitespace.
    static func modules(fromEnvironment value: String?) -> Set<CoreModule> {
        guard let value else { return [] }
        return Set(value.split(separator: ",").compactMap {
            CoreModule(rawValue: $0.trimmingCharacters(in: .whitespacesAndNewlines))
        })
    }
    #else
    static let debugOverrides: Set<CoreModule> = []
    #endif
}
