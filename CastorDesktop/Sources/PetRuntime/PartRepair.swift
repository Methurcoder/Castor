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

    /// The picture with the area a turning head reveals filled from the parts
    /// behind the head, or nil when there is nothing to repair.
    static func repairedSource(_ prepared: PreparedPortableRig, plan: PartPlan) throws -> Bitmap? {
        guard let mask = LayerFactory.occlusionRepairMask(source: prepared.bitmap, subjectMask: prepared.masks.extraction,
                                                          plan: plan, sharpenMaskEdges: !prepared.maskIsAuthoritative)
        else { return nil }
        let (repaired, _) = try decomposer().repairBacking(source: prepared.bitmap, repairMask: mask,
                                                           subjectMask: prepared.masks.extraction,
                                                           isCancelled: { Task.isCancelled })
        return repaired
    }
}
