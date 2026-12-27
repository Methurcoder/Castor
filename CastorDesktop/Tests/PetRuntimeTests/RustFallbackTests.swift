#if CASTOR_RUST_CORE && DEBUG
import ArilsCore
import ArilsPlayer
import ArilsRigPortable
import Foundation
@testable import PetRuntime
import Testing

/// A tiny textured two-part rig: enough for the rasterizer and GIF encoder.
private func fallbackArchive() throws -> AvatarArchive {
    func texture(_ w: Int, _ h: Int, _ seed: Int) throws -> Data {
        var bitmap = Bitmap(width: w, height: h)
        for y in 0..<h {
            for x in 0..<w {
                let i = (y * w + x) * 4
                bitmap.pixels[i] = UInt8((x * 7 + seed * 13) % 256)
                bitmap.pixels[i + 1] = UInt8((y * 5 + seed * 17) % 256)
                bitmap.pixels[i + 2] = UInt8(((x + y) * 3 + seed * 11) % 256)
                bitmap.pixels[i + 3] = 255
            }
        }
        return try LayeredRigging.png(from: bitmap)
    }
    let bodyRect = CGRect(x: 40, y: 90, width: 120, height: 150)
    let headRect = CGRect(x: 50, y: 20, width: 100, height: 100)
    let body = AvatarPart(id: "body", kind: .body, rect: bodyRect, zOrder: 0,
                          mesh: .grid(rect: bodyRect, columns: 4, rows: 5),
                          deformations: [.translate(parameter: .angleX, gainX: 0.004, gainY: 0)])
    let head = AvatarPart(id: "head", kind: .head, rect: headRect, zOrder: 1,
                          mesh: .grid(rect: headRect, columns: 6, rows: 6),
                          deformations: [.translate(parameter: .angleX, gainX: 0.01, gainY: 0.003)])
    return AvatarArchive(
        rig: AvatarRig(imageWidth: 200, imageHeight: 260, parts: [body, head], parameters: StandardParameters.all),
        texturePNGs: ["body": try texture(30, 40, 1), "head": try texture(25, 25, 2)])
}

@Test func rustRasterizerFailureMidLifetimeContinuesWithSwift() throws {
    let archive = try fallbackArchive()
    let rust = PetPlayer(archive: archive, rasterBackend: .rust)
    let swift = PetPlayer(archive: archive, rasterBackend: .swift)
    #expect(rust.usesRustRasterizer)
    rust.debugFailNextRustRender()
    var rustCanvas = PetCanvas(width: 180, height: 234)
    var swiftCanvas = PetCanvas(width: 180, height: 234)
    for step in 0..<6 {
        let time = Double(step) * 0.07
        rust.render(into: &rustCanvas, time: time, opacity: step == 4 ? 0.6 : 1)
        swift.render(into: &swiftCanvas, time: time, opacity: step == 4 ? 0.6 : 1)
        if step == 0 {
            // The first Rust render was made to fail; that frame and every
            // later frame come from the Swift rasterizer and must match it.
            #expect(!rust.usesRustRasterizer)
        }
        #expect(rustCanvas.bgra == swiftCanvas.bgra, "frame \(step)")
    }
}

@Test func gifFailureReEncodesTheClipWithSwift() async throws {
    let archive = try fallbackArchive()
    let asset = PetAsset.standard(archive)
    var options = PetGIFClipOptions()
    options.duration = 3
    let expected = try await PetGIFClip.make(asset: asset, options: options, firstBackend: .rust)
    let actual = try await PetGIFClip.make(asset: asset, options: options, firstBackend: .rust,
                                          debugFailFirstRustAppend: true)
    #expect(actual.data == expected.data)
    #expect(actual.dimension == expected.dimension && actual.fps == expected.fps)
}
#endif
