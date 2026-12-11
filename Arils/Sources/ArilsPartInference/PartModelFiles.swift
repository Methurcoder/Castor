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

    public init(directory: URL) throws {
        let file = directory.appendingPathComponent(Self.descriptionFile)
        let size = (try? FileManager.default.attributesOfItem(atPath: file.path)[.size] as? NSNumber)?.intValue ?? 0
        guard size > 0, size <= 1_048_576 else {
            throw PartModelDescription.DescriptionError.unsupported("missing or oversized")
        }
        let description = try JSONDecoder().decode(PartModelDescription.self, from: Data(contentsOf: file))
        try description.validate()
        self.directory = directory
        self.description = description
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

    /// Where Castor Setup installs the component:
    /// `~/Library/Application Support/Castor/Versions/CastorHelpers/SeeThrough`
    /// (Mac, the real home even inside the sandbox) or
    /// `%LOCALAPPDATA%\Programs\Castor\CastorHelpers\SeeThrough` (Windows).
    public static func componentRoot(environment: [String: String] = ProcessInfo.processInfo.environment) -> URL? {
        #if os(Windows)
        guard let local = environment["LOCALAPPDATA"], !local.isEmpty else { return nil }
        return URL(fileURLWithPath: local).appendingPathComponent("Programs/Castor/CastorHelpers/\(componentFolder)", isDirectory: true)
        #elseif os(macOS)
        guard let entry = getpwuid(getuid()), let home = entry.pointee.pw_dir else { return nil }
        return URL(fileURLWithPath: String(cString: home))
            .appendingPathComponent("Library/Application Support/Castor/Versions/CastorHelpers/\(componentFolder)", isDirectory: true)
        #else
        return nil
        #endif
    }

    /// The version folder Setup selected under `root`, from its receipt; nil
    /// when nothing is installed or the receipt names anything but a plain
    /// `CastorSeeThrough-…` folder.
    public static func installedComponent(root: URL) -> URL? {
        struct Receipt: Decodable { let folder: String }
        let receipts = [root.appendingPathComponent(".CastorInstaller/CurrentInstall.json"),
                        root.appendingPathComponent("CurrentInstall.json")]
        guard let file = receipts.first(where: { FileManager.default.fileExists(atPath: $0.path) }),
              let data = try? Data(contentsOf: file), data.count <= 4_194_304,
              let folder = (try? JSONDecoder().decode(Receipt.self, from: data))?.folder,
              folder.hasPrefix(packagePrefix), !folder.contains("/"), !folder.contains("\\"),
              !folder.contains(":"), !folder.contains("..")
        else { return nil }
        return root.appendingPathComponent(folder, isDirectory: true)
    }

    public static func searchDirectories(environment: [String: String] = ProcessInfo.processInfo.environment) -> [URL] {
        var directories: [URL] = []
        if let path = environment[environmentKey], !path.isEmpty { directories.append(URL(fileURLWithPath: path)) }
        if let root = componentRoot(environment: environment), let installed = installedComponent(root: root) {
            directories.append(installed)
        }
        #if os(Windows)
        if let local = environment["LOCALAPPDATA"], !local.isEmpty {
            directories.append(URL(fileURLWithPath: local).appendingPathComponent("Castor/Models/\(modelsFolder)"))
        }
        #else
        if let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first {
            directories.append(support.appendingPathComponent("Castor/Models/\(modelsFolder)"))
        }
        #endif
        return directories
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
                              environment: [String: String] = ProcessInfo.processInfo.environment) -> PartModelFiles? {
        for directory in searchDirectories(environment: environment) {
            guard let files = try? PartModelFiles(directory: directory) else { continue }
            switch runtime {
            case .coreML: if files.hasCoreMLModels { return files }
            case .onnx: if files.onnxModels != nil { return files }
            }
        }
        return nil
    }
}
