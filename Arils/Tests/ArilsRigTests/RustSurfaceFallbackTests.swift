#if CASTOR_RUST_CORE && DEBUG
import CoreGraphics
import Foundation
import simd
import Testing
import ArilsCore
@testable import ArilsPlayer

private func fallbackCount(_ module: CoreModule) -> Int {
    for line in RustCoreActivity.lines() where line.hasPrefix("rust-core: \(module.rawValue) ") {
        for part in line.split(separator: " ") where part.hasPrefix("fallback=") {
            return Int(part.dropFirst("fallback=".count)) ?? 0
        }
    }
    return 0
}

private func fallbackRig() -> (AvatarRig, [String: [SIMD3<Float>]]) {
    let rect = CGRect(x: 40, y: 80, width: 160, height: 300)
    let mesh = DeformableMesh.grid(rect: rect, columns: 4, rows: 6)
    let hemRect = CGRect(x: 30, y: 250, width: 180, height: 120)
    let hemMesh = DeformableMesh.grid(rect: hemRect, columns: 6, rows: 4)
    let freedom = hemMesh.vertices.map { v -> Float in
        let t = (v.y - Float(hemRect.minY)) / Float(hemRect.height)
        return t < 0.2 ? 0.0 : 0.9
    }
    let body = AvatarPart(id: "body", kind: .body, rect: rect, zOrder: 0, mesh: mesh)
    let hem = AvatarPart(
        id: "hemParts", kind: .accessory, parentID: "body", rect: hemRect, zOrder: 2, mesh: hemMesh,
        deformations: [.clothPinch(ClothPinch(
            heldX: ClothPullParameters.grab("hemParts"), heldY: ClothPullParameters.grabY("hemParts"),
            pull: ClothPullParameters.pull("hemParts"), leanX: ClothPullParameters.pullX("hemParts"),
            leanY: ClothPullParameters.pullY("hemParts"), radius: 30, gather: SIMD2(0.5, 0.3),
            reach: SIMD2(20, 16), freedom: freedom))])
    var parameters = StandardParameters.all
    parameters.append(contentsOf: ClothPullParameters.descriptors("hemParts"))
    let rig = AvatarRig(imageWidth: 240, imageHeight: 400, parts: [body, hem], parameters: parameters)
    let vertices: [String: [SIMD3<Float>]] = [
        "body": mesh.vertices.map { SIMD3($0.x, $0.y, 0) },
        "hemParts": hemMesh.vertices.map { SIMD3($0.x, $0.y, 6) },
    ]
    return (rig, vertices)
}

private func gripBits(_ grip: SurfaceGrip?) -> [UInt64]? {
    guard let grip else { return nil }
    var result: [UInt64] = []
    result.append(UInt64(grip.partID.utf8.reduce(0) { $0 &* 131 &+ UInt64($1) }))
    result.append(UInt64(grip.kind.rawValue.utf8.reduce(0) { $0 &* 131 &+ UInt64($1) }))
    result.append(UInt64(grip.response == .head ? 0 : grip.response == .support ? 1
                         : grip.response == .fabric ? 2 : grip.response == .hair ? 3
                         : grip.response == .limbLeft ? 4 : 5))
    result.append(grip.separated ? 1 : 0)
    result.append(UInt64(grip.start.x.bitPattern))
    result.append(UInt64(grip.start.y.bitPattern))
    result.append(UInt64(grip.edge.bitPattern))
    result.append(UInt64(grip.radius.bitPattern))
    result.append(UInt64(UInt32(bitPattern: grip.triangle.x)))
    result.append(UInt64(UInt32(bitPattern: grip.triangle.y)))
    result.append(UInt64(UInt32(bitPattern: grip.triangle.z)))
    result.append(UInt64(grip.weights.x.bitPattern))
    result.append(UInt64(grip.weights.y.bitPattern))
    result.append(UInt64(grip.weights.z.bitPattern))
    return result
}

private func poseBits(_ pose: SurfacePose?) -> [UInt64]? {
    guard let pose else { return nil }
    var result = gripBits(pose.grip) ?? []
    result.append(UInt64(pose.translation.x.bitPattern))
    result.append(UInt64(pose.translation.y.bitPattern))
    result.append(UInt64(pose.depth.bitPattern))
    result.append(UInt64(pose.drape.x.bitPattern))
    result.append(UInt64(pose.drape.y.bitPattern))
    return result
}

private func meshBits(_ mesh: SurfacePatch.Mesh?) -> [UInt64]? {
    guard let mesh else { return nil }
    var result: [UInt64] = []
    for p in mesh.positions {
        result.append(UInt64(p.x.bitPattern))
        result.append(UInt64(p.y.bitPattern))
        result.append(UInt64(p.z.bitPattern))
    }
    result.append(UInt64(mesh.positions.count))
    for uv in mesh.uvs {
        result.append(UInt64(uv.x.bitPattern))
        result.append(UInt64(uv.y.bitPattern))
    }
    result.append(UInt64(mesh.uvs.count))
    result.append(contentsOf: mesh.indices.map(UInt64.init))
    result.append(contentsOf: mesh.light.map { UInt64($0.bitPattern) })
    return result
}

private func fallbackAlpha(_ id: String, _ uv: SIMD2<Float>) -> Float {
    id == "hemParts" ? (uv.y < 0.25 ? 0 : 1) : 1
}

@Test func rustSurfaceGripFailureFallsBackToSwiftAndRecordsFallback() throws {
    let (rig, vertices) = fallbackRig()
    let swift = SurfaceGrip.hit(rig: rig, vertices: vertices, parameters: [:], pose: nil,
                                at: SIMD2(120, 320), backend: .swift, alpha: fallbackAlpha)
    #expect(swift != nil)
    let before = fallbackCount(.surfaceGrip)
    rustSurfaceDebugFailNextGripHit()
    let fallback = SurfaceGrip.hit(rig: rig, vertices: vertices, parameters: [:], pose: nil,
                                   at: SIMD2(120, 320), backend: .rust, alpha: fallbackAlpha)
    #expect(fallback != nil)
    #expect(fallback?.usesRust == false)
    #expect(gripBits(swift) == gripBits(fallback))
    #expect(fallbackCount(.surfaceGrip) > before)
    // The hook is one-shot; the next call runs Rust again.
    let rust = SurfaceGrip.hit(rig: rig, vertices: vertices, parameters: [:], pose: nil,
                               at: SIMD2(120, 320), backend: .rust, alpha: fallbackAlpha)
    #expect(rust?.usesRust == true)
    #expect(gripBits(swift) == gripBits(rust))
}

@Test func rustSurfacePatchFailureFallsBackToSwiftAndRecordsFallback() throws {
    let (rig, vertices) = fallbackRig()
    let grip = try #require(SurfaceGrip.hit(rig: rig, vertices: vertices, parameters: [:], pose: nil,
                                            at: SIMD2(120, 320), backend: .swift, alpha: fallbackAlpha))
    var state = SurfaceInteraction(backend: .swift)
    state.begin(grip)
    state.move(to: SIMD2(160, 326))
    for i in 0...20 { state.update(at: Double(i) / 60) }
    let pose = try #require(state.pose)
    let projection = RenderProjectionContract(imageWidth: rig.imageWidth, imageHeight: rig.imageHeight)
    let swiftPatch = try #require(SurfacePatch(pose: pose, vertices: vertices, projection: projection, backend: .swift))
    let rustPatch = try #require(SurfacePatch(pose: pose, vertices: vertices, projection: projection, backend: .rust))
    #expect(rustPatch.usesRust)
    let hem = try #require(rig.parts.first { $0.id == "hemParts" })
    let verts = try #require(vertices["hemParts"])
    let expected = swiftPatch.deform(verts, partID: "hemParts", uvs: hem.mesh.uvs, indices: hem.mesh.indices)
    #expect(expected != nil)

    // Forced failure during SurfacePatch.init falls back to the Swift anchor.
    let beforeInit = fallbackCount(.surfacePatch)
    rustSurfaceDebugFailNextPatchOperation()
    let fallbackInit = try #require(SurfacePatch(pose: pose, vertices: vertices, projection: projection, backend: .rust))
    #expect(!fallbackInit.usesRust)
    #expect(fallbackCount(.surfacePatch) > beforeInit)
    let fallbackInitMesh = fallbackInit.deform(verts, partID: "hemParts", uvs: hem.mesh.uvs, indices: hem.mesh.indices)
    #expect(fallbackInitMesh?.usesRust == false)
    #expect(meshBits(fallbackInitMesh) == meshBits(expected))

    let before = fallbackCount(.surfacePatch)
    rustSurfaceDebugFailNextPatchOperation()
    let fallback = rustPatch.deform(verts, partID: "hemParts", uvs: hem.mesh.uvs, indices: hem.mesh.indices)
    #expect(fallback != nil)
    #expect(fallback?.usesRust == false)
    #expect(meshBits(fallback) == meshBits(expected))
    #expect(fallbackCount(.surfacePatch) > before)
    let restored = rustPatch.deform(verts, partID: "hemParts", uvs: hem.mesh.uvs, indices: hem.mesh.indices)
    #expect(restored?.usesRust == true)
    #expect(meshBits(restored) == meshBits(expected))

    // Unproject also falls back without changing the result.
    let packed = rustPatch.unproject(SIMD2(160, 326))
    rustSurfaceDebugFailNextPatchOperation()
    let unpacked = rustPatch.unproject(SIMD2(160, 326))
    let swiftUnpacked = swiftPatch.unproject(SIMD2(160, 326))
    #expect(packed.x.bitPattern == swiftUnpacked.x.bitPattern && packed.y.bitPattern == swiftUnpacked.y.bitPattern)
    #expect(unpacked.x.bitPattern == swiftUnpacked.x.bitPattern && unpacked.y.bitPattern == swiftUnpacked.y.bitPattern)
    #expect(fallbackCount(.surfacePatch) > before + 1)
}

@Test func rustSurfaceMotionFailureFallsBackMidSessionAndContinues() throws {
    let (rig, vertices) = fallbackRig()
    let swiftGrip = try #require(SurfaceGrip.hit(rig: rig, vertices: vertices, parameters: [:], pose: nil,
                                                 at: SIMD2(120, 320), backend: .swift, alpha: fallbackAlpha))
    let rustGrip = try #require(SurfaceGrip.hit(rig: rig, vertices: vertices, parameters: [:], pose: nil,
                                                at: SIMD2(120, 320), backend: .rust, alpha: fallbackAlpha))
    var a = SurfaceInteraction(backend: .swift)
    var b = SurfaceInteraction(backend: .rust)
    #expect(!a.usesRust && b.usesRust)
    a.begin(swiftGrip); b.begin(rustGrip)
    a.move(to: SIMD2(160, 326)); b.move(to: SIMD2(160, 326))
    var time = 0.0
    for _ in 0..<10 {
        time += 1.0 / 60.0
        a.update(at: time); b.update(at: time)
        #expect(poseBits(a.pose) == poseBits(b.pose))
    }
    let before = fallbackCount(.surfaceMotion)
    rustSurfaceDebugFailNextInteractionOperation()
    time += 1.0 / 60.0
    a.update(at: time); b.update(at: time)
    #expect(!b.usesRust, "a forced failure drops Rust")
    #expect(poseBits(a.pose) == poseBits(b.pose), "fallback update matches Swift")
    #expect(fallbackCount(.surfaceMotion) > before)
    // Subsequent updates continue in Swift and match.
    for _ in 0..<20 {
        time += 1.0 / 60.0
        a.update(at: time); b.update(at: time)
        #expect(poseBits(a.pose) == poseBits(b.pose))
        #expect(!b.usesRust)
    }
    // begin/move/end also fall back cleanly if they fail on Rust.
    var c = SurfaceInteraction(backend: .rust)
    #expect(c.usesRust)
    rustSurfaceDebugFailNextInteractionOperation()
    c.begin(rustGrip)
    #expect(!c.usesRust)
    #expect(c.held != nil)
    var a2 = SurfaceInteraction(backend: .swift)
    a2.begin(swiftGrip)
    a2.move(to: SIMD2(150, 322))
    var d = SurfaceInteraction(backend: .rust)
    d.begin(rustGrip)
    d.move(to: SIMD2(150, 322))
    var t = 1.0
    for _ in 0..<8 {
        t += 1.0 / 60.0
        a2.update(at: t); d.update(at: t)
        #expect(poseBits(a2.pose) == poseBits(d.pose))
    }
    let pose = try #require(d.pose)
    // Posture failure falls back to Swift and matches.
    let initial: [ParameterID: Float] = [.angleZ: 5, .bodyAngleZ: -2, .angleX: 8]
    var va = initial
    #expect(pose.applyPostureReportingRust(to: &va) == true)
    var vb = initial
    let beforePosture = fallbackCount(.surfaceMotion)
    rustSurfaceDebugFailNextPosture()
    let usedFallback = pose.applyPostureReportingRust(to: &vb)
    #expect(usedFallback == false)
    #expect(fallbackCount(.surfaceMotion) > beforePosture)
    #expect(va.keys == vb.keys)
    for (id, value) in va { #expect(value.bitPattern == vb[id]?.bitPattern) }
    a2.end(); d.end()
    var e = SurfaceInteraction(backend: .rust)
    e.begin(rustGrip)
    #expect(e.usesRust && e.held != nil)
    rustSurfaceDebugFailNextInteractionOperation()
    e.end()
    #expect(!e.usesRust)
    #expect(e.held == nil)
}

@Test func rustClothGripFailureFallsBackToSwiftAndRecordsFallback() throws {
    let (rig, _) = fallbackRig()
    let covers: (AvatarPart, SIMD2<Float>) -> Bool = { part, _ in part.id == "hemParts" }
    let swift = ClothGrip.grab(rig: rig, at: SIMD2(120, 330), backend: .swift, covers: covers)
    #expect(swift != nil)
    let before = fallbackCount(.surfaceGrip)
    rustSurfaceDebugFailNextClothGrab()
    let fallback = ClothGrip.grab(rig: rig, at: SIMD2(120, 330), backend: .rust, covers: covers)
    #expect(fallback != nil)
    #expect(fallback?.usesRust == false)
    #expect(fallback == swift)
    #expect(fallback?.grab == swift?.grab && fallback?.grabY == swift?.grabY)
    #expect(fallback?.grabValue.x.bitPattern == swift?.grabValue.x.bitPattern)
    #expect(fallback?.reach.y.bitPattern == swift?.reach.y.bitPattern)
    #expect(fallbackCount(.surfaceGrip) > before)
    let rust = ClothGrip.grab(rig: rig, at: SIMD2(120, 330), backend: .rust, covers: covers)
    #expect(rust?.usesRust == true)
    #expect(rust?.grabValue.x.bitPattern == swift?.grabValue.x.bitPattern)
    #expect(rust?.reach.x.bitPattern == swift?.reach.x.bitPattern)
}

@Test func rustSurfaceModulesAreInApprovedDefaults() {
    #expect(CoreModule.rustByDefault.contains(.surfaceGrip))
    #expect(CoreModule.rustByDefault.contains(.surfacePatch))
    #expect(CoreModule.rustByDefault.contains(.surfaceMotion))
    #expect(CoreModule.rustByDefault == [.gif, .spring, .sway, .deformation, .raster, .motion, .surfaceGrip, .surfacePatch, .surfaceMotion, .archiveRead, .savedPetRead, .downscale, .subjectMask, .maskRefinement, .maskFusion, .subjectCandidates, .faceEstimate, .faceReview, .holeFiller, .silhouetteDepth, .ribbonDepth, .bindingDepth, .pairColor, .integrity, .landmarkLayout, .partPlan, .mouthKeyforms, .layers, .matteCleanup, .mascotFace, .followingHair, .poseSweep, .lipSyncAnalyzer, .lipSyncTimeline, .segmentation, .faceDetect, .partDecompose, .partRepair, .partDepth, .partParallax, .waveDecode, .modelNames, .feelingTokens, .agentRouting, .desktopPreferences, .replyParse, .sentenceStream, .speechSegments, .aiAlignment, .packageCheck, .zipExtract, .installFlow, .inAppRecords, .installLayout, .modelFiles, .localChat, .neuralSpeech, .claudeBridge, .codexServer])
}
#endif
