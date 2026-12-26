import AppKit
import Arils
import CastorCore
import Darwin
import Observation
import PetRuntime
import SwiftUI

/// Updates Castor and its optional parts from inside Castor.
///
/// Castor is sandboxed, so the bundled CastorSetup does the installing without
/// a window (`InAppSetup`); this shows what it is doing. Nothing is downloaded
/// until a button here or on the creation screen is confirmed.
@MainActor
@Observable
final class SetupCenter {
    static let shared = SetupCenter()

    struct Work: Equatable {
        let id: UUID
        let action: InAppSetup.Action
        /// nil is Castor itself.
        let component: DesktopHelperComponent?
        var status: InAppSetup.Status
    }
    struct Outcome: Equatable {
        let component: DesktopHelperComponent?
        let action: InAppSetup.Action
        let status: InAppSetup.Status
    }
    enum Check: Equatable {
        case unknown, checking, failed
        case latest(tag: String, bytes: Int64?)
    }

    private(set) var work: Work?
    /// How the last work ended, until the next one starts.
    private(set) var outcome: Outcome?
    private(set) var check: Check = .unknown
    /// Counts up when a part was installed or removed, so views look again.
    private(set) var revision = 0
    @ObservationIgnored private var follower: Task<Void, Never>?

    private init() {}

    // MARK: - What is installed

    /// The letter of this version's Release tag ("a" for v1.1.1-a), or "".
    /// macOS keeps version numbers numeric, so it is not in the Info.plist.
    /// It has to match the tag: without it, Castor would offer itself again.
    private static let revision = "a"
    static var appVersion: String {
        let number = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "0"
        return revision.isEmpty ? number : "\(number)-\(revision)"
    }
    private static var home: URL? {
        // The real home, not the container.
        guard let entry = getpwuid(getuid()), let home = entry.pointee.pw_dir else { return nil }
        return URL(fileURLWithPath: String(cString: home), isDirectory: true)
    }
    /// The version Setup installed; nil when it is missing or placed by hand.
    func installedVersion(_ component: DesktopHelperComponent) -> String? {
        _ = revision
        guard let home = Self.home else { return nil }
        let root = DesktopInstallLayout.installationRoot(base: DesktopInstallLayout.macVersionsRoot(home: home), component: component)
        return (try? DesktopInstaller.selected(root: root))?.version
    }
    func isUsable(_ component: DesktopHelperComponent) -> Bool {
        _ = revision
        switch component {
        case .seeThrough: return PartRepairModel.isInstalled
        case .feelings:
            // The description only: reading the whole vocabulary here would slow the page.
            return FeelingModelFiles.searchDirectories().contains {
                FileManager.default.fileExists(atPath: $0.appendingPathComponent("feelings.json").path)
            }
        case .neuralTTS: return NeuralSpeechLauncher.helperURL().map { FileManager.default.fileExists(atPath: $0.path) } ?? false
        case .depth: return installedVersion(.depth) != nil
        }
    }

    // MARK: - Looking for an update

    var newerVersion: (tag: String, bytes: Int64?)? {
        guard case let .latest(tag, bytes) = check, InAppSetup.isNewer(tag: tag, than: Self.appVersion) else { return nil }
        return (tag, bytes)
    }

    func checkForUpdate() async {
        guard check != .checking else { return }
        check = .checking
        do {
            let (release, manifest) = try await DesktopInstaller.latest()
            check = .latest(tag: release.tag_name, bytes: manifest.platforms[Self.platform]?.bytes)
        } catch {
            check = .failed
        }
    }
    private static var platform: String {
        #if arch(arm64)
        "macos_arm64"
        #else
        "macos_x86_64"
        #endif
    }

    // MARK: - Installing

    /// CastorSetup travels inside the distributed app; development builds may lack it.
    static var worker: URL? { Bundle.main.url(forResource: "CastorSetup", withExtension: "app") }
    private static var directory: URL? {
        FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            .map { InAppSetup.directory(applicationSupport: $0) }
    }

    func start(_ action: InAppSetup.Action, _ component: DesktopHelperComponent?) {
        guard work == nil else { return }
        outcome = nil
        let request = InAppSetup.Request(parentPID: ProcessInfo.processInfo.processIdentifier, action: action, component: component)
        let begun = Work(id: request.id, action: action, component: component, status: .init(id: request.id, phase: .starting))
        guard let worker = Self.worker, let directory = Self.directory else {
            outcome = Outcome(component: component, action: action, status: .init(id: request.id, phase: .failed, failure: .unsupported))
            return
        }
        work = begun
        follower = Task {
            do {
                try InAppSetup.submit(request, directory: directory)
                let configuration = NSWorkspace.OpenConfiguration()
                configuration.activates = false
                configuration.addsToRecentItems = false
                configuration.createsNewApplicationInstance = true
                let application = try await NSWorkspace.shared.openApplication(at: worker, configuration: configuration)
                await follow(begun, directory: directory, application: application)
            } catch {
                InAppSetup.withdraw(directory: directory)
                let detail = error as NSError
                finish(begun, .init(id: request.id, phase: .failed, failure: .other, diagnostic: "\(detail.domain) \(detail.code)"))
            }
        }
    }

    func cancel() {
        guard let work, let directory = Self.directory else { return }
        try? InAppSetup.cancel(id: work.id, directory: directory)
    }

    private func follow(_ begun: Work, directory: URL, application: NSRunningApplication) async {
        while !Task.isCancelled {
            // Read whether it still runs first: its last report comes before it quits.
            let gone = application.isTerminated || InAppSetup.hasQuit(application.processIdentifier)
            let status = InAppSetup.status(id: begun.id, directory: directory) ?? begun.status
            if status.phase.isEnd { return finish(begun, status) }
            if gone {
                InAppSetup.withdraw(directory: directory)
                return finish(begun, .init(id: begun.id, phase: .failed, failure: .other, diagnostic: "CastorSetup"))
            }
            if work?.status != status { work?.status = status }
            if status.phase == .readyToRestart {
                // CastorSetup swaps the app and opens it once this one is gone.
                NSApp.terminate(nil)
                return
            }
            try? await Task.sleep(for: .milliseconds(250))
        }
    }

    private func finish(_ begun: Work, _ status: InAppSetup.Status) {
        work = nil
        follower = nil
        outcome = Outcome(component: begun.component, action: begun.action, status: status)
        revision += 1
        if begun.component == .feelings, begun.action != .remove, status.phase == .finished {
            PetFeelingReader.shared.loadIfAvailable()
        }
    }
}

/// What the setup screens say, in the language chosen in Settings.
struct SetupTexts {
    let japanese: Bool
    init(_ language: SettingsDisplayLanguage) { japanese = language == .japanese }
    func T(_ ja: String, _ en: String) -> String { japanese ? ja : en }

    func name(_ component: DesktopHelperComponent?) -> String {
        switch component {
        case nil: "Castor"
        case .seeThrough: "See-through"
        case .feelings: T("感情モデル", "Feeling model")
        case .neuralTTS: "Neural TTS"
        case .depth: T("3D化の深度", "3D depth")
        }
    }
    private func inSentence(_ component: DesktopHelperComponent) -> String {
        component == .feelings ? "the feeling model" : name(component)
    }
    func about(_ component: DesktopHelperComponent) -> String {
        switch component {
        case .seeThrough:
            T("絵を部位に分け、首を回すと前髪・顔・後ろ髪が別々に動くようにします。隠れた後ろ髪や首も描き足します。約110MB。",
              "Splits the drawing into parts, so the fringe, face and back hair move apart as the head turns, and fills in the hidden hair and neck. About 110 MB.")
        case .feelings:
            T("話す1文ごとの気持ちを読み取り、声の演技に使います。約140MB。",
              "Reads the feeling of each spoken line and uses it for the voice. About 140 MB.")
        case .neuralTTS:
            T("Qwen 3 TTSで話すための補助アプリです。声のモデルは「音声」で別に取得します。約180MB。",
              "The helper app for speaking with Qwen 3 TTS. Its voice model is downloaded separately in Voice. About 180 MB.")
        case .depth:
            T("部位ごとの奥行きを絵から推定します。", "Estimates how far back each part sits.")
        }
    }

    // MARK: Questions

    func installTitle(_ component: DesktopHelperComponent) -> String {
        T("\(name(component))をダウンロードしますか？", "Download \(inSentence(component))?")
    }
    func installDetail(_ component: DesktopHelperComponent) -> String {
        switch component {
        case .seeThrough:
            T("Hugging Faceのi-See-throughから約110MBを取得します。絵の処理はこのMacの中だけで行い、画像は送りません。\n\nモデルにはCreativeML Open RAIL-M系の利用制限があります。法律に反する用途、他人を傷つける用途、本人の同意なく実在の人物を描く用途などには使えません。",
              "This downloads about 110 MB from i-See-through on Hugging Face. Drawings are processed on this Mac only and are never sent.\n\nThe model carries the use restrictions of the CreativeML Open RAIL-M licenses: no unlawful use, no use to harm others, and no depicting real people without their consent, among others.")
        case .depth:
            T("GitHubから取得します。モデルにはCreativeML Open RAIL++-M系の利用制限があります。法律に反する用途、他人を傷つける用途、本人の同意なく実在の人物を描く用途などには使えません。",
              "This downloads from GitHub. The model carries the use restrictions of the CreativeML Open RAIL++-M licenses: no unlawful use, no use to harm others, and no depicting real people without their consent, among others.")
        case .feelings:
            T("GitHubから約140MBを取得します。文章の読み取りはこのMacの中だけで行います。",
              "This downloads about 140 MB from GitHub. Lines are read on this Mac only.")
        case .neuralTTS:
            T("GitHubから約180MBを取得します。最初に開くとき、macOSの確認が出ることがあります。",
              "This downloads about 180 MB from GitHub. macOS may ask before it opens for the first time.")
        }
    }
    func updateTitle(_ tag: String) -> String { T("Castor \(tag)にアップデートしますか？", "Update to Castor \(tag)?") }
    func updateDetail(_ bytes: Int64?) -> String {
        let size = bytes.map { Int((Double($0) / 1_000_000).rounded()) }
        let ja = size.map { "最大\($0)MBを取得します。" } ?? "", en = size.map { "This downloads up to \($0) MB. " } ?? ""
        return T("\(ja)準備ができたらCastorを終了し、新しい版で開き直します。キャラクターと設定はそのままです。\n\n開き直すときにmacOSに止められたら、「システム設定」>「プライバシーとセキュリティ」>「このまま開く」を選んでください。",
                 "\(en)When it is ready, Castor quits and opens again as the new version. Characters and settings are kept.\n\nIf macOS stops it from opening, choose System Settings > Privacy & Security > Open Anyway.")
    }
    func removeTitle(_ component: DesktopHelperComponent) -> String {
        T("\(name(component))を削除しますか？", "Remove \(inSentence(component))?")
    }
    func removeDetail(_ component: DesktopHelperComponent) -> String {
        T("Castor本体、キャラクター、設定は残ります。必要になったら、もう一度ダウンロードできます。",
          "Castor, characters and settings are kept. You can download it again later.")
    }

    // MARK: Progress and results

    func progress(_ status: InAppSetup.Status, removing: Bool) -> String {
        if removing { return T("削除しています…", "Removing…") }
        switch status.phase {
        case .downloading:
            let mb = { (bytes: Int64) in String(Int((Double(bytes) / 1_000_000).rounded())) }
            return status.total > 0
                ? T("ダウンロードしています… \(mb(status.received)) / \(mb(status.total)) MB", "Downloading… \(mb(status.received)) / \(mb(status.total)) MB")
                : T("ダウンロードしています…", "Downloading…")
        case .verifying: return T("ファイルを確認しています…", "Checking the file…")
        case .extracting, .reusing, .finishing: return T("入れています…", "Installing…")
        case .readyToRestart: return T("Castorを開き直します…", "Reopening Castor…")
        case .starting, .finished, .failed, .cancelled: return T("準備しています…", "Getting ready…")
        }
    }
    /// nil when there is nothing to say (cancelled by the user).
    func result(_ outcome: SetupCenter.Outcome) -> (text: String, isProblem: Bool)? {
        let name = name(outcome.component)
        switch outcome.status.phase {
        case .cancelled: return nil
        case .failed: return (failure(outcome.status), true)
        default:
            if outcome.action == .remove { return (T("\(name)を削除しました。", "\(name) was removed."), false) }
            return (T("\(name)を入れました。", "\(name) is installed."), false)
        }
    }
    private func failure(_ status: InAppSetup.Status) -> String {
        let reason: String = switch status.failure {
        case .noRelease: T("配布中の版が見つかりませんでした。", "No published version was found.")
        case .invalidManifest: T("このMac向けの配布がまだありません。", "This is not available for this Mac yet.")
        case .download: T("ダウンロードできませんでした。少し待ってからもう一度お試しください。", "The download failed. Wait a little and try again.")
        case .offline: T("接続できませんでした。インターネット接続を確認してください。", "Could not connect. Check your internet connection.")
        case .integrity: T("ダウンロードしたファイルが配布情報と一致しないため、中止しました。", "The downloaded file did not match the published one, so nothing was installed.")
        case .busy: T("別の導入が進行中です。終わってからもう一度お試しください。", "Another installation is running. Try again when it finishes.")
        case .noSpace: T("空き容量が足りません。", "There is not enough free space.")
        case .unsupported: T("この開発用ビルドには導入の部品が入っていません。", "This development build does not include the installer.")
        case .missingApp, .unpack: T("展開できませんでした。空き容量を確認して、もう一度お試しください。", "It could not be unpacked. Check the free space and try again.")
        case .other, nil: T("完了できませんでした。もう一度お試しください。", "It could not be completed. Please try again.")
        }
        return reason + (status.diagnostic.map { T("（\($0)）", " (\($0))") } ?? "")
    }
}

/// Progress of the running work, with Cancel while cancelling is possible.
struct SetupProgressRow: View {
    let texts: SetupTexts
    let work: SetupCenter.Work

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if let fraction = work.status.fraction { ProgressView(value: fraction) } else { ProgressView().progressViewStyle(.linear) }
            HStack {
                Text(texts.progress(work.status, removing: work.action == .remove))
                    .font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                Spacer()
                if work.action != .remove, work.status.phase != .readyToRestart {
                    Button(texts.T("キャンセル", "Cancel")) { SetupCenter.shared.cancel() }.controlSize(.small)
                }
            }
        }
    }
}
struct SetupOutcomeRow: View {
    let texts: SetupTexts
    let outcome: SetupCenter.Outcome

    var body: some View {
        if let result = texts.result(outcome) {
            Label(result.text, systemImage: result.isProblem ? "exclamationmark.triangle.fill" : "checkmark.circle.fill")
                .font(.caption)
                .foregroundStyle(result.isProblem ? .orange : .secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}
