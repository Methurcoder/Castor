import ArilsCore
import ArilsPlayer
import Foundation
import PetRuntime
/// One part whose picture Rust refuses (wider than its limit) but Swift draws.
func refusedPicture(_ file: String, _ png: String) {
    var ar = try! AvatarArchive(data: Data(contentsOf: URL(fileURLWithPath: file)))
    let id = ar.rig.parts.first { $0.kind == .body }!.id
    ar.texturePNGs[id] = try! Data(contentsOf: URL(fileURLWithPath: png))
    var frames: [[UInt8]] = []
    for b in [CoreBackend.swift, .rust] {
        let p = PetPlayer(archive: ar, rasterBackend: b); var c = PetCanvas(width: 260, height: 340)
        p.render(into: &c, time: 0); frames.append(c.bgra)
        print("\(b): opaque pixels \(stride(from: 3, to: c.bgra.count, by: 4).filter { c.bgra[$0] > 200 }.count), still Rust \(p.usesRustRasterizer)")
    }
    print("same: \(frames[0] == frames[1])")
}
