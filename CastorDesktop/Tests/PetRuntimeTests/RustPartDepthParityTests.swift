#if CASTOR_RUST_CORE
import ArilsCore
import ArilsInference
import ArilsPartInference
import ArilsRigPortable
import Foundation
import Testing

private enum DesktopDepthError: Error, Equatable {
    case boom
}

private enum DesktopDepthFault: Equatable {
    case none, failing, wrongSize, missingOutput, nanFirst, nanAlways
}

private final class DesktopDepthModel: InferenceModel, @unchecked Sendable {
    let depthCount: Int
    let fault: DesktopDepthFault
    private(set) var runs = 0
    private(set) var inputHash: UInt64 = 0xcbf2_9ce4_8422_2325

    init(depthCount: Int, fault: DesktopDepthFault = .none) {
        self.depthCount = depthCount
        self.fault = fault
    }

    func run(_ inputs: [String: InferenceTensor], outputs: [String]) throws -> [String: InferenceTensor] {
        runs += 1
        if fault == .failing { throw DesktopDepthError.boom }
        let input = inputs.values.first!
        var hash: UInt64 = 0xcbf2_9ce4_8422_2325
        for value in input.values {
            hash = (hash ^ UInt64(value.bitPattern)) &* 0x0000_0100_0000_01b3
            hash ^= hash >> 29
        }
        inputHash = hash
        if fault == .missingOutput { return [:] }
        let height = input.shape[2], width = input.shape[3], plane = height * width
        let channels = input.shape[1]
        var values = [Float](repeating: 0, count: depthCount * plane)
        for k in 0..<depthCount {
            for i in 0..<plane {
                let channel = (k * 3 + 1) % channels
                values[k * plane + i] = input.values[channel * plane + i] * 0.6
                    + Float(k) / 97 + Float(i % 11) / 100
            }
        }
        if (fault == .nanFirst && runs == 1) || fault == .nanAlways { values[7] = .nan }
        if fault == .wrongSize {
            let shortHeight = max(1, height - 1)
            return [outputs[0]: InferenceTensor(shape: [1, depthCount, shortHeight, width],
                                                values: Array(values[0..<(depthCount * shortHeight * width)]))]
        }
        return [outputs[0]: InferenceTensor(shape: [1, depthCount, height, width], values: values)]
    }
}

private func desktopDepthFixture(seed: Int) throws -> (PartLayers, PartDepthDescription, PartModelDescription) {
    let partsDescription = try desktopPartDescription(
        bodyHeight: seed % 2 == 0 ? 16 : 32, bodyWidth: 16,
        headHeight: seed % 3 == 0 ? 32 : 16, headWidth: 16,
        tile: 32, overlap: 4, factor: 2, cull: 0.005,
        longSide: 256, multiple: 16, missing: nil)
    let activeBody = seed % 4 == 0 ? [2, 5, 8] : (seed % 4 == 1 ? [2, 5] : (seed % 4 == 2 ? [1, 5] : [2, 3, 5, 10]))
    let activeHead = seed % 2 == 0 ? [1, 9] : [1, 0, 10]
    let body = DesktopPartStudent(parts: 13, active: activeBody, seed: seed)
    let head = DesktopPartStudent(parts: 11, active: activeHead, seed: seed + 100)
    let refiner = DesktopPartRefiner()
    let decomposer = try PartDecomposer(description: partsDescription, body: body, head: head,
                                        refiner: refiner, backend: .swift)
    decomposer.refinerBatch = 2
    let width = 8 + (seed % 4) * 2
    let height = 12 + (seed % 5) * 2
    let rgba = desktopPartPicture(width: width, height: height,
                                  seed: UInt64(seed) &* 37 &+ 11, border: 0)
    let parts = try decomposer.decompose(rgba: rgba, width: width, height: height,
                                         keepsDepthInput: true)
    let depthTags = parts.tags.filter { $0 != PartModelDescription.headPartTag }
    var object: [String: Any] = [
        "format": 1, "name": "depth", "version": "\(seed)",
        "model": "d.mlmodelc", "onnx": "d.onnx", "input": "x", "output": "depth",
        "height": partsDescription.body.height, "width": partsDescription.body.width,
        "inputTags": parts.tags, "depthTags": depthTags,
    ]
    if seed % 2 == 0 { object["fixed"] = ["face": 0.45, "neck": 0.2] }
    let data = try JSONSerialization.data(withJSONObject: object)
    let description = try JSONDecoder().decode(PartDepthDescription.self, from: data)
    return (parts, description, partsDescription)
}

private func desktopDepthCounts(_ body: () throws -> Void) rethrows -> (rust: Int, fallback: Int) {
    RustCoreActivity.beginThreadCapture()
    defer { RustCoreActivity.endThreadCapture() }
    try body()
    return RustCoreActivity.threadCounts(.partDepth)
}

private func desktopSameFloat(_ a: Float, _ b: Float) -> Bool {
    (a.isNaN && b.isNaN) || a.bitPattern == b.bitPattern
}

private func desktopSameDepthMap(_ a: PartDepthMap, _ b: PartDepthMap, _ label: String) {
    #expect(a.source == b.source, "\(label) source")
    #expect(a.tags == b.tags, "\(label) tags")
    #expect(a.frame == b.frame, "\(label) frame")
    for tag in a.tags {
        guard let x = a.means[tag], let y = b.means[tag] else {
            Issue.record("\(label) missing mean \(tag)")
            continue
        }
        #expect(desktopSameFloat(x, y), "\(label) mean \(tag)")
    }
    switch (a.planes, b.planes) {
    case (nil, nil):
        break
    case let (x?, y?):
        #expect(x.count == y.count, "\(label) plane count")
        for k in 0..<min(x.count, y.count) {
            #expect(x[k].count == y[k].count, "\(label) plane \(k) length")
            for i in 0..<min(x[k].count, y[k].count) where !desktopSameFloat(x[k][i], y[k][i]) {
                Issue.record("\(label) plane \(k) differs at \(i)")
                break
            }
        }
    default:
        Issue.record("\(label) planes presence differs")
    }
}

/// Fixed-seed, 20-iteration comparison of `PartDepthModel.estimate` through
/// the Rust `partDepth` hand-off with Swift, including every model input bit,
/// per-part mean, depth plane and frame. Runs on Windows CI too.
@Test func rustPartDepthParityTwentySeeds() throws {
    for trial in 0..<20 {
        let (layers, description, parts) = try desktopDepthFixture(seed: trial)
        let swiftModel = DesktopDepthModel(depthCount: description.depthTags.count)
        let rustModel = DesktopDepthModel(depthCount: description.depthTags.count)
        let swiftDepth = try PartDepthModel(description: description, model: swiftModel, parts: parts, backend: .swift)
        let rustDepth = try PartDepthModel(description: description, model: rustModel, parts: parts, backend: .rust)
        var a: PartDepthMap!
        var b: PartDepthMap!
        var swiftCounts: (rust: Int, fallback: Int)!
        var rustCounts: (rust: Int, fallback: Int)!
        swiftCounts = desktopDepthCounts { a = try? swiftDepth.estimate(layers) }
        rustCounts = desktopDepthCounts { b = try? rustDepth.estimate(layers) }
        let label = "trial \(trial)"
        #expect(a.source == .model && b.source == .model, "\(label) source")
        desktopSameDepthMap(a, b, label)
        #expect(swiftModel.runs == 1 && rustModel.runs == 1, "\(label) runs")
        #expect(swiftModel.inputHash == rustModel.inputHash, "\(label) input hash")
        // Model input shape follows depth.json tags and frame dimensions.
        #expect(description.depthTags.count == parts.tags.count - 1)
        #if DEBUG || CASTOR_RUST_COMPARE
        #expect(swiftCounts.rust == 0 && swiftCounts.fallback == 0, "\(label) swift: \(swiftCounts!)")
        #expect(rustCounts.rust == 1 && rustCounts.fallback == 0, "\(label) rust: \(rustCounts!)")
        #endif
    }
}

/// Failure behavior in both Debug and Release: model errors, wrong answer
/// sizes and missing outputs propagate unchanged; NaN answers restart the
/// whole estimate in Swift inside the wrapper so callers never silently switch
/// to fixed depths.
@Test func rustPartDepthFailureBehavior() throws {
    let (layers, description, parts) = try desktopDepthFixture(seed: 3)
    let normalModel = DesktopDepthModel(depthCount: description.depthTags.count)
    let normalDepth = try PartDepthModel(description: description, model: normalModel, parts: parts, backend: .swift)
    let expected = try normalDepth.estimate(layers)

    for (label, fault) in [("model error", DesktopDepthFault.failing), ("wrong size", .wrongSize),
                           ("missing output", .missingOutput)] {
        let model = DesktopDepthModel(depthCount: description.depthTags.count, fault: fault)
        let depth = try PartDepthModel(description: description, model: model, parts: parts, backend: .rust)
        var counts: (rust: Int, fallback: Int)!
        counts = desktopDepthCounts {
            do {
                _ = try depth.estimate(layers)
                Issue.record("\(label) did not throw")
            } catch let error as DesktopDepthError {
                #expect(error == .boom)
            } catch let error as PartDepthError {
                guard case .unexpectedOutput(let name) = error else {
                    Issue.record("\(label) wrong PartDepthError \(error)")
                    return
                }
                #expect(name == "depth size")
            } catch {
                Issue.record("\(label) wrong error \(error)")
            }
        }
        #expect(model.runs == 1, "\(label) runs \(model.runs)")
        #if DEBUG || CASTOR_RUST_COMPARE
        #expect(counts.rust == 0 && counts.fallback == 0, "\(label): \(counts!)")
        #endif
    }

    let nanFirstModel = DesktopDepthModel(depthCount: description.depthTags.count, fault: .nanFirst)
    let nanFirstDepth = try PartDepthModel(description: description, model: nanFirstModel, parts: parts, backend: .rust)
    var nanFirstResult: PartDepthMap!
    let nanFirstCounts = desktopDepthCounts { nanFirstResult = try? nanFirstDepth.estimate(layers) }
    #expect(nanFirstResult != nil)
    desktopSameDepthMap(expected, nanFirstResult, "nanFirst")
    #expect(nanFirstModel.runs == 2)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(nanFirstCounts.rust == 0 && nanFirstCounts.fallback == 1, "nanFirst: \(nanFirstCounts)")
    #endif

    // A model that always returns NaN: Rust fails, Swift restarts inside
    // estimate and returns the NaN map (source remains .model), not an error.
    let nanModel = DesktopDepthModel(depthCount: description.depthTags.count, fault: .nanAlways)
    let nanDepth = try PartDepthModel(description: description, model: nanModel, parts: parts, backend: .rust)
    let nanSwiftModel = DesktopDepthModel(depthCount: description.depthTags.count, fault: .nanAlways)
    let nanSwiftDepth = try PartDepthModel(description: description, model: nanSwiftModel, parts: parts, backend: .swift)
    var nanResult: PartDepthMap!
    let nanCounts = desktopDepthCounts { nanResult = try? nanDepth.estimate(layers) }
    let nanExpected = try nanSwiftDepth.estimate(layers)
    #expect(nanResult != nil && nanResult.source == .model)
    desktopSameDepthMap(nanExpected, nanResult, "nanAlways")
    #expect(nanModel.runs == 2 && nanSwiftModel.runs == 1)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(nanCounts.rust == 0 && nanCounts.fallback == 1, "nanAlways: \(nanCounts)")
    #endif

    // Missing depth input is an ordinary error, not a fallback.
    var noInput = layers
    noInput.depthInput = nil
    let invalidModel = DesktopDepthModel(depthCount: description.depthTags.count)
    let invalidDepth = try PartDepthModel(description: description, model: invalidModel, parts: parts, backend: .rust)
    let invalidCounts = desktopDepthCounts {
        do {
            _ = try invalidDepth.estimate(noInput)
            Issue.record("noDepthInput did not throw")
        } catch let error as PartDepthError {
            guard case .noDepthInput = error else { Issue.record("wrong error \(error)"); return }
        } catch { Issue.record("wrong error \(error)") }
    }
    #expect(invalidModel.runs == 0)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(invalidCounts.rust == 0 && invalidCounts.fallback == 0, "no input: \(invalidCounts)")
    #else
    _ = invalidCounts
    #endif
}

#if DEBUG
@Test func rustPartDepthHooksAndCounts() throws {
    let (layers, description, parts) = try desktopDepthFixture(seed: 4)
    let expectedModel = DesktopDepthModel(depthCount: description.depthTags.count)
    let expectedDepth = try PartDepthModel(description: description, model: expectedModel, parts: parts, backend: .swift)
    let expected = try expectedDepth.estimate(layers)
    for index in 0...2 {
        let model = DesktopDepthModel(depthCount: description.depthTags.count)
        let depth = try PartDepthModel(description: description, model: model, parts: parts, backend: .rust)
        RustInferTestHooks.failNext(.partDepth, after: index)
        var result: PartDepthMap!
        let counts = desktopDepthCounts { result = try? depth.estimate(layers) }
        #expect(counts.rust == 0 && counts.fallback == 1, "hook \(index): \(counts)")
        #expect(result != nil)
        desktopSameDepthMap(expected, result, "hook \(index)")
        #expect(model.runs == (index == 2 ? 2 : 1), "hook \(index) runs \(model.runs)")
    }
    let restoredModel = DesktopDepthModel(depthCount: description.depthTags.count)
    let restoredDepth = try PartDepthModel(description: description, model: restoredModel, parts: parts, backend: .rust)
    var restored: PartDepthMap!
    let restoredCounts = desktopDepthCounts { restored = try? restoredDepth.estimate(layers) }
    #expect(restoredCounts.rust == 1 && restoredCounts.fallback == 0)
    #expect(restoredModel.runs == 1)
    desktopSameDepthMap(expected, restored, "restored")
}
#endif
#endif
