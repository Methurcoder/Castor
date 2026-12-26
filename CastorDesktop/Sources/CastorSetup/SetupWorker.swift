#if os(macOS)
import AppKit
import Foundation
import PetRuntime

/// CastorSetup without a window, working for the Castor it is bundled in.
///
/// Castor is sandboxed and cannot install anything outside its container, so
/// its Settings and creation screens leave a request (`InAppSetup`) and open
/// this app, the way it opens CastorAgentLauncher. Progress is shown by Castor.
@MainActor
final class SetupWorker: NSObject, NSApplicationDelegate {
    private let request: InAppSetup.Request
    private let directory: URL
    private let parent: NSRunningApplication
    private let strings = SetupLocalization()

    /// The waiting request, when this CastorSetup is inside the Castor that
    /// asked for it and that Castor is still running.
    static func waiting() -> SetupWorker? {
        // Castor.app/Contents/Resources/CastorSetup.app
        let app = Bundle.main.bundleURL.deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        guard app.pathExtension == "app", let bundle = Bundle(url: app), let identifier = bundle.bundleIdentifier,
              identifier.range(of: "^[A-Za-z0-9.-]{1,120}$", options: .regularExpression) != nil else { return nil }
        let support = FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent("Library/Containers/\(identifier)/Data/Library/Application Support", isDirectory: true)
        let directory = InAppSetup.directory(applicationSupport: support)
        guard let request = InAppSetup.takeRequest(directory: directory),
              let parent = NSRunningApplication(processIdentifier: request.parentPID), parent.bundleIdentifier == identifier,
              parent.bundleURL?.standardizedFileURL.resolvingSymlinksInPath() == app.standardizedFileURL.resolvingSymlinksInPath()
        else { return nil }
        return SetupWorker(request: request, directory: directory, parent: parent)
    }

    private init(request: InAppSetup.Request, directory: URL, parent: NSRunningApplication) {
        self.request = request; self.directory = directory; self.parent = parent
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        Task {
            let work = Task { try await self.perform() }
            let watcher = Task {
                while !Task.isCancelled {
                    // An app update belongs to the Castor that is waiting for it.
                    if InAppSetup.isCancelled(id: request.id, directory: directory) || parentHasQuit && !mayOutliveParent { work.cancel() }
                    try? await Task.sleep(for: .milliseconds(300))
                }
            }
            do {
                let version = try await work.value
                report(.init(id: request.id, phase: .finished, version: version))
            } catch {
                let cancelled = error is CancellationError || (error as? URLError)?.code == .cancelled
                let detail = error as NSError
                report(cancelled ? .init(id: request.id, phase: .cancelled)
                    : .init(id: request.id, phase: .failed, failure: (error is NativeInstall.AdapterError) ? .unpack : .init(error),
                            diagnostic: "\(detail.domain) \(detail.code)"))
                // Castor has quit by now, so nobody else can say it.
                if !cancelled, parentHasQuit { alert(strings.errorMessage(error)) }
            }
            watcher.cancel()
            InAppSetup.clearCancel(id: request.id, directory: directory)
            NSApp.terminate(nil)
        }
    }

    private var mayOutliveParent = false
    private var parentHasQuit: Bool { parent.isTerminated || InAppSetup.hasQuit(request.parentPID) }

    private func report(_ status: InAppSetup.Status) { try? InAppSetup.report(status, directory: directory) }

    private func perform() async throws -> String? {
        let component = request.component
        if request.action == .remove {
            // Castor itself is never removed from inside.
            guard let component else { throw NativeInstall.AdapterError.unsupported }
            let root = try NativeInstall.selectedRoot(component: component)
            let old = try DesktopInstaller.selected(root: root)
            try DesktopInstaller.uninstall(root: root)
            if let old { NativeInstall.removeLaunchEntry(old, root: root) }
            return nil
        }
        let id = request.id, directory = directory
        let root = try NativeInstall.installationRoot(component: component)
        let (release, manifest) = try await DesktopInstaller.latest()
        func install(repair: Bool) async throws -> DesktopInstalledApp {
            try await DesktopInstaller.install(root: root, release: release, manifest: manifest,
                platform: NativeInstall.platform, repair: repair, component: component,
                extract: { try await NativeInstall.extract($0, $1) },
                stamp: { try NativeInstall.stamp($0, component: component) },
                progress: { try? InAppSetup.report(.init(id: id, progress: $0), directory: directory) })
        }
        var installed: DesktopInstalledApp
        do {
            installed = try await install(repair: request.action == .repair)
        } catch DesktopInstaller.InstallError.existing {
            // Already installed and selected, for example when an older copy
            // in /Applications was opened: that version is what to use, as
            // long as nothing in it has changed since it was installed.
            guard let current = try DesktopInstaller.selected(root: root) else { throw DesktopInstaller.InstallError.missingApp }
            report(.init(id: id, progress: .verifying))
            let intact = await Task.detached { DesktopInstaller.isIntact(current, root: root) }.value
            installed = intact ? current : try await install(repair: true)
        }
        try Task.checkCancellation()
        if component == nil {
            try await switchCastor(to: installed, root: root)
        } else {
            try NativeInstall.createLaunchEntry(installed)
        }
        try? NativeInstall.pruneOldVersions(component: component)
        return installed.version
    }

    /// Waits for Castor to quit (it does so when it reads `readyToRestart`),
    /// puts the new version where the old one was, and opens it.
    private func switchCastor(to installed: DesktopInstalledApp, root: URL) async throws {
        let running = parent.bundleURL
        mayOutliveParent = true
        report(.init(id: request.id, phase: .readyToRestart, version: installed.version))
        for _ in 0..<150 where !parentHasQuit {
            if InAppSetup.isCancelled(id: request.id, directory: directory) { throw CancellationError() }
            try? await Task.sleep(for: .milliseconds(200))
        }
        guard parentHasQuit else { throw DesktopInstaller.InstallError.busy }
        let source = root.appendingPathComponent(installed.folder, isDirectory: true).appendingPathComponent("Castor.app")
        var opened = source
        if let running, InAppSetup.replacesInPlace(app: running, versionsRoot: root) {
            do {
                try InAppSetup.replace(app: running, with: source) { url in
                    var trashed: NSURL?
                    try FileManager.default.trashItem(at: url, resultingItemURL: &trashed)
                    return trashed as URL?
                }
                opened = running
            } catch {
                // macOS may refuse to change apps in /Applications. The new
                // version is installed all the same, so give it an entry.
                try? NativeInstall.createLaunchEntry(installed)
                alert(strings.text("新しいCastor \(installed.version)は導入できましたが、\(running.path)を置き換えられませんでした。新しい版はホームの「アプリケーション」フォルダーから開けます。古い方は不要になったらごみ箱へ移してください。",
                    "Castor \(installed.version) was installed, but \(running.path) could not be replaced. Open the new version from the Applications folder in your home folder, and move the old one to the Trash when you no longer need it."))
            }
        } else {
            try NativeInstall.createLaunchEntry(installed)
        }
        // macOS may ask before the first launch of the new version; that check stays on.
        let configuration = NSWorkspace.OpenConfiguration()
        configuration.createsNewApplicationInstance = true
        _ = try? await NSWorkspace.shared.openApplication(at: opened, configuration: configuration)
    }

    private func alert(_ message: String) {
        NSApp.activate(ignoringOtherApps: true)
        let alert = NSAlert()
        alert.messageText = strings.title
        alert.informativeText = message
        alert.runModal()
    }
}

@main
enum CastorSetupMain {
    @MainActor private static var worker: SetupWorker?
    @MainActor static func main() {
        if let waiting = SetupWorker.waiting() {
            worker = waiting
            let app = NSApplication.shared
            app.setActivationPolicy(.accessory)
            app.delegate = waiting
            app.run()
        } else {
            CastorSetupApp.main()
        }
    }
}
#endif
