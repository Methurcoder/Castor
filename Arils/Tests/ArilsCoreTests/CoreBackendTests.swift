import Testing
@testable import ArilsCore

/// The automatic backend runs Rust only for the modules approved in
/// `CoreModule.rustByDefault`; explicit backends and the Debug/COMPARE module
/// list override it as documented.
@Test func linkedCoreUsesApprovedDefaultModules() {
    #expect(CoreModule.rustByDefault == [.gif, .spring, .sway, .deformation, .raster, .motion, .surfaceGrip, .surfacePatch, .surfaceMotion, .archiveRead, .savedPetRead, .downscale, .subjectMask, .maskRefinement, .maskFusion, .subjectCandidates, .faceEstimate, .faceReview, .holeFiller, .silhouetteDepth, .ribbonDepth, .bindingDepth, .pairColor, .integrity, .landmarkLayout, .partPlan, .mouthKeyforms, .layers, .matteCleanup, .mascotFace, .followingHair, .poseSweep, .lipSyncAnalyzer, .lipSyncTimeline, .segmentation, .faceDetect, .partDecompose, .partRepair, .partDepth, .partParallax, .waveDecode, .modelNames, .feelingTokens, .agentRouting, .desktopPreferences, .replyParse, .sentenceStream, .speechSegments, .aiAlignment, .packageCheck, .zipExtract, .installFlow, .inAppRecords, .installLayout, .modelFiles, .localChat, .neuralSpeech, .claudeBridge, .codexServer])
    for module in CoreModule.allCases {
        #expect(!CoreBackend.swift.runsRust(module), "\(module)")
        let automatic = CoreModule.debugOverrides?.contains(module) ?? CoreModule.rustByDefault.contains(module)
        #expect(CoreBackend.automatic.runsRust(module) == automatic, "\(module)")
        #expect(CoreBackend.rust.runsRust(module), "\(module)")
    }
    // Without a local override, automatic follows the approved default list.
    if CoreModule.debugOverrides == nil {
        for module in CoreModule.allCases {
            #expect(CoreBackend.automatic.runsRust(module) == CoreModule.rustByDefault.contains(module), "\(module)")
        }
    }
}

@Test func phase5ModulesAreEnabledOneByOne() {
    let phase5: [CoreModule] = [
        .waveDecode, .modelNames, .feelingTokens, .agentRouting, .desktopPreferences,
        .replyParse, .sentenceStream, .speechSegments, .aiAlignment,
        .packageCheck, .zipExtract, .installFlow, .inAppRecords, .installLayout, .modelFiles,
        .localChat, .neuralSpeech, .claudeBridge, .codexServer,
    ]
    let enabled: Set<CoreModule> = [.waveDecode, .modelNames, .feelingTokens, .agentRouting, .desktopPreferences, .replyParse, .sentenceStream, .speechSegments, .aiAlignment, .packageCheck, .zipExtract, .installFlow, .inAppRecords, .installLayout, .modelFiles, .localChat, .neuralSpeech, .claudeBridge, .codexServer]
    #expect(phase5.count == 19)
    for module in phase5 {
        #expect(CoreModule.rustByDefault.contains(module) == enabled.contains(module), "\(module)")
        #expect(CoreBackend.automatic.runsRust(module) == (CoreModule.debugOverrides?.contains(module) ?? enabled.contains(module)), "\(module)")
        #expect(CoreBackend.rust.runsRust(module), "\(module)")
        #expect(!CoreBackend.swift.runsRust(module), "\(module)")
    }
}

@Test func explicitBackendsSelectOneImplementation() {
    for module in CoreModule.allCases {
        #expect(!CoreBackend.swift.runsRust(module))
        #expect(CoreBackend.rust.runsRust(module))
    }
}

#if CASTOR_RUST_CORE
/// The static library is not tracked by Git; a stale archive must fail this
/// check instead of silently running an older ABI with newer headers.
@Test func linkedRustLibraryMatchesHeaderABI() {
    #expect(CoreABIVersion.matches)
    #expect(CoreABIVersion.linked == CoreABIVersion.header)
    #expect(CoreABIVersion.header >= 1)
}
#endif

#if DEBUG || CASTOR_RUST_COMPARE
@Test func compareModuleListParsesCommaSeparatedNames() {
    #expect(CoreModule.modules(fromEnvironment: nil) == nil)
    #expect(CoreModule.modules(fromEnvironment: "") == [])
    #expect(CoreModule.modules(fromEnvironment: "motion, gif,unknown, spring,") == [.motion, .gif, .spring])
    #expect(CoreModule.modules(fromEnvironment: " raster ") == [.raster])
}

#endif
