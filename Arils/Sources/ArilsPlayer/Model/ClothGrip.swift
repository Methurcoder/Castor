#if canImport(CoreGraphics)
import CoreGraphics
#endif
import Foundation
#if canImport(simd)
import simd
#endif

import ArilsCore

/// Legacy parameter-driven clips only. Live pointer input uses SurfaceGrip.
/// A press that took hold of a piece of clothing (a hem, an arm), and how a
/// drag from there pulls it: the cloth comes toward the viewer the further
/// the hand moves, gathering toward the held spot, which leans after the
/// hand until it is pulled as far as it goes.
public struct ClothGrip: Sendable, Equatable {
    public let partID: String
    public let grab: ParameterID
    public let grabY: ParameterID
    public let pull: ParameterID
    public let pullX: ParameterID
    public let pullY: ParameterID
    /// Where the hand holds the piece (the grab parameters' values).
    public let grabValue: SIMD2<Float>
    /// Where the press started, in picture pixels.
    public let start: SIMD2<Float>
    /// Picture pixels the held spot moves at a full lean, sideways and down.
    public let reach: SIMD2<Float>
    /// True when this grip was produced by the Rust core (`surfaceGrip`).
    public let usesRust: Bool

    public static func == (lhs: ClothGrip, rhs: ClothGrip) -> Bool {
        lhs.partID == rhs.partID
            && lhs.grab == rhs.grab && lhs.grabY == rhs.grabY
            && lhs.pull == rhs.pull && lhs.pullX == rhs.pullX && lhs.pullY == rhs.pullY
            && lhs.grabValue == rhs.grabValue && lhs.start == rhs.start && lhs.reach == rhs.reach
    }

    /// The pull for the hand at `point`: in units of `reach`, so the held spot
    /// stays under the hand (the motion system keeps it in range).
    public func offset(at point: SIMD2<Float>) -> SIMD2<Float> {
        let d = point - start
        return SIMD2(d.x / max(reach.x, 1), d.y / max(reach.y, 1))
    }

    /// Whether the part can be pulled: it has a pinch.
    public static func isPullable(_ part: AvatarPart) -> Bool {
        pinch(part) != nil
    }

    /// The pullable piece under `point` (picture pixels), the nearest the
    /// viewer first, or nil. `covers` says whether the part's own picture shows
    /// at the point (its texture's alpha at rest). Only cloth that moves can
    /// be held: not the waist, nor over the legs, nor a cuff.
    public static func grab(rig: AvatarRig, at point: SIMD2<Float>,
                            backend: CoreBackend = .automatic,
                            covers: (AvatarPart, SIMD2<Float>) -> Bool) -> ClothGrip? {
        #if CASTOR_RUST_CORE
        if backend.runsRust(.surfaceGrip) {
            #if DEBUG
            let forcedFailure = RustSurfaceTestHooks.consumeClothGrab()
            #else
            let forcedFailure = false
            #endif
            if !forcedFailure {
                let outcome = withoutActuallyEscaping(covers) { escapingCovers in
                    RustClothGripBridge.grab(rig: rig, point: point, covers: escapingCovers)
                }
                switch outcome {
                case let .success(grip):
                    RustCoreActivity.recordRust(.surfaceGrip)
                    return grip
                case .failed:
                    break
                }
            }
            RustCoreActivity.recordFallback(.surfaceGrip)
        }
        #endif
        guard point.x.isFinite, point.y.isFinite else { return nil }
        for part in rig.parts.sorted(by: { $0.zOrder > $1.zOrder })
        where part.rect.contains(CGPoint(x: CGFloat(point.x), y: CGFloat(point.y))) {
            guard let pinch = pinch(part), covers(part, point), part.rect.width > 0, part.rect.height > 0,
                  !part.mesh.vertices.isEmpty, pinch.freedom.count >= part.mesh.vertexCount else { continue }
            // How free the cloth is here: the nearest vertices', by distance.
            var nearest: [(distance: Float, index: Int)] = []
            for (index, vertex) in part.mesh.vertices.enumerated() {
                nearest.append((simd_distance(vertex, point), index))
            }
            nearest.sort { $0.distance < $1.distance }
            var weight: Float = 0, free: Float = 0
            for (distance, index) in nearest.prefix(4) {
                let w = 1 / max(distance, 0.5)
                weight += w
                free += w * pinch.freedom[index]
            }
            free /= max(weight, 1e-6)
            guard free > 0.15 else { continue }
            // Near a fixed edge the spot barely moves, so the hand still has
            // to travel a fair way there.
            let scaled = pinch.reach * max(free, 0.35)
            let reach = SIMD2(max(1, scaled.x), max(1, scaled.y))
            let held = SIMD2((point.x - Float(part.rect.minX)) / Float(part.rect.width),
                             (point.y - Float(part.rect.minY)) / Float(part.rect.height))
            return ClothGrip(partID: part.id, grab: pinch.heldX, grabY: pinch.heldY, pull: pinch.pull,
                             pullX: pinch.leanX, pullY: pinch.leanY, grabValue: held, start: point, reach: reach,
                             usesRust: false)
        }
        return nil
    }

    private static func pinch(_ part: AvatarPart) -> ClothPinch? {
        for operation in part.deformations {
            if case let .clothPinch(pinch) = operation { return pinch }
        }
        return nil
    }
}
