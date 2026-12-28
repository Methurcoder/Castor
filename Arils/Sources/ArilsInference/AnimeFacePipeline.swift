import ArilsCore
import Foundation
#if CASTOR_RUST_CORE
import CCastorCore
#endif

/// The highest-scoring face with its 28 landmarks.
public struct AnimeFace: Sendable {
    /// Detector box scaled by 1.1 about its centre, as the package hands
    /// it to the landmark model and returns it.
    public var box: AnimeFaceMath.Box
    public var score: Float
    /// 28 landmarks as (x, y, score) in source pixels.
    public var keypoints: [(x: Float, y: Float, score: Float)]
}

/// anime_face_detector 0.1.0's Faster R-CNN detector and HRNetV2 landmark
/// model, run on any `InferenceModel` runtime. The three networks are the
/// exports in Tools/AnimeFaceModels (Core ML and ONNX share their contract);
/// everything between them is `AnimeFaceMath`, so both runtimes produce the
/// same boxes and landmarks up to the networks' numeric precision.
public final class AnimeFacePipeline: @unchecked Sendable {
    public static let modelNames = ["AnimeFaceFeatures", "AnimeFaceBoxHead", "AnimeFaceLandmarks"]

    private let features: any InferenceModel
    private let boxHead: any InferenceModel
    private let landmarkModel: any InferenceModel
    /// One face estimate already saturates the machine; run them one at a time.
    private let lock = NSLock()
    /// Rust for `faceDetect` only when the module is enabled; otherwise Swift.
    public let backend: CoreBackend

    public init(features: any InferenceModel, boxHead: any InferenceModel, landmarks: any InferenceModel,
                backend: CoreBackend = .automatic) {
        self.features = features
        self.boxHead = boxHead
        self.landmarkModel = landmarks
        self.backend = backend
    }

    /// The highest-scoring face with its landmarks, or nil. `rgb` is 8-bit
    /// RGB, row-major, with transparency already composited over white.
    public func detect(rgb: [UInt8], width: Int, height: Int) throws -> AnimeFace? {
        lock.lock()
        defer { lock.unlock() }
        #if CASTOR_RUST_CORE
        if backend.runsRust(.faceDetect) {
            do {
                let face = try Self.rustDetect(features: features, boxHead: boxHead,
                                               landmarks: landmarkModel, rgb: rgb,
                                               width: width, height: height)
                RustCoreActivity.recordRust(.faceDetect)
                return face
            } catch RustInferFailure.failed {
                RustCoreActivity.recordFallback(.faceDetect)
            }
            // Rust failed part-way: restart the whole public entry in Swift.
        }
        #endif
        guard let detection = try detectFaces(rgb: rgb, width: width, height: height).first else { return nil }

        // LandmarkDetector._update_pred_box: scale by 1.1, with mmdet's +1 size.
        let w = detection.box.x2 - detection.box.x1 + 1
        let h = detection.box.y2 - detection.box.y1 + 1
        let cx = (detection.box.x1 + detection.box.x2) / 2
        let cy = (detection.box.y1 + detection.box.y2) / 2
        let x1 = cx - w * 1.1 / 2, y1 = cy - h * 1.1 / 2
        let box = AnimeFaceMath.Box(x1: x1, y1: y1, x2: x1 + w * 1.1, y2: y1 + h * 1.1)

        let keypoints = try landmarks(rgb: rgb, width: width, height: height, box: box)
        return AnimeFace(box: box, score: detection.score, keypoints: keypoints)
    }

    /// FasterRCNNFaceDetector.detect: boxes in source pixels, best first.
    func detectFaces(rgb: [UInt8], width: Int, height: Int) throws -> [(box: AnimeFaceMath.Box, score: Float)] {
        // Keep-ratio resize into (1333, 800), normalize, pad to stride 32.
        let factor = min(1333 / Float(max(width, height)), 800 / Float(min(width, height)))
        let newWidth = Int(Float(width) * factor + 0.5)
        let newHeight = Int(Float(height) * factor + 0.5)
        let scaleX = Float(newWidth) / Float(width)
        let scaleY = Float(newHeight) / Float(height)
        let resized = AnimeFaceMath.resize(rgb: rgb, width: width, height: height, toWidth: newWidth, toHeight: newHeight)
        let padWidth = (newWidth + 31) / 32 * 32
        let padHeight = (newHeight + 31) / 32 * 32

        var input = InferenceTensor(zeros: [1, 3, padHeight, padWidth])
        let mean: [Float] = [123.675, 116.28, 103.53]
        let std: [Float] = [58.395, 57.12, 57.375]
        input.values.withUnsafeMutableBufferPointer { buffer in
            for c in 0..<3 {
                for y in 0..<newHeight {
                    for x in 0..<newWidth {
                        buffer[(c * padHeight + y) * padWidth + x] = (Float(resized[(y * newWidth + x) * 3 + c]) - mean[c]) / std[c]
                    }
                }
            }
        }
        let featureNames = (2...5).map { "p\($0)" } + (0..<5).map { "rpn_score\($0)" } + (0..<5).map { "rpn_delta\($0)" }
        let output = try features.run(["image": input], outputs: featureNames)

        // RPN proposals (RPNHead._get_bboxes_single and _bbox_post_process).
        var proposalBoxes: [AnimeFaceMath.Box] = []
        var proposalScores: [Float] = []
        var proposalLevels: [Int] = []
        let strides = [4, 8, 16, 32, 64]
        for level in 0..<5 {
            let scores = try features.output("rpn_score\(level)", of: output)
            let deltas = try features.output("rpn_delta\(level)", of: output)
            let (_, scoreHeight, scoreWidth) = scores.chw
            let base = AnimeFaceMath.baseAnchors(stride: strides[level])
            var candidates: [(score: Float, iy: Int, ix: Int, a: Int)] = []
            candidates.reserveCapacity(scoreHeight * scoreWidth * 3)
            for iy in 0..<scoreHeight {
                for ix in 0..<scoreWidth {
                    for a in 0..<3 {
                        candidates.append((1 / (1 + exp(-scores[a, iy, ix])), iy, ix, a))
                    }
                }
            }
            candidates.sort { $0.score > $1.score }
            for candidate in candidates.prefix(1000) {
                let shiftX = Float(candidate.ix * strides[level])
                let shiftY = Float(candidate.iy * strides[level])
                let anchor = base[candidate.a]
                let shifted = AnimeFaceMath.Box(x1: anchor.x1 + shiftX, y1: anchor.y1 + shiftY,
                                                x2: anchor.x2 + shiftX, y2: anchor.y2 + shiftY)
                let d = candidate.a * 4
                let box = AnimeFaceMath.decode(
                    anchor: shifted,
                    deltas: (deltas[d, candidate.iy, candidate.ix], deltas[d + 1, candidate.iy, candidate.ix],
                             deltas[d + 2, candidate.iy, candidate.ix], deltas[d + 3, candidate.iy, candidate.ix]),
                    stds: (1, 1, 1, 1), maxWidth: Float(newWidth), maxHeight: Float(newHeight)
                )
                guard box.width > 0, box.height > 0 else { continue }
                proposalBoxes.append(box)
                proposalScores.append(candidate.score)
                proposalLevels.append(level)
            }
        }
        // batched_nms over levels: NMS never crosses levels.
        var kept: [Int] = []
        for level in 0..<5 {
            let indices = proposalLevels.indices.filter { proposalLevels[$0] == level }
            let keep = AnimeFaceMath.nms(boxes: indices.map { proposalBoxes[$0] },
                                         scores: indices.map { proposalScores[$0] }, threshold: 0.7)
            kept.append(contentsOf: keep.map { indices[$0] })
        }
        kept.sort { proposalScores[$0] > proposalScores[$1] }
        let rois = kept.prefix(1000).map { proposalBoxes[$0] }
        guard !rois.isEmpty else { return [] }

        // RoIAlign over P2..P5, then the box head.
        let levels = try (2...5).map { try features.output("p\($0)", of: output) }
        var roiFeatures = InferenceTensor(zeros: [rois.count, 256, 7, 7])
        roiFeatures.values.withUnsafeMutableBufferPointer { buffer in
            for (r, roi) in rois.enumerated() {
                let level = AnimeFaceMath.roiLevel(roi)
                let plane = levels[level]
                let (_, planeHeight, planeWidth) = plane.chw
                let bins = AnimeFaceMath.roiAlignTaps(
                    box: roi, spatialScale: 1 / Float(strides[level]),
                    height: planeHeight, width: planeWidth
                )
                plane.values.withUnsafeBufferPointer { values in
                    let channelSize = planeHeight * planeWidth
                    for c in 0..<256 {
                        let channel = c * channelSize
                        for (bin, taps) in bins.enumerated() {
                            var sum: Float = 0
                            for tap in taps { sum += values[channel + tap.offset] * tap.weight }
                            buffer[((r * 256 + c) * 7 + bin / 7) * 7 + bin % 7] = sum
                        }
                    }
                }
            }
        }
        let head = try boxHead.run(["roi_features": roiFeatures], outputs: ["class_logits", "box_deltas"])
        let logits = try boxHead.output("class_logits", of: head)
        let boxDeltas = try boxHead.output("box_deltas", of: head)

        // BBoxHead.get_bboxes with rescale, then multiclass_nms.
        var boxes: [AnimeFaceMath.Box] = []
        var scores: [Float] = []
        for (r, roi) in rois.enumerated() {
            let face = logits[row: r, column: 0], background = logits[row: r, column: 1]
            let top = max(face, background)
            let score = exp(face - top) / (exp(face - top) + exp(background - top))
            guard score > 0.05 else { continue }
            let decoded = AnimeFaceMath.decode(
                anchor: roi,
                deltas: (boxDeltas[row: r, column: 0], boxDeltas[row: r, column: 1],
                         boxDeltas[row: r, column: 2], boxDeltas[row: r, column: 3]),
                stds: (0.1, 0.1, 0.2, 0.2), maxWidth: Float(newWidth), maxHeight: Float(newHeight)
            )
            boxes.append(AnimeFaceMath.Box(x1: decoded.x1 / scaleX, y1: decoded.y1 / scaleY,
                                           x2: decoded.x2 / scaleX, y2: decoded.y2 / scaleY))
            scores.append(score)
        }
        return AnimeFaceMath.nms(boxes: boxes, scores: scores, threshold: 0.5)
            .prefix(100)
            .map { (boxes[$0], scores[$0]) }
    }

    /// LandmarkModel.detect for one box: square crop with 1.25 padding,
    /// flip-tested heatmaps (inside the model), DARK decoding.
    func landmarks(rgb: [UInt8], width: Int, height: Int, box: AnimeFaceMath.Box) throws -> [(x: Float, y: Float, score: Float)] {
        let w = box.x2 - box.x1, h = box.y2 - box.y1
        let side = max(w, h) * 1.25
        let cx = box.x1 + w * 0.5, cy = box.y1 + h * 0.5
        let crop = AnimeFaceMath.crop(rgb: rgb, width: width, height: height, centreX: cx, centreY: cy, side: side)

        var input = InferenceTensor(zeros: [1, 3, 256, 256])
        let mean: [Float] = [0.485, 0.456, 0.406]
        let std: [Float] = [0.229, 0.224, 0.225]
        input.values.withUnsafeMutableBufferPointer { buffer in
            for c in 0..<3 {
                for y in 0..<256 {
                    for x in 0..<256 {
                        buffer[(c * 256 + y) * 256 + x] = (Float(crop[(y * 256 + x) * 3 + c]) / 255 - mean[c]) / std[c]
                    }
                }
            }
        }
        let output = try landmarkModel.run(["crop": input], outputs: ["heatmaps"])
        let heatmaps = try landmarkModel.output("heatmaps", of: output)
        let size = heatmaps.chw.width
        let unit = side / Float(size)
        return (0..<28).map { k in
            let map = Array(heatmaps.values[(k * size * size)..<((k + 1) * size * size)])
            let decoded = AnimeFaceMath.decodeHeatmap(map, size: size)
            // transform_preds
            return (decoded.x * unit + cx - side * 0.5, decoded.y * unit + cy - side * 0.5, decoded.score)
        }
    }

    #if CASTOR_RUST_CORE
    private struct RustFaceRequest {
        var model: String
        var input: String
        var outputs: [String]
        var shape: [Int]
        var valueCount: Int
    }

    /// Reads the active model request from the work handle, checking every
    /// returned shape against the shared model-value limit.
    private static func rustFaceRequest(_ work: OpaquePointer) throws -> RustFaceRequest {
        guard let modelPointer = castor_infer_work_request_model(work),
              let inputPointer = castor_infer_work_request_input(work) else {
            throw RustInferFailure.failed
        }
        let count = Int(castor_infer_work_request_output_count(work))
        guard count >= 1, count <= 16 else { throw RustInferFailure.failed }
        var outputs: [String] = []
        outputs.reserveCapacity(count)
        for index in 0..<count {
            guard let pointer = castor_infer_work_request_output_at(work, UInt32(index)) else {
                throw RustInferFailure.failed
            }
            outputs.append(String(cString: pointer))
        }
        var dims = [UInt32](repeating: 0, count: 8)
        var rank: UInt32 = 0
        let shapeStatus = dims.withUnsafeMutableBufferPointer { buffer in
            castor_infer_work_request_shape(work, buffer.baseAddress, UInt32(buffer.count), &rank)
        }
        guard shapeStatus == 0, rank >= 1, rank <= UInt32(dims.count) else {
            throw RustInferFailure.failed
        }
        var shape: [Int] = []
        shape.reserveCapacity(Int(rank))
        var valueCount = 1
        let maxModelValues = 1 << 28
        for index in 0..<Int(rank) {
            let dimension = Int(dims[index])
            guard dimension > 0, valueCount <= maxModelValues / dimension else {
                throw RustInferFailure.failed
            }
            valueCount *= dimension
            shape.append(dimension)
        }
        return RustFaceRequest(model: String(cString: modelPointer), input: String(cString: inputPointer),
                               outputs: outputs, shape: shape, valueCount: valueCount)
    }

    /// Borrows every answer tensor's storage as a C tensor view for the
    /// duration of one Rust call.
    private static func withTensorViews<R>(_ tensors: [InferenceTensor],
                                           _ body: ([CastorInferTensorView]) -> R) -> R {
        var views = [CastorInferTensorView](
            repeating: CastorInferTensorView(values: nil, length: 0, rank: 0,
                                             dim0: 0, dim1: 0, dim2: 0, dim3: 0),
            count: tensors.count)
        func fill(_ index: Int) -> R {
            if index == tensors.count { return body(views) }
            let tensor = tensors[index]
            let shape = tensor.shape
            return tensor.values.withUnsafeBufferPointer { buffer in
                func dim(_ position: Int) -> UInt32 {
                    position < shape.count ? UInt32(clamping: shape[position]) : 0
                }
                views[index] = CastorInferTensorView(
                    values: buffer.baseAddress, length: buffer.count,
                    rank: UInt32(clamping: shape.count),
                    dim0: dim(0), dim1: dim(1), dim2: dim(2), dim3: dim(3))
                return fill(index + 1)
            }
        }
        return fill(0)
    }

    /// Rust hand-off for `detect`: Rust names each of the three models and
    /// its input shape, Swift runs the model, and Swift lends the answers
    /// back pointer-wise. Model errors propagate unchanged; only
    /// `RustInferFailure` is thrown for Rust failures. A completed detection
    /// with no face returns nil without running the later models.
    private static func rustDetect(features: any InferenceModel, boxHead: any InferenceModel,
                                   landmarks: any InferenceModel, rgb: [UInt8],
                                   width: Int, height: Int) throws -> AnimeFace? {
        guard width > 0, height > 0, width <= 65_535, height <= 65_535 else {
            throw RustInferFailure.failed
        }
        let (pixels, overflow) = width.multipliedReportingOverflow(by: height)
        guard !overflow, pixels <= 1 << 28, rgb.count == pixels * 3 else {
            throw RustInferFailure.failed
        }
        var created: OpaquePointer?
        guard castor_infer_work_create(&created) == 0, let work = created else {
            throw RustInferFailure.failed
        }
        defer { castor_infer_work_destroy(work) }
        guard castor_infer_face_begin(work, UInt32(width), UInt32(height)) == 0 else {
            throw RustInferFailure.failed
        }
        let faceNone = Int32(CASTOR_INFER_FACE_NONE)

        // 1. Features model: one call, 14 outputs.
        let featureRequest = try Self.rustFaceRequest(work)
        guard featureRequest.model == "AnimeFaceFeatures", featureRequest.input == "image",
              featureRequest.outputs.count == 14, featureRequest.shape.count == 4,
              featureRequest.shape[0] == 1, featureRequest.shape[1] == 3 else {
            throw RustInferFailure.failed
        }
        // One hook switch is consumed per model hand-off.
        if rustInferShouldFail(.faceDetect) { throw RustInferFailure.failed }
        var featuresInput = [Float](repeating: 0, count: featureRequest.valueCount)
        let featuresWrite = rgb.withUnsafeBufferPointer { source in
            featuresInput.withUnsafeMutableBufferPointer { values in
                castor_infer_face_write_features_input(work, source.baseAddress, source.count,
                                                       values.baseAddress, values.count)
            }
        }
        guard featuresWrite == 0 else { throw RustInferFailure.failed }
        let featureOutput = try features.run(
            [featureRequest.input: InferenceTensor(shape: featureRequest.shape, values: featuresInput)],
            outputs: featureRequest.outputs)
        let featureAnswers = try featureRequest.outputs.map { try features.output($0, of: featureOutput) }
        let featuresFinish = Self.withTensorViews(featureAnswers) { views in
            views.withUnsafeBufferPointer { buffer in
                castor_infer_face_features_finish(work, buffer.baseAddress, buffer.count)
            }
        }
        guard featuresFinish == 0 || featuresFinish == faceNone else {
            throw RustInferFailure.failed
        }
        if featuresFinish == faceNone { return nil }

        // 2. Box head: RoIAlign writes the input from the lent P2..P5 maps.
        let boxRequest = try Self.rustFaceRequest(work)
        guard boxRequest.model == "AnimeFaceBoxHead", boxRequest.input == "roi_features",
              boxRequest.outputs == ["class_logits", "box_deltas"], boxRequest.shape.count == 4,
              boxRequest.shape[0] > 0, boxRequest.shape[1] == 256,
              boxRequest.shape[2] == 7, boxRequest.shape[3] == 7 else {
            throw RustInferFailure.failed
        }
        if rustInferShouldFail(.faceDetect) { throw RustInferFailure.failed }
        var boxInput = [Float](repeating: 0, count: boxRequest.valueCount)
        let pAnswers = Array(featureAnswers.prefix(4))
        let boxWrite = Self.withTensorViews(pAnswers) { views in
            views.withUnsafeBufferPointer { buffer in
                boxInput.withUnsafeMutableBufferPointer { values in
                    castor_infer_face_write_box_input(work, buffer.baseAddress, buffer.count,
                                                      values.baseAddress, values.count)
                }
            }
        }
        guard boxWrite == 0 else { throw RustInferFailure.failed }
        let boxOutput = try boxHead.run(
            [boxRequest.input: InferenceTensor(shape: boxRequest.shape, values: boxInput)],
            outputs: boxRequest.outputs)
        let boxAnswers = try boxRequest.outputs.map { try boxHead.output($0, of: boxOutput) }
        let boxFinish = Self.withTensorViews(boxAnswers) { views in
            views.withUnsafeBufferPointer { buffer in
                castor_infer_face_box_finish(work, buffer.baseAddress, buffer.count)
            }
        }
        guard boxFinish == 0 || boxFinish == faceNone else { throw RustInferFailure.failed }
        if boxFinish == faceNone { return nil }

        // 3. Landmarks: the 1.1-scaled crop and DARK heatmap decoding.
        let landmarkRequest = try Self.rustFaceRequest(work)
        guard landmarkRequest.model == "AnimeFaceLandmarks", landmarkRequest.input == "crop",
              landmarkRequest.outputs == ["heatmaps"],
              landmarkRequest.shape == [1, 3, 256, 256] else {
            throw RustInferFailure.failed
        }
        if rustInferShouldFail(.faceDetect) { throw RustInferFailure.failed }
        var cropInput = [Float](repeating: 0, count: landmarkRequest.valueCount)
        let cropWrite = rgb.withUnsafeBufferPointer { source in
            cropInput.withUnsafeMutableBufferPointer { values in
                castor_infer_face_write_landmark_input(work, source.baseAddress, source.count,
                                                       values.baseAddress, values.count)
            }
        }
        guard cropWrite == 0 else { throw RustInferFailure.failed }
        let landmarkOutput = try landmarks.run(
            [landmarkRequest.input: InferenceTensor(shape: landmarkRequest.shape, values: cropInput)],
            outputs: landmarkRequest.outputs)
        let heatmaps = try landmarks.output(landmarkRequest.outputs[0], of: landmarkOutput)
        var result = [Float](repeating: 0, count: 89)
        let landmarkFinish = Self.withTensorViews([heatmaps]) { views in
            views.withUnsafeBufferPointer { buffer in
                result.withUnsafeMutableBufferPointer { values in
                    castor_infer_face_landmark_finish(work, buffer.baseAddress, buffer.count,
                                                      values.baseAddress, values.count)
                }
            }
        }
        guard landmarkFinish == 0 else { throw RustInferFailure.failed }
        var keypoints: [(x: Float, y: Float, score: Float)] = []
        keypoints.reserveCapacity(28)
        for k in 0..<28 {
            keypoints.append((x: result[5 + 3 * k], y: result[6 + 3 * k], score: result[7 + 3 * k]))
        }
        return AnimeFace(box: AnimeFaceMath.Box(x1: result[0], y1: result[1],
                                                x2: result[2], y2: result[3]),
                         score: result[4], keypoints: keypoints)
    }
    #endif
}
