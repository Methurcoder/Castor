import Testing
@testable import ArilsCore

/// Phase 0: linking the shared Rust core must not switch any module by itself.
/// The switchboard only moves a module when `rustByDefault` (or an explicit
/// backend / Debug-only module list) selects it.
@Test func linkedCoreAloneRunsNoRust() {
    #expect(CoreModule.rustByDefault.isEmpty)
    for module in CoreModule.allCases {
        #expect(!CoreBackend.swift.runsRust(module), "\(module)")
        let automatic = CoreModule.rustByDefault.contains(module) || CoreModule.debugOverrides.contains(module)
        #expect(CoreBackend.automatic.runsRust(module) == automatic, "\(module)")
        #expect(CoreBackend.rust.runsRust(module), "\(module)")
    }
    // In the normal state (no local override) every automatic module is Swift.
    if CoreModule.debugOverrides.isEmpty {
        for module in CoreModule.allCases {
            #expect(!CoreBackend.automatic.runsRust(module), "\(module)")
        }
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

#if DEBUG
@Test func debugModuleListParsesCommaSeparatedNames() {
    #expect(CoreModule.modules(fromEnvironment: nil).isEmpty)
    #expect(CoreModule.modules(fromEnvironment: "").isEmpty)
    #expect(CoreModule.modules(fromEnvironment: "motion, gif,unknown, spring,") == [.motion, .gif, .spring])
    #expect(CoreModule.modules(fromEnvironment: " raster ") == [.raster])
}
#endif
