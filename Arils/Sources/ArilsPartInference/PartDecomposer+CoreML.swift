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

#if canImport(CoreML)
public extension PartDepthModel {
    /// The depth model on Core ML, kept off the Neural Engine until its
    /// half-precision results are measured against ONNX.
    static func coreML(files: PartDepthFiles, parts: PartModelDescription) throws -> PartDepthModel {
        guard let url = files.coreMLModel else { throw PartDepthError.incompatible("no Core ML model") }
        return try PartDepthModel(description: files.description,
                                  model: CoreMLInferenceModel(contentsOf: url, computeUnits: .cpuAndGPU),
                                  parts: parts)
    }
}

public extension PartDepth {
    /// The installed depth component on Core ML, or the fixed depths when it
    /// is missing, does not fit `parts` or does not load.
    static func installedOrFixed(parts: PartModelDescription,
                                 selection: PartDepthSelection = .automatic) -> any PartDepthEstimating {
        estimator(selection: selection, files: PartDepthFiles.locate(runtime: .coreML)) { files in
            try PartDepthModel.coreML(files: files, parts: parts)
        }
    }
}
#endif
