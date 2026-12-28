import ArilsCore
import Foundation
import Testing
@testable import CastorCore

private struct ModelNameRandom {
    var state: UInt64
    init(_ seed: UInt64) { state = seed }
    mutating func next() -> UInt64 {
        state &+= 0x9E3779B97F4A7C15
        var value = state
        value = (value ^ (value >> 30)) &* 0xBF58476D1CE4E5B9
        value = (value ^ (value >> 27)) &* 0x94D049BB133111EB
        return value ^ (value >> 31)
    }
    mutating func int(_ range: ClosedRange<Int>) -> Int {
        range.lowerBound + Int(next() % UInt64(range.count))
    }
    mutating func pick<T>(_ values: [T]) -> T { values[int(0...values.count - 1)] }
}

#if CASTOR_RUST_CORE
private func modelNamesCapture(_ body: () -> Void) -> (rust: Int, fallback: Int) {
    RustCoreActivity.beginThreadCapture()
    defer { RustCoreActivity.endThreadCapture() }
    body()
    return RustCoreActivity.threadCounts(.modelNames)
}

@Test func modelNamesRustMatchesSwiftForFixedSeedInputs() {
    var generator = ModelNameRandom(0x4D4F_4445_4C4E_414D)
    let prefixes = ["qwen", "Qwen3-", "gemma ", "llama3.1:", "mixtral-8x", "モデル", "", "K", "\u{017F}", "a", ".", "_", "０", "7b."]
    let cores = ["7b", "0.5B", "70b-q4", "30B-A3B", "4bit", "1.7 b", "270m", "1T", "8X7B",
                 "3.14.1b", "7bb", "0b", "b", "１２b", "7 . 5b", "0b 7b", "9\u{3000}b",
                 "7b\n", "7bK", "7b\u{017F}", "7b１", "7B.", "999999999999999999999999999999999999999999999999999999999999999999b"]
    let suffixes = ["", "-instruct", ":latest", "_x", " ", "é", "量子化", "\u{200B}b"]
    var parameterSizes: [String?] = [nil, "7B", " 1.5B ", "unknown", "", "270M", "7b x"]
    for _ in 0..<250 {
        let name = generator.pick(prefixes) + generator.pick(cores) + generator.pick(suffixes)
        let parameterSize = generator.int(0...99) < 45 ? generator.pick(parameterSizes) : nil
        let model = OllamaModel(name: name, parameterSize: parameterSize)
        let swiftLabel = model.parameterSizeLabel(backend: .swift)
        let rustLabel = model.parameterSizeLabel(backend: .rust)
        #expect(swiftLabel == rustLabel, "label \(name) / \(parameterSize ?? "nil")")
        let swiftCount = model.parameterCountBillions(backend: .swift)
        let rustCount = model.parameterCountBillions(backend: .rust)
        #expect(swiftCount?.bitPattern == rustCount?.bitPattern, "count \(name) / \(parameterSize ?? "nil")")
        #expect(model.isSmallModel(backend: .swift) == model.isSmallModel(backend: .rust))
    }
    // Explicit ICU-sensitive cases.
    for text in ["K7B", "\u{017F}7B", "7B\u{212A}", "7B\u{017F}", "7\u{3000}B",
                 "7\u{200B}b", "0b 7b", "7 . 5b", "\u{FF10}7b", "7b\u{FF11}"] {
        let model = OllamaModel(name: text)
        #expect(model.parameterCountBillions(backend: .swift)?.bitPattern
            == model.parameterCountBillions(backend: .rust)?.bitPattern, "\(text)")
        #expect(model.parameterSizeLabel(backend: .swift) == model.parameterSizeLabel(backend: .rust))
    }
}

@Test func modelNamesRecordsSuccessOnceForEachEntry() {
    let model = OllamaModel(name: "qwen2.5:0.5b", parameterSize: "3.5B")
    var label: String?
    let labelCounts = modelNamesCapture { label = model.parameterSizeLabel(backend: .rust) }
    #expect(label == "3.5B")
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(labelCounts.rust == 1 && labelCounts.fallback == 0, "\(labelCounts)")
    #endif

    var count: Double?
    let countCounts = modelNamesCapture { count = model.parameterCountBillions(backend: .rust) }
    #expect(count == 3.5)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(countCounts.rust == 1 && countCounts.fallback == 0, "\(countCounts)")
    #endif

    var small = true
    let smallCounts = modelNamesCapture { small = model.isSmallModel(backend: .rust) }
    #expect(small)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(smallCounts.rust == 1 && smallCounts.fallback == 0, "\(smallCounts)")
    #endif

    // An entry whose parameter size is invalid still records once for the
    // whole fallback-free resolution (parameter size + name).
    let fallbackModel = OllamaModel(name: "qwen2.5:0.5b", parameterSize: "unknown")
    var resolved: Double?
    let resolvedCounts = modelNamesCapture { resolved = fallbackModel.parameterCountBillions(backend: .rust) }
    #expect(resolved == 0.5)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(resolvedCounts.rust == 1 && resolvedCounts.fallback == 0, "\(resolvedCounts)")
    #endif

    // No size found is a valid Rust result, not a fallback.
    let none = OllamaModel(name: "qwen2.5:latest")
    let noneCounts = modelNamesCapture { #expect(none.parameterCountBillions(backend: .rust) == nil) }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(noneCounts.rust == 1 && noneCounts.fallback == 0, "\(noneCounts)")
    #endif
}
#endif

#if DEBUG && CASTOR_RUST_CORE
@Test func modelNamesHookFallsBackOnceAtSelectedCallIndex() {
    let model = OllamaModel(name: "model-7b")
    defer { RustPhase5TestHooks.clear(.modelNames) }

    RustPhase5TestHooks.failNext(.modelNames)
    var failedCount: Double?
    let failed = modelNamesCapture { failedCount = model.parameterCountBillions(backend: .rust) }
    #expect(failedCount == 7)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(failed.rust == 0 && failed.fallback == 1, "\(failed)")
    #endif

    RustPhase5TestHooks.failNext(.modelNames, after: 1)
    var first: Double?
    let passed = modelNamesCapture { first = model.parameterCountBillions(backend: .rust) }
    #expect(first == 7)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(passed.rust == 1 && passed.fallback == 0, "\(passed)")
    #endif
    var second: Double?
    let tripped = modelNamesCapture { second = model.parameterCountBillions(backend: .rust) }
    #expect(second == 7)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(tripped.rust == 0 && tripped.fallback == 1, "\(tripped)")
    #endif

    // Swift backend never consumes the hook or counts activity.
    RustPhase5TestHooks.clear(.modelNames)
    RustPhase5TestHooks.failNext(.modelNames)
    var swiftOnly: Double?
    let swiftCounts = modelNamesCapture { swiftOnly = model.parameterCountBillions(backend: .swift) }
    #expect(swiftOnly == 7)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(swiftCounts.rust == 0 && swiftCounts.fallback == 0, "\(swiftCounts)")
    #endif
    // The unconsumed hook still fires on the next Rust call.
    let stillArmed = modelNamesCapture { _ = model.parameterCountBillions(backend: .rust) }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(stillArmed.rust == 0 && stillArmed.fallback == 1, "\(stillArmed)")
    #endif
}
#endif
