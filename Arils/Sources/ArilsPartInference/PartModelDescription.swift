import Foundation

/// `parts.json`: what the part decomposer's three networks take and give,
/// written by `Arils/Tools/PartDecomposerModels/export_coreml.py`.
public struct PartModelDescription: Codable, Equatable, Sendable {
    public struct Student: Codable, Equatable, Sendable {
        /// Core ML model folder (`.mlmodelc`) for the Mac.
        public var model: String
        /// ONNX file for Windows (same input/output names and shapes).
        public var onnx: String?
        public var input: String
        public var output: String
        public var height: Int
        public var width: Int
        public var tags: [String]
        /// Alpha above which the body pass's `head` part marks the head box.
        public var cropThreshold: Float?
    }

    public struct Refiner: Codable, Equatable, Sendable {
        public var model: String
        public var onnx: String?
        public var input: String
        public var output: String
        public var tile: Int
        public var overlap: Int
        public var factor: Float
        public var cull: Float
    }

    public var format: Int
    public var name: String
    public var version: String
    public var precision: String?
    public var canvasLongSide: Int
    public var canvasMultiple: Int
    public var body: Student
    public var head: Student
    public var refiner: Refiner
    /// Every part, back to front.
    public var drawOrder: [String]

    public enum DescriptionError: Error, CustomStringConvertible {
        case unsupported(String)

        public var description: String {
            switch self {
            case let .unsupported(reason): "parts.json: \(reason)"
            }
        }
    }

    public static let headPartTag = "head"
    public static let facePartTag = "face"

    /// Parts that move with the head. Everything else is drawn behind it, so
    /// those parts are what a turning head reveals.
    public static let headParts: Set<String> = [
        "front hair", "head", "headwear", "face", "irides", "eyebrow", "eyewhite",
        "eyelash", "eyewear", "ears", "earwear", "nose", "mouth",
    ]

    public var tags: [String] { body.tags + head.tags }

    public func validate() throws {
        guard format == 1 else { throw DescriptionError.unsupported("format \(format)") }
        guard (256...4096).contains(canvasLongSide), (1...256).contains(canvasMultiple) else {
            throw DescriptionError.unsupported("canvas size")
        }
        for student in [body, head] {
            guard (16...2048).contains(student.height), (16...2048).contains(student.width), !student.tags.isEmpty else {
                throw DescriptionError.unsupported("student size")
            }
        }
        guard body.tags.contains(Self.headPartTag) else { throw DescriptionError.unsupported("no head part in the body pass") }
        guard refiner.tile >= 16, refiner.tile <= 1024, refiner.overlap >= 1, refiner.overlap * 2 < refiner.tile,
              refiner.factor.isFinite, refiner.factor >= 1, refiner.cull.isFinite else {
            throw DescriptionError.unsupported("refiner tiles")
        }
        guard Set(tags).count == tags.count else { throw DescriptionError.unsupported("repeated part names") }
        guard Set(drawOrder).count == drawOrder.count, Set(drawOrder).isSubset(of: Set(tags)) else {
            throw DescriptionError.unsupported("draw order")
        }
        for name in [body.model, head.model, refiner.model] + [body.onnx, head.onnx, refiner.onnx].compactMap({ $0 }) {
            guard !name.isEmpty, !name.contains("/"), !name.contains("\\"), !name.contains(".."), !name.contains(":") else {
                throw DescriptionError.unsupported("model file name")
            }
        }
    }
}
