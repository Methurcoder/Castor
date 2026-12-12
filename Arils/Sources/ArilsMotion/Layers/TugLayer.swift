import Foundation
#if canImport(simd)
import simd
#endif

import ArilsCore

/// Pulling a piece of clothing with the pointer: while held the piece follows
/// the hand, a little behind and within its reach; let go, it springs back
/// with a small bounce. Only sideways and down — nothing lifts. The body gives
/// a little toward the pull.
public final class TugLayer: MotionLayer {
    private struct Pull {
        let x: ParameterID
        let y: ParameterID
        var spring = SpringDamper2(value: .zero, frequency: TugLayer.held.frequency,
                                   dampingRatio: TugLayer.held.damping)
    }

    /// Following the hand: quick and nearly without overshoot.
    static let held: (frequency: Float, damping: Float) = (6, 0.9)
    /// Snapping back: a little slower, with a couple of small bounces.
    static let release: (frequency: Float, damping: Float) = (3.2, 0.28)
    /// Body lean (bodyAngleZ units) at a full sideways pull.
    static let lean: Float = 2

    private var pulls: [Pull] = []
    private var leanSpring = SpringDamper(value: 0, frequency: 1.4, dampingRatio: 0.8)

    public init() {}

    /// Keeps the offset in reach: -1...1 sideways, 0...1 down.
    static func clamped(_ offset: SIMD2<Float>) -> SIMD2<Float> {
        let x = offset.x.isFinite ? offset.x : 0, y = offset.y.isFinite ? offset.y : 0
        return SIMD2(Interpolation.clamp(x, -1...1), Interpolation.clamp(y, 0...1))
    }

    public func update(context: MotionContext, values: inout ParameterValues) {
        let dt = context.deltaTime
        let tug = context.inputs.tug
        if let tug, !pulls.contains(where: { $0.x == tug.parameterX }) {
            pulls.append(Pull(x: tug.parameterX, y: tug.parameterY))
        }
        var heldX: Float = 0
        pulls = pulls.compactMap { pull in
            var pull = pull
            let target: SIMD2<Float>
            if let tug, tug.parameterX == pull.x {
                target = Self.clamped(tug.offset)
                heldX = target.x
                pull.spring.frequency = Self.held.frequency
                pull.spring.dampingRatio = Self.held.damping
            } else {
                target = .zero
                pull.spring.frequency = Self.release.frequency
                pull.spring.dampingRatio = Self.release.damping
            }
            let value = pull.spring.step(toward: target, deltaTime: dt)
            values.add(pull.x, value.x)
            values.add(pull.y, value.y)
            let settled = target == .zero && simd_length(value) < 0.002 && simd_length(pull.spring.velocity) < 0.01
            return settled ? nil : pull
        }
        values.add(.bodyAngleZ, leanSpring.step(toward: heldX * Self.lean, deltaTime: dt))
    }
}
