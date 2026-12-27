#if CASTOR_RUST_CORE
import CoreGraphics
import Foundation
import simd
import Testing
import ArilsCore
@testable import ArilsPlayer

// ------------------------------------------------------- bit helpers ---

private func responseCode(_ response: SurfaceGrip.Response) -> Int {
    switch response {
    case .head: 0
    case .support: 1
    case .fabric: 2
    case .hair: 3
    case .limbLeft: 4
    case .limbRight: 5
    }
}

private struct GripBits: Equatable, CustomStringConvertible {
    let partID: String
    let kind: String
    let response: Int
    let separated: Bool
    let start: [UInt32]
    let edge: UInt32
    let radius: UInt32
    let triangle: [Int32]
    let weights: [UInt32]

    init(_ grip: SurfaceGrip) {
        partID = grip.partID
        kind = grip.kind.rawValue
        response = responseCode(grip.response)
        separated = grip.separated
        start = [grip.start.x.bitPattern, grip.start.y.bitPattern]
        edge = grip.edge.bitPattern
        radius = grip.radius.bitPattern
        triangle = [grip.triangle.x, grip.triangle.y, grip.triangle.z]
        weights = [grip.weights.x.bitPattern, grip.weights.y.bitPattern, grip.weights.z.bitPattern]
    }

    init?(_ grip: SurfaceGrip?) {
        guard let grip else { return nil }
        self.init(grip)
    }

    var description: String {
        "\(partID) kind=\(kind) response=\(response) sep=\(separated) start=\(start) edge=\(String(edge, radix: 16)) radius=\(String(radius, radix: 16)) tri=\(triangle) w=\(weights)"
    }
}

private struct PoseBits: Equatable, CustomStringConvertible {
    let grip: GripBits
    let translation: [UInt32]
    let depth: UInt32
    let drape: [UInt32]

    init(_ pose: SurfacePose) {
        grip = GripBits(pose.grip)
        translation = [pose.translation.x.bitPattern, pose.translation.y.bitPattern]
        depth = pose.depth.bitPattern
        drape = [pose.drape.x.bitPattern, pose.drape.y.bitPattern]
    }

    init?(_ pose: SurfacePose?) {
        guard let pose else { return nil }
        self.init(pose)
    }

    var description: String {
        "grip=(\(grip)) translation=\(translation.map { String($0, radix: 16) }) depth=\(String(depth, radix: 16)) drape=\(drape.map { String($0, radix: 16) })"
    }
}

private struct MeshBits: Equatable, CustomStringConvertible {
    let positions: [UInt32]
    let uvs: [UInt32]
    let indices: [UInt32]
    let light: [UInt32]

    init(_ mesh: SurfacePatch.Mesh) {
        positions = mesh.positions.flatMap { [$0.x.bitPattern, $0.y.bitPattern, $0.z.bitPattern] }
        uvs = mesh.uvs.flatMap { [$0.x.bitPattern, $0.y.bitPattern] }
        indices = mesh.indices
        light = mesh.light.map(\.bitPattern)
    }

    init?(_ mesh: SurfacePatch.Mesh?) {
        guard let mesh else { return nil }
        self.init(mesh)
    }

    var description: String {
        "vertices=\(positions.count / 3) uvs=\(uvs.count / 2) indices=\(indices.count) light=\(light.count) firstPos=\(positions.prefix(9)) firstLight=\(light.prefix(3))"
    }
}

private func gripHit(
    _ rig: AvatarRig, _ vertices: [String: [SIMD3<Float>]], _ parameters: [ParameterID: Float],
    _ pose: SurfacePose?, _ point: SIMD2<Float>, _ backend: CoreBackend,
    alpha: (String, SIMD2<Float>) -> Float
) -> SurfaceGrip? {
    SurfaceGrip.hit(rig: rig, vertices: vertices, parameters: parameters, pose: pose, at: point,
                    backend: backend, alpha: alpha)
}

// ------------------------------------------------------------- scenes ---

private struct PullSample {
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

    func alpha(_ id: String, _ uv: SIMD2<Float>) -> Float {
        id == "body" ? (uv.y < 0.04 ? 0 : 1) : 0
    }

    func hit(_ x: Float, _ y: Float = 310, pose: SurfacePose? = nil, backend: CoreBackend) -> SurfaceGrip? {
        gripHit(rig, points, [:], pose, SIMD2(x, y), backend, alpha: alpha)
    }

    func pull(_ x: Float, by delta: SIMD2<Float>, fps: Int = 60, backend: CoreBackend,
              poseBackend: CoreBackend? = nil) throws -> SurfaceInteraction {
        var state = SurfaceInteraction(backend: poseBackend ?? backend)
        let contact = try #require(hit(x, backend: backend))
        state.begin(contact)
        state.move(to: contact.start + delta)
        for i in 0...fps { state.update(at: Double(i) / Double(fps)) }
        return state
    }
}

private func hairAndArmRig() -> (AvatarRig, [String: [SIMD3<Float>]]) {
    let bodyRect = CGRect(x: 200, y: 160, width: 400, height: 800)
    let headRect = CGRect(x: 300, y: 20, width: 200, height: 180)
    let frontRect = CGRect(x: 260, y: 10, width: 280, height: 240)
    let backRect = CGRect(x: 160, y: 40, width: 480, height: 500)
    let armRect = CGRect(x: 560, y: 220, width: 100, height: 300)
    let body = AvatarPart(id: "body", kind: .body, rect: bodyRect, zOrder: 0,
                          mesh: .grid(rect: bodyRect, columns: 4, rows: 6))
    let head = AvatarPart(id: "head", kind: .head, parentID: "body", rect: headRect, zOrder: 10,
                          mesh: .grid(rect: headRect, columns: 4, rows: 4))
    let frontHair = AvatarPart(id: "hairFrontParts", kind: .hairFront, parentID: "head", rect: frontRect, zOrder: 40,
                               mesh: .grid(rect: frontRect, columns: 4, rows: 4))
    let backHair = AvatarPart(id: "hairBackParts", kind: .hairBack, parentID: "body", rect: backRect, zOrder: -10,
                              mesh: .grid(rect: backRect, columns: 4, rows: 4))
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
        ])
    let leftRect = CGRect(x: 140, y: 220, width: 100, height: 300)
    let leftMesh = DeformableMesh.grid(rect: leftRect, columns: 4, rows: 16)
    let leftFreedom = leftMesh.vertices.map { v -> Float in
        let t = (v.y - Float(leftRect.minY)) / Float(leftRect.height)
        return t > 0.84 ? 0.05 : (t < 0.1 ? 0.0 : 0.9)
    }
    let leftArm = AvatarPart(
        id: "armLeftParts", kind: .accessory, parentID: "body", rect: leftRect, zOrder: 3, mesh: leftMesh,
        deformations: [
            .rotate(parameter: .armLeftAngle, pivot: SIMD2(0.5, 0.05), degreesPerUnit: 1),
            .clothPinch(ClothPinch(heldX: ClothPullParameters.grab("armLeftParts"),
                                   heldY: ClothPullParameters.grabY("armLeftParts"),
                                   pull: ClothPullParameters.pull("armLeftParts"),
                                   leanX: ClothPullParameters.pullX("armLeftParts"),
                                   leanY: ClothPullParameters.pullY("armLeftParts"),
                                   radius: 32, gather: SIMD2(0.5, 0.4), reach: SIMD2(20, 20), freedom: leftFreedom)),
        ])
    let rig = AvatarRig(imageWidth: 800, imageHeight: 1000,
                        parts: [backHair, body, rightArm, leftArm, head, frontHair],
                        parameters: StandardParameters.all)
    var vertices: [String: [SIMD3<Float>]] = [:]
    for part in rig.parts {
        vertices[part.id] = part.mesh.vertices.map { SIMD3($0.x, $0.y, part.id == "body" ? 0 : 12) }
    }
    return (rig, vertices)
}

private func richRig() -> (AvatarRig, [String: [SIMD3<Float>]], [String: (Float) -> Float]) {
    // One rig exercising all response branches and layers.
    let bodyRect = CGRect(x: 100, y: 180, width: 240, height: 420)
    let headRect = CGRect(x: 150, y: 20, width: 140, height: 160)
    let eyeRect = CGRect(x: 175, y: 80, width: 30, height: 20)
    let mouthRect = CGRect(x: 200, y: 130, width: 30, height: 14)
    let hemRect = CGRect(x: 95, y: 430, width: 250, height: 140)
    let frontRect = CGRect(x: 130, y: 0, width: 180, height: 150)
    let browRect = CGRect(x: 165, y: 62, width: 110, height: 12)
    let seamRect = CGRect(x: 140, y: 165, width: 160, height: 30)
    let freeIDs = ["neckwearParts", "wingsParts", "tailParts", "objectsParts", "earwearParts"]
    func pinch(_ piece: String, freedom: [Float], reach: SIMD2<Float> = SIMD2(20, 16)) -> DeformationOp {
        .clothPinch(ClothPinch(
            heldX: ClothPullParameters.grab(piece), heldY: ClothPullParameters.grabY(piece),
            pull: ClothPullParameters.pull(piece), leanX: ClothPullParameters.pullX(piece),
            leanY: ClothPullParameters.pullY(piece), radius: 28, gather: SIMD2(0.5, 0.35),
            reach: reach, freedom: freedom))
    }
    func grid(_ rect: CGRect, _ c: Int = 4, _ r: Int = 4) -> DeformableMesh { .grid(rect: rect, columns: c, rows: r) }
    let bodyFreedom = (0..<10).map { Float($0) / 9 }
    let hemMesh = grid(hemRect, 6, 4)
    let hemFreedom = hemMesh.vertices.enumerated().map { index, v in
        let t = (v.y - Float(hemRect.minY)) / Float(hemRect.height)
        return Float(index % 3 == 0 ? t * 1.2 : t)
    }
    let body = AvatarPart(id: "body", kind: .body, rect: bodyRect, zOrder: 0,
                          mesh: grid(bodyRect, 5, 7), deformations: [pinch("body", freedom: bodyFreedom)])
    let head = AvatarPart(id: "head", kind: .head, parentID: "body", rect: headRect, zOrder: 20,
                          mesh: grid(headRect, 5, 5))
    let eye = AvatarPart(id: "eyeLeft", kind: .eyeLeft, parentID: "head", rect: eyeRect, zOrder: 22,
                         opacity: 0.9, mesh: grid(eyeRect, 2, 2),
                         deformations: [.scale(parameter: .eyeLeftOpen, pivot: SIMD2(0.5, 0.55), gainX: 0.05, gainY: 1)])
    let mouth = AvatarPart(id: "mouth", kind: .mouth, parentID: "head", rect: mouthRect, zOrder: 21,
                           mesh: grid(mouthRect, 2, 2))
    let hem = AvatarPart(id: "hemParts", kind: .accessory, parentID: "body", rect: hemRect, zOrder: 2,
                         mesh: hemMesh, deformations: [pinch("hemParts", freedom: hemFreedom)])
    let frontHair = AvatarPart(id: "hairFrontParts", kind: .hairFront, parentID: "head", rect: frontRect, zOrder: 30,
                               mesh: grid(frontRect, 5, 5))
    let backHair = AvatarPart(id: "hairBackParts", kind: .hairBack, parentID: "body",
                              rect: CGRect(x: 120, y: 40, width: 200, height: 500), zOrder: -5,
                              mesh: grid(CGRect(x: 120, y: 40, width: 200, height: 500), 4, 5))
    let brow = AvatarPart(id: "eyebrowParts", kind: .accessory, parentID: "head", rect: browRect, zOrder: 35,
                          mesh: grid(browRect, 4, 1))
    let seam = AvatarPart(id: "neckSeam", kind: .accessory, parentID: "body", rect: seamRect, zOrder: 18,
                          mesh: grid(seamRect, 4, 1))
    var parts: [AvatarPart] = [backHair, body, hem, seam, head, mouth, eye, frontHair, brow]
    for (offset, id) in freeIDs.enumerated() {
        let rect = CGRect(x: 110 + CGFloat(offset) * 34, y: 190, width: 30, height: 110)
        let mesh = grid(rect, 3, 6)
        let freedom = mesh.vertices.map { v -> Float in
            let t = (v.y - Float(rect.minY)) / Float(rect.height)
            return t < 0.25 ? 0.02 : (id == "tailParts" && offset % 2 == 0 ? 0.03 : 0.8)
        }
        parts.append(AvatarPart(id: id, kind: .accessory, parentID: "body", rect: rect, zOrder: 10 + offset,
                                mesh: mesh, deformations: [pinch(id, freedom: freedom)]))
    }
    for (id, rect, angle) in [
        ("armLeftParts", CGRect(x: 30, y: 170, width: 55, height: 260), ParameterID.armLeftAngle),
        ("armRightParts", CGRect(x: 355, y: 170, width: 55, height: 260), ParameterID.armRightAngle),
    ] {
        let mesh = grid(rect, 4, 12)
        let freedom = mesh.vertices.map { v -> Float in
            let t = (v.y - Float(rect.minY)) / Float(rect.height)
            return t < 0.08 ? 0.0 : (t > 0.86 ? 0.06 : 0.9)
        }
        parts.append(AvatarPart(id: id, kind: .accessory, parentID: "body", rect: rect, zOrder: 16, mesh: mesh,
                                deformations: [
                                    .rotate(parameter: angle, pivot: SIMD2(0.5, 0.05), degreesPerUnit: 1),
                                    pinch(id, freedom: freedom),
                                ]))
    }
    var parameters = StandardParameters.all
    for id in ["body", "hemParts", "armLeftParts", "armRightParts"] + freeIDs {
        parameters.append(contentsOf: ClothPullParameters.descriptors(id))
    }
    let rig = AvatarRig(imageWidth: 440, imageHeight: 720, parts: parts, parameters: parameters)
    var vertices: [String: [SIMD3<Float>]] = [:]
    for part in rig.parts {
        vertices[part.id] = part.mesh.vertices.map { SIMD3($0.x, $0.y, part.kind == .body ? 0 : 8) }
    }
    var alphas: [String: (Float) -> Float] = [:]
    for part in rig.parts {
        let phase = Float(part.id.utf8.reduce(0) { ($0 &* 31 &+ Int($1)) & 0xff }) / 255
        alphas[part.id] = { v in
            let edge = max(0, 1 - min(v, 1 - v) * 5)
            return min(1, max(0, 0.2 + 0.8 * edge + phase * 0.02))
        }
    }
    return (rig, vertices, alphas)
}

private func alphaClosure(_ alphas: [String: (Float) -> Float]) -> (String, SIMD2<Float>) -> Float {
    { id, uv in alphas[id]?(uv.y) ?? 0 }
}

// ------------------------------------------------------------- tests ---

@Test func rustAndSwiftSurfaceGripHitMatchOnPullSample() throws {
    let sample = PullSample()
    #expect(!CoreModule.rustByDefault.contains(.surfaceGrip))
    #expect(!CoreModule.rustByDefault.contains(.surfacePatch))
    #expect(!CoreModule.rustByDefault.contains(.surfaceMotion))
    var hits = 0
    for y in stride(from: Float(55), through: 545, by: 13) {
        for x in stride(from: Float(103), through: 339, by: 7) {
            let swiftGrip = sample.hit(x, y, backend: .swift)
            let rustGrip = sample.hit(x, y, backend: .rust)
            #expect(GripBits(swiftGrip) == GripBits(rustGrip), "point \(x),\(y) swift=\(String(describing: swiftGrip.map(GripBits.init))) rust=\(String(describing: rustGrip.map(GripBits.init)))")
            if let swiftGrip { #expect(!swiftGrip.usesRust) }
            if let rustGrip { #expect(rustGrip.usesRust); hits += 1 }
        }
    }
    #expect(hits > 100)
    #expect(sample.hit(.nan, 100, backend: .swift) == nil)
    #expect(sample.hit(.nan, 100, backend: .rust) == nil)
    #expect(sample.hit(200, .infinity, backend: .swift) == nil)
    #expect(sample.hit(200, .infinity, backend: .rust) == nil)

    // Alpha returning NaN or zero rejects the hit through both paths.
    for value in [Float.nan, 0, -1, 0.02, 0.03, 0.5, 1, .infinity] {
        let a = gripHit(sample.rig, sample.points, [:], nil, SIMD2(240, 300), .swift) { _, _ in value }
        let b = gripHit(sample.rig, sample.points, [:], nil, SIMD2(240, 300), .rust) { _, _ in value }
        #expect(GripBits(a) == GripBits(b), "alpha \(value)")
    }
}

@Test func rustAndSwiftSurfaceInteractionPullReleaseMatchOnPullSample() throws {
    let sample = PullSample()
    for startX in [Float(240), 300, 320, 336, 338, 339] {
        let base = try #require(sample.hit(startX, backend: .swift))
        let swift = try sample.pull(startX, by: SIMD2(95, -30), backend: .swift)
        let rust = try sample.pull(startX, by: SIMD2(95, -30), backend: .rust)
        #expect(!swift.usesRust)
        #expect(rust.usesRust)
        #expect(PoseBits(swift.pose) == PoseBits(rust.pose), "x=\(startX) swift=\(String(describing: swift.pose)) rust=\(String(describing: rust.pose))")
        let swiftGrip = try #require(sample.hit(startX, backend: .swift))
        let rustGrip = try #require(sample.hit(startX, backend: .rust))
        #expect(GripBits(swiftGrip) == GripBits(rustGrip))
        #expect(swift.pose?.grip.edge.bitPattern == rust.pose?.grip.edge.bitPattern)
        _ = base
    }
    // Full gesture: press, move, release, bounce until the pose clears.
    let swiftStart = try #require(sample.hit(338, backend: .swift))
    let rustStart = try #require(sample.hit(338, backend: .rust))
    #expect(rustStart.usesRust)
    var a = SurfaceInteraction(backend: .swift)
    var b = SurfaceInteraction(backend: .rust)
    #expect(!a.usesRust)
    #expect(b.usesRust)
    a.begin(swiftStart); b.begin(rustStart)
    var time = 0.4
    let path: [SIMD2<Float>] = (1...24).map { SIMD2(338 + Float($0) * 3.5, 310 - Float($0) * 0.8) }
        + Array(repeating: SIMD2(338 + 84, 310 - 19.2), count: 8)
    for point in path {
        time += 0.016
        a.move(to: point); b.move(to: point)
        a.update(at: time); b.update(at: time)
        #expect(PoseBits(a.pose) == PoseBits(b.pose), "time \(time) a=\(String(describing: a.pose)) b=\(String(describing: b.pose))")
    }
    a.end(); b.end()
    #expect(a.held == nil && b.held == nil)
    for step in 1...160 {
        let t = time + Double(step) / 60.0
        a.update(at: t); b.update(at: t)
        #expect(PoseBits(a.pose) == PoseBits(b.pose), "bounce step \(step) a=\(String(describing: a.pose)) b=\(String(describing: b.pose))")
    }
    #expect(a.pose == nil && b.pose == nil)
    // A new press after the release clears resets; a press before it does not inherit velocity.
    a.begin(swiftStart); b.begin(rustStart)
    a.move(to: SIMD2<Float>(.infinity, 0)); b.move(to: SIMD2<Float>(.infinity, 0))
    a.move(to: SIMD2(.nan, 3)); b.move(to: SIMD2(.nan, 3))
    a.update(at: .nan); b.update(at: .nan)
    a.update(at: time + 5.0); b.update(at: time + 5.0)
    a.update(at: time + 5.0); b.update(at: time + 5.0)
    #expect(PoseBits(a.pose) == PoseBits(b.pose))
    a.end(); b.end()
    a.update(at: time + 5.05); b.update(at: time + 5.05)
    #expect(PoseBits(a.pose) == PoseBits(b.pose))
}

private func checkPosePosture(_ rig: AvatarRig, _ vertices: [String: [SIMD3<Float>]],
                              _ alpha: @escaping (String, SIMD2<Float>) -> Float,
                              at point: SIMD2<Float>, delta: SIMD2<Float>,
                              initial: [ParameterID: Float] = [:]) throws {
    let swiftGrip = try #require(gripHit(rig, vertices, [:], nil, point, .swift, alpha: alpha))
    let rustGrip = try #require(gripHit(rig, vertices, [:], nil, point, .rust, alpha: alpha))
    #expect(GripBits(swiftGrip) == GripBits(rustGrip), "hit \(point)")
    #expect(rustGrip.usesRust)
    var a = SurfaceInteraction(backend: .swift)
    var b = SurfaceInteraction(backend: .rust)
    a.begin(swiftGrip); b.begin(rustGrip)
    a.move(to: point + delta); b.move(to: point + delta)
    for i in 0...45 {
        a.update(at: Double(i) / 60)
        b.update(at: Double(i) / 60)
        #expect(PoseBits(a.pose) == PoseBits(b.pose), "step \(i) at \(point)")
    }
    let pa = try #require(a.pose)
    let pb = try #require(b.pose)
    #expect(PoseBits(pa) == PoseBits(pb))
    var va = initial
    var vb = initial
    let usedA = pa.applyPostureReportingRust(to: &va)
    let usedB = pb.applyPostureReportingRust(to: &vb)
    #expect(!usedA)
    #expect(usedB)
    #expect(va.keys == vb.keys)
    for (id, value) in va {
        #expect(value.bitPattern == vb[id]?.bitPattern, "posture \(id) \(value) vs \(String(describing: vb[id]))")
    }
    #expect(pb.grip.usesRust)
}

@Test func rustAndSwiftSurfaceGripPostureAndLayersMatch() throws {
    let (rig, vertices) = hairAndArmRig()
    func alpha(_ id: String, _ uv: SIMD2<Float>) -> Float {
        if id == "hairFrontParts" || id == "hairBackParts" { return uv.y < 0.03 ? 0 : 1 }
        if id == "armRightParts" || id == "armLeftParts" { return uv.y > 0.97 ? 0 : 1 }
        return 1
    }
    // Cover all response branches: head, hair (crown and side), arms (pivot and fabric), body.
    let points: [(SIMD2<Float>, SIMD2<Float>)] = [
        (SIMD2(400, 80), SIMD2(220, -80)),      // hairFront crown -> head
        (SIMD2(290, 180), SIMD2(-140, 20)),     // hairFront side -> hair
        (SIMD2(220, 340), SIMD2(-200, 10)),     // hairBack -> hair
        (SIMD2(610, 500), SIMD2(260, 0)),       // right arm tip -> limbRight
        (SIMD2(610, 500), SIMD2(-260, 0)),      // right arm inward
        (SIMD2(610, 300), SIMD2(50, 20)),       // right arm sleeve -> fabric
        (SIMD2(190, 500), SIMD2(80, -20)),      // left arm tip -> support/fabric
        (SIMD2(400, 500), SIMD2(70, 30)),       // body -> fabric or support
        (SIMD2(400, 760), SIMD2(70, 30)),       // body legs
        (SIMD2(400, 200), SIMD2(40, 20)),       // body chest/neck
    ]
    for (point, delta) in points {
        try checkPosePosture(rig, vertices, alpha, at: point, delta: delta)
        try checkPosePosture(rig, vertices, alpha, at: point, delta: delta,
                             initial: [.angleZ: 25, .angleY: -5, .armRightAngle: -14, .bodyAngleZ: -9])
        try checkPosePosture(rig, vertices, alpha, at: point, delta: delta,
                             initial: [.angleZ: .nan, .bodyY: .infinity, .armLeftAngle: 99])
    }
    let (rich, richVertices, alphas) = richRig()
    let alphaRich = alphaClosure(alphas)
    // A scan of hits to exercise separated layers, hem waist band, arms, accessories, eyes/blink and mouth.
    var hits = 0
    for y in stride(from: Float(0), through: 700, by: 11) {
        for x in stride(from: Float(90), through: 345, by: 9) {
            let parameters: [ParameterID: Float] = [
                .eyeLeftOpen: (Int(x) + Int(y)) % 3 == 0 ? 0.0 : ((Int(x) % 5 == 0) ? 0.2 : 1.0),
            ]
            let a = gripHit(rich, richVertices, parameters, nil, SIMD2(x, y), .swift, alpha: alphaRich)
            let b = gripHit(rich, richVertices, parameters, nil, SIMD2(x, y), .rust, alpha: alphaRich)
            #expect(GripBits(a) == GripBits(b), "rich hit \(x),\(y) swift=\(String(describing: a.map(GripBits.init))) rust=\(String(describing: b.map(GripBits.init)))")
            if let b { #expect(b.usesRust); hits += 1 }
        }
    }
    #expect(hits > 100)
    // Blink fade around its thresholds and odd parameter values.
    for openness: Float in [1, 0.6, 0.4, 0.399, 0.3, 0.2, 0.1, 0.0501, 0.05, 0.04, 0, .nan, .infinity, -.infinity] {
        for base in [Float(1), 0.5, 0.02, 0] {
            var rig2 = rich
            rig2.parts = rich.parts.map { part in
                var copy = part
                if part.id == "eyeLeft" { copy.opacity = base }
                return copy
            }
            let params: [ParameterID: Float] = [.eyeLeftOpen: openness]
            let a = gripHit(rig2, richVertices, params, nil, SIMD2(190, 90), .swift, alpha: alphaRich)
            let b = gripHit(rig2, richVertices, params, nil, SIMD2(190, 90), .rust, alpha: alphaRich)
            #expect(GripBits(a) == GripBits(b), "blink openness=\(openness) base=\(base)")
        }
    }
    // Explicit NaN / infinity / missing parameter dictionaries.
    for params: [ParameterID: Float] in [[:], [.eyeLeftOpen: .nan], [.eyeLeftOpen: .infinity],
                                         [.eyeLeftOpen: -3], [.eyeLeftOpen: 2], [.eyeLeftOpen: 0.4]] {
        let a = gripHit(rich, richVertices, params, nil, SIMD2(190, 90), .swift, alpha: alphaRich)
        let b = gripHit(rich, richVertices, params, nil, SIMD2(190, 90), .rust, alpha: alphaRich)
        #expect(GripBits(a) == GripBits(b))
    }
}

@Test func rustAndSwiftSurfacePatchDeformAndUnprojectMatch() throws {
    let (rig, vertices) = hairAndArmRig()
    func alpha(_ id: String, _ uv: SIMD2<Float>) -> Float {
        if id == "hairFrontParts" || id == "hairBackParts" { return uv.y < 0.03 ? 0 : 1 }
        return 1
    }
    let projection = RenderProjectionContract(imageWidth: rig.imageWidth, imageHeight: rig.imageHeight)
    let cases: [(SIMD2<Float>, SIMD2<Float>)] = [
        (SIMD2(290, 180), SIMD2(-140, 20)),
        (SIMD2(220, 340), SIMD2(-200, 10)),
        (SIMD2(400, 400), SIMD2(80, 30)),
        (SIMD2(400, 600), SIMD2(-60, -50)),
        (SIMD2(610, 300), SIMD2(50, 20)),
    ]
    for (point, delta) in cases {
        let grip = try #require(gripHit(rig, vertices, [:], nil, point, .rust, alpha: alpha))
        var state = SurfaceInteraction(backend: .rust)
        state.begin(grip)
        state.move(to: point + delta)
        for i in 0...30 { state.update(at: Double(i) / 60) }
        guard let pose = state.pose else { continue }
        let swiftPatchOpt = SurfacePatch(pose: pose, vertices: vertices, projection: projection, backend: .swift)
        let rustPatchOpt = SurfacePatch(pose: pose, vertices: vertices, projection: projection, backend: .rust)
        #expect((swiftPatchOpt == nil) == (rustPatchOpt == nil), "init nil parity at \(point)")
        guard let swiftPatch = swiftPatchOpt, let rustPatch = rustPatchOpt else { continue }
        #expect(!swiftPatch.usesRust)
        #expect(rustPatch.usesRust)
        for part in rig.parts {
            let verts = try #require(vertices[part.id])
            let a = swiftPatch.deform(verts, partID: part.id, uvs: part.mesh.uvs, indices: part.mesh.indices)
            let b = rustPatch.deform(verts, partID: part.id, uvs: part.mesh.uvs, indices: part.mesh.indices)
            #expect(MeshBits(a) == MeshBits(b), "part \(part.id) pose at \(point) delta \(delta)")
            if let a { #expect(!a.usesRust) }
            if let b { #expect(b.usesRust) }
        }
        // Unproject grid, including outside, NaN and infinity.
        for p in [SIMD2<Float>(290, 180), point, point + delta, SIMD2(0, 0), SIMD2(9999, -50),
                  SIMD2<Float>(.nan, 3), SIMD2<Float>(.infinity, -.infinity)] {
            let ua = swiftPatch.unproject(p)
            let ub = rustPatch.unproject(p)
            #expect(ua.x.bitPattern == ub.x.bitPattern && ua.y.bitPattern == ub.y.bitPattern,
                    "unproject \(p): \(ua) vs \(ub)")
        }
        // Odd meshes: mismatched counts, invalid index, all outside, empty triangles.
        let body = try #require(rig.parts.first { $0.id == "body" })
        let bodyVerts = try #require(vertices["body"])
        let oddUVs = Array(body.mesh.uvs.dropLast())
        let oddA = swiftPatch.deform(bodyVerts, partID: "body", uvs: oddUVs, indices: body.mesh.indices)
        let oddB = rustPatch.deform(bodyVerts, partID: "body", uvs: oddUVs, indices: body.mesh.indices)
        #expect(MeshBits(oddA) == MeshBits(oddB))
        #expect(swiftPatch.deform([], partID: "body", uvs: [], indices: []) == nil)
        #expect(rustPatch.deform([], partID: "body", uvs: [], indices: []) == nil)
        var badIndices = body.mesh.indices
        badIndices[0] = UInt32(9999)
        let badA = swiftPatch.deform(bodyVerts, partID: "body", uvs: body.mesh.uvs, indices: badIndices)
        let badB = rustPatch.deform(bodyVerts, partID: "body", uvs: body.mesh.uvs, indices: badIndices)
        #expect(MeshBits(badA) == MeshBits(badB))
        let farVerts = bodyVerts.map { SIMD3($0.x + 100_000, $0.y, $0.z) }
        let farA = swiftPatch.deform(farVerts, partID: "body", uvs: body.mesh.uvs, indices: body.mesh.indices)
        let farB = rustPatch.deform(farVerts, partID: "body", uvs: body.mesh.uvs, indices: body.mesh.indices)
        #expect(MeshBits(farA) == MeshBits(farB))
        #expect(swiftPatch.deform(bodyVerts, partID: "notBody", uvs: body.mesh.uvs, indices: body.mesh.indices) == nil)
        #expect(rustPatch.deform(bodyVerts, partID: "notBody", uvs: body.mesh.uvs, indices: body.mesh.indices) == nil)
    }
    // Non-patch responses produce no SurfacePatch on either backend.
    let supportGrip = try #require(gripHit(rig, vertices, [:], nil, SIMD2(400, 400), .swift, alpha: alpha))
    var supportState = SurfaceInteraction(backend: .swift)
    supportState.begin(supportGrip)
    supportState.move(to: supportGrip.start + SIMD2(30, 10))
    for i in 0...20 { supportState.update(at: Double(i) / 60) }
    let supportPose = try #require(supportState.pose)
    #expect(SurfacePatch(pose: supportPose, vertices: vertices, projection: projection, backend: .swift) == nil)
    #expect(SurfacePatch(pose: supportPose, vertices: vertices, projection: projection, backend: .rust) == nil)
}

@Test func rustBlinkFadeGridAndNaNMatchSwiftReference() {
    // Same table as castor-player's blink_fade unit test (generated from Swift).
    let grid: [UInt32] = [
        0x3ecccccd, 0x3ecccccd, 0x3ecccccd, 0x3ecccccd, 0x3ecccccd, 0x3ecccccd, 0x3ecccccd, 0x3ecccccd,
        0x3ecccccd, 0x3ecccccd, 0x3ecccccd, 0x3eccfc7e, 0x3ecd89ba, 0x3ece71c2, 0x3ecfb1d6, 0x3ed14734,
        0x3ed32f1d, 0x3ed566d0, 0x3ed7eb8c, 0x3edaba92, 0x3eddd121, 0x3ee12c79, 0x3ee4c9da, 0x3ee8a681,
        0x3eecbfb1, 0x3ef112a9, 0x3ef59ca8, 0x3efa5aed, 0x3eff4ab8, 0x3f0234a5, 0x3f04d9f0, 0x3f0793de,
        0x3f0a610e, 0x3f0d4022, 0x3f102fb6, 0x3f132e6c, 0x3f163ae6, 0x3f1953c0, 0x3f1c779b, 0x3f1fa518,
        0x3f22dad6, 0x3f261774, 0x3f295993, 0x3f2c9fd4, 0x3f2fe8d3, 0x3f333334, 0x3f367d94, 0x3f39c694,
        0x3f3d0cd4, 0x3f404ef4, 0x3f438b92, 0x3f46c150, 0x3f49eecc, 0x3f4d12a8, 0x3f502b82, 0x3f5337fc,
        0x3f5636b2, 0x3f592646, 0x3f5c0559, 0x3f5ed289, 0x3f618c77, 0x3f6431c3, 0x3f66c10c, 0x3f6938f0,
        0x3f6b9812, 0x3f6ddd12, 0x3f70068e, 0x3f721326, 0x3f74017a, 0x3f75d02a, 0x3f777dd6, 0x3f79091e,
        0x3f7a70a0, 0x3f7bb300, 0x3f7cced8, 0x3f7dc2cc, 0x3f7e8d7c, 0x3f7f2d86, 0x3f7fa18a, 0x3f7fe828,
        0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000,
        0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000,
        0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000,
        0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000,
        0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000,
        0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000,
        0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000,
        0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000,
        0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000,
        0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000,
        0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000,
        0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000,
        0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000,
        0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000,
        0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000,
        0x3f800000,
    ]
    #expect(grid.count == 201)
    for (index, expected) in grid.enumerated() {
        let openness = Float(index) / 200
        #expect(BlinkFade.multiplier(openness: openness).bitPattern == expected, "openness \(index)/200")
    }
    #expect(BlinkFade.multiplier(openness: .nan).bitPattern == Float(1).bitPattern)
    #expect(BlinkFade.multiplier(openness: .infinity).bitPattern == Float(1).bitPattern)
    #expect(BlinkFade.multiplier(openness: -.infinity).bitPattern == Float(1).bitPattern)
    #expect(BlinkFade.multiplier(openness: -0.0).bitPattern == Float(0.4).bitPattern)
}

private func clothSampleRig() -> (AvatarRig, [String: (Float, Float) -> Float]) {
    let body = AvatarPart(id: "body", kind: .body, rect: CGRect(x: 0, y: 0, width: 120, height: 160), zOrder: 0,
                          mesh: .grid(rect: CGRect(x: 0, y: 0, width: 120, height: 160), columns: 5, rows: 7))
    let hemRect = CGRect(x: 10, y: 90, width: 100, height: 60)
    let hemMesh = DeformableMesh.grid(rect: hemRect, columns: 12, rows: 5)
    let hemFreedom = hemMesh.vertices.map { v -> Float in
        let t = (v.y - 90) / 60
        return t < 0.15 ? 0.0 : (t < 0.3 ? 0.05 : 0.9)
    }
    let hem = AvatarPart(id: "hemParts", kind: .accessory, parentID: "body", rect: hemRect, zOrder: 4, mesh: hemMesh,
                         deformations: [.clothPinch(ClothPinch(
                            heldX: ClothPullParameters.grab("hemParts"), heldY: ClothPullParameters.grabY("hemParts"),
                            pull: ClothPullParameters.pull("hemParts"), leanX: ClothPullParameters.pullX("hemParts"),
                            leanY: ClothPullParameters.pullY("hemParts"), radius: 14, gather: SIMD2(0.5, 0.3),
                            reach: SIMD2(8, 6), freedom: hemFreedom))])
    let armRect = CGRect(x: 80, y: 20, width: 30, height: 100)
    let armMesh = DeformableMesh.grid(rect: armRect, columns: 5, rows: 12)
    let armFreedom = armMesh.vertices.map { v -> Float in
        let t = (v.y - 20) / 100
        return t < 0.1 ? 0.0 : (t > 0.85 ? 0.04 : 0.8)
    }
    let arm = AvatarPart(id: "armRightParts", kind: .accessory, parentID: "body", rect: CGRect(x: 80, y: 20, width: 30, height: 100),
                         zOrder: 6, mesh: armMesh,
                         deformations: [.clothPinch(ClothPinch(
                            heldX: ClothPullParameters.grab("armRightParts"), heldY: ClothPullParameters.grabY("armRightParts"),
                            pull: ClothPullParameters.pull("armRightParts"), leanX: ClothPullParameters.pullX("armRightParts"),
                            leanY: ClothPullParameters.pullY("armRightParts"), radius: 13, gather: SIMD2(0.5, 0.4),
                            reach: SIMD2(7, 9), freedom: armFreedom))])
    let noPinch = AvatarPart(id: "quiet", kind: .accessory, parentID: "body",
                             rect: CGRect(x: 0, y: 0, width: 120, height: 160), zOrder: 2,
                             mesh: .grid(rect: CGRect(x: 0, y: 0, width: 120, height: 160), columns: 2, rows: 2))
    var parameters = StandardParameters.all
    for id in ["hemParts", "armRightParts"] { parameters.append(contentsOf: ClothPullParameters.descriptors(id)) }
    let rig = AvatarRig(imageWidth: 120, imageHeight: 160, parts: [body, noPinch, hem, arm], parameters: parameters)
    let covers: [String: (Float, Float) -> Float] = [
        "hemParts": { x, y in (x > 14 && y > 96) ? 0.9 : 0 },
        "armRightParts": { x, y in (x > 80 && y < 116) ? 0.8 : 0 },
        "body": { _, _ in 1 },
        "quiet": { _, _ in 1 },
    ]
    return (rig, covers)
}

@Test func rustAndSwiftClothGripGrabAndOffsetMatch() throws {
    let (rig, maps) = clothSampleRig()
    let allCovers: (AvatarPart, SIMD2<Float>) -> Bool = { part, point in
        (maps[part.id]?(point.x, point.y) ?? 0) > 0.5
    }
    for y in stride(from: Float(0), through: 158, by: 3.5) {
        for x in stride(from: Float(2), through: 118, by: 4.5) {
            let point = SIMD2(x, y)
            let a = ClothGrip.grab(rig: rig, at: point, backend: .swift, covers: allCovers)
            let b = ClothGrip.grab(rig: rig, at: point, backend: .rust, covers: allCovers)
            #expect(a == b, "cloth point \(point): \(String(describing: a)) vs \(String(describing: b))")
            if let a { #expect(!a.usesRust) }
            if let b {
                #expect(b.usesRust)
                let test = point + SIMD2(a?.reach.x ?? 1, -(a?.reach.y ?? 1))
                let oa = a?.offset(at: test) ?? .zero
                let ob = b.offset(at: test)
                #expect(oa.x.bitPattern == ob.x.bitPattern && oa.y.bitPattern == ob.y.bitPattern)
            }
        }
    }
    for point in [SIMD2<Float>(.nan, 50), SIMD2(50, .infinity), SIMD2(-10, -10), SIMD2(120, 160), SIMD2(119.999, 159.999)] {
        let a = ClothGrip.grab(rig: rig, at: point, backend: .swift, covers: allCovers)
        let b = ClothGrip.grab(rig: rig, at: point, backend: .rust, covers: allCovers)
        #expect(a == b, "odd cloth point \(point)")
        if let b { #expect(b.usesRust) }
    }
    // Callback sequence and short-circuit behaviour (first call happens after pinch exists).
    final class Log { var entries: [String] = [] }
    for backend: CoreBackend in [.swift, .rust] {
        let log = Log()
        let result = ClothGrip.grab(rig: rig, at: SIMD2(50, 120), backend: backend) { part, point in
            log.entries.append("\(part.id):\(point.x.bitPattern):\(point.y.bitPattern)")
            return (maps[part.id]?(point.x, point.y) ?? 0) > 0.5
        }
        #expect(result != nil)
        #expect(result?.partID != nil)
        if backend == .swift {
            let swiftLog = log.entries
            let rustLog = Log()
            let rustResult = ClothGrip.grab(rig: rig, at: SIMD2(50, 120), backend: .rust) { part, point in
                rustLog.entries.append("\(part.id):\(point.x.bitPattern):\(point.y.bitPattern)")
                return (maps[part.id]?(point.x, point.y) ?? 0) > 0.5
            }
            #expect(rustResult != nil)
            #expect(swiftLog == rustLog.entries)
        }
    }
    // A covers callback that rejects everything returns nil on both backends.
    for point in [SIMD2<Float>(50, 120), SIMD2(95, 60)] {
        let a = ClothGrip.grab(rig: rig, at: point, backend: .swift) { _, _ in false }
        let b = ClothGrip.grab(rig: rig, at: point, backend: .rust) { _, _ in false }
        #expect(a == nil && b == nil)
    }
    // isPullable matches whether a piece has a cloth pinch.
    for part in rig.parts {
        let hasPinch = part.deformations.contains {
            if case .clothPinch = $0 { return true }
            return false
        }
        #expect(ClothGrip.isPullable(part) == hasPinch)
    }
}

@Test func rustAndSwiftSurfacePatchOnPartParallaxStyleRigMatch() throws {
    // A compact PartParallax-style rig with hem, arms, neckwear, wings, tail
    // and objects, all with ClothPinch freedom and region sway.
    let (rig, vertices) = hairAndArmRig()
    let projection = RenderProjectionContract(imageWidth: rig.imageWidth, imageHeight: rig.imageHeight)
    func alpha(_ id: String, _ uv: SIMD2<Float>) -> Float {
        if id == "hairFrontParts" || id == "hairBackParts" { return uv.y > 0.02 && uv.y < 0.98 ? 1 : 0 }
        if id == "armRightParts" || id == "armLeftParts" { return uv.y < 0.96 ? 1 : 0 }
        return 1
    }
    // For each layer, pull at a free point and compare patch meshes for every part.
    let targets: [(SIMD2<Float>, SIMD2<Float>)] = [
        (SIMD2(290, 200), SIMD2(-120, 15)),
        (SIMD2(230, 350), SIMD2(-170, 5)),
        (SIMD2(400, 500), SIMD2(80, 25)),
        (SIMD2(610, 300), SIMD2(45, 15)),
        (SIMD2(190, 300), SIMD2(60, 10)),
    ]
    var refinedCount = 0
    for (point, delta) in targets {
        guard let grip = gripHit(rig, vertices, [:], nil, point, .rust, alpha: alpha) else { continue }
        #expect(grip.usesRust)
        var state = SurfaceInteraction(backend: .rust)
        state.begin(grip)
        state.move(to: point + delta)
        for i in 0...40 { state.update(at: Double(i) / 60) }
        guard let pose = state.pose else { continue }
        guard let swiftPatch = SurfacePatch(pose: pose, vertices: vertices, projection: projection, backend: .swift),
              let rustPatch = SurfacePatch(pose: pose, vertices: vertices, projection: projection, backend: .rust) else {
            continue
        }
        for part in rig.parts {
            let verts = try #require(vertices[part.id])
            let a = swiftPatch.deform(verts, partID: part.id, uvs: part.mesh.uvs, indices: part.mesh.indices)
            let b = rustPatch.deform(verts, partID: part.id, uvs: part.mesh.uvs, indices: part.mesh.indices)
            #expect(MeshBits(a) == MeshBits(b), "parallax part \(part.id)")
            if let b, b.positions.count > verts.count { refinedCount += 1 }
        }
    }
    #expect(refinedCount > 0)
    // Hit with an active pose (unproject + unwarped target) on both backends.
    let (rich, richVertices, alphas) = richRig()
    let alphaRich = alphaClosure(alphas)
    let projection2 = RenderProjectionContract(imageWidth: rich.imageWidth, imageHeight: rich.imageHeight)
    let grip = try #require(gripHit(rich, richVertices, [:], nil, SIMD2(220, 500), .rust, alpha: alphaRich))
    var state = SurfaceInteraction(backend: .rust)
    state.begin(grip)
    state.move(to: SIMD2(280, 520))
    for i in 0...25 { state.update(at: Double(i) / 60) }
    let pose = try #require(state.pose)
    _ = projection2
    for y in stride(from: Float(40), through: 680, by: 37) {
        for x in stride(from: Float(95), through: 340, by: 29) {
            let point = SIMD2(x, y)
            let a = gripHit(rich, richVertices, [:], pose, point, .swift, alpha: alphaRich)
            let b = gripHit(rich, richVertices, [:], pose, point, .rust, alpha: alphaRich)
            #expect(GripBits(a) == GripBits(b), "posed hit \(point) swift=\(String(describing: a.map(GripBits.init))) rust=\(String(describing: b.map(GripBits.init)))")
        }
    }
}
/// Press, pull, hold, release and wait for the pose to clear on both backends.
@discardableResult
private func gestureParity(
    _ label: String, _ rig: AvatarRig, _ vertices: [String: [SIMD3<Float>]],
    _ alpha: @escaping (String, SIMD2<Float>) -> Float,
    at point: SIMD2<Float>, delta: SIMD2<Float>
) throws -> Int? {
    let swiftGripOpt = gripHit(rig, vertices, [:], nil, point, .swift, alpha: alpha)
    let rustGripOpt = gripHit(rig, vertices, [:], nil, point, .rust, alpha: alpha)
    #expect(GripBits(swiftGripOpt) == GripBits(rustGripOpt), "\(label) hit at \(point)")
    guard let swiftGrip = swiftGripOpt, let rustGrip = rustGripOpt else {
        #expect(swiftGripOpt == nil && rustGripOpt == nil)
        return nil
    }
    #expect(!swiftGrip.usesRust)
    #expect(rustGrip.usesRust)
    let response = responseCode(rustGrip.response)
    var a = SurfaceInteraction(backend: .swift)
    var b = SurfaceInteraction(backend: .rust)
    #expect(!a.usesRust && b.usesRust)
    a.begin(swiftGrip); b.begin(rustGrip)
    var time = 0.25
    var postureChecked = false
    func step(_ move: SIMD2<Float>?) {
        if let move { a.move(to: move); b.move(to: move) }
        a.update(at: time); b.update(at: time)
        #expect(PoseBits(a.pose) == PoseBits(b.pose), "\(label) t=\(time) a=\(String(describing: a.pose)) b=\(String(describing: b.pose))")
        #expect(b.usesRust, "\(label) must stay on Rust")
        if !postureChecked, let poseA = a.pose, let poseB = b.pose {
            var va: [ParameterID: Float] = [.angleZ: 3, .bodyAngleZ: -7, .armRightAngle: 2, .bodyY: 0.5]
            var vb = va
            #expect(!poseA.applyPostureReportingRust(to: &va), "\(label) swift posture")
            #expect(poseB.applyPostureReportingRust(to: &vb), "\(label) rust posture")
            #expect(va.keys == vb.keys)
            for (id, value) in va {
                #expect(value.bitPattern == vb[id]?.bitPattern, "\(label) posture \(id)")
            }
            postureChecked = true
        }
    }
    for i in 1...14 {
        time += 1.0 / 60.0
        step(point + delta * (Float(i) / 14.0))
    }
    for _ in 0..<6 {
        time += 1.0 / 60.0
        step(point + delta)
    }
    // A long pause exercises the 0.25 s frame cap.
    time += 4.0
    step(point + delta)
    a.end(); b.end()
    #expect(a.held == nil && b.held == nil)
    var stopped = false
    for i in 1...500 {
        time += 1.0 / 60.0
        a.update(at: time); b.update(at: time)
        #expect(PoseBits(a.pose) == PoseBits(b.pose), "\(label) release step \(i) a=\(String(describing: a.pose)) b=\(String(describing: b.pose))")
        if a.pose == nil && b.pose == nil {
            stopped = true
            break
        }
    }
    #expect(stopped, "\(label) did not come to rest")
    #expect(b.usesRust)
    return response
}

@Test func rustAndSwiftSurfaceGesturePullReleaseStopCoversAllResponses() throws {
    var seen = Set<Int>()
    let (rig, vertices) = hairAndArmRig()
    func alpha(_ id: String, _ uv: SIMD2<Float>) -> Float {
        if id == "hairFrontParts" || id == "hairBackParts" { return uv.y < 0.03 ? 0 : 1 }
        if id == "armRightParts" || id == "armLeftParts" { return uv.y > 0.97 ? 0 : 1 }
        return 1
    }
    let gestures: [(String, SIMD2<Float>, SIMD2<Float>)] = [
        ("head", SIMD2(400, 100), SIMD2(140, 30)),
        ("hairFront", SIMD2(290, 180), SIMD2(-100, 15)),
        ("hairBack", SIMD2(220, 340), SIMD2(-120, 10)),
        ("armRight", SIMD2(610, 500), SIMD2(180, 0)),
        ("armLeft", SIMD2(190, 500), SIMD2(-150, -20)),
        ("bodyFabric", SIMD2(585, 400), SIMD2(40, 10)),
        ("bodySupport", SIMD2(400, 600), SIMD2(40, 10)),
    ]
    for (label, point, delta) in gestures {
        if let code = try gestureParity("hairArm:\(label)", rig, vertices, alpha, at: point, delta: delta) {
            seen.insert(code)
        }
    }
    let (rich, richVertices, alphas) = richRig()
    let alphaRich = alphaClosure(alphas)
    let richGestures: [(String, SIMD2<Float>, SIMD2<Float>)] = [
        ("hem", SIMD2(220, 520), SIMD2(50, 15)),
        ("freeAccessory", SIMD2(125, 250), SIMD2(25, 10)),
        ("freeSupport", SIMD2(190, 280), SIMD2(20, 8)),
        ("eye", SIMD2(190, 90), SIMD2(20, 10)),
        ("head", SIMD2(220, 158), SIMD2(60, 10)),
        ("armLeft", SIMD2(57, 420), SIMD2(-60, -10)),
        ("armRight", SIMD2(382, 420), SIMD2(60, -10)),
        ("hairCrown", SIMD2(220, 30), SIMD2(50, -20)),
    ]
    for (label, point, delta) in richGestures {
        if let code = try gestureParity("rich:\(label)", rich, richVertices, alphaRich, at: point, delta: delta) {
            seen.insert(code)
        }
    }
    #expect(seen == Set(0...5), "seen responses \(seen.sorted())")
}

@Test func rustAndSwiftSurfaceInteractionOddTimingAndNilGesturesMatch() throws {
    let (rig, vertices, alphas) = richRig()
    let alpha = alphaClosure(alphas)
    let point = SIMD2<Float>(220, 520)
    let swiftGrip = try #require(gripHit(rig, vertices, [:], nil, point, .swift, alpha: alpha))
    let rustGrip = try #require(gripHit(rig, vertices, [:], nil, point, .rust, alpha: alpha))
    var a = SurfaceInteraction(backend: .swift)
    var b = SurfaceInteraction(backend: .rust)
    var time = 10.0
    // Update before any press, including non-finite time.
    for t in [time, time, time + 4.0, time - 1.0, time + 0.01, .nan, .infinity, -.infinity] {
        a.update(at: t); b.update(at: t)
        #expect(PoseBits(a.pose) == PoseBits(b.pose))
        #expect(a.held == nil && b.held == nil)
    }
    time += 0.02
    a.begin(nil); b.begin(nil)
    a.begin(swiftGrip); b.begin(rustGrip)
    #expect(a.held != nil && b.held != nil)
    a.move(to: point + SIMD2(30, 10)); b.move(to: point + SIMD2(30, 10))
    for _ in 0..<12 {
        time += 1.0 / 60.0
        a.update(at: time); b.update(at: time)
        #expect(PoseBits(a.pose) == PoseBits(b.pose))
    }
    let heldPose = try #require(a.pose)
    #expect(PoseBits(heldPose) == PoseBits(try #require(b.pose)))
    // begin(nil) ends the hold but leaves the current pose alone, as in Swift.
    a.begin(nil); b.begin(nil)
    #expect(a.held == nil && b.held == nil)
    #expect(PoseBits(a.pose) == PoseBits(b.pose))
    a.end(); b.end()
    // Re-press while the old bounce is still active: begin resets velocities/pose.
    a.begin(swiftGrip); b.begin(rustGrip)
    #expect(a.pose == nil && b.pose == nil)
    a.move(to: point + SIMD2(20, -5)); b.move(to: point + SIMD2(20, -5))
    // Same time, backwards time, huge gap, non-finite points and times.
    for (t, move) in [(time, SIMD2<Float>(0, 0)), (time, SIMD2(30, 10)), (time - 0.5, SIMD2(35, 12)),
                      (time + 4.0, SIMD2(40, 12)), (time + 4.01, SIMD2(.nan, 1)),
                      (time + 4.02, SIMD2(.infinity, 2)), (.nan, SIMD2(42, 13)),
                      (time + 4.03, SIMD2(42, 13))] {
        a.move(to: move); b.move(to: move)
        a.update(at: t); b.update(at: t)
        #expect(PoseBits(a.pose) == PoseBits(b.pose), "t=\(t) move=\(move)")
    }
    a.end(); b.end()
    var t = time + 4.05
    var stopped = false
    for step in 0..<500 {
        t += step % 7 == 0 ? 0.2 : 1.0 / 60.0
        a.update(at: t); b.update(at: t)
        #expect(PoseBits(a.pose) == PoseBits(b.pose), "stop step \(step)")
        if a.pose == nil && b.pose == nil { stopped = true; break }
    }
    #expect(stopped)

    // A zero-radius grip rejects moves (non-finite d) through both paths.
    let zeroGrip = SurfaceGrip(
        partID: "hemParts", kind: .accessory, start: point, edge: 0.5, radius: 0,
        response: .fabric, separated: true, triangle: SIMD3(0, 1, 2), weights: SIMD3(1, 0, 0), usesRust: false)
    var za = SurfaceInteraction(backend: .swift)
    var zb = SurfaceInteraction(backend: .rust)
    za.begin(zeroGrip); zb.begin(zeroGrip)
    za.move(to: point + SIMD2(10, 10)); zb.move(to: point + SIMD2(10, 10))
    for i in 0...5 {
        za.update(at: Double(i) / 60); zb.update(at: Double(i) / 60)
        #expect(PoseBits(za.pose) == PoseBits(zb.pose))
    }
}

@Test func rustAndSwiftSurfacePatchOddValuesMatch() throws {
    let sample = PullSample()
    let projection = sample.camera
    let vertices = try #require(sample.points["body"])
    let uvs = sample.rig.parts[0].mesh.uvs
    let indices = sample.rig.parts[0].mesh.indices
    func makePose(radius: Float, translation: SIMD2<Float>, depth: Float, drape: SIMD2<Float>,
                  response: SurfaceGrip.Response, edge: Float) -> SurfacePose {
        let grip = SurfaceGrip(
            partID: "body", kind: .body, start: SIMD2(240, 300), edge: edge, radius: radius,
            response: response, separated: response == .hair, triangle: SIMD3(0, 1, 2),
            weights: SIMD3(0.25, 0.5, 0.25), usesRust: false)
        return SurfacePose(grip: grip, translation: translation, depth: depth, drape: drape)
    }
    let cases: [(Float, SIMD2<Float>, Float, SIMD2<Float>, SurfaceGrip.Response, Float)] = [
        (0, SIMD2(0.2, 0.1), 0.1, SIMD2(0, 0), .fabric, 0.3),
        (-1, SIMD2(0.2, 0.1), 0.1, SIMD2(0, 0), .fabric, 0.3),
        (.nan, SIMD2(0.2, 0.1), 0.1, SIMD2(0, 0), .fabric, 0.3),
        (.infinity, SIMD2(0.2, 0.1), 0.1, SIMD2(0, 0), .fabric, 0.3),
        (45, SIMD2(.nan, 0.1), 0.1, SIMD2(0, 0), .fabric, 0.3),
        (45, SIMD2(.infinity, 0.1), .nan, SIMD2(0, 0), .hair, .nan),
        (45, SIMD2(0.2, -.infinity), .infinity, SIMD2(.nan, 0), .head, 0),
        (1e-6, SIMD2(0.2, 0.1), 0.2, SIMD2(0.05, 0.1), .hair, 1),
        (30, SIMD2(-0.3, 0.2), 0.35, SIMD2(-0.06, 0.2), .fabric, -2),
        (1000, SIMD2(0.4, -0.3), 0.4, SIMD2(0.2, -0.4), .fabric, 5),
    ]
    for (radius, translation, depth, drape, response, edge) in cases {
        let pose = makePose(radius: radius, translation: translation, depth: depth, drape: drape,
                            response: response, edge: edge)
        let a = SurfacePatch(pose: pose, vertices: sample.points, projection: projection, backend: .swift)
        let b = SurfacePatch(pose: pose, vertices: sample.points, projection: projection, backend: .rust)
        #expect((a == nil) == (b == nil))
        guard let a, let b else { continue }
        let ma = a.deform(vertices, partID: "body", uvs: uvs, indices: indices)
        let mb = b.deform(vertices, partID: "body", uvs: uvs, indices: indices)
        #expect(MeshBits(ma) == MeshBits(mb), "radius=\(radius) response=\(response)")
        for p in [SIMD2<Float>(240, 300), SIMD2(140, 60), SIMD2<Float>(.nan, 0), SIMD2(1e9, -1e9)] {
            let ua = a.unproject(p)
            let ub = b.unproject(p)
            #expect(ua.x.bitPattern == ub.x.bitPattern && ua.y.bitPattern == ub.y.bitPattern,
                    "unproject radius=\(radius) p=\(p): \(ua) vs \(ub)")
        }
    }
}

private func oddClothRig() -> AvatarRig {
    func grid(_ rect: CGRect, _ c: Int, _ r: Int) -> DeformableMesh { .grid(rect: rect, columns: c, rows: r) }
    let pinchBase = ClothPinch(
        heldX: ClothPullParameters.grab("p"), heldY: ClothPullParameters.grabY("p"),
        pull: ClothPullParameters.pull("p"), leanX: ClothPullParameters.pullX("p"),
        leanY: ClothPullParameters.pullY("p"), radius: 10, gather: SIMD2(0.5, 0.5),
        reach: SIMD2(5, 5), freedom: [1, 1, 1, 1, 1, 1, 1, 1, 1])
    var p = ClothPullParameters.descriptors("p")
    let parts: [AvatarPart] = [
        AvatarPart(id: "zero", kind: .accessory, rect: CGRect(x: 10, y: 10, width: 0, height: 0), zOrder: 9,
                   mesh: grid(CGRect(x: 10, y: 10, width: 20, height: 20), 1, 1),
                   deformations: [.clothPinch(pinchBase)]),
        AvatarPart(id: "shortFreedom", kind: .accessory, rect: CGRect(x: 0, y: 0, width: 40, height: 40), zOrder: 8,
                   mesh: grid(CGRect(x: 0, y: 0, width: 40, height: 40), 2, 2),
                   deformations: [.clothPinch(ClothPinch(
                    heldX: ClothPullParameters.grab("shortFreedom"), heldY: ClothPullParameters.grabY("shortFreedom"),
                    pull: ClothPullParameters.pull("shortFreedom"), leanX: ClothPullParameters.pullX("shortFreedom"),
                    leanY: ClothPullParameters.pullY("shortFreedom"), radius: 10, gather: SIMD2(0.5, 0.5),
                    reach: SIMD2(5, 5), freedom: [1, 1]))]),
        AvatarPart(id: "negativeRect", kind: .accessory, rect: CGRect(x: 80, y: 60, width: -40, height: -30), zOrder: 5,
                   mesh: grid(CGRect(x: 40, y: 30, width: 40, height: 30), 3, 3),
                   deformations: [
                    .clothPinch(pinchBase),
                    .clothPinch(ClothPinch(
                        heldX: ClothPullParameters.grab("second"), heldY: ClothPullParameters.grabY("second"),
                        pull: ClothPullParameters.pull("second"), leanX: ClothPullParameters.pullX("second"),
                        leanY: ClothPullParameters.pullY("second"), radius: 10, gather: SIMD2(0.5, 0.5),
                        reach: SIMD2(5, 5), freedom: [0, 0, 0, 0, 0, 0, 0, 0, 0]))]),
        AvatarPart(id: "tiny", kind: .accessory, rect: CGRect(x: 90, y: 10, width: 30, height: 30), zOrder: 4,
                   mesh: grid(CGRect(x: 90, y: 10, width: 30, height: 30), 1, 1),
                   deformations: [.clothPinch(ClothPinch(
                    heldX: ClothPullParameters.grab("tiny"), heldY: ClothPullParameters.grabY("tiny"),
                    pull: ClothPullParameters.pull("tiny"), leanX: ClothPullParameters.pullX("tiny"),
                    leanY: ClothPullParameters.pullY("tiny"), radius: 10, gather: SIMD2(0.5, 0.5),
                    reach: SIMD2(-5, 0), freedom: [1, 1, 1, 1]))]),
    ]
    for id in ["p", "shortFreedom", "second", "tiny"] { p.append(contentsOf: ClothPullParameters.descriptors(id)) }
    return AvatarRig(imageWidth: 130, imageHeight: 80, parts: parts, parameters: p)
}

@Test func rustBlinkFadeHitGridMatchesSwiftAcrossOpenness() throws {
    let (rig, vertices, alphas) = richRig()
    let alphaRich = alphaClosure(alphas)
    let alpha: (String, SIMD2<Float>) -> Float = { id, uv in
        if id == "eyeLeft" { return 0.075 }
        return alphaRich(id, uv)
    }
    let eyePoint = SIMD2<Float>(190, 90)
    for index in 0...200 {
        let openness = Float(index) / 200
        let params: [ParameterID: Float] = [.eyeLeftOpen: openness]
        let a = gripHit(rig, vertices, params, nil, eyePoint, .swift, alpha: alpha)
        let b = gripHit(rig, vertices, params, nil, eyePoint, .rust, alpha: alpha)
        #expect(GripBits(a) == GripBits(b), "blink hit openness \(index)/200")
        if let b { #expect(b.usesRust) }
    }
    for value in [Float.nan, .infinity, -.infinity, -2, 2] {
        let params: [ParameterID: Float] = [.eyeLeftOpen: value]
        let a = gripHit(rig, vertices, params, nil, eyePoint, .swift, alpha: alpha)
        let b = gripHit(rig, vertices, params, nil, eyePoint, .rust, alpha: alpha)
        #expect(GripBits(a) == GripBits(b), "blink hit openness \(value)")
    }
}

@Test func rustAndSwiftSurfacePatchInitAnchorValidationMatches() throws {
    let sample = PullSample()
    let pose = SurfacePose(
        grip: SurfaceGrip(
            partID: "body", kind: .body, start: SIMD2(240, 300), edge: 0.4, radius: 40,
            response: .fabric, separated: false, triangle: SIMD3(0, 1, 2),
            weights: SIMD3(0.2, 0.3, 0.5), usesRust: false),
        translation: SIMD2(0.1, -0.05), depth: 0.1, drape: SIMD2(0.02, 0.05))
    let goodA = SurfacePatch(pose: pose, vertices: sample.points, projection: sample.camera, backend: .swift)
    let goodB = SurfacePatch(pose: pose, vertices: sample.points, projection: sample.camera, backend: .rust)
    #expect(goodA != nil && goodB != nil)
    #expect(goodA?.usesRust == false && goodB?.usesRust == true)
    #expect(goodA?.center.x.bitPattern == goodB?.center.x.bitPattern)
    #expect(goodA?.center.y.bitPattern == goodB?.center.y.bitPattern)

    // Missing part, short vertex list, non-finite vertices and zero-sized projections all fail identically.
    var missing = sample.points
    missing.removeValue(forKey: "body")
    var short = sample.points
    short["body"] = Array((sample.points["body"] ?? []).prefix(2))
    var nan = sample.points
    var bodyVerts = nan["body"] ?? []
    bodyVerts[2] = SIMD3(.nan, bodyVerts[2].y, bodyVerts[2].z)
    nan["body"] = bodyVerts
    var inf = bodyVerts
    inf[0] = SIMD3(bodyVerts[0].x, .infinity, bodyVerts[0].z)
    var infVerts = sample.points
    infVerts["body"] = inf
    let badVertices: [[String: [SIMD3<Float>]]] = [missing, short, nan, infVerts, [:]]
    for verts in badVertices {
        let a = SurfacePatch(pose: pose, vertices: verts, projection: sample.camera, backend: .swift)
        let b = SurfacePatch(pose: pose, vertices: verts, projection: sample.camera, backend: .rust)
        #expect(a == nil && b == nil, "bad anchor vertices")
    }
    let emptyProjection = RenderProjectionContract(imageWidth: 400, imageHeight: 0)
    #expect(SurfacePatch(pose: pose, vertices: sample.points, projection: emptyProjection, backend: .swift) == nil)
    #expect(SurfacePatch(pose: pose, vertices: sample.points, projection: emptyProjection, backend: .rust) == nil)
    let negativeProjection = RenderProjectionContract(imageWidth: -5, imageHeight: -5)
    #expect(SurfacePatch(pose: pose, vertices: sample.points, projection: negativeProjection, backend: .swift) == nil)
    #expect(SurfacePatch(pose: pose, vertices: sample.points, projection: negativeProjection, backend: .rust) == nil)
    // A non-patch response returns nil from both backends without recording a fallback.
    let supportPose = SurfacePose(
        grip: SurfaceGrip(
            partID: "body", kind: .body, start: SIMD2(240, 300), edge: 0.4, radius: 40,
            response: .support, separated: false, triangle: SIMD3(0, 1, 2),
            weights: SIMD3(0.2, 0.3, 0.5), usesRust: false),
        translation: SIMD2(0.1, -0.05), depth: 0, drape: .zero)
    #expect(SurfacePatch(pose: supportPose, vertices: sample.points, projection: sample.camera, backend: .swift) == nil)
    #expect(SurfacePatch(pose: supportPose, vertices: sample.points, projection: sample.camera, backend: .rust) == nil)
}

@Test func rustAndSwiftClothGripOddRigsAndBoundariesMatch() throws {
    let rig = oddClothRig()
    let covers: (AvatarPart, SIMD2<Float>) -> Bool = { _, _ in true }
    // Points around the negative-size rect and its exclusive max edges.
    for y in stride(from: Float(28), through: 62, by: 3.5) {
        for x in stride(from: Float(38), through: 82, by: 3.5) {
            let point = SIMD2(x, y)
            let a = ClothGrip.grab(rig: rig, at: point, backend: .swift, covers: covers)
            let b = ClothGrip.grab(rig: rig, at: point, backend: .rust, covers: covers)
            #expect(a == b, "odd cloth at \(point): \(String(describing: a)) vs \(String(describing: b))")
            if let b {
                #expect(b.usesRust)
                #expect(b.partID == "negativeRect")
                #expect(b.grab == ClothPullParameters.grab("p")) // first pinch wins
                // Tiny reach (-5, 0) clamps to at least 1.
                if b.partID == "tiny" { #expect(b.reach.x >= 1) }
            }
        }
    }
    for point in [SIMD2<Float>(40, 30), SIMD2(80, 30), SIMD2(40, 60), SIMD2(80, 60),
                  SIMD2(0, 0), SIMD2(40, 40), SIMD2(90, 10), SIMD2(120, 40),
                  SIMD2<Float>(.nan, 30), SIMD2(50, .infinity)] {
        let a = ClothGrip.grab(rig: rig, at: point, backend: .swift, covers: covers)
        let b = ClothGrip.grab(rig: rig, at: point, backend: .rust, covers: covers)
        #expect(a == b, "odd boundary \(point): \(String(describing: a)) vs \(String(describing: b))")
    }
    #expect(ClothGrip.grab(rig: rig, at: SIMD2(99, 20), backend: .rust, covers: covers)?.partID == "tiny")
}

#endif
