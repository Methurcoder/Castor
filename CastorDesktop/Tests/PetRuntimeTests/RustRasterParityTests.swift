#if CASTOR_RUST_CORE
import ArilsCore
import ArilsPlayer
import ArilsRigPortable
import Foundation
import PetRuntime
import Testing

/// A textured, partly translucent two-part rig with optional depth, so the
/// flat, opaque and feather passes and the texture reduction all run.
private func parityArchive(depth: Bool) throws -> AvatarArchive {
    func texture(_ w: Int, _ h: Int, seed: Int) throws -> Data {
        var bitmap = Bitmap(width: w, height: h)
        for y in 0..<h {
            for x in 0..<w {
                let i = (y * w + x) * 4
                let a = (x + y + seed) % 7 == 0 ? 90 : (x < 3 ? 40 : 255)
                bitmap.pixels[i] = UInt8((x * 255 / w) * a / 255)
                bitmap.pixels[i + 1] = UInt8((y * 255 / h) * a / 255)
                bitmap.pixels[i + 2] = UInt8(((x * y + seed * 31) % 256) * a / 255)
                bitmap.pixels[i + 3] = UInt8(a)
            }
        }
        return try LayeredRigging.png(from: bitmap)
    }
    let bodyRect = CGRect(x: 40, y: 90, width: 120, height: 150)
    let headRect = CGRect(x: 50, y: 20, width: 100, height: 100)
    var body = AvatarPart(id: "body", kind: .body, rect: bodyRect, zOrder: 0,
                          mesh: .grid(rect: bodyRect, columns: 4, rows: 5),
                          deformations: [.translate(parameter: .angleX, gainX: 0.004, gainY: 0)])
    var head = AvatarPart(id: "head", kind: .head, rect: headRect, zOrder: 1, opacity: 0.85,
                          mesh: .grid(rect: headRect, columns: 6, rows: 6),
                          deformations: [.translate(parameter: .angleX, gainX: 0.01, gainY: 0.003)])
    if depth {
        body.mesh.depths = body.mesh.vertices.indices.map { Float($0 % 5) * 3 }
        head.mesh.depths = head.mesh.vertices.indices.map { 20 + Float($0 % 4) * 4 }
    }
    return AvatarArchive(
        rig: AvatarRig(imageWidth: 200, imageHeight: 260, parts: [body, head], parameters: StandardParameters.all),
        texturePNGs: ["body": try texture(120, 150, seed: 1), "head": try texture(100, 100, seed: 2)])
}

@Test(arguments: [false, true])
func rustAndSwiftRasterizersWriteIdenticalFrames(depth: Bool) throws {
    let archive = try parityArchive(depth: depth)
    let swift = PetPlayer(archive: archive, rasterBackend: .swift)
    let rust = PetPlayer(archive: archive, rasterBackend: .rust)
    #expect(!swift.usesRustRasterizer)
    #expect(rust.usesRustRasterizer)
    // 90 x 117 reduces the textures by 2; 400 x 520 keeps them whole.
    for (width, height) in [(90, 117), (400, 520), (233, 251)] {
        var a = PetCanvas(width: width, height: height)
        var b = PetCanvas(width: width, height: height)
        for (step, angle) in [-15, -5, 0, 7, 15].enumerated() {
            for player in [swift, rust] {
                player.viewAngleXOverride = Float(angle)
                player.visualScale = step == 2 ? 1.3 : 1
            }
            let time = Double(step) * 0.37
            let opacity: Float = step == 4 ? 0.45 : 1
            swift.render(into: &a, time: time, opacity: opacity)
            rust.render(into: &b, time: time, opacity: opacity)
            #expect(a.bgra.contains { $0 != 0 })
            #expect(a.bgra == b.bgra, "frame \(width)x\(height) angle \(angle) depth \(depth)")
        }
    }
}
#endif
