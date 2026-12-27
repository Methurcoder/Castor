#if CASTOR_RUST_CORE && DEBUG
import CoreGraphics
import Foundation
import Testing
import ArilsCore
@testable import ArilsPlayer
@testable import ArilsRigPortable

private func fallbackRig() -> AvatarRig {
    let bodyRect = CGRect(x: 10, y: 80, width: 100, height: 100)
    let headRect = CGRect(x: 20, y: 10, width: 80, height: 80)
    let body = AvatarPart(id: "body", kind: .body, rect: bodyRect, zOrder: 0,
                          mesh: .grid(rect: bodyRect, columns: 3, rows: 3),
                          deformations: [.translate(parameter: .angleX, gainX: 0.01, gainY: 0),
                                         .translate(parameter: .angleY, gainX: 0, gainY: 0.01)])
    let head = AvatarPart(id: "head", kind: .head, rect: headRect, zOrder: 1,
                          mesh: .grid(rect: headRect, columns: 3, rows: 3),
                          deformations: [.rotate3D(parameter: .angleX, axis: .y, pivot: SIMD3(0.5, 0.9, 0), degreesPerUnit: 1)])
    return AvatarRig(imageWidth: 120, imageHeight: 180, parts: [body, head], parameters: StandardParameters.all)
}

@Test func rustDeformationFailureFallsBackToSwift() {
    let rig = fallbackRig()
    let swift = DeformationEvaluator3D(rig: rig, backend: .swift)
    let rust = DeformationEvaluator3D(rig: rig, backend: .rust)
    #expect(!swift.usesRust)
    #expect(rust.usesRust)
    rust.debugFailNextRustEvaluate()
    for step in 0..<40 {
        let parameters: [ParameterID: Float] = [
            .angleX: sin(Float(step) * 0.2) * 25, .angleY: cos(Float(step) * 0.15) * 12, .angleZ: 4,
        ]
        let a = swift.evaluate(parameters: parameters)
        let b = rust.evaluate(parameters: parameters)
        if step == 0 { #expect(!rust.usesRust) }
        #expect(Set(a.keys) == Set(b.keys))
        for (id, vertices) in a {
            let left = vertices.flatMap { [$0.x.bitPattern, $0.y.bitPattern, $0.z.bitPattern] }
            let right = (b[id] ?? []).flatMap { [$0.x.bitPattern, $0.y.bitPattern, $0.z.bitPattern] }
            #expect(left == right, "step \(step) part \(id)")
        }
    }
}
#endif
