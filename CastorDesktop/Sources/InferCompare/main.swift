// Developer-only: everything around the neural networks, with made-up networks.
// Prints one line per seed and step: a hash of what the step gave AND of every
// tensor it handed to a network. Run it twice (CASTOR_RUST_MODULES= and
// CASTOR_RUST_MODULES=<new modules>) and compare the lines; infer_compare.py does.
// Never shipped.
//
//   infer-compare FROM TO PICTURE.png ...     same seed, same input
//   infer-compare flatten IN.png OUT.png      the picture on a plain backdrop
import ArilsCore
import ArilsInference
import ArilsPartInference
import ArilsPlayer
import ArilsRigPortable
import Foundation
import PetRuntime

struct Random: RandomNumberGenerator {
    var state: UInt64
    mutating func next() -> UInt64 {
        state &+= 0x9E37_79B9_7F4A_7C15
        var z = state
        z = (z ^ (z >> 30)) &* 0xBF58_476D_1CE4_E5B9
        z = (z ^ (z >> 27)) &* 0x94D0_49BB_1331_11EB
        return z ^ (z >> 31)
    }
    mutating func f(_ low: Float, _ high: Float) -> Float { Float.random(in: low...high, using: &self) }
    mutating func i(_ low: Int, _ high: Int) -> Int { Int.random(in: low...high, using: &self) }
    mutating func chance(_ p: Double) -> Bool { Double.random(in: 0..<1, using: &self) < p }
}

// Every value goes in by its bits; all NaNs count as one.
struct Bits {
    var hash: UInt64 = 0xcbf2_9ce4_8422_2325
    mutating func add(_ v: UInt64) { hash = (hash ^ v) &* 0x100_0000_01b3; hash ^= hash >> 29 }
    mutating func f(_ v: Float) { add(v.isNaN ? 0x7fc0_0000 : UInt64(v.bitPattern)) }
    mutating func n(_ v: Int) { add(UInt64(bitPattern: Int64(v))) }
    mutating func s(_ v: String) { n(v.utf8.count); for b in v.utf8 { add(UInt64(b)) } }
    mutating func bytes(_ v: some Collection<UInt8>) { n(v.count); for b in v { add(UInt64(b)) } }
    mutating func floats(_ v: [Float]) { n(v.count); for x in v { f(x) } }
    mutating func tensor(_ t: InferenceTensor) { for d in t.shape { n(d) }; floats(t.values) }
    mutating func bitmap(_ b: Bitmap) { n(b.width); n(b.height); bytes(b.pixels) }
    mutating func json(_ v: some Encodable) {
        let encoder = JSONEncoder(); encoder.outputFormatting = [.sortedKeys]
        if let data = try? encoder.encode(v) { bytes(data) } else { add(9) }
    }
}

nonisolated(unsafe) var networkSeconds = 0.0
/// A network made of a closure. Hashes what it is given.
final class Made: InferenceModel, @unchecked Sendable {
    var seen = Bits()
    var runs = 0
    let answer: (InferenceTensor, String) -> InferenceTensor
    init(_ answer: @escaping (InferenceTensor, String) -> InferenceTensor) { self.answer = answer }
    func run(_ inputs: [String: InferenceTensor], outputs: [String]) throws -> [String: InferenceTensor] {
        let start = Date()
        defer { networkSeconds += Date().timeIntervalSince(start) }
        let (name, input) = inputs.first!
        seen.s(name); seen.tensor(input); runs += 1
        return Dictionary(uniqueKeysWithValues: outputs.map { ($0, answer(input, $0)) })
    }
}

/// Fast noise: a table of 4096 values, scattered over the index.
struct Noise {
    let table: [Float]
    init(_ random: inout Random, _ low: Float, _ high: Float, steps: Float) {
        // Quantized, so equal scores are common, as with half-precision networks.
        table = (0..<4096).map { _ in (random.f(low, high) * steps).rounded() / steps }
    }
    func callAsFunction(_ i: Int) -> Float { table[Int(truncatingIfNeeded: (UInt32(truncatingIfNeeded: i) &* 2_654_435_761) >> 20)] }
}

func faceNetworks(_ random: inout Random) -> (Made, Made, Made) {
    let texture = Noise(&random, -2, 2, steps: 512), delta = Noise(&random, -0.4, 0.4, steps: 256)
    let quiet = Noise(&random, -9, -3, steps: 64)
    let blobs = (0..<random.i(1, 6)).map { _ in (x: random.f(0, 1), y: random.f(0, 1), r: random.f(0.03, 0.2), v: random.f(4, 12)) }
    let none = random.chance(0.05)
    let features = Made { input, name in
        let H = input.shape[2], W = input.shape[3]
        let level = Int(name.suffix(1))!
        let stride = name.hasPrefix("p") ? 1 << level : 4 << level
        let h = (H + stride - 1) / stride, w = (W + stride - 1) / stride
        if name.hasPrefix("p") {
            let count = 256 * h * w
            return InferenceTensor(shape: [1, 256, h, w], values: [Float](unsafeUninitializedCapacity: count) { out, used in
                for i in 0..<count { out[i] = texture(i &+ level) }
                used = count
            })
        }
        if name.hasPrefix("rpn_delta") {
            return InferenceTensor(shape: [1, 12, h, w], values: (0..<(12 * h * w)).map { delta($0 &+ level) })
        }
        var values = (0..<(3 * h * w)).map { quiet($0 &+ level) }
        for blob in blobs {
            for a in 0..<3 { for y in 0..<h { for x in 0..<w {
                let dx = (Float(x) + 0.5) / Float(w) - blob.x, dy = (Float(y) + 0.5) / Float(h) - blob.y
                if dx * dx + dy * dy < blob.r * blob.r { values[(a * h + y) * w + x] += blob.v }
            } } }
        }
        return InferenceTensor(shape: [1, 3, h, w], values: values)
    }
    let score = Noise(&random, none ? -9 : -7, none ? -5 : 3, steps: 32), shift = Noise(&random, -1.5, 1.5, steps: 128)
    let boxHead = Made { input, name in
        let rois = input.shape[0], columns = name == "class_logits" ? 2 : 4
        var values: [Float] = []
        for r in 0..<rois {
            // Depends on the pooled features, so a wrong pool changes the boxes too.
            let key = Int(input.values[r * 256 * 49].bitPattern >> 6) &+ Int(input.values[r * 256 * 49 + 24].bitPattern >> 8)
            for c in 0..<columns { values.append(columns == 2 ? (c == 0 ? score(key) : 0) : shift(key &* 5 &+ c)) }
        }
        return InferenceTensor(shape: [rois, columns], values: values)
    }
    let peaks = (0..<28).map { _ in (x: random.f(-1, 64), y: random.f(-1, 64), a: random.chance(0.05) ? -0.1 : random.f(0.05, 1), s: random.f(0.8, 4)) }
    let wobble = Noise(&random, -0.01, 0.01, steps: 65536)
    let landmarks = Made { input, _ in
        var values: [Float] = []
        values.reserveCapacity(28 * 4096)
        for (k, p) in peaks.enumerated() {
            let x = p.x + input.values[k * 300], y = p.y + input.values[k * 300 + 65536]
            for v in 0..<64 { for u in 0..<64 {
                let dx = Float(u) - x, dy = Float(v) - y
                values.append(p.a * exp(-(dx * dx + dy * dy) / (2 * p.s * p.s)) + (p.a > 0 ? wobble(values.count) : 0))
            } }
        }
        return InferenceTensor(shape: [1, 28, 64, 64], values: values)
    }
    return (features, boxHead, landmarks)
}

let bodyTags = ["front hair", "back hair", "head", "neck", "neckwear", "topwear", "handwear", "bottomwear", "legwear", "footwear", "tail", "wings", "objects"]
let headTags = ["headwear", "face", "irides", "eyebrow", "eyewhite", "eyelash", "eyewear", "ears", "earwear", "nose", "mouth"]
let drawOrder = ["wings", "back hair", "tail", "legwear", "footwear", "bottomwear", "topwear", "neck", "neckwear", "handwear", "head", "ears", "earwear", "face", "nose", "mouth", "eyewhite", "irides", "eyelash", "eyebrow", "eyewear", "front hair", "headwear", "objects"]

/// Soft ellipses per part, roughly where a standing character has them; some parts missing.
func student(_ tags: [String], _ random: inout Random) -> Made {
    typealias Spot = (x: Float, y: Float, rx: Float, ry: Float)
    let places: [String: [Spot]] = [
        "front hair": [(0.5, 0.12, 0.3, 0.08)], "back hair": [(0.5, 0.22, 0.45, 0.2)], "head": [(0.5, 0.19, 0.26, 0.13)],
        "neck": [(0.5, 0.32, 0.1, 0.05)], "neckwear": [(0.5, 0.37, 0.14, 0.06)], "topwear": [(0.5, 0.45, 0.28, 0.14)],
        "handwear": [(0.16, 0.5, 0.1, 0.16), (0.84, 0.5, 0.1, 0.16)], "bottomwear": [(0.5, 0.64, 0.34, 0.12)],
        "legwear": [(0.5, 0.82, 0.2, 0.14)], "footwear": [(0.5, 0.95, 0.24, 0.05)], "tail": [(0.86, 0.7, 0.12, 0.12)],
        "wings": [(0.5, 0.42, 0.5, 0.14)], "objects": [(0.3, 0.44, 0.08, 0.1)],
        "headwear": [(0.5, 0.12, 0.4, 0.12)], "face": [(0.5, 0.56, 0.36, 0.34)], "irides": [(0.34, 0.55, 0.06, 0.09), (0.66, 0.55, 0.06, 0.09)],
        "eyebrow": [(0.34, 0.4, 0.12, 0.03), (0.66, 0.4, 0.12, 0.03)], "eyewhite": [(0.34, 0.55, 0.1, 0.09), (0.66, 0.55, 0.1, 0.09)],
        "eyelash": [(0.34, 0.47, 0.12, 0.03), (0.66, 0.47, 0.12, 0.03)], "eyewear": [(0.5, 0.55, 0.4, 0.1)],
        "ears": [(0.1, 0.55, 0.06, 0.12), (0.9, 0.55, 0.06, 0.12)], "earwear": [(0.1, 0.7, 0.04, 0.06)],
        "nose": [(0.5, 0.65, 0.03, 0.03)], "mouth": [(0.5, 0.76, 0.1, 0.04)],
    ]
    let rare: Set<String> = ["tail", "wings", "objects", "eyewear", "earwear", "headwear", "neckwear"]
    var parts: [(spots: [Spot], tint: SIMD3<Float>, mix: Float, edge: Float)] = []
    for tag in tags {
        let missing = random.chance(rare.contains(tag) ? 0.5 : 0.08)
        var spots = missing ? [] : places[tag]!.map { s in
            (x: s.x + random.f(-0.04, 0.04), y: s.y + random.f(-0.03, 0.03), rx: s.rx * random.f(0.7, 1.3), ry: s.ry * random.f(0.7, 1.3))
        }
        if !missing, random.chance(0.15) { spots.append((random.f(0, 1), random.f(0, 1), 0.02, 0.01)) }  // a stray speck
        if spots.count == 2, random.chance(0.2) { spots.removeLast() }
        parts.append((spots, SIMD3(random.f(0, 1), random.f(0, 1), random.f(0, 1)), random.f(0, 0.6), random.f(0.02, 0.5)))
    }
    return Made { input, _ in
        let h = input.shape[2], w = input.shape[3], plane = h * w
        var values = [Float](repeating: 0, count: parts.count * 4 * plane)
        // The places above are within the figure, wherever the letterbox put it.
        var x0 = w, y0 = h, x1 = 0, y1 = 0
        for y in 0..<h { for x in 0..<w where input.values[3 * plane + y * w + x] > 0 { x0 = min(x0, x); x1 = max(x1, x + 1); y0 = min(y0, y); y1 = max(y1, y + 1) } }
        let left = Float(x0), top = Float(y0), wide = Float(max(1, x1 - x0)), tall = Float(max(1, y1 - y0))
        for (k, part) in parts.enumerated() {
            for y in 0..<h { for x in 0..<w {
                let i = y * w + x
                var a: Float = 0
                for s in part.spots {
                    let dx = ((Float(x) + 0.5 - left) / wide - s.x) / s.rx, dy = ((Float(y) + 0.5 - top) / tall - s.y) / s.ry
                    a = max(a, min(max((1 - (dx * dx + dy * dy).squareRoot()) / part.edge, 0), 1))
                }
                values[(k * 4 + 3) * plane + i] = a * input.values[3 * plane + i]
                // Slightly out of range now and then, as a network's output is.
                for c in 0..<3 { values[(k * 4 + c) * plane + i] = input.values[c * plane + i] * (1 - part.mix) + part.tint[c] * part.mix * 1.02 - 0.005 }
            } }
        }
        return InferenceTensor(shape: [1, parts.count, 4, h, w], values: values)
    }
}

func refiner(_ random: inout Random) -> Made {
    let grain = Noise(&random, -0.03, 0.03, steps: 65536), sharpen = random.f(0, 0.5)
    return Made { input, _ in
        let plane = input.shape[2] * input.shape[3]
        var values = [Float](repeating: 0, count: 4 * plane)
        input.values.withUnsafeBufferPointer { x in
            for c in 0..<4 { for i in 0..<plane {
                // Coarse part, nudged by the picture, the other parts and the tile phase.
                let v = x[(4 + c) * plane + i]
                values[c * plane + i] = v + sharpen * v * (1 - v) * (x[c * plane + i] - 0.5) * (1 - x[8 * plane + i] * 0.2)
                    + grain(i) * v * (x[10 * plane + i] + x[11 * plane + i])
            } }
        }
        return InferenceTensor(shape: [1, 4, input.shape[2], input.shape[3]], values: values)
    }
}

func print(_ seed: Int, _ step: String, _ bits: Bits) { Swift.print("\(seed) \(step) \(String(bits.hash, radix: 16))") }
nonisolated(unsafe) var seconds: [String: Double] = [:]
nonisolated(unsafe) var seen: [String: Int] = [:]
func timed<T>(_ step: String, _ body: () throws -> T) rethrows -> T {
    // Without the time the made-up networks took.
    let start = Date(), before = networkSeconds
    defer { seconds[step, default: 0] += Date().timeIntervalSince(start) - (networkSeconds - before) }
    return try body()
}
func count(_ name: String, _ happened: Bool = true) { seen[name, default: 0] += happened ? 1 : 0 }

/// INFER_REAL_SIZES=1: always the shipped canvas, network and tile sizes (for timing).
let realSizes = ProcessInfo.processInfo.environment["INFER_REAL_SIZES"] != nil

func compare(_ seed: Int, _ full: Bitmap) throws {
    var random = Random(state: UInt64(seed) &* 0x5851_F42D_4C95_7F2D &+ 11)
    // The whole picture or a random crop, at a random size, sometimes on a backdrop.
    let cropW = random.i(full.width / 3, full.width), cropH = random.i(full.height / 3, full.height)
    let crop = random.chance(0.6) ? full
        : full.cropped(to: CGRect(x: random.i(0, full.width - cropW), y: random.i(0, full.height - cropH), width: cropW, height: cropH))
    let picture = crop.downscaled(maxDimension: realSizes ? 1024 : random.i(60, 560), backend: .swift)
    let w = picture.width, h = picture.height
    let backdrop = SIMD3(random.f(0, 1), random.f(0, 1), random.f(0, 1))
    var opaque = picture
    for y in 0..<h { for x in 0..<w {
        let p = picture.rgba(x: x, y: y)
        opaque.setRGBA(x: x, y: y, SIMD4(p.x + backdrop.x * (1 - p.w), p.y + backdrop.y * (1 - p.w), p.z + backdrop.z * (1 - p.w), 1))
    } }

    // Cut-out model.
    do {
        var bits = Bits()
        let source = random.chance(0.5) ? picture : opaque
        for _ in 0..<4 {
            let to = (random.i(1, 700), random.i(1, 700))
            bits.bytes(timed("segmentation") { AnimeSegmentationPipeline.downsample(rgba: source.pixels, width: w, height: h, toWidth: to.0, toHeight: to.1) })
        }
        print(seed, "segmentation.downsample", bits)
        bits = Bits()
        let box = AnimeSegmentationLetterbox(sourceWidth: w, sourceHeight: h)
        let letterboxed = AnimeSegmentationPipeline.downsample(rgba: source.pixels, width: w, height: h, toWidth: box.width, toHeight: box.height)
        let grain = Noise(&random, -0.3, 0.3, steps: 1024)
        let model = Made { input, _ in
            let plane = input.shape[2] * input.shape[3]
            return InferenceTensor(shape: [1, 1, input.shape[2], input.shape[3]],
                                   values: (0..<plane).map { input.values[$0] + input.values[2 * plane + $0] * 0.4 + grain($0) })
        }
        let pipeline = AnimeSegmentationPipeline(model: model)
        bits.floats(try timed("segmentation") { try pipeline.probability(letterboxed: letterboxed, box: box, sourceWidth: w, sourceHeight: h) })
        bits.add(model.seen.hash)
        print(seed, "segmentation.probability", bits)
    }

    // Face model. The slowest: the shorter side is always enlarged to 800, so a third of the seeds.
    if seed % 3 == 0 {
        var bits = Bits()
        let (features, boxHead, landmarks) = faceNetworks(&random)
        var rgb = [UInt8](repeating: 0, count: w * h * 3)
        for i in 0..<(w * h) { for c in 0..<3 { rgb[i * 3 + c] = opaque.pixels[i * 4 + c] } }
        let face = try timed("faceDetect") { try AnimeFacePipeline(features: features, boxHead: boxHead, landmarks: landmarks).detect(rgb: rgb, width: w, height: h) }
        bits.add(features.seen.hash); bits.add(boxHead.seen.hash)
        print(seed, "faceDetect.networkInputs", bits)
        bits = Bits()
        bits.add(landmarks.seen.hash)
        if let face {
            bits.f(face.box.x1); bits.f(face.box.y1); bits.f(face.box.x2); bits.f(face.box.y2); bits.f(face.score)
            for p in face.keypoints { bits.f(p.x); bits.f(p.y); bits.f(p.score) }
        }
        count("face found", face != nil); count("no face", face == nil)
        print(seed, "faceDetect.face", bits)
    }

    // Parts. Small networks and canvas mostly; the real sizes for one seed in twelve.
    let real = random.chance(1 / 12) || realSizes
    let tile = real ? 256 : [48, 64, 96, 128][random.i(0, 3)]
    func net(_ name: String, _ tags: [String], _ height: Int, _ width: Int) -> [String: Any] {
        ["model": name, "onnx": name, "input": "src", "output": "layers", "height": height, "width": width, "tags": tags]
    }
    func decode<T: Decodable>(_ type: T.Type, _ object: [String: Any]) throws -> T { try JSONDecoder().decode(type, from: JSONSerialization.data(withJSONObject: object)) }
    let size = real ? 384 : random.i(5, 10) * 16, side = real ? 192 : random.i(3, 7) * 16
    let description = try decode(PartModelDescription.self, [
        "format": 1, "name": "made", "version": "1", "canvasLongSide": real ? 1024 : random.i(4, 9) * 64, "canvasMultiple": real ? 64 : [16, 32, 64][random.i(0, 2)],
        "body": net("b", bodyTags, size, size / 2), "head": net("h", headTags, side, side),
        "refiner": ["model": "r", "onnx": "r", "input": "tile_in", "output": "rgba_out", "tile": tile, "overlap": real ? 32 : random.i(1, tile / 2 - 1), "factor": real ? 4 : [2, 3, 4][random.i(0, 2)], "cull": 0.005],
        "drawOrder": random.chance(0.1) ? drawOrder.filter { $0 != "nose" } : drawOrder])
    let body = student(bodyTags, &random), head = student(headTags, &random), fine = refiner(&random)
    let decomposer = try PartDecomposer(description: description, body: body, head: head, refiner: fine)
    // Repair a random area of the picture from the parts behind the head.
    var repairMask = Bitmap(width: w, height: h)
    let cx = random.f(0.2, 0.8) * Float(w), cy = random.f(0.05, 0.6) * Float(h), r = random.f(0.05, 0.4) * Float(max(w, h))
    for y in 0..<h { for x in 0..<w { let dx = Float(x) - cx, dy = Float(y) - cy; if dx * dx + dy * dy < r * r { for c in 0..<4 { repairMask.pixels[(y * w + x) * 4 + c] = 255 } } } }
    let cutOut = picture.alphaPlane()
    let masked = random.chance(0.4)
    let source = masked ? opaque : picture
    let repaired: (image: Bitmap, parts: PartLayers)
    do {
        repaired = try timed("partDecompose") {
            try decomposer.repairBacking(source: source, repairMask: repairMask, subjectMask: masked ? cutOut : nil, keepsDepthInput: true)
        }
    } catch {
        var bits = Bits(); bits.s("\(error)")
        print(seed, "partDecompose.error", bits)
        return
    }
    var bits = Bits()
    bits.add(body.seen.hash); bits.add(head.seen.hash)
    print(seed, "partDecompose.studentInputs", bits)
    bits = Bits()
    bits.n(fine.runs); bits.add(fine.seen.hash)
    print(seed, "partDecompose.tiles", bits)
    bits = Bits()
    let parts = repaired.parts
    bits.n(parts.width); bits.n(parts.height); bits.bytes(parts.canvas); bits.json(parts.mapping)
    for v in parts.headBox ?? [-1] { bits.n(v) }
    for layer in parts.layers { bits.bytes(layer) }
    print(seed, "partDecompose.layers", bits)
    bits = Bits()
    if let input = parts.depthInput { bits.floats(input.picture); for a in input.alphas { bits.bytes(a) } }
    print(seed, "partDecompose.depthInput", bits)
    bits = Bits(); bits.bitmap(repaired.image)
    print(seed, "partRepair", bits)
    count("head found", parts.headBox != nil); count("no head", parts.headBox == nil)

    // Depth: a made-up network, or the fixed depths.
    let tags = bodyTags + headTags, depthTags = tags.filter { $0 != "head" }
    let grain = Noise(&random, 0, 0.2, steps: 4096), levels = depthTags.map { _ in random.f(0, 0.8) }
    let depthNetwork = Made { input, _ in
        let plane = input.shape[2] * input.shape[3]
        return InferenceTensor(shape: [1, depthTags.count, input.shape[2], input.shape[3]],
                               values: (0..<(depthTags.count * plane)).map { levels[$0 / plane] + grain($0) })
    }
    let depth: any PartDepthEstimating = random.chance(0.75)
        ? try PartDepthModel(description: decode(PartDepthDescription.self, ["format": 1, "name": "made", "version": "1", "model": "d", "onnx": "d", "input": "x", "output": "depth",
                                                                              "height": size, "width": size / 2, "inputTags": tags, "depthTags": depthTags]),
                             model: depthNetwork, parts: description)
        : FixedPartDepth()
    let map = try timed("partDepth") { try depth.estimate(parts) }
    bits = Bits()
    for tag in map.tags { bits.s(tag); bits.f(map.means[tag] ?? -1) }
    for plane in map.planes ?? [] { bits.floats(plane) }
    if let plane = timed("partDepth", { map.canvasPlane("topwear", canvasWidth: parts.width / 4, canvasHeight: parts.height / 4) }) { bits.floats(plane) }
    bits.add(depthNetwork.seen.hash)
    print(seed, "partDepth", bits)

    // The character with the parts on it.
    func box(_ x: Float, _ y: Float, _ bw: Float, _ bh: Float) -> CGRect {
        CGRect(x: Double((x + random.f(-0.02, 0.02)) * Float(w)), y: Double((y + random.f(-0.02, 0.02)) * Float(h)), width: Double(bw * Float(w)), height: Double(bh * Float(h)))
    }
    let layout = FaceLayout(headRect: box(0.25, 0.06, 0.5, 0.28), eyeLeftRect: box(0.33, 0.18, 0.12, 0.05), eyeRightRect: box(0.55, 0.18, 0.12, 0.05), mouthRect: box(0.45, 0.26, 0.1, 0.03), confidence: 0.8)
    let plan = PartPlanner.plan(layout: layout, subjectMask: cutOut, imageWidth: w, imageHeight: h, backend: .swift)
    let build = RigLayerBuilder.build(source: source, extractionMask: cutOut, plan: plan, maskIsAuthoritative: !masked, inpaintedSource: repaired.image, poseSweep: PoseSweepPlan(yawDegrees: [0], pitchDegrees: [0], rasterResolution: 24), backend: .swift)
    let result = try timed("partParallax") { try decomposer.parallax(build, source: build.cleanedSource ?? source, subjectMask: nil, parts: parts, depth: depth) }
    bits = Bits()
    if let result {
        bits.json(result.build.rig)
        print(seed, "partParallax.rig", bits)
        bits = Bits()
        for (id, layer) in result.build.layers.sorted(by: { $0.key < $1.key }) { bits.s(id); bits.bitmap(layer) }
        for id in result.summary.addedParts { bits.s(id); count(id) }
        bits.f(result.summary.pivotDepth)
        for (id, shift) in result.summary.largestShift.sorted(by: { $0.key < $1.key }) { bits.s(id); bits.f(shift) }
        print(seed, "partParallax.layers", bits)
    } else { count("no parallax"); print(seed, "partParallax.none", bits) }
}

let arguments = Array(CommandLine.arguments.dropFirst())
if arguments.count == 3, arguments[0] == "flatten" {
    let image = try PortableRigImage(png: Data(contentsOf: URL(fileURLWithPath: arguments[1])))
    var rgba = image.rgba
    let backdrop = [158, 199, 219]
    for i in stride(from: 0, to: rgba.count, by: 4) {
        let a = Int(rgba[i + 3])
        for c in 0..<3 {
            let mixed = Int(rgba[i + c]) * a + backdrop[c] * (255 - a) + 127
            rgba[i + c] = UInt8(mixed / 255)
        }
        rgba[i + 3] = 255
    }
    try PortableRigImage(width: image.width, height: image.height, rgba: rgba).pngData().write(to: URL(fileURLWithPath: arguments[2]))
    exit(0)
}
guard arguments.count >= 3, let from = Int(arguments[0]), let to = Int(arguments[1]), from < to else {
    Swift.print("usage: infer-compare FROM TO PICTURE.png ... | infer-compare flatten IN.png OUT.png")
    exit(1)
}
let pictures = try arguments.dropFirst(2).map { LayeredRigging.bitmap(from: try PortableRigImage(png: Data(contentsOf: URL(fileURLWithPath: $0)))) }
for seed in from..<to { try compare(seed, pictures[seed % pictures.count]) }
var report = ""
for (step, value) in seconds.sorted(by: { $0.key < $1.key }) { report += "time \(step) \(String(format: "%.3f", value))\n" }
for (name, value) in seen.sorted(by: { $0.key < $1.key }) { report += "seen \(name)=\(value)\n" }
FileHandle.standardError.write(Data(report.utf8))
RustCoreActivity.reportToStandardError()
