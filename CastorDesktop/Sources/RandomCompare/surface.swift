import ArilsCore
import ArilsPlayer
import Foundation
import PetRuntime
import simd

// Bit-exact text of any grip / pose / mesh, internal fields included.
func bt(_ f: Float) -> String { f.isNaN ? "nan" : String(f.bitPattern, radix: 16) }
func dump(_ v: Any) -> String {
    switch v {
    case let f as Float: return bt(f)
    case let s as SIMD2<Float>: return bt(s.x) + "," + bt(s.y)
    case let s as SIMD3<Float>: return bt(s.x) + "," + bt(s.y) + "," + bt(s.z)
    default: return "\(v)"
    }
}
func fields(_ x: Any) -> String { Mirror(reflecting: x).children.filter { $0.label != "usesRust" && $0.label != "backend" && $0.label != "grip" }.map { "\($0.label ?? "")=\(dump($0.value))" }.joined(separator: " ") }
func gripText(_ g: SurfaceGrip?) -> String { g.map { fields($0) } ?? "nil" }
func poseText(_ p: SurfacePose?) -> String { p.map { fields($0) + " | " + fields($0.grip) } ?? "nil" }
func clothText(_ g: ClothGrip?) -> String { g.map { fields($0) } ?? "nil" }
func sameMesh(_ a: SurfacePatch.Mesh?, _ b: SurfacePatch.Mesh?) -> Bool {
    guard let a, let b else { return a == nil && b == nil }
    return a.indices == b.indices && a.positions.count == b.positions.count && a.uvs.count == b.uvs.count && a.light.count == b.light.count
        && zip(a.positions, b.positions).allSatisfy { same($0.x, $1.x) && same($0.y, $1.y) && same($0.z, $1.z) }
        && zip(a.uvs, b.uvs).allSatisfy { same($0.x, $1.x) && same($0.y, $1.y) } && zip(a.light, b.light).allSatisfy { same($0, $1) }
}

func surfaceMode(_ files: [String], _ lo: Int, _ hi: Int) {
    var hits = 0, misses = 0, meshes = 0, steps = 0, postures = 0, cloth = 0, recoil = 0, wrong: [String: Int] = [:], kinds: [String: Int] = [:], leftRust = 0
    func bad(_ what: String, _ detail: @autoclosure () -> String) { wrong[what, default: 0] += 1; if wrong[what]! <= 2 { print("DIFF \(what): \(detail())") } }
    let names = ["neckwearParts", "wingsParts", "tailParts", "objectsParts", "earwearParts", "armLeftParts", "armRightParts", "hemParts", "neckSeam", "eyebrowParts"]
    for f in files { for seed in lo..<hi {
        var r = R(s: UInt64(seed) &* 6151 &+ 11)
        var rig = try! AvatarArchive(data: Data(contentsOf: URL(fileURLWithPath: f))).rig
        if seed % 3 != 0 { // layers, pins and depths an ordinary rig lacks
            var fresh = names; fresh.removeAll { n in rig.parts.contains { $0.id == n } }
            guard let body = rig.parts.first(where: { $0.kind == .body }) else { continue }
            for _ in 0..<r.i(6) where !fresh.isEmpty {
                let id = fresh.remove(at: r.i(fresh.count)), b = body.rect
                let q = CGRect(x: b.minX + b.width * Double(r.f(-0.1, 0.7)), y: b.minY + b.height * Double(r.f(0, 0.7)), width: b.width * Double(r.f(0.1, 0.6)), height: b.height * Double(r.f(0.1, 0.6)))
                var ops: [DeformationOp] = []
                if r.p(0.8), id.hasPrefix("arm") { ops.append(.rotate(parameter: id == "armLeftParts" ? .armLeftAngle : .armRightAngle, pivot: SIMD2(r.f(0, 1), r.f(0, 1)), degreesPerUnit: r.f(-1, 1))) }
                rig.parts.append(AvatarPart(id: id, kind: .accessory, rect: q, zOrder: r.i(16) - 2, mesh: .grid(rect: q, columns: 1 + r.i(9), rows: 1 + r.i(9)), deformations: ops))
            }
            for k in 0..<r.i(4) { // hair locks, on and beside the head
                guard let head = rig.parts.first(where: { $0.kind == .head })?.rect else { break }
                let q = CGRect(x: head.minX + head.width * Double(r.f(-0.4, 0.6)), y: head.minY + head.height * Double(r.f(-0.2, 0.6)), width: head.width * Double(r.f(0.2, 1.2)), height: head.height * Double(r.f(0.3, 2)))
                rig.parts.append(AvatarPart(id: "lock\(k)", kind: r.p(0.6) ? .hairFront : .hairBack, rect: q, zOrder: r.i(14) - 2, mesh: .grid(rect: q, columns: 1 + r.i(9), rows: 1 + r.i(9)), deformations: []))
            }
            for i in rig.parts.indices {
                let n = rig.parts[i].mesh.vertices.count, id = rig.parts[i].id
                if r.p(0.5) { let base = r.p(0.4) ? r.f(0, 0.16) : r.f(0, 1); rig.parts[i].deformations.append(.clothPinch(ClothPinch(heldX: ClothPullParameters.grab(id), heldY: ClothPullParameters.grabY(id), pull: ClothPullParameters.pull(id), leanX: ClothPullParameters.pullX(id), leanY: ClothPullParameters.pullY(id), radius: r.f(5, 200), gather: SIMD2(r.f(0, 1), r.f(0, 1)), reach: SIMD2(r.f(-10, 40), r.f(-10, 40)), freedom: (0..<max(0, n - (r.p(0.1) ? 1 : 0))).map { _ in r.p(0.7) ? base : r.odd(0, 1, 0.02) }))) }
                if r.p(0.1) { rig.parts[i].opacity = r.odd(0, 1, 0.2) }
            }
        }
        if seed % 2 == 1 { deepen(&rig, &r) }
        // Texture alpha: smooth blobs with holes and rows that change with the part.
        let salt = r.f(0, 9), hole = r.f(0, 0.4)
        func alpha(_ id: String, _ uv: SIMD2<Float>) -> Float {
            let k = Float(id.utf8.reduce(0) { ($0 &* 31 &+ Int($1)) & 1023 }) * 0.01 + salt
            let v = 0.6 + 0.5 * sin(uv.x * 9 + k) * cos(uv.y * 7 - k) - hole
            return min(1, max(0, uv.x < 0 || uv.y < 0 || uv.x > 1 || uv.y > 1 ? 0 : v))
        }
        let ids = StandardParameters.all, W = Float(rig.imageWidth), H = Float(rig.imageHeight)
        let evaluator = DeformationEvaluator3D(rig: rig, backend: .swift)
        for _ in 0..<6 {
            var q: [ParameterID: Float] = [:]
            for d in ids where r.p(0.5) { q[d.id] = r.f(d.minimum, d.maximum) }
            var verts = evaluator.evaluate(parameters: q)
            if r.p(0.1), let k = verts.keys.sorted().first { verts[k] = nil }
            if r.p(0.1), let k = verts.keys.sorted().last { verts[k]!.removeLast() }
            if r.p(0.1), let k = verts.keys.sorted().dropFirst(1).first, !verts[k]!.isEmpty { verts[k]![r.i(verts[k]!.count)].x = r.odd(0, 9, 1) }
            func spot() -> SIMD2<Float> {
                if r.p(0.03) { return SIMD2(r.odd(0, W, 0.5), r.odd(0, H, 0.5)) }
                let p = rig.parts[r.i(rig.parts.count)]; guard r.p(0.8), let v = verts[p.id], !v.isEmpty else { return SIMD2(r.f(0, W), r.f(0, H)) }
                let c = v[r.i(v.count)]; return SIMD2(c.x + r.f(-12, 12), c.y + r.f(-12, 12))
            }
            for _ in 0..<12 {
                let at = spot()
                let a = SurfaceGrip.hit(rig: rig, vertices: verts, parameters: q, pose: nil, at: at, backend: .swift, alpha: alpha)
                let b = SurfaceGrip.hit(rig: rig, vertices: verts, parameters: q, pose: nil, at: at, backend: .rust, alpha: alpha)
                if gripText(a) != gripText(b) { bad("hit", "\(f.suffix(20)) seed \(seed) at \(at)\n  \(gripText(a))\n  \(gripText(b))") }
                let ca = ClothGrip.grab(rig: rig, at: at, backend: .swift, covers: { alpha($0.id, $1 / SIMD2(W, H)) > 0.3 })
                let cb = ClothGrip.grab(rig: rig, at: at, backend: .rust, covers: { alpha($0.id, $1 / SIMD2(W, H)) > 0.3 })
                if clothText(ca) != clothText(cb) { bad("cloth", "\(at) \(clothText(ca)) / \(clothText(cb))") }; if ca != nil { cloth += 1 }
                guard let a, let b else { misses += 1; continue }
                hits += 1; if !b.usesRust { leftRust += 1 }
                kinds[Mirror(reflecting: a).children.first { $0.label == "response" }.map { "\($0.value)" } ?? "?", default: 0] += 1
                guard r.p(0.35) else { continue }
                var x = SurfaceInteraction(backend: .swift), y = SurfaceInteraction(backend: .rust)
                x.begin(a); y.begin(b); var t = Double(r.f(0, 999)), hand = at, down = true
                for step in 0..<90 {
                    if down && r.p(0.7) { hand += SIMD2(r.f(-30, 30), r.f(-30, 30)); let m = r.p(0.02) ? SIMD2(r.odd(0, 9, 0.7), hand.y) : hand; x.move(to: m); y.move(to: m) }
                    if down && step > 20 && r.p(0.06) { x.end(); y.end(); down = false }
                    else if !down && r.p(0.03) { let g = r.p(0.2); x.begin(g ? nil : a); y.begin(g ? nil : b); down = !g }
                    t += r.p(0.04) ? [0, 4, -1, 0.3][r.i(4)] : Double(r.f(0.001, 0.05))
                    let now = r.p(0.01) ? Double.nan : t
                    x.update(at: now); y.update(at: now); steps += 1
                    if poseText(x.pose) != poseText(y.pose) || (x.held == nil) != (y.held == nil) { bad("motion", "seed \(seed) step \(step)\n  \(poseText(x.pose))\n  \(poseText(y.pose))"); break }
                    if !y.usesRust { leftRust += 1 }
                    guard let px = x.pose, let py = y.pose, r.p(0.15) else { continue }
                    var va = q, vb = q; if r.p(0.1) { va[.angleZ] = .nan; vb[.angleZ] = .nan }
                    px.applyPosture(to: &va); py.applyPosture(to: &vb); postures += 1
                    if va.count != vb.count || va.contains(where: { vb[$0.key] == nil || !same($0.value, vb[$0.key]!) }) { bad("posture", "seed \(seed) \(fields(px))") }
                    let cam = RenderProjectionContract(imageWidth: rig.imageWidth, imageHeight: rig.imageHeight)
                    let ma = SurfacePatch(pose: px, vertices: verts, projection: cam, backend: .swift), mb = SurfacePatch(pose: py, vertices: verts, projection: cam, backend: .rust)
                    if (ma == nil) != (mb == nil) { bad("patch-init", "seed \(seed)") }
                    if let ma, let mb { for p in rig.parts where p.id == px.grip.partID || r.p(0.1) { let v = verts[p.id] ?? []
                        let g = ma.deform(v, partID: p.id, uvs: p.mesh.uvs, indices: p.mesh.indices), h = mb.deform(v, partID: p.id, uvs: p.mesh.uvs, indices: p.mesh.indices)
                        if !sameMesh(g, h) { bad("deform", "\(f.suffix(20)) seed \(seed) part \(p.id) \(g?.positions.count ?? -1) vs \(h?.positions.count ?? -1)") }; if g != nil { meshes += 1 }
                    } }
                    let again = spot(), ra = SurfaceGrip.hit(rig: rig, vertices: verts, parameters: q, pose: px, at: again, backend: .swift, alpha: alpha), rb = SurfaceGrip.hit(rig: rig, vertices: verts, parameters: q, pose: py, at: again, backend: .rust, alpha: alpha)
                    recoil += 1; if gripText(ra) != gripText(rb) { bad("hit while pulled", "seed \(seed) at \(again)\n  \(gripText(ra))\n  \(gripText(rb))") }
                }
            }
        }
    } }
    print("surface: hits \(hits) misses \(misses) kinds \(kinds.sorted { $0.key < $1.key }) cloth \(cloth) steps \(steps) postures \(postures) meshes \(meshes) hits-while-pulled \(recoil); different \(wrong), left Rust \(leftRust)")
}

/// Time of one press, one frame's posture+motion and one frame's patch.
func surfaceTime(_ files: [String]) {
    for f in files {
        let rig = try! AvatarArchive(data: Data(contentsOf: URL(fileURLWithPath: f))).rig
        let v = DeformationEvaluator3D(rig: rig, backend: .swift).evaluate(parameters: [:]), cam = RenderProjectionContract(imageWidth: rig.imageWidth, imageHeight: rig.imageHeight)
        var line = "\(URL(fileURLWithPath: f).deletingLastPathComponent().lastPathComponent)/\(URL(fileURLWithPath: f).lastPathComponent) parts \(rig.parts.count) vertices \(rig.parts.reduce(0) { $0 + $1.mesh.vertices.count })"
        var r = R(s: 5), grip: SurfaceGrip?
        for _ in 0..<4000 { let g = SurfaceGrip.hit(rig: rig, vertices: v, parameters: [:], pose: nil, at: SIMD2(r.f(0, Float(rig.imageWidth)), r.f(0, Float(rig.imageHeight))), backend: .swift, alpha: { _, _ in 1 }); if let g, "\(g)".contains("fabric") || "\(g)".contains("hair") { grip = g; break } }
        guard let grip else { print(line, "no patch grip"); continue }
        func ms(_ n: Int, _ body: () -> Void) -> Double { var best = 1e9; for _ in 0..<5 { let s = DispatchTime.now().uptimeNanoseconds; for _ in 0..<n { body() }; best = min(best, Double(DispatchTime.now().uptimeNanoseconds - s) / 1e6 / Double(n)) }; return best }
        for b in [CoreBackend.swift, .rust] {
            let hit = ms(20) { _ = SurfaceGrip.hit(rig: rig, vertices: v, parameters: [:], pose: nil, at: grip.start, backend: b, alpha: { _, _ in 1 }) }
            var s = SurfaceInteraction(backend: b); s.begin(grip); s.move(to: grip.start + SIMD2(60, 30)); for i in 0..<30 { s.update(at: Double(i) / 60) }
            let pose = s.pose!, up = ms(500) { var q = s; q.update(at: 0.52); var p: [ParameterID: Float] = [:]; q.pose?.applyPosture(to: &p) }
            let frame = ms(20) { let m = SurfacePatch(pose: pose, vertices: v, projection: cam, backend: b); for p in rig.parts { _ = m?.deform(v[p.id]!, partID: p.id, uvs: p.mesh.uvs, indices: p.mesh.indices) } }
            line += String(format: " | %@ press %.3f ms, motion %.4f ms, patch %.3f ms", "\(b)", hit, up, frame)
        }
        print(line)
    }
}

/// Gives a flat character a rounded depth, as Quality and layered rigs have.
func deepen(_ rig: inout AvatarRig, _ r: inout R) {
    let big = Float(max(rig.imageWidth, rig.imageHeight))
    for i in rig.parts.indices {
        let q = rig.parts[i].rect, amp = r.f(-0.02, 0.12) * big, base = r.f(-0.05, 0.05) * big
        rig.parts[i].mesh.depths = rig.parts[i].mesh.vertices.map { v in
            let x = (v.x - Float(q.midX)) / max(1, Float(q.width) / 2), y = (v.y - Float(q.midY)) / max(1, Float(q.height) / 2)
            return base + amp * max(0, 1 - x * x - y * y) }
    }
}
