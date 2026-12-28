#if CASTOR_RUST_CORE
import ArilsCore
import ArilsInference
import CCastorCore
import Foundation

/// Internal marker thrown when the Rust part kernel reports failure; the
/// public entry catches only this and restarts the whole call in Swift.
enum PartRustFailure: Error {
    case failed
}

extension PartDecomposer {
    /// Rust hand-off for `decompose`: Rust names and shapes every model
    /// input, Swift allocates the input array (Rust writes it directly) and
    /// runs the model, then Swift lends the answer back by pointer. Only
    /// `RustInferFailure` is thrown for Rust failures; model errors, shape
    /// errors and cancellation propagate unchanged.
    static func rustDecompose(description: PartModelDescription,
                              body: any InferenceModel, head: any InferenceModel,
                              refiner: any InferenceModel,
                              rgba: [UInt8], width: Int, height: Int,
                              keepsDepthInput: Bool, refinerBatch: Int,
                              isCancelled: @Sendable () -> Bool) throws -> PartLayers {
        guard width > 0, height > 0 else { throw PartDecompositionError.invalidImage }
        let (pixels, pixelOverflow) = width.multipliedReportingOverflow(by: height)
        guard !pixelOverflow else { throw PartRustFailure.failed }
        guard width <= 65_535, height <= 65_535, pixels <= 1 << 28 else {
            throw PartRustFailure.failed
        }
        let (pixelBytes, byteOverflow) = pixels.multipliedReportingOverflow(by: 4)
        guard !byteOverflow else { throw PartRustFailure.failed }
        guard rgba.count == pixelBytes else { throw PartDecompositionError.invalidImage }

        let chunk = max(1, refinerBatch)
        var created: OpaquePointer?
        guard castor_infer_work_create(&created) == 0, let work = created else {
            throw PartRustFailure.failed
        }
        defer { castor_infer_work_destroy(work) }

        let started = Date()
        let other = description.tags
        let bodyTags = description.body.tags
        let headTags = description.head.tags
        let tile = description.refiner.tile
        let tileValues = 4 * tile * tile
        let refinerShape = [1, 12, tile, tile]
        let bodyShape = [1, 4, description.body.height, description.body.width]
        let headShape = [1, 4, description.head.height, description.head.width]
        let bodyExpected = bodyTags.count * 4 * description.body.height * description.body.width
        let headExpected = headTags.count * 4 * description.head.height * description.head.width

        let beginStatus = withPartDescription(description) { pointer in
            rgba.withUnsafeBufferPointer { source in
                castor_infer_part_decompose_begin(
                    work, pointer, source.baseAddress, source.count,
                    UInt32(clamping: width), UInt32(clamping: height),
                    keepsDepthInput ? 1 : 0, UInt32(clamping: chunk))
            }
        }
        if beginStatus == Int32(CASTOR_INFER_PART_EMPTY) {
            throw PartDecompositionError.emptyImage
        }
        guard beginStatus == 0 else { throw PartRustFailure.failed }

        enum Stage { case body, afterBody, refiner }
        var stage = Stage.body
        var bodyMs = 0.0
        var headMs = 0.0
        var refinerModelSeconds = 0.0
        var refinerStarted: Date?

        func checkCancelled() throws {
            if isCancelled() { throw CancellationError() }
        }

        while let request = try Self.readPartRequest(work) {
            try checkCancelled()
            switch stage {
            case .body:
                guard request.model == description.body.model,
                      request.input == description.body.input,
                      request.output == description.body.output,
                      request.shape == bodyShape, request.batchCount == 1 else {
                    throw PartRustFailure.failed
                }
                if rustInferShouldFail(.partDecompose) { throw PartRustFailure.failed }
                let startedBody = Date()
                var inputValues = [Float](repeating: 0, count: request.valueCount)
                let writeStatus = inputValues.withUnsafeMutableBufferPointer { values in
                    castor_infer_part_decompose_write_body_input(work, values.baseAddress, values.count)
                }
                guard writeStatus == 0 else { throw PartRustFailure.failed }
                let result = try body.run(
                    [request.input: InferenceTensor(shape: request.shape, values: inputValues)],
                    outputs: [request.output])
                bodyMs = Date().timeIntervalSince(startedBody) * 1000
                guard let tensor = result[request.output] else {
                    throw InferenceError.missingOutput(request.output)
                }
                guard tensor.values.count == bodyExpected else {
                    throw PartDecompositionError.unexpectedOutput("\(request.output) size")
                }
                try checkCancelled()
                let finishStatus = tensor.values.withUnsafeBufferPointer { values in
                    castor_infer_part_decompose_body_finish(work, values.baseAddress, values.count)
                }
                guard finishStatus == 0 else { throw PartRustFailure.failed }
                stage = .afterBody

            case .afterBody:
                let isHead = request.model == description.head.model
                    && request.input == description.head.input
                    && request.output == description.head.output
                    && request.shape == headShape && request.batchCount == 1
                let isRefiner = request.model == description.refiner.model
                    && request.input == description.refiner.input
                    && request.output == description.refiner.output
                    && request.shape == refinerShape
                    && request.batchCount >= 1 && request.batchCount <= chunk
                if isHead {
                    if rustInferShouldFail(.partDecompose) { throw PartRustFailure.failed }
                    let startedHead = Date()
                    var inputValues = [Float](repeating: 0, count: request.valueCount)
                    let writeStatus = inputValues.withUnsafeMutableBufferPointer { values in
                        castor_infer_part_decompose_write_head_input(work, values.baseAddress, values.count)
                    }
                    guard writeStatus == 0 else { throw PartRustFailure.failed }
                    let result = try head.run(
                        [request.input: InferenceTensor(shape: request.shape, values: inputValues)],
                        outputs: [request.output])
                    headMs = Date().timeIntervalSince(startedHead) * 1000
                    guard let tensor = result[request.output] else {
                        throw InferenceError.missingOutput(request.output)
                    }
                    guard tensor.values.count == headExpected else {
                        throw PartDecompositionError.unexpectedOutput("\(request.output) size")
                    }
                    try checkCancelled()
                    let finishStatus = tensor.values.withUnsafeBufferPointer { values in
                        castor_infer_part_decompose_head_finish(work, values.baseAddress, values.count)
                    }
                    guard finishStatus == 0 else { throw PartRustFailure.failed }
                    stage = .refiner
                } else if isRefiner {
                    try Self.runRefinerBatch(
                        work: work, request: request, refiner: refiner, tileValues: tileValues,
                        stageStarted: &refinerStarted, modelSeconds: &refinerModelSeconds,
                        checkCancelled: checkCancelled)
                    stage = .refiner
                } else {
                    throw PartRustFailure.failed
                }

            case .refiner:
                guard request.model == description.refiner.model,
                      request.input == description.refiner.input,
                      request.output == description.refiner.output,
                      request.shape == refinerShape,
                      request.batchCount >= 1 && request.batchCount <= chunk else {
                    throw PartRustFailure.failed
                }
                try Self.runRefinerBatch(
                    work: work, request: request, refiner: refiner, tileValues: tileValues,
                    stageStarted: &refinerStarted, modelSeconds: &refinerModelSeconds,
                    checkCancelled: checkCancelled)
            }
        }
        try checkCancelled()

        let measuredTotal = Date().timeIntervalSince(started) * 1000
        let refinerMs = refinerStarted.map { Date().timeIntervalSince($0) * 1000 } ?? 0
        var info = CastorInferPartInfo()
        guard castor_infer_part_decompose_info(work, &info) == 0 else { throw PartRustFailure.failed }
        guard Int(info.part_count) == other.count else { throw PartRustFailure.failed }
        let canvasWidth = Int(info.canvas_width)
        let canvasHeight = Int(info.canvas_height)
        guard canvasWidth > 0, canvasHeight > 0 else { throw PartRustFailure.failed }
        let (canvasPixels, canvasOverflow) = canvasWidth.multipliedReportingOverflow(by: canvasHeight)
        guard !canvasOverflow else { throw PartRustFailure.failed }
        let (canvasBytes, canvasByteOverflow) = canvasPixels.multipliedReportingOverflow(by: 4)
        guard !canvasByteOverflow else { throw PartRustFailure.failed }

        var layers: [[UInt8]] = []
        layers.reserveCapacity(other.count)
        for index in 0..<other.count {
            var layer = [UInt8](repeating: 0, count: canvasBytes)
            let status = layer.withUnsafeMutableBufferPointer { buffer in
                castor_infer_part_decompose_take_layer(work, UInt32(index), buffer.baseAddress, buffer.count)
            }
            guard status == 0 else { throw PartRustFailure.failed }
            layers.append(layer)
        }
        var canvas = [UInt8](repeating: 0, count: canvasBytes)
        let canvasStatus = canvas.withUnsafeMutableBufferPointer { buffer in
            castor_infer_part_decompose_take_canvas(work, buffer.baseAddress, buffer.count)
        }
        guard canvasStatus == 0 else { throw PartRustFailure.failed }
        let mapping = PartCanvasMapping(
            sourceWidth: Int(info.mapping.source_width), sourceHeight: Int(info.mapping.source_height),
            cropX: Int(info.mapping.crop_x), cropY: Int(info.mapping.crop_y),
            padX: Int(info.mapping.pad_x), padY: Int(info.mapping.pad_y),
            paddedWidth: Int(info.mapping.padded_width), paddedHeight: Int(info.mapping.padded_height),
            canvasWidth: Int(info.mapping.canvas_width), canvasHeight: Int(info.mapping.canvas_height))
        let headBox: [Int]? = info.has_head_box != 0
            ? [Int(info.head_box.0), Int(info.head_box.1), Int(info.head_box.2), Int(info.head_box.3)]
            : nil
        let timings: [String: Double] = [
            "body_ms": bodyMs,
            "head_ms": headMs,
            "refiner_ms": refinerMs,
            "refiner_tiles": Double(info.refiner_tiles),
            "refiner_model_ms": refinerModelSeconds * 1000,
            "total_ms": measuredTotal,
        ]
        var parts = PartLayers(tags: other, width: canvasWidth, height: canvasHeight, layers: layers,
                               canvas: canvas, mapping: mapping, headBox: headBox, timings: timings)
        guard (info.has_depth_input != 0) == keepsDepthInput else { throw PartRustFailure.failed }
        if keepsDepthInput {
            let frameWidth = Int(info.depth_frame_width)
            let frameHeight = Int(info.depth_frame_height)
            guard frameWidth == description.body.width, frameHeight == description.body.height else {
                throw PartRustFailure.failed
            }
            let (framePixels, frameOverflow) = frameWidth.multipliedReportingOverflow(by: frameHeight)
            guard !frameOverflow else { throw PartRustFailure.failed }
            let (pictureCount, pictureOverflow) = framePixels.multipliedReportingOverflow(by: 4)
            guard !pictureOverflow else { throw PartRustFailure.failed }
            var picture = [Float](repeating: 0, count: pictureCount)
            let pictureStatus = picture.withUnsafeMutableBufferPointer { buffer in
                castor_infer_part_decompose_take_depth_picture(work, buffer.baseAddress, buffer.count)
            }
            guard pictureStatus == 0 else { throw PartRustFailure.failed }
            var alphas: [[UInt8]] = []
            alphas.reserveCapacity(other.count)
            for index in 0..<other.count {
                var alpha = [UInt8](repeating: 0, count: framePixels)
                let status = alpha.withUnsafeMutableBufferPointer { buffer in
                    castor_infer_part_decompose_take_depth_alpha(work, UInt32(index),
                                                                 buffer.baseAddress, buffer.count)
                }
                guard status == 0 else { throw PartRustFailure.failed }
                alphas.append(alpha)
            }
            let frame = PartDepthFrame(
                width: frameWidth, height: frameHeight,
                offsetX: Int(info.depth_offset_x), offsetY: Int(info.depth_offset_y),
                fittedWidth: Int(info.depth_fitted_width), fittedHeight: Int(info.depth_fitted_height),
                canvasWidth: Int(info.depth_canvas_width), canvasHeight: Int(info.depth_canvas_height))
            parts.depthInput = PartDepthInput(frame: frame, picture: picture, alphas: alphas)
        }
        return parts
    }

    private static func runRefinerBatch(
        work: OpaquePointer, request: RustPartRequest, refiner: any InferenceModel,
        tileValues: Int, stageStarted: inout Date?, modelSeconds: inout Double,
        checkCancelled: () throws -> Void
    ) throws {
        if rustInferShouldFail(.partDecompose) { throw PartRustFailure.failed }
        if stageStarted == nil { stageStarted = Date() }
        let tileCount = request.shape[2] * request.shape[3]
        guard tileCount * 12 == request.valueCount, tileValues == tileCount * 4 else {
            throw PartRustFailure.failed
        }
        var inputs: [[String: InferenceTensor]] = []
        inputs.reserveCapacity(request.batchCount)
        for item in 0..<request.batchCount {
            var values = [Float](repeating: 0, count: request.valueCount)
            let status = values.withUnsafeMutableBufferPointer { buffer in
                castor_infer_part_decompose_write_refiner_input(work, UInt32(item),
                                                                buffer.baseAddress, buffer.count)
            }
            guard status == 0 else { throw PartRustFailure.failed }
            inputs.append([request.input: InferenceTensor(shape: request.shape, values: values)])
        }
        let modelStarted = Date()
        let results = try refiner.runBatch(inputs, outputs: [request.output])
        modelSeconds += Date().timeIntervalSince(modelStarted)
        let usedCount = min(request.batchCount, results.count)
        var used: [InferenceTensor] = []
        used.reserveCapacity(usedCount)
        for index in 0..<usedCount {
            guard let tensor = results[index][request.output] else {
                throw PartDecompositionError.unexpectedOutput("refined tile")
            }
            guard tensor.values.count == tileValues else {
                throw PartDecompositionError.unexpectedOutput("refined tile")
            }
            used.append(tensor)
        }
        try checkCancelled()
        let status = withRefinerAnswers(used) { pointers, lengths in
            castor_infer_part_decompose_refiner_finish(
                work, pointers.baseAddress, lengths.baseAddress, pointers.count)
        }
        guard status == 0 else { throw PartRustFailure.failed }
    }

    private struct RustPartRequest {
        var model: String
        var input: String
        var output: String
        var shape: [Int]
        var valueCount: Int
        var batchCount: Int
    }

    private static func readPartRequest(_ work: OpaquePointer) throws -> RustPartRequest? {
        guard let modelPointer = castor_infer_work_request_model(work) else { return nil }
        guard let inputPointer = castor_infer_work_request_input(work),
              let outputPointer = castor_infer_work_request_output(work) else {
            throw PartRustFailure.failed
        }
        guard castor_infer_work_request_output_count(work) == 1,
              let outputAt = castor_infer_work_request_output_at(work, 0) else {
            throw PartRustFailure.failed
        }
        guard outputAt == outputPointer else { throw PartRustFailure.failed }
        var dims = [UInt32](repeating: 0, count: 8)
        var rank: UInt32 = 0
        let shapeStatus = dims.withUnsafeMutableBufferPointer { buffer in
            castor_infer_work_request_shape(work, buffer.baseAddress, UInt32(buffer.count), &rank)
        }
        guard shapeStatus == 0, rank >= 1, rank <= UInt32(dims.count) else {
            throw PartRustFailure.failed
        }
        var shape: [Int] = []
        shape.reserveCapacity(Int(rank))
        var valueCount = 1
        let maxModelValues = 1 << 28
        for index in 0..<Int(rank) {
            let dimension = Int(dims[index])
            guard dimension > 0, valueCount <= maxModelValues / dimension else {
                throw PartRustFailure.failed
            }
            valueCount *= dimension
            shape.append(dimension)
        }
        let batch = Int(castor_infer_work_request_batch_count(work))
        guard batch >= 1, batch <= 1 << 18 else { throw PartRustFailure.failed }
        return RustPartRequest(model: String(cString: modelPointer), input: String(cString: inputPointer),
                               output: String(cString: outputPointer), shape: shape,
                               valueCount: valueCount, batchCount: batch)
    }

    /// Borrows every refiner answer's storage for one Rust call without
    /// copying the values.
    private static func withRefinerAnswers<R>(
        _ tensors: [InferenceTensor],
        _ body: (UnsafeBufferPointer<UnsafePointer<Float>?>, UnsafeBufferPointer<Int>) -> R
    ) -> R {
        var pointers = [UnsafePointer<Float>?](repeating: nil, count: tensors.count)
        var lengths = [Int](repeating: 0, count: tensors.count)
        func fill(_ index: Int) -> R {
            if index == tensors.count {
                return pointers.withUnsafeBufferPointer { pointerBuffer in
                    lengths.withUnsafeBufferPointer { lengthBuffer in
                        body(pointerBuffer, lengthBuffer)
                    }
                }
            }
            return tensors[index].values.withUnsafeBufferPointer { buffer in
                pointers[index] = buffer.baseAddress
                lengths[index] = buffer.count
                return fill(index + 1)
            }
        }
        return fill(0)
    }

    private static func nulSeparated(_ names: [String]) -> [UInt8] {
        var bytes: [UInt8] = []
        for name in names {
            bytes.append(contentsOf: name.utf8)
            bytes.append(0)
        }
        return bytes
    }

    private static func withOptionalCString<R>(_ value: String?,
                                               _ body: (UnsafePointer<CChar>?) -> R) -> R {
        if let value {
            return value.withCString { body($0) }
        }
        return body(nil)
    }

    private static func withStudent<R>(
        _ student: PartModelDescription.Student, tags: [UInt8],
        _ body: (CastorInferStudentDescription) -> R
    ) -> R {
        student.model.withCString { model in
            withOptionalCString(student.onnx) { onnx in
                student.input.withCString { input in
                    student.output.withCString { output in
                        tags.withUnsafeBufferPointer { tagBuffer in
                            let description = CastorInferStudentDescription(
                                model: model, onnx: onnx, input: input, output: output,
                                tags: tagBuffer.baseAddress, tags_length: tagBuffer.count,
                                height: UInt32(clamping: student.height),
                                width: UInt32(clamping: student.width),
                                tag_count: UInt32(clamping: student.tags.count),
                                has_crop_threshold: student.cropThreshold == nil ? 0 : 1,
                                crop_threshold: student.cropThreshold ?? 0)
                            return body(description)
                        }
                    }
                }
            }
        }
    }

    private static func withRefiner<R>(
        _ refiner: PartModelDescription.Refiner,
        _ body: (CastorInferRefinerDescription) -> R
    ) -> R {
        refiner.model.withCString { model in
            withOptionalCString(refiner.onnx) { onnx in
                refiner.input.withCString { input in
                    refiner.output.withCString { output in
                        body(CastorInferRefinerDescription(
                            model: model, onnx: onnx, input: input, output: output,
                            tile: UInt32(clamping: refiner.tile),
                            overlap: UInt32(clamping: refiner.overlap),
                            factor: refiner.factor, cull: refiner.cull))
                    }
                }
            }
        }
    }

    private static func withPartDescription<R>(
        _ description: PartModelDescription,
        _ body: (UnsafePointer<CastorInferPartDescription>) -> R
    ) -> R {
        let bodyTags = nulSeparated(description.body.tags)
        let headTags = nulSeparated(description.head.tags)
        let order = nulSeparated(description.drawOrder)
        return description.name.withCString { name in
            description.version.withCString { version in
                withOptionalCString(description.precision) { precision in
                    withStudent(description.body, tags: bodyTags) { bodyDescription in
                        withStudent(description.head, tags: headTags) { headDescription in
                            withRefiner(description.refiner) { refinerDescription in
                                order.withUnsafeBufferPointer { orderBuffer in
                                    var value = CastorInferPartDescription(
                                        format: Int64(description.format),
                                        name: name, version: version, precision: precision,
                                        body: bodyDescription, head: headDescription,
                                        refiner: refinerDescription,
                                        draw_order: orderBuffer.baseAddress,
                                        draw_order_length: orderBuffer.count,
                                        canvas_long_side: UInt32(clamping: description.canvasLongSide),
                                        canvas_multiple: UInt32(clamping: description.canvasMultiple),
                                        draw_order_count: UInt32(clamping: description.drawOrder.count))
                                    return withUnsafePointer(to: &value) { body($0) }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
#endif
