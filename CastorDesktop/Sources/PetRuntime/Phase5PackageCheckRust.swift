#if CASTOR_RUST_CORE
import ArilsCore
import CCastorCore
import Foundation

/// Result of one `castor-install` kernel call, classified the same way as the
/// conversation kernels' Rust/Malformed/Failed split.
///
/// - `success`: Rust handled the input; record one `recordRust`.
/// - `invalid`: Rust refused the input (corrupt ZIP, invalid manifest, missing
///   file). Swift throws or rethrows its existing error and counts nothing.
/// - `delegate`: input shape Rust leaves to Swift (non-ASCII ZIP names or
///   non-ASCII version strings). Swift runs its own implementation and counts
///   nothing.
/// - `failed`: Rust-side failure, limit or allocation failure. Swift records
///   one `recordFallback` and retries with its own implementation.
enum RustInstallOutcome<Value> {
    case success(Value)
    case invalid
    case delegate
    case failed
}

/// Result of one `castor_install_zip_extract` call. `invalidDestination`
/// means the destination was not an empty real directory and Rust touched
/// nothing; `invalid` means a corrupt/unsafe archive (or CRC/size failure)
/// after Rust removed everything it wrote.
enum RustExtractOutcome: Sendable {
    case success
    case invalid
    case delegate
    case invalidDestination
    case failed
}

enum Phase5InstallRust {
    private static let ok: Int32 = 0
    private static let invalid: Int32 = 4
    private static let delegate: Int32 = 6

    private static func outcome<T>(_ status: Int32, value: T) -> RustInstallOutcome<T> {
        switch status {
        case ok: return .success(value)
        case invalid: return .invalid
        case delegate: return .delegate
        default: return .failed
        }
    }

    private static func status(_ status: Int32) -> RustInstallOutcome<Void> {
        outcome(status, value: ())
    }

    private static func decodeBlob(
        _ status: Int32,
        _ blob: UnsafeMutablePointer<UInt8>?,
        _ length: Int,
        magic: [UInt8]
    ) -> RustInstallOutcome<String> {
        defer {
            if status == ok, let blob, length > 0 { castor_install_result_free(blob, length) }
        }
        guard status == ok else { return outcome(status, value: "") }
        guard let blob, length >= 8 else { return .failed }
        let bytes = UnsafeRawBufferPointer(start: blob, count: length)
        let version = UInt32(bytes[4]) | UInt32(bytes[5]) << 8 | UInt32(bytes[6]) << 16 | UInt32(bytes[7]) << 24
        guard Array(bytes[0..<4]) == magic, version == 1,
              let text = String(bytes: Array(bytes[8..<length]), encoding: .utf8) else {
            return .failed
        }
        return .success(text)
    }

    static func sha256(data: Data) -> RustInstallOutcome<String> {
        var blob: UnsafeMutablePointer<UInt8>?
        var length = 0
        let status: Int32 = data.withUnsafeBytes { raw in
            castor_install_sha256_data(raw.bindMemory(to: UInt8.self).baseAddress, raw.count, &blob, &length)
        }
        return decodeBlob(status, blob, length, magic: Array("CSHA".utf8))
    }

    static func sha256(file: URL) -> RustInstallOutcome<String> {
        let path = Array(file.path.utf8)
        guard !path.isEmpty else { return .invalid }
        var blob: UnsafeMutablePointer<UInt8>?
        var length = 0
        let status: Int32 = path.withUnsafeBufferPointer { buffer in
            castor_install_sha256_file(buffer.baseAddress, buffer.count, &blob, &length)
        }
        return decodeBlob(status, blob, length, magic: Array("CSHA".utf8))
    }

    static func validateZIP(
        _ data: Data,
        platform: String,
        component: DesktopHelperComponent?
    ) -> RustInstallOutcome<Void> {
        let platformBytes = Array(platform.utf8)
        let code = UInt32(component?.installCode ?? 0)
        let result: Int32 = data.withUnsafeBytes { raw in
            platformBytes.withUnsafeBufferPointer { platformBuffer in
                castor_install_zip_validate(
                    raw.bindMemory(to: UInt8.self).baseAddress, raw.count,
                    platformBuffer.baseAddress, platformBuffer.count, code)
            }
        }
        return status(result)
    }

    static func isNewer(tag: String, than version: String) -> RustInstallOutcome<Bool> {
        let tagBytes = Array(tag.utf8)
        let versionBytes = Array(version.utf8)
        var newer: UInt8 = 0
        let result: Int32 = tagBytes.withUnsafeBufferPointer { tagBuffer in
            versionBytes.withUnsafeBufferPointer { versionBuffer in
                castor_install_version_newer(
                    tagBuffer.baseAddress, tagBuffer.count,
                    versionBuffer.baseAddress, versionBuffer.count, &newer)
            }
        }
        switch result {
        case ok: return .success(newer != 0)
        case delegate: return .delegate
        case invalid: return .invalid
        default: return .failed
        }
    }

    static func displayName(_ version: String) -> RustInstallOutcome<String> {
        let bytes = Array(version.utf8)
        var blob: UnsafeMutablePointer<UInt8>?
        var length = 0
        let result: Int32 = bytes.withUnsafeBufferPointer { buffer in
            castor_install_version_display_name(buffer.baseAddress, buffer.count, &blob, &length)
        }
        return decodeBlob(result, blob, length, magic: Array("CVSN".utf8))
    }

    private static let maxPackageRequestBytes = 8 * 1024 * 1024
    private static let maxReleaseAssets = 65_536

    private static func append(_ value: UInt64, bytes: Int, to data: inout Data) {
        for index in 0..<bytes {
            data.append(UInt8(truncatingIfNeeded: value >> UInt64(index * 8)))
        }
    }

    private static func append(_ text: String, to data: inout Data) {
        append(UInt64(text.utf8.count), bytes: 8, to: &data)
        data.append(contentsOf: text.utf8)
    }

    /// Builds the packed `CPKG` v1 request from the already-decoded Swift
    /// values and runs `castor_install_package_check`. Oversized requests and
    /// asset lists return `.failed` (one fallback, then Swift handles them).
    static func extractZIP(archive: URL, destination: URL) -> RustExtractOutcome {
        let archiveBytes = Array(archive.path.utf8)
        let destinationBytes = Array(destination.path.utf8)
        let result: Int32 = archiveBytes.withUnsafeBufferPointer { archiveBuffer in
            destinationBytes.withUnsafeBufferPointer { destinationBuffer in
                castor_install_zip_extract(
                    archiveBuffer.baseAddress, archiveBuffer.count,
                    destinationBuffer.baseAddress, destinationBuffer.count)
            }
        }
        switch result {
        case ok: return .success
        case invalid: return .invalid
        case delegate: return .delegate
        case 2: return .invalidDestination
        default: return .failed
        }
    }

    static func packageCheck(
        platform: String,
        release: DesktopRelease,
        manifest: DesktopDownloadManifest,
        component: DesktopHelperComponent?
    ) -> RustInstallOutcome<Void> {
        let packages = component.map { manifest.components?[$0.rawValue] ?? [:] } ?? manifest.platforms
        let package = packages[platform]
        if release.assets.count > maxReleaseAssets { return .failed }
        let strings = [
            manifest.version,
            platform,
            release.tag_name,
            package?.asset ?? "",
            package?.sha256 ?? "",
            package?.url ?? "",
        ]
        var total = 36
        for text in strings { total += 8 + text.utf8.count }
        for asset in release.assets {
            total += 24 + asset.name.utf8.count + asset.browser_download_url.utf8.count
        }
        guard total <= maxPackageRequestBytes else { return .failed }

        var data = Data()
        data.reserveCapacity(total)
        data.append(contentsOf: Array("CPKG".utf8))
        append(1, bytes: 4, to: &data)
        data.append(component?.installCode ?? 0)
        var flags: UInt8 = 0
        if package != nil { flags |= 0x01 }
        if package?.url != nil { flags |= 0x02 }
        if release.draft { flags |= 0x04 }
        if release.prerelease { flags |= 0x08 }
        data.append(flags)
        append(0, bytes: 2, to: &data)
        append(UInt64(bitPattern: Int64(manifest.schema)), bytes: 8, to: &data)
        append(UInt64(bitPattern: package?.bytes ?? 0), bytes: 8, to: &data)
        append(UInt64(release.assets.count), bytes: 8, to: &data)
        for text in strings { append(text, to: &data) }
        for asset in release.assets {
            append(asset.name, to: &data)
            append(asset.browser_download_url, to: &data)
            append(UInt64(bitPattern: asset.size), bytes: 8, to: &data)
        }
        let result: Int32 = data.withUnsafeBytes { raw in
            castor_install_package_check(raw.bindMemory(to: UInt8.self).baseAddress, raw.count)
        }
        return status(result)
    }
}

extension DesktopHelperComponent {
    /// Component code shared with `castor_install_zip_validate`: 0 is the app.
    var installCode: UInt8 {
        switch self {
        case .neuralTTS: 1
        case .feelings: 2
        case .seeThrough: 3
        case .depth: 4
        }
    }
}
#endif
