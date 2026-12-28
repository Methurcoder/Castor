#if os(Windows)
import CastorCore
import CDesktopUI
import Foundation
import PetRuntime
import WinSDK

/// The Mac-style creation window: the page in UI/ on WebView2, with this
/// controller doing the work. Page messages are queued and handled from a
/// thread timer on the native thread, never inside WebView2's own event
/// handlers, so native dialogs (file picker, AI provider choice) can nest.
/// Model work runs off the UI thread; results come back through the queue.
final class CreationWindow {
    private final class Box<T>: @unchecked Sendable {
        let value: T
        init(_ value: T) { self.value = value }
    }

    private static var current: CreationWindow?
    static var isOpen: Bool { current != nil }

    private static let lock = NSLock()
    private static var queue: [(token: Int, work: () -> Void)] = []
    private static var draining = false
    private static var lastToken = 0

    /// Identifies this window instance; queued work from a closed window must
    /// not be delivered to the next one. Never 0, because it also travels
    /// through the C callback's context pointer. Windows are only created on
    /// the native thread.
    private let token: Int = {
        CreationWindow.lastToken += 1
        return CreationWindow.lastToken
    }()
    private var language: SettingsDisplayLanguage
    private let onCreated: (PetAsset) -> Void
    private let onSettings: () -> SettingsDisplayLanguage?
    private let onUnavailable: () -> Void
    /// The settings page reads and stores the same preferences as the pet.
    private let currentPreferences: () -> DesktopPreferences
    private let applyPreferences: (DesktopPreferences) throws -> Void
    private var sources: [String] = []
    private var initialView: String?
    private var prepared: PreparedPortableRig?
    /// The imported image's file name, offered as the new pet's name.
    private var sourceName: String?
    private var task: Task<Void, Never>?
    private var generation = 0
    private var timer: UINT_PTR = 0

    private init(language: SettingsDisplayLanguage, onCreated: @escaping (PetAsset) -> Void,
                 onSettings: @escaping () -> SettingsDisplayLanguage?, onUnavailable: @escaping () -> Void,
                 currentPreferences: @escaping () -> DesktopPreferences, applyPreferences: @escaping (DesktopPreferences) throws -> Void) {
        self.language = language
        self.onCreated = onCreated
        self.onSettings = onSettings
        self.onUnavailable = onUnavailable
        self.currentPreferences = currentPreferences
        self.applyPreferences = applyPreferences
    }

    /// Shows the window, or brings an open one forward. False when WebView2 or
    /// the page files are missing; callers then use the native dialogs.
    /// `onUnavailable` covers WebView2 failing after the window appeared.
    /// `view: "library"` opens on My Pets instead of creation.
    static func open(language: SettingsDisplayLanguage, view: String? = nil, onCreated: @escaping (PetAsset) -> Void,
                     onSettings: @escaping () -> SettingsDisplayLanguage?, onUnavailable: @escaping () -> Void,
                     currentPreferences: @escaping () -> DesktopPreferences,
                     applyPreferences: @escaping (DesktopPreferences) throws -> Void) -> Bool {
        if let window = current {
            if view == "library" { window.post(["type": "showLibrary"]) }
            if view == "settings" || view == "voice" { window.post(["type": "showSettings", "page": view == "voice" ? "voice" : NSNull()]) }
            return castor_webview_open("Castor", "", "", 0, 0, 1, nil, nil) == 1
        }
        guard let ui = uiFolder, let root = try? WindowsRiggingFlow.directory else { return false }
        let data = root.appendingPathComponent("WebView2", isDirectory: true)
        try? FileManager.default.createDirectory(at: data, withIntermediateDirectories: true)
        let window = CreationWindow(language: language, onCreated: onCreated, onSettings: onSettings, onUnavailable: onUnavailable,
                                    currentPreferences: currentPreferences, applyPreferences: applyPreferences)
        window.initialView = view
        current = window
        // A C callback cannot capture, so the token goes in as the context value;
        // it is a number and is never dereferenced.
        let status = castor_webview_open("Castor", nativePath(ui), nativePath(data), 1180, 800, castor_system_dark(), { json, context in
            guard let json, let data = String(cString: json).data(using: .utf8),
                  let message = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] else { return }
            CreationWindow.enqueue(Int(bitPattern: context)) { CreationWindow.current?.handle(message) }
        }, UnsafeMutableRawPointer(bitPattern: window.token))
        guard status == 1 else { current = nil; return false }
        window.timer = SetTimer(nil, 0, 40, { _, _, _, _ in CreationWindow.drain() })
        return true
    }

    /// The page ships as a UI folder beside the executable; development
    /// builds also find SwiftPM's copy in the resource bundle.
    private static var uiFolder: URL? {
        guard let folder = Bundle.main.executableURL?.deletingLastPathComponent() else { return nil }
        return [folder.appendingPathComponent("UI"), folder.appendingPathComponent("CastorDesktop_CastorPet.resources/UI")]
            .first { FileManager.default.fileExists(atPath: $0.appendingPathComponent("index.html").path) }
    }

    private static func nativePath(_ url: URL) -> String {
        url.withUnsafeFileSystemRepresentation { $0.map { String(cString: $0) } } ?? url.path
    }

    private static func enqueue(_ token: Int, _ work: @escaping () -> Void) {
        lock.lock(); queue.append((token, work)); lock.unlock()
    }

    private static func drain() {
        guard !draining else { return }
        draining = true
        defer { draining = false }
        if let window = current, castor_webview_state() == -1 {
            window.finish()
            castor_webview_close()
            window.onUnavailable()
            return
        }
        while true {
            lock.lock(); let items = queue; queue.removeAll(); lock.unlock()
            if items.isEmpty { return }
            for item in items {
                // Drop work queued by a closed window, such as its late "closed".
                guard let window = current, window.token == item.token else { continue }
                item.work()
            }
        }
    }

    private func finish() {
        task?.cancel(); task = nil; generation += 1
        let token = self.token
        CreationWindow.lock.withLock { CreationWindow.queue.removeAll { $0.token == token } }
        if timer != 0 { _ = KillTimer(nil, timer); timer = 0 }
        if CreationWindow.current === self { CreationWindow.current = nil }
    }

    // MARK: Page messages

    private func handle(_ message: [String: Any]) {
        switch message["type"] as? String {
        case "ready":
            sources = message["sources"] as? [String] ?? []
            sendInit()
        case "openImage":
            guard task == nil else { return }
            do {
                if let url = try WindowsRiggingFlow.choose(kind: "image") {
                    sourceName = url.deletingPathExtension().lastPathComponent
                    analyse(try Data(contentsOf: url))
                }
            }
            catch { fail(error) }
        case "openImageData":
            guard task == nil, let text = message["data"] as? String, let comma = text.firstIndex(of: ","),
                  let data = Data(base64Encoded: String(text[text.index(after: comma)...])) else { return }
            sourceName = (message["name"] as? String).map { URL(fileURLWithPath: $0).deletingPathExtension().lastPathComponent }
            analyse(data)
        case "save": save(message["markers"], repair: message["repair"] as? String)
        case "newPet":
            guard task == nil else { return }
            prepared = nil
        case "cancel":
            task?.cancel(); task = nil; generation += 1
            post(["type": "idle"])
        case "voice", "settings":
            if let updated = onSettings() { language = updated; sendInit() }
        case "aiSetup": suggest()
        case "library": sendLibrary()
        case "selectPet": selectPet(message["id"])
        case "deletePet": deletePet(message["id"])
        case "settingsLoad": sendSettings(type: "settings")
        case "settingsSave": saveSettings(message["prefs"])
        case "loadModels": loadModels(message["prefs"])
        case "voiceAction": voiceAction(message["action"] as? String, message["prefs"])
        case "renamePet":
            guard let library, let file = libraryFile(message["id"]) else { return }
            do { try library.setName(message["name"] as? String ?? "", for: file); sendLibrary() } catch { fail(error) }
        case "closed": finish()
        default: break
        }
    }

    private func say(_ japanese: String, _ english: String) -> String { language == .japanese ? japanese : english }

    private func sendInit() {
        var strings: [String: String] = [:]
        for source in sources {
            let label = CastorAppStrings.label(source, language: language)
            if label != source { strings[source] = label }
        }
        var message: [String: Any] = ["type": "init", "language": language == .japanese ? "ja" : "en", "strings": strings]
        if let view = initialView { message["view"] = view; initialView = nil }
        post(message)
    }

    private func post(_ message: [String: Any]) {
        guard let data = try? JSONSerialization.data(withJSONObject: message),
              let text = String(data: data, encoding: .utf8) else { return }
        _ = castor_webview_post(text)
    }

    private func fail(_ error: Error) {
        if error is CancellationError { post(["type": "idle"]); return }
        post(["type": "error", "message": CastorAppStrings.label(error.localizedDescription, language: language)])
    }

    /// Runs `operation` off the UI thread behind the page's busy overlay. A
    /// cancelled or superseded run never reaches `completion`.
    private func run<T>(_ busyText: String, _ operation: @escaping @Sendable () async throws -> T,
                        completion: @escaping (Result<T, Error>) -> Void) {
        generation += 1
        let ticket = generation
        let token = self.token
        post(["type": "busy", "text": busyText])
        let done = Box(completion)
        task = Task.detached(priority: .userInitiated) {
            let result: Result<T, Error>
            do { result = .success(try await operation()) } catch { result = .failure(error) }
            let boxed = Box(result)
            CreationWindow.enqueue(token) {
                guard let window = CreationWindow.current, window.token == token, window.generation == ticket else { return }
                window.task = nil
                done.value(boxed.value)
            }
        }
    }

    // MARK: Rigging

    private func analyse(_ data: Data, selecting candidate: Int? = nil) {
        let source: PortableRigImage
        do { source = try PortableRigImage(data: data) } catch { fail(error); return }
        run(say("キャラクターを切り抜いて、顔の位置を推定しています…", "Cutting out the character and finding the face…"), {
            let prepared = try await LayeredRigging.prepare(source, selecting: candidate)
            return (prepared, LayeredRigging.previewPNG(prepared).base64EncodedString())
        }) { [self] result in
            switch result {
            case .success(let (prepared, png)):
                show(prepared, png: png)
            case .failure(let error):
                guard case .selectSubject(let candidates)? = error as? LayeredRigging.RigError else { fail(error); return }
                post(["type": "idle"])
                let items = candidates.map { candidate -> String in
                    let r = candidate.normalizedBounds
                    return say("キャラクター \(candidate.id + 1) — X \(Int(r.minX * 100))%、Y \(Int(r.minY * 100))%、幅 \(Int(r.width * 100))%、高さ \(Int(r.height * 100))%",
                               "Character \(candidate.id + 1) — X \(Int(r.minX * 100))%, Y \(Int(r.minY * 100))%, width \(Int(r.width * 100))%, height \(Int(r.height * 100))%")
                }
                do {
                    if let index = try WindowsRiggingFlow.option(title: say("Castor - 作成するキャラクターを選択", "Castor - Choose the character"), items: items) {
                        analyse(data, selecting: candidates[index].id)
                    }
                } catch { fail(error) }
            }
        }
    }

    private func show(_ prepared: PreparedPortableRig, png: String) {
        self.prepared = prepared
        let label = prepared.face.sourceLabel
        let estimator = label == OnnxAnimeFaceEstimator.sourceLabel ? "model" : label.hasPrefix("Template") ? "template" : "heuristic"
        post(["type": "prepared", "image": "data:image/png;base64," + png,
              "width": prepared.source.width, "height": prepared.source.height,
              "markers": json(LayeredRigging.markers(prepared.face.layout)), "estimator": estimator,
              "parts": PortablePartRepair.isAvailable,
              "warnings": prepared.warnings.map { CastorAppStrings.label($0, language: language) }])
    }

    private func json(_ layout: PortableFaceLayout) -> [String: [Double]] {
        func values(_ rect: CGRect) -> [Double] { [Double(rect.minX), Double(rect.minY), Double(rect.width), Double(rect.height)] }
        return ["head": values(layout.head), "eyeLeft": values(layout.eyeLeft),
                "eyeRight": values(layout.eyeRight), "mouth": values(layout.mouth)]
    }

    private func layout(from value: Any?) -> PortableFaceLayout? {
        guard let markers = value as? [String: Any] else { return nil }
        func rect(_ key: String) -> CGRect? {
            guard let items = markers[key] as? [Any], items.count == 4 else { return nil }
            let n = items.compactMap { ($0 as? Double) ?? ($0 as? Int).map(Double.init) ?? ($0 as? NSNumber)?.doubleValue }
            guard n.count == 4, n.allSatisfy(\.isFinite) else { return nil }
            return CGRect(x: n[0], y: n[1], width: n[2], height: n[3])
        }
        guard let head = rect("head"), let eyeLeft = rect("eyeLeft"), let eyeRight = rect("eyeRight"),
              let mouth = rect("mouth") else { return nil }
        return PortableFaceLayout(head: head, eyeLeft: eyeLeft, eyeRight: eyeRight, mouth: mouth)
    }

    private func save(_ value: Any?, repair requested: String? = nil) {
        guard task == nil, let prepared else { return }
        guard let markers = layout(from: value) else {
            fail(PortableRigImage.ImageError.invalidMarkers)
            return
        }
        do { try markers.validate(width: prepared.source.width, height: prepared.source.height) }
        catch { fail(error); return }
        let name = sourceName
        let repair: LayeredRigging.HiddenRepair = requested == "seeThrough" && PortablePartRepair.isAvailable
            ? .seeThrough : .standard
        let text = repair == .seeThrough
            ? say("絵を部位に分けて、奥行きをつけています…", "Splitting the drawing into parts and adding depth…")
            : say("頭・体・目・口のレイヤーと可動範囲を作成しています…", "Building the head, body, eye and mouth layers…")
        run(text, {
            try Task.checkCancellation()
            let asset = PetAsset.standard(try LayeredRigging.build(prepared, markers: markers, repair: repair))
            try Task.checkCancellation()
            let data = try LayeredRigging.savedPetData(source: prepared.source, asset: asset)
            try Task.checkCancellation()
            _ = try PortablePetLibrary(root: WindowsRiggingFlow.directory).saveNew(data, name: name)
            return asset
        }) { [self] result in
            switch result {
            case .success(let asset):
                onCreated(asset)
                post(["type": "saved", "message": say("キャラクターを保存して、デスクトップに表示しました。", "The character was saved and shown on the desktop.")])
                sendLibrary()
            case .failure(let error):
                fail(error)
            }
        }
    }

    // MARK: Settings

    private func preferencesObject(_ preferences: DesktopPreferences) throws -> Any {
        try JSONSerialization.jsonObject(with: JSONEncoder().encode(preferences))
    }

    /// Decodes the page's copy with the store's own rules; unknown or missing keys keep their defaults.
    private func decodePreferences(_ value: Any?) throws -> DesktopPreferences {
        guard let value, JSONSerialization.isValidJSONObject(value) else { throw DesktopPreferenceStore.StoreError.invalidPreferences }
        return try JSONDecoder().decode(DesktopPreferences.self, from: JSONSerialization.data(withJSONObject: value))
    }

    private func sendSettings(type: String) {
        do {
            var message: [String: Any] = ["type": type, "prefs": try preferencesObject(currentPreferences())]
            if type == "settings" {
                message["voices"] = ((try? WindowsVoiceFlow.voices()) ?? []).map { ["id": $0.id, "name": $0.name] }
                if let version = WindowsRiggingFlow.installedVersion() { message["version"] = version }
            }
            post(message)
        } catch { fail(error) }
    }

    private func saveSettings(_ value: Any?) {
        do {
            let updated = try decodePreferences(value)
            // The same checks the native settings applied before storing.
            _ = try DesktopConversation.endpoint(updated.lmStudioEndpoint)
            _ = try DesktopConversation.endpoint(updated.ollamaEndpoint)
            guard let neural = URL(string: updated.neuralEndpoint), (0.5...2).contains(updated.neuralSpeed) else {
                throw DesktopPreferenceStore.StoreError.invalidPreferences
            }
            _ = try NeuralSpeechTransport(endpoint: neural)
            try applyPreferences(updated)
            if updated.displayLanguage != language {
                language = updated.displayLanguage
                sendInit()
            }
            sendSettings(type: "settingsSaved")
        } catch { fail(error) }
    }

    private func loadModels(_ value: Any?) {
        guard task == nil, let preferences = try? decodePreferences(value) else { return }
        let small = CastorSettingsStrings.text("desktop.settings.models.small_suffix", language: language)
        run(say("モデル一覧を読み込んでいます…", "Loading models…"), { try await DesktopConversation.models(preferences: preferences) }) { [self] result in
            switch result {
            case .success(let models):
                post(["type": "idle"])
                post(["type": "models", "items": models.map { model -> [String: Any] in
                    ["name": model.name, "label": model.name + (model.parameterSizeLabel.map { " (\($0))" } ?? "") + (model.isSmallModel ? small : "")]
                }])
            case .failure(let error):
                fail(error)
            }
        }
    }

    private func voiceAction(_ action: String?, _ value: Any?) {
        do {
            switch action {
            case "prepare":
                guard task == nil, let preferences = try? decodePreferences(value), let endpoint = URL(string: preferences.neuralEndpoint) else { return }
                let transport = try NeuralSpeechTransport(endpoint: endpoint)
                run(say("音声モデルを準備しています。追加のモデルは大きい場合があります…", "Preparing the voice model. Extra models can be large…"), {
                    try await transport.preload(model: preferences.neuralModel)
                }) { [self] result in
                    if case .failure(let error) = result { fail(error); return }
                    post(["type": "idle"])
                    post(["type": "toast", "message": say("音声モデルの準備ができました。", "The voice model is ready.")])
                }
            case "openSetup", "openUpdater": try WindowsRiggingFlow.openSetup()
            case "openHelper": try WindowsRiggingFlow.startSpeechHelper()
            case "recognition": post(["type": "recognition", "text": WindowsVoiceFlow.recognitionStatus(language: language)])
            case "micPrivacy": _ = castor_open_microphone_settings()
            default: break
            }
        } catch { fail(error) }
    }

    // MARK: My Pets

    private var library: PortablePetLibrary? { (try? WindowsRiggingFlow.directory).map { PortablePetLibrary(root: $0) } }

    /// The list now; pictures follow one by one as they are drawn (cached after the first time).
    private func sendLibrary() {
        guard let library else { return }
        let entries = (try? library.entries()) ?? []
        let shown = (try? library.selectedFile())?.standardizedFileURL.path
        let dates = ISO8601DateFormatter()
        post(["type": "library", "items": entries.map { entry -> [String: Any] in
            ["id": entry.file.lastPathComponent, "created": dates.string(from: entry.created),
             "name": library.name(of: entry.file) ?? NSNull(),
             "selected": entry.file.standardizedFileURL.path == shown]
        }])
        let files = entries.map(\.file)
        let token = self.token
        Task.detached(priority: .utility) {
            for file in files {
                guard let png = try? library.thumbnail(for: file) else { continue }
                let message = Box(["type": "thumbnail", "id": file.lastPathComponent, "data": "data:image/png;base64," + png.base64EncodedString()])
                CreationWindow.enqueue(token) {
                    guard let window = CreationWindow.current, window.token == token else { return }
                    window.post(message.value)
                }
            }
        }
    }

    /// Only names the page received from `sendLibrary`, resolved inside the library folder.
    private func libraryFile(_ id: Any?) -> URL? {
        guard let id = id as? String, let library else { return nil }
        return (try? library.entries())?.first { $0.file.lastPathComponent == id }?.file
    }

    private func selectPet(_ id: Any?) {
        guard task == nil, let library, let file = libraryFile(id) else { return }
        run(say("キャラクターを読み込んでいます…", "Loading the character…"), { try PetSource.loadAsset(contentsOf: file) }) { [self] result in
            switch result {
            case .success(let asset):
                do { try library.remember(file) } catch { fail(error); return }
                onCreated(asset)
                post(["type": "idle"])
                post(["type": "toast", "message": say("デスクトップのキャラクターを入れ替えました。", "Swapped the character on your desktop.")])
                sendLibrary()
            case .failure(let error):
                fail(error)
            }
        }
    }

    private func deletePet(_ id: Any?) {
        guard task == nil, let library, let file = libraryFile(id) else { return }
        do {
            try library.remove(file) { url in
                guard CreationWindow.nativePath(url).withCString({ castor_recycle_directory($0) }) > 0 else {
                    throw CocoaError(.fileWriteUnknown)
                }
            }
            sendLibrary()
        } catch {
            fail(error)
        }
    }

    /// Optional AI marker suggestion; the result is only a proposal on the page.
    private func suggest() {
        guard task == nil else { return }
        guard let prepared else {
            post(["type": "toast", "message": say("先に画像を読み込んでください。", "Import an image first.")])
            return
        }
        let preferences = (try? DesktopPreferenceStore(root: WindowsRiggingFlow.directory).load()) ?? DesktopPreferences()
        do {
            guard let suggestion = try WindowsAIAlignmentFlow.suggest(prepared, preferences: preferences) else { return }
            post(["type": "markers", "markers": json(LayeredRigging.markers(suggestion.layout)), "note": suggestion.explanation])
        } catch { fail(error) }
    }
}
#endif
