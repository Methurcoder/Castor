#if os(Windows)
import CastorCore
import CDesktopUI
import Foundation
import PetRuntime
import WinSDK

/// The setup wizard on WebView2: welcome, license, details, install and done,
/// or the management page once Castor is installed. The steps are the same
/// as the native dialogs in `setupUI()`, which stay as the fallback without
/// WebView2. Page messages are handled from a thread timer on this thread,
/// outside WebView2's event handlers; installs run off it.
final class SetupWindow {
    private final class Box<T>: @unchecked Sendable {
        let value: T
        init(_ value: T) { self.value = value }
    }

    private static var current: SetupWindow?
    private static var unavailable = false
    /// `--check-ui`: open the wizard, wait for its page, then close (CI and support).
    static var checkOnly = false
    private(set) static var sawReady = false
    private static var openedAt = Date()
    private static let lock = NSLock()
    private static var queue: [() -> Void] = []
    private static var draining = false

    private let strings = SetupLocalization()
    private var job: Task<Void, Never>?
    private var generation = 0
    private var timer: UINT_PTR = 0

    /// Shows the wizard until it is closed. False when WebView2 or the page
    /// is unavailable, so the caller can use the native dialogs instead.
    static func run() -> Bool {
        log("start: \(Bundle.main.executableURL?.path ?? "?")")
        guard let ui = uiFolder, let local = ProcessInfo.processInfo.environment["LOCALAPPDATA"], !local.isEmpty else {
            log("no SetupUI folder beside the executable or no LOCALAPPDATA")
            return false
        }
        let data = URL(fileURLWithPath: local).appendingPathComponent("Castor/WebView2Setup", isDirectory: true)
        try? FileManager.default.createDirectory(at: data, withIntermediateDirectories: true)
        let window = SetupWindow()
        current = window
        let status = window.strings.title.withCString { title in
            castor_webview_open(title, nativePath(ui), nativePath(data), 820, 600, castor_system_dark(), { json, _ in
                guard let json, let data = String(cString: json).data(using: .utf8),
                      let message = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] else { return }
                SetupWindow.enqueue { SetupWindow.current?.handle(message) }
            }, nil)
        }
        log("open: status \(status), last error \(hex(castor_webview_last_error()))")
        guard status == 1 else { current = nil; return false }
        openedAt = Date()
        window.timer = SetTimer(nil, 0, 40, { _, _, _, _ in SetupWindow.drain() })
        var message = MSG()
        var quit = false
        while current != nil, !unavailable {
            guard GetMessageW(&message, nil, 0, 0) else { quit = true; break }
            _ = TranslateMessage(&message)
            _ = DispatchMessageW(&message)
        }
        log("loop ended: ready \(sawReady), unavailable \(unavailable), quit message \(quit), last error \(hex(castor_webview_last_error()))")
        // A window that closed before its page answered never showed anything usable.
        return !unavailable && sawReady
    }

    private static func hex<T: BinaryInteger>(_ value: T) -> String { "0x" + String(UInt32(truncatingIfNeeded: value), radix: 16) }

    /// One line per step, to stderr and %LOCALAPPDATA%\Castor\Logs\setup.log.
    static func log(_ text: String) {
        let line = "\(ISO8601DateFormatter().string(from: Date())) \(text)\n"
        fputs(line, stderr)
        guard let local = ProcessInfo.processInfo.environment["LOCALAPPDATA"], !local.isEmpty else { return }
        let folder = URL(fileURLWithPath: local).appendingPathComponent("Castor/Logs", isDirectory: true)
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let file = folder.appendingPathComponent("setup.log")
        if let handle = try? FileHandle(forWritingTo: file) {
            _ = try? handle.seekToEnd(); try? handle.write(contentsOf: Data(line.utf8)); try? handle.close()
        } else {
            try? Data(line.utf8).write(to: file)
        }
    }

    private static var uiFolder: URL? {
        guard let folder = Bundle.main.executableURL?.deletingLastPathComponent() else { return nil }
        // The build scripts copy the page from source beside CastorSetup.exe.
        let page = folder.appendingPathComponent("SetupUI")
        return FileManager.default.fileExists(atPath: page.appendingPathComponent("index.html").path) ? page : nil
    }

    private static func nativePath(_ url: URL) -> String {
        url.withUnsafeFileSystemRepresentation { $0.map { String(cString: $0) } } ?? url.path
    }

    private static func enqueue(_ work: @escaping () -> Void) {
        lock.lock(); queue.append(work); lock.unlock()
    }

    private static func drain() {
        guard !draining else { return }
        draining = true
        defer { draining = false }
        if checkOnly, !sawReady, current != nil, Date().timeIntervalSince(openedAt) > 45 {
            log("check: the page did not answer within 45 s (state \(castor_webview_state()))")
            castor_webview_close()
        }
        if let window = current, castor_webview_state() == -1 {
            log("WebView2 failed after the window opened: \(hex(castor_webview_last_error()))")
            unavailable = true
            window.finish()
            castor_webview_close()
            return
        }
        while true {
            lock.lock(); let items = queue; queue.removeAll(); lock.unlock()
            if items.isEmpty { return }
            items.forEach { $0() }
        }
    }

    private func finish() {
        job?.cancel(); job = nil; generation += 1
        if timer != 0 { _ = KillTimer(nil, timer); timer = 0 }
        if SetupWindow.current === self { SetupWindow.current = nil }
    }

    // MARK: Page messages

    private func handle(_ message: [String: Any]) {
        let component: DesktopHelperComponent? = switch message["component"] as? String {
        case "feelings"?: .feelings
        case "seeThrough"?: .seeThrough
        case "depth"?: .depth
        case .some: .neuralTTS
        case nil: nil
        }
        switch message["type"] as? String {
        case "ready":
            SetupWindow.sawReady = true
            SetupWindow.log("page ready")
            sendInit()
            if SetupWindow.checkOnly { castor_webview_close() }
        case "install": install(component: component, repair: message["repair"] as? Bool ?? false)
        case "cancel":
            job?.cancel(); job = nil; generation += 1
            post(["type": "cancelled"])
        case "launch":
            do {
                if let app = try DesktopInstaller.selected(root: NativeInstall.installationRoot(component: component)) { try NativeInstall.launch(app) }
                else { post(["type": "message", "text": strings.notInstalled(component)]) }
            } catch { fail(error) }
        case "remove":
            do {
                let root = try NativeInstall.installationRoot(component: component)
                let old = try DesktopInstaller.selected(root: root)
                try DesktopInstaller.uninstall(root: root)
                if let old { NativeInstall.removeLaunchEntry(old) }
                post(["type": "message", "text": old == nil ? strings.notInstalled(component) : strings.removed(component)])
                sendStatus()
            } catch { fail(error) }
        case "cleanup":
            do {
                try NativeInstall.pruneOldVersions(component: component)
                post(["type": "message", "text": strings.cleanupFinished])
            } catch { post(["type": "message", "text": strings.cleanupFailed(error)]) }
        case "history": loadHistory()
        case "close": castor_webview_close()
        case "closed":
            SetupWindow.log("window closed")
            finish()
        default: break
        }
    }

    private func installed(_ component: DesktopHelperComponent?) -> Any {
        guard let root = try? NativeInstall.installationRoot(component: component),
              let app = try? DesktopInstaller.selected(root: root) else { return NSNull() }
        return app.version
    }

    private func sendInit() {
        let folder = Bundle.main.executableURL?.deletingLastPathComponent()
        func text(_ name: String) -> String {
            folder.flatMap { try? String(contentsOf: $0.appendingPathComponent(name), encoding: .utf8) }
                ?? "https://github.com/Methurcoder/Castor/blob/main/\(name)"
        }
        let root = (try? NativeInstall.root).map { SetupWindow.nativePath($0).replacingOccurrences(of: "/", with: "\\") } ?? ""
        post(["type": "init", "language": strings.isJapanese ? "ja" : "en",
              "installed": installed(nil), "helper": installed(.neuralTTS), "feelings": installed(.feelings),
              "seeThrough": installed(.seeThrough), "depth": installed(.depth),
              "license": text("LICENSE"), "notices": text("THIRD_PARTY_NOTICES.md"), "root": root])
    }

    private func sendStatus() {
        post(["type": "status", "installed": installed(nil), "helper": installed(.neuralTTS), "feelings": installed(.feelings),
              "seeThrough": installed(.seeThrough), "depth": installed(.depth)])
    }

    private func post(_ message: [String: Any]) {
        guard let data = try? JSONSerialization.data(withJSONObject: message),
              let text = String(data: data, encoding: .utf8) else { return }
        _ = castor_webview_post(text)
    }

    private func fail(_ error: Error) {
        post(["type": "error", "message": strings.errorMessage(error)])
    }

    // MARK: Install

    private func install(component: DesktopHelperComponent?, repair: Bool) {
        guard job == nil else { return }
        let platform: String, root: URL
        do { platform = try NativeInstall.platform; root = try NativeInstall.installationRoot(component: component) }
        catch { fail(error); return }
        generation += 1
        let ticket = generation
        post(["type": "progress", "text": strings.text(
            "対応する\(component == nil ? "アプリ" : strings.name(component))を取得・検証・導入しています…",
            "Downloading, verifying and installing \(component == nil ? "the app" : strings.name(component))…")])
        let strings = strings
        job = Task.detached(priority: .userInitiated) {
            let result: Result<DesktopInstalledApp, Error>
            do {
                let (release, manifest) = try await DesktopInstaller.latest()
                result = .success(try await DesktopInstaller.install(root: root, release: release, manifest: manifest, platform: platform,
                    repair: repair, component: component, extract: { try await NativeInstall.extract($0, $1) },
                    stamp: { try NativeInstall.stamp($0, component: component) },
                    progress: { value in
                        let shown = strings.progress(value)
                        SetupWindow.enqueue {
                            guard let window = SetupWindow.current, window.generation == ticket else { return }
                            var message: [String: Any] = ["type": "progress", "text": shown.text]
                            if let fraction = shown.fraction { message["fraction"] = fraction }
                            if let detail = shown.detail { message["detail"] = detail }
                            window.post(message)
                        }
                    }))
            } catch { result = .failure(error) }
            let boxed = Box(result)
            SetupWindow.enqueue {
                guard let window = SetupWindow.current, window.generation == ticket else { return }
                window.job = nil
                window.finishInstall(boxed.value, component: component)
            }
        }
    }

    // MARK: Release history

    private func loadHistory() {
        Task.detached(priority: .userInitiated) {
            let releases = try? await DesktopInstaller.releaseNotes()
            let rows = releases.map { notes in notes.map { ["tag": $0.tag_name, "title": $0.title, "day": $0.day, "body": $0.body ?? ""] } }
            let boxed = Box(rows)
            SetupWindow.enqueue {
                guard let window = SetupWindow.current else { return }
                if let rows = boxed.value { window.post(["type": "history", "releases": rows]) }
                else { window.post(["type": "history", "error": true]) }
            }
        }
    }

    private func finishInstall(_ result: Result<DesktopInstalledApp, Error>, component: DesktopHelperComponent?) {
        let app: DesktopInstalledApp
        switch result {
        case .success(let installed): app = installed
        case .failure(let error):
            if error is CancellationError { post(["type": "cancelled"]) } else { fail(error) }
            return
        }
        if let name = [DesktopHelperComponent.feelings: "feelings", .seeThrough: "seeThrough", .depth: "depth"][component ?? .neuralTTS] {
            try? NativeInstall.pruneOldVersions(component: component)
            post(["type": "installed", "version": app.version, "component": name, "note": ""])
            sendStatus()
            return
        }
        var note = ""
        do {
            try NativeInstall.createLaunchEntry(app)
            // Cleanup is best effort and cannot turn a completed installation into a failure.
            try? NativeInstall.pruneOldVersions(component: component)
        } catch {
            note = strings.text("ショートカットを作れませんでした。既存の同名項目は保持しています。このセットアップの「起動」から開けます。",
                                "A shortcut could not be created. An existing item with the same name was kept. Use Launch in this setup to open it.")
        }
        note += (note.isEmpty ? "" : "\n") + strings.text("初回にはSmartScreenの確認が出る場合があります。", "SmartScreen may ask for confirmation on first launch.")
        post(["type": "installed", "version": app.version, "component": component.map { $0.rawValue as Any } ?? NSNull(), "note": note])
        sendStatus()
    }
}
#endif
