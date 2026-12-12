// Developer check for the part decomposer: one picture in, the 24 part PNGs out.
//
//     swift run -c release arils-parts MODELS_DIR PICTURE.png OUT_DIR [--repeat N] [--repair]
//                                      [--depth DEPTH_DIR | --fixed-depth]
//
// MODELS_DIR is an export of Arils/Tools/PartDecomposerModels/export_coreml.py.
// The picture should be a cut-out (transparent background), as in the lab.
// Writes OUT_DIR/<part>.png on the canvas, src_img.png and parts.json (timings,
// canvas mapping, head box). With --repair it also writes repair.png: the
// picture with the head's box repaired from the parts behind the head (what
// a turning head would reveal), as Castor's hidden-region repair does it.
// --depth runs the depth component in DEPTH_DIR (export_depth.py) and writes
// depth/<part>.png on its frame (0 = near = black), depth_canvas/<part>.png on
// the canvas and the alphas it read as depth_input/<part>.png; --fixed-depth uses the fixed depths.
// Either adds each part's mean depth to parts.json.
// Nothing leaves this machine.
#if canImport(CoreML) && canImport(ImageIO)
import ArilsPartInference
import ArilsRigPortable
import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data((message + "\n").utf8))
    exit(1)
}

func loadStraightRGBA(_ url: URL) -> (pixels: [UInt8], width: Int, height: Int) {
    guard let source = CGImageSourceCreateWithURL(url as CFURL, nil),
          let image = CGImageSourceCreateImageAtIndex(source, 0, nil) else { fail("cannot read \(url.path)") }
    let width = image.width, height = image.height
    var premultiplied = [UInt8](repeating: 0, count: width * height * 4)
    let space = CGColorSpace(name: CGColorSpace.sRGB)!
    premultiplied.withUnsafeMutableBytes { buffer in
        let context = CGContext(data: buffer.baseAddress, width: width, height: height, bitsPerComponent: 8,
                                bytesPerRow: width * 4, space: space,
                                bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
        context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
    }
    var straight = premultiplied
    for i in 0..<(width * height) {
        let a = Int(premultiplied[i * 4 + 3])
        for c in 0..<3 {
            straight[i * 4 + c] = UInt8(a == 0 ? 0 : min(255, (Int(premultiplied[i * 4 + c]) * 255 + a / 2) / a))
        }
    }
    return (straight, width, height)
}

func writePNG(_ straight: [UInt8], width: Int, height: Int, to url: URL) {
    // CGImage needs premultiplied (or non-premultiplied "last") data; keep it straight.
    let space = CGColorSpace(name: CGColorSpace.sRGB)!
    guard let provider = CGDataProvider(data: Data(straight) as CFData),
          let image = CGImage(width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32,
                              bytesPerRow: width * 4, space: space,
                              bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.last.rawValue),
                              provider: provider, decode: nil, shouldInterpolate: false, intent: .defaultIntent),
          let destination = CGImageDestinationCreateWithURL(url as CFURL, UTType.png.identifier as CFString, 1, nil)
    else { fail("cannot write \(url.path)") }
    CGImageDestinationAddImage(destination, image, nil)
    guard CGImageDestinationFinalize(destination) else { fail("cannot write \(url.path)") }
}

var arguments = Array(CommandLine.arguments.dropFirst())
var repeats = 1
let wantsRepair = arguments.contains("--repair")
arguments.removeAll { $0 == "--repair" }
let wantsFixedDepth = arguments.contains("--fixed-depth")
arguments.removeAll { $0 == "--fixed-depth" }
var depthDirectory: URL?
if let index = arguments.firstIndex(of: "--depth"), index + 1 < arguments.count {
    depthDirectory = URL(fileURLWithPath: arguments[index + 1])
    arguments.removeSubrange(index...(index + 1))
}
if let index = arguments.firstIndex(of: "--repeat"), index + 1 < arguments.count {
    repeats = max(1, Int(arguments[index + 1]) ?? 1)
    arguments.removeSubrange(index...(index + 1))
}
guard arguments.count == 3 else { fail("usage: arils-parts MODELS_DIR PICTURE OUT_DIR [--repeat N]") }
let models = URL(fileURLWithPath: arguments[0])
let picture = URL(fileURLWithPath: arguments[1])
let out = URL(fileURLWithPath: arguments[2])

let loadStarted = Date()
let files: PartModelFiles
let decomposer: PartDecomposer
do {
    files = try PartModelFiles(directory: models)
    decomposer = try PartDecomposer.coreML(files: files)
} catch { fail("cannot load the models: \(error)") }
let loadSeconds = Date().timeIntervalSince(loadStarted)
let (pixels, width, height) = loadStraightRGBA(picture)

var result: PartLayers?
var runs: [Double] = []
for _ in 0..<repeats {
    let started = Date()
    do {
        result = try decomposer.decompose(rgba: pixels, width: width, height: height,
                                          keepsDepthInput: depthDirectory != nil)
    } catch { fail("decomposition failed: \(error)") }
    runs.append(Date().timeIntervalSince(started))
}
guard let parts = result else { fail("no result") }
try? FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
writePNG(parts.canvas, width: parts.width, height: parts.height, to: out.appendingPathComponent("src_img.png"))
for (tag, layer) in zip(parts.tags, parts.layers) {
    writePNG(layer, width: parts.width, height: parts.height, to: out.appendingPathComponent("\(tag).png"))
}
if wantsRepair, let box = parts.headBox {
    // The head box on the picture, white = repair.
    var source = Bitmap(width: width, height: height)
    for i in 0..<(width * height) {
        let a = Int(pixels[i * 4 + 3])
        for c in 0..<3 { source.pixels[i * 4 + c] = UInt8((Int(pixels[i * 4 + c]) * a + 127) / 255) }
        source.pixels[i * 4 + 3] = UInt8(a)
    }
    var mask = Bitmap(width: width, height: height)
    for y in 0..<height {
        for x in 0..<width {
            let (cx, cy) = parts.mapping.canvasPoint(sourceX: x, sourceY: y)
            if cx >= Double(box[0]), cx < Double(box[2]), cy >= Double(box[1]), cy < Double(box[3]) {
                for c in 0..<4 { mask.pixels[(y * width + x) * 4 + c] = 255 }
            }
        }
    }
    let repaired = PartDecomposer.repaired(source: source, repairMask: mask, parts: parts, backing: decomposer.backingTags)
    var straightRepaired = repaired.pixels
    for i in 0..<(width * height) where mask.pixels[i * 4] < 128 { straightRepaired[i * 4 + 3] = pixels[i * 4 + 3] }
    writePNG(straightRepaired, width: width, height: height, to: out.appendingPathComponent("repair.png"))
}
var depthReport: DepthReport?
struct DepthReport: Encodable { var source: PartDepthSource; var means: [String: Float]; var seconds: Double }
if depthDirectory != nil || wantsFixedDepth {
    let depthFiles: PartDepthFiles?
    do { depthFiles = try depthDirectory.map { try PartDepthFiles(directory: $0) } } catch { fail("cannot read depth.json: \(error)") }
    var loadError: Error?
    let estimator = PartDepth.estimator(selection: wantsFixedDepth ? .fixed : .automatic, files: depthFiles) { files in
        do { return try PartDepthModel.coreML(files: files, parts: decomposer.description) } catch { loadError = error; throw error }
    }
    if let loadError { fail("cannot load the depth model: \(loadError)") }
    let started = Date()
    let map: PartDepthMap
    do { map = try estimator.estimate(parts) } catch { fail("depth failed: \(error)") }
    depthReport = DepthReport(source: map.source, means: map.means, seconds: Date().timeIntervalSince(started))
    if let planes = map.planes, let frame = map.frame, let input = parts.depthInput {
        let folder = out.appendingPathComponent("depth"), inputs = out.appendingPathComponent("depth_input")
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try? FileManager.default.createDirectory(at: inputs, withIntermediateDirectories: true)
        func gray(_ values: [UInt8], to url: URL) {
            var rgba = [UInt8](repeating: 255, count: values.count * 4)
            for i in values.indices { for c in 0..<3 { rgba[i * 4 + c] = values[i] } }
            writePNG(rgba, width: frame.width, height: frame.height, to: url)
        }
        for (tag, plane) in zip(map.tags, planes) {
            gray(plane.map { UInt8((min(max($0, 0), 1) * 255).rounded()) }, to: folder.appendingPathComponent("\(tag).png"))
        }
        // The same depths on the canvas, as the lab's stage3 returns them.
        let onCanvas = out.appendingPathComponent("depth_canvas")
        try? FileManager.default.createDirectory(at: onCanvas, withIntermediateDirectories: true)
        for tag in map.tags {
            guard let plane = map.canvasPlane(tag, canvasWidth: parts.width, canvasHeight: parts.height) else { continue }
            var rgba = [UInt8](repeating: 255, count: plane.count * 4)
            for i in plane.indices { for c in 0..<3 { rgba[i * 4 + c] = UInt8((min(max(plane[i], 0), 1) * 255).rounded()) } }
            writePNG(rgba, width: parts.width, height: parts.height, to: onCanvas.appendingPathComponent("\(tag).png"))
        }
        for (tag, alpha) in zip(parts.tags, input.alphas) { gray(alpha, to: inputs.appendingPathComponent("\(tag).png")) }
        let plane = frame.width * frame.height
        var picture = [UInt8](repeating: 0, count: plane * 4)
        for i in 0..<plane { for c in 0..<4 { picture[i * 4 + c] = UInt8((input.picture[c * plane + i] * 255).rounded()) } }
        writePNG(picture, width: frame.width, height: frame.height, to: inputs.appendingPathComponent("_picture.png"))
    }
    print("depth: \(map.source.rawValue), \(String(format: "%.3f", depthReport!.seconds))s")
}
struct Report: Encodable {
    var canvas: [Int]; var headBox: [Int]?; var timings: [String: Double]; var loadSeconds: Double
    var runSeconds: [Double]; var mapping: PartCanvasMapping; var models: String; var depth: DepthReport?
}
let report = Report(canvas: [parts.width, parts.height], headBox: parts.headBox, timings: parts.timings,
                    loadSeconds: loadSeconds, runSeconds: runs, mapping: parts.mapping,
                    models: "\(files.description.name) \(files.description.version) \(files.description.precision ?? "")",
                    depth: depthReport)
let encoder = JSONEncoder()
encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
try? encoder.encode(report).write(to: out.appendingPathComponent("parts.json"))
print("parts: \(parts.width)x\(parts.height), load \(String(format: "%.2f", loadSeconds))s, runs "
      + runs.map { String(format: "%.2fs", $0) }.joined(separator: " ")
      + ", tiles \(Int(parts.timings["refiner_tiles"] ?? 0))")
#else
print("arils-parts needs Core ML (macOS).")
#endif
