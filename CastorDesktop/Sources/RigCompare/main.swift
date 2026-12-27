// Developer-only: Swift vs Rust on every character-creation kernel, with real
// pictures that are cropped, shrunk, put on backgrounds and given noisy masks
// and face boxes. Never shipped.
//
//   rig-compare FROM TO PICTURE.png ...        compare (seeds FROM..<TO); same seed, same input
import ArilsCore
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
    mutating func d(_ low: Double, _ high: Double) -> Double { Double.random(in: low...high, using: &self) }
    mutating func i(_ low: Int, _ high: Int) -> Int { Int.random(in: low...high, using: &self) }
    mutating func chance(_ p: Double) -> Bool { Double.random(in: 0..<1, using: &self) < p }
}

// Every value goes into the hash by its bits; all NaNs count as one.
struct Bits {
    var hash: UInt64 = 0xcbf2_9ce4_8422_2325
    mutating func add(_ v: UInt64) { hash = (hash ^ v) &* 0x100_0000_01b3; hash ^= hash >> 29 }
    mutating func f(_ v: Float) { add(v.isNaN ? 0x7fc0_0000 : UInt64(v.bitPattern)) }
    mutating func d(_ v: CGFloat) { add(v.isNaN ? 0x7ff8_0000_0000_0000 : Double(v).bitPattern) }
    mutating func s(_ v: String) { add(UInt64(v.utf8.count)); for b in v.utf8 { add(UInt64(b)) } }
    mutating func rect(_ r: CGRect) { d(r.origin.x); d(r.origin.y); d(r.size.width); d(r.size.height) }
    mutating func bytes(_ b: [UInt8]) { add(UInt64(b.count)); for v in b { add(UInt64(v)) } }
    mutating func bitmap(_ b: Bitmap?) { guard let b else { add(1); return }; add(UInt64(b.width)); add(UInt64(b.height)); bytes(b.pixels) }
    mutating func floats(_ v: [Float]) { add(UInt64(v.count)); for x in v { f(x) } }
    mutating func plane(_ p: FloatPlane?) { guard let p else { add(2); return }; add(UInt64(p.width)); add(UInt64(p.height)); floats(p.values) }
    mutating func layout(_ l: FaceLayout?) {
        guard let l else { add(3); return }
        rect(l.headRect); rect(l.eyeLeftRect); rect(l.eyeRightRect); rect(l.mouthRect); f(l.confidence)
        for p in l.eyeLeftLandmarks + l.eyeRightLandmarks { d(p.x); d(p.y) }
        add(UInt64(l.eyeLeftLandmarks.count)); add(l.eyeLeftHidden ? 1 : 0); add(l.eyeRightHidden ? 1 : 0)
    }
    mutating func plan(_ p: PartPlan) {
        rect(p.subjectRect); rect(p.headRect); rect(p.eyeLeftRect); rect(p.eyeRightRect); rect(p.mouthRect); d(p.collarHeight)
        for q in p.eyeLeftLandmarks + p.eyeRightLandmarks { d(q.x); d(q.y) }
        add(p.eyeLeftHidden ? 1 : 0); add(p.eyeRightHidden ? 1 : 0)
    }
    mutating func pupil(_ s: PupilSplit?) {
        guard let s else { add(4); return }
        bitmap(s.white); bitmap(s.iris); bitmap(s.overlay); f(s.travel.x); f(s.travel.y)
    }
    mutating func keys(_ k: [WarpKeyformKey]) {
        add(UInt64(k.count))
        for key in k { f(key.parameterXValue); f(key.parameterYValue); for o in key.vertexOffsets { f(o.x); f(o.y) } }
    }
    mutating func metrics(_ m: RigIntegrityMetrics) {
        add(UInt64(m.meshInversionCount)); add(UInt64(m.nonFiniteVertexCount)); f(m.holeArea); f(m.ghostArea); f(m.unknownExposure)
    }
    mutating func limits(_ l: ValidatedPoseLimits) {
        f(l.minimumYawDegrees); f(l.maximumYawDegrees); f(l.minimumPitchDegrees); f(l.maximumPitchDegrees)
    }
    mutating func mesh(_ m: DeformableMesh) {
        add(UInt64(m.vertices.count))
        for v in m.vertices { f(v.x); f(v.y) }
        add(UInt64(m.depths.count)); for d in m.depths { f(d) }
        add(UInt64(m.uvs.count)); for uv in m.uvs { f(uv.x); f(uv.y) }
        add(UInt64(m.indices.count)); for i in m.indices { add(UInt64(i)) }
        add(UInt64(m.columns)); add(UInt64(m.rows))
    }
    mutating func deformation(_ d: DeformationOp) {
        switch d {
        case let .translate(p, gx, gy): s("translate"); s(p.rawValue); f(gx); f(gy)
        case let .rotate(p, pivot, dpu): s("rotate"); s(p.rawValue); f(pivot.x); f(pivot.y); f(dpu)
        case let .rotate3D(p, axis, pivot, dpu):
            s("rotate3D"); s(p.rawValue); s(axis.rawValue); f(pivot.x); f(pivot.y); f(pivot.z); f(dpu)
        case let .scale(p, pivot, gx, gy):
            s("scale"); s(p.rawValue); f(pivot.x); f(pivot.y); f(gx); f(gy)
        case let .perspectiveShift(px, py, strength):
            s("perspective"); s(px.rawValue); s(py.rawValue); f(strength)
        case let .regionSway(p, region, axis, profile, gain):
            s("sway"); s(p.rawValue); rect(region); s(axis.rawValue); s(profile.rawValue); f(gain)
        case let .warpKeyform(px, py, keys):
            s("warp"); s(px.rawValue); s(py.rawValue); self.keys(keys)
        case let .clothPinch(pinch):
            s("pinch"); s(pinch.heldX.rawValue); s(pinch.heldY.rawValue); s(pinch.pull.rawValue)
            s(pinch.leanX.rawValue); s(pinch.leanY.rawValue); f(pinch.radius)
            f(pinch.gather.x); f(pinch.gather.y); f(pinch.reach.x); f(pinch.reach.y)
            floats(pinch.freedom)
        }
    }
    mutating func rig(_ r: AvatarRig) {
        add(UInt64(r.imageWidth)); add(UInt64(r.imageHeight))
        add(UInt64(r.parts.count))
        for p in r.parts {
            s(p.id); s(p.kind.rawValue); s(p.parentID ?? ""); rect(p.rect)
            f(p.pivot.x); f(p.pivot.y); add(UInt64(p.zOrder)); f(p.opacity)
            mesh(p.mesh)
            add(UInt64(p.deformations.count))
            for d in p.deformations { deformation(d) }
        }
        add(UInt64(r.parameters.count))
        for d in r.parameters { s(d.id.rawValue); f(d.minimum); f(d.maximum); f(d.defaultValue) }
    }
    mutating func layers(_ l: [String: Bitmap]) {
        add(UInt64(l.count))
        for (name, bitmap) in l.sorted(by: { $0.key < $1.key }) {
            s(name); self.bitmap(bitmap)
        }
    }
}

struct Tally { var same = 0, different = 0, swift = 0.0, rust = 0.0, leftRust = 0; var seeds: [Int] = [] }
nonisolated(unsafe) var tally: [String: Tally] = [:]
nonisolated(unsafe) var order: [String] = []
nonisolated(unsafe) var seed = 0
nonisolated(unsafe) var splitIrises = 0, hiddenEyes = 0, sideHairSeen = 0
let names: [String: CoreModule] = Dictionary(uniqueKeysWithValues: CoreModule.allCases.map { ($0.rawValue, $0) })

func finish(_ name: String, _ a: Bits, _ b: Bits, _ ta: Double, _ tb: Double, _ used: Bool) {
    if tally[name] == nil { order.append(name) }
    var t = tally[name] ?? Tally()
    if a.hash == b.hash { t.same += 1 } else { t.different += 1; if t.seeds.count < 6 { t.seeds.append(seed) } }
    if !used { t.leftRust += 1 }
    t.swift += ta; t.rust += tb
    tally[name] = t
}
/// Runs `body` with both backends. The part before "." names the module whose
/// success counter must move when Rust runs.
func check(_ name: String, _ body: (CoreBackend, inout Bits) -> Void) {
    let module = names[String(name.split(separator: ".")[0])]!
    var a = Bits(), b = Bits()
    let t0 = Date(); body(.swift, &a)
    let t1 = Date()
    RustCoreActivity.beginThreadCapture()
    body(.rust, &b)
    let t2 = Date()
    let used = RustCoreActivity.threadCounts(module).rust > 0
    RustCoreActivity.endThreadCapture()
    finish(name, a, b, t1.timeIntervalSince(t0), t2.timeIntervalSince(t1), used)
}
func check(_ name: String, _ body: (CoreBackend, inout Bits) async -> Void) async {
    let module = names[String(name.split(separator: ".")[0])]!
    var a = Bits(), b = Bits()
    let t0 = Date(); await body(.swift, &a)
    let t1 = Date()
    RustCoreActivity.beginThreadCapture()
    await body(.rust, &b)
    let t2 = Date()
    let used = RustCoreActivity.threadCounts(module).rust > 0
    RustCoreActivity.endThreadCapture()
    finish(name, a, b, t1.timeIntervalSince(t0), t2.timeIntervalSince(t1), used)
}

func paste(_ picture: Bitmap, _ random: inout Random) -> (opaque: Bitmap, alpha: FloatPlane) {
    let base = SIMD3(random.f(0, 1), random.f(0, 1), random.f(0, 1))
    let slope = random.chance(0.5) ? SIMD3(random.f(-0.2, 0.2), random.f(-0.2, 0.2), random.f(-0.2, 0.2)) : .zero
    let noise = random.chance(0.4) ? random.f(0, 0.04) : 0
    var out = picture
    var alpha = FloatPlane(width: picture.width, height: picture.height)
    for y in 0..<picture.height {
        for x in 0..<picture.width {
            let p = picture.rgba(x: x, y: y)
            var c = base + slope * (Float(y) / Float(picture.height))
            if noise > 0 { c += SIMD3(repeating: random.f(-noise, noise)) }
            c = c.clamped(lowerBound: .zero, upperBound: .one)
            let r = SIMD3(p.x, p.y, p.z) + c * (1 - p.w)
            out.setRGBA(x: x, y: y, SIMD4(r.x, r.y, r.z, 1))
            alpha[x, y] = p.w
        }
    }
    return (out, alpha)
}
/// An imperfect cut-out: shifted, blurred, with stray holes and islands.
func rough(_ mask: FloatPlane, _ random: inout Random) -> FloatPlane {
    var out = mask
    let dx = random.i(-3, 3), dy = random.i(-3, 3)
    for y in 0..<mask.height { for x in 0..<mask.width { out[x, y] = mask[x + dx, y + dy] } }
    if random.chance(0.6) { out = out.boxBlurred(radius: random.i(1, 4)) }
    for _ in 0..<random.i(0, 5) {
        let cx = random.i(0, mask.width - 1), cy = random.i(0, mask.height - 1), r = random.i(1, max(2, mask.width / 10))
        let v = random.chance(0.5) ? random.f(0, 1) : (random.chance(0.5) ? 0 : 1)
        for y in max(0, cy - r)...min(mask.height - 1, cy + r) {
            for x in max(0, cx - r)...min(mask.width - 1, cx + r) where (x - cx) * (x - cx) + (y - cy) * (y - cy) <= r * r { out[x, y] = v }
        }
    }
    return out
}
func jitter(_ r: CGRect, _ amount: Double, _ random: inout Random) -> CGRect {
    CGRect(x: Double(r.minX) + random.d(-amount, amount) * Double(r.width), y: Double(r.minY) + random.d(-amount, amount) * Double(r.height),
           width: Double(r.width) * (1 + random.d(-amount, amount)), height: Double(r.height) * (1 + random.d(-amount, amount)))
}
/// Six lid points inside an eye box, as the landmark model gives them.
func lids(_ r: CGRect, _ random: inout Random) -> [CGPoint] {
    func p(_ u: Double, _ v: Double) -> CGPoint {
        CGPoint(x: Double(r.minX) + (u + random.d(-0.03, 0.03)) * Double(r.width), y: Double(r.minY) + (v + random.d(-0.03, 0.03)) * Double(r.height))
    }
    return [p(0.24, 0.42), p(0.5, 0.3), p(0.76, 0.42), p(0.27, 0.68), p(0.5, 0.78), p(0.73, 0.68)]
}

/// Paints an eye (white, iris, lash line) into an eye box, so the iris split
/// has something to find; random boxes almost never land on the drawn eyes.
func drawEye(_ image: inout Bitmap, _ r: CGRect, _ random: inout Random) {
    let iris = SIMD3(random.f(0, 0.6), random.f(0, 0.5), random.f(0, 0.7)), white = random.f(0.8, 1)
    let width = random.f(0.12, 0.3), shift = random.f(-0.08, 0.08)
    for y in max(0, Int(r.minY))..<max(0, min(image.height, Int(r.maxY))) {
        for x in max(0, Int(r.minX))..<max(0, min(image.width, Int(r.maxX))) {
            let u = (Float(x) + 0.5 - Float(r.minX)) / Float(r.width) - 0.5, v = (Float(y) + 0.5 - Float(r.minY)) / Float(r.height) - 0.54
            var c = SIMD3<Float>(0.96, 0.84, 0.76)
            if u * u / 0.09 + v * v / 0.07 < 1 {
                c = SIMD3(repeating: white)
                if (u - shift) * (u - shift) / (width * width) + v * v / 0.1 < 1 { c = iris }
                if v < -0.16 { c = SIMD3(0.12, 0.08, 0.1) }
            }
            image.setRGBA(x: x, y: y, SIMD4(c.x, c.y, c.z, 1))
        }
    }
}


/// A randomized dot-eyed round mascot so every seed exercises a found layout
/// (and occasionally the nil path).
func mascot(_ random: inout Random) -> (Bitmap, FloatPlane) {
    let width = 160, height = 106
    let cx = 80 + random.f(-4, 4), cy = 55 + random.f(-3, 3)
    let rx = random.f(50, 58), ry = random.f(36, 43)
    let body = SIMD3(random.f(0.9, 1.0), random.f(0.86, 0.97), random.f(0.8, 0.95))
    let eyeSep = rx * random.f(0.32, 0.42)
    let eyeY = cy - ry * random.f(0.05, 0.22)
    let eyeRX = random.f(5, 8), eyeRY = random.f(5.5, 8.5)
    let drawEyes = random.chance(0.85)
    let mouthY = cy + ry * random.f(0.2, 0.35)
    let mouthRX = random.f(4.5, 7), mouthRY = random.f(3, 5)
    var bitmap = Bitmap(width: width, height: height)
    var mask = FloatPlane(width: width, height: height)
    func ellipse(_ x: Int, _ y: Int, _ ex: Float, _ ey: Float, _ erx: Float, _ ery: Float) -> Float {
        let dx = (Float(x) + 0.5 - ex) / erx, dy = (Float(y) + 0.5 - ey) / ery
        return dx * dx + dy * dy
    }
    for y in 0..<height {
        for x in 0..<width {
            let d = ellipse(x, y, cx, cy, rx, ry)
            guard d <= 1 else { bitmap.setRGBA(x: x, y: y, SIMD4(0.93, 0.9, 0.88, 1)); continue }
            mask[x, y] = 1
            var c = d > 0.9 ? SIMD3<Float>(0.35, 0.22, 0.18) : body
            if drawEyes {
                for side: Float in [-1, 1] where ellipse(x, y, cx + side * eyeSep, eyeY, eyeRX, eyeRY) <= 1 {
                    c = SIMD3(0.25, 0.15, 0.12)
                }
            }
            if ellipse(x, y, cx, mouthY, mouthRX, mouthRY) <= 1 { c = SIMD3(0.9, 0.5, 0.5) }
            bitmap.setRGBA(x: x, y: y, SIMD4(c.x, c.y, c.z, 1))
        }
    }
    return (bitmap, mask)
}


/// A synthetic character with side hair beside the head, for FollowingHair.
func followingHairScene(_ random: inout Random) -> (AvatarRig, [String: Bitmap]) {
    let width = random.i(140, 172), height = random.i(170, 200)
    let blobW = Float(width) * random.f(0.74, 0.84), blobH = Float(height) * random.f(0.8, 0.88)
    let cx = Float(width) * 0.5, top = Float(height) * random.f(0.04, 0.07)
    let cy = top + blobH * 0.5
    var mask = FloatPlane(width: width, height: height)
    for y in 0..<height {
        for x in 0..<width {
            let dx = (Float(x) + 0.5 - cx) / (blobW * 0.5), dy = (Float(y) + 0.5 - cy) / (blobH * 0.5)
            if dx * dx + dy * dy <= 1 { mask[x, y] = 1 }
        }
    }
    let headRect = CGRect(x: Double(cx - blobW * 0.24), y: Double(top + blobH * 0.09),
                          width: Double(blobW * 0.48), height: Double(blobH * 0.45))
    let eyeY = headRect.minY + headRect.height * 0.48
    let eyeW = headRect.width * 0.16, eyeH = headRect.height * 0.11
    let eyeLeft = CGRect(x: headRect.midX - headRect.width * 0.25, y: eyeY, width: eyeW, height: eyeH)
    let eyeRight = CGRect(x: headRect.midX + headRect.width * 0.25 - eyeW, y: eyeY + 1, width: eyeW, height: eyeH)
    let mouth = CGRect(x: headRect.midX - headRect.width * 0.1, y: headRect.minY + headRect.height * 0.7,
                       width: headRect.width * 0.2, height: headRect.height * 0.09)
    let layout = FaceLayout(headRect: headRect, eyeLeftRect: eyeLeft, eyeRightRect: eyeRight,
                            mouthRect: mouth, confidence: 0.8)
    let plan = PartPlanner.plan(layout: layout, subjectMask: mask, imageWidth: width, imageHeight: height,
                                backend: .swift)
    let rig = BindingSynthesizer.makeRig(plan: plan)
    let subject = rig.parts.first { $0.id == "body" }!.rect
    let head = rig.parts.first { $0.id == "head" }!.rect
    let hair = SIMD3<Float>(random.f(0.18, 0.36), random.f(0.12, 0.26), random.f(0.15, 0.3))
    let skin = SIMD3<Float>(random.f(0.84, 0.98), random.f(0.72, 0.86), random.f(0.62, 0.78))
    let cloth = SIMD3<Float>(random.f(0.25, 0.55), random.f(0.3, 0.55), random.f(0.45, 0.75))
    var picture = Bitmap(width: width, height: height)
    let hairCenter = CGPoint(x: head.midX, y: head.minY + head.height * 0.55)
    let hairRX = head.width * 0.66, hairRY = head.height * 0.86
    let faceRX = head.width * 0.34, faceRY = head.height * 0.34
    let faceCenter = CGPoint(x: head.midX, y: head.minY + head.height * 0.56)
    let clothCenter = CGPoint(x: subject.midX, y: subject.maxY - subject.height * 0.22)
    let clothRX = subject.width * 0.4, clothRY = subject.height * 0.34
    for y in 0..<height {
        for x in 0..<width {
            let fx = Float(x) + 0.5, fy = Float(y) + 0.5
            let hx = (fx - Float(hairCenter.x)) / Float(hairRX), hy = (fy - Float(hairCenter.y)) / Float(hairRY)
            let gx = (fx - Float(faceCenter.x)) / Float(faceRX), gy = (fy - Float(faceCenter.y)) / Float(faceRY)
            let bx = (fx - Float(clothCenter.x)) / Float(clothRX), by = (fy - Float(clothCenter.y)) / Float(clothRY)
            var color = SIMD3<Float>(0, 0, 0)
            var alpha: Float = 0
            if bx * bx + by * by <= 1 { color = cloth; alpha = 1 }
            if hx * hx + hy * hy <= 1 { color = hair; alpha = 1 }
            if gx * gx + gy * gy <= 1 && fy < Float(head.maxY) { color = skin; alpha = 1 }
            if fx >= Float(eyeLeft.minX), fx < Float(eyeLeft.maxX), fy >= Float(eyeLeft.minY), fy < Float(eyeLeft.maxY) {
                color = SIMD3(0.16, 0.12, 0.14); alpha = 1
            }
            if fx >= Float(eyeRight.minX), fx < Float(eyeRight.maxX), fy >= Float(eyeRight.minY), fy < Float(eyeRight.maxY) {
                color = SIMD3(0.16, 0.12, 0.14); alpha = 1
            }
            if fx >= Float(mouth.minX), fx < Float(mouth.maxX), fy >= Float(mouth.minY), fy < Float(mouth.maxY) {
                color = SIMD3(0.78, 0.34, 0.36); alpha = 1
            }
            let shade = Float((x * 3 + y * 5) % 11) * 0.003
            picture.setRGBA(x: x, y: y, SIMD4((color.x + shade) * alpha, color.y * alpha, color.z * alpha, alpha))
        }
    }
    let headLayer = picture.cropped(to: head)
    let bodyLayer = picture.cropped(to: subject)
    return (rig, ["head": headLayer, "body": bodyLayer])
}

func compare(_ full: Bitmap, _ random: inout Random) async {
    // A random crop, shrunk to a random size: many shapes, quick to run.
    let cropW = random.i(full.width / 2, full.width), cropH = random.i(full.height / 2, full.height)
    let crop = random.chance(0.35) ? full : full.cropped(to: CGRect(x: random.i(0, full.width - cropW), y: random.i(0, full.height - cropH), width: cropW, height: cropH))
    let target = random.i(90, 520)
    check("downscale") { b, h in h.bitmap(crop.downscaled(maxDimension: target, backend: b)) }
    let picture = crop.downscaled(maxDimension: target, backend: .swift)
    let (opaque, alpha) = paste(picture, &random)
    let w = picture.width, height = picture.height
    guard let context = AnalysisContext(bitmap: opaque, analysisMaxDimension: random.i(48, 256)) else { return }

    // Cut-out.
    await check("subjectMask") { b, h in
        let m = await BorderBackgroundSubjectMaskProvider(backend: b).masks(for: context)
        h.plane(m?.analysis); h.plane(m?.extraction)
    }
    let analysisMask = rough(alpha.resized(width: context.analysis.width, height: context.analysis.height), &random)
    if analysisMask.width != w || analysisMask.height != height { check("subjectMask.upsample") { b, h in
        h.plane(SubjectMaskResampling.guidedUpsampled(analysisMask, lowResolutionGuide: context.analysis, fullResolutionGuide: opaque, backend: b))
    } }
    let vision = rough(alpha, &random), model = rough(alpha, &random)
    check("maskRefinement") { b, h in
        let r = SubjectMaskBoundaryRefinement.refine(vision, image: opaque, backend: b)
        h.plane(r.mask); h.f(r.removedFraction); h.f(r.edgeAlignmentBefore); h.f(r.edgeAlignmentAfter); h.add(r.accepted ? 1 : 0); h.f(r.tolerance)
    }
    check("maskFusion") { b, h in
        let r = SubjectMaskFusion.fuse(vision: vision, model: model, backend: b)
        h.plane(r?.mask); h.f(r?.agreement ?? -1); h.plane(SubjectMaskFusion.modelOnly(model, backend: b))
    }
    check("subjectCandidates") { b, h in
        let list = SubjectCandidates.candidates(in: analysisMask, backend: b)
        for c in list {
            h.add(UInt64(c.id))
            let m = SubjectCandidates.mask(in: analysisMask, selecting: c.id, backend: b)
            h.plane(m)
            if let m { h.plane(SubjectCandidates.extractionMask(vision, supportedBy: m, backend: b)) }
        }
        h.plane(SubjectCandidates.mask(in: analysisMask, selecting: 9_999, backend: b))
    }

    // Face.
    let estimated = await AnimeFaceEstimator(backend: .swift).estimateLayout(context: context, subjectMask: analysisMask)
    await check("faceEstimate") { b, h in
        h.layout(await AnimeFaceEstimator(backend: b).estimateLayout(context: context, subjectMask: analysisMask))
    }
    let template = FaceLayout(
        headRect: CGRect(x: Double(w) * 0.25, y: Double(height) * 0.06, width: Double(w) * 0.5, height: Double(height) * 0.4),
        eyeLeftRect: CGRect(x: Double(w) * 0.33, y: Double(height) * 0.24, width: Double(w) * 0.12, height: Double(height) * 0.08),
        eyeRightRect: CGRect(x: Double(w) * 0.55, y: Double(height) * 0.24, width: Double(w) * 0.12, height: Double(height) * 0.08),
        mouthRect: CGRect(x: Double(w) * 0.45, y: Double(height) * 0.36, width: Double(w) * 0.1, height: Double(height) * 0.04), confidence: 0.6)
    let base = random.chance(0.7) ? (estimated ?? template) : template
    let amount = random.chance(0.15) ? 0.9 : 0.12
    var layout = FaceLayout(headRect: jitter(base.headRect, amount, &random), eyeLeftRect: jitter(base.eyeLeftRect, amount, &random),
                            eyeRightRect: jitter(base.eyeRightRect, amount, &random), mouthRect: jitter(base.mouthRect, amount, &random),
                            confidence: random.f(0, 1))
    if random.chance(0.7) { layout.eyeLeftLandmarks = lids(layout.eyeLeftRect, &random); layout.eyeRightLandmarks = lids(layout.eyeRightRect, &random) }
    if random.chance(0.15) { layout.eyeLeftHidden = true; layout.eyeLeftLandmarks = [] }
    if random.chance(0.15) { layout.eyeRightHidden = true; layout.eyeRightLandmarks = [] }
    if layout.eyeLeftHidden || layout.eyeRightHidden { hiddenEyes += 1 }
    check("faceReview") { b, h in
        let r = FaceLayoutReviewer.review(layout: layout, subjectMask: analysisMask, imageWidth: w, imageHeight: height, backend: b)
        h.f(r.confidence); for i in r.issues { h.s("\(i)") }
    }
    var points: [[CGFloat]] = []
    let head = layout.headRect
    let hiddenSide = random.chance(0.3) ? random.i(0, 1) : -1
    for k in 0..<28 {
        let weak = random.chance(0.1) || (hiddenSide >= 0 && (hiddenSide == 0 ? (11...16) : (17...22)).contains(k))
        let score = weak ? random.d(0, 0.4) : random.d(0.4, 1)
        let eye = [layout.eyeLeftRect, layout.eyeRightRect][k % 2]
        let box = k < 11 ? head : (k < 23 ? eye : layout.mouthRect)
        points.append([CGFloat(random.d(Double(box.minX), Double(box.maxX))), CGFloat(random.d(Double(box.minY), Double(box.maxY))), CGFloat(score)])
    }
    let detection = AnimeLandmarkLayout.Detection(bbox: [head.minX, head.minY, head.maxX, head.maxY], score: 0.9, keypoints: points)
    check("landmarkLayout") { b, h in
        h.layout(AnimeLandmarkLayout.layout(width: CGFloat(w), height: CGFloat(height), faces: [detection], minimumDetectionScore: 0.3, backend: b))
    }

    // Plan, layers, rig.
    check("partPlan") { b, h in h.plan(PartPlanner.plan(layout: layout, subjectMask: analysisMask, imageWidth: w, imageHeight: height, backend: b)) }
    let plan = PartPlanner.plan(layout: layout, subjectMask: analysisMask, imageWidth: w, imageHeight: height, backend: .swift)
    let holeRect = jitter(plan.eyeLeftRect.union(plan.mouthRect), 0.3, &random)
    let rx = max(1, Float(holeRect.width) * 0.4), ry = max(1, Float(holeRect.height) * 0.4)
    check("holeFiller") { b, h in
        var image = picture
        HoleFiller.fillHole(in: &image, region: holeRect, backend: b) { x, y in
            let dx = (Float(x) - rx * 1.2) / rx, dy = (Float(y) - ry * 1.2) / ry
            return dx * dx + dy * dy <= 1
        }
        h.bitmap(image)
    }
    let (mascotBitmap, mascotMask) = mascot(&random)
    let mascotScaleY: CGFloat? = random.chance(0.5) ? 1.35 : nil
    check("mascotFace") { b, h in
        h.layout(MascotFaceEstimator.layout(
            bitmap: mascotBitmap, subjectMask: mascotMask,
            scaleToOriginal: 1.5, scaleYToOriginal: mascotScaleY,
            imageWidth: 240, imageHeight: mascotScaleY == nil ? 159 : 143, backend: b))
    }
    check("matteCleanup.apply") { b, h in
        let r = MatteCleanup.apply(source: opaque, mask: vision, plan: plan, backend: b)
        h.bitmap(r.source); h.plane(r.mask)
    }
    check("matteCleanup.build") { b, h in
        let build = RigLayerBuilder.build(source: opaque, extractionMask: vision, plan: plan,
                                          maskIsAuthoritative: false,
                                          poseSweep: PoseSweepPlan(yawDegrees: [0], pitchDegrees: [0], rasterResolution: 32),
                                          backend: b)
        h.bitmap(build.cleanedSource); h.bitmap(build.layers["body"])
    }
    let mesh = DeformableMesh.grid(rect: plan.mouthRect, columns: 4, rows: 4)
    check("mouthKeyforms") { b, h in h.keys(LayerFactory.mouthWarpKeyforms(mesh: mesh, backend: b)) }
    var source = random.chance(0.5) ? picture : opaque
    if random.chance(0.6) {
        if !layout.eyeLeftHidden { drawEye(&source, layout.eyeLeftRect, &random) }
        if !layout.eyeRightHidden { drawEye(&source, layout.eyeRightRect, &random) }
    }
    let cut = random.chance(0.5) ? alpha : vision
    let sharpen = random.chance(0.5)
    let inpainted: Bitmap? = random.chance(0.25) ? opaque : nil
    check("layers.repairMask") { b, h in h.bitmap(LayerFactory.occlusionRepairMask(source: source, subjectMask: cut, plan: plan, sharpenMaskEdges: sharpen, backend: b)) }
    // One line per layer, so a difference names the layer it is in.
    let t0 = Date()
    let a = LayerFactory.extract(source: source, subjectMask: cut, plan: plan, sharpenMaskEdges: sharpen, inpaintedSource: inpainted, backend: .swift)
    let t1 = Date()
    RustCoreActivity.beginThreadCapture()
    let r = LayerFactory.extract(source: source, subjectMask: cut, plan: plan, sharpenMaskEdges: sharpen, inpaintedSource: inpainted, backend: .rust)
    let t2 = Date()
    let used = RustCoreActivity.threadCounts(.layers).rust > 0
    RustCoreActivity.endThreadCapture()
    func layer(_ name: String, _ hash: (ExtractedLayers, inout Bits) -> Void) {
        var x = Bits(), y = Bits()
        hash(a, &x); hash(r, &y)
        finish("layers." + name, x, y, t1.timeIntervalSince(t0), t2.timeIntervalSince(t1), used)
    }
    layer("body") { $1.bitmap($0.body) }
    layer("neckSeam") { $1.bitmap($0.neckSeam) }
    layer("head") { $1.bitmap($0.head) }
    layer("eyeLeft") { $1.bitmap($0.eyeLeft) }
    layer("eyeRight") { $1.bitmap($0.eyeRight) }
    layer("mouth") { $1.bitmap($0.mouth) }
    layer("mouthCavity") { $1.bitmap($0.mouthCavity) }
    layer("pupils") { $1.pupil($0.eyeLeftPupil); $1.pupil($0.eyeRightPupil) }
    for s in [a.eyeLeftPupil, a.eyeRightPupil] where s != nil { splitIrises += 1 }

    let (hairRig, hairLayers) = followingHairScene(&random)
    check("followingHair") { b, h in
        let result = FollowingHair.apply(rig: hairRig, layers: hairLayers, backend: b)
        h.add(result == nil ? 0 : 1)
        if let result {
            h.rig(result.rig)
            h.layers(result.layers)
            if result.layers[SideHairRegion.partID] != nil { sideHairSeen += 1 }
        }
    }

    // Depth and pose checks.
    let side = rough(analysisMask, &random)
    let thickness: ThicknessProfile? = random.chance(0.8) ? ThicknessProfile.fromSideMask(side) : nil
    check("silhouetteDepth") { b, h in h.floats(SilhouetteDepthEstimator(backend: b).estimate(frontMask: analysisMask, sideThickness: thickness).values) }
    check("ribbonDepth") { b, h in
        let e = FaceAwareRibbonDepthEstimator(backend: b)
        let d = e.estimate(frontMask: analysisMask, sideThickness: thickness, plan: plan, source: opaque)
        h.floats(d.values)
    }
    let depth = FaceAwareRibbonDepthEstimator(backend: .swift).estimate(frontMask: analysisMask, sideThickness: thickness, plan: plan, source: opaque)
    let cap: Float? = random.chance(0.5) ? random.f(2, 80) : nil
    let resolution = random.i(12, 30)
    check("bindingDepth") { b, h in
        let rig = BindingSynthesizer.makeDepthRig(plan: plan, depthMap: depth, maximumHeadDepthPixels: cap, headMeshResolution: resolution, backend: b)
        for part in rig.parts { h.s(part.id); h.floats(part.mesh.depths); h.add(UInt64(part.deformations.count)) }
    }
    let depthRig = BindingSynthesizer.makeDepthRig(plan: plan, depthMap: depth, maximumHeadDepthPixels: cap, headMeshResolution: resolution, backend: .swift)
    let rig = random.chance(0.5) ? depthRig : BindingSynthesizer.makeRig(plan: plan)
    var coverage: [String: FloatPlane] = [:]
    for part in rig.parts { coverage[part.id] = source.cropped(to: part.rect).alphaPlane() }
    let evaluated = DeformationEvaluator3D(rig: rig, backend: .swift).evaluate(parameters: [.angleX: random.f(-25, 25), .angleY: random.f(-8, 8), .angleZ: random.f(-10, 10)])
    let raster = random.i(32, 256)
    check("integrity") { b, h in
        h.metrics(RigIntegrityMetrics.measure(rig: rig, evaluatedVertices: evaluated, alphaCoverageByPartID: coverage, unknownCoverageByPartID: [:], rasterResolution: raster, backend: b))
    }
    if random.chance(0.1) {
        var unknownCoverage: [String: FloatPlane] = [:]
        for (id, plane) in coverage {
            var u = plane
            for i in u.values.indices where i % 7 == 0 { u.values[i] *= 0.5 }
            unknownCoverage[id] = u
        }
        let sweepPlan = PoseSweepPlan.supportedHead
        check("poseSweep") { b, h in
            let r = PoseSweepValidator.validate(rig: rig, plan: sweepPlan, alphaCoverageByPartID: coverage,
                                                unknownCoverageByPartID: unknownCoverage, backend: b)
            h.limits(r.validatedPoseLimits); h.limits(r.safetyPoseLimits)
            for sample in sweepPlan.samples {
                if let m = r.metricsByPose[sample] { h.metrics(m) } else { h.add(0xFFFF) }
                h.s(r.dispositionsByPose[sample]?.rawValue ?? "missing")
            }
        }
    }
    await check("pairColor") { b, h in
        let r = await QualityPairInspector.assess(front: (context, analysisMask), side: (context, side), faceEstimator: AnimeFaceEstimator(backend: .swift), sideFileName: "side.png", backend: b)
        h.s("\(r)")
    }
}

func load(_ path: String) -> Bitmap? {
    guard let image = try? PortableRigImage(data: Data(contentsOf: URL(fileURLWithPath: path))) else { return nil }
    return LayeredRigging.bitmap(from: image)
}
func report() {
    print("kernel".padding(toLength: 22, withPad: " ", startingAt: 0) + "same  different  not-Rust   swift ms    rust ms  first different seeds")
    var bad = 0
    for name in order {
        let t = tally[name]!, n = Double(t.same + t.different)
        bad += t.different + t.leftRust
        print(name.padding(toLength: 22, withPad: " ", startingAt: 0)
            + String(format: "%4d  %9d  %8d  %9.3f  %9.3f  ", t.same, t.different, t.leftRust, t.swift / n * 1000, t.rust / n * 1000)
            + t.seeds.map(String.init).joined(separator: ","))
    }
    print(bad == 0 ? "PASS" : "NOT YET: \(bad)")
}

let args = Array(CommandLine.arguments.dropFirst())
if args.count >= 3, let from = Int(args[0]), let to = Int(args[1]) {
    let pictures = args[2...].compactMap(load)
    guard !pictures.isEmpty else { print("no readable pictures"); exit(2) }
    for s in from..<to {
        seed = s
        var random = Random(state: UInt64(s) &* 0x2545_F491_4F6C_DD1D)
        await compare(pictures[s % pictures.count], &random)
    }
    print("split irises seen: \(splitIrises), hidden eyes seen: \(hiddenEyes)")
    print("following hair side layers seen: \(sideHairSeen)")
    report()
} else {
    print("usage: rig-compare FROM TO PICTURE.png ...")
    exit(2)
}
