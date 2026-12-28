import Foundation

/// Which implementation runs a shared kernel. `.automatic` uses the Rust core
/// (CastorCoreRS) only for modules enabled in `CoreModule.rustByDefault`,
/// unless a Debug or `CASTOR_RUST_COMPARE` build overrides the set with
/// `CASTOR_RUST_MODULES`; `.swift` and `.rust` force one implementation when
/// the shared core is linked.
public enum CoreBackend: Sendable, Equatable {
    case automatic, swift, rust

    /// Whether this backend choice selects Rust for `module`.
    ///
    /// `.swift` is always Swift and `.rust` is always Rust. `.automatic` is
    /// Rust when the module is listed in `CoreModule.rustByDefault`. Debug
    /// builds and Release builds made with `-DCASTOR_RUST_COMPARE` replace the
    /// default set with `CASTOR_RUST_MODULES=motion,gif` (an empty value means
    /// all off); normal Release never reads the environment. Calls into Rust
    /// are compiled only when the shared core is linked (`CASTOR_RUST_CORE`).
    public func runsRust(_ module: CoreModule) -> Bool {
        let selected: Bool
        switch self {
        case .swift:
            selected = false
        case .rust:
            selected = true
        case .automatic:
            if let overrides = CoreModule.debugOverrides {
                selected = overrides.contains(module)
            } else {
                selected = CoreModule.rustByDefault.contains(module)
            }
        }
        return selected
    }
}

/// One independent part of the shared core that can move to Rust at its own
/// pace. The module list is the switchboard for the migration: `.automatic`
/// stays on Swift until a module is verified and added to `rustByDefault`.
public enum CoreModule: String, CaseIterable, Sendable {
    case spring, sway, motion, lipSyncAnalyzer, lipSyncTimeline
    case deformation, raster, gif, archiveRead, savedPetRead
    case surfaceGrip, surfacePatch, surfaceMotion
    case subjectMask, maskRefinement, maskFusion, subjectCandidates, downscale
    case holeFiller, layers, mouthKeyforms, partPlan
    case silhouetteDepth, ribbonDepth, bindingDepth
    case integrity, poseSweep
    case faceEstimate, landmarkLayout, faceReview, pairColor
    case matteCleanup, mascotFace, followingHair
    case segmentation, faceDetect, partDecompose, partRepair, partDepth, partParallax
    case waveDecode, modelNames, feelingTokens, agentRouting, desktopPreferences
    case replyParse, sentenceStream, speechSegments, aiAlignment
    case packageCheck, zipExtract, installFlow, inAppRecords, installLayout, modelFiles
    case localChat, neuralSpeech, claudeBridge, codexServer

    /// フェーズ1: 比較テストに通ったモジュールだけを足していく。
    public static let rustByDefault: Set<CoreModule> = [.gif, .spring, .sway, .deformation, .raster, .motion, .surfaceGrip, .surfacePatch, .surfaceMotion, .archiveRead, .savedPetRead, .downscale, .subjectMask, .maskRefinement, .maskFusion, .subjectCandidates, .faceEstimate, .faceReview, .holeFiller, .silhouetteDepth, .ribbonDepth, .bindingDepth, .pairColor, .integrity, .landmarkLayout, .partPlan, .mouthKeyforms, .layers, .matteCleanup, .mascotFace, .followingHair, .poseSweep, .lipSyncAnalyzer, .lipSyncTimeline, .segmentation, .faceDetect, .partDecompose, .partRepair, .partDepth, .partParallax, .waveDecode, .modelNames, .feelingTokens, .agentRouting, .desktopPreferences, .replyParse, .sentenceStream, .speechSegments, .aiAlignment, .packageCheck, .zipExtract, .installFlow, .inAppRecords, .installLayout, .modelFiles, .localChat, .neuralSpeech, .claudeBridge, .codexServer]

    #if DEBUG || CASTOR_RUST_COMPARE
    /// Comparison switchboard for Debug and `-DCASTOR_RUST_COMPARE` Release
    /// builds: `CASTOR_RUST_MODULES=motion,gif` replaces the default set
    /// (`CASTOR_RUST_MODULES=` means all off). Normal Release and the app do
    /// not compile this or read the environment.
    static let debugOverrides: Set<CoreModule>? = {
        guard let raw = ProcessInfo.processInfo.environment["CASTOR_RUST_MODULES"] else { return nil }
        return modules(fromEnvironment: raw)
    }()

    /// Parses a comma-separated list, ignoring unknown names and whitespace.
    /// Returns nil when the variable is absent.
    static func modules(fromEnvironment value: String?) -> Set<CoreModule>? {
        guard let value else { return nil }
        return Set(value.split(separator: ",").compactMap {
            CoreModule(rawValue: $0.trimmingCharacters(in: .whitespacesAndNewlines))
        })
    }
    #else
    static let debugOverrides: Set<CoreModule>? = nil
    #endif
}
