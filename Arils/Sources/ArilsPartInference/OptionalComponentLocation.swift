import Foundation
#if canImport(Darwin)
import Darwin
#endif

/// Where Castor finds one of Setup's optional data components (the 3D part
/// models, the depth model), first match wins:
/// 1. a folder a developer names in an environment variable,
/// 2. the version Setup selected, from its receipt
///    (`.CastorInstaller/CurrentInstall.json`, or the older `CurrentInstall.json`)
///    under `~/Library/Application Support/Castor/Versions/CastorHelpers/<folder>`
///    (Mac, the real home even inside the sandbox) or
///    `%LOCALAPPDATA%\Programs\Castor\CastorHelpers\<folder>` (Windows),
/// 3. a copy placed by hand in `Castor/Models/<modelsFolder>` of Application
///    Support (Mac) or `%LOCALAPPDATA%` (Windows).
struct OptionalComponentLocation: Sendable {
    let environmentKey: String
    /// `DesktopHelperComponent.rawValue`: the folder under CastorHelpers.
    let componentFolder: String
    /// Version folders start with this (`DesktopHelperComponent.stem` + "-").
    let packagePrefix: String
    let modelsFolder: String

    func componentRoot(environment: [String: String]) -> URL? {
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

    /// The version folder Setup selected under `root`; nil when nothing is
    /// installed or the receipt names anything but a plain `<prefix>…` folder.
    func installedComponent(root: URL) -> URL? {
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

    func searchDirectories(environment: [String: String]) -> [URL] {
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
}
