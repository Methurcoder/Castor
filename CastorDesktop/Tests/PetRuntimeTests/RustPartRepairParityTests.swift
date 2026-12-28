#if CASTOR_RUST_CORE
import ArilsCore
import ArilsInference
import ArilsPartInference
import ArilsRigPortable
import Foundation
import Testing

private func desktopRepairCounts(
    _ body: () throws -> Void
) rethrows -> (repair: (rust: Int, fallback: Int), decompose: (rust: Int, fallback: Int)) {
    RustCoreActivity.beginThreadCapture()
    defer { RustCoreActivity.endThreadCapture() }
    try body()
    return (RustCoreActivity.threadCounts(.partRepair), RustCoreActivity.threadCounts(.partDecompose))
}

private func desktopRepairSource(width: Int, height: Int, seed: UInt64) -> Bitmap {
    var random = DesktopPartRandom(state: seed)
    var bitmap = Bitmap(width: width, height: height)
    for y in 0..<height {
        for x in 0..<width {
            let i = (y * width + x) * 4
            // Transparent border on some sides, partially transparent pixels
            // inside, so both straight conversion and repair sampling matter.
            let inside = x >= 1 && x < width - 1 && y >= 1 && y < height - 1
            let alpha: UInt8 = !inside ? 0 : UInt8(truncatingIfNeeded: 64 + Int(random.next() % 192))
            for c in 0..<3 {
                let value = UInt64(alpha) == 0 ? 0 : random.next() % (UInt64(alpha) + 1)
                bitmap.pixels[i + c] = UInt8(truncatingIfNeeded: value)
            }
            bitmap.pixels[i + 3] = alpha
        }
    }
    return bitmap
}

private func desktopRepairMask(width: Int, height: Int, seed: UInt64) -> Bitmap {
    var random = DesktopPartRandom(state: seed)
    var mask = Bitmap(width: width, height: height)
    let cx = Double(random.range(0, max(0, width - 1))) + 0.5
    let cy = Double(random.range(0, max(0, height - 1))) + 0.5
    let rx = 0.2 * Double(max(width, 1)) + Double(random.next() % 4) * 0.5
    let ry = 0.2 * Double(max(height, 1)) + Double(random.next() % 4) * 0.5
    for y in 0..<height {
        for x in 0..<width {
            let dx = (Double(x) + 0.5 - cx) / rx
            let dy = (Double(y) + 0.5 - cy) / ry
            if dx * dx + dy * dy <= 1 {
                let i = (y * width + x) * 4
                mask.pixels[i] = 255
                mask.pixels[i + 1] = 255
                mask.pixels[i + 2] = 255
                mask.pixels[i + 3] = 255
            }
        }
    }
    return mask
}

private func desktopRepairSubjectMask(width: Int, height: Int, seed: UInt64) -> FloatPlane {
    var random = DesktopPartRandom(state: seed)
    var plane = FloatPlane(width: width, height: height)
    for i in 0..<(width * height) {
        switch random.next() % 4 {
        case 0: plane.values[i] = 0
        case 1: plane.values[i] = 0.25
        case 2: plane.values[i] = 0.75
        default: plane.values[i] = 1
        }
    }
    return plane
}

private func desktopRepairCase(members: Int) throws -> (PartModelDescription, [Int], [Int]) {
    let bodyActive = members % 5 == 0 ? [1, 5] : [1, 2, 5]
    var headActive: [Int] = [1]
    if members % 3 == 0 { headActive.append(0) }
    if members % 4 == 0 { headActive.append(2) }
    let description = try desktopPartDescription(
        bodyHeight: members % 2 == 0 ? 16 : 32, bodyWidth: 16,
        headHeight: members % 3 == 0 ? 32 : 16, headWidth: 16,
        tile: members % 2 == 0 ? 32 : 64, overlap: members % 2 == 0 ? 4 : 8,
        factor: Float([2, 3, 4][members % 3]),
        cull: [0.005, 0.05, 0.3][members % 3],
        longSide: members % 9 == 0 ? 300 : 256, multiple: [8, 16, 32][members % 3],
        missing: members % 4 == 0 ? ["nose", "face", "head", "headwear"][members % 4] : nil)
    return (description, bodyActive, headActive)
}

private func desktopRepairSameParts(_ a: PartLayers, _ b: PartLayers, _ label: String) {
    #expect(a.tags == b.tags, "\(label) tags")
    #expect(a.width == b.width && a.height == b.height, "\(label) size")
    #expect(a.layers == b.layers, "\(label) layers")
    #expect(a.canvas == b.canvas, "\(label) canvas")
    #expect(a.mapping == b.mapping, "\(label) mapping")
    #expect(a.headBox == b.headBox, "\(label) headBox")
    #expect(a.timings["refiner_tiles"] == b.timings["refiner_tiles"], "\(label) refiner tiles")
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

private func desktopRepairInput(seed: UInt64) -> (source: Bitmap, mask: Bitmap, subject: FloatPlane?,
                                                    mismatched: FloatPlane?) {
    var random = DesktopPartRandom(state: seed &* 7_919 &+ 3)
    let width = random.range(4, 14)
    let height = random.range(6, 24)
    return (desktopRepairSource(width: width, height: height, seed: seed &* 31 &+ 1),
            desktopRepairMask(width: width, height: height, seed: seed &* 17 &+ 5),
            desktopRepairSubjectMask(width: width, height: height, seed: seed &* 29 &+ 9),
            FloatPlane(width: 3, height: 2, fill: 0.5))
}

/// Fixed-seed, 20-iteration comparison of `repairBacking` through the Rust
/// `partRepair` path with Swift, including every model input, refiner batch,
/// repaired image and part layer. Runs on Windows CI too.
@Test func rustPartRepairParityTwentySeeds() throws {
    for trial in 0..<20 {
        let input = desktopRepairInput(seed: UInt64(trial) + 1)
        let members = trial
        let batch = [1, 2, 3, 8][trial % 4]
        let keepsDepth = trial % 2 == 0
        let subjectMode = trial % 3 // 0 none, 1 matching, 2 mismatched
        let subject: FloatPlane? = subjectMode == 0 ? nil : (subjectMode == 2 ? input.mismatched : input.subject)
        let (description, activeBody, activeHead) = try desktopRepairCase(members: members)

        let swiftBody = DesktopPartStudent(parts: 13, active: activeBody, seed: trial)
        let swiftHead = DesktopPartStudent(parts: 11, active: activeHead, seed: trial + 100)
        let swiftRefiner = DesktopPartRefiner()
        let swift = try PartDecomposer(description: description, body: swiftBody, head: swiftHead,
                                       refiner: swiftRefiner, backend: .swift)
        let rustBody = DesktopPartStudent(parts: 13, active: activeBody, seed: trial)
        let rustHead = DesktopPartStudent(parts: 11, active: activeHead, seed: trial + 100)
        let rustRefiner = DesktopPartRefiner()
        let rust = try PartDecomposer(description: description, body: rustBody, head: rustHead,
                                      refiner: rustRefiner, backend: .rust)
        swift.refinerBatch = batch
        rust.refinerBatch = batch

        var a: (image: Bitmap, parts: PartLayers)!
        var b: (image: Bitmap, parts: PartLayers)!
        var swiftCounts: (repair: (rust: Int, fallback: Int), decompose: (rust: Int, fallback: Int))!
        var rustCounts: (repair: (rust: Int, fallback: Int), decompose: (rust: Int, fallback: Int))!
        swiftCounts = desktopRepairCounts {
            a = try? swift.repairBacking(source: input.source, repairMask: input.mask,
                                         subjectMask: subject, keepsDepthInput: keepsDepth)
        }
        rustCounts = desktopRepairCounts {
            b = try? rust.repairBacking(source: input.source, repairMask: input.mask,
                                        subjectMask: subject, keepsDepthInput: keepsDepth)
        }
        let label = "trial \(trial)"
        #expect(a.image.width == b.image.width && a.image.height == b.image.height, "\(label) image size")
        #expect(a.image.pixels == b.image.pixels, "\(label) image pixels")
        desktopRepairSameParts(a.parts, b.parts, label)
        #expect(swiftBody.inputHash == rustBody.inputHash, "\(label) body input")
        #expect(swiftHead.inputHash == rustHead.inputHash, "\(label) head input")
        #expect(swiftHead.runs == rustHead.runs, "\(label) head runs")
        #expect(swiftRefiner.inputHash == rustRefiner.inputHash, "\(label) refiner input")
        #expect(swiftRefiner.batchSizes == rustRefiner.batchSizes, "\(label) refiner batches")
        #expect(swiftRefiner.runs == rustRefiner.runs, "\(label) refiner runs")
        #if DEBUG || CASTOR_RUST_COMPARE
        #expect(swiftCounts.repair.rust == 0 && swiftCounts.repair.fallback == 0, "\(label) swift repair: \(swiftCounts.repair)")
        #expect(swiftCounts.decompose.rust == 0 && swiftCounts.decompose.fallback == 0, "\(label) swift decompose: \(swiftCounts.decompose)")
        #expect(rustCounts.repair.rust == 1 && rustCounts.repair.fallback == 0, "\(label) rust repair: \(rustCounts.repair)")
        #expect(rustCounts.decompose.rust == 1 && rustCounts.decompose.fallback == 0, "\(label) rust decompose: \(rustCounts.decompose)")
        #endif
    }
}

/// Failure behavior that runs in both Debug and Release: model failures and
/// wrong answer sizes propagate unchanged, NaN answers fall back once and
/// restart in Swift, cancellation and invalid images are not fallbacks.
@Test func rustPartRepairFailureBehavior() throws {
    let sparse = try desktopPartDescription(bodyHeight: 16, bodyWidth: 16, headHeight: 16, headWidth: 16,
                                            tile: 64, overlap: 8, factor: 4, cull: 0.005,
                                            longSide: 256, multiple: 64, missing: nil)
    let input = desktopRepairInput(seed: 31)
    let activeBody = [1, 2, 5], activeHead = [0, 1]
    func make(_ backend: CoreBackend, bodyFault: DesktopPartFault = .none,
              headFault: DesktopPartFault = .none,
              refinerFault: DesktopPartFault = .none) throws -> (PartDecomposer, DesktopPartStudent) {
        let body = DesktopPartStudent(parts: 13, active: activeBody, seed: 0, fault: bodyFault)
        let head = DesktopPartStudent(parts: 11, active: activeHead, seed: 0, fault: headFault)
        let refiner = DesktopPartRefiner(fault: refinerFault)
        let decomposer = try PartDecomposer(description: sparse, body: body, head: head,
                                            refiner: refiner, backend: backend)
        decomposer.refinerBatch = 2
        return (decomposer, body)
    }
    let (swift, _) = try make(.swift)
    let expected = try swift.repairBacking(source: input.source, repairMask: input.mask,
                                           subjectMask: nil, keepsDepthInput: true)

    // Model failures propagate the original error.
    for (index, faults) in [(0, (DesktopPartFault.failing, DesktopPartFault.none, DesktopPartFault.none)),
                            (1, (DesktopPartFault.none, DesktopPartFault.failing, DesktopPartFault.none)),
                            (2, (DesktopPartFault.none, DesktopPartFault.none, DesktopPartFault.failing))] {
        let (decomposer, _) = try make(.rust, bodyFault: faults.0, headFault: faults.1, refinerFault: faults.2)
        var counts: (repair: (rust: Int, fallback: Int), decompose: (rust: Int, fallback: Int))!
        counts = desktopRepairCounts {
            do {
                _ = try decomposer.repairBacking(source: input.source, repairMask: input.mask, subjectMask: nil)
                Issue.record("model failure \(index) did not throw")
            } catch let error as DesktopPartError {
                #expect(error == .boom)
            } catch {
                Issue.record("model failure \(index) wrong error \(error)")
            }
        }
        #if DEBUG || CASTOR_RUST_COMPARE
        #expect(counts.repair.rust == 0 && counts.repair.fallback == 0, "model failure \(index) repair: \(counts.repair)")
        #expect(counts.decompose.rust == 0 && counts.decompose.fallback == 0, "model failure \(index) decompose: \(counts.decompose)")
        #endif
    }

    // Wrong answer sizes throw the same Swift errors.
    for (index, faults) in [(0, (DesktopPartFault.wrongSize, DesktopPartFault.none, DesktopPartFault.none)),
                            (1, (DesktopPartFault.none, DesktopPartFault.wrongSize, DesktopPartFault.none)),
                            (2, (DesktopPartFault.none, DesktopPartFault.none, DesktopPartFault.wrongSize))] {
        let (decomposer, _) = try make(.rust, bodyFault: faults.0, headFault: faults.1, refinerFault: faults.2)
        let expectedName = index == 2 ? "refined tile" : "layers size"
        var counts: (repair: (rust: Int, fallback: Int), decompose: (rust: Int, fallback: Int))!
        counts = desktopRepairCounts {
            do {
                _ = try decomposer.repairBacking(source: input.source, repairMask: input.mask, subjectMask: nil)
                Issue.record("wrong size \(index) did not throw")
            } catch let error as PartDecompositionError {
                if case .unexpectedOutput(let name) = error {
                    #expect(name == expectedName)
                } else {
                    Issue.record("wrong size \(index) wrong error \(error)")
                }
            } catch {
                Issue.record("wrong size \(index) wrong error \(error)")
            }
        }
        #if DEBUG || CASTOR_RUST_COMPARE
        #expect(counts.repair.rust == 0 && counts.repair.fallback == 0, "wrong size \(index) repair: \(counts.repair)")
        #expect(counts.decompose.rust == 0 && counts.decompose.fallback == 0, "wrong size \(index) decompose: \(counts.decompose)")
        #endif
    }

    // NaN answers fail in Rust, then decompose restarts in Swift once and the
    // Rust repair finishes on the complete Swift parts.
    for (index, faults) in [(0, (DesktopPartFault.nanFirst, DesktopPartFault.none, DesktopPartFault.none)),
                            (1, (DesktopPartFault.none, DesktopPartFault.nanFirst, DesktopPartFault.none)),
                            (2, (DesktopPartFault.none, DesktopPartFault.none, DesktopPartFault.nanFirst))] {
        let (decomposer, _) = try make(.rust, bodyFault: faults.0, headFault: faults.1, refinerFault: faults.2)
        var result: (image: Bitmap, parts: PartLayers)!
        let counts = desktopRepairCounts {
            result = try? decomposer.repairBacking(source: input.source, repairMask: input.mask,
                                                   subjectMask: nil, keepsDepthInput: true)
        }
        #expect(result.image.pixels == expected.image.pixels, "NaN \(index) image")
        desktopRepairSameParts(expected.parts, result.parts, "NaN \(index)")
        #if DEBUG || CASTOR_RUST_COMPARE
        #expect(counts.decompose.rust == 0 && counts.decompose.fallback == 1, "NaN \(index) decompose: \(counts.decompose)")
        #expect(counts.repair.rust == 1 && counts.repair.fallback == 0, "NaN \(index) repair: \(counts.repair)")
        #endif
    }

    // Cancellation and invalid images propagate/return without a fallback.
    let (cancelled, _) = try make(.rust)
    let cancelCounts = desktopRepairCounts {
        do {
            _ = try cancelled.repairBacking(source: input.source, repairMask: input.mask,
                                            subjectMask: nil, isCancelled: { true })
            Issue.record("cancelled repair did not throw")
        } catch is CancellationError {
        } catch { Issue.record("wrong cancel error \(error)") }
    }
    let (invalid, _) = try make(.rust)
    let invalidMask = Bitmap(width: 3, height: 3)
    let invalidCounts = desktopRepairCounts {
        do {
            _ = try invalid.repairBacking(source: input.source, repairMask: invalidMask, subjectMask: nil)
            Issue.record("mismatched mask did not throw")
        } catch let error as PartDecompositionError {
            guard case .invalidImage = error else { Issue.record("wrong error \(error)"); return }
        } catch { Issue.record("wrong error \(error)") }
    }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(cancelCounts.repair.rust == 0 && cancelCounts.repair.fallback == 0)
    #expect(cancelCounts.decompose.rust == 0 && cancelCounts.decompose.fallback == 0)
    #expect(invalidCounts.repair.rust == 0 && invalidCounts.repair.fallback == 0)
    #expect(invalidCounts.decompose.rust == 0 && invalidCounts.decompose.fallback == 0)
    #else
    _ = cancelCounts
    _ = invalidCounts
    #endif
}

#if DEBUG
@Test func rustPartRepairHooksAndCounts() throws {
    let sparse = try desktopPartDescription(bodyHeight: 16, bodyWidth: 16, headHeight: 16, headWidth: 16,
                                            tile: 64, overlap: 8, factor: 4, cull: 0.005,
                                            longSide: 256, multiple: 64, missing: nil)
    let input = desktopRepairInput(seed: 41)
    let activeBody = [1, 2, 5], activeHead = [0, 1]
    let expectedSwift = try PartDecomposer(
        description: sparse,
        body: DesktopPartStudent(parts: 13, active: activeBody, seed: 0),
        head: DesktopPartStudent(parts: 11, active: activeHead, seed: 0),
        refiner: DesktopPartRefiner(), backend: .swift)
    expectedSwift.refinerBatch = 2
    let expected = try expectedSwift.repairBacking(source: input.source, repairMask: input.mask,
                                                   subjectMask: nil, keepsDepthInput: true)
    func make() throws -> (PartDecomposer, DesktopPartStudent) {
        let body = DesktopPartStudent(parts: 13, active: activeBody, seed: 0)
        let head = DesktopPartStudent(parts: 11, active: activeHead, seed: 0)
        let refiner = DesktopPartRefiner()
        let decomposer = try PartDecomposer(description: sparse, body: body, head: head,
                                            refiner: refiner, backend: .rust)
        decomposer.refinerBatch = 2
        return (decomposer, body)
    }
    // First, middle and last Rust window (straight, decompose boundary, repaired).
    for index in 0...2 {
        let (decomposer, _) = try make()
        RustInferTestHooks.failNext(.partRepair, after: index)
        var result: (image: Bitmap, parts: PartLayers)!
        let counts = desktopRepairCounts {
            result = try? decomposer.repairBacking(source: input.source, repairMask: input.mask,
                                                   subjectMask: nil, keepsDepthInput: true)
        }
        #expect(counts.repair.rust == 0 && counts.repair.fallback == 1, "hook \(index) repair: \(counts.repair)")
        if index == 2 {
            #expect(counts.decompose.rust == 1 && counts.decompose.fallback == 0, "hook 2 decompose: \(counts.decompose)")
        } else {
            #expect(counts.decompose.rust == 0 && counts.decompose.fallback == 0, "hook \(index) decompose: \(counts.decompose)")
        }
        #expect(result.image.pixels == expected.image.pixels)
        desktopRepairSameParts(expected.parts, result.parts, "hook \(index)")
    }
    let (restored, _) = try make()
    let restoredCounts = desktopRepairCounts {
        _ = try? restored.repairBacking(source: input.source, repairMask: input.mask,
                                        subjectMask: nil, keepsDepthInput: true)
    }
    #expect(restoredCounts.repair.rust == 1 && restoredCounts.repair.fallback == 0)
    #expect(restoredCounts.decompose.rust == 1 && restoredCounts.decompose.fallback == 0)
}
#endif
#endif
