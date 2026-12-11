#if canImport(CoreML)
import ArilsInference
import CoreML
import Foundation

public extension PartDecomposer {
    /// The decomposer on Core ML. The refiner stays off the Neural Engine:
    /// its half-precision log/sigmoid drifts there (up to 0.59 in the lab),
    /// while the GPU matches ONNX.
    static func coreML(files: PartModelFiles) throws -> PartDecomposer {
        let d = files.description
        return try PartDecomposer(
            description: d,
            body: CoreMLInferenceModel(contentsOf: files.url(d.body.model), computeUnits: .all),
            head: CoreMLInferenceModel(contentsOf: files.url(d.head.model), computeUnits: .all),
            refiner: CoreMLInferenceModel(contentsOf: files.url(d.refiner.model), computeUnits: .cpuAndGPU)
        )
    }
}
#endif
