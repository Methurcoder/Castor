#if CASTOR_RUST_CORE
import ArilsCore
import ArilsInference
import Foundation
import Testing
import ArilsSubjectInference

/// Deterministic stand-in for the ISNet segmentation model that mixes all
/// three input channels, so a Rust input difference changes the answer.
private final class RustSegTestModel: InferenceModel, @unchecked Sendable {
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

private struct RustSegTestRandom {
    var state: UInt64
    mutating func next() -> UInt64 {
        state = state &* 6364136223846793005 &+ 1442695040888963407
        return state >> 11
    }
    mutating func range(_ lo: Int, _ hi: Int) -> Int {
        lo + Int(next() % UInt64(hi - lo + 1))
    }
}

private func rustSegSource(width: Int, height: Int, seed: UInt64) -> [UInt8] {
    var random = RustSegTestRandom(state: seed)
    var pixels = [UInt8](repeating: 0, count: width * height * 4)
    for i in pixels.indices { pixels[i] = UInt8(random.next() & 0xff) }
    return pixels
}

/// Fixed-seed comparison of Rust and Swift segmentation on downsample and
/// probability, including a non-default letterbox crop.
@Test func rustAndSwiftSegmentationMatchOnFixedSeeds() throws {
    var random = RustSegTestRandom(state: 0x51A7_5E61)
    for trial in 0..<8 {
        let width = random.range(17, 260)
        let height = random.range(17, 260)
        let pixels = rustSegSource(width: width, height: height, seed: UInt64(trial) &* 104_729 &+ 11)
        let toWidth = random.range(1, 360)
        let toHeight = random.range(1, 360)
        let swiftDown = AnimeSegmentationPipeline.downsample(
            rgba: pixels, width: width, height: height,
            toWidth: toWidth, toHeight: toHeight, backend: .swift)
        let rustDown = AnimeSegmentationPipeline.downsample(
            rgba: pixels, width: width, height: height,
            toWidth: toWidth, toHeight: toHeight, backend: .rust)
        #expect(swiftDown == rustDown, "trial \(trial) downsample")

        let box: AnimeSegmentationLetterbox
        let letterboxed: [UInt8]
        if trial % 2 == 0 {
            box = AnimeSegmentationLetterbox(sourceWidth: width, sourceHeight: height)
            letterboxed = AnimeSegmentationPipeline.downsample(
                rgba: pixels, width: width, height: height,
                toWidth: box.width, toHeight: box.height, backend: .swift)
        } else {
            // A deliberately off-centre crop: the Rust kernel takes whatever
            // box Swift passes instead of recomputing it.
            box = AnimeSegmentationLetterbox(top: 3, left: 5, height: 17, width: 23)
            var crop = [UInt8](repeating: 0, count: 23 * 17 * 4)
            for i in crop.indices { crop[i] = pixels[(i * 13 + 7) % pixels.count] }
            letterboxed = crop
        }
        let swiftModel = RustSegTestModel()
        let rustModel = RustSegTestModel()
        let swift = try AnimeSegmentationPipeline(model: swiftModel, backend: .swift)
            .probability(letterboxed: letterboxed, box: box, sourceWidth: width, sourceHeight: height)
        let rust = try AnimeSegmentationPipeline(model: rustModel, backend: .rust)
            .probability(letterboxed: letterboxed, box: box, sourceWidth: width, sourceHeight: height)
        #expect(swiftModel.lastInputBits == rustModel.lastInputBits, "trial \(trial) model input")
        #expect(swift.map(\.bitPattern) == rust.map(\.bitPattern), "trial \(trial) probability")
        #expect(swiftModel.runs == 1 && rustModel.runs == 1)
    }
}

#if DEBUG
private enum RustSegTestError: Error, Equatable {
    case boom
}

private final class RustSegScriptedModel: InferenceModel, @unchecked Sendable {
    enum Mode { case normal, failing, wrongSize, nan }

    let mode: Mode
    private(set) var runs = 0

    init(_ mode: Mode) { self.mode = mode }

    func run(_ inputs: [String: InferenceTensor], outputs: [String]) throws -> [String: InferenceTensor] {
        runs += 1
        if mode == .failing { throw RustSegTestError.boom }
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

private func rustSegCapture(_ body: () throws -> Void) rethrows -> (rust: Int, fallback: Int) {
    RustCoreActivity.beginThreadCapture()
    defer { RustCoreActivity.endThreadCapture() }
    try body()
    return RustCoreActivity.threadCounts(.segmentation)
}

private func rustSegSameBits(_ a: [Float], _ b: [Float]) -> Bool {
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

private func rustSegFixture() -> (pixels: [UInt8], width: Int, height: Int,
                                  box: AnimeSegmentationLetterbox, letterboxed: [UInt8]) {
    var random = RustSegTestRandom(state: 0x5E61_0007)
    let width = 53, height = 37
    var pixels = [UInt8](repeating: 0, count: width * height * 4)
    for i in pixels.indices { pixels[i] = UInt8(random.next() & 0xff) }
    let box = AnimeSegmentationLetterbox(sourceWidth: width, sourceHeight: height)
    let letterboxed = AnimeSegmentationPipeline.downsample(
        rgba: pixels, width: width, height: height,
        toWidth: box.width, toHeight: box.height, backend: .swift)
    return (pixels, width, height, box, letterboxed)
}

@Test func rustSegmentationFallbacksCountOnceAndKeepSwiftResults() throws {
    let fixture = rustSegFixture()
    let swiftExpected = try AnimeSegmentationPipeline(model: RustSegScriptedModel(.normal), backend: .swift)
        .probability(letterboxed: fixture.letterboxed, box: fixture.box,
                     sourceWidth: fixture.width, sourceHeight: fixture.height)

    // Explicit .swift records nothing; .rust succeeds once.
    var counts = rustSegCapture {
        _ = try? AnimeSegmentationPipeline(model: RustSegScriptedModel(.normal), backend: .swift)
            .probability(letterboxed: fixture.letterboxed, box: fixture.box,
                         sourceWidth: fixture.width, sourceHeight: fixture.height)
    }
    #expect(counts.rust == 0 && counts.fallback == 0)
    counts = rustSegCapture {
        _ = try? AnimeSegmentationPipeline(model: RustSegScriptedModel(.normal), backend: .rust)
            .probability(letterboxed: fixture.letterboxed, box: fixture.box,
                         sourceWidth: fixture.width, sourceHeight: fixture.height)
    }
    #expect(counts.rust == 1 && counts.fallback == 0, "probability success: \(counts)")

    // Hook failure on the first hand-off restarts the whole call in Swift.
    RustInferTestHooks.failNext(.segmentation)
    var fallback: [Float] = []
    counts = rustSegCapture {
        fallback = (try? AnimeSegmentationPipeline(model: RustSegScriptedModel(.normal), backend: .rust)
            .probability(letterboxed: fixture.letterboxed, box: fixture.box,
                         sourceWidth: fixture.width, sourceHeight: fixture.height)) ?? []
    }
    #expect(counts.rust == 0 && counts.fallback == 1, "probability hook: \(counts)")
    #expect(rustSegSameBits(fallback, swiftExpected))

    // after: 1 lets the first hand-off pass and fails the next call's hand-off.
    RustInferTestHooks.failNext(.segmentation, after: 1)
    counts = rustSegCapture {
        _ = try? AnimeSegmentationPipeline(model: RustSegScriptedModel(.normal), backend: .rust)
            .probability(letterboxed: fixture.letterboxed, box: fixture.box,
                         sourceWidth: fixture.width, sourceHeight: fixture.height)
    }
    #expect(counts.rust == 1 && counts.fallback == 0, "after first: \(counts)")
    counts = rustSegCapture {
        _ = try? AnimeSegmentationPipeline(model: RustSegScriptedModel(.normal), backend: .rust)
            .probability(letterboxed: fixture.letterboxed, box: fixture.box,
                         sourceWidth: fixture.width, sourceHeight: fixture.height)
    }
    #expect(counts.rust == 0 && counts.fallback == 1, "after second: \(counts)")

    // Static downsample: Swift, Rust, hook fallback, and restored Rust.
    let swiftDown = AnimeSegmentationPipeline.downsample(
        rgba: fixture.pixels, width: fixture.width, height: fixture.height,
        toWidth: 19, toHeight: 71, backend: .swift)
    var down: [UInt8] = []
    counts = rustSegCapture {
        down = AnimeSegmentationPipeline.downsample(
            rgba: fixture.pixels, width: fixture.width, height: fixture.height,
            toWidth: 19, toHeight: 71, backend: .swift)
    }
    #expect(counts.rust == 0 && counts.fallback == 0)
    counts = rustSegCapture {
        down = AnimeSegmentationPipeline.downsample(
            rgba: fixture.pixels, width: fixture.width, height: fixture.height,
            toWidth: 19, toHeight: 71, backend: .rust)
    }
    #expect(counts.rust == 1 && counts.fallback == 0 && down == swiftDown, "downsample: \(counts)")
    RustInferTestHooks.failNext(.segmentation)
    counts = rustSegCapture {
        down = AnimeSegmentationPipeline.downsample(
            rgba: fixture.pixels, width: fixture.width, height: fixture.height,
            toWidth: 19, toHeight: 71, backend: .rust)
    }
    #expect(counts.rust == 0 && counts.fallback == 1 && down == swiftDown, "downsample hook: \(counts)")
    counts = rustSegCapture {
        _ = AnimeSegmentationPipeline.downsample(
            rgba: fixture.pixels, width: fixture.width, height: fixture.height,
            toWidth: 19, toHeight: 71, backend: .rust)
    }
    #expect(counts.rust == 1 && counts.fallback == 0, "downsample restored: \(counts)")

    // Model failure propagates unchanged and is not counted.
    for backend in [CoreBackend.swift, CoreBackend.rust] {
        let pipeline = AnimeSegmentationPipeline(model: RustSegScriptedModel(.failing), backend: backend)
        counts = rustSegCapture {
            var caught: RustSegTestError?
            do {
                _ = try pipeline.probability(letterboxed: fixture.letterboxed, box: fixture.box,
                                             sourceWidth: fixture.width, sourceHeight: fixture.height)
            } catch let error as RustSegTestError {
                caught = error
            } catch {
                Issue.record("unexpected model error \(error)")
            }
            #expect(caught == .boom)
        }
        #expect(counts.rust == 0 && counts.fallback == 0, "model failure: \(counts)")
    }

    // Wrong answer size throws the same InferenceError, without a fallback.
    for backend in [CoreBackend.swift, CoreBackend.rust] {
        let pipeline = AnimeSegmentationPipeline(model: RustSegScriptedModel(.wrongSize), backend: backend)
        counts = rustSegCapture {
            do {
                _ = try pipeline.probability(letterboxed: fixture.letterboxed, box: fixture.box,
                                             sourceWidth: fixture.width, sourceHeight: fixture.height)
                Issue.record("wrong-size answer did not throw")
            } catch let error as InferenceError {
                guard case .unexpectedShape(let name) = error else {
                    Issue.record("unexpected InferenceError \(error)")
                    return
                }
                #expect(name == "probability")
            } catch {
                Issue.record("unexpected error \(error)")
            }
        }
        #expect(counts.rust == 0 && counts.fallback == 0, "wrong size: \(counts)")
    }

    // NaN answer: Rust rejects it without writing, Swift restarts once, and
    // the Swift result with NaN propagated is what comes back.
    let nanExpected = try AnimeSegmentationPipeline(model: RustSegScriptedModel(.nan), backend: .swift)
        .probability(letterboxed: fixture.letterboxed, box: fixture.box,
                     sourceWidth: fixture.width, sourceHeight: fixture.height)
    var nanFallback: [Float] = []
    counts = rustSegCapture {
        nanFallback = (try? AnimeSegmentationPipeline(model: RustSegScriptedModel(.nan), backend: .rust)
            .probability(letterboxed: fixture.letterboxed, box: fixture.box,
                         sourceWidth: fixture.width, sourceHeight: fixture.height)) ?? []
    }
    #expect(counts.rust == 0 && counts.fallback == 1, "NaN answer: \(counts)")
    #expect(nanExpected.contains { $0.isNaN })
    #expect(rustSegSameBits(nanExpected, nanFallback))
}
#endif
#endif
