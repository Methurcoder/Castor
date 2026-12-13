import Foundation

/// 3D presentation of a Quality archive. The frontal depth rig owns the whole
/// turn: past its validated yaw limit the head simply stays at that limit.
/// The side reference is never crossfaded in here, because the two drawings
/// differ in more than the head (legs, stance) and the swap read as unnatural.
/// The classic 2D presentation keeps its front/profile crossfade.
public enum QualityHybridTurnModel {
    /// The normalized `viewTurn` at which the depth rig reaches its yaw limit
    /// toward `positive` (viewer's right when true).
    public static func threeDTurnLimit(
        positive: Bool,
        threeDLimit: Float = 0.35,
        validatedPoseLimits: ValidatedPoseLimits = .legacyDefault
    ) -> Float {
        let yaw = validatedPoseLimits.yawMagnitude(positive: positive)
        return threeDLimit * yaw / max(0.0001, ValidatedPoseLimits.legacyDefault.maximumYawDegrees)
    }

    /// Profile-image blend in 3D presentation: always 0, at any turn.
    public static func profileBlend(
        viewTurn: Float,
        sideDirection: QualitySideDirection,
        validatedPoseLimits: ValidatedPoseLimits = .legacyDefault
    ) -> Float {
        0
    }
}
