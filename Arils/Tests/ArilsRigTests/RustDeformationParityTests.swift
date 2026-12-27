#if CASTOR_RUST_CORE
import CoreGraphics
import Foundation
import simd
import Testing
import ArilsCore
import ArilsPlayer

private func vertexBits(_ vertices: [SIMD3<Float>]) -> [UInt32] {
    vertices.flatMap { [$0.x.bitPattern, $0.y.bitPattern, $0.z.bitPattern] }
}

/// Mirrors `PartParallax.pinch`: a `ClothPinch` on per-piece pull parameters.
private func clothPinch(
    _ piece: String,
    radius: Float,
    gather: SIMD2<Float>,
    reach: SIMD2<Float>,
    freedom: [Float]
) -> DeformationOp {
    .clothPinch(ClothPinch(
        heldX: ClothPullParameters.grab(piece),
        heldY: ClothPullParameters.grabY(piece),
        pull: ClothPullParameters.pull(piece),
        leanX: ClothPullParameters.pullX(piece),
        leanY: ClothPullParameters.pullY(piece),
        radius: max(1, radius),
        gather: gather,
        reach: reach,
        freedom: freedom))
}

/// A rig that uses every deformation op: a body with breathing scale and
/// rotation, a v2 depth head with yaw/pitch rotate3D, the legacy bounded
/// head-pitch translation, perspective shift, a swaying fringe, a warp
/// keyform grid, cloth pinches (with shorter freedom arrays), and eye/mouth
/// cards bound to the head surface.
private func everyOpRig() -> AvatarRig {
    let bodyRect = CGRect(x: 40, y: 150, width: 220, height: 250)
    let headRect = CGRect(x: 70, y: 30, width: 160, height: 150)
    let eyeL = CGRect(x: 100, y: 90, width: 30, height: 18)
    let eyeR = CGRect(x: 170, y: 90, width: 30, height: 18)
    let mouth = CGRect(x: 135, y: 135, width: 30, height: 12)
    let hair = CGRect(x: 60, y: 20, width: 180, height: 220)

    let bodyOps: [DeformationOp] = [
        .scale(parameter: .breath, pivot: SIMD2(0.5, 1), gainX: 0.01, gainY: 0.02),
        .rotate(parameter: .bodyAngleZ, pivot: SIMD2(0.5, 1), degreesPerUnit: 1),
        .translate(parameter: .bodyAngleX, gainX: 0.004, gainY: 0),
    ]
    var body = AvatarPart(id: "body", kind: .body, rect: bodyRect, pivot: SIMD2(0.5, 1), zOrder: 0,
                          mesh: .grid(rect: bodyRect, columns: 6, rows: 8), deformations: bodyOps)
    body.mesh.depths = body.mesh.vertices.indices.map { Float($0 % 7) * 2.5 }
    var bodyFreedom: [Float] = []
    for vertex in body.mesh.vertices.prefix(50) { // shorter than the 63-vertex mesh
        let v = (vertex.y - Float(bodyRect.minY)) / Float(bodyRect.height)
        bodyFreedom.append(Interpolation.smoothstep(0.05, 0.55, v))
    }
    body.deformations.append(clothPinch(
        "hemParts",
        radius: 0.14 * Float(bodyRect.width),
        gather: SIMD2(0.5, 0.3),
        reach: SIMD2(Float(bodyRect.width) * 0.06, Float(bodyRect.height) * 0.05),
        freedom: bodyFreedom))

    // Built in small typed steps: the CI compiler times out on one literal.
    var keys: [WarpKeyformKey] = []
    for x: Float in [-30, 0, 30] {
        for y: Float in [-15, 0, 15] {
            var offsets: [SIMD2<Float>] = []
            for vertex in 0..<81 {
                let dx: Float = x * 0.01 * Float(vertex % 5)
                let dy: Float = y * 0.02
                offsets.append(SIMD2(dx, dy))
            }
            keys.append(WarpKeyformKey(parameterXValue: x, parameterYValue: y, vertexOffsets: offsets))
        }
    }
    let fringe = CGRect(x: 0.1, y: 0, width: 0.8, height: 0.35)
    var headOps: [DeformationOp] = []
    headOps.append(.rotate3D(parameter: .angleX, axis: .y, pivot: SIMD3(0.5, 0.95, 0), degreesPerUnit: 1))
    headOps.append(.rotate3D(parameter: .angleY, axis: .x, pivot: SIMD3(0.5, 0.95, 0), degreesPerUnit: -1))
    headOps.append(.translate(parameter: .angleY, gainX: 0, gainY: -0.003))
    headOps.append(.rotate(parameter: .angleZ, pivot: SIMD2(0.5, 0.95), degreesPerUnit: 1))
    headOps.append(.perspectiveShift(parameterX: .angleX, parameterY: .angleY, strength: 0.05))
    headOps.append(.regionSway(parameter: .hairFrontSway, region: fringe, axis: .horizontal, profile: .bell, gain: 0.04))
    headOps.append(.warpKeyform(parameterX: .angleX, parameterY: .angleY, keys: keys))
    var head = AvatarPart(id: "head", kind: .head, parentID: "body", rect: headRect, pivot: SIMD2(0.5, 0.95), zOrder: 1,
                          mesh: .grid(rect: headRect, columns: 8, rows: 8), deformations: headOps)
    head.mesh.depths = head.mesh.vertices.indices.map { 18 + Float(($0 * 7) % 11) * 3 }
    var headFreedom: [Float] = []
    for (index, vertex) in head.mesh.vertices.prefix(60).enumerated() { // shorter than the 81-vertex mesh
        let v = (vertex.y - Float(headRect.minY)) / Float(headRect.height)
        headFreedom.append(Interpolation.smoothstep(0, 0.45, v) * (index % 5 == 0 ? 0.2 : 1))
    }
    // Deliberately listed before the keyform: Swift adds all keyforms first.
    head.deformations.insert(clothPinch(
        "headCloth",
        radius: 22,
        gather: SIMD2(0.4, 0.35),
        reach: SIMD2(6, 4.5),
        freedom: headFreedom), at: 0)

    func card(_ id: String, _ kind: PartKind, _ rect: CGRect, _ ops: [DeformationOp]) -> AvatarPart {
        var part = AvatarPart(id: id, kind: kind, parentID: "head", rect: rect, zOrder: 2,
                              mesh: .grid(rect: rect, columns: 3, rows: 3), deformations: ops)
        part.mesh.depths = part.mesh.vertices.indices.map { 30 + Float($0) }
        return part
    }
    let hairOps: [DeformationOp] = [
        .regionSway(parameter: .hairBackSway, region: CGRect(x: 0, y: 0.3, width: 1, height: 0.7),
                    axis: .horizontal, profile: .rampDown, gain: 0.06),
        .regionSway(parameter: .hairBackSway, region: CGRect(x: 0, y: 0, width: 1, height: 0.5),
                    axis: .vertical, profile: .rampUp, gain: 0.02),
    ]
    let hairBack = AvatarPart(id: "hairBack", kind: .hairBack, rect: hair, zOrder: -1,
                              mesh: .grid(rect: hair, columns: 5, rows: 6), deformations: hairOps)
    let eyeLeftOps: [DeformationOp] = [.scale(parameter: .eyeLeftOpen, pivot: SIMD2(0.5, 0.6), gainX: 0, gainY: 1)]
    let eyeRightOps: [DeformationOp] = [.scale(parameter: .eyeRightOpen, pivot: SIMD2(0.5, 0.6), gainX: 0, gainY: 1)]
    let mouthOps: [DeformationOp] = [
        .scale(parameter: .mouthOpen, pivot: SIMD2(0.5, 0.3), gainX: 0.1, gainY: 1.5),
        .translate(parameter: "customUnknown", gainX: 0.2, gainY: 0),
    ]
    var parts: [AvatarPart] = [hairBack, body, head]
    parts.append(card("eyeLeft", .eyeLeft, eyeL, eyeLeftOps))
    parts.append(card("eyeRight", .eyeRight, eyeR, eyeRightOps))
    parts.append(card("mouth", .mouth, mouth, mouthOps))
    var parameters = StandardParameters.all
    parameters.append(contentsOf: ClothPullParameters.descriptors("hemParts"))
    parameters.append(contentsOf: ClothPullParameters.descriptors("headCloth"))
    return AvatarRig(imageWidth: 300, imageHeight: 420, parts: parts, parameters: parameters)
}

@Test func rustAndSwiftDeformationMatch() {
    let rig = everyOpRig()
    let swift = DeformationEvaluator3D(rig: rig, backend: .swift)
    let rust = DeformationEvaluator3D(rig: rig, backend: .rust)
    #expect(swift.usesRust == false)
    #expect(rust.usesRust == true)
    var mismatched = 0
    for step in 0..<120 {
        let t = Float(step)
        var parameters: [ParameterID: Float] = [:]
        parameters[.angleX] = sin(t * 0.21) * 32
        parameters[.angleY] = cos(t * 0.17) * 16
        parameters[.angleZ] = sin(t * 0.05) * 8
        parameters[.bodyAngleX] = sin(t * 0.11) * 10
        parameters[.bodyAngleZ] = cos(t * 0.07) * 6
        parameters[.breath] = (sin(t * 0.3) + 1) / 2
        parameters[.hairFrontSway] = sin(t * 0.4)
        parameters[.hairBackSway] = cos(t * 0.33)
        parameters[.eyeLeftOpen] = step % 17 == 0 ? 0 : 1
        parameters[.eyeRightOpen] = step % 19 == 0 ? 0.1 : 1
        parameters[.mouthOpen] = (sin(t * 0.9) + 1) / 2
        parameters["customUnknown"] = t * 0.01
        parameters[ClothPullParameters.grab("hemParts")] = (sin(t * 0.13) + 1) / 2
        parameters[ClothPullParameters.grabY("hemParts")] = (cos(t * 0.09) + 1) / 2
        parameters[ClothPullParameters.pull("hemParts")] = (sin(t * 0.31) + 1) / 2
        parameters[ClothPullParameters.pullX("hemParts")] = sin(t * 0.19)
        parameters[ClothPullParameters.pullY("hemParts")] = (cos(t * 0.23) + 1) / 2
        parameters[ClothPullParameters.grab("headCloth")] = (cos(t * 0.08) + 1) / 2
        parameters[ClothPullParameters.grabY("headCloth")] = (sin(t * 0.12) + 1) / 2
        parameters[ClothPullParameters.pull("headCloth")] = (cos(t * 0.27) + 1) / 2
        parameters[ClothPullParameters.pullX("headCloth")] = cos(t * 0.21)
        parameters[ClothPullParameters.pullY("headCloth")] = (sin(t * 0.25) + 1) / 2
        if step % 10 == 0 { parameters[.angleX] = .nan }
        if step % 15 == 0 { parameters.removeValue(forKey: .angleY) }
        if step % 30 == 0 { parameters = [:] }
        if step % 12 == 0 { parameters[ClothPullParameters.pull("hemParts")] = .nan }
        if step % 14 == 0 { parameters[ClothPullParameters.grab("headCloth")] = 3.5 }
        if step % 16 == 0 { parameters[ClothPullParameters.pullX("headCloth")] = -4 }
        let a = swift.evaluate(parameters: parameters)
        let b = rust.evaluate(parameters: parameters)
        #expect(rust.usesRust)
        #expect(Set(a.keys) == Set(b.keys))
        for (id, vertices) in a {
            if vertexBits(vertices) != vertexBits(b[id] ?? []) { mismatched += 1 }
        }
    }
    #expect(mismatched == 0)
}

/// Edge cases: warped keyforms with offset counts that do not match the mesh,
/// a key grid with a missing middle key, and extreme/NaN cloth-pinch values.
private func edgeCaseRig() -> AvatarRig {
    let bodyRect = CGRect(x: 0, y: 0, width: 120, height: 90)
    let eyeRect = CGRect(x: 40, y: 25, width: 30, height: 18)
    let xs: [Float] = [-30, 0, 30]
    let ys: [Float] = [-15, 0, 15]

    func keyOffsets(_ count: Int, _ seed: Int) -> [SIMD2<Float>] {
        var result: [SIMD2<Float>] = []
        if count > 0 {
            for i in 0..<count {
                let f = Float(i), s = Float(seed)
                result.append(SIMD2(s * 0.37 + f * 0.11 - 2, -s * 0.21 + f * 0.07 + 0.5))
            }
        }
        return result
    }

    var mismatchKeys: [WarpKeyformKey] = []
    let mismatchLengths = [7, 30, 40, 0, 7, 30, 7, 30, 40]
    var keyIndex = 0
    for x in xs {
        for y in ys {
            let count = mismatchLengths[keyIndex]
            mismatchKeys.append(WarpKeyformKey(parameterXValue: x, parameterYValue: y,
                                               vertexOffsets: keyOffsets(count, keyIndex)))
            keyIndex += 1
        }
    }
    var gapKeys: [WarpKeyformKey] = []
    var gapIndex = 0
    for x in xs {
        for y in ys where !(x == 0 && y == 0) {
            gapKeys.append(WarpKeyformKey(parameterXValue: x, parameterYValue: y,
                                          vertexOffsets: keyOffsets(30, 10 + gapIndex)))
            gapIndex += 1
        }
    }

    func freedomValues(_ count: Int, seed: Int) -> [Float] {
        var values: [Float] = []
        for i in 0..<count {
            switch (i + seed) % 8 {
            case 0: values.append(0)
            case 1: values.append(-2)
            case 2: values.append(0.25)
            case 3: values.append(1)
            case 4: values.append(3.5)
            case 5: values.append(.nan)
            case 6: values.append(1e-4)
            default: values.append(0.5 + Float(i % 3) * 0.1)
            }
        }
        return values
    }

    let piece = "extreme"
    let heldX = ClothPullParameters.grab(piece)
    let heldY = ClothPullParameters.grabY(piece)
    let pull = ClothPullParameters.pull(piece)
    let leanX = ClothPullParameters.pullX(piece)
    let leanY = ClothPullParameters.pullY(piece)
    func extremePinch(radius: Float, gather: SIMD2<Float>, reach: SIMD2<Float>, freedom: [Float]) -> DeformationOp {
        .clothPinch(ClothPinch(heldX: heldX, heldY: heldY, pull: pull, leanX: leanX, leanY: leanY,
                               radius: radius, gather: gather, reach: reach, freedom: freedom))
    }

    let ops: [DeformationOp] = [
        extremePinch(radius: 1_000_000, gather: SIMD2(4.5, -3.2), reach: SIMD2(10_000, -10_000),
                     freedom: freedomValues(42, seed: 1)),
        .warpKeyform(parameterX: .angleX, parameterY: .angleY, keys: mismatchKeys),
        extremePinch(radius: 0, gather: SIMD2(0.5, 0.4), reach: SIMD2(2, 3), freedom: freedomValues(30, seed: 2)),
        .warpKeyform(parameterX: .angleX, parameterY: .angleY, keys: gapKeys),
        extremePinch(radius: -5, gather: SIMD2(0.5, 0.4), reach: SIMD2(2, 3), freedom: freedomValues(30, seed: 3)),
        .warpKeyform(parameterX: .angleX, parameterY: .angleY, keys: []),
        extremePinch(radius: .nan, gather: SIMD2(0.5, 0.4), reach: SIMD2(2, 3), freedom: freedomValues(30, seed: 4)),
        extremePinch(radius: 1e-4, gather: SIMD2(0.5, 0.4), reach: SIMD2(5, -4), freedom: freedomValues(17, seed: 5)),
    ]
    var body = AvatarPart(id: "body", kind: .body, rect: bodyRect, pivot: SIMD2(0.5, 1), zOrder: 0,
                          mesh: .grid(rect: bodyRect, columns: 5, rows: 4), deformations: ops)
    body.mesh.depths = body.mesh.vertices.indices.map { Float($0 % 5) * 1.5 }
    var eye = AvatarPart(id: "eyeLeft", kind: .eyeLeft, parentID: "body", rect: eyeRect, zOrder: 1,
                         mesh: .grid(rect: eyeRect, columns: 2, rows: 2), deformations: [])
    eye.mesh.depths = eye.mesh.vertices.indices.map { 8 + Float($0) }
    var parameters = StandardParameters.all
    parameters.append(contentsOf: ClothPullParameters.descriptors(piece))
    return AvatarRig(imageWidth: 120, imageHeight: 90, parts: [body, eye], parameters: parameters)
}

@Test func rustAndSwiftMatchKeyformAndClothPinchEdgeCases() {
    let rig = edgeCaseRig()
    let swift = DeformationEvaluator3D(rig: rig, backend: .swift)
    let rust = DeformationEvaluator3D(rig: rig, backend: .rust)
    #expect(swift.usesRust == false)
    #expect(rust.usesRust == true)
    let piece = "extreme"
    var mismatched = 0
    for step in 0..<96 {
        let t = Float(step)
        var parameters: [ParameterID: Float] = [:]
        parameters[.angleX] = sin(t * 0.37) * 44
        parameters[.angleY] = cos(t * 0.29) * 33
        parameters[ClothPullParameters.grab(piece)] = (sin(t * 0.19) * 2.5 + 0.5) * 1.2
        parameters[ClothPullParameters.grabY(piece)] = cos(t * 0.23) * 1.8
        parameters[ClothPullParameters.pull(piece)] = sin(t * 0.31) * 3.5
        parameters[ClothPullParameters.pullX(piece)] = cos(t * 0.27) * 2.2
        parameters[ClothPullParameters.pullY(piece)] = (sin(t * 0.17) + 1) * 1.5
        if step % 4 == 0 { parameters[ClothPullParameters.grab(piece)] = 1000 }
        if step % 5 == 0 { parameters[ClothPullParameters.grabY(piece)] = -1000 }
        if step % 6 == 0 { parameters[ClothPullParameters.pull(piece)] = 1_000_000 }
        if step % 7 == 0 { parameters[ClothPullParameters.pullX(piece)] = -1_000_000 }
        if step % 9 == 0 { parameters[ClothPullParameters.pullY(piece)] = 1_000_000 }
        if step % 11 == 0 { parameters[.angleX] = .nan }
        if step % 12 == 0 { parameters[ClothPullParameters.pull(piece)] = .nan }
        if step % 13 == 0 { parameters[ClothPullParameters.grab(piece)] = .infinity }
        if step % 14 == 0 { parameters[.angleY] = .nan }
        if step % 15 == 0 { parameters[ClothPullParameters.pullX(piece)] = .nan }
        if step % 16 == 0 { parameters[ClothPullParameters.grabY(piece)] = -.infinity }
        if step % 17 == 0 { parameters[.angleX] = .nan; parameters[.angleY] = .nan }
        if step % 18 == 0 { parameters[.angleX] = 120; parameters[.angleY] = -90 }
        if step % 23 == 0 { parameters = [:] }
        let a = swift.evaluate(parameters: parameters)
        let b = rust.evaluate(parameters: parameters)
        #expect(rust.usesRust)
        #expect(Set(a.keys) == Set(b.keys))
        for (id, vertices) in a {
            if vertexBits(vertices) != vertexBits(b[id] ?? []) { mismatched += 1 }
        }
    }
    #expect(mismatched == 0)
}

/// Mirrors `PartParallax.gridMesh`.
private func parallaxGridMesh(_ rect: CGRect, columns: Int) -> DeformableMesh {
    let rows = min(max(Int((16 * rect.height / max(1, rect.width)).rounded()), 4), 40)
    return .grid(rect: rect, columns: columns, rows: rows)
}

/// Mirrors the pulled-clothes rigs that `PartParallaxTests` builds:
/// `addPulledClothes` adds hem/arm/neckwear/wings/tail/objects layers over a
/// body with the same `ClothPinch` constants and freedom fields as
/// `PartParallax.swift` (the test target cannot import ArilsPartInference).
private func parallaxClothesRig() -> AvatarRig {
    let bodyRect = CGRect(x: 30, y: 60, width: 36, height: 64)
    let headRect = CGRect(x: 28, y: 8, width: 40, height: 50)
    let centre = Float(headRect.midX)
    let hemGather = SIMD2<Float>(0.5, 0.3)
    let armGather = SIMD2<Float>(0.5, 0.4)
    func swayGain(_ swing: Float, _ layer: CGRect) -> Float {
        min(0.25, swing * Float(headRect.width) / Float(max(1, layer.width)))
    }
    var parameters = StandardParameters.all
    func addClothParameters(_ id: String) {
        parameters.append(contentsOf: ClothPullParameters.descriptors(id))
    }

    var body = AvatarPart(id: "body", kind: .body, rect: bodyRect, pivot: SIMD2(0.5, 1), zOrder: 0,
                          mesh: .grid(rect: bodyRect, columns: 5, rows: 7),
                          deformations: [
                            .scale(parameter: .breath, pivot: SIMD2(0.5, 1), gainX: 0.01, gainY: 0.02),
                            .rotate(parameter: .bodyAngleZ, pivot: SIMD2(0.5, 1), degreesPerUnit: 1),
                            .translate(parameter: .bodyAngleX, gainX: 0.004, gainY: 0),
                          ])
    body.mesh.depths = body.mesh.vertices.indices.map { Float($0 % 5) * 2 }

    var head = AvatarPart(id: "head", kind: .head, parentID: "body", rect: headRect, pivot: SIMD2(0.5, 0.95),
                          zOrder: 1, mesh: .grid(rect: headRect, columns: 6, rows: 6),
                          deformations: [
                            .rotate3D(parameter: .angleX, axis: .y, pivot: SIMD3(0.5, 0.95, 0), degreesPerUnit: 1),
                            .rotate3D(parameter: .angleY, axis: .x, pivot: SIMD3(0.5, 0.95, 0), degreesPerUnit: -1),
                            .translate(parameter: .angleY, gainX: 0, gainY: -0.003),
                          ])
    head.mesh.depths = head.mesh.vertices.indices.map { 10 + Float($0 % 6) * 2 }

    let hemID = "hemParts"
    let hemRect = CGRect(x: 28, y: 88, width: 40, height: 24)
    let hemMesh = parallaxGridMesh(hemRect, columns: 24)
    let hemWidth = Float(hemRect.width), hemHeight = Float(max(1, hemRect.height))
    let topY = Float(hemRect.minY)
    let waistRamp = max(6, min(Float(hemRect.height) * 0.28, Float(headRect.height) * 0.72))
    let hemFreedom = hemMesh.vertices.map { vertex in
        Interpolation.smoothstep(waistRamp * 0.22, waistRamp, vertex.y - topY)
    }
    addClothParameters(hemID)
    let hem = AvatarPart(id: hemID, kind: .accessory, parentID: "body", rect: hemRect, pivot: SIMD2(0.5, 0),
                         zOrder: 2, mesh: hemMesh, deformations: [
                            clothPinch(hemID, radius: 0.14 * hemWidth, gather: hemGather,
                                       reach: SIMD2(hemWidth, hemHeight) * SIMD2(0.06, 0.05),
                                       freedom: hemFreedom),
                            .regionSway(parameter: .hemSway,
                                        region: CGRect(x: 0, y: 0.12, width: 1, height: 0.88),
                                        axis: .horizontal, profile: .rampDown,
                                        gain: swayGain(0.065, hemRect)),
                         ])

    let arms: [(id: String, rect: CGRect, sway: ParameterID, angle: ParameterID)] = [
        ("armLeftParts", CGRect(x: 22, y: 62, width: 10, height: 42), .armLeftSway, .armLeftAngle),
        ("armRightParts", CGRect(x: 64, y: 62, width: 10, height: 42), .armRightSway, .armRightAngle),
    ]
    var armParts: [AvatarPart] = []
    for arm in arms {
        addClothParameters(arm.id)
        let mesh = parallaxGridMesh(arm.rect, columns: 16)
        let shoulder = SIMD2<Float>(Float(arm.rect.midX), Float(arm.rect.minY))
        let hand = SIMD2<Float>(Float(arm.rect.midX), Float(arm.rect.maxY))
        let axis = hand - shoulder
        let length = max(1, simd_length(axis)), direction = axis / length
        let along = mesh.vertices.map { simd_dot($0 - shoulder, direction) / length }
        let free = along.map {
            Interpolation.smoothstep(0.04, 0.20, $0) * (1 - Interpolation.smoothstep(0.76, 0.90, $0))
        }
        let shoulderPivot = SIMD2(
            Interpolation.clamp((shoulder.x - Float(arm.rect.minX)) / Float(max(1, arm.rect.width)), 0.1...0.9),
            Interpolation.clamp((shoulder.y - Float(arm.rect.minY)) / Float(max(1, arm.rect.height)), 0...0.35)
        )
        let armHeight = Float(max(1, arm.rect.height))
        armParts.append(AvatarPart(
            id: arm.id, kind: .accessory, parentID: "body", rect: arm.rect, pivot: shoulderPivot,
            zOrder: 3, mesh: mesh, deformations: [
                .rotate(parameter: arm.angle, pivot: shoulderPivot, degreesPerUnit: 1),
                clothPinch(arm.id, radius: 0.16 * length, gather: armGather,
                           reach: SIMD2(repeating: 0.08 * length), freedom: free),
                .regionSway(parameter: arm.sway, region: CGRect(x: 0, y: 0, width: 1, height: 1),
                            axis: .horizontal, profile: .rampDown,
                            gain: 0.008 * Float(body.rect.width) * 0.28 / Float(max(1, arm.rect.width))),
                .translate(parameter: .shoulderY, gainX: 0,
                           gainY: -0.012 * Float(body.rect.height) / armHeight),
            ]))
    }

    let neckID = "neckwearParts"
    let neckRect = CGRect(x: 42, y: 60, width: 12, height: 16)
    let neckMesh = parallaxGridMesh(neckRect, columns: 12)
    let nw = Float(neckRect.width), nh = Float(max(1, neckRect.height))
    let neckFree = neckMesh.vertices.map {
        Interpolation.smoothstep(0.05, 0.28, ($0.y - Float(neckRect.minY)) / nh)
    }
    addClothParameters(neckID)
    let neck = AvatarPart(id: neckID, kind: .accessory, parentID: "body", rect: neckRect, pivot: SIMD2(0.5, 0),
                          zOrder: 4, mesh: neckMesh, deformations: [
                            clothPinch(neckID, radius: max(4, 0.22 * max(nw, nh)), gather: armGather,
                                       reach: SIMD2(nw, nh) * 0.09, freedom: neckFree),
                            .regionSway(parameter: .neckwearSway,
                                        region: CGRect(x: 0, y: 0.08, width: 1, height: 0.92),
                                        axis: .horizontal, profile: .rampDown,
                                        gain: swayGain(0.055, neckRect)),
                          ])

    let wingsID = "wingsParts"
    let wingsRect = CGRect(x: 10, y: 58, width: 18, height: 44)
    let wingsMesh = parallaxGridMesh(wingsRect, columns: 16)
    let ww = Float(wingsRect.width), wh = Float(max(1, wingsRect.height))
    let halfSpan = max(1, ww * 0.5)
    let wingsFree = wingsMesh.vertices.map {
        Interpolation.smoothstep(0.06, 0.30, abs($0.x - centre) / halfSpan)
    }
    addClothParameters(wingsID)
    let wings = AvatarPart(id: wingsID, kind: .accessory, parentID: "body", rect: wingsRect, pivot: SIMD2(0.5, 0.5),
                           zOrder: -12, mesh: wingsMesh, deformations: [
                            .scale(parameter: .breath, pivot: SIMD2(0.5, 0.5), gainX: 0.025, gainY: 0.014),
                            clothPinch(wingsID, radius: max(4, 0.18 * max(ww, wh)), gather: armGather,
                                       reach: SIMD2(ww, wh) * 0.08, freedom: wingsFree),
                            .regionSway(parameter: .wingSway, region: CGRect(x: 0, y: 0, width: 1, height: 1),
                                        axis: .vertical, profile: .bell, gain: swayGain(0.05, wingsRect)),
                           ])

    let tailID = "tailParts"
    let tailRect = CGRect(x: 66, y: 94, width: 20, height: 22)
    let tailMesh = parallaxGridMesh(tailRect, columns: 12)
    let tw = Float(tailRect.width), th = Float(max(1, tailRect.height))
    let base = SIMD2(Interpolation.clamp(centre, Float(tailRect.minX)...Float(tailRect.maxX)),
                     Float(tailRect.minY))
    let maxDist = max(1, hypot(tw, th) * 0.75)
    let tailFree = tailMesh.vertices.map {
        Interpolation.smoothstep(0.06, 0.30, simd_distance($0, base) / maxDist)
    }
    addClothParameters(tailID)
    let tail = AvatarPart(id: tailID, kind: .accessory, parentID: "body", rect: tailRect, pivot: SIMD2(0.5, 0.2),
                          zOrder: -8, mesh: tailMesh, deformations: [
                            clothPinch(tailID, radius: max(4, 0.20 * max(tw, th)), gather: armGather,
                                       reach: SIMD2(tw, th) * 0.09, freedom: tailFree),
                            .regionSway(parameter: .tailSway, region: CGRect(x: 0, y: 0, width: 1, height: 1),
                                        axis: .horizontal, profile: .rampDown,
                                        gain: swayGain(0.085, tailRect)),
                          ])

    let objectsID = "objectsParts"
    let objectsRect = CGRect(x: 30, y: 90, width: 8, height: 22)
    let objectsMesh = parallaxGridMesh(objectsRect, columns: 16)
    let ow = Float(objectsRect.width), oh = Float(max(1, objectsRect.height))
    let objectsFree = objectsMesh.vertices.map {
        Interpolation.smoothstep(0.03, 0.20, ($0.y - Float(objectsRect.minY)) / oh)
    }
    addClothParameters(objectsID)
    let objects = AvatarPart(id: objectsID, kind: .accessory, parentID: "body", rect: objectsRect,
                             pivot: SIMD2(0.5, 0), zOrder: 5, mesh: objectsMesh, deformations: [
                                clothPinch(objectsID, radius: max(4, 0.18 * max(ow, oh)), gather: armGather,
                                           reach: SIMD2(ow, oh) * 0.08, freedom: objectsFree),
                                .regionSway(parameter: .objectsSway,
                                            region: CGRect(x: 0, y: 0.05, width: 1, height: 0.95),
                                            axis: .horizontal, profile: .rampDown,
                                            gain: swayGain(0.06, objectsRect)),
                             ])

    let parts = [wings, tail, body, head, hem, neck, objects] + armParts
    return AvatarRig(imageWidth: 96, imageHeight: 128, parts: parts, parameters: parameters)
}

@Test func rustAndSwiftMatchPartParallaxClothRigs() {
    let rig = parallaxClothesRig()
    let swift = DeformationEvaluator3D(rig: rig, backend: .swift)
    let rust = DeformationEvaluator3D(rig: rig, backend: .rust)
    #expect(swift.usesRust == false)
    #expect(rust.usesRust == true)
    let pieces = ["hemParts", "armLeftParts", "armRightParts", "neckwearParts",
                  "wingsParts", "tailParts", "objectsParts"]
    var mismatched = 0
    for step in 0..<100 {
        let t = Float(step)
        var parameters: [ParameterID: Float] = [:]
        for (index, piece) in pieces.enumerated() {
            let phase = Float(index) * 0.37
            parameters[ClothPullParameters.grab(piece)] = (sin(t * 0.11 + phase) + 1) / 2
            parameters[ClothPullParameters.grabY(piece)] = (cos(t * 0.13 + phase) + 1) / 2
            parameters[ClothPullParameters.pull(piece)] = max(0, sin(t * 0.29 + phase))
            parameters[ClothPullParameters.pullX(piece)] = cos(t * 0.19 + phase) * 1.3
            parameters[ClothPullParameters.pullY(piece)] = (sin(t * 0.23 + phase) + 1) / 2
        }
        parameters[.angleX] = sin(t * 0.21) * 32
        parameters[.angleY] = cos(t * 0.17) * 16
        parameters[.angleZ] = sin(t * 0.05) * 8
        parameters[.bodyAngleX] = sin(t * 0.11) * 10
        parameters[.bodyAngleZ] = cos(t * 0.07) * 6
        parameters[.breath] = (sin(t * 0.3) + 1) / 2
        parameters[.hemSway] = sin(t * 0.4)
        parameters[.neckwearSway] = cos(t * 0.35)
        parameters[.wingSway] = sin(t * 0.31)
        parameters[.tailSway] = cos(t * 0.27)
        parameters[.objectsSway] = sin(t * 0.45)
        parameters[.armLeftSway] = cos(t * 0.33)
        parameters[.armRightSway] = sin(t * 0.37)
        parameters[.armLeftAngle] = cos(t * 0.15) * 12
        parameters[.armRightAngle] = sin(t * 0.18) * 12
        parameters[.shoulderY] = sin(t * 0.2)
        if step % 8 == 0 { parameters[ClothPullParameters.pull("hemParts")] = 1 }
        if step % 11 == 0 { parameters[ClothPullParameters.grab("armRightParts")] = .nan }
        if step % 13 == 0 { parameters = [:] }
        if step % 17 == 0 { parameters[ClothPullParameters.pullX("objectsParts")] = 5 }
        let a = swift.evaluate(parameters: parameters)
        let b = rust.evaluate(parameters: parameters)
        #expect(rust.usesRust)
        #expect(Set(a.keys) == Set(b.keys))
        for (id, vertices) in a {
            if vertexBits(vertices) != vertexBits(b[id] ?? []) { mismatched += 1 }
        }
    }
    #expect(mismatched == 0)
}
#endif
