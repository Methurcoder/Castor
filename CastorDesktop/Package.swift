// swift-tools-version: 6.0
import Foundation
import PackageDescription

// The Rust core is optional at build time. Stage it with
// scripts/build-castor-core-rs.py; the rule matches Arils/Package.swift: a
// staged library is linked, CASTOR_RUST_CORE=1 requires it and
// CASTOR_RUST_CORE=0 keeps the pure Swift code. The C target and the static
// library live in the Arils package (CCastorCore).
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
let rustSwiftSettings: [SwiftSetting] = rustCoreEnabled ? [.define("CASTOR_RUST_CORE")] : []

// Shared image/layer/Quality rigging, playback and services with native shells.
// Full feature and real-device parity remain in progress.
let package = Package(
    name: "CastorDesktop",
    platforms: [.macOS(.v14)],
    products: [
        .library(name: "CastorDesktopRuntime", targets: ["PetRuntime"]),
        .executable(name: "CastorPet", targets: ["CastorPet"]),
        .executable(name: "CastorSetup", targets: ["CastorSetup"]),
        .executable(name: "CastorNeuralTTS", targets: ["CastorNeuralTTS"]),
        .executable(name: "pet-snapshot", targets: ["PetSnapshot"]),
        .executable(name: "pet-rig", targets: ["PetRig"]),
    ] + (rustCoreEnabled ? [
        // Developer-only randomized Swift-vs-Rust comparison tools.
        .executable(name: "random-compare", targets: ["RandomCompare"]),
        .executable(name: "rig-compare", targets: ["RigCompare"]),
        .executable(name: "infer-compare", targets: ["InferCompare"]),
        .executable(name: "talk-compare", targets: ["TalkCompare"]),
    ] : []),
    dependencies: [
        .package(path: "../Arils"),
        .package(path: "../CastorCore"),
    ],
    targets: [
        // stb_image (public domain / MIT), PNG/JPEG/BMP/GIF decoding.
        .target(name: "CStbImage"),
        .target(name: "CPlatformImage", linkerSettings: [
            .linkedLibrary("Ole32",.when(platforms:[.windows])),
            .linkedLibrary("WindowsCodecs",.when(platforms:[.windows])),
            .linkedLibrary("Uuid",.when(platforms:[.windows])),
            .linkedFramework("CoreGraphics",.when(platforms:[.macOS])),
            .linkedFramework("ImageIO",.when(platforms:[.macOS]))]),
        .target(name: "CDesktopUI", exclude: ["vendor/LICENSE-webview2"]),
        .target(name: "CInstallLock"),
        // ONNX Runtime C API bridge (headers MIT, vendored); the runtime
        // library itself is loaded at run time, never linked.
        .target(name: "COnnxRuntime", exclude: ["vendor/LICENSE-onnxruntime"],
                linkerSettings: [.linkedLibrary("dl", .when(platforms: [.linux]))]),

        // Platform-independent: archive loading, motion, deformation and a
        // CPU rasterizer into a premultiplied BGRA canvas.
        .target(
            name: "PetRuntime",
            dependencies: ["CStbImage", "CPlatformImage", "CInstallLock", "COnnxRuntime", .product(name: "ArilsPortable", package: "Arils"), .product(name: "CastorCore", package: "CastorCore")] + rustDependency,
            swiftSettings: [.unsafeFlags(["-Ounchecked"], .when(configuration: .debug))] + rustSwiftSettings
        ),

        // The Windows shell: a layered, always-on-top window. Compiles to a
        // stub elsewhere.
        .executableTarget(
            name: "CastorPet",
            dependencies: ["PetRuntime", "CDesktopUI"],
            resources: [.copy("UI")],
            linkerSettings: [
                .linkedLibrary("User32", .when(platforms: [.windows])),
                .linkedLibrary("Gdi32", .when(platforms: [.windows])),
                .linkedLibrary("Comdlg32", .when(platforms: [.windows])),
                .linkedLibrary("Shell32", .when(platforms: [.windows])),
                .linkedLibrary("Ole32", .when(platforms: [.windows])),
                .linkedLibrary("Winmm", .when(platforms: [.windows])),
                .linkedLibrary("Dwmapi", .when(platforms: [.windows])),
                .linkedLibrary("Advapi32", .when(platforms: [.windows])),
            ]
        ),

        .executableTarget(name: "CastorSetup", dependencies: ["PetRuntime", "CDesktopUI"], exclude: ["SetupUI"],
            linkerSettings: [.linkedLibrary("User32", .when(platforms: [.windows])),
                .linkedLibrary("Gdi32", .when(platforms: [.windows])),
                .linkedLibrary("Comdlg32", .when(platforms: [.windows])),
                .linkedLibrary("Shell32", .when(platforms: [.windows])),
                .linkedLibrary("Ole32", .when(platforms: [.windows])),
                .linkedLibrary("Dwmapi", .when(platforms: [.windows])),
                .linkedLibrary("Advapi32", .when(platforms: [.windows]))]),

        .executableTarget(name: "CastorNeuralTTS", dependencies: [.product(name: "CastorCore", package: "CastorCore")]),

        // Renders a few frames of a pet to PPM images, for checking the
        // runtime on any platform without a window.
        .executableTarget(name: "PetSnapshot", dependencies: ["PetRuntime"]),
        .executableTarget(name: "PetRig", dependencies: ["PetRuntime"]),
    ] + (rustCoreEnabled ? [
        // Developer-only randomized Swift-vs-Rust comparison tools; never shipped.
        .executableTarget(name: "RandomCompare", dependencies: ["PetRuntime"]),
        .executableTarget(name: "RigCompare", dependencies: ["PetRuntime", .product(name: "ArilsPortable", package: "Arils")]),
        .executableTarget(name: "InferCompare", dependencies: ["PetRuntime", .product(name: "ArilsPortable", package: "Arils")]),
        .executableTarget(name: "TalkCompare", dependencies: ["PetRuntime", .product(name: "ArilsPortable", package: "Arils"), .product(name: "CastorCore", package: "CastorCore")]),
    ] : []) + [
        .testTarget(name: "PetRuntimeTests", dependencies: ["PetRuntime", .product(name: "ArilsPortable", package: "Arils")],
                    exclude: ["Fixtures"], swiftSettings: rustSwiftSettings),
    ],
    swiftLanguageModes: [.v5]
)
