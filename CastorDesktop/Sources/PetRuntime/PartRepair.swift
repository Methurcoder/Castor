import ArilsCore
import ArilsInference
import ArilsPartInference
import ArilsRigPortable
import Foundation

/// The optional 3D component's part decomposer, run with ONNX Runtime: the
/// same networks the Mac runs with Core ML. Castor Setup installs it into
/// `%LOCALAPPDATA%\Programs\Castor\CastorHelpers\SeeThrough`;
/// `CASTOR_SEETHROUGH_PARTS` points at a development copy.
public enum PortablePartRepair {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var cached: (directory: URL, decomposer: PartDecomposer)?
    nonisolated(unsafe) private static var cachedDepth: (directory: URL?, parts: String, estimator: any PartDepthEstimating)?

    /// The 3D component is installed and ONNX Runtime can load it.
    public static var isAvailable: Bool {
        PartModelFiles.locate(runtime: .onnx) != nil && PortableML.isRuntimeAvailable
    }

    public enum RepairError: LocalizedError {
        case notInstalled, modelUnreadable(String)
        public var errorDescription: String? {
            switch self {
            case .notInstalled: "3D化（任意）が入っていません。"
            case .modelUnreadable(let name): "3D化の部品モデル \(name) を読み込めませんでした。Castor Setup で修復してください。"
            }
        }
    }

    static func decomposer() throws -> PartDecomposer {
        guard let files = PartModelFiles.locate(runtime: .onnx), let urls = files.onnxModels else {
            throw RepairError.notInstalled
        }
        lock.lock()
        defer { lock.unlock() }
        if let cached, cached.directory == files.directory { return cached.decomposer }
        func open(_ url: URL) throws -> any InferenceModel {
            guard let model = PortableML.openModel(at: url) else { throw RepairError.modelUnreadable(url.lastPathComponent) }
            return model
        }
        let decomposer = try PartDecomposer(description: files.description, body: open(urls.body),
                                            head: open(urls.head), refiner: open(urls.refiner))
        cached = (files.directory, decomposer)
        return decomposer
    }

    /// How far back each part sits: the optional depth component on ONNX
    /// Runtime when it is installed, fits the installed part models and loads;
    /// fixed depths otherwise. Split the parts with `keepsDepthInput: true`
    /// for the model to read them.
    public static func depthEstimator(selection: PartDepthSelection = .automatic) -> any PartDepthEstimating {
        let parts = PartModelFiles.locate(runtime: .onnx)?.description
        let files = PartDepthFiles.locate(runtime: .onnx)
        let directory = files?.directory
        let partsKey = "\(parts?.name ?? "")/\(parts?.version ?? "")"
        lock.lock()
        defer { lock.unlock() }
        if let cachedDepth, cachedDepth.directory == directory, cachedDepth.parts == partsKey {
            return cachedDepth.estimator
        }
        let estimator = PartDepth.estimator(selection: selection, files: files) { files in
            guard let parts, let url = files.onnxModel, let model = PortableML.openModel(at: url) else { return nil }
            return try PartDepthModel(description: files.description, model: model, parts: parts)
        }
        cachedDepth = (directory, partsKey, estimator)
        return estimator
    }

    /// The picture with the area a turning head reveals filled from the parts
    /// behind the head, or nil when there is nothing to repair; and the parts,
    /// kept for `parallax`.
    static func repairedSource(_ prepared: PreparedPortableRig, plan: PartPlan) throws -> (image: Bitmap, parts: PartLayers)? {
        guard let mask = LayerFactory.occlusionRepairMask(source: prepared.bitmap, subjectMask: prepared.masks.extraction,
                                                          plan: plan, sharpenMaskEdges: !prepared.maskIsAuthoritative)
        else { return nil }
        let depth = depthEstimator()
        let (repaired, parts) = try decomposer().repairBacking(source: prepared.bitmap, repairMask: mask,
                                                               subjectMask: prepared.masks.extraction,
                                                               keepsDepthInput: depth.source == .model,
                                                               isCancelled: { Task.isCancelled })
        return (repaired, parts)
    }

    /// The 2.5D head turn from the parts (`PartParallax`): front and back hair
    /// on their own layers and every layer moved by its depth. The standard
    /// `build` when the component is missing or anything fails.
    static func parallax(_ build: RigLayerBuild, _ prepared: PreparedPortableRig, parts: PartLayers?) -> RigLayerBuild {
        do {
            let source = build.cleanedSource ?? prepared.bitmap
            guard let result = try decomposer().parallax(
                build, source: source,
                subjectMask: build.cleanedSource == nil ? prepared.masks.extraction : nil,
                parts: parts,
                depth: depthEstimator(), isCancelled: { Task.isCancelled })
            else { return build }
            return result.build
        } catch {
            return build
        }
    }
}
