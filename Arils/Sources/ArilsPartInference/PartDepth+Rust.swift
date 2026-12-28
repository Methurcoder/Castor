#if CASTOR_RUST_CORE
import ArilsCore
import ArilsInference
import CCastorCore
import Foundation

/// Rust hand-off for `PartDepthModel.estimate`: Rust names and shapes the
/// depth model input, Swift allocates the input array (Rust writes it
/// directly) and runs the model once, then Swift lends the answer back for
/// Rust to validate and write the depth planes and per-part means directly.
/// Only `PartRustFailure` is thrown for Rust failures; model errors, wrong
/// answer sizes and input incompatibilities propagate unchanged.
extension PartDepthModel {
    static func rustEstimate(description d: PartDepthDescription, model: any InferenceModel,
                             input: PartDepthInput) throws -> PartDepthMap {
        // One hook switch per Rust window: start, before model input, finish.
        if rustInferShouldFail(.partDepth) { throw PartRustFailure.failed }
        guard d.format == 1, d.height >= 16, d.height <= 2048, d.width >= 16, d.width <= 2048 else {
            throw PartRustFailure.failed
        }
        let (plane, planeOverflow) = d.height.multipliedReportingOverflow(by: d.width)
        guard !planeOverflow, plane > 0 else { throw PartRustFailure.failed }
        let (pictureCount, pictureOverflow) = plane.multipliedReportingOverflow(by: 4)
        guard !pictureOverflow, input.picture.count == pictureCount else { throw PartRustFailure.failed }
        guard input.alphas.count == d.inputTags.count else { throw PartRustFailure.failed }
        guard d.inputTags.count > 0, d.depthTags.count > 0 else { throw PartRustFailure.failed }

        var created: OpaquePointer?
        guard castor_infer_work_create(&created) == 0, let work = created else {
            throw PartRustFailure.failed
        }
        defer { castor_infer_work_destroy(work) }

        let fallback = d.depthTags.map {
            d.fixed?[$0] ?? FixedPartDepth.defaults[$0] ?? FixedPartDepth.unknownDepth
        }
        let beginStatus = withDepthDescription(d, fallback: fallback) { description in
            withBytePointers(input.alphas) { alphaPointers, alphaLengths in
                input.picture.withUnsafeBufferPointer { picture in
                    castor_infer_part_depth_begin(
                        work, description,
                        picture.baseAddress, picture.count,
                        alphaPointers.baseAddress, alphaLengths.baseAddress, alphaPointers.count)
                }
            }
        }
        guard beginStatus == 0 else { throw PartRustFailure.failed }

        guard let modelPointer = castor_infer_work_request_model(work),
              let inputPointer = castor_infer_work_request_input(work),
              let outputPointer = castor_infer_work_request_output(work),
              let outputAt = castor_infer_work_request_output_at(work, 0),
              castor_infer_work_request_output_count(work) == 1,
              castor_infer_work_request_batch_count(work) == 1 else {
            throw PartRustFailure.failed
        }
        let modelName = String(cString: modelPointer)
        let inputName = String(cString: inputPointer)
        let outputName = String(cString: outputPointer)
        guard modelName == d.model, inputName == d.input, outputName == d.output,
              String(cString: outputAt) == outputName else {
            throw PartRustFailure.failed
        }
        var dims = [UInt32](repeating: 0, count: 8)
        var rank: UInt32 = 0
        let shapeStatus = dims.withUnsafeMutableBufferPointer { buffer in
            castor_infer_work_request_shape(work, buffer.baseAddress, UInt32(buffer.count), &rank)
        }
        guard shapeStatus == 0, rank == 4 else { throw PartRustFailure.failed }
        var shape: [Int] = []
        shape.reserveCapacity(4)
        var valueCount = 1
        let maxModelValues = 1 << 28
        for index in 0..<4 {
            let dimension = Int(dims[index])
            guard dimension > 0, valueCount <= maxModelValues / dimension else {
                throw PartRustFailure.failed
            }
            valueCount *= dimension
            shape.append(dimension)
        }
        guard shape == [1, 4 + d.inputTags.count, d.height, d.width] else {
            throw PartRustFailure.failed
        }

        if rustInferShouldFail(.partDepth) { throw PartRustFailure.failed }
        var inputValues = [Float](repeating: 0, count: valueCount)
        let writeStatus = input.picture.withUnsafeBufferPointer { picture in
            withBytePointers(input.alphas) { alphaPointers, alphaLengths in
                inputValues.withUnsafeMutableBufferPointer { out in
                    castor_infer_part_depth_write_input(
                        work, picture.baseAddress, picture.count,
                        alphaPointers.baseAddress, alphaLengths.baseAddress, alphaPointers.count,
                        out.baseAddress, out.count)
                }
            }
        }
        guard writeStatus == 0 else { throw PartRustFailure.failed }

        let result = try model.run([inputName: InferenceTensor(shape: shape, values: inputValues)],
                                   outputs: [outputName])
        guard let tensor = result[outputName], tensor.values.count == d.depthTags.count * plane else {
            throw PartDepthError.unexpectedOutput("\(outputName) size")
        }

        if rustInferShouldFail(.partDepth) { throw PartRustFailure.failed }
        var planes = [[Float]](repeating: [Float](repeating: 0, count: plane),
                               count: d.depthTags.count)
        var means = [Float](repeating: 0, count: d.depthTags.count)
        let finishStatus = tensor.values.withUnsafeBufferPointer { answer in
            withBytePointers(input.alphas) { alphaPointers, alphaLengths in
                withPlanePointers(&planes) { planePointers, planeLengths in
                    means.withUnsafeMutableBufferPointer { outMeans in
                        castor_infer_part_depth_finish(
                            work, answer.baseAddress, answer.count,
                            alphaPointers.baseAddress, alphaLengths.baseAddress, alphaPointers.count,
                            planePointers.baseAddress, planeLengths.baseAddress, planePointers.count,
                            outMeans.baseAddress, outMeans.count)
                    }
                }
            }
        }
        guard finishStatus == 0 else { throw PartRustFailure.failed }

        var meansByTag: [String: Float] = [:]
        for (index, tag) in d.depthTags.enumerated() { meansByTag[tag] = means[index] }
        return PartDepthMap(source: .model, tags: d.depthTags, means: meansByTag, planes: planes,
                            frame: input.frame)
    }

    private static func withBytePointers<R>(
        _ buffers: [[UInt8]],
        _ body: (UnsafeBufferPointer<UnsafePointer<UInt8>?>, UnsafeBufferPointer<Int>) -> R
    ) -> R {
        var pointers = [UnsafePointer<UInt8>?](repeating: nil, count: buffers.count)
        var lengths = [Int](repeating: 0, count: buffers.count)
        func fill(_ index: Int) -> R {
            if index == buffers.count {
                return pointers.withUnsafeBufferPointer { pointerBuffer in
                    lengths.withUnsafeBufferPointer { lengthBuffer in
                        body(pointerBuffer, lengthBuffer)
                    }
                }
            }
            return buffers[index].withUnsafeBufferPointer { buffer in
                pointers[index] = buffer.baseAddress
                lengths[index] = buffer.count
                return fill(index + 1)
            }
        }
        return fill(0)
    }

    private static func withPlanePointers<R>(
        _ planes: inout [[Float]],
        _ body: (UnsafeBufferPointer<UnsafeMutablePointer<Float>?>, UnsafeBufferPointer<Int>) -> R
    ) -> R {
        var pointers = [UnsafeMutablePointer<Float>?](repeating: nil, count: planes.count)
        var lengths = [Int](repeating: 0, count: planes.count)
        func fill(_ index: Int, _ elements: UnsafeMutableBufferPointer<[Float]>) -> R {
            if index == elements.count {
                return pointers.withUnsafeBufferPointer { pointerBuffer in
                    lengths.withUnsafeBufferPointer { lengthBuffer in
                        body(pointerBuffer, lengthBuffer)
                    }
                }
            }
            return elements[index].withUnsafeMutableBufferPointer { buffer in
                pointers[index] = buffer.baseAddress
                lengths[index] = buffer.count
                return fill(index + 1, elements)
            }
        }
        return planes.withUnsafeMutableBufferPointer { elements in fill(0, elements) }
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

    private static func withDepthDescription<R>(
        _ description: PartDepthDescription, fallback: [Float],
        _ body: (UnsafePointer<CastorInferDepthDescription>) -> R
    ) -> R {
        let inputTags = nulSeparated(description.inputTags)
        let depthTags = nulSeparated(description.depthTags)
        return description.model.withCString { model in
            withOptionalCString(description.onnx) { onnx in
                description.input.withCString { input in
                    description.output.withCString { output in
                        inputTags.withUnsafeBufferPointer { inputBuffer in
                            depthTags.withUnsafeBufferPointer { depthBuffer in
                                fallback.withUnsafeBufferPointer { fallbackBuffer in
                                    var value = CastorInferDepthDescription(
                                        format: Int64(description.format),
                                        model: model, onnx: onnx, input: input, output: output,
                                        height: UInt32(clamping: description.height),
                                        width: UInt32(clamping: description.width),
                                        input_tags: inputBuffer.baseAddress,
                                        input_tags_length: inputBuffer.count,
                                        input_tag_count: UInt32(clamping: description.inputTags.count),
                                        depth_tags: depthBuffer.baseAddress,
                                        depth_tags_length: depthBuffer.count,
                                        depth_tag_count: UInt32(clamping: description.depthTags.count),
                                        fallback: fallbackBuffer.baseAddress,
                                        fallback_length: fallbackBuffer.count)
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
