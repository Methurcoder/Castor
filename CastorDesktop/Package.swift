// swift-tools-version: 6.0
import Foundation
import PackageDescription

// The Rust core is optional at build time. Stage it with
// scripts/build-castor-core-rs.py and set CASTOR_RUST_CORE=1; otherwise the
// pure Swift GIF fallback is used and no Rust toolchain is required.
let rustCoreEnabled = Context.environment["CASTOR_RUST_CORE"] == "1"
let rustLibraryName: String = {
    #if os(Windows)
    "castor_gif.lib"
    #else
    "libcastor_gif.a"
    #endif
}()
let rustLibraryPath = URL(fileURLWithPath: #filePath)
    .deletingLastPathComponent()
    .appendingPathComponent("Sources/CCastorGIF/lib/\(rustLibraryName)")
    .path
let rustDependency: [Target.Dependency] = rustCoreEnabled ? ["CCastorGIF"] : []
let rustSwiftSettings: [SwiftSetting] = rustCoreEnabled ? [.define("CASTOR_RUST_CORE")] : []
// A Rust staticlib using std pulls in the Windows system libraries below.
let rustWindowsLibraries: [LinkerSetting] = [
    .linkedLibrary("ws2_32", .when(platforms: [.windows])),
    .linkedLibrary("userenv", .when(platforms: [.windows])),
    .linkedLibrary("bcrypt", .when(platforms: [.windows])),
    .linkedLibrary("ntdll", .when(platforms: [.windows])),
    .linkedLibrary("dbghelp", .when(platforms: [.windows])),
    .linkedLibrary("psapi", .when(platforms: [.windows])),
    .linkedLibrary("advapi32", .when(platforms: [.windows])),
    .linkedLibrary("ole32", .when(platforms: [.windows])),
    .linkedLibrary("oleaut32", .when(platforms: [.windows])),
    .linkedLibrary("uuid", .when(platforms: [.windows])),
    .linkedLibrary("shell32", .when(platforms: [.windows])),
]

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
    ],
    dependencies: [
        .package(path: "../Arils"),
        .package(path: "../CastorCore"),
    ],
    targets: [
        // stb_image (public domain / MIT), PNG decoding only.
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

        .testTarget(name: "PetRuntimeTests", dependencies: ["PetRuntime", .product(name: "ArilsPortable", package: "Arils")],
                    swiftSettings: rustSwiftSettings),
    ] + (rustCoreEnabled ? [
        .target(
            name: "CCastorGIF",
            path: "Sources/CCastorGIF",
            publicHeadersPath: "include",
            linkerSettings: [.unsafeFlags([rustLibraryPath])] + rustWindowsLibraries
        ),
    ] : []),
    swiftLanguageModes: [.v5]
)
