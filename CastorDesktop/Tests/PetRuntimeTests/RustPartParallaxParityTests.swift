#if CASTOR_RUST_CORE
import ArilsCore
import ArilsInference
import ArilsPartInference
import ArilsPlayer
import ArilsRigPortable
import Foundation
import Testing

private let desktopParallaxBodyTags = [
    "front hair", "back hair", "head", "neck", "neckwear", "topwear", "bottomwear", "handwear",
    "legwear", "footwear", "tail", "wings", "objects",
]

private func desktopParallaxDescription() throws -> PartModelDescription {
    func net(_ name: String, _ height: Int, _ width: Int, _ tags: [String]) -> [String: Any] {
        ["model": name, "onnx": name, "input": "src", "output": "layers",
         "height": height, "width": width, "tags": tags]
    }
    let object: [String: Any] = [
        "format": 1, "name": "made", "version": "1",
        "canvasLongSide": 256, "canvasMultiple": 64,
        "body": net("body.mlmodelc", 16, 16, desktopParallaxBodyTags),
        "head": net("head.mlmodelc", 16, 16, desktopHeadTags),
        "refiner": ["model": "refiner.mlmodelc", "onnx": "refiner.mlmodelc",
                    "input": "tile_in", "output": "rgba_out",
                    "tile": 64, "overlap": 8, "factor": 4, "cull": 0.005],
        "drawOrder": desktopDrawOrder,
    ]
    let data = try JSONSerialization.data(withJSONObject: object)
    return try JSONDecoder().decode(PartModelDescription.self, from: data)
}

private func desktopParallaxCounts(_ body: () throws -> Void) rethrows -> (rust: Int, fallback: Int) {
    RustCoreActivity.beginThreadCapture()
    defer { RustCoreActivity.endThreadCapture() }
    try body()
    return RustCoreActivity.threadCounts(.partParallax)
}

private func desktopParallaxSame(
    _ expected: (build: RigLayerBuild, summary: PartParallax.Summary),
    _ actual: (build: RigLayerBuild, summary: PartParallax.Summary),
    _ label: String
) {
    #expect(expected.build.rig == actual.build.rig, "\(label) rig")
    #expect(expected.summary.addedParts == actual.summary.addedParts, "\(label) added parts")
    #expect(expected.summary.pivotDepth.bitPattern == actual.summary.pivotDepth.bitPattern, "\(label) pivot")
    #expect(expected.summary.largestShift.keys.sorted() == actual.summary.largestShift.keys.sorted(),
            "\(label) shift keys")
    for key in expected.summary.largestShift.keys.sorted() {
        if let a = expected.summary.largestShift[key], let b = actual.summary.largestShift[key] {
            #expect(a.bitPattern == b.bitPattern, "\(label) shift \(key)")
        }
    }
    #expect(expected.build.layers.keys.sorted() == actual.build.layers.keys.sorted(), "\(label) layer keys")
    for key in expected.build.layers.keys.sorted() {
        guard let a = expected.build.layers[key], let b = actual.build.layers[key] else { continue }
        #expect(a.width == b.width && a.height == b.height, "\(label) layer \(key) size")
        #expect(a.pixels == b.pixels, "\(label) layer \(key) pixels")
    }
    #expect(expected.build.alphaCoverage.keys.sorted() == actual.build.alphaCoverage.keys.sorted(),
            "\(label) coverage keys")
    for key in expected.build.alphaCoverage.keys.sorted() {
        guard let a = expected.build.alphaCoverage[key], let b = actual.build.alphaCoverage[key] else { continue }
        #expect(a.width == b.width && a.height == b.height, "\(label) coverage \(key) size")
        #expect(a.values.map(\.bitPattern) == b.values.map(\.bitPattern), "\(label) coverage \(key)")
    }
}

private final class DesktopParallaxDepthModel: InferenceModel, @unchecked Sendable {
    let depthCount: Int
    let fault: DesktopParallaxDepthFault

    init(depthCount: Int, fault: DesktopParallaxDepthFault = .normal) {
        self.depthCount = depthCount
        self.fault = fault
    }

    func run(_ inputs: [String: InferenceTensor], outputs: [String]) throws -> [String: InferenceTensor] {
        let input = inputs.values.first!
        let height = input.shape[2], width = input.shape[3], plane = height * width
        let channels = input.shape[1]
        var values = [Float](repeating: 0, count: depthCount * plane)
        for k in 0..<depthCount {
            for i in 0..<plane {
                let channel = (k + 1) % channels
                values[k * plane + i] = input.values[channel * plane + i] * 0.45
                    + Float((k * 7 + i * 3) % 23) / 23 * 0.5
            }
        }
        if fault == .nan { values[5] = .nan }
        return [outputs[0]: InferenceTensor(shape: [1, depthCount, height, width], values: values)]
    }
}

private enum DesktopParallaxDepthFault {
    case normal, nan
}

private final class DesktopParallaxStudent: InferenceModel, @unchecked Sendable {
    let parts: Int
    let tags: [String]
    let trial: Int
    let isHead: Bool

    init(parts: Int, tags: [String], trial: Int, isHead: Bool) {
        self.parts = parts
        self.tags = tags
        self.trial = trial
        self.isHead = isHead
    }

    func run(_ inputs: [String: InferenceTensor], outputs: [String]) throws -> [String: InferenceTensor] {
        let input = inputs.values.first!
        let height = input.shape[2], width = input.shape[3], plane = height * width
        var values = [Float](repeating: 0, count: parts * 4 * plane)
        let tinyHair = !isHead && trial % 7 == 0
        let tinyClothes = !isHead && trial % 9 == 0
        let noRightArm = !isHead && trial % 4 == 2
        let noLeftArm = !isHead && trial % 4 == 3
        let noHem = !isHead && trial % 5 == 4
        let noBrow = isHead && trial % 3 == 1
        func within(_ tag: String, _ tagIndex: Int, _ fx: Float, _ fy: Float) -> Bool {
            switch tag {
            case "front hair":
                if isHead { return false }
                if tinyHair { return fx > 0.49 && fx < 0.52 && fy > 0.08 && fy < 0.16 }
                let fringe = fy > 0.08 && fy < 0.27 + 0.05 * sin(fx * 19 + Float(trial))
                let side = fx > 0.20 && fx < 0.25 && fy > 0.16 && fy < 0.40
                if fringe && fx > 0.18 && fx < 0.82 && (trial % 3 != 2 || fx < 0.55) { return true }
                return side && fx > 0.18 && fx < 0.42
            case "back hair":
                if isHead { return false }
                if tinyHair { return false }
                let dx = (fx - 0.5) / 0.40, dy = (fy - 0.35) / 0.40
                return dx * dx + dy * dy <= 1 && fy < 0.62
            case "head":
                if isHead { return false }
                let dx = (fx - 0.5) / 0.25, dy = (fy - 0.30) / 0.24
                return dx * dx + dy * dy <= 1
            case "face":
                if !isHead { return false }
                let dx = (fx - 0.5) / 0.37, dy = (fy - 0.52) / 0.42
                return dx * dx + dy * dy <= 1
            case "eyebrow":
                if !isHead || noBrow { return false }
                let left = fx > 0.27 && fx < 0.43 && fy > 0.34 && fy < 0.39
                let right = fx > 0.57 && fx < 0.73 && fy > 0.34 && fy < 0.39
                return left || right
            case "eyewhite":
                if !isHead { return false }
                let left = fx > 0.28 && fx < 0.43 && fy > 0.46 && fy < 0.53
                let right = fx > 0.57 && fx < 0.72 && fy > 0.46 && fy < 0.53
                return left || right
            case "irides":
                if !isHead || trial % 2 == 1 { return false }
                let left = fx > 0.34 && fx < 0.40 && fy > 0.47 && fy < 0.52
                let right = fx > 0.60 && fx < 0.66 && fy > 0.47 && fy < 0.52
                return left || right
            case "eyelash":
                if !isHead { return false }
                let left = fx > 0.27 && fx < 0.44 && fy > 0.45 && fy < 0.47
                let right = fx > 0.56 && fx < 0.73 && fy > 0.45 && fy < 0.47
                return left || right
            case "eyewear":
                if !isHead || trial % 4 != 3 { return false }
                return fx > 0.22 && fx < 0.78 && fy > 0.43 && fy < 0.56
            case "nose":
                if !isHead { return false }
                return abs(fx - 0.5) < 0.025 && fy > 0.56 && fy < 0.62
            case "mouth":
                if !isHead { return false }
                return fx > 0.42 && fx < 0.58 && fy > 0.70 && fy < 0.75
            case "headwear":
                if !isHead { return false }
                return trial % 2 == 0 && fy > 0.08 && fy < 0.20 && fx > 0.22 && fx < 0.78
            case "ears":
                if !isHead { return false }
                let left = fx > 0.08 && fx < 0.16 && fy > 0.47 && fy < 0.62
                let right = fx > 0.84 && fx < 0.92 && fy > 0.47 && fy < 0.62
                return left || right
            case "earwear":
                if !isHead { return false }
                return trial % 5 == 0 && ((fx > 0.06 && fx < 0.13 && fy > 0.60 && fy < 0.72)
                    || (fx > 0.87 && fx < 0.94 && fy > 0.60 && fy < 0.72))
            case "neck":
                if isHead { return false }
                return abs(fx - 0.5) < 0.06 && fy > 0.34 && fy < 0.43
            case "topwear":
                if isHead { return false }
                return fx > 0.32 && fx < 0.68 && fy > 0.41 && fy < 0.64
            case "bottomwear":
                if isHead || noHem { return false }
                if tinyClothes { return abs(fx - 0.5) < 0.06 && fy > 0.64 && fy < 0.68 }
                if fy > 0.63 && fy < 0.86 {
                    let spread = 0.18 + (fy - 0.63) / 0.23 * 0.16
                    return abs(fx - 0.5) < spread
                }
                return false
            case "legwear":
                if isHead || tinyClothes { return false }
                let left = fx > 0.38 && fx < 0.45, right = fx > 0.55 && fx < 0.62
                return fy > 0.70 && fy < 0.95 && (left || right)
            case "footwear":
                if isHead || tinyClothes { return false }
                let left = fx > 0.36 && fx < 0.47, right = fx > 0.53 && fx < 0.64
                return fy > 0.92 && fy < 0.97 && (left || right)
            case "handwear":
                if isHead { return false }
                let left = !noLeftArm && fx > 0.16 && fx < 0.23 && fy > 0.42 && fy < 0.78
                let right = !noRightArm && fx > 0.77 && fx < 0.84 && fy > 0.42 && fy < 0.78
                let sleeve = trial % 5 == 1 && fx > 0.27 && fx < 0.34 && fy > 0.44 && fy < 0.60
                return left || right || sleeve
            case "neckwear":
                if isHead || trial % 4 == 1 { return false }
                return fx > 0.43 && fx < 0.57 && fy > 0.40 && fy < 0.52
            case "wings":
                if isHead || trial % 5 == 2 { return false }
                let left = ((fx - 0.24) / 0.15) * ((fx - 0.24) / 0.15) + ((fy - 0.50) / 0.17) * ((fy - 0.50) / 0.17) <= 1
                let right = ((fx - 0.76) / 0.15) * ((fx - 0.76) / 0.15) + ((fy - 0.50) / 0.17) * ((fy - 0.50) / 0.17) <= 1
                return left || right
            case "tail":
                if isHead || trial % 5 == 3 { return false }
                let dx = (fx - 0.74) / 0.14, dy = (fy - 0.70) / 0.10
                return dx * dx + dy * dy <= 1
            case "objects":
                if isHead || trial % 5 == 0 { return false }
                return abs(fx - 0.62) < 0.025 && fy > 0.46 && fy < 0.62
            default:
                return false
            }
        }
        for k in 0..<parts {
            let tag = tags[k]
            for y in 0..<height {
                for x in 0..<width {
                    let fx = (Float(x) + 0.5) / Float(width)
                    let fy = (Float(y) + 0.5) / Float(height)
                    guard within(tag, k, fx, fy) else { continue }
                    let i = y * width + x
                    let tint = Float((k * 13 + trial * 7) % 17) / 17
                    values[(k * 4 + 3) * plane + i] = isHead ? 0.92 : 0.90
                    values[(k * 4) * plane + i] = min(1, max(0, input.values[i] * 0.5 + 0.25 + tint * 0.2))
                    values[(k * 4 + 1) * plane + i] = min(1, max(0, input.values[plane + i] * 0.5 + 0.2))
                    values[(k * 4 + 2) * plane + i] = min(1, max(0, input.values[2 * plane + i] * 0.5 + 0.15 + tint * 0.1))
                }
            }
        }
        return [outputs[0]: InferenceTensor(shape: [1, parts * 4, height, width], values: values)]
    }
}

private struct DesktopParallaxFixture {
    let build: RigLayerBuild
    let source: Bitmap
    let parts: PartLayers
    let depth: PartDepthMap
    let order: [String]

    func applied(_ backend: CoreBackend, depth override: PartDepthMap? = nil)
        -> (build: RigLayerBuild, summary: PartParallax.Summary)? {
        PartParallax.apply(to: build, source: source, parts: parts, depth: override ?? depth,
                           drawOrder: order, backend: backend,
                           poseSweep: PoseSweepPlan(yawDegrees: [0], pitchDegrees: [0], rasterResolution: 24))
    }
}

private func desktopParallaxFixture(trial: Int, depthFault: DesktopParallaxDepthFault = .normal) throws -> DesktopParallaxFixture {
    let description = try desktopParallaxDescription()
    let width = 44 + (trial % 4) * 4
    let height = 56 + (trial % 3) * 4
    let rgba = desktopPartPicture(width: width, height: height, seed: UInt64(trial) &* 37 &+ 11, border: 0)

    let body = DesktopParallaxStudent(parts: 13, tags: desktopParallaxBodyTags, trial: trial, isHead: false)
    let head = DesktopParallaxStudent(parts: 11, tags: desktopHeadTags, trial: trial, isHead: true)
    let refiner = DesktopPartRefiner()
    let decomposer = try PartDecomposer(description: description, body: body, head: head,
                                        refiner: refiner, backend: .swift)
    decomposer.refinerBatch = 2
    let parts = try decomposer.decompose(rgba: rgba, width: width, height: height, keepsDepthInput: true)

    let depth: PartDepthMap
    if trial % 2 == 0 && depthFault == .normal {
        depth = try FixedPartDepth().estimate(parts)
    } else {
        let depthTags = parts.tags.filter { $0 != PartModelDescription.headPartTag }
        let object: [String: Any] = [
            "format": 1, "name": "depth", "version": "\(trial)",
            "model": "d.mlmodelc", "onnx": "d.onnx", "input": "x", "output": "depth",
            "height": description.body.height, "width": description.body.width,
            "inputTags": parts.tags, "depthTags": depthTags,
        ]
        let data = try JSONSerialization.data(withJSONObject: object)
        let depthDescription = try JSONDecoder().decode(PartDepthDescription.self, from: data)
        let model = DesktopParallaxDepthModel(depthCount: depthTags.count, fault: depthFault)
        let depthModel = try PartDepthModel(description: depthDescription, model: model, parts: description,
                                            backend: .swift)
        depth = try depthModel.estimate(parts)
    }

    var source = Bitmap(width: width, height: height)
    let mask = FloatPlane(width: width, height: height, fill: 1)
    for y in 0..<height {
        for x in 0..<width {
            let i = (y * width + x) * 4
            source.pixels[i] = rgba[i]
            source.pixels[i + 1] = rgba[i + 1]
            source.pixels[i + 2] = rgba[i + 2]
            source.pixels[i + 3] = rgba[i + 3]
        }
    }
    let headRect = CGRect(x: Double(width) * 0.25, y: 4, width: Double(width) * 0.5,
                          height: Double(height) * 0.38)
    let eyeW = Double(width) * 0.11, eyeH = Double(height) * 0.06
    let layout = FaceLayout(
        headRect: headRect,
        eyeLeftRect: CGRect(x: headRect.minX + headRect.width * 0.20, y: headRect.minY + headRect.height * 0.42,
                            width: eyeW, height: eyeH),
        eyeRightRect: CGRect(x: headRect.maxX - headRect.width * 0.20 - eyeW,
                             y: headRect.minY + headRect.height * 0.42, width: eyeW, height: eyeH),
        mouthRect: CGRect(x: headRect.midX - headRect.width * 0.10, y: headRect.minY + headRect.height * 0.72,
                          width: headRect.width * 0.20, height: headRect.height * 0.10),
        confidence: 0.8)
    let build = RigLayerBuilder.build(
        source: source, analysisMask: mask, extractionMask: mask, layout: layout,
        maskIsAuthoritative: true,
        poseSweep: PoseSweepPlan(yawDegrees: [0], pitchDegrees: [0], rasterResolution: 24),
        backend: .swift)
    return DesktopParallaxFixture(build: build, source: source, parts: parts, depth: depth,
                                  order: description.drawOrder)
}

/// Fixed-seed, 20-iteration comparison of `PartParallax.apply` through the
/// Rust `partParallax` hand-off with Swift: rig, validated pose limits, every
/// layer bitmap and summary, with fixed and model depth maps. Runs on Windows
/// CI too.
@Test func rustPartParallaxParityTwentySeeds() throws {
    var sawHair = 0
    var sawHem = 0
    var sawArmLeft = 0
    var sawArmRight = 0
    var sawEyebrow = 0
    var sawModelDepth = 0
    for trial in 0..<20 {
        let fixture = try desktopParallaxFixture(trial: trial)
        if trial % 2 == 1 { sawModelDepth += 1 }
        var a: (build: RigLayerBuild, summary: PartParallax.Summary)?
        var b: (build: RigLayerBuild, summary: PartParallax.Summary)?
        var swiftCounts: (rust: Int, fallback: Int)!
        var rustCounts: (rust: Int, fallback: Int)!
        swiftCounts = desktopParallaxCounts { a = fixture.applied(.swift) }
        rustCounts = desktopParallaxCounts { b = fixture.applied(.rust) }
        let label = "trial \(trial)"
        let expected = try #require(a, "\(label) swift nil")
        let actual = try #require(b, "\(label) rust nil")
        desktopParallaxSame(expected, actual, label)
        if expected.summary.addedParts.contains(PartParallax.hairFrontID)
            || expected.summary.addedParts.contains(PartParallax.hairBackID) { sawHair += 1 }
        if expected.summary.addedParts.contains(PartParallax.hemID) { sawHem += 1 }
        if expected.summary.addedParts.contains(PartParallax.armLeftID) { sawArmLeft += 1 }
        if expected.summary.addedParts.contains(PartParallax.armRightID) { sawArmRight += 1 }
        if expected.summary.addedParts.contains(PartParallax.eyebrowID) { sawEyebrow += 1 }
        #if DEBUG || CASTOR_RUST_COMPARE
        #expect(swiftCounts.rust == 0 && swiftCounts.fallback == 0, "\(label) swift: \(swiftCounts!)")
        #expect(rustCounts.rust == 1 && rustCounts.fallback == 0, "\(label) rust: \(rustCounts!)")
        #endif
    }
    #expect(sawHair > 0 && sawHem > 0 && sawArmLeft > 0 && sawArmRight > 0 && sawEyebrow > 0,
            "coverage hair \(sawHair) hem \(sawHem) armL \(sawArmLeft) armR \(sawArmRight) brow \(sawEyebrow)")
    #expect(sawModelDepth == 10)
}

/// Failure behavior that runs in Debug and Release: a NaN depth plane makes
/// Rust fail, the whole apply restarts in Swift once, and the result matches
/// the Swift backend exactly.
@Test func rustPartParallaxNaNDepthFallsBackOnce() throws {
    // Fixed-seed fixture whose single NaN depth plane pixel reaches the grid.
    let fixture = try desktopParallaxFixture(trial: 3, depthFault: .nan)
    let expected = try #require(fixture.applied(.swift), "swift nil")
    var actual: (build: RigLayerBuild, summary: PartParallax.Summary)?
    let counts = desktopParallaxCounts {
        actual = fixture.applied(.rust)
    }
    let result = try #require(actual, "rust nil")
    desktopParallaxSame(expected, result, "NaN depth fallback")
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(counts.rust == 0 && counts.fallback == 1, "counts: \(counts)")
    #endif
}

#if DEBUG
@Test func rustPartParallaxHooksAndCounts() throws {
    let fixture = try desktopParallaxFixture(trial: 2)
    let expected = try #require(fixture.applied(.swift), "swift nil")
    RustInferTestHooks.startCounting(.partParallax)
    var probe: (build: RigLayerBuild, summary: PartParallax.Summary)?
    let probeCounts = desktopParallaxCounts { probe = fixture.applied(.rust) }
    let handoffs = RustInferTestHooks.handoffCount(.partParallax)
    RustInferTestHooks.stopCounting(.partParallax)
    #expect(probeCounts.rust == 1 && probeCounts.fallback == 0, "probe: \(probeCounts)")
    #expect(handoffs >= 3, "handoffs \(handoffs)")
    desktopParallaxSame(expected, try #require(probe), "probe")
    for index in [0, handoffs / 2, handoffs - 1] {
        RustInferTestHooks.failNext(.partParallax, after: index)
        var result: (build: RigLayerBuild, summary: PartParallax.Summary)?
        let counts = desktopParallaxCounts { result = fixture.applied(.rust) }
        #expect(counts.rust == 0 && counts.fallback == 1, "hook \(index): \(counts)")
        desktopParallaxSame(expected, try #require(result), "hook \(index)")
        var restored: (build: RigLayerBuild, summary: PartParallax.Summary)?
        let restoredCounts = desktopParallaxCounts { restored = fixture.applied(.rust) }
        #expect(restoredCounts.rust == 1 && restoredCounts.fallback == 0, "restored \(index): \(restoredCounts)")
        desktopParallaxSame(expected, try #require(restored), "restored \(index)")
    }
}
#endif
#endif

