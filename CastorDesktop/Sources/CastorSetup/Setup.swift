import CDesktopUI
import Foundation
import PetRuntime
import CastorCore

/// The installer uses the OS language independently of the installed app's saved preferences.
/// This value contains UI text only; install paths, component IDs and stored records stay intact.
struct SetupLocalization: Sendable {
    let language: SettingsDisplayLanguage = .systemDefault
    var isJapanese: Bool { language == .japanese }
    func text(_ japanese: String, _ english: String) -> String { isJapanese ? japanese : english }
    var title: String { text("Castor - 導入・更新・修復", "Castor - Install, Update and Repair") }
    var intro: String { text("OS/CPUに合うアプリを取得します。既存のキャラクター・設定は保持します。", "Download the app for your OS and CPU. Existing characters and settings are kept.") }
    var cancel: String { text("キャンセル", "Cancel") }
    var close: String { text("閉じる", "Close") }
    var cleanupButton: String { text("古い版を整理", "Clean up older versions") }
    /// What an installation is doing, with a fraction while it downloads.
    func progress(_ value: DesktopInstallProgress) -> (text: String, fraction: Double?, detail: String?) {
        switch value {
        case let .downloading(received, total):
            let fraction = total > 0 ? min(max(Double(received) / Double(total), 0), 1) : 0
            let megabytes = { (bytes: Int64) in String(format: "%.0f", Double(bytes) / 1_048_576) }
            return (text("ダウンロードしています… \(Int(fraction * 100))%", "Downloading… \(Int(fraction * 100))%"),
                    fraction, "\(megabytes(received)) / \(megabytes(total)) MB")
        case .verifying:
            return (text("ダウンロードしたファイルを確認しています…", "Checking the downloaded file…"), 1, nil)
        case .extracting:
            return (text("展開しています…", "Unpacking…"), 1, nil)
        case .reusing:
            return (text("変更のないファイルを今の版から再利用しています…", "Reusing unchanged files from the installed version…"), 1, nil)
        case .finishing:
            return (text("仕上げています…", "Finishing…"), 1, nil)
        }
    }
    var historyTitle: String { text("更新履歴", "Release History") }
    var historyFailed: String { text("更新履歴を読み込めませんでした。インターネット接続を確認してください。", "Could not load the release history. Check your internet connection.") }
    var cleanupPolicy: String {
        text("旧版整理では、現在版と1つ前、使用中・変更された版、指紋のない版・不明フォルダを保持します。確認できたそれ以前の版だけをOSのごみ箱へ送ります。モデルキャッシュ・キャラクター・設定は保持します。",
             "Cleanup keeps the current and previous versions, in-use or modified versions, versions without fingerprints, and unknown folders. Only verified older versions are sent to the OS Trash or Recycle Bin. Model cache, characters, and settings are kept.")
    }
    var cleanupFinished: String {
        text("古い版の整理が完了しました。", "Cleanup of older versions finished.") + "\n\n" + cleanupPolicy
    }
    func cleanupFailed(_ error: Error) -> String {
        text("古い版の整理を完了できませんでした。現在の導入は保持しています。", "Cleanup of older versions could not be completed. The current installation was kept.")
            + "\n\n" + errorMessage(error)
    }
    var securityNotice: String {
        text("GitHub Releasesから取得します。SHA-256は同じ配布元の一覧との照合であり、真正性の保証ではありません。OSの安全確認を解除しません。",
             "Downloads come from GitHub Releases. SHA-256 checks against the same distributor's manifest do not guarantee authenticity. OS security checks remain enabled.")
    }
    var macFirstLaunch: String {
        text("Macの初回起動: 未署名または開発署名のアプリはGatekeeperに止められる場合があります。まずアプリを開き、警告を閉じてから「システム設定」>「プライバシーとセキュリティ」>「このまま開く」を選び、認証して起動を確認してください。必要な場合は、この導入アプリ（CastorSetup）・Castor本体・Neural TTS helperのそれぞれで行います。Developer ID署名・公証と実機動作の確認は未完了です。",
             "First launch on Mac: Gatekeeper may block unsigned or development-signed apps. Try opening the app, dismiss the warning, then go to System Settings > Privacy & Security > Open Anyway, authenticate, and confirm opening it. If needed, repeat this for this installer (CastorSetup), Castor, and the Neural TTS helper individually. Developer ID signing, notarization, and real-device checks are not complete.")
    }
    /// What a component is called in messages.
    func name(_ component: DesktopHelperComponent?) -> String {
        switch component {
        case nil: "Castor"
        case .neuralTTS: "Neural TTS helper"
        case .feelings: text("感情モデル", "the feeling model")
        case .seeThrough: text("3D化", "3D")
        case .depth: text("3D化の深度", "3D depth")
        }
    }
    /// The optional depth model, used with 3D.
    var depthDescription: String {
        text("3D化の深度（任意・ベータ）: 部位ごとの奥行きを絵から推定し、首を回したときの重なりを自然にします。3D化と一緒に使います。入れなければ、部位の種類ごとの決まった奥行きを使います。処理はこのPCの中だけで行います。",
             "3D depth (optional, beta): estimates how far back each part sits, so parts overlap naturally when the head turns. Used together with 3D. Without it, Castor uses a fixed depth for each kind of part. Everything runs on this computer.")
    }
    var depthConfirmTitle: String { text("3D化の深度を取得しますか？", "Download 3D depth?") }
    var depthConfirmDetail: String {
        text("深度モデルを取得します。モデルには CreativeML Open RAIL++-M 系の利用制限があり、法律に反する用途、他人を傷つける用途、本人の同意なく実在の人物を描く用途などには使えません。条件の全文は同梱の licenses フォルダーにあります。処理はこのPCの中だけで行い、画像を外へ送りません。",
             "This downloads the depth model. It carries the use restrictions of the CreativeML Open RAIL++-M licenses: no unlawful use, no use to harm others, and no depicting real people without their consent, among others. The full terms are in the included licenses folder. Everything runs on this computer; no image leaves it.")
    }
    func depthInstalled(_ version: String) -> String {
        text("3D化の深度 \(version)を導入しました。3D化のキャラで、部位ごとの奥行きに使います。",
             "3D depth \(version) was installed. 3D characters use it for how far back each part sits.")
    }
    /// The optional 3D component: the part models Castor runs itself.
    var seeThroughDescription: String {
        text("See-through（3D化・任意・ベータ）: 絵を部位に分け、首を回すと前髪・顔・後ろ髪が奥行きに合わせて別々に動くようにします。隠れた後ろ髪や首も描き足します。部品モデルは約110MBで、処理はこのPCの中だけで行います。",
             "See-through (3D, optional, beta): splits the drawing into parts so the fringe, face and back hair move apart by depth as the head turns, and fills in the hidden hair and neck. The part models are about 110 MB and everything runs on this computer.")
    }
    var seeThroughConfirmTitle: String { text("3D化を取得しますか？", "Download 3D?") }
    var seeThroughConfirmDetail: String {
        text("部品モデル（約110MB）を Hugging Face の i-See-through から取得します。モデルには CreativeML Open RAIL-M 系の利用制限があり、法律に反する用途、他人を傷つける用途、本人の同意なく実在の人物を描く用途などには使えません。条件の全文は同梱の licenses フォルダーにあります。処理はこのPCの中だけで行い、画像を外へ送りません。",
             "This downloads the part models (about 110 MB) from i-See-through on Hugging Face. They carry the use restrictions of the CreativeML Open RAIL-M licenses: no unlawful use, no use to harm others, and no depicting real people without their consent, among others. The full terms are in the included licenses folder. Everything runs on this computer; no image leaves it.")
    }
    func seeThroughInstalled(_ version: String) -> String {
        text("3D化 \(version)を導入しました。Castorの作成画面の ③ で「See-through で部位に分ける」を選べます。",
             "3D \(version) was installed. Choose Split into parts with See-through in step ③ of character creation.")
    }
    var feelingsDescription: String {
        text("任意の感情モデル（Macは約140MB、Windowsは約270MB）。入れると、キャラクターが話す1文ごとの気持ちを読み取り、声の演技に反映します。読み取りはこのPCの中だけで行います。",
             "Optional feeling model (about 140 MB on Mac, 270 MB on Windows). It reads the feeling of each line the character speaks and uses it for the voice. Everything runs on this computer.")
    }
    func feelingsInstalled(_ version: String) -> String {
        text("感情モデル \(version)を導入しました。Castorを起動し直すと、話す1文ごとの気持ちが声に反映されます。",
             "The feeling model \(version) was installed. Restart Castor to voice each line with its own feeling.")
    }
    func removalTitle(_ component: DesktopHelperComponent?) -> String {
        if component == .seeThrough { return text("3D化を削除しますか？", "Remove 3D?") }
        if component == .depth { return text("3D化の深度を削除しますか？", "Remove 3D depth?") }
        return component == .feelings ? text("感情モデルを削除しますか？", "Remove the feeling model?") : removalTitle(helper: component != nil)
    }
    func removalDetail(_ component: DesktopHelperComponent?) -> String {
        if component == .depth {
            return text("削除するのは深度モデルです。3D化、Castor本体、キャラクター・設定は保持します。削除後は決まった奥行きを使います。",
                        "Remove the depth model. 3D, the Castor app, characters, and settings are kept. Castor then uses fixed depths.")
        }
        if component == .seeThrough {
            return text("削除するのは3D化の部品モデルです。Castor本体、キャラクター・設定は保持します。削除後は標準の補修を使います。",
                        "Remove the 3D part models. The Castor app, characters, and settings are kept. Castor then uses the standard repair.")
        }
        return component == .feelings
            ? text("削除するのは導入済みの感情モデルです。Castor本体、キャラクター・会話設定は保持します。削除後は会話AIが返す感情を使います。",
                   "Remove the installed feeling model. The Castor app, characters, and conversation settings are kept. Castor then uses the feeling the language model returns.")
            : removalDetail(helper: component != nil)
    }
    func removed(_ component: DesktopHelperComponent?) -> String {
        if component == .depth {
            return text("3D化の深度を削除しました。3D化、Castor本体、キャラクター・設定は保持しています。", "3D depth was removed. 3D, the Castor app, characters, and settings were kept.")
        }
        if component == .seeThrough {
            return text("3D化を削除しました。Castor本体、キャラクター・設定は保持しています。", "3D was removed. The Castor app, characters, and settings were kept.")
        }
        return component == .feelings ? text("感情モデルを削除しました。Castor本体、キャラクター・設定は保持しています。", "The feeling model was removed. The Castor app, characters, and settings were kept.")
            : removed(helper: component != nil)
    }
    func notInstalled(_ component: DesktopHelperComponent?) -> String {
        if component == .depth {
            return text("3D化の深度はまだ導入されていません。「深度を取得・更新」で導入してください。", "3D depth is not installed. Choose Download / Update Depth to install it.")
        }
        if component == .seeThrough {
            return text("3D化はまだ導入されていません。「See-throughを取得・更新」で導入してください。", "3D is not installed. Choose Download / Update See-through to install it.")
        }
        return component == .feelings ? text("感情モデルはまだ導入されていません。「感情モデルを取得・更新」で導入してください。", "The feeling model is not installed. Choose Download / Update Feeling Model to install it.")
            : notInstalled(helper: component != nil)
    }
    func removalTitle(helper: Bool) -> String {
        helper ? text("Neural TTS helperを削除しますか？", "Remove the Neural TTS helper?")
            : text("Castor本体を削除しますか？", "Remove the Castor app?")
    }
    func removalDetail(helper: Bool) -> String {
        helper ? text("削除するのは導入済みのNeural TTS helperです。Castor本体、モデルキャッシュ、キャラクター・会話設定は保持します。",
                      "Remove the installed Neural TTS helper. The Castor app, model cache, characters, and conversation settings are kept.")
            : text("Castor本体を削除します。キャラクター・会話設定、モデルキャッシュと別途導入したNeural TTS helperは保持します。",
                   "Remove the Castor app. Characters, conversation settings, model cache, and the separately installed Neural TTS helper are kept.")
    }
    func removed(helper: Bool) -> String {
        helper ? text("Neural TTS helperを削除しました。Castor本体、モデルキャッシュ、キャラクター・設定は保持しています。",
                      "The Neural TTS helper was removed. The Castor app, model cache, characters, and settings were kept.")
            : text("Castor本体を削除しました。キャラクター・設定、モデルキャッシュとNeural TTS helperは保持しています。",
                   "The Castor app was removed. Characters, settings, model cache, and the Neural TTS helper were kept.")
    }
    func notInstalled(helper: Bool) -> String {
        helper ? text("Neural TTS helperはまだ導入されていません。「取得・更新」で導入してください。", "The Neural TTS helper is not installed. Choose Download / Update to install it.")
            : text("Castorはまだ導入されていません。「取得・更新」で導入してください。", "Castor is not installed. Choose Download / Update to install it.")
    }
    func errorMessage(_ error: Error) -> String {
        if error is CancellationError || (error as? URLError)?.code == .cancelled {
            return text("キャンセルしました。既存アプリとデータは保持しています。", "Cancelled. Existing apps and data were kept.")
        }
        if let error = error as? DesktopInstaller.InstallError {
            switch error {
            case .noRelease:
                return text("公開された配布Releaseがまだありません。ソース公開だけではアプリを取得できません。", "No distribution release has been published yet. Publishing source code alone does not provide a downloadable app.")
            case .invalidManifest:
                return text("配布情報が不正、またはこのOS/CPU向け本体・追加helperがありません。", "The distribution information is invalid, or the app or helper is not available for this OS and CPU.")
            case .downloadFailed(let status):
                return text("取得に失敗しました（HTTP \(status)）。既存アプリとデータは保持しています。", "Download failed (HTTP \(status)). Existing apps and data were kept.")
            case .integrity:
                return text("容量またはSHA-256が一致しません。既存アプリを保持して取得を中止しました。", "The size or SHA-256 does not match. The download was stopped and the existing app was kept.")
            case .existing:
                return text("同じ版が既にあります。起動または修復を選んでください。", "This version is already installed. Choose Launch or Repair.")
            case .missingApp:
                return text("展開したアプリ本体または必要なランタイムがありません。", "The extracted app or a required runtime is missing.")
            case .busy:
                return text("別の導入・削除が処理中です。終了後にもう一度実行してください。", "Another installation or removal is in progress. Wait for it to finish, then try again.")
            }
        }
        if let error = error as? NativeInstall.AdapterError {
            switch error {
            case .unsupported:
                return text("このOS/CPUにはまだ対応する配布アプリがありません。", "No distribution app is available for this OS and CPU yet.")
            case .unpack:
                return text("ZIPの展開またはアプリの導入・起動操作に失敗しました。キャラクター・設定は保持しています。", "The ZIP could not be extracted, or a native install or launch step failed. Characters and settings were kept.")
            case .stamp:
                return text("OSのネット由来の印を設定できませんでした。導入を中止しました。", "The OS marker for a downloaded file could not be set. Installation was stopped.")
            }
        }
        if error is PackageZIP.ZIPError {
            return text("配布ZIPの形式または内容が不正です。既存アプリは変更していません。", "The distribution ZIP has an invalid format or contents. The existing app was not changed.")
        }
        if isJapanese { return error.localizedDescription }
        // Unknown OS errors can use the OS's Japanese locale. Keep diagnostic identity without
        // inserting that localized message into the English installer.
        let diagnostic = error as NSError
        return "The operation could not be completed. Characters, settings, and model cache are kept. Diagnostic: \(diagnostic.domain) (\(diagnostic.code))."
    }
}

#if os(Windows)
import Dispatch
import WinSDK
private final class SetupWork: @unchecked Sendable {
    let lock=NSLock();var result: Result<DesktopInstalledApp,Error>?
    var done: Bool { lock.lock();defer {lock.unlock()};return result != nil }
    func complete(_ value: Result<DesktopInstalledApp,Error>){lock.lock();result=value;lock.unlock()}
    func value() throws -> DesktopInstalledApp {lock.lock();defer{lock.unlock()};return try result!.get()}
}
private func setupUI() {
    let strings = SetupLocalization()
    func show(_ message: String, buttons: String? = nil) -> Int32 {
        message.withCString { title in (buttons ?? strings.close).withCString { castor_choose_option(title, $0) } }
    }
    do {
        let platform=try NativeInstall.platform
        while true {
            let options=strings.text("取得・更新\n導入済みアプリを起動\n修復（旧版を保持）\nCastor本体を削除（キャラクター・設定は保持）\nNeural TTS helperを取得・更新（任意）\nNeural TTS helperを起動\nNeural TTS helperを修復\nNeural TTS helperを削除（モデルキャッシュ保持）\nCastorの古い版を整理\nNeural TTS helperの古い版を整理\n感情モデルを取得・更新（任意）\n感情モデルを削除\nSee-throughを取得・更新（任意）\nSee-throughを修復\nSee-throughを削除\n3D化の深度を取得・更新（任意）\n3D化の深度を修復\n3D化の深度を削除\n終了",
                "Download / Update\nLaunch installed app\nRepair (keep previous version)\nRemove Castor (keep characters/settings)\nDownload / Update Neural TTS helper (optional)\nLaunch Neural TTS helper\nRepair Neural TTS helper\nRemove Neural TTS helper (keep model cache)\nClean up older Castor versions\nClean up older Neural TTS helper versions\nDownload / Update Feeling Model (optional)\nRemove Feeling Model\nDownload / Update See-through (optional)\nRepair See-through\nRemove See-through\nDownload / Update 3D Depth (optional)\nRepair 3D Depth\nRemove 3D Depth\nExit")
            let choice=strings.title.withCString { title in options.withCString {castor_choose_option(title,$0)} }
            if choice<0 {
                // Never vanish silently: say what happened and where the log is.
                SetupWindow.log("native dialog failed")
                let text=strings.text("セットアップの画面を開けませんでした。%LOCALAPPDATA%\\Castor\\Logs\\setup.log を添えて GitHub の Issues で知らせてください。",
                    "The setup window could not open. Please report it on GitHub Issues with %LOCALAPPDATA%\\Castor\\Logs\\setup.log.")
                let body=Array(text.utf16)+[0],title=Array(strings.title.utf16)+[0]
                _ = body.withUnsafeBufferPointer {b in title.withUnsafeBufferPointer {MessageBoxW(nil,b.baseAddress,$0.baseAddress,0x10)}}
                return
            }
            if choice==0 || choice==19 {return}
            // Existing app/helper actions keep their indices; the app cleanup item is not a helper.
            let component:DesktopHelperComponent?=[5,6,7,8,10].contains(choice) ? .neuralTTS
                : [11,12].contains(choice) ? .feelings
                : [13,14,15].contains(choice) ? .seeThrough
                : [16,17,18].contains(choice) ? .depth : nil
            if choice==9 || choice==10 {
                do { try NativeInstall.pruneOldVersions(component:component); _ = show(strings.cleanupFinished) }
                catch { _ = show(strings.cleanupFailed(error)) }
                continue
            }
            let root=try NativeInstall.installationRoot(component:component)
            if choice==2 || choice==6 {
                if let app=try DesktopInstaller.selected(root:root){try NativeInstall.launch(app)}
                else { _ = show(strings.notInstalled(component)) }
                continue
            }
            if choice==4 || choice==8 || choice==12 || choice==15 || choice==18 {
                let confirm=show(strings.removalTitle(component)+"\n\n"+strings.removalDetail(component),
                    buttons:strings.text("削除する\nキャンセル", "Remove\nCancel"))
                if confirm==1 {
                    let old=try DesktopInstaller.selected(root:root)
                    try DesktopInstaller.uninstall(root:root)
                    if let old {NativeInstall.removeLaunchEntry(old)}
                    _ = show(old == nil ? strings.notInstalled(component) : strings.removed(component))
                }
                continue
            }
            // 3D and its depth show the model's use restrictions before downloading.
            if component == .seeThrough || component == .depth {
                let title=component == .seeThrough ? strings.seeThroughConfirmTitle : strings.depthConfirmTitle
                let detail=component == .seeThrough ? strings.seeThroughConfirmDetail : strings.depthConfirmDetail
                guard show(title+"\n\n"+detail,buttons:strings.text("取得する\nキャンセル", "Download\nCancel"))==1 else {continue}
            }
            let repair=choice==3 || choice==7 || choice==14 || choice==17,state=SetupWork()
            let job=Task.detached {
                do {
                    let (release,manifest)=try await DesktopInstaller.latest()
                    let app=try await DesktopInstaller.install(root:root,release:release,manifest:manifest,platform:platform,
                        repair:repair,component:component,extract:{try await NativeInstall.extract($0,$1)},stamp:{try NativeInstall.stamp($0,component:component)})
                    state.complete(.success(app))
                } catch {state.complete(.failure(error))}
            }
            let progress=strings.text("対応する\(component == nil ? "アプリ" : strings.name(component))を取得・検証・導入しています。SHA-256は配布者の真正性を保証しません。OSの安全確認を解除しません。",
                "Downloading, verifying, and installing \(component == nil ? "the app" : strings.name(component)) for this system. SHA-256 does not guarantee distributor authenticity. OS security checks remain enabled.")
            let status=progress.withCString {
                castor_wait_work($0,{context in Unmanaged<SetupWork>.fromOpaque(context!).takeUnretainedValue().done ? 1 : 0},Unmanaged.passUnretained(state).toOpaque())
            }
            if status<=0 {job.cancel();continue}
            do {
                let app=try state.value()
                do {
                    try NativeInstall.createLaunchEntry(app)
                    // Cleanup is best effort and cannot turn a completed installation into a failure.
                    try? NativeInstall.pruneOldVersions(component:component)
                } catch {
                    _ = show(strings.text("ショートカットを作れませんでした。既存の同名項目は保持しています。この導入アプリの起動ボタンから\(component == nil ? "Castor" : "Neural TTS helper")を開けます。",
                        "A shortcut could not be created. An existing item with the same name was kept. Use this installer's Launch button to open \(component == nil ? "Castor" : "the Neural TTS helper")."), buttons:strings.text("続ける", "Continue"))
                }
                if component == .feelings || component == .seeThrough || component == .depth {
                    let message=component == .feelings ? strings.feelingsInstalled(app.version)
                        : component == .seeThrough ? strings.seeThroughInstalled(app.version)
                        : strings.depthInstalled(app.version)
                    _ = show(message)
                    continue
                }
                let message=component == nil
                    ? strings.text("Castor \(app.version)を導入しました。初回にはSmartScreenの確認が出る場合があります。", "Castor \(app.version) was installed. SmartScreen may show a warning on first launch.")
                    : strings.text("Neural TTS helper \(app.version)を導入しました。モデルはhelper画面で任意に取得します。初回にはSmartScreenの確認が出る場合があります。", "Neural TTS helper \(app.version) was installed. Models can optionally be downloaded from the helper UI. SmartScreen may show a warning on first launch.")
                let launch=show(message+"\n\n"+strings.cleanupPolicy, buttons:strings.text("\(component == nil ? "Castor" : "Neural TTS helper")を起動\n後で起動",
                    "Launch \(component == nil ? "Castor" : "Neural TTS helper")\nLaunch Later"))
                if launch==1 {try NativeInstall.launch(app)}
            } catch {
                _ = show(strings.errorMessage(error), buttons:strings.text("閉じる（キャラクター・設定・モデルキャッシュは保持）", "Close (characters, settings, and model cache are kept)"))
            }
        }
    } catch {_ = show(strings.errorMessage(error))}
}
private func runSetup() {
    if SetupWindow.checkOnly {_ = SetupWindow.run();exit(SetupWindow.sawReady ? 0:2)}
    if !SetupWindow.run() {SetupWindow.log("falling back to the native dialogs");setupUI()}
    exit(0)
}
@main struct CastorWindowsSetup {
    static func main() {
        // Developer-only CI check; ordinary use always opens the GUI.
        let args=Array(CommandLine.arguments.dropFirst())
        if args.count==3,args[0]=="--check-extract" {
            Task.detached {
                do {
                    let archive=URL(fileURLWithPath:args[1]),destination=URL(fileURLWithPath:args[2])
                    try PackageZIP.validate(Data(contentsOf:archive),platform:"windows_x86_64")
                    try FileManager.default.createDirectory(at:destination,withIntermediateDirectories:false)
                    try await NativeInstall.extract(archive,destination)
                    exit(0)
                } catch {fputs("Native extraction failed: \(error.localizedDescription)\n",stderr);exit(1)}
            }
            dispatchMain()
        }
        castor_set_ui_language(SettingsDisplayLanguage.systemDefault == .japanese ? 1:0)
        SetupWindow.checkOnly=args==["--check-ui"]
        // The wizard needs an STA thread (WebView2); dispatch's workers are MTA.
        // The native dialogs remain for systems without WebView2.
        if castor_start_ui_thread({ _ in runSetup() }, nil) != 1 {
            SetupWindow.log("could not start the UI thread; using a worker thread")
            DispatchQueue.global(qos:.userInteractive).async {runSetup()}
        }
        dispatchMain()
    }
}
#elseif os(macOS)
import AppKit
import SwiftUI
@MainActor final class SetupModel: ObservableObject {
    let strings = SetupLocalization()
    @Published var status=SetupLocalization().intro
    @Published var busy=false
    /// Download fraction while it is known, and "received / total MB".
    @Published var fraction: Double?
    @Published var detail: String?
    @Published var showHistory=false
    @Published var releases: [DesktopReleaseNote]?
    @Published var historyError: String?
    private var job: Task<Void,Never>?
    func loadHistory() {
        showHistory=true;releases=nil;historyError=nil
        Task {
            do { releases=try await DesktopInstaller.releaseNotes() }
            catch { historyError=strings.historyFailed }
        }
    }
    private func show(_ value: DesktopInstallProgress) {
        guard busy else { return }
        let shown=strings.progress(value)
        status=shown.text;fraction=shown.fraction;detail=shown.detail
    }
    func install(repair: Bool=false,component:DesktopHelperComponent?=nil){
        guard !busy else{return};busy=true;fraction=nil;detail=nil
        status=strings.text("\(strings.name(component))を取得・検証・導入中...", "Downloading, verifying, and installing \(strings.name(component))...")
        job=Task {
            do {
                let (release,manifest)=try await DesktopInstaller.latest()
                let app=try await DesktopInstaller.install(root:NativeInstall.installationRoot(component:component),release:release,manifest:manifest,
                    platform:NativeInstall.platform,repair:repair,component:component,extract:{try await NativeInstall.extract($0,$1)},stamp:{try NativeInstall.stamp($0,component:component)},
                    progress:{ value in Task { @MainActor in self.show(value) } })
                if component == .feelings || component == .seeThrough || component == .depth {
                    try? NativeInstall.pruneOldVersions(component:component)
                    status=component == .feelings ? strings.feelingsInstalled(app.version)
                        : component == .depth ? strings.depthInstalled(app.version) : strings.seeThroughInstalled(app.version)
                }
                else if let component {
                    do {
                        try NativeInstall.createLaunchEntry(app)
                        try? NativeInstall.pruneOldVersions(component:component)
                        status=strings.text("\(component.stem) helperを導入しました。Applicationsから起動できます。モデル取得はhelper画面で任意に行います。", "The \(component.stem) helper was installed. Launch it from Applications. Models can optionally be downloaded from the helper UI.")+"\n\n"+strings.cleanupPolicy
                    } catch {status=strings.text("Neural TTS helperは導入済みです。同名の既存アプリを保持したため入口を作れませんでした。起動ボタンで開けます。", "The Neural TTS helper was installed. A launch entry could not be created because an existing app with the same name was kept. Use the Launch button to open it.")}
                }
                else {do {try NativeInstall.createLaunchEntry(app);try? NativeInstall.pruneOldVersions(component:nil);status=strings.text("Castor \(app.version)を導入しました。ApplicationsのCastor.appから直接起動できます。", "Castor \(app.version) was installed. Open Castor.app directly from Applications.")+"\n\n"+strings.cleanupPolicy}
                catch {status=strings.text("Castor \(app.version)は導入済みです。同名の既存アプリを保持したため入口を作れませんでした。起動ボタンで開けます。", "Castor \(app.version) was installed. A launch entry could not be created because an existing app with the same name was kept. Use the Launch button to open it.")}}
            } catch {status=strings.errorMessage(error)}
            busy=false;job=nil;fraction=nil;detail=nil
        }
    }
    /// 3D shows its size and the model's use restrictions before downloading.
    func confirmSeeThroughInstall(repair: Bool = false) {
        guard !busy else { return }
        let alert = NSAlert()
        alert.messageText = strings.seeThroughConfirmTitle
        alert.informativeText = strings.seeThroughConfirmDetail
        alert.addButton(withTitle: strings.text("取得する", "Download"))
        alert.addButton(withTitle: strings.cancel)
        if alert.runModal() == .alertFirstButtonReturn { install(repair: repair, component: .seeThrough) }
    }
    /// The depth model shows its use restrictions before downloading.
    func confirmDepthInstall(repair: Bool = false) {
        guard !busy else { return }
        let alert = NSAlert()
        alert.messageText = strings.depthConfirmTitle
        alert.informativeText = strings.depthConfirmDetail
        alert.addButton(withTitle: strings.text("取得する", "Download"))
        alert.addButton(withTitle: strings.cancel)
        if alert.runModal() == .alertFirstButtonReturn { install(repair: repair, component: .depth) }
    }
    func cancel(){job?.cancel()}
    func launch(component:DesktopHelperComponent?=nil){
        do{
            // Before the first update, the selected version is still where an older Setup put it.
            let root=try NativeInstall.selectedRoot(component:component)
            if let app=try DesktopInstaller.selected(root:root){try NativeInstall.launch(app,root:root)}
            else {status=strings.notInstalled(component)}
        }catch{status=strings.errorMessage(error)}
    }
    func cleanOlderVersions(component:DesktopHelperComponent?=nil) {
        guard !busy else { return }
        do { try NativeInstall.pruneOldVersions(component:component); status=strings.cleanupFinished }
        catch { status=strings.cleanupFailed(error) }
    }
    func remove(component:DesktopHelperComponent?=nil){
        let alert=NSAlert();alert.messageText=strings.removalTitle(component);alert.informativeText=strings.removalDetail(component)
        alert.addButton(withTitle:strings.text("削除", "Remove"));alert.addButton(withTitle:strings.cancel)
        if alert.runModal() == .alertFirstButtonReturn {
            do{
                let root=try NativeInstall.selectedRoot(component:component)
                let old=try DesktopInstaller.selected(root:root)
                try DesktopInstaller.uninstall(root:root)
                if let old{NativeInstall.removeLaunchEntry(old,root:root)}
                status=old == nil ? strings.notInstalled(component) : strings.removed(component)
            }catch{status=strings.errorMessage(error)}
        }
    }
}
/// Published versions, newest first, each with its release notes.
struct ReleaseHistoryView: View {
    @ObservedObject var model: SetupModel
    var body: some View {
        VStack(alignment:.leading,spacing:12){
            Text(model.strings.historyTitle).font(.title2.bold())
            if let error=model.historyError {Text(error).foregroundStyle(.secondary)}
            else if let releases=model.releases {
                ScrollView{LazyVStack(alignment:.leading,spacing:14){
                    ForEach(Array(releases.enumerated()),id:\.element.tag_name){index,release in
                        VStack(alignment:.leading,spacing:6){
                            HStack(alignment:.firstTextBaseline){
                                Text(release.title).font(.headline)
                                Text(release.day).font(.caption).foregroundStyle(.secondary)
                                if index==0 {Text(model.strings.text("最新", "Latest")).font(.caption2.bold()).padding(.horizontal,6).padding(.vertical,1).background(.tint,in:Capsule()).foregroundStyle(.white)}
                            }
                            Text(Self.notes(release.body ?? "")).font(.callout).textSelection(.enabled)
                        }.padding(12).frame(maxWidth:.infinity,alignment:.leading).background(.quaternary.opacity(0.5),in:RoundedRectangle(cornerRadius:10))
                    }
                }}
            } else {ProgressView(model.strings.text("GitHub から読み込んでいます…", "Loading from GitHub…"))}
            HStack{Spacer();Button(model.strings.close){model.showHistory=false}.keyboardShortcut(.defaultAction)}
        }.padding(20).frame(width:560,height:520)
    }
    /// Markdown notes with inline styling; headings and bullets stay as lines.
    static func notes(_ markdown: String) -> AttributedString {
        let lines=markdown.split(separator:"\n",omittingEmptySubsequences:false).map { line -> String in
            var text=String(line)
            while text.hasPrefix("#") { text.removeFirst() }
            if text.hasPrefix("- ") || text.hasPrefix("* ") { text="・"+text.dropFirst(2) }
            return text.trimmingCharacters(in:.whitespaces)
        }
        let joined=lines.joined(separator:"\n")
        return (try? AttributedString(markdown:joined,options:.init(interpretedSyntax:.inlineOnlyPreservingWhitespace))) ?? AttributedString(joined)
    }
}
/// Opened by hand. `CastorSetupMain` starts it, or `SetupWorker` for Castor.
struct CastorSetupApp: App {
    @StateObject private var model=SetupModel()
    var body: some Scene {WindowGroup(model.strings.title) {
        ScrollView{VStack(alignment:.leading,spacing:16){
            Text("Castor").font(.largeTitle.bold());Text(model.status).textSelection(.enabled)
            Text(model.strings.securityNotice).font(.caption).foregroundStyle(.secondary)
            Text(model.strings.macFirstLaunch).font(.caption).foregroundStyle(.secondary).textSelection(.enabled)
            if model.busy {
                if let fraction=model.fraction {ProgressView(value:fraction)} else {ProgressView()}
                if let detail=model.detail {Text(detail).font(.caption.monospacedDigit()).foregroundStyle(.secondary)}
                Button(model.strings.cancel){model.cancel()}
            }
            else {HStack{Button(model.strings.text("取得・更新", "Download / Update")){model.install()};Button(model.strings.text("起動", "Launch")){model.launch()};Button(model.strings.text("修復", "Repair")){model.install(repair:true)};Button(model.strings.text("アプリを削除", "Remove App")){model.remove()}}
                HStack{Button(model.strings.cleanupButton){model.cleanOlderVersions()};Button(model.strings.historyTitle){model.loadHistory()}}
                Divider()
                Text(model.strings.text("任意のNeural TTS helper。モデルはhelper画面で別途取得します。Pythonの手動導入は不要です。必要な場合だけ取得してください。", "Optional Neural TTS helper. Download models separately from the helper UI. No manual Python installation is required. Distribution candidates are still being validated."))
                    .font(.caption).foregroundStyle(.secondary)
                HStack{Button(model.strings.text("Neural TTSを取得・更新", "Download / Update Neural TTS")){model.install(component:.neuralTTS)};Button(model.strings.text("起動", "Launch")){model.launch(component:.neuralTTS)};Button(model.strings.text("修復", "Repair")){model.install(repair:true,component:.neuralTTS)};Button(model.strings.text("削除", "Remove")){model.remove(component:.neuralTTS)}}
                Button(model.strings.cleanupButton){model.cleanOlderVersions(component:.neuralTTS)}
                Divider()
                Text(model.strings.feelingsDescription).font(.caption).foregroundStyle(.secondary)
                HStack{Button(model.strings.text("感情モデルを取得・更新", "Download / Update Feeling Model")){model.install(component:.feelings)};Button(model.strings.text("修復", "Repair")){model.install(repair:true,component:.feelings)};Button(model.strings.text("削除", "Remove")){model.remove(component:.feelings)}}
                Divider()
                Text(model.strings.seeThroughDescription).font(.caption).foregroundStyle(.secondary)
                HStack{Button(model.strings.text("See-throughを取得・更新", "Download / Update See-through")){model.confirmSeeThroughInstall()};Button(model.strings.text("修復", "Repair")){model.confirmSeeThroughInstall(repair:true)};Button(model.strings.text("削除", "Remove")){model.remove(component:.seeThrough)}}
                Text(model.strings.depthDescription).font(.caption).foregroundStyle(.secondary)
                HStack{Button(model.strings.text("深度を取得・更新", "Download / Update Depth")){model.confirmDepthInstall()};Button(model.strings.text("修復", "Repair")){model.confirmDepthInstall(repair:true)};Button(model.strings.text("削除", "Remove")){model.remove(component:.depth)}}
            }
        }.fixedSize(horizontal:false,vertical:true).padding(24).frame(width:570)}.frame(width:570,height:680).environment(\.locale,Locale(identifier:model.strings.language.rawValue))
            .sheet(isPresented:$model.showHistory){ReleaseHistoryView(model:model)}
            .onAppear{NSApplication.shared.setActivationPolicy(.regular);NSApplication.shared.activate(ignoringOtherApps:true)}
    }.windowResizability(.contentSize)}
}
#else
@main struct UnsupportedSetup { static func main() { print(SetupLocalization().text("CastorSetupはMacとWindowsに対応しています。", "CastorSetup supports Mac and Windows.")) } }
#endif
