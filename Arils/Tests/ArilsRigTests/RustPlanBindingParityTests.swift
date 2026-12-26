#if CASTOR_RUST_CORE
import CoreGraphics
import Foundation
import Testing
import ArilsCore
import ArilsPlayer
@testable import ArilsRigPortable

private func layouts(width: Int, height: Int) -> [FaceLayout] {
    let w = CGFloat(width), h = CGFloat(height)
    let typical = FaceLayout(
        headRect: CGRect(x: w * 0.25, y: h * 0.08, width: w * 0.5, height: h * 0.38),
        eyeLeftRect: CGRect(x: w * 0.36, y: h * 0.24, width: w * 0.09, height: h * 0.05),
        eyeRightRect: CGRect(x: w * 0.55, y: h * 0.24, width: w * 0.09, height: h * 0.05),
        mouthRect: CGRect(x: w * 0.46, y: h * 0.36, width: w * 0.08, height: h * 0.03),
        confidence: 0.8)
    var offEdge = typical
    offEdge.headRect = CGRect(x: -w * 0.2, y: -h * 0.1, width: w * 0.5, height: h * 0.4)
    offEdge.eyeLeftRect = CGRect(x: -5, y: 3, width: 1, height: 1)
    var tiny = typical
    tiny.headRect = CGRect(x: 10, y: 10, width: 5, height: 5)
    return [typical, offEdge, tiny]
}

private func parityMask() -> FloatPlane {
    var mask = FloatPlane(width: 64, height: 80)
    for y in 8..<74 { for x in 12..<52 where (x + y) % 9 != 0 { mask[x, y] = 1 } }
    return mask
}

private let planGap: Comment = "Rust PartPlanner.plan is still the 70e21fa version: missing crown climb, mouth shrink and hidden-eye fields"
private let mouthGap: Comment = "Rust castor-rig still emits the old five-pose mouth instead of the drawn-mouth keyforms"

@Test func rustAndSwiftPlanningMatches() {
    // Phase 0 parity: base 14d2755 added the hair-crown climb, the mouth-box
    // shrink and hidden-eye fields to PartPlanner.plan; castor-rig still has
    // the 70e21fa planner (phase 3 catches up). The whole loop is one known
    // issue so a complete fix makes this test fail and points here.
    withKnownIssue(planGap) {
        for (width, height) in [(300, 420), (211, 157)] {
            let mask = parityMask()
            for layout in layouts(width: width, height: height) {
                let a = PartPlanner.plan(layout: layout, subjectMask: mask, imageWidth: width, imageHeight: height, backend: .swift)
                let b = PartPlanner.plan(layout: layout, subjectMask: mask, imageWidth: width, imageHeight: height, backend: .rust)
                #expect(a == b)
                let empty = PartPlanner.plan(layout: layout, subjectMask: FloatPlane(width: 4, height: 4), imageWidth: width,
                                             imageHeight: height, backend: .rust)
                #expect(empty == PartPlanner.plan(layout: layout, subjectMask: FloatPlane(width: 4, height: 4), imageWidth: width,
                                                  imageHeight: height, backend: .swift))
            }
        }
    }
}

@Test func rustAndSwiftMouthKeyformsMatch() {
    // Phase 0 parity: castor-rig still emits the older five-pose mouth mesh;
    // base 14d2755 keeps the drawn mouth at rest and added a separate
    // mouth-cavity layer (phase 3 catches up).
    withKnownIssue(mouthGap) {
        for (width, height) in [(300, 420), (211, 157)] {
            let mask = parityMask()
            for layout in layouts(width: width, height: height) {
                let a = PartPlanner.plan(layout: layout, subjectMask: mask, imageWidth: width, imageHeight: height, backend: .swift)
                let mesh = DeformableMesh.grid(rect: a.mouthRect, columns: 4, rows: 4)
                #expect(LayerFactory.mouthWarpKeyforms(mesh: mesh, backend: .swift)
                        == LayerFactory.mouthWarpKeyforms(mesh: mesh, backend: .rust))
            }
        }
    }
}

@Test func rustAndSwiftDepthRigBindingsMatch() {
    for (width, height) in [(300, 420), (211, 157)] {
        let mask = parityMask()
        for layout in layouts(width: width, height: height) {
            let a = PartPlanner.plan(layout: layout, subjectMask: mask, imageWidth: width, imageHeight: height, backend: .swift)
            var depth = DepthMap(width: 50, height: 70)
            for i in depth.values.indices { depth.values[i] = Float(i % 23) / 23 }
            for (cap, resolution) in [(nil, 12), (Float(30), 24)] as [(Float?, Int)] {
                let c = BindingSynthesizer.makeDepthRig(plan: a, depthMap: depth, maximumHeadDepthPixels: cap,
                                                        headMeshResolution: resolution, backend: .swift)
                let d = BindingSynthesizer.makeDepthRig(plan: a, depthMap: depth, maximumHeadDepthPixels: cap,
                                                        headMeshResolution: resolution, backend: .rust)
                #expect(c == d)
            }
        }
    }
}
#endif
