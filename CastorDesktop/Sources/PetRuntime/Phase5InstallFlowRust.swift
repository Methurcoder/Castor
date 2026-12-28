#if CASTOR_RUST_CORE
import ArilsCore
import CCastorCore
import Foundation

/// Decoded `CACT` v1 action returned by the B-3 install-flow exports.
enum InstallFlowAction {
    case doneInstall(DesktopInstalledApp)
    case doneCount(Int)
    case doneVoid
    case doneSelected(DesktopInstalledApp?)
    case doneBool(Bool)
    case error(UInt8)
    case cancelled
    case checkCancellation
    case download(url: String, destination: String)
    case extract(archive: String, destination: String)
    case stamp(path: String)
    case progress(code: UInt8, received: Int64, total: Int64)
    case validateZIP(archive: String, platform: String, component: UInt8)
    case trash(path: String)
    case delegate
}

enum InstallFlowCallResult {
    case action(InstallFlowAction)
    case kernelFailure(Int32)
}

private struct ActionReader {
    let bytes: [UInt8]
    var position: Int = 8
    init?(_ bytes: [UInt8]) {
        guard bytes.count >= 9, Array(bytes[0..<4]) == Array("CACT".utf8) else { return nil }
        let version = UInt32(bytes[4]) | UInt32(bytes[5]) << 8 | UInt32(bytes[6]) << 16 | UInt32(bytes[7]) << 24
        guard version == 1 else { return nil }
        self.bytes = bytes
        self.position = 9
    }
    var tag: UInt8 { bytes[8] }
    mutating func u8() -> UInt8? {
        guard position < bytes.count else { return nil }
        defer { position += 1 }
        return bytes[position]
    }
    mutating func u32() -> UInt32? {
        guard position + 4 <= bytes.count else { return nil }
        let value = UInt32(bytes[position]) | UInt32(bytes[position + 1]) << 8
            | UInt32(bytes[position + 2]) << 16 | UInt32(bytes[position + 3]) << 24
        position += 4
        return value
    }
    mutating func u64() -> UInt64? {
        guard position + 8 <= bytes.count else { return nil }
        var value: UInt64 = 0
        for index in 0..<8 { value |= UInt64(bytes[position + index]) << UInt64(index * 8) }
        position += 8
        return value
    }
    mutating func i64() -> Int64? { u64().map { Int64(bitPattern: $0) } }
    mutating func text() -> String? {
        guard let length = u32(), let count = Int(exactly: length), position + count <= bytes.count else { return nil }
        let slice = bytes[position..<position + count]
        position += count
        return String(bytes: slice, encoding: .utf8)
    }
    mutating func finished() -> Bool { position == bytes.count }
}

extension Phase5InstallRust {
    static let actionOK: Int32 = 0
    static let actionDelegate: Int32 = 6

    private static func takeBlob(
        _ status: Int32,
        _ blob: UnsafeMutablePointer<UInt8>?,
        _ length: Int
    ) -> InstallFlowCallResult {
        defer {
            if status == 0, let blob, length > 0 { castor_install_result_free(blob, length) }
        }
        guard status == 0 else { return .kernelFailure(status) }
        guard let blob, length > 0 else { return .kernelFailure(3) }
        let bytes = Array(UnsafeBufferPointer(start: blob, count: length))
        guard let action = decodeAction(bytes) else { return .kernelFailure(3) }
        return .action(action)
    }

    private static func decodeAction(_ bytes: [UInt8]) -> InstallFlowAction? {
        guard var reader = ActionReader(bytes) else { return nil }
        let tag = reader.tag
        switch tag {
        case 1:
            guard let length = reader.u32(), let count = Int(exactly: length),
                  reader.position + count <= bytes.count else { return nil }
            let data = Data(bytes[reader.position..<reader.position + count])
            reader.position += count
            guard reader.finished(), let app = try? JSONDecoder().decode(DesktopInstalledApp.self, from: data) else { return nil }
            return .doneInstall(app)
        case 2:
            guard let count = reader.u64(), reader.finished() else { return nil }
            return .doneCount(Int(truncatingIfNeeded: count))
        case 3:
            return reader.finished() ? .doneVoid : nil
        case 4:
            guard let present = reader.u8() else { return nil }
            if present == 0 { return reader.finished() ? .doneSelected(nil) : nil }
            guard present == 1, let length = reader.u32(), let count = Int(exactly: length),
                  reader.position + count <= bytes.count else { return nil }
            let data = Data(bytes[reader.position..<reader.position + count])
            reader.position += count
            guard reader.finished(), let app = try? JSONDecoder().decode(DesktopInstalledApp.self, from: data) else { return nil }
            return .doneSelected(app)
        case 5:
            guard let value = reader.u8(), reader.finished() else { return nil }
            return .doneBool(value != 0)
        case 6:
            guard let kind = reader.u8(), reader.finished() else { return nil }
            return .error(kind)
        case 7:
            return reader.finished() ? .cancelled : nil
        case 8:
            return reader.finished() ? .checkCancellation : nil
        case 9:
            guard let url = reader.text(), let destination = reader.text(), reader.finished() else { return nil }
            return .download(url: url, destination: destination)
        case 10:
            guard let archive = reader.text(), let destination = reader.text(), reader.finished() else { return nil }
            return .extract(archive: archive, destination: destination)
        case 11:
            guard let path = reader.text(), reader.finished() else { return nil }
            return .stamp(path: path)
        case 12:
            guard let code = reader.u8(), let received = reader.i64(), let total = reader.i64(), reader.finished() else { return nil }
            return .progress(code: code, received: received, total: total)
        case 13:
            guard let archive = reader.text(), let platform = reader.text(), let component = reader.u8(), reader.finished() else { return nil }
            return .validateZIP(archive: archive, platform: platform, component: component)
        case 14:
            guard let path = reader.text(), reader.finished() else { return nil }
            return .trash(path: path)
        case 15:
            return reader.finished() ? .delegate : nil
        default:
            return nil
        }
    }

    static func createFlowHandle() -> OpaquePointer? {
        var handle: OpaquePointer?
        guard castor_install_handle_create(&handle) == 0 else { return nil }
        return handle
    }

    static func flowInstall(handle: OpaquePointer, request: Data, lockHeld: UInt8 = 1) -> InstallFlowCallResult {
        var blob: UnsafeMutablePointer<UInt8>?
        var length = 0
        let status: Int32 = request.withUnsafeBytes { raw in
            castor_install_flow_install(
                handle, lockHeld,
                raw.bindMemory(to: UInt8.self).baseAddress, raw.count,
                &blob, &length)
        }
        return takeBlob(status, blob, length)
    }

    static func flowPrune(handle: OpaquePointer, rootPath: String, lockHeld: UInt8 = 1) -> InstallFlowCallResult {
        let path = Array(rootPath.utf8)
        var blob: UnsafeMutablePointer<UInt8>?
        var length = 0
        let status: Int32 = path.withUnsafeBufferPointer { buffer in
            castor_install_flow_prune(handle, lockHeld, buffer.baseAddress, buffer.count, &blob, &length)
        }
        return takeBlob(status, blob, length)
    }

    static func flowResume(handle: OpaquePointer, event: UInt32, lockHeld: UInt8 = 1) -> InstallFlowCallResult {
        var blob: UnsafeMutablePointer<UInt8>?
        var length = 0
        let status = castor_install_flow_resume(handle, lockHeld, event, &blob, &length)
        return takeBlob(status, blob, length)
    }

    static func flowUninstall(handle: OpaquePointer, rootPath: String, lockHeld: UInt8 = 1) -> InstallFlowCallResult {
        let path = Array(rootPath.utf8)
        var blob: UnsafeMutablePointer<UInt8>?
        var length = 0
        let status: Int32 = path.withUnsafeBufferPointer { buffer in
            castor_install_flow_uninstall(handle, lockHeld, buffer.baseAddress, buffer.count, &blob, &length)
        }
        return takeBlob(status, blob, length)
    }

    /// Builds the JSON request for `castor_install_flow_install`.
    static func flowRequestData(
        root: URL, platform: String, component: DesktopHelperComponent?, repair: Bool,
        manifest: DesktopDownloadManifest, package: DesktopDownloadManifest.Package,
        packageURL: URL, release: DesktopRelease
    ) throws -> Data {
        func updateFile(_ file: DesktopDownloadManifest.UpdateFile?) -> Any {
            guard let file else { return NSNull() }
            return ["asset": file.asset, "sha256": file.sha256, "bytes": file.bytes]
        }
        let packageObject: [String: Any] = [
            "asset": package.asset,
            "sha256": package.sha256,
            "bytes": package.bytes,
            "url": package.url as Any? ?? NSNull(),
            "inventory": updateFile(package.inventory),
            "patch": updateFile(package.patch),
        ]
        let releaseObject: [String: Any] = [
            "tag_name": release.tag_name,
            "draft": release.draft,
            "prerelease": release.prerelease,
            "assets": release.assets.map {
                ["name": $0.name, "url": $0.browser_download_url, "size": $0.size] as [String: Any]
            },
        ]
        let object: [String: Any] = [
            "root": root.path,
            "platform": platform,
            "component": Int(component?.installCode ?? 0),
            "repair": repair,
            "manifest_version": manifest.version,
            "package": packageObject,
            "release": releaseObject,
            "resolved_url": packageURL.absoluteString,
        ]
        return try JSONSerialization.data(withJSONObject: object, options: [])
    }
}
// ---------------------------------------------------- B-4 in-app records ---

enum InAppBlobResult {
    case value(Data?)
    case kernelFailure(Int32)
}

extension Phase5InstallRust {
    static func inAppSubmit(_ request: Data, directory: String) -> Int32 {
        let dir = Array(directory.utf8)
        return request.withUnsafeBytes { raw in
            dir.withUnsafeBufferPointer { buffer in
                castor_install_inapp_submit(raw.bindMemory(to: UInt8.self).baseAddress, raw.count,
                                            buffer.baseAddress, buffer.count)
            }
        }
    }

    static func inAppWithdraw(directory: String) -> Int32 {
        let dir = Array(directory.utf8)
        return dir.withUnsafeBufferPointer { buffer in
            castor_install_inapp_withdraw(buffer.baseAddress, buffer.count)
        }
    }

    static func inAppReport(_ status: Data, directory: String) -> Int32 {
        let dir = Array(directory.utf8)
        return status.withUnsafeBytes { raw in
            dir.withUnsafeBufferPointer { buffer in
                castor_install_inapp_report(raw.bindMemory(to: UInt8.self).baseAddress, raw.count,
                                            buffer.baseAddress, buffer.count)
            }
        }
    }

    private static func decodeInAppBlob(_ status: Int32, _ blob: UnsafeMutablePointer<UInt8>?, _ length: Int, magic: [UInt8]) -> InAppBlobResult {
        defer { if status == 0, let blob, length > 0 { castor_install_result_free(blob, length) } }
        guard status == 0 else { return .kernelFailure(status) }
        guard let blob, length >= 9 else { return .kernelFailure(3) }
        let bytes = Array(UnsafeBufferPointer(start: blob, count: length))
        guard Array(bytes[0..<4]) == magic else { return .kernelFailure(3) }
        let version = UInt32(bytes[4]) | UInt32(bytes[5]) << 8 | UInt32(bytes[6]) << 16 | UInt32(bytes[7]) << 24
        guard version == 1 else { return .kernelFailure(3) }
        if bytes[8] == 0 {
            guard length == 9 else { return .kernelFailure(3) }
            return .value(nil)
        }
        guard bytes[8] == 1, length >= 13 else { return .kernelFailure(3) }
        let count = UInt32(bytes[9]) | UInt32(bytes[10]) << 8 | UInt32(bytes[11]) << 16 | UInt32(bytes[12]) << 24
        guard Int(count) + 13 == length else { return .kernelFailure(3) }
        return .value(Data(bytes[13..<length]))
    }

    static func inAppTakeRequest(directory: String, now: Date) -> InAppBlobResult {
        let dir = Array(directory.utf8)
        var blob: UnsafeMutablePointer<UInt8>?
        var length = 0
        let status: Int32 = dir.withUnsafeBufferPointer { buffer in
            castor_install_inapp_take_request(buffer.baseAddress, buffer.count,
                now.timeIntervalSinceReferenceDate, &blob, &length)
        }
        return decodeInAppBlob(status, blob, length, magic: Array("CIRQ".utf8))
    }

    static func inAppStatus(id: UUID, directory: String) -> InAppBlobResult {
        let idBytes = Array(id.uuidString.utf8), dir = Array(directory.utf8)
        var blob: UnsafeMutablePointer<UInt8>?
        var length = 0
        let status: Int32 = idBytes.withUnsafeBufferPointer { idBuffer in
            dir.withUnsafeBufferPointer { dirBuffer in
                castor_install_inapp_status(idBuffer.baseAddress, idBuffer.count,
                    dirBuffer.baseAddress, dirBuffer.count, &blob, &length)
            }
        }
        return decodeInAppBlob(status, blob, length, magic: Array("CIRS".utf8))
    }

    static func inAppCancel(id: UUID, directory: String) -> Int32 {
        let idBytes = Array(id.uuidString.utf8), dir = Array(directory.utf8)
        return idBytes.withUnsafeBufferPointer { idBuffer in
            dir.withUnsafeBufferPointer { dirBuffer in
                castor_install_inapp_cancel(idBuffer.baseAddress, idBuffer.count,
                    dirBuffer.baseAddress, dirBuffer.count)
            }
        }
    }

    static func inAppIsCancelled(id: UUID, directory: String) -> (status: Int32, cancelled: Bool) {
        let idBytes = Array(id.uuidString.utf8), dir = Array(directory.utf8)
        var cancelled: UInt8 = 0
        let status: Int32 = idBytes.withUnsafeBufferPointer { idBuffer in
            dir.withUnsafeBufferPointer { dirBuffer in
                castor_install_inapp_is_cancelled(idBuffer.baseAddress, idBuffer.count,
                    dirBuffer.baseAddress, dirBuffer.count, &cancelled)
            }
        }
        return (status, cancelled != 0)
    }

    static func inAppClearCancel(id: UUID, directory: String) -> Int32 {
        let idBytes = Array(id.uuidString.utf8), dir = Array(directory.utf8)
        return idBytes.withUnsafeBufferPointer { idBuffer in
            dir.withUnsafeBufferPointer { dirBuffer in
                castor_install_inapp_clear_cancel(idBuffer.baseAddress, idBuffer.count,
                    dirBuffer.baseAddress, dirBuffer.count)
            }
        }
    }
}
// ------------------------------------------------- B-5 install layout ---

extension Phase5InstallRust {
    static func layoutSelectedRoot(rootPath: String, legacyPath: String?) -> (status: Int32, useLegacy: Bool) {
        let root = Array(rootPath.utf8)
        let legacy = legacyPath.map { Array($0.utf8) }
        var useLegacy: UInt8 = 0
        let status: Int32 = root.withUnsafeBufferPointer { rootBuffer in
            if let legacy {
                return legacy.withUnsafeBufferPointer { legacyBuffer in
                    castor_install_layout_selected_root(rootBuffer.baseAddress, rootBuffer.count,
                        legacyBuffer.baseAddress, legacyBuffer.count, &useLegacy)
                }
            }
            return castor_install_layout_selected_root(rootBuffer.baseAddress, rootBuffer.count,
                nil, 0, &useLegacy)
        }
        return (status, useLegacy != 0)
    }

    static func layoutLink(request: Data) -> Int32 {
        request.withUnsafeBytes { raw in
            castor_install_layout_link(raw.bindMemory(to: UInt8.self).baseAddress, raw.count)
        }
    }

    static func layoutRemove(request: Data) -> Int32 {
        request.withUnsafeBytes { raw in
            castor_install_layout_remove(raw.bindMemory(to: UInt8.self).baseAddress, raw.count)
        }
    }

    static func layoutLinkRequestData(app: DesktopInstalledApp, root: URL, launchFolder: URL, legacyRoots: [URL]) -> Data? {
        let object: [String: Any] = [
            "app": ["folder": app.folder, "component": Int(app.component?.installCode ?? 0)],
            "root": root.path,
            "launch_folder": launchFolder.path,
            "legacy_roots": legacyRoots.map(\.path),
        ]
        return try? JSONSerialization.data(withJSONObject: object, options: [])
    }

    static func layoutRetireRequestData(legacyRoot: URL, root: URL, component: DesktopHelperComponent?, emptyFolders: [URL]) -> Data? {
        let object: [String: Any] = [
            "legacy_root": legacyRoot.path,
            "root": root.path,
            "component": Int(component?.installCode ?? 0),
            "empty_folders": emptyFolders.map(\.path),
        ]
        return try? JSONSerialization.data(withJSONObject: object, options: [])
    }

    static func flowRetire(handle: OpaquePointer, request: Data, lockHeld: UInt8 = 1) -> InstallFlowCallResult {
        var blob: UnsafeMutablePointer<UInt8>?
        var length = 0
        let status: Int32 = request.withUnsafeBytes { raw in
            castor_install_flow_retire(handle, lockHeld,
                raw.bindMemory(to: UInt8.self).baseAddress, raw.count, &blob, &length)
        }
        return takeBlob(status, blob, length)
    }
}
#endif
