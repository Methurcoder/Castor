#if CASTOR_RUST_CORE
import ArilsCore
import ArilsInference
import Foundation
import Testing

private enum FaceTestError: Error, Equatable {
    case boom
}

private struct FaceTestRandom {
    var state: UInt64
    mutating func next() -> UInt64 {
        state = state &* 6364136223846793005 &+ 1442695040888963407
        return state >> 11
    }
    mutating func range(_ lo: Int, _ hi: Int) -> Int {
        lo + Int(next() % UInt64(hi - lo + 1))
    }
}

private func faceTestRGB(width: Int, height: Int, seed: UInt64) -> [UInt8] {
    var random = FaceTestRandom(state: seed)
    var pixels = [UInt8](repeating: 0, count: width * height * 3)
    for index in pixels.indices {
        pixels[index] = UInt8(random.next() & 0xff)
    }
    return pixels
}

private func faceTestKey(_ values: [Float]) -> UInt64 {
    var key: UInt64 = 0xcbf2_9ce4_8422_2325
    let count = values.count
    let step = max(1, count / 37)
    var index = 0
    while index < count {
        key = (key ^ UInt64(values[index].bitPattern)) &* 0x100_0000_01b3
        index += step
    }
    key = (key ^ UInt64(values[count - 1].bitPattern)) &* 0x100_0000_01b3
    return key
}

/// Deterministic stand-in for `AnimeFaceFeatures`: sparse patterns derived
/// from the input, two tied high-scoring RPN positions per level and huge
/// invalid deltas elsewhere so only a few proposals survive.
private final class RustFaceFeaturesModel: InferenceModel, @unchecked Sendable {
    enum Mode { case normal, failing, noProposals, nanDelta, wrongRpnShape }

    let mode: Mode
    private(set) var lastInput: [Float]?
    private(set) var runs = 0

    init(_ mode: Mode = .normal) { self.mode = mode }

    func run(_ inputs: [String: InferenceTensor], outputs: [String]) throws -> [String: InferenceTensor] {
        runs += 1
        if mode == .failing { throw FaceTestError.boom }
        guard let input = inputs["image"], input.shape.count == 4,
              input.shape[0] == 1, input.shape[1] == 3,
              outputs.count == 14 else {
            throw InferenceError.unexpectedShape("test face features input")
        }
        lastInput = input.values
        let height = input.shape[2], width = input.shape[3]
        let key = faceTestKey(input.values)
        var result: [String: InferenceTensor] = [:]
        for level in 2...5 {
            let stride = 1 << level
            let h = (height + stride - 1) / stride
            let w = (width + stride - 1) / stride
            let base: Float = 0.125 + Float((key >> UInt64(level * 3)) & 7) * 0.03125
            var values = [Float](repeating: base, count: 256 * h * w)
            for c in 0..<256 {
                let row = Int((UInt64(c) &* 7 &+ key) % UInt64(h))
                let col = Int((UInt64(c) &* 11 &+ (key >> 8)) % UInt64(w))
                let stripe = base + Float(c % 13) * 0.015625
                for x in 0..<w { values[(c * h + row) * w + x] = stripe }
                for y in 0..<h { values[(c * h + y) * w + col] = stripe + 0.0078125 }
            }
            result["p\(level)"] = InferenceTensor(shape: [1, 256, h, w], values: values)
        }
        for level in 0..<5 {
            let stride = 4 << level
            let h = (height + stride - 1) / stride
            let w = (width + stride - 1) / stride
            let scoreHeight = mode == .wrongRpnShape && level == 0 ? max(h - 1, 1) : h
            var scores = [Float](repeating: -8.0, count: 3 * scoreHeight * w)
            var deltas = [Float](repeating: 1.0e9, count: 12 * h * w)
            let a = (level + 1) % 3
            let iy = min(max(1, h / 3), scoreHeight - 1)
            let ix = min(max(1, w / 3), w - 1)
            let spots = [(iy, ix), (min(scoreHeight - 1, iy + 1), min(w - 1, ix + 1))]
            for (index, spot) in spots.enumerated() {
                let (py, px) = spot
                scores[(a * scoreHeight + py) * w + px] = 4.0
                if mode != .noProposals {
                    let mix = key &+ UInt64(level * 11 + 5 + index * 101)
                    let dx = (Float((mix >> 0) & 15) - 7.5) * 0.01
                    let dy = (Float((mix >> 4) & 15) - 7.5) * 0.01
                    let dw = (Float((mix >> 8) & 15) - 7.5) * 0.02
                    let dh = (Float((mix >> 12) & 15) - 7.5) * 0.02
                    let deltaValues = [dx, dy, dw, dh]
                    for (k, delta) in deltaValues.enumerated() {
                        deltas[((a * 4 + k) * h + py) * w + px] = delta
                    }
                }
            }
            if mode == .nanDelta && level == 0 { deltas[0] = .nan }
            result["rpn_score\(level)"] = InferenceTensor(shape: [1, 3, scoreHeight, w], values: scores)
            result["rpn_delta\(level)"] = InferenceTensor(shape: [1, 12, h, w], values: deltas)
        }
        return result
    }
}

/// Deterministic stand-in for `AnimeFaceBoxHead`: class scores and deltas
/// follow the pooled feature bits.
private final class RustFaceBoxHeadModel: InferenceModel, @unchecked Sendable {
    enum Mode { case normal, failing, lowScore, wrongShape, nanLogits }

    let mode: Mode
    private(set) var lastInput: [Float]?
    private(set) var runs = 0

    init(_ mode: Mode = .normal) { self.mode = mode }

    func run(_ inputs: [String: InferenceTensor], outputs: [String]) throws -> [String: InferenceTensor] {
        runs += 1
        if mode == .failing { throw FaceTestError.boom }
        guard let input = inputs["roi_features"], input.shape.count == 4,
              input.shape[1] == 256, input.shape[2] == 7, input.shape[3] == 7,
              outputs == ["class_logits", "box_deltas"] else {
            throw InferenceError.unexpectedShape("test face box input")
        }
        lastInput = input.values
        let count = input.shape[0]
        let columns = mode == .wrongShape ? 3 : 2
        var logits: [Float] = []
        logits.reserveCapacity(count * columns)
        var deltas: [Float] = []
        deltas.reserveCapacity(count * 4)
        let perRoi = 256 * 49
        for r in 0..<count {
            let base = r * perRoi
            let a = input.values[base]
            let b = input.values[base + 24]
            let c = input.values[base + 617]
            let u0 = Float(Int(a.bitPattern & 0xff)) / 255.0 - 0.5
            let u1 = Float(Int(b.bitPattern & 0xff)) / 255.0 - 0.5
            let u2 = Float(Int(c.bitPattern & 0xff)) / 255.0 - 0.5
            let face: Float
            switch mode {
            case .lowScore: face = -5.0
            case .nanLogits: face = .nan
            default: face = 2.5 + u0 * 0.75 + u1 * 0.25
            }
            logits.append(face)
            logits.append(0.0)
            if columns == 3 { logits.append(0.0) }
            deltas.append(0.03 * u0)
            deltas.append(-0.03 * u1)
            deltas.append(0.05 * u2)
            deltas.append(-0.05 * u0)
        }
        return [
            "class_logits": InferenceTensor(shape: [count, columns], values: logits),
            "box_deltas": InferenceTensor(shape: [count, 4], values: deltas),
        ]
    }
}

/// Deterministic stand-in for `AnimeFaceLandmarks`: sparse 3x3 heatmap peaks
/// derived from the crop input, with equal second peaks on some channels.
private final class RustFaceLandmarksModel: InferenceModel, @unchecked Sendable {
    enum Mode { case normal, failing, wrongShape, nanHeatmaps }

    let mode: Mode
    private(set) var lastInput: [Float]?
    private(set) var runs = 0

    init(_ mode: Mode = .normal) { self.mode = mode }

    func run(_ inputs: [String: InferenceTensor], outputs: [String]) throws -> [String: InferenceTensor] {
        runs += 1
        if mode == .failing { throw FaceTestError.boom }
        guard let input = inputs["crop"], input.shape == [1, 3, 256, 256],
              outputs == ["heatmaps"] else {
            throw InferenceError.unexpectedShape("test face landmark input")
        }
        lastInput = input.values
        let size = mode == .wrongShape ? 63 : 64
        let count = 28 * size * size
        var values: [Float]
        if mode == .nanHeatmaps {
            values = [Float](repeating: .nan, count: count)
        } else {
            values = [Float](repeating: 0, count: count)
            let key = faceTestKey(input.values)
            let span = UInt64(size - 8)
            for k in 0..<28 {
                let mixed = key &* UInt64(k * 2 + 1) &+ UInt64(k * 7919 + 13)
                let px = 4 + Int(mixed % span)
                let py = 4 + Int((mixed >> 16) % span)
                let amplitude = 0.5 + Float((mixed >> 32) % 17) * 0.0625
                let base = k * size * size
                for dy in -1...1 {
                    for dx in -1...1 {
                        values[base + (py + dy) * size + (px + dx)] =
                            amplitude * (1.0 - 0.1 * Float(abs(dy) + abs(dx)))
                    }
                }
                if k % 7 == 0 {
                    let px2 = 4 + Int((mixed >> 8) % span)
                    let py2 = 4 + Int((mixed >> 24) % span)
                    for dy in -1...1 {
                        for dx in -1...1 {
                            values[base + (py2 + dy) * size + (px2 + dx)] =
                                amplitude * (1.0 - 0.1 * Float(abs(dy) + abs(dx)))
                        }
                    }
                }
            }
        }
        return ["heatmaps": InferenceTensor(shape: [1, 28, size, size], values: values)]
    }
}

private func faceModels(features: RustFaceFeaturesModel.Mode = .normal,
                        box: RustFaceBoxHeadModel.Mode = .normal,
                        landmarks: RustFaceLandmarksModel.Mode = .normal)
    -> (RustFaceFeaturesModel, RustFaceBoxHeadModel, RustFaceLandmarksModel) {
    (RustFaceFeaturesModel(features), RustFaceBoxHeadModel(box), RustFaceLandmarksModel(landmarks))
}

private func faceFloatEqual(_ a: Float, _ b: Float) -> Bool {
    if a.isNaN || b.isNaN { return a.isNaN && b.isNaN }
    return a.bitPattern == b.bitPattern
}

private func sameFace(_ a: AnimeFace?, _ b: AnimeFace?) -> Bool {
    switch (a, b) {
    case (nil, nil):
        return true
    case let (x?, y?):
        guard faceFloatEqual(x.box.x1, y.box.x1), faceFloatEqual(x.box.y1, y.box.y1),
              faceFloatEqual(x.box.x2, y.box.x2), faceFloatEqual(x.box.y2, y.box.y2),
              faceFloatEqual(x.score, y.score), x.keypoints.count == y.keypoints.count else {
            return false
        }
        for (p, q) in zip(x.keypoints, y.keypoints) {
            guard faceFloatEqual(p.x, q.x), faceFloatEqual(p.y, q.y),
                  faceFloatEqual(p.score, q.score) else { return false }
        }
        return true
    default:
        return false
    }
}

private func faceActivity(_ body: () throws -> Void) rethrows -> (rust: Int, fallback: Int) {
    RustCoreActivity.beginThreadCapture()
    defer { RustCoreActivity.endThreadCapture() }
    try body()
    return RustCoreActivity.threadCounts(.faceDetect)
}

/// Fixed-seed, 20-iteration comparison of the Rust face kernel with Swift on
/// the three-model hand-off, including model inputs and the final face bits.
@Test func rustFaceDetectParityTwentySeeds() throws {
    var random = FaceTestRandom(state: 0xFACE_20D1)
    RustCoreActivity.beginThreadCapture()
    defer { RustCoreActivity.endThreadCapture() }
    for trial in 0..<20 {
        let width = random.range(40, 180)
        let height = random.range(40, 180)
        let rgb = faceTestRGB(width: width, height: height, seed: UInt64(trial) &* 104_729 &+ 17)
        let swiftModels = faceModels()
        let rustModels = faceModels()
        let swiftFace = try AnimeFacePipeline(features: swiftModels.0, boxHead: swiftModels.1,
                                              landmarks: swiftModels.2, backend: .swift)
            .detect(rgb: rgb, width: width, height: height)
        let rustFace = try AnimeFacePipeline(features: rustModels.0, boxHead: rustModels.1,
                                             landmarks: rustModels.2, backend: .rust)
            .detect(rgb: rgb, width: width, height: height)
        #expect(swiftFace != nil, "trial \(trial) found no face")
        #expect(sameFace(swiftFace, rustFace), "trial \(trial) face")
        #expect(swiftModels.0.lastInput == rustModels.0.lastInput, "trial \(trial) features input")
        #expect(swiftModels.1.lastInput == rustModels.1.lastInput, "trial \(trial) box input")
        #expect(swiftModels.2.lastInput == rustModels.2.lastInput, "trial \(trial) landmark input")
        #expect(swiftModels.0.runs == 1 && swiftModels.1.runs == 1 && swiftModels.2.runs == 1)
        #expect(rustModels.0.runs == 1 && rustModels.1.runs == 1 && rustModels.2.runs == 1)
    }
    #if DEBUG || CASTOR_RUST_COMPARE
    let counts = RustCoreActivity.threadCounts(.faceDetect)
    #expect(counts.rust == 20 && counts.fallback == 0, "parity counts: \(counts)")
    #endif
}

#if DEBUG
/// Hook failures at the first, middle and last model hand-off restart the
/// whole detect in Swift and count one fallback; normal runs and no-face
/// completions count one Rust success and no fallback.
@Test func rustFaceDetectHooksAndRestartCounts() throws {
    let width = 53, height = 41
    let rgb = faceTestRGB(width: width, height: height, seed: 0xFACE_2026)
    let referenceModels = faceModels()
    let reference = try AnimeFacePipeline(features: referenceModels.0, boxHead: referenceModels.1,
                                          landmarks: referenceModels.2, backend: .swift)
        .detect(rgb: rgb, width: width, height: height)
    #expect(reference != nil)

    var swiftFace: AnimeFace?
    var counts = try faceActivity {
        swiftFace = try AnimeFacePipeline(features: referenceModels.0, boxHead: referenceModels.1,
                                          landmarks: referenceModels.2, backend: .swift)
            .detect(rgb: rgb, width: width, height: height)
    }
    #expect(counts.rust == 0 && counts.fallback == 0)
    #expect(sameFace(swiftFace, reference))

    let successModels = faceModels()
    var rustFace: AnimeFace?
    counts = try faceActivity {
        rustFace = try AnimeFacePipeline(features: successModels.0, boxHead: successModels.1,
                                         landmarks: successModels.2, backend: .rust)
            .detect(rgb: rgb, width: width, height: height)
    }
    #expect(counts.rust == 1 && counts.fallback == 0, "success: \(counts)")
    #expect(sameFace(rustFace, reference))
    #expect(successModels.0.runs == 1 && successModels.1.runs == 1 && successModels.2.runs == 1)

    let expectedRuns = [(1, 1, 1), (2, 1, 1), (2, 2, 1)]
    for passes in 0...2 {
        let models = faceModels()
        var fallbackFace: AnimeFace?
        RustInferTestHooks.failNext(.faceDetect, after: passes)
        counts = try faceActivity {
            fallbackFace = try AnimeFacePipeline(features: models.0, boxHead: models.1,
                                                 landmarks: models.2, backend: .rust)
                .detect(rgb: rgb, width: width, height: height)
        }
        #expect(counts.rust == 0 && counts.fallback == 1, "hook after \(passes): \(counts)")
        #expect(sameFace(fallbackFace, reference), "hook after \(passes) result")
        #expect(models.0.runs == expectedRuns[passes].0 && models.1.runs == expectedRuns[passes].1
                && models.2.runs == expectedRuns[passes].2, "hook after \(passes) runs")
    }

    // After the hook was consumed, the next call runs Rust normally again.
    let restoredModels = faceModels()
    counts = try faceActivity {
        rustFace = try AnimeFacePipeline(features: restoredModels.0, boxHead: restoredModels.1,
                                         landmarks: restoredModels.2, backend: .rust)
            .detect(rgb: rgb, width: width, height: height)
    }
    #expect(counts.rust == 1 && counts.fallback == 0, "restored: \(counts)")
    #expect(sameFace(rustFace, reference))

    // No proposals -> nil before the box head and no landmarks, one success.
    let noProposalModels = faceModels(features: .noProposals)
    counts = try faceActivity {
        rustFace = try AnimeFacePipeline(features: noProposalModels.0, boxHead: noProposalModels.1,
                                         landmarks: noProposalModels.2, backend: .rust)
            .detect(rgb: rgb, width: width, height: height)
    }
    #expect(rustFace == nil)
    #expect(counts.rust == 1 && counts.fallback == 0, "no proposals: \(counts)")
    #expect(noProposalModels.0.runs == 1 && noProposalModels.1.runs == 0 && noProposalModels.2.runs == 0)

    // Proposals but no box above the score threshold -> nil, no landmarks.
    let lowScoreModels = faceModels(box: .lowScore)
    counts = try faceActivity {
        rustFace = try AnimeFacePipeline(features: lowScoreModels.0, boxHead: lowScoreModels.1,
                                         landmarks: lowScoreModels.2, backend: .rust)
            .detect(rgb: rgb, width: width, height: height)
    }
    #expect(rustFace == nil)
    #expect(counts.rust == 1 && counts.fallback == 0, "low score: \(counts)")
    #expect(lowScoreModels.0.runs == 1 && lowScoreModels.1.runs == 1 && lowScoreModels.2.runs == 0)
}

/// Model errors propagate unchanged with no fallback; wrong answer shapes and
/// non-finite answers fail inside Rust, record one fallback and return the
/// Swift pipeline's result.
@Test func rustFaceDetectModelFailureWrongShapeAndNaN() throws {
    let width = 53, height = 41
    let rgb = faceTestRGB(width: width, height: height, seed: 0xFACE_2026)

    // Model failure at each of the three stages.
    for stage in 0..<3 {
        let models = faceModels(features: stage == 0 ? .failing : .normal,
                                box: stage == 1 ? .failing : .normal,
                                landmarks: stage == 2 ? .failing : .normal)
        var caught: FaceTestError?
        let counts = try faceActivity {
            do {
                _ = try AnimeFacePipeline(features: models.0, boxHead: models.1,
                                          landmarks: models.2, backend: .rust)
                    .detect(rgb: rgb, width: width, height: height)
            } catch let error as FaceTestError {
                caught = error
            } catch {
                Issue.record("unexpected error \(error)")
            }
        }
        #expect(caught == .boom, "model failure stage \(stage)")
        #expect(counts.rust == 0 && counts.fallback == 0, "model failure stage \(stage): \(counts)")
    }

    // Wrong shapes at each stage: fallback once, same result as Swift.
    let wrongShapeCases: [(String, RustFaceFeaturesModel.Mode, RustFaceBoxHeadModel.Mode,
                           RustFaceLandmarksModel.Mode, Bool, (Int, Int, Int))] = [
        ("features", .wrongRpnShape, .normal, .normal, true, (2, 1, 1)),
        ("box", .normal, .wrongShape, .normal, true, (2, 2, 1)),
        ("landmarks", .normal, .normal, .wrongShape, true, (2, 2, 2)),
    ]
    for (label, featureMode, boxMode, landmarkMode, expectsFace, runs) in wrongShapeCases {
        let referenceModels = faceModels(features: featureMode, box: boxMode, landmarks: landmarkMode)
        let reference = try AnimeFacePipeline(features: referenceModels.0, boxHead: referenceModels.1,
                                              landmarks: referenceModels.2, backend: .swift)
            .detect(rgb: rgb, width: width, height: height)
        #expect((reference != nil) == expectsFace, "\(label) wrong shape reference")
        let models = faceModels(features: featureMode, box: boxMode, landmarks: landmarkMode)
        var result: AnimeFace?
        let counts = try faceActivity {
            result = try AnimeFacePipeline(features: models.0, boxHead: models.1,
                                           landmarks: models.2, backend: .rust)
                .detect(rgb: rgb, width: width, height: height)
        }
        #expect(counts.rust == 0 && counts.fallback == 1, "\(label) wrong shape: \(counts)")
        #expect(sameFace(result, reference), "\(label) wrong shape result")
        #expect(models.0.runs == runs.0 && models.1.runs == runs.1 && models.2.runs == runs.2,
                "\(label) wrong shape runs")
    }

    // Non-finite answers at each stage: fallback once, same result as Swift
    // (the Swift fallback behavior is the authoritative one).
    let nanCases: [(String, RustFaceFeaturesModel.Mode, RustFaceBoxHeadModel.Mode,
                    RustFaceLandmarksModel.Mode, Bool, (Int, Int, Int))] = [
        ("features", .nanDelta, .normal, .normal, true, (2, 1, 1)),
        ("box", .normal, .nanLogits, .normal, false, (2, 2, 0)),
        ("landmarks", .normal, .normal, .nanHeatmaps, true, (2, 2, 2)),
    ]
    for (label, featureMode, boxMode, landmarkMode, expectsFace, runs) in nanCases {
        let referenceModels = faceModels(features: featureMode, box: boxMode, landmarks: landmarkMode)
        let reference = try AnimeFacePipeline(features: referenceModels.0, boxHead: referenceModels.1,
                                              landmarks: referenceModels.2, backend: .swift)
            .detect(rgb: rgb, width: width, height: height)
        #expect((reference != nil) == expectsFace, "\(label) NaN reference")
        let models = faceModels(features: featureMode, box: boxMode, landmarks: landmarkMode)
        var result: AnimeFace?
        let counts = try faceActivity {
            result = try AnimeFacePipeline(features: models.0, boxHead: models.1,
                                           landmarks: models.2, backend: .rust)
                .detect(rgb: rgb, width: width, height: height)
        }
        #expect(counts.rust == 0 && counts.fallback == 1, "\(label) NaN: \(counts)")
        #expect(sameFace(result, reference), "\(label) NaN result")
        #expect(models.0.runs == runs.0 && models.1.runs == runs.1 && models.2.runs == runs.2,
                "\(label) NaN runs")
    }
}
#endif
#endif
