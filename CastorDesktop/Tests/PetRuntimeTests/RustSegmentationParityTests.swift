#if CASTOR_RUST_CORE
import ArilsCore
import ArilsInference
import Foundation
import Testing

/// Deterministic stand-in for the ISNet segmentation model: every output
/// pixel combines all three input channels, so any difference in the Rust
/// model input or Swift model input changes the probability bits too.
private final class RustSegmentationModel: InferenceModel, @unchecked Sendable {
    private(set) var lastInputBits = 0
    private(set) var runs = 0

    func run(_ inputs: [String: InferenceTensor], outputs: [String]) throws -> [String: InferenceTensor] {
        guard let input = inputs["image"], input.shape == [1, 3, 1024, 1024],
              outputs == ["probability"] else {
            throw InferenceError.unexpectedShape("test segmentation input")
        }
        let plane = 1024 * 1024
        var values = [Float](repeating: 0, count: plane)
        input.values.withUnsafeBufferPointer { source in
            var hash: UInt64 = 0xcbf2_9ce4_8422_2325
            values.withUnsafeMutableBufferPointer { destination in
                for i in 0..<plane {
                    let r = source[i], g = source[plane + i], b = source[2 * plane + i]
                    destination[i] = r * 0.45 + g * 0.35 + b * 0.10 + 0.05
                    hash = (hash ^ UInt64(r.bitPattern)) &* 0x100_0000_01b3
                    hash = (hash ^ UInt64(g.bitPattern)) &* 0x100_0000_01b3
                    hash = (hash ^ UInt64(b.bitPattern)) &* 0x100_0000_01b3
                }
            }
            self.lastInputBits = Int(truncatingIfNeeded: hash)
        }
        runs += 1
        return ["probability": InferenceTensor(shape: [1, 1, 1024, 1024], values: values)]
    }
}

private struct RustSegmentationRandom {
    var state: UInt64
    mutating func next() -> UInt64 {
        state = state &* 6364136223846793005 &+ 1442695040888963407
        return state >> 11
    }
    mutating func range(_ lo: Int, _ hi: Int) -> Int {
        lo + Int(next() % UInt64(hi - lo + 1))
    }
}

private func rustSegmentationSource(width: Int, height: Int, seed: UInt64) -> [UInt8] {
    var random = RustSegmentationRandom(state: seed)
    var pixels = [UInt8](repeating: 0, count: width * height * 4)
    for i in 0..<pixels.count {
        pixels[i] = UInt8(random.next() & 0xff)
    }
    return pixels
}

/// Fixed-seed, 20-iteration comparison of the Rust segmentation kernel with
/// Swift on both `downsample` and the one-model `probability` hand-off.
@Test func rustSegmentationParityTwentySeeds() throws {
    var random = RustSegmentationRandom(state: 0x51A7_5E61)
    for trial in 0..<20 {
        let width = random.range(24, 320)
        let height = random.range(24, 320)
        let pixels = rustSegmentationSource(width: width, height: height, seed: UInt64(trial) &* 7919 &+ 3)
        let toWidth = random.range(1, 420)
        let toHeight = random.range(1, 420)

        let swiftDown = AnimeSegmentationPipeline.downsample(
            rgba: pixels, width: width, height: height,
            toWidth: toWidth, toHeight: toHeight, backend: .swift)
        let rustDown = AnimeSegmentationPipeline.downsample(
            rgba: pixels, width: width, height: height,
            toWidth: toWidth, toHeight: toHeight, backend: .rust)
        #expect(swiftDown == rustDown, "trial \(trial) downsample \(width)x\(height) -> \(toWidth)x\(toHeight)")

        let box = AnimeSegmentationLetterbox(sourceWidth: width, sourceHeight: height)
        let letterboxed = AnimeSegmentationPipeline.downsample(
            rgba: pixels, width: width, height: height,
            toWidth: box.width, toHeight: box.height, backend: .swift)
        let swiftModel = RustSegmentationModel()
        let rustModel = RustSegmentationModel()
        let swift = try AnimeSegmentationPipeline(model: swiftModel, backend: .swift)
            .probability(letterboxed: letterboxed, box: box, sourceWidth: width, sourceHeight: height)
        let rust = try AnimeSegmentationPipeline(model: rustModel, backend: .rust)
            .probability(letterboxed: letterboxed, box: box, sourceWidth: width, sourceHeight: height)
        #expect(swiftModel.lastInputBits == rustModel.lastInputBits, "trial \(trial) model input")
        #expect(swift.count == rust.count, "trial \(trial) count")
        #expect(swift.map(\.bitPattern) == rust.map(\.bitPattern), "trial \(trial) probability")
        #expect(swiftModel.runs == 1 && rustModel.runs == 1)
    }
}

#if DEBUG
private enum RustSegmentationTestError: Error, Equatable {
    case boom
}

private final class ScriptedSegmentationModel: InferenceModel, @unchecked Sendable {
    enum Mode { case normal, failing, wrongSize, nan }

    let mode: Mode
    private(set) var runs = 0

    init(_ mode: Mode) { self.mode = mode }

    func run(_ inputs: [String: InferenceTensor], outputs: [String]) throws -> [String: InferenceTensor] {
        runs += 1
        if mode == .failing { throw RustSegmentationTestError.boom }
        let plane = 1024 * 1024
        if mode == .wrongSize {
            return [outputs[0]: InferenceTensor(shape: [1, 1, 1024, 1023],
                                                values: [Float](repeating: 0.25, count: plane - 1024))]
        }
        let input = inputs["image"]!
        var values = [Float](repeating: 0, count: plane)
        input.values.withUnsafeBufferPointer { source in
            values.withUnsafeMutableBufferPointer { destination in
                for i in 0..<plane {
                    destination[i] = source[i] * 0.5 + source[plane + i] * 0.3 + source[2 * plane + i] * 0.2
                }
            }
        }
        if mode == .nan { values = [Float](repeating: .nan, count: plane) }
        return [outputs[0]: InferenceTensor(shape: [1, 1, 1024, 1024], values: values)]
    }
}

private func segmentationActivity(_ body: () throws -> Void) rethrows -> (rust: Int, fallback: Int) {
    RustCoreActivity.beginThreadCapture()
    defer { RustCoreActivity.endThreadCapture() }
    try body()
    return RustCoreActivity.threadCounts(.segmentation)
}

private func sameProbabilityBits(_ a: [Float], _ b: [Float]) -> Bool {
    guard a.count == b.count else { return false }
    for i in a.indices {
        if a[i].isNaN || b[i].isNaN {
            if !(a[i].isNaN && b[i].isNaN) { return false }
        } else if a[i].bitPattern != b[i].bitPattern {
            return false
        }
    }
    return true
}

private func segmentationFixture() -> (pixels: [UInt8], width: Int, height: Int,
                                       box: AnimeSegmentationLetterbox, letterboxed: [UInt8]) {
    var random = RustSegmentationRandom(state: 0x5E61_0007)
    let width = 53, height = 37
    var pixels = [UInt8](repeating: 0, count: width * height * 4)
    for i in pixels.indices { pixels[i] = UInt8(random.next() & 0xff) }
    let box = AnimeSegmentationLetterbox(sourceWidth: width, sourceHeight: height)
    let letterboxed = AnimeSegmentationPipeline.downsample(
        rgba: pixels, width: width, height: height,
        toWidth: box.width, toHeight: box.height, backend: .swift)
    return (pixels, width, height, box, letterboxed)
}

@Test func rustSegmentationFallbackHandlesHookModelShapeAndNaNAndCounts() throws {
    let fixture = segmentationFixture()
    let swiftModel = ScriptedSegmentationModel(.normal)
    let swiftPipeline = AnimeSegmentationPipeline(model: swiftModel, backend: .swift)
    let swiftExpected = try swiftPipeline.probability(
        letterboxed: fixture.letterboxed, box: fixture.box,
        sourceWidth: fixture.width, sourceHeight: fixture.height)

    // Explicit Swift backend never touches Rust or the fallback counter.
    var counts = segmentationActivity {
        _ = try? swiftPipeline.probability(letterboxed: fixture.letterboxed, box: fixture.box,
                                           sourceWidth: fixture.width, sourceHeight: fixture.height)
    }
    #expect(counts.rust == 0 && counts.fallback == 0)

    // Successful Rust probability runs once with no fallback.
    counts = segmentationActivity {
        _ = try? AnimeSegmentationPipeline(model: ScriptedSegmentationModel(.normal), backend: .rust)
            .probability(letterboxed: fixture.letterboxed, box: fixture.box,
                         sourceWidth: fixture.width, sourceHeight: fixture.height)
    }
    #expect(counts.rust == 1 && counts.fallback == 0, "probability success: \(counts)")

    // Hook on the first (and only) hand-off restarts in Swift once.
    RustInferTestHooks.failNext(.segmentation)
    var fallbackResult: [Float] = []
    counts = segmentationActivity {
        let pipeline = AnimeSegmentationPipeline(model: ScriptedSegmentationModel(.normal), backend: .rust)
        fallbackResult = (try? pipeline.probability(letterboxed: fixture.letterboxed, box: fixture.box,
                                                    sourceWidth: fixture.width, sourceHeight: fixture.height)) ?? []
    }
    #expect(counts.rust == 0 && counts.fallback == 1, "probability hook: \(counts)")
    #expect(sameProbabilityBits(fallbackResult, swiftExpected))

    // `after: 1` lets the first hand-off pass and fails the second call's hand-off.
    RustInferTestHooks.failNext(.segmentation, after: 1)
    counts = segmentationActivity {
        _ = try? AnimeSegmentationPipeline(model: ScriptedSegmentationModel(.normal), backend: .rust)
            .probability(letterboxed: fixture.letterboxed, box: fixture.box,
                         sourceWidth: fixture.width, sourceHeight: fixture.height)
    }
    #expect(counts.rust == 1 && counts.fallback == 0, "after:1 first: \(counts)")
    counts = segmentationActivity {
        _ = try? AnimeSegmentationPipeline(model: ScriptedSegmentationModel(.normal), backend: .rust)
            .probability(letterboxed: fixture.letterboxed, box: fixture.box,
                         sourceWidth: fixture.width, sourceHeight: fixture.height)
    }
    #expect(counts.rust == 0 && counts.fallback == 1, "after:1 second: \(counts)")

    // Static downsample is Rust-dispatched too, and falls back once on failure.
    let swiftDown = AnimeSegmentationPipeline.downsample(
        rgba: fixture.pixels, width: fixture.width, height: fixture.height,
        toWidth: 23, toHeight: 61, backend: .swift)
    counts = segmentationActivity {
        _ = AnimeSegmentationPipeline.downsample(
            rgba: fixture.pixels, width: fixture.width, height: fixture.height,
            toWidth: 23, toHeight: 61, backend: .swift)
    }
    #expect(counts.rust == 0 && counts.fallback == 0)
    var rustDown: [UInt8] = []
    counts = segmentationActivity {
        rustDown = AnimeSegmentationPipeline.downsample(
            rgba: fixture.pixels, width: fixture.width, height: fixture.height,
            toWidth: 23, toHeight: 61, backend: .rust)
    }
    #expect(counts.rust == 1 && counts.fallback == 0, "downsample success: \(counts)")
    #expect(rustDown == swiftDown)
    RustInferTestHooks.failNext(.segmentation)
    var downFallback: [UInt8] = []
    counts = segmentationActivity {
        downFallback = AnimeSegmentationPipeline.downsample(
            rgba: fixture.pixels, width: fixture.width, height: fixture.height,
            toWidth: 23, toHeight: 61, backend: .rust)
    }
    #expect(counts.rust == 0 && counts.fallback == 1, "downsample hook: \(counts)")
    #expect(downFallback == swiftDown)
    counts = segmentationActivity {
        _ = AnimeSegmentationPipeline.downsample(
            rgba: fixture.pixels, width: fixture.width, height: fixture.height,
            toWidth: 23, toHeight: 61, backend: .rust)
    }
    #expect(counts.rust == 1 && counts.fallback == 0, "downsample restored: \(counts)")

    // A model error propagates unchanged and is not counted as a fallback.
    let failingSwift = AnimeSegmentationPipeline(model: ScriptedSegmentationModel(.failing), backend: .swift)
    let failingRust = AnimeSegmentationPipeline(model: ScriptedSegmentationModel(.failing), backend: .rust)
    var swiftError: RustSegmentationTestError?
    do {
        _ = try failingSwift.probability(letterboxed: fixture.letterboxed, box: fixture.box,
                                         sourceWidth: fixture.width, sourceHeight: fixture.height)
    } catch let error as RustSegmentationTestError { swiftError = error } catch { Issue.record("wrong error \(error)") }
    #expect(swiftError == .boom)
    counts = segmentationActivity {
        var rustError: RustSegmentationTestError?
        do {
            _ = try failingRust.probability(letterboxed: fixture.letterboxed, box: fixture.box,
                                            sourceWidth: fixture.width, sourceHeight: fixture.height)
        } catch let error as RustSegmentationTestError { rustError = error } catch { Issue.record("wrong error \(error)") }
        #expect(rustError == .boom)
    }
    #expect(counts.rust == 0 && counts.fallback == 0, "model failure: \(counts)")

    // A wrong answer size throws the same InferenceError without a fallback.
    let wrongSwift = AnimeSegmentationPipeline(model: ScriptedSegmentationModel(.wrongSize), backend: .swift)
    let wrongRust = AnimeSegmentationPipeline(model: ScriptedSegmentationModel(.wrongSize), backend: .rust)
    for pipeline in [wrongSwift, wrongRust] {
        do {
            _ = try pipeline.probability(letterboxed: fixture.letterboxed, box: fixture.box,
                                         sourceWidth: fixture.width, sourceHeight: fixture.height)
            Issue.record("wrong-size answer did not throw")
        } catch let error as InferenceError {
            guard case .unexpectedShape(let name) = error else {
                Issue.record("unexpected InferenceError \(error)")
                continue
            }
            #expect(name == "probability")
        } catch {
            Issue.record("wrong error \(error)")
        }
    }
    counts = segmentationActivity {
        _ = try? wrongRust.probability(letterboxed: fixture.letterboxed, box: fixture.box,
                                       sourceWidth: fixture.width, sourceHeight: fixture.height)
    }
    #expect(counts.rust == 0 && counts.fallback == 0, "wrong answer size: \(counts)")

    // A NaN answer fails inside Rust before writing, then Swift restarts the
    // whole call once; the Swift result (with NaN propagated) is authoritative.
    let nanExpected = try AnimeSegmentationPipeline(model: ScriptedSegmentationModel(.nan), backend: .swift)
        .probability(letterboxed: fixture.letterboxed, box: fixture.box,
                     sourceWidth: fixture.width, sourceHeight: fixture.height)
    var nanFallback: [Float] = []
    counts = segmentationActivity {
        nanFallback = (try? AnimeSegmentationPipeline(model: ScriptedSegmentationModel(.nan), backend: .rust)
            .probability(letterboxed: fixture.letterboxed, box: fixture.box,
                         sourceWidth: fixture.width, sourceHeight: fixture.height)) ?? []
    }
    #expect(counts.rust == 0 && counts.fallback == 1, "NaN answer: \(counts)")
    #expect(nanExpected.contains { $0.isNaN })
    #expect(sameProbabilityBits(nanExpected, nanFallback))
}
#endif
#endif
