import ArilsInference
@testable import ArilsPartInference
import Foundation
import Testing

/// Returns depth = the k-th input alpha plane for the k-th output, so the
/// test can see which planes went where.
private final class EchoDepthModel: InferenceModel {
    let description: PartDepthDescription
    init(description: PartDepthDescription) { self.description = description }
    func run(_ inputs: [String: InferenceTensor], outputs: [String]) throws -> [String: InferenceTensor] {
        let x = inputs[description.input]!
        let plane = description.width * description.height
        var values: [Float] = []
        for tag in description.depthTags {
            let k = 4 + description.inputTags.firstIndex(of: tag)!
            values += x.values[(k * plane)..<((k + 1) * plane)]
        }
        return [description.output: InferenceTensor(shape: [1, description.depthTags.count, description.height,
                                                            description.width], values: values)]
    }
}

private func partsDescription() -> PartModelDescription {
    func student(_ tags: [String], _ h: Int, _ w: Int) -> PartModelDescription.Student {
        .init(model: "a.mlmodelc", onnx: "a.onnx", input: "src", output: "layers", height: h, width: w, tags: tags,
              cropThreshold: nil)
    }
    return PartModelDescription(
        format: 1, name: "CastorSeeThrough", version: "t", precision: nil, canvasLongSide: 1024, canvasMultiple: 64,
        body: student(["back hair", "head", "topwear"], 32, 16), head: student(["face"], 16, 16),
        refiner: .init(model: "r.mlmodelc", onnx: nil, input: "tile_in", output: "rgba_out", tile: 256, overlap: 32,
                       factor: 4, cull: 0.005),
        drawOrder: ["back hair", "topwear", "head", "face"])
}

private func depthDescription(tags: [String] = ["back hair", "head", "topwear", "face"], height: Int = 32,
                              width: Int = 16) -> PartDepthDescription {
    PartDepthDescription(format: 1, name: "CastorDepth", version: "t", precision: nil, model: "PartsDepth.mlmodelc",
                         onnx: "PartsDepth.onnx", input: "x", output: "depth", height: height, width: width,
                         inputTags: tags, depthTags: tags.filter { $0 != "head" }, fixed: ["face": 0.25])
}

private func layers(withDepthInput: Bool) -> PartLayers {
    let tags = ["back hair", "head", "topwear", "face"]
    var parts = PartLayers(tags: tags, width: 16, height: 32, layers: tags.map { _ in [UInt8](repeating: 0, count: 2048) },
                           canvas: [UInt8](repeating: 0, count: 2048),
                           mapping: PartCanvasMapping(sourceWidth: 16, sourceHeight: 32, cropX: 0, cropY: 0, padX: 0,
                                                      padY: 0, paddedWidth: 16, paddedHeight: 32, canvasWidth: 16,
                                                      canvasHeight: 32),
                           headBox: nil, timings: [:])
    if withDepthInput {
        // back hair covers the top half at 200, topwear the bottom half at 100, face is absent.
        var alphas = tags.map { _ in [UInt8](repeating: 0, count: 512) }
        for i in 0..<256 { alphas[0][i] = 200 }
        for i in 256..<512 { alphas[2][i] = 100 }
        parts.depthInput = PartDepthInput(
            frame: PartDepthFrame(width: 16, height: 32, offsetX: 0, offsetY: 0, fittedWidth: 16, fittedHeight: 32,
                                  canvasWidth: 16, canvasHeight: 32),
            picture: [Float](repeating: 0.5, count: 4 * 512), alphas: alphas)
    }
    return parts
}

@Test func fixedDepthCoversEveryPartButTheBodyHead() throws {
    let map = try FixedPartDepth().estimate(layers(withDepthInput: false))
    #expect(map.source == .fixed && map.planes == nil)
    #expect(map.tags == ["back hair", "topwear", "face"])
    #expect(map.means["back hair"] == FixedPartDepth.defaults["back hair"])
    #expect(map.depth("face", canvasX: 1, canvasY: 1) == FixedPartDepth.defaults["face"])
    // Hair behind the face, the face behind the front hair.
    let d = FixedPartDepth.defaults
    #expect(d["back hair"]! > d["face"]! && d["face"]! > d["front hair"]!)
}

@Test func depthModelReadsThePartsAlphasAndAveragesOverEachPart() throws {
    let description = depthDescription()
    let model = try PartDepthModel(description: description, model: EchoDepthModel(description: description),
                                   parts: partsDescription())
    let map = try model.estimate(layers(withDepthInput: true))
    #expect(map.source == .model && map.tags == ["back hair", "topwear", "face"])
    #expect(abs(map.means["back hair"]! - 200 / 255) < 1e-5)
    // topwear's alpha (100) never passes one half: no pixels of its own, so the fixed depth.
    #expect(map.means["topwear"] == FixedPartDepth.defaults["topwear"])
    // face is absent: the component's own fixed depth.
    #expect(map.means["face"] == 0.25)
    #expect(abs(map.depth("back hair", canvasX: 1, canvasY: 1)! - 200 / 255) < 1e-5)
    #expect(map.depth("back hair", canvasX: 1, canvasY: 24) == 0)
}

@Test func depthModelRefusesOtherPartModels() {
    let reordered = depthDescription(tags: ["head", "back hair", "topwear", "face"])
    #expect(throws: PartDepthError.self) {
        try PartDepthModel(description: reordered, model: EchoDepthModel(description: reordered), parts: partsDescription())
    }
    let otherFrame = depthDescription(height: 64)
    #expect(throws: PartDepthError.self) {
        try PartDepthModel(description: otherFrame, model: EchoDepthModel(description: otherFrame), parts: partsDescription())
    }
}

@Test func depthNeedsTheKeptInput() throws {
    let description = depthDescription()
    let model = try PartDepthModel(description: description, model: EchoDepthModel(description: description),
                                   parts: partsDescription())
    #expect(throws: PartDepthError.self) { try model.estimate(layers(withDepthInput: false)) }
}

@Test func choosingFallsBackToFixedDepths() throws {
    let description = depthDescription()
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: folder) }
    try JSONEncoder().encode(description).write(to: folder.appendingPathComponent("depth.json"))
    let files = try PartDepthFiles(directory: folder)
    let load: (PartDepthFiles) throws -> PartDepthModel? = { files in
        try PartDepthModel(description: files.description, model: EchoDepthModel(description: files.description),
                           parts: partsDescription())
    }
    #expect(PartDepth.estimator(files: files, loadModel: load).source == .model)
    #expect(PartDepth.estimator(selection: .fixed, files: files, loadModel: load).source == .fixed)
    #expect(PartDepth.estimator(files: nil, loadModel: load).source == .fixed)
    #expect(PartDepth.estimator(files: files) { _ in nil }.source == .fixed)
    #expect(PartDepth.estimator(files: files) { _ in throw PartDepthError.noDepthInput }.source == .fixed)
    // The component's own fixed depths win over the built-in ones.
    let fixed = try PartDepth.estimator(selection: .fixed, files: files, loadModel: load).estimate(layers(withDepthInput: false))
    #expect(fixed.means["face"] == 0.25)
}

@Test func depthFilesAreFoundFromSetupsReceipt() throws {
    let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: root) }
    let receipt = root.appendingPathComponent(".CastorInstaller")
    try FileManager.default.createDirectory(at: receipt, withIntermediateDirectories: true)
    try Data(#"{"folder":"CastorDepth-v1-macos_arm64"}"#.utf8).write(to: receipt.appendingPathComponent("CurrentInstall.json"))
    #expect(PartDepthFiles.installedComponent(root: root)?.lastPathComponent == "CastorDepth-v1-macos_arm64")
    try Data(#"{"folder":"CastorSeeThrough-v1-macos_arm64"}"#.utf8).write(to: receipt.appendingPathComponent("CurrentInstall.json"))
    #expect(PartDepthFiles.installedComponent(root: root) == nil)
}
