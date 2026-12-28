#if CASTOR_RUST_CORE
import ArilsCore
import ArilsInference
import ArilsRigPortable
import Foundation
import Testing
@testable import ArilsPartInference

private func parallaxCounts(_ body: () throws -> Void) rethrows -> (rust: Int, fallback: Int) {
    RustCoreActivity.beginThreadCapture()
    defer { RustCoreActivity.endThreadCapture() }
    try body()
    return RustCoreActivity.threadCounts(.partParallax)
}

private func expectSameParallax(
    _ expected: (build: RigLayerBuild, summary: PartParallax.Summary),
    _ actual: (build: RigLayerBuild, summary: PartParallax.Summary),
    _ label: String
) {
    #expect(expected.build.rig == actual.build.rig, "\(label) rig")
    #expect(expected.summary.addedParts == actual.summary.addedParts, "\(label) added parts")
    #expect(expected.summary.pivotDepth.bitPattern == actual.summary.pivotDepth.bitPattern, "\(label) pivot")
    #expect(expected.summary.largestShift.keys.sorted() == actual.summary.largestShift.keys.sorted(), "\(label) shift keys")
    for key in expected.summary.largestShift.keys.sorted() {
        if let a = expected.summary.largestShift[key], let b = actual.summary.largestShift[key] {
            #expect(a.bitPattern == b.bitPattern, "\(label) shift \(key): \(a) vs \(b)")
        }
    }
    #expect(expected.build.layers.keys.sorted() == actual.build.layers.keys.sorted(), "\(label) layer keys")
    for key in expected.build.layers.keys.sorted() {
        guard let a = expected.build.layers[key], let b = actual.build.layers[key] else { continue }
        #expect(a.width == b.width && a.height == b.height, "\(label) layer \(key) size")
        #expect(a.pixels == b.pixels, "\(label) layer \(key) pixels")
    }
}

private func fixedDepth(_ parts: PartLayers) throws -> PartDepthMap {
    try FixedPartDepth().estimate(parts)
}

private func modelDepth(_ parts: PartLayers, seed: Int = 0) -> PartDepthMap {
    let tags = parts.tags.filter { $0 != PartModelDescription.headPartTag }
    let frameWidth = 16, frameHeight = 16
    var means: [String: Float] = [:]
    var planes: [[Float]] = []
    for (k, tag) in tags.enumerated() {
        means[tag] = Float((k * 11 + 5) % 17) / 17
        var plane = [Float](repeating: 0, count: frameWidth * frameHeight)
        for y in 0..<frameHeight {
            for x in 0..<frameWidth {
                plane[y * frameWidth + x] = Float((x * 3 + y * 5 + k * 7 + seed) % 23) / 23 * 0.8 + 0.1
            }
        }
        planes.append(plane)
    }
    let frame = PartDepthFrame(width: frameWidth, height: frameHeight, offsetX: 2, offsetY: 1,
                               fittedWidth: 10, fittedHeight: 12,
                               canvasWidth: parts.width, canvasHeight: parts.height)
    return PartDepthMap(source: .model, tags: tags, means: means, planes: planes, frame: frame)
}

private func appliedParallax(
    _ drawn: Drawn, depth: PartDepthMap? = nil, backend: CoreBackend,
    parts: PartLayers? = nil, build: RigLayerBuild? = nil, source: Bitmap? = nil
) throws -> (build: RigLayerBuild, summary: PartParallax.Summary)? {
    let parts = parts ?? drawn.parts
    let depth = try depth ?? fixedDepth(parts)
    return PartParallax.apply(to: build ?? drawn.build, source: source ?? drawn.source,
                              parts: parts, depth: depth,
                              drawOrder: PartModelDescription.defaultDrawOrderForTests,
                              backend: backend)
}

@Test func rustPartParallaxMatchesSwiftOnDrawnCharacters() throws {
    let plain = Drawn()
    let dressed = Drawn.dressed()
    for (label, drawn) in [("plain", plain), ("dressed", dressed)] {
        for depthKind in ["fixed", "model"] {
            let depth = depthKind == "fixed" ? try fixedDepth(drawn.parts) : modelDepth(drawn.parts)
            var swiftResult: (build: RigLayerBuild, summary: PartParallax.Summary)?
            var rustResult: (build: RigLayerBuild, summary: PartParallax.Summary)?
            var swiftCounts: (rust: Int, fallback: Int)!
            var rustCounts: (rust: Int, fallback: Int)!
            swiftCounts = parallaxCounts {
                swiftResult = try? appliedParallax(drawn, depth: depth, backend: .swift)
            }
            rustCounts = parallaxCounts {
                rustResult = try? appliedParallax(drawn, depth: depth, backend: .rust)
            }
            let a = try #require(swiftResult)
            let b = try #require(rustResult)
            expectSameParallax(a, b, "\(label) \(depthKind)")
            #if DEBUG || CASTOR_RUST_COMPARE
            #expect(swiftCounts.rust == 0 && swiftCounts.fallback == 0, "\(label) \(depthKind) swift: \(swiftCounts!)")
            #expect(rustCounts.rust == 1 && rustCounts.fallback == 0, "\(label) \(depthKind) rust: \(rustCounts!)")
            #endif
        }
    }
}

private func boundaryParts(_ base: Drawn, alpha: UInt8) -> PartLayers {
    var layers = base.parts.layers
    let frontIndex = base.parts.tags.firstIndex(of: "front hair")!
    let faceIndex = base.parts.tags.firstIndex(of: "face")!
    for i in 0..<(base.parts.width * base.parts.height) {
        if layers[frontIndex][i * 4 + 3] > 0 {
            layers[frontIndex][i * 4 + 3] = alpha
        }
        if layers[faceIndex][i * 4 + 3] > 0 {
            let x = i % base.parts.width
            let color: (UInt8, UInt8, UInt8) = x < 48 ? (255, 0, 0) : (0, 0, 255)
            layers[faceIndex][i * 4] = color.0
            layers[faceIndex][i * 4 + 1] = color.1
            layers[faceIndex][i * 4 + 2] = color.2
        }
    }
    return PartLayers(tags: base.parts.tags, width: base.parts.width, height: base.parts.height,
                      layers: layers, canvas: base.parts.canvas, mapping: base.parts.mapping,
                      headBox: base.parts.headBox, timings: base.parts.timings)
}

/// Dedicated parity test for the 0.95 `hiddenColoursFromShown` boundary on
/// both sides (front hair alpha 12 = through 0.95294, alpha 13 = 0.94902).
@Test func rustPartParallaxHiddenThresholdBoundaryParity() throws {
    let drawn = Drawn()
    var swiftBySide: [(build: RigLayerBuild, summary: PartParallax.Summary)] = []
    for alpha: UInt8 in [12, 13] {
        let parts = boundaryParts(drawn, alpha: alpha)
        let depth = try fixedDepth(parts)
        var swiftResult: (build: RigLayerBuild, summary: PartParallax.Summary)?
        var rustResult: (build: RigLayerBuild, summary: PartParallax.Summary)?
        var counts: (rust: Int, fallback: Int)!
        swiftResult = try? appliedParallax(drawn, depth: depth, backend: .swift, parts: parts)
        counts = parallaxCounts {
            rustResult = try? appliedParallax(drawn, depth: depth, backend: .rust, parts: parts)
        }
        let a = try #require(swiftResult)
        let b = try #require(rustResult)
        expectSameParallax(a, b, "boundary alpha \(alpha)")
        #if DEBUG || CASTOR_RUST_COMPARE
        #expect(counts.rust == 1 && counts.fallback == 0, "alpha \(alpha): \(counts!)")
        #endif
        swiftBySide.append(a)
    }
    // The fixture really crosses the boundary: alpha 13 triggers the hidden
    // colour pass and changes the result relative to alpha 12.
    var changed = swiftBySide[0].build.rig != swiftBySide[1].build.rig
    for key in swiftBySide[0].build.layers.keys {
        if let a = swiftBySide[0].build.layers[key], let b = swiftBySide[1].build.layers[key],
           a.pixels != b.pixels {
            changed = true
        }
    }
    #expect(changed, "fixture did not straddle the 0.95 hidden-colour boundary")
}

@Test func rustApplyRejectsMalformedInputsWithoutFallingBack() throws {
    let drawn = Drawn()
    let depth = try fixedDepth(drawn.parts)
    let order = PartModelDescription.defaultDrawOrderForTests

    func expectRustFailure(_ label: String, parts: PartLayers, depth: PartDepthMap = depth,
                           source: Bitmap = drawn.source) {
        do {
            _ = try PartParallax.rustApply(to: drawn.build, source: source, parts: parts, depth: depth,
                                           drawOrder: order, settings: PartParallax.Settings(),
                                           poseSweep: .seeThroughHead)
            Issue.record("\(label) did not throw")
        } catch PartRustFailure.failed {
        } catch {
            Issue.record("\(label) wrong error \(error)")
        }
    }

    // Wrong layer shape/length and missing layer.
    var shortLayer = drawn.parts
    shortLayer.layers[0] = [1, 2, 3]
    expectRustFailure("short layer", parts: shortLayer)
    var missingLayer = drawn.parts
    missingLayer.layers.removeLast()
    expectRustFailure("missing layer", parts: missingLayer)
    // Zero canvas/mapping is rejected by Rust limits before allocation.
    var zeroMapping = drawn.parts.mapping
    zeroMapping.paddedWidth = 0
    let mappingParts = PartLayers(tags: drawn.parts.tags, width: drawn.parts.width, height: drawn.parts.height,
                                  layers: drawn.parts.layers, canvas: drawn.parts.canvas, mapping: zeroMapping,
                                  headBox: drawn.parts.headBox, timings: drawn.parts.timings)
    expectRustFailure("zero mapping", parts: mappingParts)
    // NaN and infinity in depth means or planes fail without panicking.
    var nanMeans = depth.means
    nanMeans["topwear"] = .nan
    let nanMeanDepth = PartDepthMap(source: depth.source, tags: depth.tags, means: nanMeans,
                                    planes: nil, frame: nil)
    expectRustFailure("NaN mean", parts: drawn.parts, depth: nanMeanDepth)
    var infMeans = depth.means
    infMeans["face"] = .infinity
    let infMeanDepth = PartDepthMap(source: depth.source, tags: depth.tags, means: infMeans,
                                    planes: nil, frame: nil)
    expectRustFailure("infinite mean", parts: drawn.parts, depth: infMeanDepth)
    let model = modelDepth(drawn.parts)
    var nanPlanes = model.planes!
    nanPlanes[2][17] = .nan
    let nanPlaneDepth = PartDepthMap(source: .model, tags: model.tags, means: model.means,
                                     planes: nanPlanes, frame: model.frame)
    expectRustFailure("NaN plane", parts: drawn.parts, depth: nanPlaneDepth)
    var wrongPlaneShape = model.planes!
    wrongPlaneShape[0] = Array(wrongPlaneShape[0].prefix(10))
    let wrongShapeDepth = PartDepthMap(source: .model, tags: model.tags, means: model.means,
                                       planes: wrongPlaneShape, frame: model.frame)
    expectRustFailure("wrong plane shape", parts: drawn.parts, depth: wrongShapeDepth)
}

@Test func rustPartParallaxNaNDepthFallsBackOnceInsideApply() throws {
    let drawn = Drawn.dressed()
    let depth = try fixedDepth(drawn.parts)
    var means = depth.means
    means["topwear"] = .nan
    let badDepth = PartDepthMap(source: .fixed, tags: depth.tags, means: means, planes: nil, frame: nil)
    let expected = try #require(try appliedParallax(drawn, depth: badDepth, backend: .swift))
    var result: (build: RigLayerBuild, summary: PartParallax.Summary)?
    let counts = parallaxCounts {
        result = try? appliedParallax(drawn, depth: badDepth, backend: .rust)
    }
    let actual = try #require(result)
    expectSameParallax(expected, actual, "NaN depth fallback")
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(counts.rust == 0 && counts.fallback == 1, "counts: \(counts)")
    #endif
}

@Test func rustPartParallaxNilOutputsAreOrdinarySuccess() throws {
    let drawn = Drawn()
    let depth = try fixedDepth(drawn.parts)
    // No hair or clothes: every layer()/pulledLayer() is nil, not a failure.
    var emptyLayers = drawn.parts
    for index in emptyLayers.layers.indices {
        for i in stride(from: 3, to: emptyLayers.layers[index].count, by: 4) {
            emptyLayers.layers[index][i] = 0
        }
    }
    var emptyResult: (build: RigLayerBuild, summary: PartParallax.Summary)?
    var emptyCounts: (rust: Int, fallback: Int)!
    emptyCounts = parallaxCounts {
        emptyResult = try? appliedParallax(drawn, depth: depth, backend: .rust, parts: emptyLayers)
    }
    let empty = try #require(emptyResult)
    #expect(empty.summary.addedParts.isEmpty)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(emptyCounts.rust == 1 && emptyCounts.fallback == 0, "empty: \(emptyCounts!)")
    #endif
    // Guard nil (build without a head) is also a normal success, counted once.
    var headless = drawn.build
    headless.rig.parts.removeAll { $0.kind == .head }
    var nilResult: (build: RigLayerBuild, summary: PartParallax.Summary)?
    var didThrow = false
    var nilCounts: (rust: Int, fallback: Int)!
    nilCounts = parallaxCounts {
        do {
            nilResult = try PartParallax.rustApply(to: headless, source: drawn.source, parts: drawn.parts,
                                                   depth: depth,
                                                   drawOrder: PartModelDescription.defaultDrawOrderForTests,
                                                   settings: PartParallax.Settings(), poseSweep: .seeThroughHead)
        } catch { didThrow = true }
    }
    #expect(!didThrow && nilResult == nil)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(nilCounts.rust == 0 && nilCounts.fallback == 0, "nil rustApply: \(nilCounts!)")
    #endif
    var applyNil: (build: RigLayerBuild, summary: PartParallax.Summary)?
    var applyNilSet = false
    var applyNilCounts: (rust: Int, fallback: Int)!
    applyNilCounts = parallaxCounts {
        applyNil = PartParallax.apply(to: headless, source: drawn.source, parts: drawn.parts, depth: depth,
                                      drawOrder: PartModelDescription.defaultDrawOrderForTests,
                                      backend: .rust)
        applyNilSet = true
    }
    #expect(applyNilSet && applyNil == nil)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(applyNilCounts.rust == 1 && applyNilCounts.fallback == 0, "nil apply: \(applyNilCounts!)")
    #endif
}

#if DEBUG
@Test func rustPartParallaxHandoffFailuresRestartSwiftOnce() throws {
    let drawn = Drawn.dressed()
    let depth = try fixedDepth(drawn.parts)
    let expected = try #require(try appliedParallax(drawn, depth: depth, backend: .swift))
    var probe: (build: RigLayerBuild, summary: PartParallax.Summary)?
    RustInferTestHooks.startCounting(.partParallax)
    let probeCounts = parallaxCounts {
        probe = try? appliedParallax(drawn, depth: depth, backend: .rust)
    }
    let handoffs = RustInferTestHooks.handoffCount(.partParallax)
    RustInferTestHooks.stopCounting(.partParallax)
    #expect(probeCounts.rust == 1 && probeCounts.fallback == 0, "probe: \(probeCounts)")
    #expect(handoffs >= 3, "need first/middle/last handoffs, got \(handoffs)")
    expectSameParallax(expected, try #require(probe), "probe")
    for index in [0, handoffs / 2, handoffs - 1] {
        RustInferTestHooks.failNext(.partParallax, after: index)
        var result: (build: RigLayerBuild, summary: PartParallax.Summary)?
        let counts = parallaxCounts {
            result = try? appliedParallax(drawn, depth: depth, backend: .rust)
        }
        #expect(counts.rust == 0 && counts.fallback == 1, "hook \(index): \(counts)")
        expectSameParallax(expected, try #require(result), "hook \(index)")
        // The next apply is clean: no hook or partial state leaked.
        var restored: (build: RigLayerBuild, summary: PartParallax.Summary)?
        let restoredCounts = parallaxCounts {
            restored = try? appliedParallax(drawn, depth: depth, backend: .rust)
        }
        #expect(restoredCounts.rust == 1 && restoredCounts.fallback == 0, "restored \(index): \(restoredCounts)")
        expectSameParallax(expected, try #require(restored), "restored \(index)")
    }
}
#endif
#endif
