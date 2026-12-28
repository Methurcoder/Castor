#if CASTOR_RUST_CORE
import ArilsCore
import ArilsInference
import ArilsRigPortable
import Foundation
import Testing
@testable import ArilsPartInference

private struct PartBits {
    var hash: UInt64 = 0xcbf2_9ce4_8422_2325
    mutating func add(_ value: UInt64) {
        hash = (hash ^ value) &* 0x100_0000_01b3
        hash ^= hash >> 29
    }
    mutating func float(_ value: Float) { add(UInt64(value.bitPattern)) }
    mutating func int(_ value: Int) { add(UInt64(bitPattern: Int64(value))) }
    mutating func tensor(_ tensor: InferenceTensor) {
        for dimension in tensor.shape { int(dimension) }
        for value in tensor.values { float(value) }
    }
    mutating func bytes(_ bytes: [UInt8]) {
        int(bytes.count)
        for byte in bytes {
            hash = (hash ^ UInt64(byte)) &* 0x0000_0100_0000_01b3
        }
    }
}

private final class PartTestStudent: InferenceModel, @unchecked Sendable {
    let parts: Int
    let seed: Int
    let emptyHead: Bool
    private(set) var runs = 0
    private(set) var inputHash: UInt64 = 0xcbf2_9ce4_8422_2325

    init(parts: Int, seed: Int = 0, emptyHead: Bool = false) {
        self.parts = parts
        self.seed = seed
        self.emptyHead = emptyHead
    }

    func run(_ inputs: [String: InferenceTensor], outputs: [String]) throws -> [String: InferenceTensor] {
        runs += 1
        let input = inputs.values.first!
        let height = input.shape[2], width = input.shape[3], plane = height * width
        var bits = PartBits()
        bits.tensor(input)
        inputHash = bits.hash
        var values = [Float](repeating: 0, count: parts * 4 * plane)
        for k in 0..<parts {
            let band = k % 5
            for y in 0..<height {
                for x in 0..<width {
                    let i = y * width + x
                    let inputAlpha = input.values[3 * plane + i]
                    var alpha: Float = 0
                    if k == 2, seed % 3 != 1 {
                        if !emptyHead && x >= width / 4 && x < width * 3 / 4 && y >= height / 5 && y < height / 2 {
                            alpha = inputAlpha
                        }
                    } else {
                        if x * 5 / max(width, 1) == band {
                            alpha = min(1, inputAlpha * 0.9)
                        }
                        if k % 7 == 0 && x > width / 4 && x < width * 3 / 4
                            && y > height / 4 && y < height * 3 / 4 {
                            alpha = max(alpha, inputAlpha)
                        }
                    }
                    values[(k * 4 + 3) * plane + i] = alpha
                    for c in 0..<3 {
                        let base = input.values[c * plane + i]
                        let tint = Float((k * 37 + c * 11 + seed * 13) % 17) / 17.0
                        values[(k * 4 + c) * plane + i] = min(max(base * (0.6 + 0.2 * tint) + tint * 0.1, -0.05), 1.05)
                    }
                }
            }
        }
        return [outputs[0]: InferenceTensor(shape: [1, parts * 4, height, width], values: values)]
    }
}

private final class PartTestRefiner: InferenceModel, @unchecked Sendable {
    private(set) var runs = 0
    private(set) var batchSizes: [Int] = []
    private(set) var inputHash: UInt64 = 0xcbf2_9ce4_8422_2325

    func run(_ inputs: [String: InferenceTensor], outputs: [String]) throws -> [String: InferenceTensor] {
        runs += 1
        let input = inputs.values.first!
        let height = input.shape[2], width = input.shape[3], plane = height * width
        var bits = PartBits()
        bits.tensor(input)
        inputHash = bits.hash
        var values = [Float](repeating: 0, count: 4 * plane)
        let phaseY = input.values[10 * plane], phaseX = input.values[11 * plane]
        _ = phaseY
        _ = phaseX
        for c in 0..<4 {
            for i in 0..<plane {
                let coarse = input.values[(4 + c) * plane + i]
                var value = coarse
                if c < 3 {
                    value += 0.1 * (input.values[c * plane + i] - 0.5) * coarse
                } else {
                    value += 0.02 * coarse * (1 - coarse)
                }
                value += 0.05 * coarse * input.values[8 * plane + i]
                    * (1 + input.values[9 * plane + i] * 0.1)
                value += 0.01 * input.values[10 * plane + i] * input.values[11 * plane + i]
                values[c * plane + i] = value
            }
        }
        return [outputs[0]: InferenceTensor(shape: [1, 4, height, width], values: values)]
    }

    func runBatch(_ inputs: [[String: InferenceTensor]], outputs: [String]) throws -> [[String: InferenceTensor]] {
        batchSizes.append(inputs.count)
        return try inputs.map { try run($0, outputs: outputs) }
    }
}

func partTestDescription(tile: Int = 64, overlap: Int = 8, factor: Float = 4,
                                 longSide: Int = 256, multiple: Int = 64,
                                 missing: String? = nil) -> PartModelDescription {
    let body = ["front hair", "back hair", "head", "neck", "neckwear", "topwear", "handwear",
                "bottomwear", "legwear", "footwear", "tail", "wings", "objects"]
    let head = ["headwear", "face", "irides", "eyebrow", "eyewhite", "eyelash", "eyewear", "ears",
                "earwear", "nose", "mouth"]
    let order = ["wings", "back hair", "tail", "legwear", "footwear", "bottomwear", "topwear", "neck",
                 "neckwear", "handwear", "head", "ears", "earwear", "face", "nose", "mouth", "eyewhite",
                 "irides", "eyelash", "eyebrow", "eyewear", "front hair", "headwear", "objects"]
        .filter { name in missing.map { name != $0 } ?? true }
    return PartModelDescription(
        format: 1, name: "test", version: "0", precision: "fp32",
        canvasLongSide: longSide, canvasMultiple: multiple,
        body: .init(model: "b.mlmodelc", onnx: "b.onnx", input: "src", output: "layers",
                    height: 48, width: 24, tags: body, cropThreshold: 15 / 255),
        head: .init(model: "h.mlmodelc", onnx: "h.onnx", input: "src", output: "layers",
                    height: 32, width: 32, tags: head, cropThreshold: nil),
        refiner: .init(model: "r.mlmodelc", onnx: "r.onnx", input: "tile_in", output: "rgba_out",
                       tile: tile, overlap: overlap, factor: factor, cull: 0.005),
        drawOrder: order)
}

func partTestPicture(width: Int = 60, height: Int = 80, seed: UInt64 = 17) -> [UInt8] {
    var state = seed
    func next() -> UInt64 {
        state = state &* 6364136223846793005 &+ 1442695040888963407
        return state >> 11
    }
    var rgba = [UInt8](repeating: 0, count: width * height * 4)
    let marginX = min(8, max(0, (width - 1) / 4))
    let marginY = min(8, max(0, (height - 1) / 4))
    for y in marginY..<(height - marginY) {
        for x in marginX..<(width - marginX) {
            let i = (y * width + x) * 4
            rgba[i] = UInt8((x * 3 + Int(next() % 31)) & 0xff)
            rgba[i + 1] = UInt8((y * 2 + Int(next() % 29)) & 0xff)
            rgba[i + 2] = UInt8((x + y + Int(next() % 17)) & 0xff)
            rgba[i + 3] = 255
        }
    }
    return rgba
}

func partBitsEqual(_ a: [Float], _ b: [Float]) -> Bool {
    guard a.count == b.count else { return false }
    for i in a.indices where a[i].bitPattern != b[i].bitPattern { return false }
    return true
}

private func expectPartsEqual(_ swift: PartLayers, _ rust: PartLayers,
                              _ swiftBody: PartTestStudent, _ rustBody: PartTestStudent,
                              _ swiftHead: PartTestStudent, _ rustHead: PartTestStudent,
                              _ swiftRefiner: PartTestRefiner, _ rustRefiner: PartTestRefiner,
                              _ label: String) {
    #expect(swift.tags == rust.tags, "\(label) tags")
    #expect(swift.width == rust.width && swift.height == rust.height, "\(label) size")
    #expect(swift.layers.count == rust.layers.count, "\(label) layer count")
    for index in swift.layers.indices {
        #expect(swift.layers[index] == rust.layers[index], "\(label) layer \(index)")
    }
    #expect(swift.canvas == rust.canvas, "\(label) canvas")
    #expect(swift.mapping == rust.mapping, "\(label) mapping")
    #expect(swift.headBox == rust.headBox, "\(label) headBox")
    #expect(Set(swift.timings.keys) == ["body_ms", "head_ms", "refiner_ms", "refiner_tiles",
                                       "refiner_model_ms", "total_ms"], "\(label) timings keys")
    #expect(swift.timings["refiner_tiles"] == rust.timings["refiner_tiles"], "\(label) refiner_tiles")
    #expect(swiftBody.inputHash == rustBody.inputHash, "\(label) body input")
    #expect(swiftHead.inputHash == rustHead.inputHash, "\(label) head input")
    #expect(swiftHead.runs == rustHead.runs, "\(label) head runs")
    #expect(swiftRefiner.inputHash == rustRefiner.inputHash, "\(label) refiner input")
    #expect(swiftRefiner.batchSizes == rustRefiner.batchSizes, "\(label) refiner batches")
    #expect(swiftRefiner.runs == rustRefiner.runs, "\(label) refiner runs")
    switch (swift.depthInput, rust.depthInput) {
    case (nil, nil):
        break
    case let (a?, b?):
        #expect(a.frame == b.frame, "\(label) depth frame")
        #expect(partBitsEqual(a.picture, b.picture), "\(label) depth picture")
        #expect(a.alphas == b.alphas, "\(label) depth alphas")
    default:
        Issue.record("\(label) depthInput presence differs")
    }
}

@Test func rustAndSwiftPartDecompositionMatchBasic() throws {
    let description = partTestDescription()
    let rgba = partTestPicture()
    let width = 60, height = 80
    let swiftBody = PartTestStudent(parts: 13), swiftHead = PartTestStudent(parts: 11)
    let swiftRefiner = PartTestRefiner()
    let swift = try PartDecomposer(description: description, body: swiftBody, head: swiftHead,
                                   refiner: swiftRefiner, backend: .swift)
    let rustBody = PartTestStudent(parts: 13), rustHead = PartTestStudent(parts: 11)
    let rustRefiner = PartTestRefiner()
    let rust = try PartDecomposer(description: description, body: rustBody, head: rustHead,
                                  refiner: rustRefiner, backend: .rust)
    swift.refinerBatch = 3
    rust.refinerBatch = 3
    let a = try swift.decompose(rgba: rgba, width: width, height: height, keepsDepthInput: true)
    let b = try rust.decompose(rgba: rgba, width: width, height: height, keepsDepthInput: true)
    expectPartsEqual(a, b, swiftBody, rustBody, swiftHead, rustHead, swiftRefiner, rustRefiner, "basic")
}

private func runPartParityCase(label: String, description: PartModelDescription,
                               rgba: [UInt8], width: Int, height: Int,
                               seed: Int, emptyHead: Bool = false,
                               batch: Int = 8, keepsDepth: Bool = true,
                               bodySize: (Int, Int)? = nil, headSize: (Int, Int)? = nil) throws {
    var description = description
    if let bodySize {
        description.body.height = bodySize.0
        description.body.width = bodySize.1
    }
    if let headSize {
        description.head.height = headSize.0
        description.head.width = headSize.1
    }
    let swiftBody = PartTestStudent(parts: 13, seed: seed, emptyHead: emptyHead)
    let swiftHead = PartTestStudent(parts: 11, seed: seed, emptyHead: emptyHead)
    let swiftRefiner = PartTestRefiner()
    let swift = try PartDecomposer(description: description, body: swiftBody, head: swiftHead,
                                   refiner: swiftRefiner, backend: .swift)
    let rustBody = PartTestStudent(parts: 13, seed: seed, emptyHead: emptyHead)
    let rustHead = PartTestStudent(parts: 11, seed: seed, emptyHead: emptyHead)
    let rustRefiner = PartTestRefiner()
    let rust = try PartDecomposer(description: description, body: rustBody, head: rustHead,
                                  refiner: rustRefiner, backend: .rust)
    swift.refinerBatch = batch
    rust.refinerBatch = batch
    let a = try swift.decompose(rgba: rgba, width: width, height: height, keepsDepthInput: keepsDepth)
    let b = try rust.decompose(rgba: rgba, width: width, height: height, keepsDepthInput: keepsDepth)
    expectPartsEqual(a, b, swiftBody, rustBody, swiftHead, rustHead, swiftRefiner, rustRefiner, label)
}

@Test func rustAndSwiftPartDecompositionMatchVariations() throws {
    let picture = partTestPicture()
    let smallPicture = partTestPicture(width: 37, height: 53, seed: 5)
    let tinyPicture = partTestPicture(width: 5, height: 7, seed: 9)
    try runPartParityCase(label: "no-head-batch1",
                          description: partTestDescription(), rgba: picture, width: 60, height: 80,
                          seed: 2, emptyHead: true, batch: 1)
    try runPartParityCase(label: "missing-nose-factor3",
                          description: partTestDescription(tile: 32, overlap: 4, factor: 3,
                                                           longSide: 512, multiple: 32, missing: "nose"),
                          rgba: smallPicture, width: 37, height: 53, seed: 3, batch: 2, keepsDepth: false)
    try runPartParityCase(label: "missing-face-factor2",
                          description: partTestDescription(tile: 32, overlap: 6, factor: 2,
                                                           longSide: 256, multiple: 64, missing: "face"),
                          rgba: smallPicture, width: 37, height: 53, seed: 4, batch: 5)
    try runPartParityCase(label: "missing-head",
                          description: partTestDescription(tile: 64, overlap: 8, factor: 4,
                                                           longSide: 256, multiple: 32, missing: "head"),
                          rgba: picture, width: 60, height: 80, seed: 5, batch: 4)
    try runPartParityCase(label: "cull-all",
                          description: { var d = partTestDescription(); d.refiner.cull = 1.1; return d }(),
                          rgba: tinyPicture, width: 5, height: 7, seed: 6, batch: 3)
    try runPartParityCase(label: "tiny-images",
                          description: partTestDescription(tile: 16, overlap: 2, factor: 1,
                                                           longSide: 256, multiple: 1),
                          rgba: tinyPicture, width: 5, height: 7, seed: 7, batch: 8,
                          bodySize: (16, 16), headSize: (16, 16))
    let widePicture = partTestPicture(width: 90, height: 23, seed: 12)
    try runPartParityCase(label: "wide-picture",
                          description: partTestDescription(tile: 32, overlap: 8, factor: 4,
                                                           longSide: 300, multiple: 7),
                          rgba: widePicture, width: 90, height: 23, seed: 8, batch: 2,
                          bodySize: (64, 32), headSize: (48, 48))
}

enum PartTestError: Error, Equatable {
    case boom
}

final class PartTestSparseStudent: InferenceModel, @unchecked Sendable {
    enum Behavior { case normal, failing, wrongSize, missingOutput, nanFirst, nanAlways }
    let parts: Int
    let active: Set<Int>
    let behavior: Behavior
    let seed: Int
    private(set) var runs = 0
    var onRun: (@Sendable () -> Void)?

    init(parts: Int, active: [Int], behavior: Behavior = .normal, seed: Int = 0) {
        self.parts = parts
        self.active = Set(active)
        self.behavior = behavior
        self.seed = seed
    }

    func run(_ inputs: [String: InferenceTensor], outputs: [String]) throws -> [String: InferenceTensor] {
        runs += 1
        onRun?()
        if behavior == .failing { throw PartTestError.boom }
        let input = inputs.values.first!
        let height = input.shape[2], width = input.shape[3], plane = height * width
        var values = [Float](repeating: 0, count: parts * 4 * plane)
        for k in 0..<parts {
            let isActive = active.contains(k)
            for i in 0..<plane {
                values[(k * 4 + 3) * plane + i] = isActive ? input.values[3 * plane + i] * 0.8 : 0
                for c in 0..<3 {
                    let base = input.values[c * plane + i]
                    let tint = Float((k * 29 + c * 7 + seed * 5) % 13) / 13.0
                    values[(k * 4 + c) * plane + i] = min(max(base * 0.7 + tint * 0.2, -0.05), 1.05)
                }
            }
        }
        if behavior == .nanFirst && runs == 1 { values = [Float](repeating: .nan, count: values.count) }
        if behavior == .nanAlways { values = [Float](repeating: .nan, count: values.count) }
        if behavior == .missingOutput { return [:] }
        var outHeight = height
        if behavior == .wrongSize {
            outHeight = max(1, height - 1)
            values = Array(values[0..<(parts * 4 * outHeight * width)])
        }
        return [outputs[0]: InferenceTensor(shape: [1, parts * 4, outHeight, width], values: values)]
    }
}

final class PartTestSparseRefiner: InferenceModel, @unchecked Sendable {
    enum Behavior { case normal, failing, wrongSize, nanFirst }
    let behavior: Behavior
    private(set) var runs = 0
    private(set) var batchSizes: [Int] = []
    var onRun: (@Sendable () -> Void)?

    init(behavior: Behavior = .normal) { self.behavior = behavior }

    func run(_ inputs: [String: InferenceTensor], outputs: [String]) throws -> [String: InferenceTensor] {
        runs += 1
        onRun?()
        if behavior == .failing { throw PartTestError.boom }
        let input = inputs.values.first!
        let height = input.shape[2], width = input.shape[3], plane = height * width
        var values = [Float](repeating: 0, count: 4 * plane)
        for c in 0..<4 {
            for i in 0..<plane {
                let coarse = input.values[(4 + c) * plane + i]
                var value = coarse
                if c < 3 {
                    value += 0.1 * (input.values[c * plane + i] - 0.5) * coarse
                } else {
                    value += 0.02 * coarse * (1 - coarse)
                }
                value += 0.05 * coarse * input.values[8 * plane + i]
                    * (1 + input.values[9 * plane + i] * 0.1)
                value += 0.01 * input.values[10 * plane + i] * input.values[11 * plane + i]
                values[c * plane + i] = value
            }
        }
        if behavior == .nanFirst && runs == 1 { values[0] = .nan }
        var outHeight = height
        if behavior == .wrongSize {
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

func sparsePartDescription() -> PartModelDescription {
    var description = partTestDescription(tile: 64, overlap: 8, factor: 4, longSide: 256, multiple: 64)
    description.body.height = 16
    description.body.width = 16
    description.head.height = 16
    description.head.width = 16
    return description
}

func sparsePicture() -> (rgba: [UInt8], width: Int, height: Int) {
    let rgba = partTestPicture(width: 12, height: 20, seed: 21)
    return (rgba, 12, 20)
}

final class PartTestFlag: @unchecked Sendable {
    var value = false
}

private func partCounts(_ body: () throws -> Void) rethrows -> (rust: Int, fallback: Int) {
    RustCoreActivity.beginThreadCapture()
    defer { RustCoreActivity.endThreadCapture() }
    try body()
    return RustCoreActivity.threadCounts(.partDecompose)
}

func expectPartOutputsEqual(_ a: PartLayers, _ b: PartLayers, _ label: String) {
    #expect(a.tags == b.tags, "\(label) tags")
    #expect(a.width == b.width && a.height == b.height, "\(label) size")
    #expect(a.layers == b.layers, "\(label) layers")
    #expect(a.canvas == b.canvas, "\(label) canvas")
    #expect(a.mapping == b.mapping, "\(label) mapping")
    #expect(a.headBox == b.headBox, "\(label) headBox")
    #expect(Set(a.timings.keys) == ["body_ms", "head_ms", "refiner_ms", "refiner_tiles",
                                   "refiner_model_ms", "total_ms"], "\(label) timings keys")
    #expect(a.timings["refiner_tiles"] == b.timings["refiner_tiles"], "\(label) tiles")
    switch (a.depthInput, b.depthInput) {
    case (nil, nil):
        break
    case let (x?, y?):
        #expect(x.frame == y.frame, "\(label) depth frame")
        #expect(partBitsEqual(x.picture, y.picture), "\(label) depth picture")
        #expect(x.alphas == y.alphas, "\(label) depth alphas")
    default:
        Issue.record("\(label) depthInput presence differs")
    }
}

#if DEBUG
@Test func rustPartDecomposeCountsSuccessAndFallback() throws {
    let description = sparsePartDescription()
    let picture = sparsePicture()
    var swiftParts: PartLayers!
    var counts = partCounts {
        let swift = try? PartDecomposer(
            description: description,
            body: PartTestSparseStudent(parts: 13, active: [1, 2, 5]),
            head: PartTestSparseStudent(parts: 11, active: [0, 1]),
            refiner: PartTestSparseRefiner(), backend: .swift)
        swiftParts = try? swift?.decompose(rgba: picture.rgba, width: picture.width,
                                           height: picture.height, keepsDepthInput: true)
    }
    #expect(counts.rust == 0 && counts.fallback == 0, "swift: \(counts)")

    var rustParts: PartLayers!
    counts = partCounts {
        let rust = try? PartDecomposer(
            description: description,
            body: PartTestSparseStudent(parts: 13, active: [1, 2, 5]),
            head: PartTestSparseStudent(parts: 11, active: [0, 1]),
            refiner: PartTestSparseRefiner(), backend: .rust)
        rustParts = try? rust?.decompose(rgba: picture.rgba, width: picture.width,
                                         height: picture.height, keepsDepthInput: true)
    }
    #expect(counts.rust == 1 && counts.fallback == 0, "rust: \(counts)")
    expectPartOutputsEqual(swiftParts, rustParts, "sparse baseline")

    // Empty and invalid images are normal errors, not fallbacks.
    let empty = [UInt8](repeating: 0, count: picture.width * picture.height * 4)
    let rust = try PartDecomposer(
        description: description,
        body: PartTestSparseStudent(parts: 13, active: [1, 2, 5]),
        head: PartTestSparseStudent(parts: 11, active: [0, 1]),
        refiner: PartTestSparseRefiner(), backend: .rust)
    counts = partCounts {
        do {
            _ = try rust.decompose(rgba: empty, width: picture.width, height: picture.height)
            Issue.record("empty image did not throw")
        } catch let error as PartDecompositionError {
            guard case .emptyImage = error else { Issue.record("wrong error \(error)"); return }
        } catch { Issue.record("wrong error \(error)") }
    }
    #expect(counts.rust == 0 && counts.fallback == 0, "empty: \(counts)")
    counts = partCounts {
        do {
            _ = try rust.decompose(rgba: picture.rgba, width: 0, height: picture.height)
            Issue.record("invalid image did not throw")
        } catch let error as PartDecompositionError {
            guard case .invalidImage = error else { Issue.record("invalid error \(error)"); return }
        } catch { Issue.record("wrong error \(error)") }
    }
    #expect(counts.rust == 0 && counts.fallback == 0, "invalid: \(counts)")
}

@Test func rustPartDecomposeOversizedImageFallsBackToSwift() throws {
    let description = sparsePartDescription()
    let width = 66_000, height = 40
    // A small subject keeps the padded canvas small while the picture itself
    // still exceeds the 65,535-pixel side limit.
    var rgba = [UInt8](repeating: 0, count: width * height * 4)
    for y in 8..<24 {
        for x in 33_000..<33_020 {
            let i = (y * width + x) * 4
            rgba[i] = UInt8((x * 3 + y) & 0xff)
            rgba[i + 1] = UInt8((x + y * 5) & 0xff)
            rgba[i + 2] = UInt8((x + y) & 0xff)
            rgba[i + 3] = 255
        }
    }
    let swift = try PartDecomposer(
        description: description,
        body: PartTestSparseStudent(parts: 13, active: [1, 2, 5]),
        head: PartTestSparseStudent(parts: 11, active: [0, 1]),
        refiner: PartTestSparseRefiner(), backend: .swift)
    swift.refinerBatch = 2
    let expected = try swift.decompose(rgba: rgba, width: width, height: height, keepsDepthInput: true)
    let rust = try PartDecomposer(
        description: description,
        body: PartTestSparseStudent(parts: 13, active: [1, 2, 5]),
        head: PartTestSparseStudent(parts: 11, active: [0, 1]),
        refiner: PartTestSparseRefiner(), backend: .rust)
    rust.refinerBatch = 2
    var result: PartLayers!
    let counts = partCounts {
        result = try? rust.decompose(rgba: rgba, width: width, height: height, keepsDepthInput: true)
    }
    #expect(counts.rust == 0 && counts.fallback == 1, "oversized: \(counts)")
    expectPartOutputsEqual(expected, result, "oversized")
}

@Test func rustPartDecomposeHookFailuresFirstMiddleLast() throws {
    let description = sparsePartDescription()
    let picture = sparsePicture()
    let swift = try PartDecomposer(
        description: description,
        body: PartTestSparseStudent(parts: 13, active: [1, 2, 5]),
        head: PartTestSparseStudent(parts: 11, active: [0, 1]),
        refiner: PartTestSparseRefiner(), backend: .swift)
    swift.refinerBatch = 2
    let expected = try swift.decompose(rgba: picture.rgba, width: picture.width,
                                       height: picture.height, keepsDepthInput: true)

    let probeBody = PartTestSparseStudent(parts: 13, active: [1, 2, 5])
    let probeHead = PartTestSparseStudent(parts: 11, active: [0, 1])
    let probeRefiner = PartTestSparseRefiner()
    let probe = try PartDecomposer(description: description, body: probeBody, head: probeHead,
                                   refiner: probeRefiner, backend: .rust)
    probe.refinerBatch = 2
    let probeCounts = partCounts {
        _ = try? probe.decompose(rgba: picture.rgba, width: picture.width,
                                 height: picture.height, keepsDepthInput: true)
    }
    #expect(probeCounts.rust == 1 && probeCounts.fallback == 0, "probe: \(probeCounts)")
    let handoffs = 1 + (probeHead.runs > 0 ? 1 : 0) + probeRefiner.batchSizes.count
    #expect(handoffs >= 3, "need first/middle/last handoffs, got \(handoffs)")
    for index in [0, handoffs / 2, handoffs - 1] {
        let body = PartTestSparseStudent(parts: 13, active: [1, 2, 5])
        let head = PartTestSparseStudent(parts: 11, active: [0, 1])
        let refiner = PartTestSparseRefiner()
        let decomposer = try PartDecomposer(description: description, body: body, head: head,
                                            refiner: refiner, backend: .rust)
        decomposer.refinerBatch = 2
        RustInferTestHooks.failNext(.partDecompose, after: index)
        var result: PartLayers!
        let counts = partCounts {
            result = try? decomposer.decompose(rgba: picture.rgba, width: picture.width,
                                               height: picture.height, keepsDepthInput: true)
        }
        #expect(counts.rust == 0 && counts.fallback == 1, "hook \(index): \(counts)")
        expectPartOutputsEqual(expected, result, "hook \(index)")
        let clean = PartTestSparseStudent(parts: 13, active: [1, 2, 5])
        let cleanHead = PartTestSparseStudent(parts: 11, active: [0, 1])
        let cleanRefiner = PartTestSparseRefiner()
        let reloaded = try PartDecomposer(description: description, body: clean, head: cleanHead,
                                          refiner: cleanRefiner, backend: .rust)
        reloaded.refinerBatch = 2
        let cleanCounts = partCounts {
            _ = try? reloaded.decompose(rgba: picture.rgba, width: picture.width,
                                        height: picture.height, keepsDepthInput: true)
        }
        #expect(cleanCounts.rust == 1 && cleanCounts.fallback == 0, "restored \(index): \(cleanCounts)")
    }
}

@Test func rustPartDecomposeModelFailuresPropagate() throws {
    let description = sparsePartDescription()
    let picture = sparsePicture()
    func checkFailure(_ body: PartTestSparseStudent, _ head: PartTestSparseStudent,
                      _ refiner: PartTestSparseRefiner, _ label: String) throws {
        let decomposer = try PartDecomposer(description: description, body: body, head: head,
                                            refiner: refiner, backend: .rust)
        decomposer.refinerBatch = 2
        let counts = partCounts {
            do {
                _ = try decomposer.decompose(rgba: picture.rgba, width: picture.width,
                                             height: picture.height)
                Issue.record("\(label) did not throw")
            } catch let error as PartTestError {
                #expect(error == .boom)
            } catch { Issue.record("\(label) wrong error \(error)") }
        }
        #expect(counts.rust == 0 && counts.fallback == 0, "\(label): \(counts)")
    }
    try checkFailure(PartTestSparseStudent(parts: 13, active: [1, 2, 5], behavior: .failing),
                     PartTestSparseStudent(parts: 11, active: [0, 1]),
                     PartTestSparseRefiner(), "body")
    try checkFailure(PartTestSparseStudent(parts: 13, active: [1, 2, 5]),
                     PartTestSparseStudent(parts: 11, active: [0, 1], behavior: .failing),
                     PartTestSparseRefiner(), "head")
    try checkFailure(PartTestSparseStudent(parts: 13, active: [1, 2, 5]),
                     PartTestSparseStudent(parts: 11, active: [0, 1]),
                     PartTestSparseRefiner(behavior: .failing), "refiner")
}

@Test func rustPartDecomposeWrongAnswerSizesMatchSwiftErrors() throws {
    let description = sparsePartDescription()
    let picture = sparsePicture()
    func run(_ body: PartTestSparseStudent, _ head: PartTestSparseStudent,
             _ refiner: PartTestSparseRefiner, _ backend: CoreBackend) -> (String?, Bool) {
        let decomposer = try! PartDecomposer(description: description, body: body, head: head,
                                             refiner: refiner, backend: backend)
        do {
            _ = try decomposer.decompose(rgba: picture.rgba, width: picture.width,
                                         height: picture.height)
            return (nil, false)
        } catch let error as PartDecompositionError {
            if case .unexpectedOutput(let name) = error { return (name, true) }
            return ("other", true)
        } catch {
            return ("other error", true)
        }
    }
    for backend in [CoreBackend.swift, CoreBackend.rust] {
        var names: (String?, Bool)!
        var counts = partCounts {
            names = run(PartTestSparseStudent(parts: 13, active: [1, 2, 5], behavior: .wrongSize),
                        PartTestSparseStudent(parts: 11, active: [0, 1]),
                        PartTestSparseRefiner(), backend)
        }
        #expect(names.0 == "layers size" && names.1 == true, "body \(backend): \(String(describing: names))")
        #expect(counts.rust == 0 && counts.fallback == 0, "body \(backend): \(counts)")
        counts = partCounts {
            names = run(PartTestSparseStudent(parts: 13, active: [1, 2, 5]),
                        PartTestSparseStudent(parts: 11, active: [0, 1], behavior: .wrongSize),
                        PartTestSparseRefiner(), backend)
        }
        #expect(names.0 == "layers size" && names.1 == true, "head \(backend): \(String(describing: names))")
        #expect(counts.rust == 0 && counts.fallback == 0, "head \(backend): \(counts)")
        counts = partCounts {
            names = run(PartTestSparseStudent(parts: 13, active: [1, 2, 5]),
                        PartTestSparseStudent(parts: 11, active: [0, 1]),
                        PartTestSparseRefiner(behavior: .wrongSize), backend)
        }
        #expect(names.0 == "refined tile" && names.1 == true, "refiner \(backend): \(String(describing: names))")
        #expect(counts.rust == 0 && counts.fallback == 0, "refiner \(backend): \(counts)")
    }
}

@Test func rustPartDecomposeNaNAndMissingOutputCountFallbackOnce() throws {
    let description = sparsePartDescription()
    let picture = sparsePicture()
    let normalSwift = try PartDecomposer(
        description: description,
        body: PartTestSparseStudent(parts: 13, active: [1, 2, 5]),
        head: PartTestSparseStudent(parts: 11, active: [0, 1]),
        refiner: PartTestSparseRefiner(), backend: .swift)
    normalSwift.refinerBatch = 2
    let expected = try normalSwift.decompose(rgba: picture.rgba, width: picture.width,
                                             height: picture.height, keepsDepthInput: true)

    let cases: [(String, PartTestSparseStudent.Behavior, PartTestSparseStudent.Behavior,
                 PartTestSparseRefiner.Behavior)] = [
        ("body", .nanFirst, .normal, .normal),
        ("head", .normal, .nanFirst, .normal),
        ("refiner", .normal, .normal, .nanFirst),
    ]
    for (label, bodyBehavior, headBehavior, refinerBehavior) in cases {
        let body = PartTestSparseStudent(parts: 13, active: [1, 2, 5], behavior: bodyBehavior)
        let head = PartTestSparseStudent(parts: 11, active: [0, 1], behavior: headBehavior)
        let refiner = PartTestSparseRefiner(behavior: refinerBehavior)
        let decomposer = try PartDecomposer(description: description, body: body, head: head,
                                            refiner: refiner, backend: .rust)
        decomposer.refinerBatch = 2
        var result: PartLayers!
        let counts = partCounts {
            result = try? decomposer.decompose(rgba: picture.rgba, width: picture.width,
                                               height: picture.height, keepsDepthInput: true)
        }
        #expect(counts.rust == 0 && counts.fallback == 1, "\(label) NaN: \(counts)")
        expectPartOutputsEqual(expected, result, "\(label) NaN")
    }

    let missing = try PartDecomposer(
        description: description,
        body: PartTestSparseStudent(parts: 13, active: [1, 2, 5], behavior: .missingOutput),
        head: PartTestSparseStudent(parts: 11, active: [0, 1]),
        refiner: PartTestSparseRefiner(), backend: .rust)
    let counts = partCounts {
        do {
            _ = try missing.decompose(rgba: picture.rgba, width: picture.width, height: picture.height)
            Issue.record("missing output did not throw")
        } catch let error as InferenceError {
            guard case .missingOutput(let name) = error else {
                Issue.record("wrong InferenceError \(error)")
                return
            }
            #expect(name == "layers")
        } catch { Issue.record("wrong error \(error)") }
    }
    #expect(counts.rust == 0 && counts.fallback == 0, "missing output: \(counts)")
}

@Test func rustPartDecomposeCancellationPropagatesWithoutFallback() throws {
    let description = sparsePartDescription()
    let picture = sparsePicture()
    let immediate = try PartDecomposer(
        description: description,
        body: PartTestSparseStudent(parts: 13, active: [1, 2, 5]),
        head: PartTestSparseStudent(parts: 11, active: [0, 1]),
        refiner: PartTestSparseRefiner(), backend: .rust)
    var counts = partCounts {
        do {
            _ = try immediate.decompose(rgba: picture.rgba, width: picture.width,
                                        height: picture.height, isCancelled: { true })
            Issue.record("cancelled start did not throw")
        } catch is CancellationError {
        } catch { Issue.record("wrong error \(error)") }
    }
    #expect(counts.rust == 0 && counts.fallback == 0, "immediate cancel: \(counts)")

    let flag = PartTestFlag()
    let bodyModel = PartTestSparseStudent(parts: 13, active: [1, 2, 5])
    bodyModel.onRun = { flag.value = true }
    let duringBody = try PartDecomposer(
        description: description, body: bodyModel,
        head: PartTestSparseStudent(parts: 11, active: [0, 1]),
        refiner: PartTestSparseRefiner(), backend: .rust)
    counts = partCounts {
        do {
            _ = try duringBody.decompose(rgba: picture.rgba, width: picture.width,
                                         height: picture.height, isCancelled: { flag.value })
            Issue.record("cancel during body did not throw")
        } catch is CancellationError {
        } catch { Issue.record("wrong error \(error)") }
    }
    #expect(counts.rust == 0 && counts.fallback == 0, "body cancel: \(counts)")
    #expect(bodyModel.runs == 1)

    let refinerFlag = PartTestFlag()
    let refinerModel = PartTestSparseRefiner()
    refinerModel.onRun = { refinerFlag.value = true }
    let duringRefiner = try PartDecomposer(
        description: description,
        body: PartTestSparseStudent(parts: 13, active: [1, 2, 5]),
        head: PartTestSparseStudent(parts: 11, active: [0, 1]),
        refiner: refinerModel, backend: .rust)
    duringRefiner.refinerBatch = 2
    counts = partCounts {
        do {
            _ = try duringRefiner.decompose(rgba: picture.rgba, width: picture.width,
                                            height: picture.height, isCancelled: { refinerFlag.value })
            Issue.record("cancel during refiner did not throw")
        } catch is CancellationError {
        } catch { Issue.record("wrong error \(error)") }
    }
    #expect(counts.rust == 0 && counts.fallback == 0, "refiner cancel: \(counts)")
    #expect(refinerModel.runs >= 1)
}

@Test func rustPartDecomposeNoHeadSkipsHeadModelAndZeroesHeadParts() throws {
    let description = sparsePartDescription()
    let picture = sparsePicture()
    let body = PartTestSparseStudent(parts: 13, active: [1, 5])
    let head = PartTestSparseStudent(parts: 11, active: [0, 1])
    let refiner = PartTestSparseRefiner()
    let swift = try PartDecomposer(description: description, body: body,
                                   head: PartTestSparseStudent(parts: 11, active: [0, 1]),
                                   refiner: PartTestSparseRefiner(), backend: .swift)
    let swiftParts = try swift.decompose(rgba: picture.rgba, width: picture.width,
                                         height: picture.height, keepsDepthInput: true)
    let rust = try PartDecomposer(description: description, body: body, head: head,
                                  refiner: refiner, backend: .rust)
    var rustParts: PartLayers!
    let counts = partCounts {
        rustParts = try? rust.decompose(rgba: picture.rgba, width: picture.width,
                                        height: picture.height, keepsDepthInput: true)
    }
    #expect(swiftParts.headBox == nil && rustParts.headBox == nil)
    #expect(head.runs == 0, "head model ran without head")
    #expect(counts.rust == 1 && counts.fallback == 0, "\(counts)")
    expectPartOutputsEqual(swiftParts, rustParts, "no head")
    let bodyCount = description.body.tags.count
    if let depth = rustParts.depthInput {
        for index in bodyCount..<rustParts.tags.count {
            #expect(depth.alphas[index].allSatisfy { $0 == 0 }, "head depth alpha \(index)")
        }
    } else {
        Issue.record("depth input missing")
    }
}

@Test func repairBackingFallsBackOnceAndMatchesSwift() throws {
    let description = sparsePartDescription()
    let picture = sparsePicture()
    var source = Bitmap(width: picture.width, height: picture.height)
    source.pixels = picture.rgba
    var mask = Bitmap(width: picture.width, height: picture.height)
    for y in 4..<16 {
        for x in 2..<10 {
            let i = (y * picture.width + x) * 4
            mask.pixels[i] = 255; mask.pixels[i + 1] = 255
            mask.pixels[i + 2] = 255; mask.pixels[i + 3] = 255
        }
    }
    func run(_ backend: CoreBackend, hook: Int?) throws -> (Bitmap, PartLayers, (rust: Int, fallback: Int)) {
        let decomposer = try PartDecomposer(
            description: description,
            body: PartTestSparseStudent(parts: 13, active: [1, 2, 5]),
            head: PartTestSparseStudent(parts: 11, active: [0, 1]),
            refiner: PartTestSparseRefiner(), backend: backend)
        decomposer.refinerBatch = 2
        if let hook { RustInferTestHooks.failNext(.partDecompose, after: hook) }
        var repaired: Bitmap!
        var parts: PartLayers!
        let counts = partCounts {
            let result = try? decomposer.repairBacking(source: source, repairMask: mask,
                                                       subjectMask: nil, keepsDepthInput: true)
            repaired = result?.image
            parts = result?.parts
        }
        return (repaired, parts, counts)
    }
    let (swiftImage, swiftParts, swiftCounts) = try run(.swift, hook: nil)
    #expect(swiftCounts.rust == 0 && swiftCounts.fallback == 0)
    let (rustImage, rustParts, rustCounts) = try run(.rust, hook: nil)
    #expect(rustCounts.rust == 1 && rustCounts.fallback == 0, "repair rust: \(rustCounts)")
    #expect(rustImage.pixels == swiftImage.pixels)
    expectPartOutputsEqual(swiftParts, rustParts, "repair rust")

    let (fallbackImage, fallbackParts, fallbackCounts) = try run(.rust, hook: 0)
    #expect(fallbackCounts.rust == 0 && fallbackCounts.fallback == 1,
            "repair fallback: \(fallbackCounts)")
    #expect(fallbackImage.pixels == swiftImage.pixels)
    expectPartOutputsEqual(swiftParts, fallbackParts, "repair fallback")
}
#endif
#endif
