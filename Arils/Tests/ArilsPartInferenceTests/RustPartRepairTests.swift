#if CASTOR_RUST_CORE
import ArilsCore
import ArilsInference
import ArilsRigPortable
import Foundation
import Testing
@testable import ArilsPartInference

private func repairAndDecomposeCounts(
    _ body: () throws -> Void
) rethrows -> (repair: (rust: Int, fallback: Int), decompose: (rust: Int, fallback: Int)) {
    RustCoreActivity.beginThreadCapture()
    defer { RustCoreActivity.endThreadCapture() }
    try body()
    return (RustCoreActivity.threadCounts(.partRepair), RustCoreActivity.threadCounts(.partDecompose))
}

private func repairMaskedPicture(width: Int = 12, height: Int = 20) -> (source: Bitmap, mask: Bitmap) {
    let picture = sparsePicture()
    var source = Bitmap(width: picture.width, height: picture.height)
    source.pixels = picture.rgba
    var mask = Bitmap(width: width, height: height)
    for y in 4..<16 {
        for x in 2..<10 {
            let i = (y * width + x) * 4
            mask.pixels[i] = 255
            mask.pixels[i + 1] = 255
            mask.pixels[i + 2] = 255
            mask.pixels[i + 3] = 255
        }
    }
    return (source, mask)
}

private func repairSubjectMask(width: Int = 12, height: Int = 20) -> FloatPlane {
    var plane = FloatPlane(width: width, height: height)
    for y in 0..<height {
        for x in 0..<width {
            let i = y * width + x
            if (x + y) % 7 == 0 {
                plane.values[i] = 0.25
            } else if (x * 3 + y) % 5 == 0 {
                plane.values[i] = 0.75
            } else {
                plane.values[i] = 1.0
            }
        }
    }
    return plane
}

@Test func rustAndSwiftRepairBackingMatch() throws {
    let description = sparsePartDescription()
    let input = repairMaskedPicture()
    let source = input.source, mask = input.mask
    let subjectMask = repairSubjectMask()
    let mismatchedMask = FloatPlane(width: 5, height: 5, fill: 0)
    let cases: [(String, FloatPlane?, Bool)] = [
        ("no-mask", nil, true),
        ("mask", subjectMask, true),
        ("mismatched-mask", mismatchedMask, false),
    ]
    for (label, subject, keepsDepth) in cases {
        let swiftBody = PartTestSparseStudent(parts: 13, active: [1, 2, 5])
        let swiftHead = PartTestSparseStudent(parts: 11, active: [0, 1])
        let swiftRefiner = PartTestSparseRefiner()
        let swift = try PartDecomposer(description: description, body: swiftBody, head: swiftHead,
                                       refiner: swiftRefiner, backend: .swift)
        let rustBody = PartTestSparseStudent(parts: 13, active: [1, 2, 5])
        let rustHead = PartTestSparseStudent(parts: 11, active: [0, 1])
        let rustRefiner = PartTestSparseRefiner()
        let rust = try PartDecomposer(description: description, body: rustBody, head: rustHead,
                                      refiner: rustRefiner, backend: .rust)
        swift.refinerBatch = 2
        rust.refinerBatch = 2
        var expected: (image: Bitmap, parts: PartLayers)!
        var swiftCounts: (repair: (rust: Int, fallback: Int), decompose: (rust: Int, fallback: Int))!
        swiftCounts = repairAndDecomposeCounts {
            expected = try? swift.repairBacking(source: source, repairMask: mask, subjectMask: subject,
                                                keepsDepthInput: keepsDepth)
        }
        #if DEBUG || CASTOR_RUST_COMPARE
        #expect(swiftCounts.repair.rust == 0 && swiftCounts.repair.fallback == 0, "\(label) swift repair: \(swiftCounts.repair)")
        #expect(swiftCounts.decompose.rust == 0 && swiftCounts.decompose.fallback == 0, "\(label) swift decompose: \(swiftCounts.decompose)")
        #endif

        var actual: (image: Bitmap, parts: PartLayers)!
        let rustCounts = repairAndDecomposeCounts {
            actual = try? rust.repairBacking(source: source, repairMask: mask, subjectMask: subject,
                                             keepsDepthInput: keepsDepth)
        }
        #if DEBUG || CASTOR_RUST_COMPARE
        #expect(rustCounts.repair.rust == 1 && rustCounts.repair.fallback == 0, "\(label) rust repair: \(rustCounts.repair)")
        #expect(rustCounts.decompose.rust == 1 && rustCounts.decompose.fallback == 0, "\(label) rust decompose: \(rustCounts.decompose)")
        #endif
        #expect(actual.image.pixels == expected.image.pixels, "\(label) image")
        #expect(actual.image.width == expected.image.width && actual.image.height == expected.image.height)
        expectPartOutputsEqual(expected.parts, actual.parts, label)
        switch (expected.parts.depthInput, actual.parts.depthInput) {
        case let (a?, b?):
            #expect(a.frame == b.frame, "\(label) depth frame")
            #expect(partBitsEqual(a.picture, b.picture), "\(label) depth picture")
            #expect(a.alphas == b.alphas, "\(label) depth alphas")
        case (nil, nil):
            break
        default:
            Issue.record("\(label) depthInput presence differs")
        }
    }
}

@Test func rustRepairKernelsMatchSwiftStandalone() throws {
    let description = sparsePartDescription()
    let picture = sparsePicture()
    let source = repairMaskedPicture().source
    let mask = repairMaskedPicture().mask
    let subjectMask = repairSubjectMask()
    let mismatchedMask = FloatPlane(width: 5, height: 5, fill: 0)
    let swift = try PartDecomposer(
        description: description,
        body: PartTestSparseStudent(parts: 13, active: [1, 2, 5]),
        head: PartTestSparseStudent(parts: 11, active: [0, 1]),
        refiner: PartTestSparseRefiner(), backend: .swift)
    let parts = try swift.decompose(rgba: picture.rgba, width: picture.width, height: picture.height,
                                    keepsDepthInput: true)
    // straightRGBA: no mask, same-size mask, mismatched mask.
    for subject in [nil, subjectMask, mismatchedMask] as [FloatPlane?] {
        let expected = PartDecomposer.straightRGBA(source, subjectMask: subject)
        let actual = try PartDecomposer.rustStraightRGBA(source, subjectMask: subject)
        #expect(actual == expected, "straight \(String(describing: subject?.width))")
    }
    // repaired: all backing tags, a subset, and none.
    let backingSets: [[String]] = [
        swift.backingTags,
        swift.backingTags.filter { $0 == "neck" || $0 == "back hair" || $0 == "topwear" },
        [],
    ]
    for backing in backingSets {
        let expected = PartDecomposer.repaired(source: source, repairMask: mask, parts: parts, backing: backing)
        let actual = try PartDecomposer.rustRepaired(source: source, repairMask: mask, parts: parts, backing: backing)
        #expect(actual.pixels == expected.pixels, "repaired \(backing.count)")
        #expect(actual.width == expected.width && actual.height == expected.height)
    }
    // A non-finite subject mask fails cleanly instead of crashing.
    var nanMask = subjectMask
    nanMask.values[7] = .nan
    #expect(throws: PartRustFailure.self) {
        _ = try PartDecomposer.rustStraightRGBA(source, subjectMask: nanMask)
    }
    let infinityMask = FloatPlane(width: 12, height: 20, fill: .infinity)
    #expect(throws: PartRustFailure.self) {
        _ = try PartDecomposer.rustStraightRGBA(source, subjectMask: infinityMask)
    }
    // A layer of the wrong size or a zero padded width fails cleanly.
    var brokenParts = parts
    let firstBackingIndex = swift.backingTags.compactMap { parts.tags.firstIndex(of: $0) }.first!
    brokenParts.layers[firstBackingIndex] = []
    #expect(throws: PartRustFailure.self) {
        _ = try PartDecomposer.rustRepaired(source: source, repairMask: mask, parts: brokenParts,
                                            backing: swift.backingTags)
    }
    var zeroMapping = parts.mapping
    zeroMapping.paddedWidth = 0
    let zeroParts = PartLayers(tags: parts.tags, width: parts.width, height: parts.height,
                               layers: parts.layers, canvas: parts.canvas, mapping: zeroMapping,
                               headBox: parts.headBox, timings: parts.timings)
    #expect(throws: PartRustFailure.self) {
        _ = try PartDecomposer.rustRepaired(source: source, repairMask: mask, parts: zeroParts,
                                            backing: swift.backingTags)
    }
}

@Test func repairBackingModelFailuresPropagateUnchanged() throws {
    let description = sparsePartDescription()
    let input = repairMaskedPicture()
    func check(_ body: PartTestSparseStudent, _ head: PartTestSparseStudent,
               _ refiner: PartTestSparseRefiner, _ label: String) throws {
        let decomposer = try PartDecomposer(description: description, body: body, head: head,
                                            refiner: refiner, backend: .rust)
        decomposer.refinerBatch = 2
        var counts: (repair: (rust: Int, fallback: Int), decompose: (rust: Int, fallback: Int))!
        counts = repairAndDecomposeCounts {
            do {
                _ = try decomposer.repairBacking(source: input.source, repairMask: input.mask,
                                                 subjectMask: nil)
                Issue.record("\(label) did not throw")
            } catch let error as PartTestError {
                #expect(error == .boom, "\(label) error")
            } catch {
                Issue.record("\(label) wrong error \(error)")
            }
        }
        #if DEBUG || CASTOR_RUST_COMPARE
        #expect(counts.repair.rust == 0 && counts.repair.fallback == 0, "\(label) repair: \(counts.repair)")
        #expect(counts.decompose.rust == 0 && counts.decompose.fallback == 0, "\(label) decompose: \(counts.decompose)")
        #endif
    }
    try check(PartTestSparseStudent(parts: 13, active: [1, 2, 5], behavior: .failing),
              PartTestSparseStudent(parts: 11, active: [0, 1]), PartTestSparseRefiner(), "body")
    try check(PartTestSparseStudent(parts: 13, active: [1, 2, 5]),
              PartTestSparseStudent(parts: 11, active: [0, 1], behavior: .failing),
              PartTestSparseRefiner(), "head")
    try check(PartTestSparseStudent(parts: 13, active: [1, 2, 5]),
              PartTestSparseStudent(parts: 11, active: [0, 1]),
              PartTestSparseRefiner(behavior: .failing), "refiner")
}

@Test func repairBackingWrongAnswerSizesMatchSwiftErrors() throws {
    let description = sparsePartDescription()
    let input = repairMaskedPicture()
    func run(_ body: PartTestSparseStudent, _ head: PartTestSparseStudent,
             _ refiner: PartTestSparseRefiner, _ backend: CoreBackend) -> (String?, Bool) {
        let decomposer = try! PartDecomposer(description: description, body: body, head: head,
                                             refiner: refiner, backend: backend)
        decomposer.refinerBatch = 2
        do {
            _ = try decomposer.repairBacking(source: input.source, repairMask: input.mask,
                                             subjectMask: nil)
            return (nil, false)
        } catch let error as PartDecompositionError {
            if case .unexpectedOutput(let name) = error { return (name, true) }
            return ("other", true)
        } catch {
            return ("other error", true)
        }
    }
    let cases: [(String, PartTestSparseStudent.Behavior, PartTestSparseStudent.Behavior,
                 PartTestSparseRefiner.Behavior, String)] = [
        ("body", .wrongSize, .normal, .normal, "layers size"),
        ("head", .normal, .wrongSize, .normal, "layers size"),
        ("refiner", .normal, .normal, .wrongSize, "refined tile"),
    ]
    for (label, bodyBehavior, headBehavior, refinerBehavior, expectedName) in cases {
        for backend in [CoreBackend.swift, CoreBackend.rust] {
            var result: (String?, Bool)!
            let counts = repairAndDecomposeCounts {
                result = run(PartTestSparseStudent(parts: 13, active: [1, 2, 5], behavior: bodyBehavior),
                             PartTestSparseStudent(parts: 11, active: [0, 1], behavior: headBehavior),
                             PartTestSparseRefiner(behavior: refinerBehavior), backend)
            }
            #expect(result.0 == expectedName && result.1 == true,
                    "\(label) \(backend): \(String(describing: result))")
            #if DEBUG || CASTOR_RUST_COMPARE
            #expect(counts.repair.rust == 0 && counts.repair.fallback == 0,
                    "\(label) \(backend) repair: \(counts.repair)")
            #expect(counts.decompose.rust == 0 && counts.decompose.fallback == 0,
                    "\(label) \(backend) decompose: \(counts.decompose)")
            #endif
        }
    }
}

@Test func repairBackingNaNAndNonFiniteFailuresRestartSwiftOnce() throws {
    let description = sparsePartDescription()
    let input = repairMaskedPicture()
    let normalSwift = try PartDecomposer(
        description: description,
        body: PartTestSparseStudent(parts: 13, active: [1, 2, 5]),
        head: PartTestSparseStudent(parts: 11, active: [0, 1]),
        refiner: PartTestSparseRefiner(), backend: .swift)
    normalSwift.refinerBatch = 2
    let expected = try normalSwift.repairBacking(source: input.source, repairMask: input.mask,
                                                 subjectMask: nil, keepsDepthInput: true)
    let cases: [(String, PartTestSparseStudent.Behavior, PartTestSparseStudent.Behavior,
                 PartTestSparseRefiner.Behavior)] = [
        ("body", .nanFirst, .normal, .normal),
        ("head", .normal, .nanFirst, .normal),
        ("refiner", .normal, .normal, .nanFirst),
    ]
    for (label, bodyBehavior, headBehavior, refinerBehavior) in cases {
        let decomposer = try PartDecomposer(
            description: description,
            body: PartTestSparseStudent(parts: 13, active: [1, 2, 5], behavior: bodyBehavior),
            head: PartTestSparseStudent(parts: 11, active: [0, 1], behavior: headBehavior),
            refiner: PartTestSparseRefiner(behavior: refinerBehavior), backend: .rust)
        decomposer.refinerBatch = 2
        var result: (image: Bitmap, parts: PartLayers)!
        let counts = repairAndDecomposeCounts {
            result = try? decomposer.repairBacking(source: input.source, repairMask: input.mask,
                                                   subjectMask: nil, keepsDepthInput: true)
        }
        // Rust decompose rejects the NaN, Swift restarts decompose once, then
        // the Rust repair finishes on the complete Swift parts.
        #if DEBUG || CASTOR_RUST_COMPARE
        #expect(counts.decompose.rust == 0 && counts.decompose.fallback == 1,
                "\(label) decompose: \(counts.decompose)")
        #expect(counts.repair.rust == 1 && counts.repair.fallback == 0,
                "\(label) repair: \(counts.repair)")
        #endif
        #expect(result.image.pixels == expected.image.pixels, "\(label) image")
        expectPartOutputsEqual(expected.parts, result.parts, "\(label) NaN")
    }
}

@Test func repairBackingCancellationAndInvalidImagesDoNotFallBack() throws {
    let description = sparsePartDescription()
    let input = repairMaskedPicture()
    let decomposer = try PartDecomposer(
        description: description,
        body: PartTestSparseStudent(parts: 13, active: [1, 2, 5]),
        head: PartTestSparseStudent(parts: 11, active: [0, 1]),
        refiner: PartTestSparseRefiner(), backend: .rust)
    var counts = repairAndDecomposeCounts {
        do {
            _ = try decomposer.repairBacking(source: input.source, repairMask: input.mask,
                                             subjectMask: nil, isCancelled: { true })
            Issue.record("cancelled repair did not throw")
        } catch is CancellationError {
        } catch {
            Issue.record("wrong cancellation error \(error)")
        }
    }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(counts.repair.rust == 0 && counts.repair.fallback == 0, "cancel repair: \(counts.repair)")
    #expect(counts.decompose.rust == 0 && counts.decompose.fallback == 0, "cancel decompose: \(counts.decompose)")
    #endif

    // A mask of another size throws invalidImage before any Rust call.
    let wrongMask = Bitmap(width: 5, height: 5)
    counts = repairAndDecomposeCounts {
        do {
            _ = try decomposer.repairBacking(source: input.source, repairMask: wrongMask, subjectMask: nil)
            Issue.record("mismatched mask did not throw")
        } catch let error as PartDecompositionError {
            guard case .invalidImage = error else { Issue.record("wrong error \(error)"); return }
        } catch {
            Issue.record("wrong error \(error)")
        }
    }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(counts.repair.rust == 0 && counts.repair.fallback == 0, "mismatch repair: \(counts.repair)")
    #expect(counts.decompose.rust == 0 && counts.decompose.fallback == 0, "mismatch decompose: \(counts.decompose)")
    #endif

    // A zero-size source is an ordinary invalid image, not a fallback.
    let emptySource = Bitmap(width: 0, height: 4)
    let emptyMask = Bitmap(width: 0, height: 4)
    counts = repairAndDecomposeCounts {
        do {
            _ = try decomposer.repairBacking(source: emptySource, repairMask: emptyMask, subjectMask: nil)
            Issue.record("empty source did not throw")
        } catch let error as PartDecompositionError {
            guard case .invalidImage = error else { Issue.record("wrong error \(error)"); return }
        } catch {
            Issue.record("wrong error \(error)")
        }
    }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(counts.repair.rust == 0 && counts.repair.fallback == 0, "empty repair: \(counts.repair)")
    #expect(counts.decompose.rust == 0 && counts.decompose.fallback == 0, "empty decompose: \(counts.decompose)")
    #endif
}

#if DEBUG
@Test func rustPartRepairHookFailuresRestartWholeEntry() throws {
    let description = sparsePartDescription()
    let input = repairMaskedPicture()
    let swift = try PartDecomposer(
        description: description,
        body: PartTestSparseStudent(parts: 13, active: [1, 2, 5]),
        head: PartTestSparseStudent(parts: 11, active: [0, 1]),
        refiner: PartTestSparseRefiner(), backend: .swift)
    swift.refinerBatch = 2
    let expected = try swift.repairBacking(source: input.source, repairMask: input.mask,
                                           subjectMask: nil, keepsDepthInput: true)

    // Hook indices: 0 before straightRGBA, 1 before decompose, 2 before repaired.
    for index in [0, 1, 2] {
        let body = PartTestSparseStudent(parts: 13, active: [1, 2, 5])
        let head = PartTestSparseStudent(parts: 11, active: [0, 1])
        let refiner = PartTestSparseRefiner()
        let decomposer = try PartDecomposer(description: description, body: body, head: head,
                                            refiner: refiner, backend: .rust)
        decomposer.refinerBatch = 2
        RustInferTestHooks.failNext(.partRepair, after: index)
        var result: (image: Bitmap, parts: PartLayers)!
        let counts = repairAndDecomposeCounts {
            result = try? decomposer.repairBacking(source: input.source, repairMask: input.mask,
                                                   subjectMask: nil, keepsDepthInput: true)
        }
        #expect(counts.repair.rust == 0 && counts.repair.fallback == 1, "hook \(index) repair: \(counts.repair)")
        if index == 2 {
            // The first attempt's Rust decompose already succeeded before the
            // late repair failure; the whole repair then restarted in Swift.
            #expect(counts.decompose.rust == 1 && counts.decompose.fallback == 0,
                    "hook 2 decompose: \(counts.decompose)")
            #expect(body.runs == 2, "hook 2 body runs \(body.runs)")
        } else {
            #expect(counts.decompose.rust == 0 && counts.decompose.fallback == 0,
                    "hook \(index) decompose: \(counts.decompose)")
            #expect(body.runs == 1, "hook \(index) body runs \(body.runs)")
        }
        #expect(result.image.pixels == expected.image.pixels, "hook \(index) image")
        expectPartOutputsEqual(expected.parts, result.parts, "hook \(index)")
    }

    // A decompose failure inside repairBacking restarts decompose in Swift,
    // then the Rust repair completes on the complete Swift parts.
    let decomposeBody = PartTestSparseStudent(parts: 13, active: [1, 2, 5])
    let decomposeHead = PartTestSparseStudent(parts: 11, active: [0, 1])
    let decomposeRefiner = PartTestSparseRefiner()
    let decomposeRepair = try PartDecomposer(description: description, body: decomposeBody,
                                             head: decomposeHead, refiner: decomposeRefiner,
                                             backend: .rust)
    decomposeRepair.refinerBatch = 2
    RustInferTestHooks.failNext(.partDecompose)
    var result: (image: Bitmap, parts: PartLayers)!
    let counts = repairAndDecomposeCounts {
        result = try? decomposeRepair.repairBacking(source: input.source, repairMask: input.mask,
                                                    subjectMask: nil, keepsDepthInput: true)
    }
    #expect(counts.decompose.rust == 0 && counts.decompose.fallback == 1, "decompose hook: \(counts.decompose)")
    #expect(counts.repair.rust == 1 && counts.repair.fallback == 0, "decompose hook repair: \(counts.repair)")
    #expect(result.image.pixels == expected.image.pixels)
    expectPartOutputsEqual(expected.parts, result.parts, "decompose hook")

    // After the hook is consumed, a fresh call runs both modules in Rust again.
    let clean = try PartDecomposer(
        description: description,
        body: PartTestSparseStudent(parts: 13, active: [1, 2, 5]),
        head: PartTestSparseStudent(parts: 11, active: [0, 1]),
        refiner: PartTestSparseRefiner(), backend: .rust)
    clean.refinerBatch = 2
    let cleanCounts = repairAndDecomposeCounts {
        _ = try? clean.repairBacking(source: input.source, repairMask: input.mask,
                                     subjectMask: nil, keepsDepthInput: true)
    }
    #expect(cleanCounts.repair.rust == 1 && cleanCounts.repair.fallback == 0)
    #expect(cleanCounts.decompose.rust == 1 && cleanCounts.decompose.fallback == 0)
}
#endif
#endif
