#if canImport(CoreGraphics)
import CoreGraphics
#endif
import Foundation
#if canImport(simd)
import simd
#endif

import ArilsCore

/// A press that took hold of a piece of clothing (a hem, an arm), and how a
/// drag from there pulls it: the cloth stretches around the held spot, which
/// follows the hand until it is pulled as far as it goes.
public struct ClothGrip: Sendable, Equatable {
    public let partID: String
    public let grab: ParameterID
    public let pullX: ParameterID
    public let pullY: ParameterID
    /// Where along the piece the hand holds it (the grab parameter's value).
    public let grabValue: Float
    /// Where the press started, in picture pixels.
    public let start: SIMD2<Float>
    /// Picture pixels the held spot moves at a full pull, sideways and down.
    public let reach: SIMD2<Float>

    /// The pull for the hand at `point`: in units of `reach`, so the held spot
    /// stays under the hand (the motion system keeps it in range).
    public func offset(at point: SIMD2<Float>) -> SIMD2<Float> {
        let d = point - start
        return SIMD2(d.x / max(reach.x, 1), d.y / max(reach.y, 1))
    }

    /// Whether the part can be pulled: it has the keyforms of a piece.
    public static func isPullable(_ part: AvatarPart) -> Bool {
        keyforms(part) != nil
    }

    /// The pullable piece under `point` (picture pixels), the nearest the
    /// viewer first, or nil. `covers` says whether the part's own picture shows
    /// at the point (its texture's alpha at rest).
    public static func grab(rig: AvatarRig, at point: SIMD2<Float>,
                            covers: (AvatarPart, SIMD2<Float>) -> Bool) -> ClothGrip? {
        guard point.x.isFinite, point.y.isFinite else { return nil }
        for part in rig.parts.sorted(by: { $0.zOrder > $1.zOrder })
        where part.rect.contains(CGPoint(x: CGFloat(point.x), y: CGFloat(point.y))) {
            guard let (grab, sideways, down) = keyforms(part), covers(part, point),
                  !part.mesh.vertices.isEmpty else { continue }
            let vertices = part.mesh.vertices
            let nearest = vertices.indices.min { simd_distance_squared(vertices[$0], point) < simd_distance_squared(vertices[$1], point) }!
            // Where along the piece: the held spot whose pull moves this vertex
            // most, refined between its neighbours.
            let spots = down.keys.filter { $0.parameterYValue == 1 && nearest < $0.vertexOffsets.count }
                .sorted { $0.parameterXValue < $1.parameterXValue }
            guard !spots.isEmpty else { continue }
            let strength = spots.map { abs($0.vertexOffsets[nearest].y) }
            let best = strength.indices.max { strength[$0] < strength[$1] }!
            var value = spots[best].parameterXValue
            if best > 0, best < spots.count - 1 {
                let l = strength[best - 1], c = strength[best], r = strength[best + 1]
                let curve = l - 2 * c + r
                if curve < 0 {
                    let shift = Interpolation.clamp(0.5 * (l - r) / curve, -0.5...0.5)
                    let step = shift < 0 ? value - spots[best - 1].parameterXValue : spots[best + 1].parameterXValue - value
                    value += shift * step
                }
            }
            func offset(_ keys: [WarpKeyformKey], _ pull: Float) -> SIMD2<Float> {
                let row = keys.filter { $0.parameterYValue == pull && nearest < $0.vertexOffsets.count }
                    .sorted { $0.parameterXValue < $1.parameterXValue }
                guard let upper = row.firstIndex(where: { $0.parameterXValue >= value }) else {
                    return row.last?.vertexOffsets[nearest] ?? .zero
                }
                guard upper > 0 else { return row[upper].vertexOffsets[nearest] }
                let a = row[upper - 1], b = row[upper]
                let t = (value - a.parameterXValue) / max(b.parameterXValue - a.parameterXValue, 1e-6)
                return a.vertexOffsets[nearest] + (b.vertexOffsets[nearest] - a.vertexOffsets[nearest]) * t
            }
            // Near a fixed edge (the waist, the shoulder) the spot barely
            // moves, so the hand still has to travel a fair way there.
            let largest = (sideways.keys + down.keys).reduce(SIMD2<Float>.zero) { result, key in
                key.vertexOffsets.reduce(result) { simd_max($0, simd_abs($1)) }
            }
            // Only where the cloth moves can be held (not the waist, nor over legs).
            let here = SIMD2(max(abs(offset(sideways.keys, 1).x), abs(offset(sideways.keys, -1).x)),
                             abs(offset(down.keys, 1).y))
            guard here.y > largest.y * 0.15 else { continue }
            let reach = simd_max(here, largest * 0.35)
            return ClothGrip(partID: part.id, grab: grab, pullX: sideways.parameter, pullY: down.parameter,
                             grabValue: value, start: point, reach: simd_max(reach, SIMD2(1, 1)))
        }
        return nil
    }

    private static func keyforms(_ part: AvatarPart)
        -> (grab: ParameterID, sideways: (parameter: ParameterID, keys: [WarpKeyformKey]),
            down: (parameter: ParameterID, keys: [WarpKeyformKey]))? {
        var sideways: (ParameterID, ParameterID, [WarpKeyformKey])?
        var down: (ParameterID, [WarpKeyformKey])?
        for operation in part.deformations {
            guard case let .warpKeyform(x, y, keys) = operation,
                  let piece = ClothPullParameters.piece(ofGrab: x) else { continue }
            if y == ClothPullParameters.pullX(piece) { sideways = (x, y, keys) }
            if y == ClothPullParameters.pullY(piece) { down = (y, keys) }
        }
        guard let sideways, let down else { return nil }
        return (sideways.0, (sideways.1, sideways.2), down)
    }
}
