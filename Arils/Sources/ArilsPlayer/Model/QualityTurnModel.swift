import Foundation

import ArilsCore
import ArilsCore

/// Pure logic behind automatic view turning: maps the gaze target to horizontal
/// `viewTurn` and vertical `viewPitch` values.
///
/// - A **dead zone** keeps the character frontal while the target is near
///   center, so small gaze wander never flickers the profile in and out.
/// - Beyond it, the turn ramps smoothly and saturates before the target
///   reaches the edge, so "looking clearly to the side" reads as a full turn.
/// - In 2D presentation the archive's declared side can reach the full
///   profile. In 3D presentation (`holdsAtThreeDLimit`) both sides stop at the
///   frontal depth rig's yaw limit. The unsupported side is always capped there
///   and never reveals or mirrors the profile image.
/// - A soft spring smooths the transitions; losing the target eases back to
///   frontal instead of snapping.
public struct QualityTurnModel {
    public var poseLimits: ValidatedPoseLimits
    /// |gazeX| toward the supported side below this stays frontal.
    public var deadZone: Float = 0.3
    /// |gazeX| at which the turn saturates to the full profile.
    public var fullTurnAt: Float = 0.75
    private var spring = SpringDamper(value: 0, frequency: 1.1, dampingRatio: 1.0)
    /// Vertical tracking starts sooner than a profile turn because it never
    /// crosses to a different reference image.
    public var pitchDeadZone: Float = 0.16
    public var fullPitchAt: Float = 0.72
    private var pitchSpring = SpringDamper(value: 0, frequency: 1.1, dampingRatio: 1.0)
    /// 3D presentation: the supported side also stops at the depth rig's yaw
    /// limit instead of continuing toward the profile image. The turn then
    /// eases in and back out with no dead travel beyond what is drawn.
    public var holdsAtThreeDLimit = false

    /// Current smoothed turn value (matches `QualityCharacterEngine.viewTurn`).
    public var value: Float { spring.value }

    public init(poseLimits: ValidatedPoseLimits = .legacyDefault) {
        self.poseLimits = poseLimits
    }

    /// Advances the model. `gazeX` is the horizontal gaze target (-1...1,
    /// positive = viewer's right) or nil when nothing is being watched.
    @discardableResult
    public mutating func step(
        gazeX: Float?,
        sideDirection: QualitySideDirection,
        deltaTime: Float
    ) -> Float {
        let direction: Float = sideDirection == .right ? 1 : -1
        let target: Float
        if let gazeX, gazeX.isFinite {
            // Positive when looking toward the side we actually have art for.
            let towardSupportedSide = gazeX * direction
            if towardSupportedSide >= 0 {
                let magnitude = Interpolation.smoothstep(deadZone, fullTurnAt, towardSupportedSide)
                let limit = holdsAtThreeDLimit
                    ? QualityHybridTurnModel.threeDTurnLimit(
                        positive: direction > 0, validatedPoseLimits: poseLimits)
                    : 1
                target = magnitude * direction * limit
            } else {
                // No profile art exists here, but the frontal depth rig can
                // safely cover the opposite small-angle range.
                let magnitude = Interpolation.smoothstep(deadZone, fullTurnAt, -towardSupportedSide)
                let positiveYaw = direction < 0
                let validatedYaw = poseLimits.yawMagnitude(positive: positiveYaw)
                let normalizedDepthLimit = 0.35
                    * validatedYaw / max(0.0001, ValidatedPoseLimits.legacyDefault.maximumYawDegrees)
                target = magnitude * -direction * normalizedDepthLimit
            }
        } else {
            target = 0
        }
        return spring.step(toward: target, deltaTime: deltaTime)
    }

    /// Advances vertical tracking. `gazeY` follows the public gaze convention
    /// (-1...1, positive = up); the result uses the same normalized range.
    @discardableResult
    public mutating func stepPitch(gazeY: Float?, deltaTime: Float) -> Float {
        let target: Float
        if let gazeY, gazeY.isFinite {
            let sign: Float = gazeY < 0 ? -1 : 1
            let available = sign < 0
                ? abs(poseLimits.minimumPitchDegrees)
                : poseLimits.maximumPitchDegrees
            target = available > 0
                ? Interpolation.smoothstep(pitchDeadZone, fullPitchAt, abs(gazeY)) * sign
                : 0
        } else {
            target = 0
        }
        return pitchSpring.step(toward: target, deltaTime: deltaTime)
    }

    public mutating func snap(turn: Float, pitch: Float) {
        spring.snap(to: turn.isFinite ? min(max(turn, -1), 1) : 0)
        pitchSpring.snap(to: pitch.isFinite ? min(max(pitch, -1), 1) : 0)
    }
}
