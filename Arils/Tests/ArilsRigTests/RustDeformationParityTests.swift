#if CASTOR_RUST_CORE
import CoreGraphics
import Foundation
import Testing
import ArilsCore
import ArilsPlayer

/// A rig that uses every deformation op: a body with breathing scale and
/// rotation, a v2 depth head with yaw/pitch rotate3D, the legacy bounded
/// head-pitch translation, perspective shift, a swaying fringe, a warp
/// keyform grid, and eye/mouth cards bound to the head surface.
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
    return AvatarRig(imageWidth: 300, imageHeight: 420, parts: parts, parameters: StandardParameters.all)
}

@Test func rustAndSwiftDeformationMatch() {
    let rig = everyOpRig()
    let swift = DeformationEvaluator3D(rig: rig, backend: .swift)
    let rust = DeformationEvaluator3D(rig: rig, backend: .rust)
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
        if step % 10 == 0 { parameters[.angleX] = .nan }
        if step % 15 == 0 { parameters.removeValue(forKey: .angleY) }
        if step % 30 == 0 { parameters = [:] }
        let a = swift.evaluate(parameters: parameters)
        let b = rust.evaluate(parameters: parameters)
        #expect(Set(a.keys) == Set(b.keys))
        for (id, vertices) in a {
            let bits = { (v: [SIMD3<Float>]) in v.flatMap { [$0.x.bitPattern, $0.y.bitPattern, $0.z.bitPattern] } }
            if bits(vertices) != bits(b[id] ?? []) { mismatched += 1 }
        }
    }
    #expect(mismatched == 0)
}
#endif
