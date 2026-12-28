import ArilsCore
import Foundation
#if canImport(Darwin)
import Darwin
#endif

/// The part decomposer's files: `parts.json` and the three networks
/// (`.mlmodelc` on the Mac, `.onnx` on Windows). They come with the optional
/// 3D component of Castor Setup (`CastorSeeThrough-<version>`), or a
/// developer points `CASTOR_SEETHROUGH_PARTS` at an export folder.
public struct PartModelFiles: Sendable {
    public static let environmentKey = "CASTOR_SEETHROUGH_PARTS"
    /// `DesktopHelperComponent.seeThrough.rawValue`: the component's folder under CastorHelpers.
    public static let componentFolder = "SeeThrough"
    /// Version folders of the component start with this (`DesktopHelperComponent.stem` + "-").
    public static let packagePrefix = "CastorSeeThrough-"
    /// Folder name under `Castor/Models` for a copy placed by hand.
    public static let modelsFolder = "CastorSeeThrough"
    public static let descriptionFile = "parts.json"

    public let directory: URL
    public let description: PartModelDescription

    public init(directory: URL, backend: CoreBackend = .automatic) throws {
        #if CASTOR_RUST_CORE
        if backend.runsRust(.modelFiles) {
            if rustPhase5ShouldFail(.modelFiles) {
                RustCoreActivity.recordFallback(.modelFiles)
            } else {
                switch Phase5ModelFilesRust.validate(kind: 0, directory: directory.path) {
                case .valid:
                    let description = try Self.loadDescriptionSwift(directory)
                    self.directory = directory
                    self.description = description
                    RustCoreActivity.recordRust(.modelFiles)
                    return
                case .invalid(let reason):
                    throw PartModelDescription.DescriptionError.unsupported(reason)
                case .delegate:
                    break
                case .kernelFailure:
                    RustCoreActivity.recordFallback(.modelFiles)
                }
            }
        }
        #endif
        self.directory = directory
        self.description = try Self.loadDescriptionSwift(directory)
    }

    static func loadDescriptionSwift(_ directory: URL) throws -> PartModelDescription {
        let file = directory.appendingPathComponent(Self.descriptionFile)
        let size = (try? FileManager.default.attributesOfItem(atPath: file.path)[.size] as? NSNumber)?.intValue ?? 0
        guard size > 0, size <= 1_048_576 else {
            throw PartModelDescription.DescriptionError.unsupported("missing or oversized")
        }
        let description = try JSONDecoder().decode(PartModelDescription.self, from: Data(contentsOf: file))
        try description.validate()
        return description
    }

    public func url(_ name: String) -> URL { directory.appendingPathComponent(name) }

    /// The Core ML models are all present (the Mac).
    public var hasCoreMLModels: Bool {
        [description.body.model, description.head.model, description.refiner.model].allSatisfy {
            FileManager.default.fileExists(atPath: url($0).path)
        }
    }

    /// The ONNX models are all present (Windows).
    public var onnxModels: (body: URL, head: URL, refiner: URL)? {
        guard let body = description.body.onnx, let head = description.head.onnx,
              let refiner = description.refiner.onnx else { return nil }
        let urls = (url(body), url(head), url(refiner))
        for file in [urls.0, urls.1, urls.2] where !FileManager.default.fileExists(atPath: file.path) { return nil }
        return urls
    }

    static let location = OptionalComponentLocation(environmentKey: environmentKey, componentFolder: componentFolder,
                                                    packagePrefix: packagePrefix, modelsFolder: modelsFolder)

    /// Where Castor Setup installs the component (see `OptionalComponentLocation`).
    public static func componentRoot(environment: [String: String] = ProcessInfo.processInfo.environment) -> URL? {
        location.componentRoot(environment: environment)
    }

    /// The version folder Setup selected under `root`, from its receipt.
    public static func installedComponent(root: URL) -> URL? {
        location.installedComponent(root: root)
    }

    public static func searchDirectories(environment: [String: String] = ProcessInfo.processInfo.environment) -> [URL] {
        location.searchDirectories(environment: environment)
    }

    public enum Runtime: Sendable {
        case coreML, onnx

        /// Core ML on the Mac, ONNX Runtime elsewhere.
        public static var platformDefault: Runtime {
            #if canImport(CoreML)
            .coreML
            #else
            .onnx
            #endif
        }
    }

    /// The first folder with a readable description and the models for
    /// `runtime`, or nil.
    public static func locate(runtime: Runtime = .platformDefault,
                              environment: [String: String] = ProcessInfo.processInfo.environment,
                              backend: CoreBackend = .automatic) -> PartModelFiles? {
        locate(candidates: searchDirectories(environment: environment), runtime: runtime, backend: backend)
    }

    static func locate(candidates: [URL], runtime: Runtime, backend: CoreBackend = .automatic) -> PartModelFiles? {
        #if CASTOR_RUST_CORE
        if backend.runsRust(.modelFiles) {
            if rustPhase5ShouldFail(.modelFiles) {
                RustCoreActivity.recordFallback(.modelFiles)
            } else {
                let code: UInt8 = switch runtime { case .coreML: 0; case .onnx: 1 }
                switch Phase5ModelFilesRust.locate(kind: 0, candidates: candidates.map(\.path), runtime: code) {
                case .found(let index):
                    if let files = try? PartModelFiles(directory: candidates[index], backend: .swift) {
                        RustCoreActivity.recordRust(.modelFiles)
                        return files
                    }
                    RustCoreActivity.recordRust(.modelFiles)
                    return locateSwift(candidates: candidates, runtime: runtime)
                case .none:
                    RustCoreActivity.recordRust(.modelFiles)
                    return nil
                case .kernelFailure:
                    RustCoreActivity.recordFallback(.modelFiles)
                }
            }
        }
        #endif
        return locateSwift(candidates: candidates, runtime: runtime)
    }

    private static func locateSwift(candidates: [URL], runtime: Runtime) -> PartModelFiles? {
        for directory in candidates {
            guard let files = try? PartModelFiles(directory: directory, backend: .swift) else { continue }
            switch runtime {
            case .coreML: if files.hasCoreMLModels { return files }
            case .onnx: if files.onnxModels != nil { return files }
            }
        }
        return nil
    }
}
