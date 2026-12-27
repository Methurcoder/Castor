#if CASTOR_RUST_CORE
import ArilsCore
import ArilsPlayer
import ArilsRigPortable
import Foundation
@testable import PetRuntime
import Testing

/// A head with one automatic eye, so closing it fades the eye (`BlinkFade`),
/// on an opaque body large enough to pinch (`SurfacePatch`).
private func blinkingArchive() throws -> AvatarArchive {
    func texture(_ w: Int, _ h: Int, _ seed: Int) throws -> Data {
        var bitmap = Bitmap(width: w, height: h)
        for y in 0..<h { for x in 0..<w {
            let i = (y * w + x) * 4
            bitmap.pixels[i] = UInt8(x * 255 / w); bitmap.pixels[i + 1] = UInt8(y * 255 / h)
            bitmap.pixels[i + 2] = UInt8((x * y + seed * 31) % 256); bitmap.pixels[i + 3] = 255
        } }
        return try LayeredRigging.png(from: bitmap)
    }
    let bodyRect = CGRect(x: 30, y: 90, width: 140, height: 160)
    let headRect = CGRect(x: 50, y: 20, width: 100, height: 100)
    let hemRect = CGRect(x: 40, y: 170, width: 120, height: 70)
    let eyeRect = CGRect(x: 70, y: 60, width: 30, height: 20)
    let body = AvatarPart(id: "body", kind: .body, rect: bodyRect, zOrder: 0,
                          mesh: .grid(rect: bodyRect, columns: 6, rows: 8), deformations: [])
    let hem = AvatarPart(id: "hemParts", kind: .accessory, rect: hemRect, zOrder: 1,
                         mesh: .grid(rect: hemRect, columns: 6, rows: 4), deformations: [])
    let head = AvatarPart(id: "head", kind: .head, rect: headRect, zOrder: 1,
                          mesh: .grid(rect: headRect, columns: 6, rows: 6), deformations: [])
    let eye = AvatarPart(id: "eyeLeft", kind: .eyeLeft, parentID: "head", rect: eyeRect, zOrder: 2,
                         mesh: .grid(rect: eyeRect, columns: 2, rows: 2),
                         deformations: [.scale(parameter: .eyeLeftOpen, pivot: SIMD2(0.5, 0.55), gainX: 0.06, gainY: 0.92)])
    return AvatarArchive(
        rig: AvatarRig(imageWidth: 200, imageHeight: 260, parts: [body, hem, head, eye], parameters: StandardParameters.all),
        texturePNGs: ["body": try texture(140, 160, 1), "head": try texture(100, 100, 2), "hemParts": try texture(120, 70, 4), "eyeLeft": try texture(30, 20, 3)])
}

@Test(arguments: [Float(1), 0.5, 0.41, 0.4, 0.39, 0.06, 0.05, 0.04, 0])
func rustRasterizerFadesClosingEyesLikeSwift(openness: Float) throws {
    let archive = try blinkingArchive()
    var frames: [[UInt8]] = []
    for backend in [CoreBackend.swift, .rust] {
        let player = PetPlayer(archive: archive, rasterBackend: backend)
        player.parameterOverrides = [.eyeLeftOpen: openness]
        var canvas = PetCanvas(width: 400, height: 520)
        player.render(into: &canvas, time: 0)
        #expect(player.usesRustRasterizer == (backend == .rust))
        frames.append(canvas.bgra)
    }
    #expect(frames[0] == frames[1])
}

@Test func rustRasterizerCanBePinchedLikeSwift() throws {
    let archive = try blinkingArchive()
    var frames: [[UInt8]] = [], grabbed: [Bool] = []
    for backend in [CoreBackend.swift, .rust] {
        let player = PetPlayer(archive: archive, rasterBackend: backend)
        var canvas = PetCanvas(width: 400, height: 520)
        player.render(into: &canvas, time: 0)
        let atRest = canvas.bgra
        let start = SIMD2<Float>(200, 410)
        grabbed.append(player.pointerPressed(at: start, canvasWidth: 400, canvasHeight: 520))
        for step in 1...10 {
            let time = Double(step) * 0.05
            player.pointerMoved(to: start + SIMD2(Float(step) * 4, 0), canvasWidth: 400, canvasHeight: 520, time: time)
            player.render(into: &canvas, time: time)
        }
        frames.append(canvas.bgra)
        if backend == .swift { #expect(canvas.bgra != atRest, "the pinch must change the picture") }
    }
    #expect(grabbed == [true, true])
    #expect(frames[0] == frames[1])
}


@Test func rustRasterizerMatchesSwiftAcrossRenderingModesAndMissingTexture() throws {
    let archive = try blinkingArchive()
    // One undecodable texture and one missing texture: both backends must skip
    // the same parts and keep drawing the rest.
    var textures = archive.texturePNGs
    textures["hemParts"] = Data([0x01, 0x02, 0x03])
    textures.removeValue(forKey: "head")
    let damaged = AvatarArchive(rig: archive.rig, texturePNGs: textures)
    for (source, wide, scale, frame, opacity, pose) in [
        (archive, false, Float(0.5), nil as CGRect?, Float(1), [ParameterID: Float]()),
        (archive, false, Float(2), CGRect(x: 12, y: 18, width: 150, height: 210), Float(0.35),
         [.angleX: 18, .angleY: -8, .angleZ: 7]),
        (archive, true, Float(1), nil, Float(1), [.angleX: 22, .angleY: 9, .angleZ: -9, .eyeLeftOpen: 0.05, .eyeRightOpen: 0.4]),
        (archive, true, Float(1.6), CGRect(x: 0, y: 0, width: 180, height: 234), Float(0), [.angleX: -15, .angleY: 6]),
        (damaged, false, Float(1), nil, Float(1), [.angleX: 12, .angleY: -4]),
    ] {
        var frames: [[UInt8]] = []
        for backend in [CoreBackend.swift, .rust] {
            let player = PetPlayer(archive: source, wideHeadMovement: wide, rasterBackend: backend)
            player.visualScale = scale
            player.imageFrame = frame
            player.parameterOverrides = pose
            var canvas = PetCanvas(width: 300, height: 390)
            for step in 0..<3 {
                let time = Double(step) * 0.05
                player.render(into: &canvas, time: time, opacity: opacity)
                if step == 0 { #expect(player.usesRustRasterizer == (backend == .rust)) }
            }
            frames.append(canvas.bgra)
        }
        #expect(frames[0] == frames[1])
    }
}

private func oversizedBodyPNG() -> Data {
    let width = 70_000, height = 4
    var rgba = [UInt8](repeating: 0, count: width * height * 4)
    for i in stride(from: 0, to: rgba.count, by: 4) {
        rgba[i] = 200
        rgba[i + 1] = 100
        rgba[i + 2] = 50
        rgba[i + 3] = 255
    }
    return PortablePNG.encode(width: width, height: height, rgba: rgba)
}

@Test func rustRasterizerFallsBackWhenRustRejectsOversizedTexture() throws {
    let original = try blinkingArchive()
    var textures = original.texturePNGs
    textures["body"] = oversizedBodyPNG()
    let archive = AvatarArchive(rig: original.rig, texturePNGs: textures)
    var frames: [[UInt8]] = []
    for backend in [CoreBackend.swift, .rust] {
        let player = PetPlayer(archive: archive, rasterBackend: backend)
        #expect(player.usesRustRasterizer == (backend == .rust))
        var canvas = PetCanvas(width: 400, height: 520)
        player.render(into: &canvas, time: 0)
        if backend == .rust {
            // The oversized texture is a Rust error, so the whole player must
            // switch to Swift instead of silently dropping the body part.
            #expect(!player.usesRustRasterizer)
        }
        frames.append(canvas.bgra)
    }
    #expect(frames[0] == frames[1])
    let opaque = stride(from: 3, to: frames[0].count, by: 4).filter { frames[0][$0] > 0 }.count
    #expect(opaque > 10_000)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(RustCoreActivity.lines().contains { $0.hasPrefix("rust-core: raster ") && !$0.hasSuffix("fallback=0") })
    #endif
}
#endif
