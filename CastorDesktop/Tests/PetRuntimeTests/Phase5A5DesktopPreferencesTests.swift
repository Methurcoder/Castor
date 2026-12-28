import ArilsCore
import ArilsPlayer
import Foundation
@testable import PetRuntime
import Testing

private func freshPreferencesRoot(_ label: String) throws -> URL {
    let root = FileManager.default.temporaryDirectory
        .appendingPathComponent("castor-phase5-preferences-\(label)-\(UUID().uuidString)", isDirectory: true)
    try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    return root
}

private func preferenceTree(_ root: URL) -> [String] {
    ((try? FileManager.default.subpathsOfDirectory(atPath: root.path)) ?? []).map { path in
        guard path.hasPrefix("PreferenceHistory/Preferences-"), path.hasSuffix(".json") else { return path }
        return "PreferenceHistory/Preferences-*.json"
    }.sorted()
}

private func errorKind(_ error: Error) -> String {
    if error is DecodingError { return "decoding" }
    if type(of: error) is NSError.Type {
        let ns = error as NSError
        return "\(ns.domain) \(ns.code)"
    }
    return String(describing: type(of: error))
}

@Test func desktopPreferencesRustMatchesSwiftForFixedDocuments() throws {
    let documents = [
        "{}",
        #"{"personality":"friendly","lmStudioModel":"my-model"}"#,
        #"{"naturalFaceMotion":false,"naturalFaceMotionOffered":true}"#,
        #"{"naturalFaceMotion2":false}"#,
        #"{"displayLanguage":"ja","selectedBrain":"claudeCode","externalBrain":"local","provider":"ollama","evasionStyle":"robot","qualityPresentationMode":"threeD"}"#,
        #"{"petOpacity":0.35,"scale":2.5,"neuralSpeed":1.25,"positionX":-1920,"positionY":12}"#,
        #"{"petOpacity":null,"scale":null,"positionX":null,"qualityPresentationMode":null,"displayLanguage":null}"#,
        #"{"lmStudioEndpoint":"http://127.0.0.1:1234","ollamaEndpoint":"https://[::1]:5000","codexEndpoint":"wss://localhost:1","claudeEndpoint":"http://127.0.0.1:4510/","neuralEndpoint":"http://localhost:9/v1/audio/speech"}"#,
        #"{"workspacePath":"a/b","neuralInstruction":"x\ny","personality":"か\u3099"}"#,
        #"{"personality":"first","personality":"second","futureSetting":123}"#,
        #"{"personality":"trailing",}"#,
        "\u{feff}" + #"{"personality":"bom"}"#,
        // Invalid shapes, values and endpoints.
        "[]",
        "null",
        "not json",
        #"{"scale":0.4}"#,
        #"{"scale":3.1}"#,
        #"{"scale":true}"#,
        #"{"petOpacity":0.19}"#,
        #"{"petOpacity":1.01}"#,
        #"{"personality":42}"#,
        #"{"selectedBrain":"other"}"#,
        #"{"qualityPresentationMode":"automatic"}"#,
        #"{"positionX":2147483648}"#,
        #"{"positionX":1.5}"#,
        #"{"lmStudioEndpoint":"http://example.com"}"#,
        #"{"lmStudioEndpoint":"http://127.0.0.1:0"}"#,
        #"{"lmStudioEndpoint":"HTTP://127.0.0.1"}"#,
        #"{"lmStudioEndpoint":"http://u:p@127.0.0.1"}"#,
        #"{"ollamaEndpoint":"http://127.0.0.1/?q"}"#,
        #"{"codexEndpoint":"ws://example.com"}"#,
        #"{"codexEndpoint":"http://127.0.0.1:1"}"#,
        #"{"claudeEndpoint":"http://127.0.0.1:4510/x"}"#,
        #"{"neuralEndpoint":"http://127.0.0.1:8000/audio"}"#,
        #"{"neuralEndpoint":"bad url"}"#,
        #"{"neuralEndpoint":"http://127.0.0.1:8000/v1/audio/speech"}"#,
    ]
    for (index, document) in documents.enumerated() {
        let swiftRoot = try freshPreferencesRoot("swift-\(index)")
        let rustRoot = try freshPreferencesRoot("rust-\(index)")
        defer {
            try? FileManager.default.removeItem(at: swiftRoot)
            try? FileManager.default.removeItem(at: rustRoot)
        }
        let data = Data(document.utf8)
        try data.write(to: swiftRoot.appendingPathComponent("Preferences.json"))
        try data.write(to: rustRoot.appendingPathComponent("Preferences.json"))
        let swiftStore = DesktopPreferenceStore(root: swiftRoot)
        let rustStore = DesktopPreferenceStore(root: rustRoot)
        let swiftResult = Result { try swiftStore.load(backend: .swift) }
        let rustResult = Result { try rustStore.load(backend: .rust) }
        switch (swiftResult, rustResult) {
        case let (.success(swift), .success(rust)):
            #expect(swift == rust, "document \(index)")
            var changed = swift
            changed.personality = "changed \(index)"
            changed.naturalFaceMotion.toggle()
            changed.petOpacity = 0.35
            changed.scale = 1.5
            changed.positionX = -1920
            let swiftSave = Result { try swiftStore.save(changed, backend: .swift) }
            let rustSave = Result { try rustStore.save(changed, backend: .rust) }
            switch (swiftSave, rustSave) {
            case (.success, .success):
                let swiftAfter = try Data(contentsOf: swiftRoot.appendingPathComponent("Preferences.json"))
                let rustAfter = try Data(contentsOf: rustRoot.appendingPathComponent("Preferences.json"))
                #expect(try JSONDecoder().decode(DesktopPreferences.self, from: swiftAfter) == changed)
                #expect(try JSONDecoder().decode(DesktopPreferences.self, from: rustAfter) == changed)
                let object = try #require(JSONSerialization.jsonObject(with: rustAfter) as? [String: Any])
                #expect(object["naturalFaceMotion2"] as? Bool == changed.naturalFaceMotion)
                #expect(object["naturalFaceMotion"] == nil)
                #expect(preferenceTree(swiftRoot) == preferenceTree(rustRoot))
                let backups = try FileManager.default.contentsOfDirectory(
                    at: rustRoot.appendingPathComponent("PreferenceHistory"), includingPropertiesForKeys: nil)
                #expect(backups.count == 1)
                #expect(try Data(contentsOf: backups[0]) == data)
                // Both implementations can read each other's written file.
                #expect(try DesktopPreferenceStore(root: rustRoot).load(backend: .swift) == changed)
                #expect(try DesktopPreferenceStore(root: swiftRoot).load(backend: .rust) == changed)
            case let (.failure(a), .failure(b)):
                #expect(errorKind(a) == errorKind(b), "save document \(index)")
                #expect(try Data(contentsOf: swiftRoot.appendingPathComponent("Preferences.json")) == data)
                #expect(try Data(contentsOf: rustRoot.appendingPathComponent("Preferences.json")) == data)
                #expect(preferenceTree(swiftRoot) == ["Preferences.json"])
                #expect(preferenceTree(rustRoot) == ["Preferences.json"])
            default:
                Issue.record("save result mismatch for document \(index)")
            }
        case let (.failure(a), .failure(b)):
            #expect(errorKind(a) == errorKind(b), "document \(index)")
            #expect(try Data(contentsOf: rustRoot.appendingPathComponent("Preferences.json")) == data)
            #expect(preferenceTree(rustRoot) == ["Preferences.json"])
        default:
            Issue.record("load result mismatch for document \(index)")
        }
    }
}

@Test func desktopPreferencesCountsCharacterLimitsLikeSwift() throws {
    let family = "👨‍👩‍👧"
    let combined = "か\u{3099}"
    let cases: [(String, Bool)] = [
        (#"{"personality":""# + String(repeating: family, count: 8000) + #""}"#, true),
        (#"{"personality":""# + String(repeating: family, count: 8001) + #""}"#, false),
        (#"{"neuralInstruction":""# + String(repeating: combined, count: 4000) + #""}"#, true),
        (#"{"neuralInstruction":""# + String(repeating: combined, count: 4001) + #""}"#, false),
        (#"{"neuralModel":""# + String(repeating: family, count: 1024) + #""}"#, true),
        (#"{"neuralModel":""# + String(repeating: family, count: 1025) + #""}"#, false),
        (#"{"neuralVoice":""# + String(repeating: family, count: 256) + #""}"#, true),
        (#"{"neuralVoice":""# + String(repeating: family, count: 257) + #""}"#, false),
        (#"{"neuralLanguage":""# + String(repeating: family, count: 32) + #""}"#, true),
        (#"{"neuralLanguage":""# + String(repeating: family, count: 33) + #""}"#, false),
    ]
    for (index, item) in cases.enumerated() {
        let swiftRoot = try freshPreferencesRoot("char-swift-\(index)")
        let rustRoot = try freshPreferencesRoot("char-rust-\(index)")
        defer {
            try? FileManager.default.removeItem(at: swiftRoot)
            try? FileManager.default.removeItem(at: rustRoot)
        }
        let data = Data(item.0.utf8)
        try data.write(to: swiftRoot.appendingPathComponent("Preferences.json"))
        try data.write(to: rustRoot.appendingPathComponent("Preferences.json"))
        let swiftOK = (try? DesktopPreferenceStore(root: swiftRoot).load(backend: .swift)) != nil
        let rustOK = (try? DesktopPreferenceStore(root: rustRoot).load(backend: .rust)) != nil
        #expect(swiftOK == item.1, "case \(index) swift")
        #expect(rustOK == item.1, "case \(index) rust")
        #expect(swiftOK == rustOK, "case \(index)")
    }
}

#if CASTOR_RUST_CORE
private func preferencesCapture(_ body: () throws -> Void) rethrows -> (rust: Int, fallback: Int) {
    RustCoreActivity.beginThreadCapture()
    defer { RustCoreActivity.endThreadCapture() }
    try body()
    return RustCoreActivity.threadCounts(.desktopPreferences)
}

@Test func desktopPreferencesRecordsRustOnceAndInvalidInputsDoNotFallback() throws {
    let root = try freshPreferencesRoot("counts")
    defer { try? FileManager.default.removeItem(at: root) }
    let store = DesktopPreferenceStore(root: root)
    let file = root.appendingPathComponent("Preferences.json")
    let valid = Data(#"{"personality":"hello","scale":1.5,"naturalFaceMotion2":false}"#.utf8)
    try valid.write(to: file)
    var loaded: DesktopPreferences?
    let readCounts = try preferencesCapture {
        loaded = try store.load(backend: .rust)
    }
    #expect(loaded?.personality == "hello")
    #expect(loaded?.naturalFaceMotion == false)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(readCounts.rust == 1 && readCounts.fallback == 0, "\(readCounts)")
    #endif
    var changed = try #require(loaded)
    changed.petOpacity = 0.35
    let saveCounts = try preferencesCapture {
        try store.save(changed, backend: .rust)
    }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(saveCounts.rust == 1 && saveCounts.fallback == 0, "\(saveCounts)")
    #endif

    // Invalid preferences match Swift's error without counting a fallback.
    let broken = Data(#"{"scale":1e100}"#.utf8)
    try broken.write(to: file)
    let invalidRead = try preferencesCapture {
        #expect(throws: (any Error).self) { _ = try store.load(backend: .rust) }
    }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(invalidRead.rust == 0 && invalidRead.fallback == 0, "\(invalidRead)")
    #endif
    #expect(try Data(contentsOf: file) == broken)
    var invalidPreferences = changed
    invalidPreferences.scale = 1e100
    let invalidSave = try preferencesCapture {
        #expect(throws: (any Error).self) { try store.save(invalidPreferences, backend: .rust) }
    }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(invalidSave.rust == 0 && invalidSave.fallback == 0, "\(invalidSave)")
    #endif
    #expect(try Data(contentsOf: file) == broken)

    // A valid file over the 4 MiB Rust input limit falls back once to Swift.
    var huge = DesktopPreferences()
    huge.workspacePath = String(repeating: "a", count: 4 * 1024 * 1024)
    let hugeRoot = try freshPreferencesRoot("huge")
    defer { try? FileManager.default.removeItem(at: hugeRoot) }
    let hugeStore = DesktopPreferenceStore(root: hugeRoot)
    var saved: DesktopPreferences?
    let hugeSave = try preferencesCapture {
        try hugeStore.save(huge, backend: .rust)
        saved = try hugeStore.load(backend: .swift)
    }
    #expect(saved?.workspacePath == huge.workspacePath)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(hugeSave.rust == 0 && hugeSave.fallback == 1, "\(hugeSave)")
    #endif
    var reloadedHuge: DesktopPreferences?
    let hugeLoad = try preferencesCapture {
        reloadedHuge = try hugeStore.load(backend: .rust)
    }
    #expect(reloadedHuge?.workspacePath == huge.workspacePath)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(hugeLoad.rust == 0 && hugeLoad.fallback == 1, "\(hugeLoad)")
    #endif
}
#endif

#if DEBUG && CASTOR_RUST_CORE
@Test func desktopPreferencesHookFallsBackOnceAtSelectedCallIndex() throws {
    defer { RustPhase5TestHooks.clear(.desktopPreferences) }
    let root = try freshPreferencesRoot("hook")
    defer { try? FileManager.default.removeItem(at: root) }
    let store = DesktopPreferenceStore(root: root)
    let file = root.appendingPathComponent("Preferences.json")
    var original = DesktopPreferences()
    original.personality = "original"
    try store.save(original, backend: .swift)
    let originalData = try Data(contentsOf: file)

    RustPhase5TestHooks.failNext(.desktopPreferences)
    var loaded: DesktopPreferences?
    let failed = try preferencesCapture {
        loaded = try store.load(backend: .rust)
    }
    #expect(loaded?.personality == "original")
    #expect(preferenceTree(root) == ["Preferences.json"])
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(failed.rust == 0 && failed.fallback == 1, "\(failed)")
    #endif

    RustPhase5TestHooks.failNext(.desktopPreferences)
    var changed = original
    changed.personality = "changed"
    let failedSave = try preferencesCapture {
        try store.save(changed, backend: .rust)
    }
    #expect(try Data(contentsOf: file) != originalData)
    #expect(try store.load(backend: .swift) == changed)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(failedSave.rust == 0 && failedSave.fallback == 1, "\(failedSave)")
    #endif

    RustPhase5TestHooks.failNext(.desktopPreferences, after: 1)
    var passed: DesktopPreferences?
    let first = try preferencesCapture {
        passed = try store.load(backend: .rust)
    }
    #expect(passed == changed)
    #expect(first.rust == 1 && first.fallback == 0, "\(first)")
    var third: DesktopPreferences?
    let tripped = try preferencesCapture {
        third = try store.load(backend: .rust)
    }
    #expect(third == changed)
    #expect(tripped.rust == 0 && tripped.fallback == 1, "\(tripped)")

    // A Swift-backend call leaves the hook armed for the next Rust call.
    RustPhase5TestHooks.failNext(.desktopPreferences)
    let swiftCounts = try preferencesCapture {
        _ = try store.load(backend: .swift)
    }
    #expect(swiftCounts.rust == 0 && swiftCounts.fallback == 0, "\(swiftCounts)")
    let armed = try preferencesCapture {
        _ = try store.load(backend: .rust)
    }
    #expect(armed.rust == 0 && armed.fallback == 1, "\(armed)")
}
#endif
