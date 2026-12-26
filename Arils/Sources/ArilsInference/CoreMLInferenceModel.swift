#if canImport(CoreML)
import CoreML
import Foundation

/// `InferenceModel` on Core ML: the Mac runtime for the shared pipelines.
public final class CoreMLInferenceModel: InferenceModel, @unchecked Sendable {
    private let model: MLModel

    public init(contentsOf url: URL, computeUnits: MLComputeUnits = .all) throws {
        let configuration = MLModelConfiguration()
        configuration.computeUnits = computeUnits
        model = try MLModel(contentsOf: url, configuration: configuration)
    }

    public func run(_ inputs: [String: InferenceTensor], outputs: [String]) throws -> [String: InferenceTensor] {
        try autoreleasepool {
            let prediction = try model.prediction(from: try Self.features(inputs))
            return try Self.results(prediction, outputs: outputs)
        }
    }

    /// Core ML's batch prediction: one call for all, so the device stays busy.
    public func runBatch(_ inputs: [[String: InferenceTensor]], outputs: [String]) throws -> [[String: InferenceTensor]] {
        guard inputs.count > 1 else { return try inputs.map { try run($0, outputs: outputs) } }
        return try autoreleasepool {
            let batch = MLArrayBatchProvider(array: try inputs.map { try Self.features($0) })
            let predictions = try model.predictions(from: batch, options: MLPredictionOptions())
            return try (0..<predictions.count).map { try Self.results(predictions.features(at: $0), outputs: outputs) }
        }
    }

    private static func features(_ inputs: [String: InferenceTensor]) throws -> MLDictionaryFeatureProvider {
        var features: [String: Any] = [:]
        for (name, tensor) in inputs {
            let array = try MLMultiArray(shape: tensor.shape.map { NSNumber(value: $0) }, dataType: .float32)
            let strides = array.strides.map(\.intValue)
            let pointer = array.dataPointer.bindMemory(to: Float.self, capacity: array.count)
            tensor.values.withUnsafeBufferPointer { values in
                if strides == Self.contiguousStrides(tensor.shape) {
                    pointer.update(from: values.baseAddress!, count: values.count)
                } else {
                    Self.walk(tensor.shape, strides) { flat, offset in pointer[offset] = values[flat] }
                }
            }
            features[name] = array
        }
        return try MLDictionaryFeatureProvider(dictionary: features)
    }

    private static func results(_ prediction: MLFeatureProvider, outputs: [String]) throws -> [String: InferenceTensor] {
        var results: [String: InferenceTensor] = [:]
        for name in outputs {
            guard let array = prediction.featureValue(for: name)?.multiArrayValue else { throw InferenceError.missingOutput(name) }
            results[name] = Self.tensor(from: array)
        }
        return results
    }

    /// A model output copied into contiguous Float32, honouring the array's
    /// strides (GPU outputs are often row-padded) and its element type.
    static func tensor(from array: MLMultiArray) -> InferenceTensor {
        let shape = array.shape.map(\.intValue)
        let strides = array.strides.map(\.intValue)
        var out = [Float](repeating: 0, count: shape.reduce(1, *))
        if array.dataType == .float32, strides == contiguousStrides(shape) {
            let pointer = array.dataPointer.bindMemory(to: Float.self, capacity: out.count)
            out.withUnsafeMutableBufferPointer { $0.baseAddress!.update(from: pointer, count: $0.count) }
            return InferenceTensor(shape: shape, values: out)
        }
        out.withUnsafeMutableBufferPointer { out in
            func copy<T>(_ type: T.Type, _ convert: (T) -> Float) {
                let pointer = array.dataPointer.bindMemory(to: T.self, capacity: array.count)
                walk(shape, strides) { flat, offset in out[flat] = convert(pointer[offset]) }
            }
            switch array.dataType {
            case .float16:
                #if arch(arm64)
                copy(Float16.self) { Float($0) }
                #else
                // Swift Float16 is unavailable on Intel macOS; Core ML converts.
                var index = [Int](repeating: 0, count: shape.count)
                for flat in 0..<out.count {
                    out[flat] = array[index.map { NSNumber(value: $0) }].floatValue
                    var axis = shape.count - 1
                    while axis >= 0 {
                        index[axis] += 1
                        if index[axis] < shape[axis] { break }
                        index[axis] = 0
                        axis -= 1
                    }
                }
                #endif
            case .double: copy(Double.self) { Float($0) }
            default: copy(Float.self) { $0 }
            }
        }
        return InferenceTensor(shape: shape, values: out)
    }

    /// Row-major strides of a dense tensor of `shape`.
    static func contiguousStrides(_ shape: [Int]) -> [Int] {
        var strides = [Int](repeating: 1, count: shape.count)
        var step = 1
        for axis in stride(from: shape.count - 1, through: 0, by: -1) {
            strides[axis] = step
            step *= shape[axis]
        }
        return strides
    }

    /// Visits a tensor of rank 1...4 in row-major order, passing the flat
    /// index and the element offset given `strides`.
    @inline(__always)
    static func walk(_ shape: [Int], _ strides: [Int], _ body: (Int, Int) -> Void) {
        precondition(shape.count >= 1 && shape.count <= 4 && strides.count == shape.count)
        let pad = 4 - shape.count
        let d = [Int](repeating: 1, count: pad) + shape
        let s = [Int](repeating: 0, count: pad) + strides
        var flat = 0
        for a in 0..<d[0] {
            for b in 0..<d[1] {
                for c in 0..<d[2] {
                    let base = a * s[0] + b * s[1] + c * s[2]
                    for e in 0..<d[3] {
                        body(flat, base + e * s[3])
                        flat += 1
                    }
                }
            }
        }
    }
}
#endif
