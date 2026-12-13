import Foundation
import Testing
import simd
import ArilsCore
@testable import ArilsPlayer

private struct Sample {
    let rig: AvatarRig
    let points: [String: [SIMD3<Float>]]
    let camera = RenderProjectionContract(imageWidth: 400, imageHeight: 600)

    init() {
        let rect = CGRect(x: 100, y: 50, width: 200, height: 500)
        let mesh = DeformableMesh.grid(rect: rect, columns: 2, rows: 3)
        let body = AvatarPart(id: "body", kind: .body, rect: rect, zOrder: 0, mesh: mesh)
        rig = AvatarRig(imageWidth: 400, imageHeight: 600, parts: [body], parameters: [])
        points = ["body": mesh.vertices.map { SIMD3($0.x + 40, $0.y, 0) }]
    }

    func grab(_ x: Float, _ y: Float = 310, pose: SurfacePose? = nil) -> SurfaceGrip? {
        SurfaceGrip.hit(rig: rig, vertices: points, parameters: [:], pose: pose, at: SIMD2(x, y)) { _, uv in
            uv.y < 0.04 ? 0 : 1
        }
    }

    func pull(_ x: Float, by delta: SIMD2<Float>, fps: Int = 60) throws -> SurfaceInteraction {
        var state = SurfaceInteraction()
        let contact = try #require(grab(x))
        state.begin(contact)
        state.move(to: contact.start + delta)
        for i in 0...fps { state.update(at: Double(i) / Double(fps)) }
        return state
    }
}

@Test func surfaceFollowsDisplayedTrianglesAndRejectsEmptyPixels() throws {
    let sample = Sample()
    #expect(sample.grab(110) == nil)
    #expect(sample.grab(200, 60) == nil)
    #expect(sample.grab(.nan) == nil)
    #expect(sample.grab(335)?.partID == "body")
    for y in stride(from: Float(80), through: 540, by: 20) {
        #expect(sample.grab(240, y) != nil)
    }
    let edge = try #require(sample.grab(338))
    let middle = try #require(sample.grab(240))
    #expect(edge.edge > 0.98)
    #expect(middle.edge == 0)
    let xs = (310...339).compactMap { sample.grab(Float($0))?.edge }
    #expect(xs == xs.sorted())
    var state = SurfaceInteraction()
    state.begin(middle)
    state.update(at: 0)
    #expect(state.pose == nil)
}

@Test func surfaceEdgeStretchesWhileInteriorComesForwardAndSags() throws {
    let sample = Sample()
    let side = try sample.pull(338, by: SIMD2(95, 0))
    var front = try sample.pull(240, by: SIMD2(95, 0))
    let a = try #require(side.pose)
    let b = try #require(front.pose)
    #expect(a.translation.x > b.translation.x * 3)
    #expect(b.depth > a.depth * 4)
    #expect(b.drape.y > 0.07)
    #expect(sample.grab(338 + a.translation.x * a.grip.radius, pose: a) != nil)
    let patch = try #require(SurfacePatch(pose: b, vertices: sample.points, projection: sample.camera))
    #expect(patch.height(.zero) > 0.35)
    #expect(!patch.affects("hairBack"))
    #expect(patch.motion(SIMD2(0, 0.5)).y > -patch.motion(SIMD2(0, -0.5)).y)
    #expect(patch.motion(SIMD2(1, 0)) == .zero)
    #expect(patch.motion(SIMD2(-0.35, 0)).x > patch.motion(SIMD2(0.35, 0)).x)
    front.end()
    front.update(at: 1.06)
    let falling = try #require(front.pose)
    #expect(falling.translation.y > b.translation.y + 0.01)
    for i in 1...120 { front.update(at: 1.06 + Double(i)/60) }
    #expect(front.pose == nil)
}

@Test func surfaceRemainsBoundedOnFastReversalsAndAtDifferentFrameRates() throws {
    let sample = Sample()
    var state = try sample.pull(338, by: SIMD2(140, -45), fps: 20)
    let other = try sample.pull(338, by: SIMD2(140, -45), fps: 120)
    let slow = try #require(state.pose)
    let fast = try #require(other.pose)
    #expect(simd_distance(slow.translation, fast.translation) < 0.003)
    #expect(slow.translation.y < 0)
    state.move(to: SIMD2(.infinity, .nan))
    state.update(at: .nan)
    let mesh = sample.rig.parts[0].mesh
    for frame in 0..<20 {
        let angle = Float(frame) * 1.7
        state.move(to: SIMD2(338, 310) + SIMD2(cos(angle), sin(angle)) * 10000)
        state.update(at: 1 + Double(frame) * 0.05)
        let pose = try #require(state.pose)
        #expect(simd_length(pose.translation) <= 0.426)
        let patch = try #require(SurfacePatch(pose: pose, vertices: sample.points, projection: sample.camera))
        let refined = try #require(patch.deform(sample.points["body"]!, partID: "body", uvs: mesh.uvs, indices: mesh.indices))
        #expect(refined.positions.count > mesh.vertexCount)
        #expect(refined.positions.count < mesh.vertexCount + 8192)
        #expect(refined.light.min()! < 1 && refined.light.max()! > 1)
        #expect(refined.positions.map(\.z).max()! > 0)
        let screen = refined.positions.map { sample.camera.project($0) }.map { SIMD2($0.x, $0.y) }
        func area(_ a: SIMD2<Float>, _ b: SIMD2<Float>, _ c: SIMD2<Float>) -> Float {
            (b.x-a.x)*(c.y-a.y) - (c.x-a.x)*(b.y-a.y)
        }
        var flipped = 0
        for t in stride(from: 2, to: refined.indices.count, by: 3) {
            let i = Int(refined.indices[t-2]), j = Int(refined.indices[t-1]), k = Int(refined.indices[t])
            let rest = area(refined.uvs[i], refined.uvs[j], refined.uvs[k])
            let drawn = area(screen[i], screen[j], screen[k])
            if !(rest * drawn > 0) { flipped += 1 }
        }
        #expect(flipped == 0)
    }
}

@Test func headAndLegGesturesMovePostureWithoutFabricDistortion() throws {
    // A long train and two feet, off centre in a wide drawing. There is
    // no separate garment or leg layer in this older archive.
    func part(_ id: String, _ kind: PartKind, _ rect: CGRect, _ z: Int) -> AvatarPart {
        AvatarPart(id: id, kind: kind, rect: rect, zOrder: z, mesh: .grid(rect: rect, columns: 4, rows: 6))
    }
    let body = part("body", .body, CGRect(x: 140, y: 0, width: 520, height: 1000), 0)
    let head = part("head", .head, CGRect(x: 315, y: 0, width: 210, height: 170), 10)
    let eye = part("eye", .eyeRight, CGRect(x: 442, y: 80, width: 28, height: 20), 20)
    let seam = part("neckSeam", .accessory, CGRect(x: 305, y: 155, width: 210, height: 42), 8)
    let rig = AvatarRig(imageWidth: 1000, imageHeight: 1000, parts: [body, head, eye, seam], parameters: [])
    let projection = RenderProjectionContract(imageWidth: 1000, imageHeight: 1000)
    let vertices = DeformationEvaluator3D(rig: rig).evaluate(parameters: [:])
    func pull(_ point: SIMD2<Float>) throws -> SurfacePose {
        let hit = SurfaceGrip.hit(rig: rig, vertices: vertices, parameters: [:], pose: nil, at: point) { id, uv in
            if id != "body" || uv.y < 0.84 { return 1 }
            return (0.36...0.58).contains(uv.x) ? 1 : 0
        }
        let grip = try #require(hit)
        var state = SurfaceInteraction()
        state.begin(grip)
        state.move(to: point + SIMD2(600, 100))
        for i in 0...60 { state.update(at: Double(i) / 60) }
        return try #require(state.pose)
    }
    for p in [SIMD2<Float>(420, 125), SIMD2(455, 90), SIMD2(418, 175), SIMD2(430, 210),
              SIMD2(515, 280), SIMD2(390, 315), SIMD2(440, 370),
              SIMD2(449, 709), SIMD2(360, 770), SIMD2(415, 958)] {
        let pose = try pull(p)
        #expect(pose.depth == 0)
        #expect(pose.drape == .zero)
        #expect(SurfacePatch(pose: pose, vertices: vertices, projection: projection) == nil)
        var values = [ParameterID: Float]()
        pose.applyPosture(to: &values)
        #expect((values[pose.grip.onHead ? .angleZ : .bodyAngleZ] ?? 0) > 0)
    }
    let outer = try pull(SIMD2(656, 700))
    let inner = try pull(SIMD2(580, 715))
    #expect(outer.translation.x > inner.translation.x * 3)
    #expect(inner.depth > outer.depth * 3)
    let patch = try #require(SurfacePatch(pose: inner, vertices: vertices, projection: projection))
    #expect(patch.affects("body"))
    #expect(!patch.affects("eye") && !patch.affects("head") && !patch.affects("neckSeam"))
    let shin = (SIMD2<Float>(449, 709) - patch.center) / patch.radius
    #expect(patch.motion(shin) == .zero)
    // A press outside the torso must not tug the bodice indirectly.
    let sleeve = try pull(SIMD2(620, 300))
    let sleevePatch = try #require(SurfacePatch(pose: sleeve, vertices: vertices, projection: projection))
    let shoulder = (SIMD2<Float>(555, 300) - sleevePatch.center) / sleevePatch.radius
    #expect(sleevePatch.motion(shoulder) == .zero)
    #expect(sleevePatch.height(shoulder) == 0)
}

@Test func sideBangsBackHairHeadTiltAndArmPivotRespondWithinHumanRange() throws {
    let body = AvatarPart(id: "body", kind: .body, rect: CGRect(x: 200, y: 160, width: 400, height: 800),
                          zOrder: 0, mesh: .grid(rect: CGRect(x: 200, y: 160, width: 400, height: 800), columns: 4, rows: 6))
    let head = AvatarPart(id: "head", kind: .head, parentID: "body",
                          rect: CGRect(x: 300, y: 20, width: 200, height: 180),
                          zOrder: 10, mesh: .grid(rect: CGRect(x: 300, y: 20, width: 200, height: 180), columns: 4, rows: 4))
    let frontHair = AvatarPart(id: "hairFrontParts", kind: .hairFront, parentID: "head",
                               rect: CGRect(x: 260, y: 10, width: 280, height: 240),
                               zOrder: 40, mesh: .grid(rect: CGRect(x: 260, y: 10, width: 280, height: 240), columns: 4, rows: 4))
    let backHair = AvatarPart(id: "hairBackParts", kind: .hairBack, parentID: "body",
                              rect: CGRect(x: 160, y: 40, width: 480, height: 500),
                              zOrder: -10, mesh: .grid(rect: CGRect(x: 160, y: 40, width: 480, height: 500), columns: 4, rows: 4))
    let armRect = CGRect(x: 560, y: 220, width: 100, height: 300)
    let armMesh = DeformableMesh.grid(rect: armRect, columns: 4, rows: 16)
    let armFreedom = armMesh.vertices.map { v -> Float in
        let t = (v.y - Float(armRect.minY)) / Float(armRect.height)
        return t > 0.85 ? 0.0 : (t < 0.08 ? 0.0 : 1.0)
    }
    let rightArm = AvatarPart(
        id: "armRightParts", kind: .accessory, parentID: "body", rect: armRect, zOrder: 3, mesh: armMesh,
        deformations: [
            .rotate(parameter: .armRightAngle, pivot: SIMD2(0.5, 0.05), degreesPerUnit: 1),
            .clothPinch(ClothPinch(heldX: ClothPullParameters.grab("armRightParts"),
                                   heldY: ClothPullParameters.grabY("armRightParts"),
                                   pull: ClothPullParameters.pull("armRightParts"),
                                   leanX: ClothPullParameters.pullX("armRightParts"),
                                   leanY: ClothPullParameters.pullY("armRightParts"),
                                   radius: 40, gather: SIMD2(0.5, 0.4), reach: SIMD2(24, 24), freedom: armFreedom)),
        ]
    )
    let rig = AvatarRig(imageWidth: 800, imageHeight: 1000,
                        parts: [backHair, body, rightArm, head, frontHair],
                        parameters: StandardParameters.all)
    let projection = RenderProjectionContract(imageWidth: 800, imageHeight: 1000)
    let vertices = DeformationEvaluator3D(rig: rig).evaluate(parameters: [:])

    func drag(_ point: SIMD2<Float>, by delta: SIMD2<Float>) throws -> (pose: SurfacePose, values: [ParameterID: Float]) {
        let grip = try #require(SurfaceGrip.hit(rig: rig, vertices: vertices, parameters: [:], pose: nil, at: point) { _, _ in 1 })
        var state = SurfaceInteraction()
        state.begin(grip)
        state.move(to: point + delta)
        for i in 0...60 { state.update(at: Double(i) / 60) }
        let pose = try #require(state.pose)
        var values: [ParameterID: Float] = [:]
        pose.applyPosture(to: &values)
        return (pose, values)
    }

    // Central crown of front hair stays head-pat & expressive head tilt.
    let crown = try drag(SIMD2(400, 60), by: SIMD2(240, -80))
    #expect(crown.pose.grip.onHead)
    #expect(SurfacePatch(pose: crown.pose, vertices: vertices, projection: projection) == nil)
    #expect((crown.values[.angleZ] ?? 0) > 6)
    #expect((crown.values[.angleX] ?? 0) > 4)
    #expect((crown.values[.angleY] ?? 0) > 2)

    // Side bangs on front hair pull smoothly as hair.
    let sideBang = try drag(SIMD2(280, 175), by: SIMD2(-140, 20))
    #expect(!sideBang.pose.grip.onHead)
    #expect(SurfacePatch(pose: sideBang.pose, vertices: vertices, projection: projection) != nil)
    #expect(sideBang.pose.translation.x < -0.15)
    #expect((sideBang.values[.angleZ] ?? 0) < -1)

    // Back hair moves generously even away from the very edge.
    let backLock = try drag(SIMD2(220, 340), by: SIMD2(-200, 10))
    #expect(SurfacePatch(pose: backLock.pose, vertices: vertices, projection: projection) != nil)
    #expect(abs(backLock.pose.translation.x) > 0.16)

    // Right arm hand pivots outward further than inward (human shoulder limit).
    let handOut = try drag(SIMD2(610, 500), by: SIMD2(260, 0))
    let handIn = try drag(SIMD2(610, 500), by: SIMD2(-260, 0))
    #expect(SurfacePatch(pose: handOut.pose, vertices: vertices, projection: projection) == nil)
    let outAngle = handOut.values[.armRightAngle] ?? 0
    let inAngle = handIn.values[.armRightAngle] ?? 0
    #expect(outAngle < -8 && outAngle >= -15.01, "outward right arm: \(outAngle)")
    #expect(inAngle > 2 && inAngle <= 6.01, "inward right arm: \(inAngle)")
}
