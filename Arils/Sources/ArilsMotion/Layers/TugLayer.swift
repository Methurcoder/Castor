import Foundation
#if canImport(simd)
import simd
#endif

import ArilsCore

/// Pulling a piece of clothing with the pointer, as a hand pinching it would:
/// while held, the cloth comes toward the viewer the further the hand moves,
/// and the held spot leans after the hand, a little behind and within its
/// reach; let go, it springs back with a small bounce. The spot leans only
/// sideways and down — nothing lifts. The body gives a little toward the pull.
public final class TugLayer: MotionLayer {
    private struct Pull {
        let grab: ParameterID
        let grabY: ParameterID
        let pull: ParameterID
        let x: ParameterID
        let y: ParameterID
        var grabValue: SIMD2<Float>
        var spring = SpringDamper2(value: .zero, frequency: TugLayer.held.frequency,
                                   dampingRatio: TugLayer.held.damping)
        var forward = SpringDamper(value: 0, frequency: TugLayer.held.frequency,
                                   dampingRatio: TugLayer.held.damping)
    }

    /// Following the hand: quick and nearly without overshoot.
    static let held: (frequency: Float, damping: Float) = (6, 0.9)
    /// Snapping back: a little slower, with a couple of small bounces.
    static let release: (frequency: Float, damping: Float) = (3.2, 0.28)
    /// Body lean (bodyAngleZ units) at a full sideways pull.
    static let lean: Float = 1.2
    /// The hand's travel, in units of reach, that brings the cloth all the
    /// way toward the viewer.
    static let fullPull: Float = 1.2

    private var pulls: [Pull] = []
    private var leanSpring = SpringDamper(value: 0, frequency: 1.4, dampingRatio: 0.8)

    public init() {}

    /// Keeps the lean in reach: -1...1 sideways, 0...1 down.
    static func clamped(_ offset: SIMD2<Float>) -> SIMD2<Float> {
        let x = offset.x.isFinite ? offset.x : 0, y = offset.y.isFinite ? offset.y : 0
        return SIMD2(Interpolation.clamp(x, -1...1), Interpolation.clamp(y, 0...1))
    }

    /// How far the cloth comes toward the viewer for the hand's travel, 0...1.
    static func forward(_ offset: SIMD2<Float>) -> Float {
        let length = simd_length(offset)
        return length.isFinite ? min(1, length / fullPull) : 0
    }

    public func update(context: MotionContext, values: inout ParameterValues) {
        let dt = context.deltaTime
        let tug = context.inputs.tug
        if let tug {
            let value = SIMD2(tug.grabValue.x.isFinite ? Interpolation.clamp(tug.grabValue.x, 0...1) : 0,
                              tug.grabValue.y.isFinite ? Interpolation.clamp(tug.grabValue.y, 0...1) : 0)
            if let index = pulls.firstIndex(where: { $0.grab == tug.grab }) {
                pulls[index].grabValue = value
            } else {
                pulls.append(Pull(grab: tug.grab, grabY: tug.grabY, pull: tug.pull, x: tug.pullX, y: tug.pullY,
                                  grabValue: value))
            }
        }
        var heldX: Float = 0
        pulls = pulls.compactMap { pull in
            var pull = pull
            let target: SIMD2<Float>, forward: Float
            let (frequency, damping): (Float, Float)
            if let tug, tug.grab == pull.grab {
                target = Self.clamped(tug.offset)
                forward = Self.forward(tug.offset)
                heldX = target.x
                (frequency, damping) = Self.held
            } else {
                target = .zero
                forward = 0
                (frequency, damping) = Self.release
            }
            pull.spring.frequency = frequency
            pull.spring.dampingRatio = damping
            pull.forward.frequency = frequency
            pull.forward.dampingRatio = damping
            let value = pull.spring.step(toward: target, deltaTime: dt)
            let out = pull.forward.step(toward: forward, deltaTime: dt)
            values.override(pull.grab, pull.grabValue.x)
            values.override(pull.grabY, pull.grabValue.y)
            values.add(pull.pull, max(0, out))
            values.add(pull.x, value.x)
            values.add(pull.y, value.y)
            let settled = target == .zero && forward == 0
                && simd_length(value) < 0.002 && simd_length(pull.spring.velocity) < 0.01
                && abs(out) < 0.002 && abs(pull.forward.velocity) < 0.01
            return settled ? nil : pull
        }
        values.add(.bodyAngleZ, leanSpring.step(toward: heldX * Self.lean, deltaTime: dt))
    }
}
