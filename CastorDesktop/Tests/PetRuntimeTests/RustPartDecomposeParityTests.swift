#if CASTOR_RUST_CORE
import ArilsCore
import ArilsInference
import ArilsPartInference
import Foundation
import Testing

private struct DesktopPartBits {
    var hash: UInt64 = 0xcbf2_9ce4_8422_2325
    mutating func add(_ value: UInt64) {
        hash = (hash ^ value) &* 0x0000_0100_0000_01b3
        hash ^= hash >> 29
    }
    mutating func tensor(_ tensor: InferenceTensor) {
        for dimension in tensor.shape { add(UInt64(bitPattern: Int64(dimension))) }
        for value in tensor.values { add(UInt64(value.bitPattern)) }
    }
    mutating func int(_ value: Int) { add(UInt64(bitPattern: Int64(value))) }
    mutating func bytes(_ bytes: [UInt8]) { for byte in bytes { add(UInt64(byte)) } }
}

private enum DesktopPartError: Error, Equatable {
    case boom
}

private enum DesktopPartFault {
    case none, failing, wrongSize, nanFirst
}

private final class DesktopPartStudent: InferenceModel, @unchecked Sendable {
    let parts: Int
    let active: Set<Int>
    let seed: Int
    let fault: DesktopPartFault
    private(set) var runs = 0
    private(set) var inputHash: UInt64 = 0xcbf2_9ce4_8422_2325
    var onRun: (@Sendable () -> Void)?

    init(parts: Int, active: [Int], seed: Int, fault: DesktopPartFault = .none) {
        self.parts = parts
        self.active = Set(active)
        self.seed = seed
        self.fault = fault
    }

    func run(_ inputs: [String: InferenceTensor], outputs: [String]) throws -> [String: InferenceTensor] {
        runs += 1
        onRun?()
        if fault == .failing { throw DesktopPartError.boom }
        let input = inputs.values.first!
        var bits = DesktopPartBits()
        bits.tensor(input)
        inputHash = bits.hash
        let height = input.shape[2], width = input.shape[3], plane = height * width
        var values = [Float](repeating: 0, count: parts * 4 * plane)
        for k in 0..<parts {
            let isActive = active.contains(k)
            let tint = Float((k * 17 + seed * 7) % 23) / 23.0
            for i in 0..<plane {
                let alpha = input.values[3 * plane + i]
                values[(k * 4 + 3) * plane + i] = isActive ? min(1, max(0, alpha * 0.85)) : 0
                for c in 0..<3 {
                    let base = input.values[c * plane + i]
                    let other = Float((k * 11 + c * 5 + seed * 3) % 19) / 19.0
                    values[(k * 4 + c) * plane + i] = min(max(base * 0.65 + tint * 0.25 * other, -0.05), 1.05)
                }
            }
        }
        if fault == .nanFirst && runs == 1 { values = [Float](repeating: .nan, count: values.count) }
        var outHeight = height
        if fault == .wrongSize {
            outHeight = max(1, height - 1)
            values = Array(values[0..<(parts * 4 * outHeight * width)])
        }
        return [outputs[0]: InferenceTensor(shape: [1, parts * 4, outHeight, width], values: values)]
    }
}

private final class DesktopPartRefiner: InferenceModel, @unchecked Sendable {
    let fault: DesktopPartFault
    private(set) var runs = 0
    private(set) var batchSizes: [Int] = []
    private(set) var inputHash: UInt64 = 0xcbf2_9ce4_8422_2325

    init(fault: DesktopPartFault = .none) { self.fault = fault }

    func run(_ inputs: [String: InferenceTensor], outputs: [String]) throws -> [String: InferenceTensor] {
        runs += 1
        if fault == .failing { throw DesktopPartError.boom }
        let input = inputs.values.first!
        var bits = DesktopPartBits()
        bits.tensor(input)
        inputHash = bits.hash
        let height = input.shape[2], width = input.shape[3], plane = height * width
        let otherBase = 8 * plane, sumBase = 9 * plane, phaseXBase = 11 * plane
        var values = [Float](repeating: 0, count: 4 * plane)
        for c in 0..<4 {
            for i in 0..<plane {
                let coarse = input.values[(4 + c) * plane + i]
                var value = coarse
                if c < 3 {
                    value += 0.12 * (input.values[c * plane + i] - 0.5) * coarse
                } else {
                    value += 0.03 * coarse * (1 - coarse)
                }
                value += 0.04 * coarse * input.values[otherBase + i]
                    * (1 + input.values[sumBase + i] * 0.1)
                let x = i % width, y = i / width
                value += 0.01 * input.values[phaseXBase + y * width + x]
                    * Float(y + 1) / Float(height)
                values[c * plane + i] = value
            }
        }
        if fault == .nanFirst && runs == 1 { values[0] = .nan }
        var outHeight = height
        if fault == .wrongSize {
            outHeight = max(1, height - 1)
            values = Array(values[0..<(4 * outHeight * width)])
        }
        return [outputs[0]: InferenceTensor(shape: [1, 4, outHeight, width], values: values)]
    }

    func runBatch(_ inputs: [[String: InferenceTensor]], outputs: [String]) throws -> [[String: InferenceTensor]] {
        batchSizes.append(inputs.count)
        return try inputs.map { try run($0, outputs: outputs) }
    }
}

private struct DesktopPartRandom {
    var state: UInt64
    mutating func next() -> UInt64 {
        state = state &* 6364136223846793005 &+ 1442695040888963407
        return state >> 11
    }
    mutating func range(_ low: Int, _ high: Int) -> Int {
        low + Int(next() % UInt64(high - low + 1))
    }
    mutating func pick<T>(_ values: [T]) -> T {
        values[Int(next() % UInt64(values.count))]
    }
}

private let desktopBodyTags = [
    "front hair", "back hair", "head", "neck", "neckwear", "topwear", "handwear", "bottomwear",
    "legwear", "footwear", "tail", "wings", "objects",
]
private let desktopHeadTags = [
    "headwear", "face", "irides", "eyebrow", "eyewhite", "eyelash", "eyewear", "ears", "earwear",
    "nose", "mouth",
]
private let desktopDrawOrder = [
    "wings", "back hair", "tail", "legwear", "footwear", "bottomwear", "topwear", "neck",
    "neckwear", "handwear", "head", "ears", "earwear", "face", "nose", "mouth", "eyewhite",
    "irides", "eyelash", "eyebrow", "eyewear", "front hair", "headwear", "objects",
]

private func desktopPartDescription(
    bodyHeight: Int, bodyWidth: Int, headHeight: Int, headWidth: Int,
    tile: Int, overlap: Int, factor: Float, cull: Float,
    longSide: Int, multiple: Int, missing: String?
) throws -> PartModelDescription {
    let order = desktopDrawOrder.filter { name in missing.map { name != $0 } ?? true }
    func net(_ name: String, _ height: Int, _ width: Int, _ tags: [String]) -> [String: Any] {
        ["model": name, "onnx": name, "input": "src", "output": "layers",
         "height": height, "width": width, "tags": tags]
    }
    let object: [String: Any] = [
        "format": 1, "name": "made", "version": "1",
        "canvasLongSide": longSide, "canvasMultiple": multiple,
        "body": net("body.mlmodelc", bodyHeight, bodyWidth, desktopBodyTags),
        "head": net("head.mlmodelc", headHeight, headWidth, desktopHeadTags),
        "refiner": ["model": "refiner.mlmodelc", "onnx": "refiner.mlmodelc",
                    "input": "tile_in", "output": "rgba_out",
                    "tile": tile, "overlap": overlap, "factor": factor, "cull": cull],
        "drawOrder": order,
    ]
    let data = try JSONSerialization.data(withJSONObject: object)
    return try JSONDecoder().decode(PartModelDescription.self, from: data)
}

private func desktopPartPicture(width: Int, height: Int, seed: UInt64, border: Int) -> [UInt8] {
    var random = DesktopPartRandom(state: seed)
    var rgba = [UInt8](repeating: 0, count: width * height * 4)
    for y in border..<(height - border) {
        for x in border..<(width - border) {
            let i = (y * width + x) * 4
            rgba[i] = UInt8(random.next() & 0xff)
            rgba[i + 1] = UInt8(random.next() & 0xff)
            rgba[i + 2] = UInt8(random.next() & 0xff)
            rgba[i + 3] = 255
        }
    }
    return rgba
}

private func desktopBitsEqual(_ a: [Float], _ b: [Float]) -> Bool {
    guard a.count == b.count else { return false }
    for i in a.indices where a[i].bitPattern != b[i].bitPattern { return false }
    return true
}

/// Fixed-seed, 20-iteration comparison of the Rust part decomposition with
/// Swift, including every model input, refiner batch size, layer, canvas,
/// mapping, head box and kept depth input. Runs on Windows CI too.
@Test func rustPartDecompositionParityTwentySeeds() throws {
    var random = DesktopPartRandom(state: 0x9E37_79B9_7F4A_7C15)
    for trial in 0..<20 {
        let width = random.range(4, 5)
        let height = random.range(18, 22)
        let border = trial % 4 == 0 && width > 4 ? 1 : 0
        let rgba = desktopPartPicture(width: width, height: height,
                                      seed: UInt64(trial) &* 104_729 &+ 17, border: border)
        let tile: Int = trial % 2 == 0 ? 32 : 64
        let overlap = tile == 64 ? random.pick([4, 8]) : random.pick([2, 4])
        let factor = Float(random.pick([2, 3, 4]))
        let cull = Float(random.pick([0.005, 0.05, 0.3]))
        let longSide = trial % 9 == 0 ? 300 : 256
        let multiple = random.pick([8, 16, 32])
        let bodyHeight = random.pick([16, 32])
        let bodyWidth = 16
        let headHeight = random.pick([16, 32])
        let headWidth = 16
        let missing: String? = trial % 4 == 0 ? random.pick(["nose", "face", "head", "headwear"]) : nil
        let description = try desktopPartDescription(
            bodyHeight: bodyHeight, bodyWidth: bodyWidth, headHeight: headHeight, headWidth: headWidth,
            tile: tile, overlap: overlap, factor: factor, cull: cull,
            longSide: longSide, multiple: multiple, missing: missing)
        let keepsDepth = trial % 2 == 0
        let batch = random.pick([1, 2, 3, 8])
        var activeBody: [Int] = []
        if trial % 5 != 0 { activeBody.append(2) } // "head" in the body pass
        let extras = [0, 1, 3, 5, 8, 10, 12].filter { _ in random.next() % 2 == 0 }.prefix(1)
        activeBody.append(contentsOf: extras)
        if activeBody.isEmpty { activeBody.append(5) }
        let activeHead = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10].filter { _ in random.next() % 4 == 0 }.prefix(2)
        let activeHeadFinal = activeHead.isEmpty ? [1] : Array(activeHead)

        let swiftBody = DesktopPartStudent(parts: 13, active: activeBody, seed: trial)
        let swiftHead = DesktopPartStudent(parts: 11, active: activeHeadFinal, seed: trial + 100)
        let swiftRefiner = DesktopPartRefiner()
        let swift = try PartDecomposer(description: description, body: swiftBody, head: swiftHead,
                                       refiner: swiftRefiner, backend: .swift)
        let rustBody = DesktopPartStudent(parts: 13, active: activeBody, seed: trial)
        let rustHead = DesktopPartStudent(parts: 11, active: activeHeadFinal, seed: trial + 100)
        let rustRefiner = DesktopPartRefiner()
        let rust = try PartDecomposer(description: description, body: rustBody, head: rustHead,
                                      refiner: rustRefiner, backend: .rust)
        swift.refinerBatch = batch
        rust.refinerBatch = batch
        let a = try swift.decompose(rgba: rgba, width: width, height: height,
                                    keepsDepthInput: keepsDepth)
        let b = try rust.decompose(rgba: rgba, width: width, height: height,
                                   keepsDepthInput: keepsDepth)
        let label = "trial \(trial)"
        #expect(a.layers == b.layers, "\(label) layers")
        #expect(a.canvas == b.canvas, "\(label) canvas")
        #expect(a.mapping == b.mapping, "\(label) mapping")
        #expect(a.tags == b.tags, "\(label) tags")
        #expect(a.headBox == b.headBox, "\(label) headBox")
        #expect(a.timings["refiner_tiles"] == b.timings["refiner_tiles"], "\(label) refiner tiles")
        #expect(Set(b.timings.keys) == ["body_ms", "head_ms", "refiner_ms", "refiner_tiles",
                                       "refiner_model_ms", "total_ms"], "\(label) timings keys")
        #expect(swiftBody.inputHash == rustBody.inputHash, "\(label) body input")
        #expect(swiftHead.inputHash == rustHead.inputHash, "\(label) head input")
        #expect(swiftHead.runs == rustHead.runs, "\(label) head runs")
        #expect(swiftRefiner.inputHash == rustRefiner.inputHash, "\(label) refiner input")
        #expect(swiftRefiner.batchSizes == rustRefiner.batchSizes, "\(label) refiner batches")
        #expect(swiftRefiner.runs == rustRefiner.runs, "\(label) refiner runs")
        switch (a.depthInput, b.depthInput) {
        case (nil, nil):
            break
        case let (x?, y?):
            #expect(x.frame == y.frame, "\(label) depth frame")
            #expect(desktopBitsEqual(x.picture, y.picture), "\(label) depth picture")
            #expect(x.alphas == y.alphas, "\(label) depth alphas")
        default:
            Issue.record("\(label) depthInput presence differs")
        }
    }
}

#if DEBUG
private func desktopPartCounts(_ body: () throws -> Void) rethrows -> (rust: Int, fallback: Int) {
    RustCoreActivity.beginThreadCapture()
    defer { RustCoreActivity.endThreadCapture() }
    try body()
    return RustCoreActivity.threadCounts(.partDecompose)
}

private func desktopSameParts(_ a: PartLayers, _ b: PartLayers, _ label: String) {
    #expect(a.layers == b.layers, "\(label) layers")
    #expect(a.canvas == b.canvas, "\(label) canvas")
    #expect(a.mapping == b.mapping, "\(label) mapping")
    #expect(a.headBox == b.headBox, "\(label) headBox")
    #expect(a.timings["refiner_tiles"] == b.timings["refiner_tiles"], "\(label) tiles")
    #expect(Set(a.timings.keys) == ["body_ms", "head_ms", "refiner_ms", "refiner_tiles",
                                   "refiner_model_ms", "total_ms"], "\(label) timing keys")
    switch (a.depthInput, b.depthInput) {
    case (nil, nil):
        break
    case let (x?, y?):
        #expect(x.frame == y.frame, "\(label) depth frame")
        #expect(x.alphas == y.alphas, "\(label) depth alphas")
        #expect(desktopBitsEqual(x.picture, y.picture), "\(label) depth picture")
    default:
        Issue.record("\(label) depthInput presence differs")
    }
}

private func desktopSparseDescription() throws -> PartModelDescription {
    try desktopPartDescription(bodyHeight: 16, bodyWidth: 16, headHeight: 16, headWidth: 16,
                               tile: 64, overlap: 8, factor: 4, cull: 0.005,
                               longSide: 256, multiple: 64, missing: nil)
}

private func desktopSparsePicture() -> (rgba: [UInt8], width: Int, height: Int) {
    (desktopPartPicture(width: 12, height: 20, seed: 31, border: 0), 12, 20)
}

private final class DesktopPartFlag: @unchecked Sendable {
    var value = false
}

@Test func rustPartDecompositionErrorsHooksAndCounts() throws {
    let description = try desktopSparseDescription()
    let picture = desktopSparsePicture()
    let bodyActive = [1, 2, 5], headActive = [0, 1]
    func make(_ backend: CoreBackend, bodyFault: DesktopPartFault = .none,
              headFault: DesktopPartFault = .none,
              refinerFault: DesktopPartFault = .none,
              bodyHook: (@Sendable () -> Void)? = nil) throws -> (PartDecomposer, DesktopPartStudent,
                                                                  DesktopPartStudent, DesktopPartRefiner) {
        let body = DesktopPartStudent(parts: 13, active: bodyActive, seed: 0, fault: bodyFault)
        let head = DesktopPartStudent(parts: 11, active: headActive, seed: 0, fault: headFault)
        let refiner = DesktopPartRefiner(fault: refinerFault)
        if let bodyHook { body.onRun = bodyHook }
        let decomposer = try PartDecomposer(description: description, body: body, head: head,
                                            refiner: refiner, backend: backend)
        decomposer.refinerBatch = 2
        return (decomposer, body, head, refiner)
    }
    let (swift, _, _, _) = try make(.swift)
    let swiftCounts = desktopPartCounts {
        _ = try? swift.decompose(rgba: picture.rgba, width: picture.width, height: picture.height,
                                 keepsDepthInput: true)
    }
    let expected = try swift.decompose(rgba: picture.rgba, width: picture.width,
                                       height: picture.height, keepsDepthInput: true)
    #expect(swiftCounts.rust == 0 && swiftCounts.fallback == 0)

    let (rust, _, _, _) = try make(.rust)
    var result: PartLayers!
    var counts = desktopPartCounts {
        result = try? rust.decompose(rgba: picture.rgba, width: picture.width,
                                     height: picture.height, keepsDepthInput: true)
    }
    #expect(counts.rust == 1 && counts.fallback == 0, "rust: \(counts)")
    desktopSameParts(expected, result, "rust")

    // First, middle and last hand-off failures restart in Swift once.
    let (probe, probeBody, probeHead, probeRefiner) = try make(.rust)
    counts = desktopPartCounts {
        _ = try? probe.decompose(rgba: picture.rgba, width: picture.width, height: picture.height)
    }
    #expect(counts.rust == 1 && counts.fallback == 0)
    let handoffs = 1 + (probeHead.runs > 0 ? 1 : 0) + probeRefiner.batchSizes.count
    #expect(probeBody.runs == 1 && handoffs >= 3, "handoffs \(handoffs)")
    for index in [0, handoffs / 2, handoffs - 1] {
        let (decomposer, _, _, _) = try make(.rust)
        RustInferTestHooks.failNext(.partDecompose, after: index)
        var fallback: PartLayers!
        counts = desktopPartCounts {
            fallback = try? decomposer.decompose(rgba: picture.rgba, width: picture.width,
                                                 height: picture.height, keepsDepthInput: true)
        }
        #expect(counts.rust == 0 && counts.fallback == 1, "hook \(index): \(counts)")
        desktopSameParts(expected, fallback, "hook \(index)")
    }

    // Model failures propagate unchanged.
    for (bodyFault, headFault, refinerFault, label) in [
        (DesktopPartFault.failing, DesktopPartFault.none, DesktopPartFault.none, "body"),
        (DesktopPartFault.none, DesktopPartFault.failing, DesktopPartFault.none, "head"),
        (DesktopPartFault.none, DesktopPartFault.none, DesktopPartFault.failing, "refiner"),
    ] {
        let (decomposer, _, _, _) = try make(.rust, bodyFault: bodyFault, headFault: headFault,
                                             refinerFault: refinerFault)
        counts = desktopPartCounts {
            do {
                _ = try decomposer.decompose(rgba: picture.rgba, width: picture.width,
                                             height: picture.height)
                Issue.record("\(label) did not throw")
            } catch let error as DesktopPartError {
                #expect(error == .boom)
            } catch { Issue.record("\(label) wrong error \(error)") }
        }
        #expect(counts.rust == 0 && counts.fallback == 0, "\(label): \(counts)")
    }

    // Wrong answer sizes throw the same Swift errors without a fallback.
    for (bodyFault, headFault, refinerFault, expectedName, label) in [
        (DesktopPartFault.wrongSize, DesktopPartFault.none, DesktopPartFault.none, "layers size", "body size"),
        (DesktopPartFault.none, DesktopPartFault.wrongSize, DesktopPartFault.none, "layers size", "head size"),
        (DesktopPartFault.none, DesktopPartFault.none, DesktopPartFault.wrongSize, "refined tile", "refiner size"),
    ] {
        let (decomposer, _, _, _) = try make(.rust, bodyFault: bodyFault, headFault: headFault,
                                             refinerFault: refinerFault)
        counts = desktopPartCounts {
            do {
                _ = try decomposer.decompose(rgba: picture.rgba, width: picture.width,
                                             height: picture.height)
                Issue.record("\(label) did not throw")
            } catch let error as PartDecompositionError {
                if case .unexpectedOutput(let name) = error {
                    #expect(name == expectedName)
                } else {
                    Issue.record("\(label) wrong PartDecompositionError \(error)")
                }
            } catch { Issue.record("\(label) wrong error \(error)") }
        }
        #expect(counts.rust == 0 && counts.fallback == 0, "\(label): \(counts)")
    }

    // NaN answers fail in Rust without crashing, then Swift restarts once.
    for (bodyFault, headFault, refinerFault, label) in [
        (DesktopPartFault.nanFirst, DesktopPartFault.none, DesktopPartFault.none, "body NaN"),
        (DesktopPartFault.none, DesktopPartFault.nanFirst, DesktopPartFault.none, "head NaN"),
        (DesktopPartFault.none, DesktopPartFault.none, DesktopPartFault.nanFirst, "refiner NaN"),
    ] {
        let (decomposer, _, _, _) = try make(.rust, bodyFault: bodyFault, headFault: headFault,
                                             refinerFault: refinerFault)
        var fallback: PartLayers!
        counts = desktopPartCounts {
            fallback = try? decomposer.decompose(rgba: picture.rgba, width: picture.width,
                                                 height: picture.height, keepsDepthInput: true)
        }
        #expect(counts.rust == 0 && counts.fallback == 1, "\(label): \(counts)")
        desktopSameParts(expected, fallback, label)
    }

    // Cancellation propagates without a fallback or success count.
    let (immediate, _, _, _) = try make(.rust)
    counts = desktopPartCounts {
        do {
            _ = try immediate.decompose(rgba: picture.rgba, width: picture.width,
                                        height: picture.height, isCancelled: { true })
            Issue.record("cancel did not throw")
        } catch is CancellationError {
        } catch { Issue.record("wrong cancel error \(error)") }
    }
    #expect(counts.rust == 0 && counts.fallback == 0, "cancel: \(counts)")
    let flag = DesktopPartFlag()
    let (during, body, _, _) = try make(.rust, bodyHook: { flag.value = true })
    counts = desktopPartCounts {
        do {
            _ = try during.decompose(rgba: picture.rgba, width: picture.width, height: picture.height,
                                     isCancelled: { flag.value })
            Issue.record("cancel during body did not throw")
        } catch is CancellationError {
        } catch { Issue.record("wrong cancel error \(error)") }
    }
    #expect(counts.rust == 0 && counts.fallback == 0, "body cancel: \(counts)")
    #expect(body.runs == 1)
}
#endif
#endif
