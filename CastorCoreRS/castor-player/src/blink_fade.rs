//! `BlinkFade` (ArilsPlayer/Evaluate/BlinkFade.swift): opacity of an
//! automatic eye layer while it closes. Kept inside the Rust surface code
//! (used by `SurfaceGrip.hit`); there is intentionally no standalone C export.

use crate::math::smoothstep;
use crate::rig::PartKind;
use crate::surface_rig::{SurfacePart, SurfaceRig};

pub const FADE_START: f32 = 0.4;
pub const FADE_END: f32 = 0.05;
pub const CLOSED_OPACITY: f32 = 0.4;

/// The openness parameter that closes this part, if it is an automatic eye.
pub fn parameter_for(rig: &SurfaceRig, part: &SurfacePart) -> Option<usize> {
    if part.kind != PartKind::EyeLeft && part.kind != PartKind::EyeRight {
        return None;
    }
    for op in &part.ops {
        if let crate::rig::Op::Scale { parameter, gain_y, .. } = op {
            let is_eye_parameter = rig
                .parameters
                .get(*parameter)
                .map(|p| p.id == "eyeLeftOpen" || p.id == "eyeRightOpen")
                .unwrap_or(false);
            if is_eye_parameter && *gain_y > 0.0 {
                return Some(*parameter);
            }
        }
    }
    None
}

/// Opacity multiplier for an eye at `openness` (1 = rest, 0 = closed).
pub fn multiplier(openness: f32) -> f32 {
    if !openness.is_finite() {
        return 1.0;
    }
    let t = smoothstep(FADE_END, FADE_START, openness);
    CLOSED_OPACITY + (1.0 - CLOSED_OPACITY) * t
}

/// Opacity to draw `part` with under `parameters` (None = absent).
pub fn opacity(base: f32, parameter: Option<usize>, parameters: &[Option<f32>]) -> f32 {
    let Some(parameter) = parameter else { return base };
    let openness = parameters.get(parameter).copied().flatten().unwrap_or(1.0);
    base * multiplier(openness)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Expected bit patterns generated from Swift's
    /// `BlinkFade.multiplier(openness:)` for `Float(i) / 200`, i = 0...200.
    const SWIFT_GRID: [u32; 201] = [
        0x3ecccccd, 0x3ecccccd, 0x3ecccccd, 0x3ecccccd, 0x3ecccccd, 0x3ecccccd, 0x3ecccccd, 0x3ecccccd,
        0x3ecccccd, 0x3ecccccd, 0x3ecccccd, 0x3eccfc7e, 0x3ecd89ba, 0x3ece71c2, 0x3ecfb1d6, 0x3ed14734,
        0x3ed32f1d, 0x3ed566d0, 0x3ed7eb8c, 0x3edaba92, 0x3eddd121, 0x3ee12c79, 0x3ee4c9da, 0x3ee8a681,
        0x3eecbfb1, 0x3ef112a9, 0x3ef59ca8, 0x3efa5aed, 0x3eff4ab8, 0x3f0234a5, 0x3f04d9f0, 0x3f0793de,
        0x3f0a610e, 0x3f0d4022, 0x3f102fb6, 0x3f132e6c, 0x3f163ae6, 0x3f1953c0, 0x3f1c779b, 0x3f1fa518,
        0x3f22dad6, 0x3f261774, 0x3f295993, 0x3f2c9fd4, 0x3f2fe8d3, 0x3f333334, 0x3f367d94, 0x3f39c694,
        0x3f3d0cd4, 0x3f404ef4, 0x3f438b92, 0x3f46c150, 0x3f49eecc, 0x3f4d12a8, 0x3f502b82, 0x3f5337fc,
        0x3f5636b2, 0x3f592646, 0x3f5c0559, 0x3f5ed289, 0x3f618c77, 0x3f6431c3, 0x3f66c10c, 0x3f6938f0,
        0x3f6b9812, 0x3f6ddd12, 0x3f70068e, 0x3f721326, 0x3f74017a, 0x3f75d02a, 0x3f777dd6, 0x3f79091e,
        0x3f7a70a0, 0x3f7bb300, 0x3f7cced8, 0x3f7dc2cc, 0x3f7e8d7c, 0x3f7f2d86, 0x3f7fa18a, 0x3f7fe828,
        0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000,
        0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000,
        0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000,
        0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000,
        0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000,
        0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000,
        0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000,
        0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000,
        0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000,
        0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000,
        0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000,
        0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000,
        0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000,
        0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000,
        0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000,
        0x3f800000,
    ];

    #[test]
    fn blink_fade_matches_swift_bits_across_a_fine_grid_and_nan() {
        for (i, expected) in SWIFT_GRID.iter().enumerate() {
            let openness = i as f32 / 200.0;
            assert_eq!(
                multiplier(openness).to_bits(),
                *expected,
                "openness {openness:e} (index {i})"
            );
        }
        for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(multiplier(value).to_bits(), 0x3f80_0000, "{value}");
        }
        let bounds: [f32; 11] = [
            0.049_999_996, 0.05, 0.050_000_004, 0.399_999_97, 0.4, 0.400_000_03,
            -1.0, -0.0, 0.0, 1.0, 2.0,
        ];
        let expected = [
            0x3ecc_cccd, 0x3ecc_cccd, 0x3ecc_cccd, 0x3f80_0000, 0x3f80_0000, 0x3f80_0000,
            0x3ecc_cccd, 0x3ecc_cccd, 0x3ecc_cccd, 0x3f80_0000, 0x3f80_0000,
        ];
        for (value, bits) in bounds.iter().zip(expected) {
            assert_eq!(multiplier(*value).to_bits(), bits, "{value:e}");
        }
    }

    #[test]
    fn opacity_uses_absent_openness_as_one_and_skips_unknown_parameter() {
        assert_eq!(opacity(0.8, None, &[Some(0.0)]), 0.8);
        assert_eq!(opacity(0.8, Some(0), &[Some(0.0)]).to_bits(), (0.8f32 * multiplier(0.0)).to_bits());
        assert_eq!(opacity(0.8, Some(0), &[None]).to_bits(), (0.8f32 * multiplier(1.0)).to_bits());
        assert_eq!(opacity(0.8, Some(0), &[]).to_bits(), (0.8f32 * multiplier(1.0)).to_bits());
    }
}
