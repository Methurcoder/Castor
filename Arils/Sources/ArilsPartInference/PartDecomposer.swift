import ArilsCore
import ArilsInference
import Foundation

/// Where the decomposition canvas sits on the picture: the subject's box plus
/// 2 %, padded to the canvas aspect and scaled to the canvas (See-through's
/// `ST_RECT=1` canvas, so the parts line up with See-through's).
public struct PartCanvasMapping: Codable, Equatable, Sendable {
    public var sourceWidth: Int
    public var sourceHeight: Int
    public var cropX: Int
    public var cropY: Int
    public var padX: Int
    public var padY: Int
    public var paddedWidth: Int
    public var paddedHeight: Int
    public var canvasWidth: Int
    public var canvasHeight: Int

    /// Continuous canvas coordinates (pixel centres at +0.5) of a picture pixel centre.
    public func canvasPoint(sourceX: Int, sourceY: Int) -> (x: Double, y: Double) {
        let px = Double(sourceX - cropX + padX) + 0.5
        let py = Double(sourceY - cropY + padY) + 0.5
        return (px * Double(canvasWidth) / Double(paddedWidth) - 0.5,
                py * Double(canvasHeight) / Double(paddedHeight) - 0.5)
    }
}

/// The parts of one picture on the decomposition canvas.
public struct PartLayers: Sendable {
    public let tags: [String]
    public let width: Int
    public let height: Int
    /// Straight (not premultiplied) RGBA, `width * height * 4` bytes per part, in `tags` order.
    public var layers: [[UInt8]]
    /// The picture on the canvas, straight RGBA.
    public let canvas: [UInt8]
    public let mapping: PartCanvasMapping
    /// Head crop on the canvas (x0, y0, x1, y1), or nil when no head was found.
    public let headBox: [Int]?
    /// Milliseconds per stage and the refiner's tile count.
    public var timings: [String: Double]
    /// What the depth model reads, when `decompose` was asked to keep it.
    public var depthInput: PartDepthInput? = nil

    public func layer(_ tag: String) -> [UInt8]? {
        tags.firstIndex(of: tag).map { layers[$0] }
    }
}

public enum PartDecompositionError: Error, CustomStringConvertible {
    case invalidImage
    case emptyImage
    case unexpectedOutput(String)

    public var description: String {
        switch self {
        case .invalidImage: "The picture has no pixels."
        case .emptyImage: "The picture has no visible pixels."
        case let .unexpectedOutput(name): "A part model returned an unexpected \(name)."
        }
    }
}

/// The 3D lab's iGPU engine: two distilled students split the picture into
/// 24 parts (body 13, head 11), a tiled refiner sharpens each part, and the
/// visible colour of every part is taken from the picture itself. A port of
/// the lab's `igpu.py`; the networks run through `InferenceModel` (Core ML on
/// the Mac, ONNX Runtime on Windows).
public final class PartDecomposer: @unchecked Sendable {
    public let description: PartModelDescription
    private let body: any InferenceModel
    private let head: any InferenceModel
    private let refiner: any InferenceModel
    /// Time spent inside the refiner network during the last `decompose` (profiling).
    private var modelSeconds: Double = 0
    /// Rust for `partDecompose`, `partRepair` and `partParallax` when enabled.
    public let backend: CoreBackend

    public init(description: PartModelDescription, body: any InferenceModel, head: any InferenceModel,
                refiner: any InferenceModel, backend: CoreBackend = .automatic) throws {
        try description.validate()
        self.description = description
        self.body = body
        self.head = head
        self.refiner = refiner
        self.backend = backend
    }

    public var tags: [String] { description.tags }

    /// Splits a straight RGBA picture into parts. Transparent pixels are
    /// outside the character; pass a cut-out (or apply the subject mask to
    /// alpha) for a picture with a background.
    /// `keepsDepthInput` also keeps what the depth model reads (`PartLayers.depthInput`).
    public func decompose(rgba: [UInt8], width: Int, height: Int, keepsDepthInput: Bool = false,
                          isCancelled: @Sendable () -> Bool = { false }) throws -> PartLayers {
        #if CASTOR_RUST_CORE
        if backend.runsRust(.partDecompose) {
            do {
                let result = try Self.rustDecompose(
                    description: description, body: body, head: head, refiner: refiner,
                    rgba: rgba, width: width, height: height, keepsDepthInput: keepsDepthInput,
                    refinerBatch: max(1, refinerBatch), isCancelled: isCancelled)
                RustCoreActivity.recordRust(.partDecompose)
                return result
            } catch PartRustFailure.failed {
                RustCoreActivity.recordFallback(.partDecompose)
            }
            // Rust failed part-way: restart the whole public entry in Swift.
        }
        #endif
        return try decomposeInSwift(rgba: rgba, width: width, height: height,
                                    keepsDepthInput: keepsDepthInput, isCancelled: isCancelled)
    }

    /// The original Swift implementation, unchanged.
    private func decomposeInSwift(rgba: [UInt8], width: Int, height: Int, keepsDepthInput: Bool = false,
                                  isCancelled: @Sendable () -> Bool = { false }) throws -> PartLayers {
        guard width > 0, height > 0, rgba.count == width * height * 4 else { throw PartDecompositionError.invalidImage }
        func checkCancellation() throws { if isCancelled() { throw CancellationError() } }
        let started = Date()
        var timings: [String: Double] = [:]

        // Canvas ----------------------------------------------------------
        let (canvasPremultiplied, mapping) = try Self.canvas(rgba: rgba, width: width, height: height,
                                                              longSide: description.canvasLongSide,
                                                              multiple: description.canvasMultiple)
        let W = mapping.canvasWidth, H = mapping.canvasHeight
        let canvas = Self.straight(canvasPremultiplied, width: W, height: H)
        try checkCancellation()

        // Body student -----------------------------------------------------
        var stage = Date()
        let bodySpec = description.body
        let box = Self.letterbox(canvas: canvas, width: W, height: H, toHeight: bodySpec.height, toWidth: bodySpec.width)
        let bodyOut = try run(body, input: bodySpec.input, output: bodySpec.output,
                              values: box.frame, shape: [1, 4, bodySpec.height, bodySpec.width],
                              parts: bodySpec.tags.count)
        timings["body_ms"] = Date().timeIntervalSince(stage) * 1000
        try checkCancellation()

        let factor = description.refiner.factor
        let smallWidth = max(1, Int((Double(W) / Double(factor)).rounded(.toNearestOrEven)))
        let smallHeight = max(1, Int((Double(H) / Double(factor)).rounded(.toNearestOrEven)))
        var small: [[Float]] = []   // per part, 4 planes at the refiner's coarse scale
        small.reserveCapacity(tags.count)
        // The depth model's alphas: each coarse part on the body frame (prep.py's planes_to_frame).
        var depthAlphas: [[UInt8]] = []
        func keepDepthAlpha(_ layer: [Float]) {
            guard keepsDepthInput else { return }
            depthAlphas.append(Self.frameAlpha(layer, width: W, height: H, box: box,
                                               frameWidth: bodySpec.width, frameHeight: bodySpec.height))
        }
        let bodyRegion = Region(x: box.offsetX, y: box.offsetY, width: box.width, height: box.height)
        for k in 0..<bodySpec.tags.count {
            let layer = Self.resizeLayer(bodyOut, part: k, gridWidth: bodySpec.width, gridHeight: bodySpec.height,
                                         region: bodyRegion, toWidth: W, toHeight: H)
            keepDepthAlpha(layer)
            small.append(Self.factorDown(layer, width: W, height: H, toWidth: smallWidth, toHeight: smallHeight))
        }

        // Head student -----------------------------------------------------
        stage = Date()
        let headSpec = description.head
        var headBox: [Int]?
        let headIndex = bodySpec.tags.firstIndex(of: PartModelDescription.headPartTag)!
        let threshold = headSpec.cropThreshold ?? 15 / 255
        var minX = Int.max, minY = Int.max, maxX = -1, maxY = -1, count = 0
        let plane = bodySpec.width * bodySpec.height
        let alphaBase = (headIndex * 4 + 3) * plane
        for y in 0..<box.height {
            for x in 0..<box.width {
                let value = bodyOut[alphaBase + (y + box.offsetY) * bodySpec.width + x + box.offsetX]
                if value > threshold {
                    count += 1
                    minX = min(minX, x); maxX = max(maxX, x); minY = min(minY, y); maxY = max(maxY, y)
                }
            }
        }
        var headSmall: [[Float]] = []
        if count >= 4 {
            let s = box.scale
            let x = Int(Double(minX) / s), y = Int(Double(minY) / s)
            let w = Int(Double(maxX + 1 - minX) / s), h = Int(Double(maxY + 1 - minY) / s)
            let (x1, y1, x2, y2) = Self.headCropRule(imageWidth: W, imageHeight: H, x: x, y: y, w: w, h: h)
            let cropWidth = x2 - x1, cropHeight = y2 - y1
            if cropWidth > 0, cropHeight > 0 {
                let side = max(cropWidth, cropHeight)
                let offX = (side - cropWidth) / 2, offY = (side - cropHeight) / 2
                var square = [UInt8](repeating: 0, count: side * side * 4)
                for row in 0..<cropHeight {
                    let src = ((y1 + row) * W + x1) * 4
                    let dst = ((offY + row) * side + offX) * 4
                    for i in 0..<(cropWidth * 4) { square[dst + i] = canvas[src + i] }
                }
                let resized = Self.straight(PartResampler.resample(Self.premultiplied(square, width: side, height: side),
                    channels: 4, inWidth: side, inHeight: side, outWidth: headSpec.width, outHeight: headSpec.height,
                    filter: .lanczos, eightBit: true), width: headSpec.width, height: headSpec.height)
                let input = Self.planar(resized, width: headSpec.width, height: headSpec.height)
                let headOut = try run(head, input: headSpec.input, output: headSpec.output, values: input,
                                      shape: [1, 4, headSpec.height, headSpec.width], parts: headSpec.tags.count)
                let full = Region(x: 0, y: 0, width: headSpec.width, height: headSpec.height)
                for k in 0..<headSpec.tags.count {
                    let up = Self.resizeLayer(headOut, part: k, gridWidth: headSpec.width, gridHeight: headSpec.height,
                                              region: full, toWidth: side, toHeight: side)
                    var layer = [Float](repeating: 0, count: 4 * W * H)
                    for c in 0..<4 {
                        for row in 0..<cropHeight {
                            let src = c * side * side + (offY + row) * side + offX
                            let dst = c * W * H + (y1 + row) * W + x1
                            for i in 0..<cropWidth { layer[dst + i] = up[src + i] }
                        }
                    }
                    keepDepthAlpha(layer)
                    headSmall.append(Self.factorDown(layer, width: W, height: H, toWidth: smallWidth, toHeight: smallHeight))
                }
                headBox = [x1, y1, x2, y2]
            }
        }
        for k in 0..<headSpec.tags.count {
            small.append(k < headSmall.count ? headSmall[k] : [Float](repeating: 0, count: 4 * smallWidth * smallHeight))
        }
        headSmall = []
        timings["head_ms"] = Date().timeIntervalSince(stage) * 1000
        try checkCancellation()

        // Refiner inputs: the other parts' largest alpha and the alpha sum ---
        stage = Date()
        modelSeconds = 0
        let tags = self.tags
        let bodyHead = headIndex   // the body pass's 'head' overlaps the head parts: left out of max/sum
        var top1 = [Float](repeating: 0, count: W * H)
        var top2 = [Float](repeating: 0, count: W * H)
        var sum = [Float](repeating: 0, count: W * H)
        for k in 0..<tags.count where k != bodyHead {
            let alpha = Self.factorUpAlpha(small[k], width: smallWidth, height: smallHeight, toWidth: W, toHeight: H)
            for i in 0..<(W * H) {
                let a = alpha[i]
                sum[i] += a
                if a > top1[i] { top2[i] = top1[i]; top1[i] = a } else if a > top2[i] { top2[i] = a }
            }
        }

        // Refine each part front to back, taking its visible colour from the
        // picture as it goes (igpu.py's `source_rgb`).
        let source = Self.planarFloat(canvas, width: W, height: H)
        var transmission = [Float](repeating: 1, count: W * H)
        var visible = [Float](repeating: 0, count: W * H)
        for i in 0..<(W * H) { visible[i] = min(max((source[3 * W * H + i] - 0.3) / 0.4, 0), 1) }
        var output = [[UInt8]](repeating: [], count: tags.count)
        var tiles = 0
        var transmissionAtFace: [Float]?
        let order = description.drawOrder.reversed().compactMap { tags.firstIndex(of: $0) }
        for k in order where k != bodyHead {
            try checkCancellation()
            if tags[k] == PartModelDescription.facePartTag { transmissionAtFace = transmission }
            let (fine, ran) = try refine(part: k, small: small[k], smallWidth: smallWidth, smallHeight: smallHeight,
                                         source: source, width: W, height: H, top1: top1, top2: top2, sum: sum,
                                         isBodyHead: false)
            tiles += ran
            output[k] = Self.mixVisible(fine, source: source, transmission: transmission, visible: visible, width: W, height: H)
            let alpha = W * H * 3
            for i in 0..<(W * H) { transmission[i] *= 1 - fine[alpha + i] }
        }
        // The body pass's head is the skin right behind the face.
        let (headFine, headTiles) = try refine(part: bodyHead, small: small[bodyHead], smallWidth: smallWidth,
                                               smallHeight: smallHeight, source: source, width: W, height: H,
                                               top1: top1, top2: top2, sum: sum, isBodyHead: true)
        tiles += headTiles
        output[bodyHead] = Self.mixVisible(headFine, source: source,
                                           transmission: transmissionAtFace ?? [Float](repeating: 0, count: W * H),
                                           visible: visible, width: W, height: H)
        // Parts missing from the draw order keep their predicted colour.
        for k in 0..<tags.count where output[k].isEmpty {
            let (fine, ran) = try refine(part: k, small: small[k], smallWidth: smallWidth, smallHeight: smallHeight,
                                         source: source, width: W, height: H, top1: top1, top2: top2, sum: sum,
                                         isBodyHead: false)
            tiles += ran
            output[k] = Self.mixVisible(fine, source: source, transmission: [Float](repeating: 0, count: W * H),
                                        visible: visible, width: W, height: H)
        }
        timings["refiner_ms"] = Date().timeIntervalSince(stage) * 1000
        timings["refiner_tiles"] = Double(tiles)
        timings["refiner_model_ms"] = modelSeconds * 1000
        timings["total_ms"] = Date().timeIntervalSince(started) * 1000
        var parts = PartLayers(tags: tags, width: W, height: H, layers: output, canvas: canvas, mapping: mapping,
                               headBox: headBox, timings: timings)
        if keepsDepthInput {
            let plane = bodySpec.width * bodySpec.height
            while depthAlphas.count < tags.count { depthAlphas.append([UInt8](repeating: 0, count: plane)) }
            parts.depthInput = PartDepthInput(
                frame: PartDepthFrame(width: bodySpec.width, height: bodySpec.height, offsetX: box.offsetX,
                                      offsetY: box.offsetY, fittedWidth: box.width, fittedHeight: box.height,
                                      canvasWidth: W, canvasHeight: H),
                picture: box.frame, alphas: depthAlphas)
        }
        return parts
    }

    // MARK: - Networks

    private func run(_ model: any InferenceModel, input: String, output: String, values: [Float], shape: [Int],
                     parts: Int) throws -> [Float] {
        let result = try model.run([input: InferenceTensor(shape: shape, values: values)], outputs: [output])
        guard let tensor = result[output] else { throw InferenceError.missingOutput(output) }
        let expected = parts * 4 * shape[2] * shape[3]
        guard tensor.values.count == expected else { throw PartDecompositionError.unexpectedOutput("\(output) size") }
        return tensor.values
    }

    /// One part through the tiled refiner (Neon's `run_tiled_layer`: edge
    /// padding to one tile, feathered overlaps, empty tiles skipped).
    private func refine(part k: Int, small: [Float], smallWidth: Int, smallHeight: Int, source: [Float],
                        width W: Int, height H: Int, top1: [Float], top2: [Float], sum: [Float],
                        isBodyHead: Bool) throws -> (fine: [Float], tiles: Int) {
        let spec = description.refiner
        let coarse = Self.factorUp(small, width: smallWidth, height: smallHeight, toWidth: W, toHeight: H)
        let plane = W * H
        var other = [Float](repeating: 0, count: plane)
        var maxAlpha: Float = 0
        coarse.withUnsafeBufferPointer { coarseP in
            top1.withUnsafeBufferPointer { top1P in
                top2.withUnsafeBufferPointer { top2P in
                    other.withUnsafeMutableBufferPointer { otherP in
                        let c = coarseP.baseAddress!, t1 = top1P.baseAddress!, t2 = top2P.baseAddress!
                        let o = otherP.baseAddress!, alpha = c + 3 * plane
                        for i in 0..<plane {
                            let a = alpha[i]
                            if a > maxAlpha { maxAlpha = a }
                            if isBodyHead {
                                o[i] = t1[i]
                            } else {
                                // numpy.isclose(top1, a): |top1 - a| <= 1e-8 + 1e-5 * |a|
                                o[i] = abs(t1[i] - a) <= 1e-8 + 1e-5 * abs(a) ? t2[i] : t1[i]
                            }
                        }
                    }
                }
            }
        }
        guard maxAlpha >= spec.cull else { return (coarse, 0) }

        let tile = spec.tile, overlap = spec.overlap
        let paddedHeight = H + max(0, tile - H), paddedWidth = W + max(0, tile - W)
        let factor = spec.factor
        let phaseY = (0..<paddedHeight).map { y -> Float in
            let v = (Float(y) + 0.5) / factor
            return (v - v.rounded(.down)) * 2 - 1
        }
        let phaseX = (0..<paddedWidth).map { x -> Float in
            let v = (Float(x) + 0.5) / factor
            return (v - v.rounded(.down)) * 2 - 1
        }
        let tilePlane = tile * tile
        var weights = [Float](repeating: 0, count: paddedWidth * paddedHeight)
        // Pack every tile that has something in it, then run them as one batch.
        let prepared: (jobs: [RefinerJob], batch: [[String: InferenceTensor]])
        prepared = source.withUnsafeBufferPointer { srcP in
            coarse.withUnsafeBufferPointer { coarseP in
                other.withUnsafeBufferPointer { otherP in
                    sum.withUnsafeBufferPointer { sumP in
                        phaseX.withUnsafeBufferPointer { pxP in
                            phaseY.withUnsafeBufferPointer { pyP in
                                weights.withUnsafeMutableBufferPointer { weightsP in
                                    Self.prepareRefinerTiles(
                                        source: srcP.baseAddress!, coarse: coarseP.baseAddress!,
                                        other: otherP.baseAddress!, sum: sumP.baseAddress!,
                                        phaseX: pxP.baseAddress!, phaseY: pyP.baseAddress!,
                                        width: W, height: H, paddedWidth: paddedWidth, paddedHeight: paddedHeight,
                                        tile: tile, overlap: overlap, cull: spec.cull,
                                        weights: weightsP.baseAddress!, inputName: spec.input)
                                }
                            }
                        }
                    }
                }
            }
        }
        let jobs = prepared.jobs
        var batch = prepared.batch
        let modelStarted = Date()
        var results: [[String: InferenceTensor]] = []
        let chunk = max(1, refinerBatch)
        for start in stride(from: 0, to: batch.count, by: chunk) {
            results += try refiner.runBatch(Array(batch[start..<min(start + chunk, batch.count)]), outputs: [spec.output])
        }
        modelSeconds += Date().timeIntervalSince(modelStarted)
        batch = []
        let paddedPlane = paddedWidth * paddedHeight
        var accumulated = [Float](repeating: 0, count: 4 * paddedPlane)
        for (job, result) in zip(jobs, results) {
            guard let out = result[spec.output]?.values, out.count == 4 * tilePlane else {
                throw PartDecompositionError.unexpectedOutput("refined tile")
            }
            out.withUnsafeBufferPointer { outP in
                job.feather.withUnsafeBufferPointer { featherP in
                    accumulated.withUnsafeMutableBufferPointer { accP in
                        let outB = outP.baseAddress!, f = featherP.baseAddress!, acc = accP.baseAddress!
                        for c in 0..<4 {
                            let outC = outB + c * tilePlane
                            let accC = acc + c * paddedPlane
                            for ty in 0..<tile {
                                let outRow = outC + ty * tile
                                let fRow = f + ty * tile
                                let accRow = accC + (job.y0 + ty) * paddedWidth + job.x0
                                for tx in 0..<tile { accRow[tx] += outRow[tx] * fRow[tx] }
                            }
                        }
                    }
                }
            }
        }
        let ran = jobs.count
        var fine = [Float](repeating: 0, count: 4 * plane)
        accumulated.withUnsafeBufferPointer { accP in
            weights.withUnsafeBufferPointer { weightsP in
                fine.withUnsafeMutableBufferPointer { fineP in
                    let acc = accP.baseAddress!, w = weightsP.baseAddress!, dst = fineP.baseAddress!
                    for y in 0..<H {
                        let pRow = y * paddedWidth, dRow = y * W
                        for x in 0..<W {
                            let p = pRow + x
                            let weight = w[p]
                            let denom = weight > 1e-6 ? weight : 1e-6
                            let d = dRow + x
                            for c in 0..<4 { dst[c * plane + d] = acc[c * paddedPlane + p] / denom }
                        }
                    }
                }
            }
        }
        return (fine, ran)
    }

    struct RefinerJob {
        var x0: Int
        var y0: Int
        var feather: [Float]
    }

    private static func prepareRefinerTiles(
        source: UnsafePointer<Float>, coarse: UnsafePointer<Float>, other: UnsafePointer<Float>, sum: UnsafePointer<Float>,
        phaseX: UnsafePointer<Float>, phaseY: UnsafePointer<Float>,
        width W: Int, height H: Int, paddedWidth: Int, paddedHeight: Int,
        tile: Int, overlap: Int, cull: Float,
        weights: UnsafeMutablePointer<Float>, inputName: String
    ) -> (jobs: [RefinerJob], batch: [[String: InferenceTensor]]) {
        let plane = W * H, tilePlane = tile * tile
        let ys = tilePositions(paddedHeight, tile: tile, overlap: overlap)
        let xs = tilePositions(paddedWidth, tile: tile, overlap: overlap)
        var jobs: [RefinerJob] = []
        var batch: [[String: InferenceTensor]] = []
        for (yi, y0) in ys.enumerated() {
            for (xi, x0) in xs.enumerated() {
                let feather = feather(tile: tile, overlap: overlap, top: yi == 0, bottom: yi == ys.count - 1,
                                      left: xi == 0, right: xi == xs.count - 1)
                var tileMax: Float = 0
                feather.withUnsafeBufferPointer { featherP in
                    let f = featherP.baseAddress!
                    let alpha = coarse + 3 * plane
                    for ty in 0..<tile {
                        let py = y0 + ty
                        let weightRow = weights + py * paddedWidth + x0
                        let fRow = f + ty * tile
                        let alphaRow = alpha + min(py, H - 1) * W
                        for tx in 0..<tile {
                            weightRow[tx] += fRow[tx]
                            let v = alphaRow[min(x0 + tx, W - 1)]
                            if v > tileMax { tileMax = v }
                        }
                    }
                }
                if tileMax < cull { continue }
                var buffer = [Float](repeating: 0, count: 12 * tilePlane)
                buffer.withUnsafeMutableBufferPointer { bufferP in
                    let b = bufferP.baseAddress!
                    let copyW = max(0, min(tile, W - x0))
                    for c in 0..<4 {
                        let sPlane = source + c * plane + x0
                        let cPlane = coarse + c * plane + x0
                        let sOut = b + c * tilePlane
                        let cOut = b + (4 + c) * tilePlane
                        for ty in 0..<tile {
                            let sy = min(y0 + ty, H - 1)
                            let sRow = sPlane + sy * W, cRow = cPlane + sy * W
                            let sDst = sOut + ty * tile, cDst = cOut + ty * tile
                            if copyW > 0 {
                                sDst.update(from: sRow, count: copyW)
                                cDst.update(from: cRow, count: copyW)
                                if copyW < tile {
                                    let sLast = sRow[copyW - 1], cLast = cRow[copyW - 1]
                                    for tx in copyW..<tile { sDst[tx] = sLast; cDst[tx] = cLast }
                                }
                            } else {
                                let sZero = sRow[0], cZero = cRow[0]
                                for tx in 0..<tile { sDst[tx] = sZero; cDst[tx] = cZero }
                            }
                        }
                    }
                    let oOut = b + 8 * tilePlane, sumOut = b + 9 * tilePlane
                    for ty in 0..<tile {
                        let sy = min(y0 + ty, H - 1)
                        let oRow = other + sy * W + x0, sumRow = sum + sy * W + x0
                        let oDst = oOut + ty * tile, sumDst = sumOut + ty * tile
                        if copyW > 0 {
                            oDst.update(from: oRow, count: copyW)
                            sumDst.update(from: sumRow, count: copyW)
                            if copyW < tile {
                                let oLast = oRow[copyW - 1], sLast = sumRow[copyW - 1]
                                for tx in copyW..<tile { oDst[tx] = oLast; sumDst[tx] = sLast }
                            }
                        } else {
                            let oZero = oRow[0], sZero = sumRow[0]
                            for tx in 0..<tile { oDst[tx] = oZero; sumDst[tx] = sZero }
                        }
                    }
                    let pyOut = b + 10 * tilePlane, pxOut = b + 11 * tilePlane
                    for ty in 0..<tile {
                        let v = phaseY[y0 + ty]
                        let row = pyOut + ty * tile
                        for tx in 0..<tile { row[tx] = v }
                    }
                    for tx in 0..<tile {
                        let v = phaseX[x0 + tx]
                        for ty in 0..<tile { pxOut[ty * tile + tx] = v }
                    }
                }
                jobs.append(RefinerJob(x0: x0, y0: y0, feather: feather))
                batch.append([inputName: InferenceTensor(shape: [1, 12, tile, tile], values: buffer)])
            }
        }
        return (jobs, batch)
    }

    /// Refiner tiles per batch call. Batching keeps the GPU busy (2.5 s
    /// instead of 3.4 s for 56 tiles on a busy M5) but Core ML holds about
    /// 0.5 GB more while it runs; 1 trades that time for memory.
    public var refinerBatch = 8

    static func tilePositions(_ length: Int, tile: Int, overlap: Int) -> [Int] {
        guard length > tile else { return [0] }
        var positions = Array(stride(from: 0, to: length - tile, by: tile - overlap))
        if positions.last != length - tile { positions.append(length - tile) }
        return positions
    }

    static func feather(tile: Int, overlap: Int, top: Bool, bottom: Bool, left: Bool, right: Bool) -> [Float] {
        let ramp = (0..<overlap).map { Float($0 + 1) / Float(overlap + 1) }
        var wy = [Float](repeating: 1, count: tile), wx = [Float](repeating: 1, count: tile)
        for i in 0..<overlap {
            if !top { wy[i] = ramp[i] }
            if !bottom { wy[tile - overlap + i] = ramp[overlap - 1 - i] }
            if !left { wx[i] = ramp[i] }
            if !right { wx[tile - overlap + i] = ramp[overlap - 1 - i] }
        }
        var out = [Float](repeating: 0, count: tile * tile)
        for y in 0..<tile { for x in 0..<tile { out[y * tile + x] = wy[y] * wx[x] } }
        return out
    }

    /// colour = w · picture + (1 − w) · prediction, where w is how much of the
    /// part shows through the parts in front of it (times the picture's alpha).
    static func mixVisible(_ fine: [Float], source: [Float], transmission: [Float], visible: [Float],
                           width W: Int, height H: Int) -> [UInt8] {
        let plane = W * H
        var out = [UInt8](repeating: 0, count: plane * 4)
        fine.withUnsafeBufferPointer { fineP in
            source.withUnsafeBufferPointer { sourceP in
                transmission.withUnsafeBufferPointer { transmissionP in
                    visible.withUnsafeBufferPointer { visibleP in
                        out.withUnsafeMutableBufferPointer { outP in
                            let fine = fineP.baseAddress!, source = sourceP.baseAddress!
                            let transmission = transmissionP.baseAddress!, visible = visibleP.baseAddress!
                            let out = outP.baseAddress!
                            let f1 = fine + plane, f2 = fine + 2 * plane, f3 = fine + 3 * plane
                            let s1 = source + plane, s2 = source + 2 * plane
                            for i in 0..<plane {
                                let w = transmission[i] * visible[i]
                                let iw = 1 - w
                                let o = i * 4
                                out[o] = UInt8(min(max((w * source[i] + iw * fine[i]) * 255 + 0.5, 0), 255))
                                out[o + 1] = UInt8(min(max((w * s1[i] + iw * f1[i]) * 255 + 0.5, 0), 255))
                                out[o + 2] = UInt8(min(max((w * s2[i] + iw * f2[i]) * 255 + 0.5, 0), 255))
                                out[o + 3] = UInt8(min(max(f3[i] * 255 + 0.5, 0), 255))
                            }
                        }
                    }
                }
            }
        }
        return out
    }

    // MARK: - Canvas and layer scaling (igpu.py)

    struct Region { var x: Int; var y: Int; var width: Int; var height: Int }

    static func floorDiv(_ a: Int, _ b: Int) -> Int {
        let q = a / b
        return (a % b != 0 && (a < 0) != (b < 0)) ? q - 1 : q
    }

    /// `st_rect_canvas`: premultiplied planes (0...255) on the canvas, and the mapping.
    static func canvas(rgba: [UInt8], width: Int, height: Int, longSide: Int,
                       multiple: Int) throws -> ([Float], PartCanvasMapping) {
        var minX = width, minY = height, maxX = -1, maxY = -1
        for y in 0..<height {
            for x in 0..<width where rgba[(y * width + x) * 4 + 3] > 0 {
                minX = min(minX, x); maxX = max(maxX, x); minY = min(minY, y); maxY = max(maxY, y)
            }
        }
        guard maxX >= 0 else { throw PartDecompositionError.emptyImage }
        let m = Int(0.02 * Double(max(height, width)))
        let x0 = max(minX - m, 0), y0 = max(minY - m, 0)
        let x1 = min(maxX + 1 + m, width), y1 = min(maxY + 1 + m, height)
        let cropHeight = y1 - y0, cropWidth = x1 - x0
        let scale = Double(max(cropHeight, cropWidth)) / Double(longSide)
        let H = max(multiple, Int(ceil(Double(cropHeight) / scale / Double(multiple))) * multiple)
        let W = max(multiple, Int(ceil(Double(cropWidth) / scale / Double(multiple))) * multiple)
        let paddedHeight = max(1, Int((Double(H) * scale).rounded(.toNearestOrEven)))
        let paddedWidth = max(1, Int((Double(W) * scale).rounded(.toNearestOrEven)))
        let padX = floorDiv(paddedWidth - cropWidth, 2), padY = floorDiv(paddedHeight - cropHeight, 2)
        var padded = [UInt8](repeating: 0, count: paddedWidth * paddedHeight * 4)
        for row in 0..<cropHeight {
            let py = row + padY
            guard py >= 0, py < paddedHeight else { continue }
            for col in 0..<cropWidth {
                let px = col + padX
                guard px >= 0, px < paddedWidth else { continue }
                let s = ((y0 + row) * width + x0 + col) * 4, d = (py * paddedWidth + px) * 4
                padded[d] = rgba[s]; padded[d + 1] = rgba[s + 1]; padded[d + 2] = rgba[s + 2]; padded[d + 3] = rgba[s + 3]
            }
        }
        let planes = PartResampler.resample(premultiplied(padded, width: paddedWidth, height: paddedHeight),
                                            channels: 4, inWidth: paddedWidth, inHeight: paddedHeight,
                                            outWidth: W, outHeight: H, filter: scale > 1 ? .lanczos : .bilinear,
                                            eightBit: true)
        let mapping = PartCanvasMapping(sourceWidth: width, sourceHeight: height, cropX: x0, cropY: y0,
                                        padX: padX, padY: padY, paddedWidth: paddedWidth, paddedHeight: paddedHeight,
                                        canvasWidth: W, canvasHeight: H)
        return (planes, mapping)
    }

    struct Letterbox { var frame: [Float]; var scale: Double; var offsetX: Int; var offsetY: Int; var width: Int; var height: Int }

    /// `letterbox`: the canvas fitted and centred in the student's input, straight RGBA 0...1 planes.
    static func letterbox(canvas: [UInt8], width W: Int, height H: Int, toHeight: Int, toWidth: Int) -> Letterbox {
        let s = min(Double(toHeight) / Double(H), Double(toWidth) / Double(W))
        let nw = max(1, Int((Double(W) * s).rounded(.toNearestOrEven)))
        let nh = max(1, Int((Double(H) * s).rounded(.toNearestOrEven)))
        let ox = (toWidth - nw) / 2, oy = (toHeight - nh) / 2
        let resized = straight(PartResampler.resample(premultiplied(canvas, width: W, height: H), channels: 4,
                                                      inWidth: W, inHeight: H, outWidth: nw, outHeight: nh,
                                                      filter: .lanczos, eightBit: true), width: nw, height: nh)
        var frame = [Float](repeating: 0, count: 4 * toWidth * toHeight)
        for y in 0..<nh {
            for x in 0..<nw {
                for c in 0..<4 {
                    frame[c * toWidth * toHeight + (y + oy) * toWidth + x + ox] = Float(resized[(y * nw + x) * 4 + c]) / 255
                }
            }
        }
        return Letterbox(frame: frame, scale: s, offsetX: ox, offsetY: oy, width: nw, height: nh)
    }

    /// One part's alpha on the letterbox frame: an area average (Pillow's BOX)
    /// into the fitted rectangle, rounded to 8 bits, zero in the padding.
    static func frameAlpha(_ layer: [Float], width W: Int, height H: Int, box: Letterbox,
                           frameWidth: Int, frameHeight: Int) -> [UInt8] {
        let alpha = Array(layer[(3 * W * H)..<(4 * W * H)])
        let fitted = PartResampler.resample(alpha, channels: 1, inWidth: W, inHeight: H,
                                            outWidth: box.width, outHeight: box.height, filter: .box)
        var out = [UInt8](repeating: 0, count: frameWidth * frameHeight)
        for y in 0..<box.height {
            for x in 0..<box.width {
                let value = (min(max(fitted[y * box.width + x], 0), 1) * 255).rounded(.toNearestOrEven)
                out[(y + box.offsetY) * frameWidth + x + box.offsetX] = UInt8(value)
            }
        }
        return out
    }

    /// `crop_head_rule` (See-through's head box, widened by a fifth).
    static func headCropRule(imageWidth iw: Int, imageHeight ih: Int, x: Int, y: Int, w: Int,
                             h: Int) -> (Int, Int, Int, Int) {
        var x1 = x, y1 = y, x2 = x + w, y2 = y + h
        if w < iw / 2 {
            let px = min(iw - x - w, x, w / 5)
            x1 -= px
            x2 += px
        }
        if h < ih / 2 {
            let py = min(ih - y - h, y, h / 5)
            y1 -= py
            y2 += py
        }
        // A rounded fitted frame can map its last row or column just past the
        // canvas even when the head spans at least half the frame. Clamp both
        // branches so the crop always stays inside the canvas.
        x1 = min(max(x1, 0), iw)
        x2 = min(max(x2, 0), iw)
        y1 = min(max(y1, 0), ih)
        y2 = min(max(y2, 0), ih)
        return (x1, y1, x2, y2)
    }

    /// `resize_layers` for one part: straight RGBA cut from a student output
    /// grid, scaled through premultiplied bilinear, back to straight 0...1.
    static func resizeLayer(_ grid: [Float], part k: Int, gridWidth: Int, gridHeight: Int, region: Region,
                            toWidth: Int, toHeight: Int) -> [Float] {
        let plane = gridWidth * gridHeight
        let cut = region.width * region.height
        var premultiplied = [Float](repeating: 0, count: 4 * cut)
        for y in 0..<region.height {
            for x in 0..<region.width {
                let g = (y + region.y) * gridWidth + x + region.x, i = y * region.width + x
                let a = grid[(k * 4 + 3) * plane + g]
                for c in 0..<3 { premultiplied[c * cut + i] = grid[(k * 4 + c) * plane + g] * a }
                premultiplied[3 * cut + i] = a
            }
        }
        let up = PartResampler.resample(premultiplied, channels: 4, inWidth: region.width, inHeight: region.height,
                                        outWidth: toWidth, outHeight: toHeight, filter: .bilinear)
        return unpremultiplied(up, count: toWidth * toHeight, clipColor: true)
    }

    private static func unpremultiplied(_ planes: [Float], count: Int, clipColor: Bool) -> [Float] {
        var out = planes
        for i in 0..<count {
            let a = min(max(planes[3 * count + i], 0), 1)
            out[3 * count + i] = a
            for c in 0..<3 {
                var v = planes[c * count + i]
                if a > 1e-3 { v /= max(a, 1e-3) }
                out[c * count + i] = clipColor ? min(max(v, 0), 1) : v
            }
        }
        return out
    }

    /// First half of `to_factor`: premultiplied area average to the coarse scale.
    static func factorDown(_ layer: [Float], width W: Int, height H: Int, toWidth: Int, toHeight: Int) -> [Float] {
        let plane = W * H
        var premultiplied = layer
        for i in 0..<plane {
            let a = layer[3 * plane + i]
            for c in 0..<3 { premultiplied[c * plane + i] = layer[c * plane + i] * a }
        }
        let small = PartResampler.resample(premultiplied, channels: 4, inWidth: W, inHeight: H,
                                           outWidth: toWidth, outHeight: toHeight, filter: .box)
        return unpremultiplied(small, count: toWidth * toHeight, clipColor: false)
    }

    /// Second half of `to_factor`: straight bilinear back to the canvas, clipped to 0...1.
    static func factorUp(_ small: [Float], width: Int, height: Int, toWidth: Int, toHeight: Int) -> [Float] {
        PartResampler.resample(small, channels: 4, inWidth: width, inHeight: height, outWidth: toWidth,
                               outHeight: toHeight, filter: .bilinear).map { min(max($0, 0), 1) }
    }

    static func factorUpAlpha(_ small: [Float], width: Int, height: Int, toWidth: Int, toHeight: Int) -> [Float] {
        let alpha = Array(small[(3 * width * height)...])
        return PartResampler.resample(alpha, channels: 1, inWidth: width, inHeight: height, outWidth: toWidth,
                                      outHeight: toHeight, filter: .bilinear).map { min(max($0, 0), 1) }
    }

    // MARK: - Pixel formats

    /// Straight interleaved RGBA → premultiplied planes in 0...255 (Pillow's RGBA → RGBa).
    static func premultiplied(_ rgba: [UInt8], width: Int, height: Int) -> [Float] {
        let plane = width * height
        var out = [Float](repeating: 0, count: 4 * plane)
        for i in 0..<plane {
            let a = Int(rgba[i * 4 + 3])
            for c in 0..<3 {
                let t = Int(rgba[i * 4 + c]) * a + 128
                out[c * plane + i] = Float((t + (t >> 8)) >> 8)
            }
            out[3 * plane + i] = Float(a)
        }
        return out
    }

    /// Premultiplied planes in 0...255 → straight interleaved RGBA (Pillow's RGBa → RGBA).
    static func straight(_ planes: [Float], width: Int, height: Int) -> [UInt8] {
        let plane = width * height
        var out = [UInt8](repeating: 0, count: 4 * plane)
        for i in 0..<plane {
            let a = Int(min(max(planes[3 * plane + i], 0), 255))
            for c in 0..<3 {
                let v = Int(min(max(planes[c * plane + i], 0), 255))
                out[i * 4 + c] = UInt8(a == 0 || a == 255 ? v : min(255, 255 * v / a))
            }
            out[i * 4 + 3] = UInt8(a)
        }
        return out
    }

    static func planar(_ rgba: [UInt8], width: Int, height: Int) -> [Float] {
        planarFloat(rgba, width: width, height: height)
    }

    /// Interleaved RGBA bytes → planes in 0...1.
    static func planarFloat(_ rgba: [UInt8], width: Int, height: Int) -> [Float] {
        let plane = width * height
        var out = [Float](repeating: 0, count: 4 * plane)
        for i in 0..<plane { for c in 0..<4 { out[c * plane + i] = Float(rgba[i * 4 + c]) / 255 } }
        return out
    }
}
