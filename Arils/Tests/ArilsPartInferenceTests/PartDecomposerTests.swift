import ArilsInference
import ArilsRigPortable
import Foundation
import Testing
@testable import ArilsPartInference

/// A stand-in network: every part is the input colour, with alpha from a
/// fixed band per part, so the plumbing (shapes, letterbox, head crop,
/// tiles, mapping) can be checked without the real weights.
private final class FakeStudent: InferenceModel, @unchecked Sendable {
    let parts: Int
    init(parts: Int) { self.parts = parts }
    func run(_ inputs: [String: InferenceTensor], outputs: [String]) throws -> [String: InferenceTensor] {
        let input = inputs.values.first!
        let h = input.shape[2], w = input.shape[3], plane = h * w
        var values = [Float](repeating: 0, count: parts * 4 * plane)
        for k in 0..<parts {
            for i in 0..<plane {
                let y = i / w
                let inBand = y * parts / h == k || k == 2   // part 2 ('head' in the body pass) covers everything
                for c in 0..<3 { values[(k * 4 + c) * plane + i] = input.values[c * plane + i] }
                values[(k * 4 + 3) * plane + i] = inBand ? input.values[3 * plane + i] : 0
            }
        }
        return [outputs[0]: InferenceTensor(shape: [1, parts * 4, h, w], values: values)]
    }
}

/// Returns the coarse RGBA channels (4...7) unchanged.
private final class PassThroughRefiner: InferenceModel, @unchecked Sendable {
    nonisolated(unsafe) var calls = 0
    func run(_ inputs: [String: InferenceTensor], outputs: [String]) throws -> [String: InferenceTensor] {
        calls += 1
        let input = inputs.values.first!
        let plane = input.shape[2] * input.shape[3]
        return [outputs[0]: InferenceTensor(shape: [1, 4, input.shape[2], input.shape[3]],
                                            values: Array(input.values[(4 * plane)..<(8 * plane)]))]
    }
}

private func description() -> PartModelDescription {
    let body = ["front hair", "back hair", "head", "neck", "neckwear", "topwear", "handwear",
                "bottomwear", "legwear", "footwear", "tail", "wings", "objects"]
    let head = ["headwear", "face", "irides", "eyebrow", "eyewhite", "eyelash", "eyewear", "ears",
                "earwear", "nose", "mouth"]
    let order = ["wings", "back hair", "tail", "legwear", "footwear", "bottomwear", "topwear", "neck",
                 "neckwear", "handwear", "head", "ears", "earwear", "face", "nose", "mouth", "eyewhite",
                 "irides", "eyelash", "eyebrow", "eyewear", "front hair", "headwear", "objects"]
    return PartModelDescription(
        format: 1, name: "test", version: "0", precision: "fp32", canvasLongSide: 256, canvasMultiple: 64,
        body: .init(model: "b.mlmodelc", onnx: "b.onnx", input: "src", output: "layers", height: 96, width: 48,
                    tags: body, cropThreshold: 15 / 255),
        head: .init(model: "h.mlmodelc", onnx: "h.onnx", input: "src", output: "layers", height: 48, width: 48,
                    tags: head, cropThreshold: nil),
        refiner: .init(model: "r.mlmodelc", onnx: "r.onnx", input: "tile_in", output: "rgba_out", tile: 64,
                       overlap: 8, factor: 4, cull: 0.005),
        drawOrder: order)
}

/// A 120×200 picture: a coloured figure in the middle, transparent around it.
private func picture() -> (rgba: [UInt8], width: Int, height: Int) {
    let width = 120, height = 200
    var rgba = [UInt8](repeating: 0, count: width * height * 4)
    for y in 20..<190 {
        for x in 30..<90 {
            let i = (y * width + x) * 4
            rgba[i] = UInt8(x * 2); rgba[i + 1] = UInt8(y); rgba[i + 2] = 200; rgba[i + 3] = 255
        }
    }
    return (rgba, width, height)
}

@Test func resamplingMatchesPillow() {
    // Values from Pillow 13 (`Image.fromarray(..., "F").resize`).
    func close(_ a: [Float], _ b: [Float]) -> Bool { zip(a, b).allSatisfy { abs($0 - $1) < 1e-4 } }
    #expect(close(PartResampler.resample([0, 2, 4, 6], channels: 1, inWidth: 4, inHeight: 1, outWidth: 2, outHeight: 1,
                                         filter: .bilinear), [1.4285715, 4.571429]))
    #expect(close(PartResampler.resample([0, 10, 20, 30, 40], channels: 1, inWidth: 5, inHeight: 1, outWidth: 3,
                                         outHeight: 1, filter: .lanczos), [3.2159863, 20, 36.78401]))
    #expect(close(PartResampler.resample([0, 10, 20], channels: 1, inWidth: 3, inHeight: 1, outWidth: 5, outHeight: 1,
                                         filter: .bilinear), [0, 4, 10, 16, 20]))
    #expect(PartResampler.resample([0, 2, 4, 6], channels: 1, inWidth: 4, inHeight: 1, outWidth: 2, outHeight: 1,
                                   filter: .box) == [1, 5])
}

@Test func tilesCoverTheLengthWithTheLabsPositions() {
    #expect(PartDecomposer.tilePositions(200, tile: 256, overlap: 32) == [0])
    #expect(PartDecomposer.tilePositions(704, tile: 256, overlap: 32) == [0, 224, 448])
    #expect(PartDecomposer.tilePositions(1024, tile: 256, overlap: 32) == [0, 224, 448, 672, 768])
    let f = PartDecomposer.feather(tile: 8, overlap: 2, top: true, bottom: false, left: true, right: true)
    #expect(abs(f[7 * 8 + 3] - 1.0 / 3) < 1e-6 && f[0] == 1)
}

@Test func canvasFollowsTheSubjectBox() throws {
    let p = picture()
    let (_, mapping) = try PartDecomposer.canvas(rgba: p.rgba, width: p.width, height: p.height, longSide: 256, multiple: 64)
    // Box 30..<90 × 20..<190 plus int(0.02 * 200) = 4 px.
    #expect(mapping.cropX == 26 && mapping.cropY == 16)
    #expect(mapping.canvasHeight == 256 && mapping.canvasWidth % 64 == 0)
    // The padded box's top-left pixel lands on the canvas's top-left pixel.
    let corner = mapping.canvasPoint(sourceX: mapping.cropX - mapping.padX, sourceY: mapping.cropY - mapping.padY)
    #expect(abs(corner.x) < 1 && abs(corner.y) < 1)
    let far = mapping.canvasPoint(sourceX: mapping.cropX - mapping.padX + mapping.paddedWidth - 1,
                                  sourceY: mapping.cropY - mapping.padY + mapping.paddedHeight - 1)
    #expect(abs(far.x - Double(mapping.canvasWidth - 1)) < 1 && abs(far.y - Double(mapping.canvasHeight - 1)) < 1)
}

@Test func decomposesIntoEveryPartAndRepairsOnlyMaskedPixels() throws {
    let refiner = PassThroughRefiner()
    let d = description()
    let decomposer = try PartDecomposer(description: d, body: FakeStudent(parts: 13), head: FakeStudent(parts: 11),
                                        refiner: refiner)
    let p = picture()
    let parts = try decomposer.decompose(rgba: p.rgba, width: p.width, height: p.height)
    #expect(parts.tags.count == 24 && parts.layers.count == 24)
    #expect(parts.layers.allSatisfy { $0.count == parts.width * parts.height * 4 })
    #expect(parts.headBox != nil)
    #expect(refiner.calls > 0)
    // Visible colour comes from the picture: the front-most covering part
    // keeps the source colour where it is opaque.
    let neck = parts.layer("neck")!
    let visible = (0..<(parts.width * parts.height)).filter { neck[$0 * 4 + 3] > 250 }
    #expect(!visible.isEmpty)

    var source = Bitmap(width: p.width, height: p.height)
    for i in 0..<(p.width * p.height) { for c in 0..<4 { source.pixels[i * 4 + c] = p.rgba[i * 4 + c] } }
    var mask = Bitmap(width: p.width, height: p.height)
    for y in 60..<80 { for x in 40..<80 { let i = (y * p.width + x) * 4; for c in 0..<4 { mask.pixels[i + c] = 255 } } }
    let repaired = PartDecomposer.repaired(source: source, repairMask: mask, parts: parts, backing: decomposer.backingTags)
    #expect(repaired.width == p.width && repaired.height == p.height)
    for y in 0..<p.height {
        for x in 0..<p.width where mask.pixels[(y * p.width + x) * 4] < 128 {
            let i = (y * p.width + x) * 4
            #expect(repaired.pixels[i + 3] == 255)
            if source.pixels[i + 3] == 255 {
                #expect(repaired.pixels[i] == source.pixels[i] && repaired.pixels[i + 2] == source.pixels[i + 2])
            }
        }
    }
}

@Test func descriptionRejectsPathsInModelNames() {
    var d = description()
    d.refiner.model = "../escape.mlmodelc"
    #expect(throws: (any Error).self) { try d.validate() }
}

@Test func eightBitResamplingRunsThePassesInPillowsOrder() {
    // 6x12 -> 4x3: the height shrinks by more than twice the width, so Pillow
    // runs the vertical pass first; with 8-bit clamping between passes the
    // order changes the result. Expected values from Pillow 13
    // (`Image.fromarray(a).resize((4, 3), Image.LANCZOS)`).
    let source: [Float] = [255, 255, 0, 255, 0, 255, 255, 0, 255, 0, 255, 0, 255, 255, 0, 255, 0, 255, 255, 0, 255, 0,
                           255, 0, 255, 255, 0, 255, 0, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 255, 0, 255, 0, 255, 0,
                           255, 255, 0, 255, 0, 255, 255, 0, 255, 0, 255, 0, 255, 255, 0, 255, 0, 255, 255, 0, 255, 0,
                           255, 0]
    let result = PartResampler.resample(source, channels: 1, inWidth: 6, inHeight: 12, outWidth: 4, outHeight: 3,
                                        filter: .lanczos, eightBit: true)
    #expect(result == [218, 117, 127, 130, 112, 62, 68, 67, 202, 117, 129, 122])
}

@Test func headCropClampsRoundedFittedEdgesToTheCanvas() {
    // 960x1024 canvas fitted into 192x384 at 0.2: the rounded fitted height is
    // 205 rows, so a head covering its bottom rows asks for y+h = 1025 > 1024.
    let vertical = PartDecomposer.headCropRule(imageWidth: 960, imageHeight: 1024,
                                               x: 400, y: 25, w: 160, h: 1000)
    #expect(vertical.0 == 368 && vertical.1 == 25 && vertical.2 == 592 && vertical.3 == 1024)
    // Same for a head wider than half the frame reaching the right edge.
    let horizontal = PartDecomposer.headCropRule(imageWidth: 960, imageHeight: 1024,
                                                 x: 500, y: 10, w: 600, h: 20)
    #expect(horizontal.0 == 500 && horizontal.1 == 6 && horizontal.2 == 960 && horizontal.3 == 34)
    // Small heads still get the original one-fifth padding, clamped to the canvas.
    let small = PartDecomposer.headCropRule(imageWidth: 100, imageHeight: 100, x: 1, y: 2, w: 10, h: 20)
    #expect(small.0 == 0 && small.1 == 0 && small.2 == 12 && small.3 == 24)
}

/// Mimics the body student output that used to send the head crop past the
/// rounded fitted frame: the head part appears at the top and bottom rows of
/// a 205-row fitted frame inside a 960x1024 canvas.
private final class EdgeHeadBodyStudent: InferenceModel, @unchecked Sendable {
    func run(_ inputs: [String: InferenceTensor], outputs: [String]) throws -> [String: InferenceTensor] {
        let input = inputs.values.first!
        let h = input.shape[2], w = input.shape[3], plane = h * w
        var values = [Float](repeating: 0, count: 13 * 4 * plane)
        let offsetY = 89
        for row in [0, 1, 2, 3, 200, 201, 202, 203, 204] {
            let y = offsetY + row
            guard y < h else { continue }
            for x in 80..<112 where x < w {
                values[(2 * 4 + 3) * plane + y * w + x] = 1
            }
        }
        return [outputs[0]: InferenceTensor(shape: [1, 13 * 4, h, w], values: values)]
    }
}

@Test func decomposeClampsAHeadAtTheRoundedFittedBottomEdge() throws {
    let bodyTags = ["front hair", "back hair", "head", "neck", "neckwear", "topwear", "handwear",
                    "bottomwear", "legwear", "footwear", "tail", "wings", "objects"]
    let headTags = ["headwear", "face", "irides", "eyebrow", "eyewhite", "eyelash", "eyewear", "ears",
                    "earwear", "nose", "mouth"]
    let order = ["wings", "back hair", "tail", "legwear", "footwear", "bottomwear", "topwear", "neck",
                 "neckwear", "handwear", "head", "ears", "earwear", "face", "nose", "mouth", "eyewhite",
                 "irides", "eyelash", "eyebrow", "eyewear", "front hair", "headwear", "objects"]
    let edgeDescription = PartModelDescription(
        format: 1, name: "edge", version: "0", precision: "fp32", canvasLongSide: 1024, canvasMultiple: 64,
        body: .init(model: "b.mlmodelc", onnx: "b.onnx", input: "src", output: "layers", height: 384, width: 192,
                    tags: bodyTags, cropThreshold: 15 / 255),
        head: .init(model: "h.mlmodelc", onnx: "h.onnx", input: "src", output: "layers", height: 192, width: 192,
                    tags: headTags, cropThreshold: nil),
        refiner: .init(model: "r.mlmodelc", onnx: "r.onnx", input: "tile_in", output: "rgba_out", tile: 64,
                       overlap: 8, factor: 4, cull: 0.005),
        drawOrder: order
    )
    let decomposer = try PartDecomposer(description: edgeDescription, body: EdgeHeadBodyStudent(),
                                        head: FakeStudent(parts: 11), refiner: PassThroughRefiner())
    let width = 900, height = 1000
    let rgba = [UInt8](repeating: 255, count: width * height * 4)
    let parts = try decomposer.decompose(rgba: rgba, width: width, height: height)
    #expect(parts.width == 960 && parts.height == 1024)
    let box = try #require(parts.headBox)
    #expect(box[1] >= 0 && box[3] <= 1024 && box[0] >= 0 && box[2] <= 960)
}
