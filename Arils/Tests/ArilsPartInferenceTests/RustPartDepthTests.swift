#if CASTOR_RUST_CORE
import ArilsCore
import ArilsInference
import ArilsRigPortable
import Foundation
import Testing
@testable import ArilsPartInference

private enum DepthTestError: Error, Equatable {
    case boom
}

private enum DepthTestFault: Equatable {
    case none, failing, wrongSize, missingOutput, nanFirst, nanAlways, infinityFirst, infinityAlways
}

private final class DepthTestModel: InferenceModel, @unchecked Sendable {
    let depthCount: Int
    let fault: DepthTestFault
    private(set) var runs = 0
    private(set) var inputHash: UInt64 = 0xcbf2_9ce4_8422_2325

    init(depthCount: Int, fault: DepthTestFault = .none) {
        self.depthCount = depthCount
        self.fault = fault
    }

    func run(_ inputs: [String: InferenceTensor], outputs: [String]) throws -> [String: InferenceTensor] {
        runs += 1
        if fault == .failing { throw DepthTestError.boom }
        let input = inputs.values.first!
        var bits: UInt64 = 0xcbf2_9ce4_8422_2325
        for value in input.values {
            bits = (bits ^ UInt64(value.bitPattern)) &* 0x0000_0100_0000_01b3
            bits ^= bits >> 29
        }
        inputHash = bits
        if fault == .missingOutput { return [:] }
        let height = input.shape[2], width = input.shape[3], plane = height * width
        let channels = input.shape[1]
        var values = [Float](repeating: 0, count: depthCount * plane)
        for k in 0..<depthCount {
            for i in 0..<plane {
                let channel = (k + 1) % channels
                values[k * plane + i] = input.values[channel * plane + i] * 0.5
                    + Float(k) / 100 + Float(i % 13) / 1000
            }
        }
        if (fault == .nanFirst && runs == 1) || fault == .nanAlways { values[3] = .nan }
        if (fault == .infinityFirst && runs == 1) || fault == .infinityAlways { values[5] = .infinity }
        if fault == .wrongSize {
            let shortWidth = max(1, width - 1)
            return [outputs[0]: InferenceTensor(shape: [1, depthCount, height, shortWidth],
                                                values: Array(values[0..<(depthCount * height * shortWidth)]))]
        }
        return [outputs[0]: InferenceTensor(shape: [1, depthCount, height, width], values: values)]
    }
}

private func depthTestPartsDescription() -> PartModelDescription { partTestDescription() }

private func depthTestDescription(_ parts: PartModelDescription,
                                  fixed: [String: Float]? = ["face": 0.45, "neck": 0.2]) -> PartDepthDescription {
    PartDepthDescription(
        format: 1, name: "depth", version: "1", precision: nil,
        model: "d.mlmodelc", onnx: "d.onnx", input: "x", output: "depth",
        height: parts.body.height, width: parts.body.width,
        inputTags: parts.tags,
        depthTags: parts.tags.filter { $0 != PartModelDescription.headPartTag },
        fixed: fixed)
}

private func depthTestLayers(_ parts: PartModelDescription, pictureValueAt: ((Int) -> Float)? = nil) -> PartLayers {
    let width = parts.body.width, height = parts.body.height, plane = width * height
    let tags = parts.tags
    var picture = [Float](repeating: 0, count: 4 * plane)
    for i in 0..<plane {
        picture[i] = pictureValueAt?(i) ?? (Float((i * 7) % 97) / 97)
        picture[plane + i] = Float((i * 11) % 89) / 89
        picture[2 * plane + i] = Float((i * 13) % 83) / 83
        picture[3 * plane + i] = Float((i * 17) % 79) / 79
    }
    var alphas: [[UInt8]] = []
    for (k, tag) in tags.enumerated() {
        var alpha = [UInt8](repeating: 0, count: plane)
        for i in 0..<plane {
            switch tag {
            case "face", "tail":
                alpha[i] = 0
            case "nose":
                alpha[i] = 127
            case "mouth":
                alpha[i] = [0, 127, 128, 255][i % 4]
            default:
                alpha[i] = UInt8((i * (k + 3) + k * 29) % 256)
            }
        }
        alphas.append(alpha)
    }
    let mapping = PartCanvasMapping(sourceWidth: 16, sourceHeight: 16, cropX: 0, cropY: 0, padX: 0, padY: 0,
                                    paddedWidth: 16, paddedHeight: 16, canvasWidth: 16, canvasHeight: 16)
    let frame = PartDepthFrame(width: width, height: height, offsetX: 0, offsetY: 0,
                               fittedWidth: width, fittedHeight: height, canvasWidth: 16, canvasHeight: 16)
    return PartLayers(tags: tags, width: 16, height: 16, layers: [], canvas: [], mapping: mapping,
                      headBox: nil, timings: [:],
                      depthInput: PartDepthInput(frame: frame, picture: picture, alphas: alphas))
}

private func depthTestLayersWithoutInput(_ parts: PartModelDescription) -> PartLayers {
    var layers = depthTestLayers(parts)
    layers.depthInput = nil
    return layers
}

private func depthTestCounts(_ body: () throws -> Void) rethrows -> (rust: Int, fallback: Int) {
    RustCoreActivity.beginThreadCapture()
    defer { RustCoreActivity.endThreadCapture() }
    try body()
    return RustCoreActivity.threadCounts(.partDepth)
}

private func sameFloat(_ a: Float, _ b: Float) -> Bool {
    (a.isNaN && b.isNaN) || a.bitPattern == b.bitPattern
}

private func expectSameDepthMap(_ a: PartDepthMap, _ b: PartDepthMap, _ label: String) {
    #expect(a.source == b.source, "\(label) source")
    #expect(a.tags == b.tags, "\(label) tags")
    #expect(a.frame == b.frame, "\(label) frame")
    #expect(a.means.count == b.means.count, "\(label) means count")
    for tag in a.tags {
        guard let x = a.means[tag], let y = b.means[tag] else {
            Issue.record("\(label) missing mean \(tag)")
            continue
        }
        #expect(sameFloat(x, y), "\(label) mean \(tag): \(x) vs \(y)")
    }
    switch (a.planes, b.planes) {
    case (nil, nil):
        break
    case let (x?, y?):
        #expect(x.count == y.count, "\(label) plane count")
        for k in 0..<min(x.count, y.count) {
            #expect(x[k].count == y[k].count, "\(label) plane \(k) length")
            for i in 0..<min(x[k].count, y[k].count) {
                if !sameFloat(x[k][i], y[k][i]) {
                    Issue.record("\(label) plane \(k) value \(i): \(x[k][i]) vs \(y[k][i])")
                    break
                }
            }
        }
    default:
        Issue.record("\(label) planes presence differs")
    }
}

@Test func rustAndSwiftPartDepthModelMatch() throws {
    let parts = depthTestPartsDescription()
    let description = depthTestDescription(parts)
    let layers = depthTestLayers(parts)
    let swiftModel = DepthTestModel(depthCount: description.depthTags.count)
    let rustModel = DepthTestModel(depthCount: description.depthTags.count)
    let swiftDepth = try PartDepthModel(description: description, model: swiftModel, parts: parts, backend: .swift)
    let rustDepth = try PartDepthModel(description: description, model: rustModel, parts: parts, backend: .rust)
    var swiftMap: PartDepthMap!
    var rustMap: PartDepthMap!
    var swiftCounts: (rust: Int, fallback: Int)!
    var rustCounts: (rust: Int, fallback: Int)!
    swiftCounts = depthTestCounts { swiftMap = try? swiftDepth.estimate(layers) }
    rustCounts = depthTestCounts { rustMap = try? rustDepth.estimate(layers) }
    #expect(swiftMap.source == .model && rustMap.source == .model)
    expectSameDepthMap(swiftMap, rustMap, "parity")
    #expect(swiftModel.runs == 1 && rustModel.runs == 1)
    #expect(swiftModel.inputHash == rustModel.inputHash)
    // Fixed depths are used for parts with no pixel above alpha 127.
    #expect(rustMap.means["face"] == 0.45)
    #expect(rustMap.means["nose"] == FixedPartDepth.defaults["nose"])
    // canvasPlane stays the Swift implementation on both maps.
    let a = rustMap.canvasPlane("topwear", canvasWidth: 12, canvasHeight: 8)!
    let b = swiftMap.canvasPlane("topwear", canvasWidth: 12, canvasHeight: 8)!
    #expect(a.count == b.count)
    for i in a.indices where !sameFloat(a[i], b[i]) {
        Issue.record("canvasPlane differs at \(i)")
        break
    }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(swiftCounts.rust == 0 && swiftCounts.fallback == 0, "swift: \(swiftCounts!)")
    #expect(rustCounts.rust == 1 && rustCounts.fallback == 0, "rust: \(rustCounts!)")
    #endif
}

@Test func partDepthModelFailuresAndIncompatibleInputsPropagate() throws {
    let parts = depthTestPartsDescription()
    let description = depthTestDescription(parts)
    let layers = depthTestLayers(parts)
    func expectFailure(_ backend: CoreBackend, fault: DepthTestFault, label: String) throws {
        let model = DepthTestModel(depthCount: description.depthTags.count, fault: fault)
        let depth = try PartDepthModel(description: description, model: model, parts: parts, backend: backend)
        var counts: (rust: Int, fallback: Int)!
        counts = depthTestCounts {
            do {
                _ = try depth.estimate(layers)
                Issue.record("\(label) \(backend) did not throw")
            } catch let error as DepthTestError {
                #expect(error == .boom, "\(label) \(backend) error")
            } catch let error as PartDepthError {
                guard case .unexpectedOutput(let name) = error else {
                    Issue.record("\(label) \(backend) wrong PartDepthError \(error)")
                    return
                }
                #expect(name == "depth size", "\(label) \(backend) name")
            } catch {
                Issue.record("\(label) \(backend) wrong error \(error)")
            }
        }
        #expect(model.runs == 1, "\(label) \(backend) runs \(model.runs)")
        #if DEBUG || CASTOR_RUST_COMPARE
        #expect(counts.rust == 0 && counts.fallback == 0, "\(label) \(backend): \(counts!)")
        #endif
    }
    for backend in [CoreBackend.swift, CoreBackend.rust] {
        try expectFailure(backend, fault: .failing, label: "model error")
        try expectFailure(backend, fault: .wrongSize, label: "wrong size")
        try expectFailure(backend, fault: .missingOutput, label: "missing output")
    }

    // Missing depth input and a frame mismatch are ordinary errors, not fallbacks.
    let normalModel = DepthTestModel(depthCount: description.depthTags.count)
    let rustDepth = try PartDepthModel(description: description, model: normalModel, parts: parts, backend: .rust)
    var counts = depthTestCounts {
        do {
            _ = try rustDepth.estimate(depthTestLayersWithoutInput(parts))
            Issue.record("noDepthInput did not throw")
        } catch let error as PartDepthError {
            guard case .noDepthInput = error else { Issue.record("wrong error \(error)"); return }
        } catch { Issue.record("wrong error \(error)") }
    }
    var badFrame = depthTestLayers(parts)
    let input = badFrame.depthInput!
    badFrame.depthInput = PartDepthInput(
        frame: PartDepthFrame(width: input.frame.width + 1, height: input.frame.height,
                              offsetX: 0, offsetY: 0, fittedWidth: input.frame.fittedWidth,
                              fittedHeight: input.frame.fittedHeight,
                              canvasWidth: input.frame.canvasWidth, canvasHeight: input.frame.canvasHeight),
        picture: input.picture, alphas: input.alphas)
    counts = depthTestCounts {
        do {
            _ = try rustDepth.estimate(badFrame)
            Issue.record("frame mismatch did not throw")
        } catch let error as PartDepthError {
            guard case .incompatible = error else { Issue.record("wrong error \(error)"); return }
        } catch { Issue.record("wrong error \(error)") }
    }
    #expect(normalModel.runs == 0)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(counts.rust == 0 && counts.fallback == 0, "invalid inputs: \(counts)")
    #endif
}

@Test func partDepthRustNaNAndInfinityRestartInsideEstimate() throws {
    let parts = depthTestPartsDescription()
    let description = depthTestDescription(parts)
    let layers = depthTestLayers(parts)
    let expectedModel = DepthTestModel(depthCount: description.depthTags.count)
    let expectedDepth = try PartDepthModel(description: description, model: expectedModel, parts: parts, backend: .swift)
    let expected = try expectedDepth.estimate(layers)

    for (label, fault) in [("nanFirst", DepthTestFault.nanFirst), ("infinityFirst", .infinityFirst)] {
        let model = DepthTestModel(depthCount: description.depthTags.count, fault: fault)
        let depth = try PartDepthModel(description: description, model: model, parts: parts, backend: .rust)
        var result: PartDepthMap!
        let counts = depthTestCounts { result = try? depth.estimate(layers) }
        #expect(result != nil, "\(label) threw instead of restarting inside estimate")
        #expect(result.source == .model)
        expectSameDepthMap(expected, result, label)
        #expect(model.runs == 2, "\(label) runs \(model.runs)")
        #if DEBUG || CASTOR_RUST_COMPARE
        #expect(counts.rust == 0 && counts.fallback == 1, "\(label): \(counts)")
        #endif
    }

    // A model that keeps returning NaN: Rust rejects it, the whole estimate
    // restarts in Swift once, and the model result (with NaN) is returned as
    // before instead of throwing to a caller that would switch to fixed depths.
    let nanModel = DepthTestModel(depthCount: description.depthTags.count, fault: .nanAlways)
    let nanDepth = try PartDepthModel(description: description, model: nanModel, parts: parts, backend: .rust)
    let nanSwiftModel = DepthTestModel(depthCount: description.depthTags.count, fault: .nanAlways)
    let nanSwiftDepth = try PartDepthModel(description: description, model: nanSwiftModel, parts: parts, backend: .swift)
    var nanResult: PartDepthMap!
    let nanCounts = depthTestCounts { nanResult = try? nanDepth.estimate(layers) }
    let nanExpected = try nanSwiftDepth.estimate(layers)
    #expect(nanResult != nil)
    #expect(nanResult.source == .model)
    expectSameDepthMap(nanExpected, nanResult, "nanAlways")
    #expect(nanModel.runs == 2 && nanSwiftModel.runs == 1)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(nanCounts.rust == 0 && nanCounts.fallback == 1, "nanAlways: \(nanCounts)")
    #endif

    // A non-finite picture value is rejected by Rust input writing, then the
    // whole estimate restarts in Swift with the original input.
    let nanLayers = depthTestLayers(parts) { _ in Float.nan }
    let badInputModel = DepthTestModel(depthCount: description.depthTags.count)
    let badInputDepth = try PartDepthModel(description: description, model: badInputModel, parts: parts, backend: .rust)
    let badInputSwiftModel = DepthTestModel(depthCount: description.depthTags.count)
    let badInputSwiftDepth = try PartDepthModel(description: description, model: badInputSwiftModel, parts: parts, backend: .swift)
    var badResult: PartDepthMap!
    let badCounts = depthTestCounts { badResult = try? badInputDepth.estimate(nanLayers) }
    let badExpected = try badInputSwiftDepth.estimate(nanLayers)
    #expect(badResult != nil && badResult.source == .model)
    expectSameDepthMap(badExpected, badResult, "nan picture")
    #expect(badInputModel.runs == 1 && badInputSwiftModel.runs == 1)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(badCounts.rust == 0 && badCounts.fallback == 1, "nan picture: \(badCounts)")
    #endif
}

#if DEBUG
@Test func rustPartDepthHookFailuresRestartWholeEstimate() throws {
    let parts = depthTestPartsDescription()
    let description = depthTestDescription(parts)
    let layers = depthTestLayers(parts)
    let expectedModel = DepthTestModel(depthCount: description.depthTags.count)
    let expectedDepth = try PartDepthModel(description: description, model: expectedModel, parts: parts, backend: .swift)
    let expected = try expectedDepth.estimate(layers)
    // Hook indices: 0 at entry, 1 before writing the model input, 2 after the
    // model answer before finish.
    for index in 0...2 {
        let model = DepthTestModel(depthCount: description.depthTags.count)
        let depth = try PartDepthModel(description: description, model: model, parts: parts, backend: .rust)
        RustInferTestHooks.failNext(.partDepth, after: index)
        var result: PartDepthMap!
        let counts = depthTestCounts { result = try? depth.estimate(layers) }
        #expect(counts.rust == 0 && counts.fallback == 1, "hook \(index): \(counts)")
        #expect(result != nil)
        expectSameDepthMap(expected, result, "hook \(index)")
        #expect(model.runs == (index == 2 ? 2 : 1), "hook \(index) model runs \(model.runs)")
    }
    // Once the hook is consumed a fresh estimate runs only in Rust.
    let restoredModel = DepthTestModel(depthCount: description.depthTags.count)
    let restoredDepth = try PartDepthModel(description: description, model: restoredModel, parts: parts, backend: .rust)
    var restored: PartDepthMap!
    let restoredCounts = depthTestCounts { restored = try? restoredDepth.estimate(layers) }
    #expect(restoredCounts.rust == 1 && restoredCounts.fallback == 0, "restored: \(restoredCounts)")
    #expect(restoredModel.runs == 1)
    expectSameDepthMap(expected, restored, "restored")
}
#endif
#endif
