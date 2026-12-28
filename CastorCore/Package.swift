// swift-tools-version: 6.2
import Foundation
import PackageDescription

// The shared Rust core is optional at build time, using the same rule as
// Arils/Package.swift and CastorDesktop/Package.swift: a staged library is
// linked, CASTOR_RUST_CORE=1 requires it and CASTOR_RUST_CORE=0 keeps pure
// Swift. The C target and static library live in the Arils package.
let rustCoreEnabled: Bool = {
    switch Context.environment["CASTOR_RUST_CORE"] {
    case "1": return true
    case "0": return false
    default:
        #if os(Windows)
        let name = "castor_core.lib"
        #else
        let name = "libcastor_core.a"
        #endif
        let library = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .appendingPathComponent("../Arils/Sources/CCastorCore/lib/\(name)")
            .standardizedFileURL.path
        return FileManager.default.fileExists(atPath: library)
    }
}()
let rustDependency: [Target.Dependency] = rustCoreEnabled ? [.product(name: "CCastorCore", package: "Arils")] : []
let arilsDependency: [Target.Dependency] = [.product(name: "ArilsCore", package: "Arils")]
let rustSwiftSettings: [SwiftSetting] = rustCoreEnabled ? [.define("CASTOR_RUST_CORE")] : []

// Mirrors the app target's Swift settings (Swift 5 mode, MainActor default isolation, and the
// Approachable Concurrency feature set) so code behaves the same after moving out of the app.
let coreSwiftSettings: [SwiftSetting] = [
    .swiftLanguageMode(.v5),
    .defaultIsolation(MainActor.self),
    .enableUpcomingFeature("DisableOutwardActorInference"),
    .enableUpcomingFeature("GlobalActorIsolatedTypesUsability"),
    .enableUpcomingFeature("InferIsolatedConformances"),
    .enableUpcomingFeature("InferSendableFromCaptures"),
    .enableUpcomingFeature("NonisolatedNonsendingByDefault"),
    .enableUpcomingFeature("MemberImportVisibility"),
]

let package = Package(
    name: "CastorCore",
    platforms: [
        .macOS(.v14)
    ],
    products: [
        .library(name: "CastorCore", targets: ["CastorCore"]),
    ],
    dependencies: [
        .package(path: "../Arils"),
    ],
    targets: [
        // Platform-independent Castor logic: semantic state (Hesitate Core), the motion
        // bridge (Cherry Connection), local LLM clients, agent routing, and pure speech/voice
        // helpers. Foundation and Observation only, so it builds on macOS, Windows, and Linux.
        .target(
            name: "CastorCore",
            dependencies: arilsDependency + rustDependency,
            swiftSettings: coreSwiftSettings + rustSwiftSettings
        ),
        .testTarget(
            name: "CastorCoreTests",
            dependencies: ["CastorCore"] + arilsDependency + rustDependency,
            swiftSettings: coreSwiftSettings + rustSwiftSettings
        ),
    ]
)
