import ArilsCore
import ArilsMotion
import ArilsPlayer
import Foundation
import PetRuntime

struct R { var s: UInt64
    mutating func n() -> UInt64 { s &+= 0x9E3779B97F4A7C15; var z = s; z = (z ^ (z >> 30)) &* 0xBF58476D1CE4E5B9; z = (z ^ (z >> 27)) &* 0x94D049BB133111EB; return z ^ (z >> 31) }
    mutating func f(_ a: Float, _ b: Float) -> Float { a + (b - a) * Float(n() >> 40) / Float(1 << 24) }
    mutating func i(_ k: Int) -> Int { Int(n() % UInt64(k)) }
    mutating func p(_ x: Float) -> Bool { f(0, 1) < x }
    mutating func odd(_ a: Float, _ b: Float, _ bad: Float) -> Float { p(bad) ? [Float.nan, .infinity, -.infinity, 1e30, -1e30, 0][i(6)] : f(a, b) }
}
func same(_ a: Float, _ b: Float) -> Bool { a.bitPattern == b.bitPattern || (a.isNaN && b.isNaN) }
func hash(_ d: [UInt8], _ h: inout UInt64) { d.withUnsafeBytes { p in let w = p.bindMemory(to: UInt64.self); for x in w { h = (h ^ x) &* 0x100000001b3; h ^= h >> 29 } } }
let args = CommandLine.arguments
if args[1] == "refused" { refusedPicture(args[2], args[3]); RustCoreActivity.reportToStandardError(); exit(0) }
if args[1] == "surface-time" { surfaceTime(Array(args.dropFirst(2))); exit(0) }
let mode = args[1], lo = Int(args[2])!, hi = Int(args[3])!
let files = Array(args.dropFirst(4))
func archive(_ f: String) -> AvatarArchive { try! AvatarArchive(data: Data(contentsOf: URL(fileURLWithPath: f))) }

switch mode {
case "motion":
    var bad = 0, frames = 0, notRust = 0
    for seed in lo..<hi {
        var r = R(s: UInt64(seed) &* 77 &+ 5)
        var c = MotionController.Configuration(seed: r.n())
        c.personality = MotionPersonality.presets[r.i(MotionPersonality.presets.count)].personality
        c.microActionsEnabled = r.p(0.8); c.headTurnGain = r.p(0.3) ? 2 : r.f(0.5, 2.5); c.sneezeInterval = r.p(0.5) ? 20 : 240
        let outs: [ParameterID] = [.hairFrontSway, .hairBackSway, .neckwearSway, .objectsSway, .hemSway, .tailSway, .wingSway]
        if r.p(0.8) { c.swayChannels = (0..<r.i(10)).map { _ in SwayChannelSettings(output: outs[r.i(7)], frequency: r.odd(0.02, 14, 0.05), dampingRatio: r.odd(-0.2, 2.4, 0.05), headDrive: r.odd(-12, 12, 0.05), breeze: r.odd(-1, 11, 0.05)) } }
        let drop = r.p(0.3) ? r.i(12) : 0
        let d = Array(StandardParameters.all.dropLast(drop)) + (r.p(0.5) ? ClothPullParameters.descriptors("a") : [])
        let a = MotionController(descriptors: d, configuration: c, backend: .swift), b = MotionController(descriptors: d, configuration: c, backend: .rust)
        var t = Double(r.f(0, 5000)), k = 0, inp = MotionInputs(), wrong = 0
        let nan: Float = seed % 2 == 0 ? 0 : 0.02
        for step in 0..<3600 {
            if k == 0 { // a new situation
                k = 1 + r.i(240); inp = MotionInputs()
                inp.behavior = [.idle, .listening, .thinking, .surprised, .idle][r.i(5)]
                inp.isSpeaking = r.p(0.3); inp.energy = r.odd(0, 1.2, nan)
                if r.p(0.2) { inp.hesitation = r.odd(-0.2, 1.2, nan) }; if r.p(0.3) { inp.listenerVoiceLevel = r.odd(0, 1, nan) }
                if r.p(0.2) { inp.headPitch = r.odd(-20, 20, nan) }
                if r.p(0.15) { a.requestSneeze(); b.requestSneeze() }
            }
            k -= 1
            if r.p(0.7) { inp.pointer = r.p(0.02) ? nil : SIMD2(r.odd(-1.4, 1.4, nan), r.odd(-1.4, 1.4, nan)) }
            if r.p(0.02) { inp.petting = PettingInput(position: SIMD2(r.odd(-1, 1, nan), r.odd(-1, 1, nan)), velocity: SIMD2(r.odd(-4, 4, nan), r.odd(-4, 4, nan))) } else if r.p(0.02) { inp.petting = nil }
            if inp.isSpeaking && r.p(0.6) { inp.lipSync = LipSyncFrame(open: r.odd(-0.1, 1.1, nan), form: r.odd(-1.2, 1.2, nan), smoothing: r.odd(0, 1, nan)) }
            if r.p(0.02) { inp.faceTracking = FaceTrackingInput(yawDegrees: r.odd(-60, 60, nan), pitchDegrees: r.odd(-40, 40, nan), rollDegrees: r.odd(-40, 40, nan), leftEyeAspectRatio: r.odd(0, 0.5, nan), rightEyeAspectRatio: r.odd(0, 0.5, nan), mouthAspectRatio: r.odd(0, 1, nan), confidence: r.odd(0, 1, nan)); inp.faceTrackingBlend = r.odd(-0.1, 1.1, nan) } else if r.p(0.01) { inp.faceTracking = nil }
            if r.p(0.02) { let n = ["a", "b", "c"][r.i(3)]
                inp.tug = TugInput(grab: ClothPullParameters.grab(n), grabY: ClothPullParameters.grabY(n), pull: ClothPullParameters.pull(n), pullX: ClothPullParameters.pullX(n), pullY: ClothPullParameters.pullY(n), grabValue: SIMD2(r.odd(-0.2, 1.2, nan), r.odd(-0.2, 1.2, nan)), offset: SIMD2(r.odd(-1.5, 1.5, nan), r.odd(-1.5, 1.5, nan)))
            } else if r.p(0.02) { inp.tug = nil }
            let x = a.update(at: t, inputs: inp), y = b.update(at: t, inputs: inp)
            frames += 1
            if x.count != y.count || x.contains(where: { y[$0.key] == nil || !same($0.value, y[$0.key]!) }) {
                wrong += 1
                if wrong == 1 { print("seed \(seed) step \(step):", x.filter { y[$0.key] == nil || !same($0.value, y[$0.key]!) }.map { "\($0.key.rawValue) \($0.value) vs \(y[$0.key] ?? -999)" }.sorted().prefix(4)) }
            }
            if a.appliedBehavior != b.appliedBehavior { wrong += 1 }
            t += r.p(0.01) ? Double(r.f(0.2, 6)) : (r.p(0.01) ? 0 : Double(r.f(0.004, 0.034)))
        }
        if !b.usesRust { notRust += 1 }
        if wrong > 0 { bad += 1 }
    }
    print("motion: \(hi - lo) sessions, \(frames) frames, different sessions \(bad), left Rust \(notRust)")

case "deform":
    var bad = 0, evals = 0, notRust = 0
    for f in files { for seed in lo..<hi {
        var r = R(s: UInt64(seed) &* 131 &+ UInt64(truncatingIfNeeded: f.hashValue & 0) &+ 9)
        var rig = archive(f).rig
        if seed % 4 != 0 { for i in rig.parts.indices where r.p(0.5) { // features ordinary rigs lack
            let n = rig.parts[i].mesh.vertices.count, id = rig.parts[i].id
            if r.p(0.6) { rig.parts[i].deformations.append(.clothPinch(ClothPinch(heldX: ClothPullParameters.grab(id), heldY: ClothPullParameters.grabY(id), pull: ClothPullParameters.pull(id), leanX: ClothPullParameters.pullX(id), leanY: ClothPullParameters.pullY(id), radius: r.odd(5, 200, 0.05), gather: SIMD2(r.f(0, 1), r.f(0, 1)), reach: SIMD2(r.f(-40, 40), r.f(-40, 40)), freedom: (0..<max(0, n - (r.p(0.3) ? r.i(5) : 0))).map { _ in r.odd(0, 1, 0.02) }))) }
            if r.p(0.4) { let xs: [Float] = [-30, 0, 30], ys: [Float] = r.p(0.5) ? [0] : [-20, 0, 20]; var keys: [WarpKeyformKey] = []
                for x in xs { for y in ys where !r.p(0.15) { keys.append(WarpKeyformKey(parameterXValue: x, parameterYValue: y, vertexOffsets: (0..<max(0, n - (r.p(0.3) ? r.i(n + 1) : 0))).map { _ in SIMD2(r.f(-9, 9), r.f(-9, 9)) })) } }
                rig.parts[i].deformations.insert(.warpKeyform(parameterX: .angleX, parameterY: .angleY, keys: keys), at: r.i(rig.parts[i].deformations.count + 1)) }
        } }
        if seed % 2 == 1 { deepen(&rig, &r) }
        let a = DeformationEvaluator3D(rig: rig, backend: .swift), b = DeformationEvaluator3D(rig: rig, backend: .rust)
        var ids = StandardParameters.all.map(\.id); for p in rig.parts { ids += ClothPullParameters.descriptors(p.id).map(\.id) }
        var wrong = 0
        for step in 0..<40 {
            var q: [ParameterID: Float] = [:]
            for id in ids where r.p(0.8) { let d = StandardParameters.all.first { $0.id == id }; q[id] = r.odd((d?.minimum ?? -1.1) * 1.2, (d?.maximum ?? 1.1) * 1.2, step % 5 == 0 ? 0.02 : 0) }
            let x = a.evaluate(parameters: q), y = b.evaluate(parameters: q); evals += 1
            var w = x.count != y.count
            for (id, v) in x { let u = y[id] ?? []; if u.count != v.count || zip(u, v).contains(where: { !same($0.x, $1.x) || !same($0.y, $1.y) || !same($0.z, $1.z) }) { w = true; if wrong == 0 { print("deform \(URL(fileURLWithPath: f).deletingLastPathComponent().lastPathComponent) seed \(seed) step \(step) part \(id)") }; wrong += 1 } }
            if w { wrong += 1 }
        }
        if !b.usesRust { notRust += 1 }
        if wrong > 0 { bad += 1 }
    } }
    print("deform: \(evals) evaluations, different rigs \(bad), left Rust \(notRust)")

case "raster", "full":
    var bad = 0, frames = 0, grabs = 0, notRust = 0, total: UInt64 = 14695981039346656037
    for f in files { for seed in lo..<hi {
        var r = R(s: UInt64(seed) &* 977 &+ 3)
        var ar = archive(f)
        if mode == "raster" && seed % 7 == 6, let k = ar.texturePNGs.keys.sorted().dropFirst(r.i(ar.texturePNGs.count)).first { ar.texturePNGs[k] = Data([1, 2, 3]) } // an unreadable picture
        if seed % 2 == 1 { deepen(&ar.rig, &r) }
        let wide = r.p(0.4), hair = r.p(0.4), size = [(260, 340), (120, 160), (640, 840), (333, 217), (90, 400)][r.i(5)]
        let scale: Float = r.p(0.5) ? 1 : r.f(0.5, 2), frame: CGRect? = r.p(0.25) ? CGRect(x: Double(r.f(-20, 40)), y: Double(r.f(-20, 40)), width: Double(r.f(60, 400)), height: Double(r.f(60, 400))) : nil
        let players = (mode == "raster" ? [CoreBackend.swift, .rust] : [.automatic]).map { b in let p = PetPlayer(archive: ar, wideHeadMovement: wide, followingHair: hair, rasterBackend: b); p.visualScale = scale; p.imageFrame = frame; return p }
        var c = players.map { _ in PetCanvas(width: size.0, height: size.1) }
        var t = Double(r.f(0, 100)), wrong = 0, down = false, at = SIMD2<Float>(0, 0)
        for _ in 0..<24 {
            if r.p(0.3) { var o: [ParameterID: Float] = [:]
                if r.p(0.6) { o[.eyeLeftOpen] = r.odd(0, 1, 0.03); o[.eyeRightOpen] = r.f(0, 0.5) }
                if r.p(0.5) { o[.angleX] = r.f(-40, 40); o[.angleY] = r.f(-30, 30); o[.angleZ] = r.f(-20, 20) }
                for p in players { p.parameterOverrides = o } }
            if !down && r.p(0.4) { at = SIMD2(r.f(0.2, 0.8) * Float(size.0), r.f(0.1, 0.95) * Float(size.1))
                let g = players.map { $0.pointerPressed(at: at, canvasWidth: size.0, canvasHeight: size.1) }
                if Set(g).count > 1 { wrong += 1 }; down = g[0]; if down { grabs += 1 }
            } else if down && r.p(0.12) { for p in players { p.pointerReleased() }; down = false }
            at += SIMD2(r.f(-14, 14), r.f(-14, 14)); t += r.p(0.03) ? 4 : Double(r.f(0, 0.1))
            let op: Float = r.p(0.2) ? r.odd(0, 1, 0.1) : 1
            for i in players.indices { if r.s % 3 != 0 || down { players[i].pointerMoved(to: at, canvasWidth: size.0, canvasHeight: size.1, time: t) }; players[i].render(into: &c[i], time: t, opacity: op) }
            frames += 1
            if c.count == 2 && c[0].bgra != c[1].bgra { if wrong == 0 { print("raster \(f.suffix(24)) seed \(seed) differs; size \(size) scale \(scale) wide \(wide) hair \(hair) down \(down)") }; wrong += 1 }
            hash(c[0].bgra, &total)
        }
        if mode == "raster" && !players[1].usesRustRasterizer { notRust += 1 }
        if wrong > 0 { bad += 1 }
    } }
    print("\(mode): \(frames) frames, \(grabs) grabs, different sessions \(bad), left Rust \(notRust), hash \(String(total, radix: 16))")
case "surface": surfaceMode(files, lo, hi)
default: break
}
RustCoreActivity.reportToStandardError()
