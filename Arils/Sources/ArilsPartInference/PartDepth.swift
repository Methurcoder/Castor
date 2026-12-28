import ArilsCore
import ArilsInference
import Foundation

// How far back each part sits, for the 2.5D character. Two sources, the same
// answer shape:
// - `FixedPartDepth`: one depth per kind of part. Always available.
// - `PartDepthModel`: the optional depth component (a separate Setup download,
//   replaceable on its own), a network that gives every part a depth per pixel.
// `PartDepth.estimator(...)` picks the model when it is installed and loads,
// and the fixed depths otherwise, so a character can always be built.

/// Where a depth came from.
public enum PartDepthSource: String, Codable, Sendable {
    case fixed
    case model
}

/// Which depth to use. `.automatic` is the model when it is installed.
public enum PartDepthSelection: String, Codable, Sendable {
    case automatic
    case fixed
}

/// The depth of every part of one picture. 0 is nearest the viewer, 1 farthest.
public struct PartDepthMap: Sendable {
    public let source: PartDepthSource
    /// The parts with a depth (every part but the body pass's `head`).
    public let tags: [String]
    /// Each part's depth averaged over its own pixels; for the fixed source,
    /// the part's fixed depth.
    public let means: [String: Float]
    /// Per-pixel depths on the model's frame (`tags` order, `frameWidth *
    /// frameHeight` values each), or nil for the fixed source.
    public let planes: [[Float]]?
    public let frame: PartDepthFrame?

    /// The depth of `tag` at a canvas pixel: the model's nearest value there,
    /// or the part's mean outside the frame and for the fixed source. For a
    /// whole part, `canvasPlane` is smoother.
    public func depth(_ tag: String, canvasX: Double, canvasY: Double) -> Float? {
        guard let k = tags.firstIndex(of: tag) else { return nil }
        guard let planes, let frame, let (x, y) = frame.framePixel(canvasX: canvasX, canvasY: canvasY) else {
            return means[tag]
        }
        return planes[k][y * frame.width + x]
    }

    /// `tag`'s depth on the whole canvas (`canvasWidth * canvasHeight`): the
    /// fitted part of the model's frame scaled back bilinearly, as the lab's
    /// `igpu.py` `stage3` does; the fixed depth everywhere for the fixed source.
    public func canvasPlane(_ tag: String, canvasWidth: Int, canvasHeight: Int) -> [Float]? {
        guard let k = tags.firstIndex(of: tag) else { return nil }
        guard let planes, let frame else {
            return [Float](repeating: means[tag] ?? FixedPartDepth.unknownDepth, count: canvasWidth * canvasHeight)
        }
        var fitted = [Float](repeating: 0, count: frame.fittedWidth * frame.fittedHeight)
        for y in 0..<frame.fittedHeight {
            for x in 0..<frame.fittedWidth {
                fitted[y * frame.fittedWidth + x] = planes[k][(y + frame.offsetY) * frame.width + x + frame.offsetX]
            }
        }
        return PartResampler.resample(fitted, channels: 1, inWidth: frame.fittedWidth, inHeight: frame.fittedHeight,
                                      outWidth: canvasWidth, outHeight: canvasHeight, filter: .bilinear)
    }
}

/// The letterbox that fits the decomposition canvas into a network's input
/// (the body student's and the depth model's frame).
public struct PartDepthFrame: Sendable, Equatable {
    public let width: Int
    public let height: Int
    public let offsetX: Int
    public let offsetY: Int
    public let fittedWidth: Int
    public let fittedHeight: Int
    public let canvasWidth: Int
    public let canvasHeight: Int

    func framePixel(canvasX: Double, canvasY: Double) -> (Int, Int)? {
        let x = Int((canvasX + 0.5) * Double(fittedWidth) / Double(canvasWidth)) + offsetX
        let y = Int((canvasY + 0.5) * Double(fittedHeight) / Double(canvasHeight)) + offsetY
        guard x >= offsetX, y >= offsetY, x < offsetX + fittedWidth, y < offsetY + fittedHeight else { return nil }
        return (x, y)
    }
}

/// What the depth model reads, kept by `PartDecomposer.decompose(...,
/// keepsDepthInput: true)`: the picture letterboxed into the body student's
/// frame and every part's coarse alpha (before the refiner) in the same frame,
/// as the lab's `lab/depth_model/prep.py` builds its training inputs.
public struct PartDepthInput: Sendable {
    public let frame: PartDepthFrame
    /// The picture, straight RGBA 0...1, 4 planes.
    public let picture: [Float]
    /// Coarse alpha per part, `PartLayers.tags` order, rounded to 8 bits as in training.
    public let alphas: [[UInt8]]
}

public protocol PartDepthEstimating: Sendable {
    var source: PartDepthSource { get }
    func estimate(_ parts: PartLayers) throws -> PartDepthMap
}

public enum PartDepthError: Error, CustomStringConvertible {
    case noDepthInput
    case incompatible(String)
    case unexpectedOutput(String)

    public var description: String {
        switch self {
        case .noDepthInput: "The parts were split without keeping the depth model's input."
        case let .incompatible(reason): "depth.json does not fit the part models: \(reason)"
        case let .unexpectedOutput(name): "The depth model returned an unexpected \(name)."
        }
    }
}

// MARK: - Fixed

/// One depth per kind of part. The defaults are the lab's per-part medians of
/// See-through's depth over all 1,779 training pictures (`lab/depth_model`,
/// `baselines.npz`, 2026-12-12); the depth component can bring newer ones in
/// `depth.json` (`fixed`).
public struct FixedPartDepth: PartDepthEstimating {
    public static let defaults: [String: Float] = [
        "front hair": 0.1843, "back hair": 0.8784, "neck": 0.6980, "neckwear": 0.6706, "topwear": 0.7216,
        "handwear": 0.6157, "bottomwear": 0.7451, "legwear": 0.7686, "footwear": 0.7804, "tail": 0.9216,
        "wings": 0.9294, "objects": 0.8667, "headwear": 0.3765, "face": 0.5176, "irides": 0.3373,
        "eyebrow": 0.4627, "eyewhite": 0.4039, "eyelash": 0.3529, "eyewear": 0.4157, "ears": 0.4549,
        "earwear": 0.5216, "nose": 0.4706, "mouth": 0.5392,
    ]
    /// For a part with no fixed depth.
    public static let unknownDepth: Float = 0.6

    public let depths: [String: Float]
    public var source: PartDepthSource { .fixed }

    public init(depths: [String: Float] = FixedPartDepth.defaults) {
        self.depths = depths
    }

    public func estimate(_ parts: PartLayers) throws -> PartDepthMap {
        let tags = parts.tags.filter { $0 != PartModelDescription.headPartTag }
        var means: [String: Float] = [:]
        for tag in tags { means[tag] = depths[tag] ?? Self.unknownDepth }
        return PartDepthMap(source: .fixed, tags: tags, means: means, planes: nil, frame: nil)
    }
}

// MARK: - Model

/// `depth.json`: the depth model's input and output, written by
/// `Arils/Tools/PartDecomposerModels/export_depth.py`.
public struct PartDepthDescription: Codable, Equatable, Sendable {
    public var format: Int
    public var name: String
    public var version: String
    public var precision: String?
    /// Core ML model folder (`.mlmodelc`) for the Mac.
    public var model: String
    /// ONNX file for Windows.
    public var onnx: String?
    public var input: String
    public var output: String
    public var height: Int
    public var width: Int
    /// The alpha planes after the picture's 4, in this order: the part
    /// models' tags the network was trained on.
    public var inputTags: [String]
    /// The output planes, in this order.
    public var depthTags: [String]
    /// Per-part depths for the fixed source, measured with this model's teacher.
    public var fixed: [String: Float]?

    public func validate() throws {
        guard format == 1 else { throw PartModelDescription.DescriptionError.unsupported("depth format \(format)") }
        guard (16...2048).contains(height), (16...2048).contains(width), !inputTags.isEmpty, !depthTags.isEmpty,
              Set(inputTags).count == inputTags.count, Set(depthTags).count == depthTags.count,
              Set(depthTags).isSubset(of: Set(inputTags)) else {
            throw PartModelDescription.DescriptionError.unsupported("depth model shape")
        }
        for name in [model] + [onnx].compactMap({ $0 }) {
            guard !name.isEmpty, !name.contains("/"), !name.contains("\\"), !name.contains(".."), !name.contains(":") else {
                throw PartModelDescription.DescriptionError.unsupported("model file name")
            }
        }
        if let fixed, !fixed.values.allSatisfy({ $0.isFinite && (0...1).contains($0) }) {
            throw PartModelDescription.DescriptionError.unsupported("fixed depths")
        }
    }

    /// The depth model reads the part models' own outputs, so they must be
    /// the same parts, in the same order, on the same frame.
    public func checkCompatible(with parts: PartModelDescription) throws {
        guard inputTags == parts.tags else { throw PartDepthError.incompatible("the part names or their order differ") }
        guard height == parts.body.height, width == parts.body.width else {
            throw PartDepthError.incompatible("the frame is \(width)x\(height), the body student's \(parts.body.width)x\(parts.body.height)")
        }
    }
}

/// The optional depth component's network.
public struct PartDepthModel: PartDepthEstimating, @unchecked Sendable {
    public let description: PartDepthDescription
    private let model: any InferenceModel
    /// Rust for `partDepth` when enabled; otherwise Swift.
    public let backend: CoreBackend
    public var source: PartDepthSource { .model }

    /// Fails when the depth model was made for other part models.
    public init(description: PartDepthDescription, model: any InferenceModel, parts: PartModelDescription,
                backend: CoreBackend = .automatic) throws {
        try description.validate()
        try description.checkCompatible(with: parts)
        self.description = description
        self.model = model
        self.backend = backend
    }

    public func estimate(_ parts: PartLayers) throws -> PartDepthMap {
        guard let input = parts.depthInput else { throw PartDepthError.noDepthInput }
        let d = description
        let plane = d.width * d.height
        guard input.frame.width == d.width, input.frame.height == d.height, input.alphas.count == d.inputTags.count,
              input.picture.count == 4 * plane else {
            throw PartDepthError.incompatible("the parts were split on another frame")
        }
        #if CASTOR_RUST_CORE
        if backend.runsRust(.partDepth) {
            do {
                let map = try Self.rustEstimate(description: d, model: model, input: input)
                RustCoreActivity.recordRust(.partDepth)
                return map
            } catch PartRustFailure.failed {
                RustCoreActivity.recordFallback(.partDepth)
            }
            // Rust failed part-way: restart the whole estimate in Swift.
            return try estimateInSwift(parts)
        }
        #endif
        return try estimateInSwift(parts)
    }

    /// The original Swift implementation, unchanged.
    private func estimateInSwift(_ parts: PartLayers) throws -> PartDepthMap {
        guard let input = parts.depthInput else { throw PartDepthError.noDepthInput }
        let d = description
        let plane = d.width * d.height
        guard input.frame.width == d.width, input.frame.height == d.height, input.alphas.count == d.inputTags.count,
              input.picture.count == 4 * plane else {
            throw PartDepthError.incompatible("the parts were split on another frame")
        }
        var values = input.picture
        values.reserveCapacity((4 + d.inputTags.count) * plane)
        for alpha in input.alphas { values += alpha.map { Float($0) / 255 } }
        let result = try model.run([d.input: InferenceTensor(shape: [1, 4 + d.inputTags.count, d.height, d.width],
                                                              values: values)], outputs: [d.output])
        guard let tensor = result[d.output], tensor.values.count == d.depthTags.count * plane else {
            throw PartDepthError.unexpectedOutput("\(d.output) size")
        }
        var planes: [[Float]] = []
        var means: [String: Float] = [:]
        for (k, tag) in d.depthTags.enumerated() {
            let depth = Array(tensor.values[(k * plane)..<((k + 1) * plane)])
            planes.append(depth)
            // The part's own pixels weight its mean; a part the picture lacks
            // gets the fixed depth.
            let alpha = input.alphas[d.inputTags.firstIndex(of: tag)!]
            var sum: Float = 0, weight: Float = 0
            for i in 0..<plane where alpha[i] > 127 { sum += depth[i]; weight += 1 }
            means[tag] = weight > 0 ? sum / weight
                : (d.fixed?[tag] ?? FixedPartDepth.defaults[tag] ?? FixedPartDepth.unknownDepth)
        }
        return PartDepthMap(source: .model, tags: d.depthTags, means: means, planes: planes, frame: input.frame)
    }
}

// MARK: - Choosing

public enum PartDepth {
    /// The depth to use: the installed model unless `selection` is `.fixed`
    /// or the model cannot be loaded (`loadModel` returns nil or throws), in
    /// which case the fixed depths (the component's own, when it has them).
    public static func estimator(selection: PartDepthSelection = .automatic, files: PartDepthFiles?,
                                 loadModel: (PartDepthFiles) throws -> PartDepthModel?) -> any PartDepthEstimating {
        let fixed = files?.description.fixed.map { FixedPartDepth(depths: FixedPartDepth.defaults.merging($0) { $1 }) }
            ?? FixedPartDepth()
        guard selection == .automatic, let files, let model = try? loadModel(files) else { return fixed }
        return model
    }
}

// MARK: - Files

/// The depth component's files: `depth.json` and the network (`.mlmodelc` on
/// the Mac, `.onnx` on Windows). Castor Setup installs them as the optional
/// Depth component (`CastorDepth-<version>`), separately from the part models
/// so either can be replaced alone; a developer points `CASTOR_DEPTH_MODEL` at
/// an export folder.
public struct PartDepthFiles: Sendable {
    public static let environmentKey = "CASTOR_DEPTH_MODEL"
    public static let componentFolder = "Depth"
    public static let packagePrefix = "CastorDepth-"
    public static let modelsFolder = "CastorDepth"
    public static let descriptionFile = "depth.json"

    static let location = OptionalComponentLocation(environmentKey: environmentKey, componentFolder: componentFolder,
                                                    packagePrefix: packagePrefix, modelsFolder: modelsFolder)

    public let directory: URL
    public let description: PartDepthDescription

    public init(directory: URL, backend: CoreBackend = .automatic) throws {
        #if CASTOR_RUST_CORE
        if backend.runsRust(.modelFiles) {
            if rustPhase5ShouldFail(.modelFiles) {
                RustCoreActivity.recordFallback(.modelFiles)
            } else {
                switch Phase5ModelFilesRust.validate(kind: 1, directory: directory.path) {
                case .valid:
                    let description = try Self.loadDescriptionSwift(directory)
                    self.directory = directory
                    self.description = description
                    RustCoreActivity.recordRust(.modelFiles)
                    return
                case .invalid(let reason):
                    throw PartModelDescription.DescriptionError.unsupported(reason)
                case .delegate:
                    break
                case .kernelFailure:
                    RustCoreActivity.recordFallback(.modelFiles)
                }
            }
        }
        #endif
        self.directory = directory
        self.description = try Self.loadDescriptionSwift(directory)
    }

    static func loadDescriptionSwift(_ directory: URL) throws -> PartDepthDescription {
        let file = directory.appendingPathComponent(Self.descriptionFile)
        let size = (try? FileManager.default.attributesOfItem(atPath: file.path)[.size] as? NSNumber)?.intValue ?? 0
        guard size > 0, size <= 1_048_576 else {
            throw PartModelDescription.DescriptionError.unsupported("depth.json missing or oversized")
        }
        let description = try JSONDecoder().decode(PartDepthDescription.self, from: Data(contentsOf: file))
        try description.validate()
        return description
    }

    public func url(_ name: String) -> URL { directory.appendingPathComponent(name) }

    public var coreMLModel: URL? {
        let url = url(description.model)
        return FileManager.default.fileExists(atPath: url.path) ? url : nil
    }

    public var onnxModel: URL? {
        guard let name = description.onnx else { return nil }
        let url = url(name)
        return FileManager.default.fileExists(atPath: url.path) ? url : nil
    }

    public static func componentRoot(environment: [String: String] = ProcessInfo.processInfo.environment) -> URL? {
        location.componentRoot(environment: environment)
    }

    public static func installedComponent(root: URL) -> URL? {
        location.installedComponent(root: root)
    }

    public static func searchDirectories(environment: [String: String] = ProcessInfo.processInfo.environment) -> [URL] {
        location.searchDirectories(environment: environment)
    }

    /// The first folder with a readable `depth.json` and the model for `runtime`, or nil.
    public static func locate(runtime: PartModelFiles.Runtime = .platformDefault,
                              environment: [String: String] = ProcessInfo.processInfo.environment,
                              backend: CoreBackend = .automatic) -> PartDepthFiles? {
        locate(candidates: searchDirectories(environment: environment), runtime: runtime, backend: backend)
    }

    static func locate(candidates: [URL], runtime: PartModelFiles.Runtime,
                       backend: CoreBackend = .automatic) -> PartDepthFiles? {
        #if CASTOR_RUST_CORE
        if backend.runsRust(.modelFiles) {
            if rustPhase5ShouldFail(.modelFiles) {
                RustCoreActivity.recordFallback(.modelFiles)
            } else {
                let code: UInt8 = switch runtime { case .coreML: 0; case .onnx: 1 }
                switch Phase5ModelFilesRust.locate(kind: 1, candidates: candidates.map(\.path), runtime: code) {
                case .found(let index):
                    if let files = try? PartDepthFiles(directory: candidates[index], backend: .swift) {
                        RustCoreActivity.recordRust(.modelFiles)
                        return files
                    }
                    RustCoreActivity.recordRust(.modelFiles)
                    return locateSwift(candidates: candidates, runtime: runtime)
                case .none:
                    RustCoreActivity.recordRust(.modelFiles)
                    return nil
                case .kernelFailure:
                    RustCoreActivity.recordFallback(.modelFiles)
                }
            }
        }
        #endif
        return locateSwift(candidates: candidates, runtime: runtime)
    }

    private static func locateSwift(candidates: [URL], runtime: PartModelFiles.Runtime) -> PartDepthFiles? {
        for directory in candidates {
            guard let files = try? PartDepthFiles(directory: directory, backend: .swift) else { continue }
            switch runtime {
            case .coreML: if files.coreMLModel != nil { return files }
            case .onnx: if files.onnxModel != nil { return files }
            }
        }
        return nil
    }
}
