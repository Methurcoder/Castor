#if canImport(CoreGraphics)
import CoreGraphics
#endif
import Foundation
#if canImport(simd)
import simd
#endif

import ArilsCore

/// A press that took hold of a piece of clothing (the hem, an arm), and how a
/// drag from there pulls it: the held point follows the hand until the piece
/// is pulled as far as it goes.
public struct ClothGrip: Sendable, Equatable {
    public let partID: String
    public let parameterX: ParameterID
    public let parameterY: ParameterID
    /// Where the press started, in picture pixels.
    public let start: SIMD2<Float>
    /// Picture pixels the held point moves at a full pull, sideways and down.
    public let reach: SIMD2<Float>

    /// The pull for the hand at `point`: in units of `reach`, so the held point
    /// stays under the hand (the motion system keeps it in range).
    public func offset(at point: SIMD2<Float>) -> SIMD2<Float> {
        let d = point - start
        return SIMD2(d.x / max(reach.x, 1), d.y / max(reach.y, 1))
    }

    /// The pullable piece under `point` (picture pixels), the nearest the
    /// viewer first, or nil. `covers` says whether the part's own picture shows
    /// at the point (its texture's alpha at rest).
    public static func grab(rig: AvatarRig, at point: SIMD2<Float>,
                            covers: (AvatarPart, SIMD2<Float>) -> Bool) -> ClothGrip? {
        guard point.x.isFinite, point.y.isFinite else { return nil }
        let pairs = ClothPullParameters.pairs
        for part in rig.parts.sorted(by: { $0.zOrder > $1.zOrder })
        where part.rect.contains(CGPoint(x: CGFloat(point.x), y: CGFloat(point.y))) {
            for operation in part.deformations {
                guard case let .warpKeyform(parameterX, parameterY, keys) = operation,
                      pairs.contains(where: { $0.x == parameterX && $0.y == parameterY }),
                      covers(part, point), !part.mesh.vertices.isEmpty else { continue }
                let vertices = part.mesh.vertices
                let nearest = vertices.indices.min { simd_distance_squared(vertices[$0], point) < simd_distance_squared(vertices[$1], point) }!
                func offset(_ x: Float, _ y: Float) -> SIMD2<Float> {
                    guard let key = keys.first(where: { $0.parameterXValue == x && $0.parameterYValue == y }),
                          nearest < key.vertexOffsets.count else { return .zero }
                    return key.vertexOffsets[nearest]
                }
                // The held point moves this far at a full pull; near a fixed
                // edge (the waist, the shoulder) it barely moves, so the hand
                // still has to travel a fair way to pull the whole piece.
                let largest = keys.reduce(SIMD2<Float>.zero) { result, key in
                    key.vertexOffsets.reduce(result) { simd_max($0, simd_abs($1)) }
                }
                let reach = simd_max(SIMD2(abs(offset(1, 0).x), abs(offset(0, 1).y)), largest * 0.35)
                return ClothGrip(partID: part.id, parameterX: parameterX, parameterY: parameterY,
                                 start: point, reach: simd_max(reach, SIMD2(1, 1)))
            }
        }
        return nil
    }
}
