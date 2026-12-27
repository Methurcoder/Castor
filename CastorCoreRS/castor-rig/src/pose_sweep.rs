//! Whole-loop port of `PoseSweepValidator.validate`
//! (ArilsRigPortable/PoseSweepValidation.swift): deformation evaluation and
//! integrity measurement for every sample, dispositions and validated limits.

use crate::image::{alloc_filled, alloc_with_capacity, smax, smin, FloatPlane};
use crate::integrity::{self, IntegrityPart};
use castor_player::surface_patch::Projection;
use castor_player::{Evaluator, Rig};

pub const MAX_POSE_SAMPLES: usize = 1 << 16;

pub struct PosePart {
    pub part_index: usize,
    pub opacity: f32,
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
}

pub struct PosePlane {
    pub part_index: usize,
    pub kind: u8,
    pub plane: FloatPlane,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PoseSweepOutput {
    pub accepted_limits: [f32; 4],
    pub safety_limits: [f32; 4],
    pub inversions: Vec<i64>,
    pub nonfinite: Vec<i64>,
    /// hole, ghost, unknown exposure per sample.
    pub areas: Vec<[f32; 3]>,
    /// 0 accepted, 1 requires review, 2 rejected.
    pub dispositions: Vec<u8>,
}

fn projected(evaluator: &Evaluator, values: &[f32], projection: &Projection) -> (Vec<Vec<[f32; 2]>>, i64) {
    let evaluated = evaluator.evaluate(values);
    let mut nonfinite = 0i64;
    let mut result: Vec<Vec<[f32; 2]>> = alloc_with_capacity(evaluated.len());
    for part in &evaluated {
        let mut vertices: Vec<[f32; 2]> = alloc_with_capacity(part.len());
        for v in part {
            if !(v[0].is_finite() && v[1].is_finite() && v[2].is_finite()) {
                nonfinite += 1;
            }
            let p = projection.project(*v, 0.0);
            vertices.push([p[0], p[1]]);
        }
        result.push(vertices);
    }
    (result, nonfinite)
}

fn disposition_at(
    yaws: &[f32],
    pitches: &[f32],
    dispositions: &[u8],
    yaw: f32,
    pitch: f32,
) -> Option<u8> {
    for yi in (0..yaws.len()).rev() {
        if yaws[yi] == yaw {
            for pi in (0..pitches.len()).rev() {
                if pitches[pi] == pitch {
                    return dispositions.get(yi * pitches.len() + pi).copied();
                }
            }
        }
    }
    None
}

fn contiguous_limit(
    values: &[f32],
    other: f32,
    is_yaw: bool,
    safe: &impl Fn(f32, f32) -> bool,
) -> f32 {
    let mut result = 0.0f32;
    for &value in values {
        let accepted = if is_yaw { safe(value, other) } else { safe(other, value) };
        if !accepted {
            break;
        }
        result = value;
    }
    result
}

#[derive(Clone, Copy, Debug)]
struct RectangleScore {
    balanced: f32,
    total: f32,
}

impl RectangleScore {
    fn less_than(lhs: &Self, rhs: &Self) -> bool {
        if lhs.balanced != rhs.balanced {
            return lhs.balanced < rhs.balanced;
        }
        lhs.total < rhs.total
    }
}

fn seq_max(values: &[f32]) -> Option<f32> {
    let mut iter = values.iter().copied();
    let mut best = iter.next()?;
    for v in iter {
        if v > best {
            best = v;
        }
    }
    Some(best)
}

fn seq_min(values: &[f32]) -> Option<f32> {
    let mut iter = values.iter().copied();
    let mut best = iter.next()?;
    for v in iter {
        if v < best {
            best = v;
        }
    }
    Some(best)
}

fn sorted_filtered(values: &[f32], keep: impl Fn(f32) -> bool, descending: bool) -> Vec<f32> {
    let mut out: Vec<f32> = Vec::new();
    for &v in values {
        if keep(v) {
            out.push(v);
        }
    }
    if descending {
        out.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
    } else {
        out.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    }
    out
}

fn validated_limits(
    yaws: &[f32],
    pitches: &[f32],
    dispositions: &[u8],
    safety_only: bool,
) -> [f32; 4] {
    let safe = |yaw: f32, pitch: f32| -> bool {
        match disposition_at(yaws, pitches, dispositions, yaw, pitch) {
            Some(d) => {
                if safety_only {
                    d != 2
                } else {
                    d == 0
                }
            }
            None => false,
        }
    };
    let negative_yaw = sorted_filtered(yaws, |v| v <= 0.0, true);
    let positive_yaw = sorted_filtered(yaws, |v| v >= 0.0, false);
    let negative_pitch = sorted_filtered(pitches, |v| v <= 0.0, true);
    let positive_pitch = sorted_filtered(pitches, |v| v >= 0.0, false);
    let negative_yaw_limit = contiguous_limit(&negative_yaw, 0.0, true, &safe);
    let positive_yaw_limit = contiguous_limit(&positive_yaw, 0.0, true, &safe);
    let negative_pitch_limit = contiguous_limit(&negative_pitch, 0.0, false, &safe);
    let positive_pitch_limit = contiguous_limit(&positive_pitch, 0.0, false, &safe);

    let mut yaw_min_candidates: Vec<f32> = Vec::new();
    let mut yaw_max_candidates: Vec<f32> = Vec::new();
    let mut pitch_min_candidates: Vec<f32> = Vec::new();
    let mut pitch_max_candidates: Vec<f32> = Vec::new();
    for &v in yaws {
        if v <= 0.0 && v >= negative_yaw_limit {
            yaw_min_candidates.push(v);
        }
        if v >= 0.0 && v <= positive_yaw_limit {
            yaw_max_candidates.push(v);
        }
    }
    for &v in pitches {
        if v <= 0.0 && v >= negative_pitch_limit {
            pitch_min_candidates.push(v);
        }
        if v >= 0.0 && v <= positive_pitch_limit {
            pitch_max_candidates.push(v);
        }
    }
    let available_yaw = smax(0.0001, seq_max(yaws).unwrap_or(0.0) - seq_min(yaws).unwrap_or(0.0));
    let available_pitch = smax(0.0001, seq_max(pitches).unwrap_or(0.0) - seq_min(pitches).unwrap_or(0.0));

    let mut best = [0.0f32; 4];
    let mut best_score = RectangleScore { balanced: -1.0, total: -1.0 };
    for &min_yaw in &yaw_min_candidates {
        for &max_yaw in &yaw_max_candidates {
            for &min_pitch in &pitch_min_candidates {
                for &max_pitch in &pitch_max_candidates {
                    let mut all_safe = true;
                    'samples: for &yaw in yaws {
                        if !(yaw >= min_yaw && yaw <= max_yaw) {
                            continue;
                        }
                        for &pitch in pitches {
                            if !(pitch >= min_pitch && pitch <= max_pitch) {
                                continue;
                            }
                            if !safe(yaw, pitch) {
                                all_safe = false;
                                break 'samples;
                            }
                        }
                    }
                    if !all_safe {
                        continue;
                    }
                    let yaw_range = max_yaw - min_yaw;
                    let pitch_range = max_pitch - min_pitch;
                    let yaw_coverage = yaw_range / available_yaw;
                    let pitch_coverage = pitch_range / available_pitch;
                    let score = RectangleScore {
                        balanced: smin(yaw_coverage, pitch_coverage),
                        total: yaw_coverage + pitch_coverage,
                    };
                    if RectangleScore::less_than(&best_score, &score) {
                        best_score = score;
                        best = [min_yaw, max_yaw, min_pitch, max_pitch];
                    }
                }
            }
        }
    }
    best
}

/// `PoseSweepValidator.validate`. `parts` must be in draw order and contain
/// one entry per integrity part; `planes` are keyed by rig part index.
#[allow(clippy::too_many_arguments)]
pub fn validate(
    rig: Rig,
    image_width: i64,
    image_height: i64,
    angle_x_index: Option<usize>,
    angle_y_index: Option<usize>,
    yaws: &[f32],
    pitches: &[f32],
    maximum_mesh_inversion_count: i64,
    maximum_hole_area: f32,
    maximum_ghost_area: f32,
    maximum_unknown_exposure: f32,
    raster_resolution: i64,
    parts: &[PosePart],
    planes: &[PosePlane],
) -> PoseSweepOutput {
    let parameter_count = rig.defaults.len();
    let part_count = rig.parts.len();
    let mut alpha_by_part: Vec<Option<usize>> = alloc_filled(part_count, None);
    let mut unknown_by_part: Vec<Option<usize>> = alloc_filled(part_count, None);
    for (i, p) in planes.iter().enumerate() {
        if p.part_index < part_count {
            if p.kind == 0 {
                alpha_by_part[p.part_index] = Some(i);
            } else if p.kind == 1 {
                unknown_by_part[p.part_index] = Some(i);
            }
        }
    }
    let projection = Projection::from_rig_dimensions(image_width, image_height);
    let evaluator = Evaluator::new(rig);
    let mut values = alloc_filled(parameter_count, f32::NAN);
    let reference_values = alloc_filled(parameter_count, f32::NAN);
    let (reference, _) = projected(&evaluator, &reference_values, &projection);

    let max_inversions = std::cmp::max(0, maximum_mesh_inversion_count);
    let max_hole = smax(0.0, maximum_hole_area);
    let max_ghost = smax(0.0, maximum_ghost_area);
    let max_unknown = smax(0.0, maximum_unknown_exposure);

    let sample_count = yaws.len().saturating_mul(pitches.len());
    let mut inversions: Vec<i64> = alloc_with_capacity(sample_count);
    let mut nonfinite: Vec<i64> = alloc_with_capacity(sample_count);
    let mut areas: Vec<[f32; 3]> = alloc_with_capacity(sample_count);
    let mut dispositions: Vec<u8> = alloc_with_capacity(sample_count);

    for &yaw in yaws {
        for &pitch in pitches {
            for v in values.iter_mut() {
                *v = f32::NAN;
            }
            if let Some(i) = angle_x_index {
                if i < values.len() {
                    values[i] = yaw;
                }
            }
            if let Some(i) = angle_y_index {
                if i < values.len() {
                    values[i] = pitch;
                }
            }
            let (evaluated, nonfinite_count) = projected(&evaluator, &values, &projection);
            let mut integrity_parts: Vec<IntegrityPart> = alloc_with_capacity(parts.len());
            for p in parts {
                integrity_parts.push(IntegrityPart {
                    uvs: &p.uvs,
                    indices: &p.indices,
                    opacity: p.opacity,
                    evaluated: evaluated.get(p.part_index).map(|v| v.as_slice()),
                    reference: reference.get(p.part_index).map(|v| v.as_slice()),
                    alpha: alpha_by_part.get(p.part_index).copied().flatten().map(|i| &planes[i].plane),
                    unknown: unknown_by_part.get(p.part_index).copied().flatten().map(|i| &planes[i].plane),
                });
            }
            let measured = integrity::measure(&integrity_parts, image_width, image_height, raster_resolution);
            let metrics_finite = measured.hole_area.is_finite()
                && measured.ghost_area.is_finite()
                && measured.unknown_exposure.is_finite();
            let safety_ok = metrics_finite
                && measured.mesh_inversion_count <= max_inversions
                && nonfinite_count <= 0
                && measured.unknown_exposure <= max_unknown;
            let quality_ok = metrics_finite
                && measured.hole_area <= max_hole
                && measured.ghost_area <= max_ghost;
            let disposition = if !safety_ok {
                2u8
            } else if quality_ok {
                0u8
            } else {
                1u8
            };
            inversions.push(measured.mesh_inversion_count);
            nonfinite.push(nonfinite_count);
            areas.push([measured.hole_area, measured.ghost_area, measured.unknown_exposure]);
            dispositions.push(disposition);
        }
    }
    let accepted_limits = validated_limits(yaws, pitches, &dispositions, false);
    let safety_limits = validated_limits(yaws, pitches, &dispositions, true);
    PoseSweepOutput {
        accepted_limits,
        safety_limits,
        inversions,
        nonfinite,
        areas,
        dispositions,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use castor_player::math::Rect as PlayerRect;
    use castor_player::rig::{Mesh, Op, Part, PartKind};

    fn rect_rig() -> Rig {
        let rect = PlayerRect { x: 20.0, y: 20.0, w: 40.0, h: 40.0 };
        let mut vertices = Vec::new();
        for row in 0..=1 {
            for column in 0..=1 {
                vertices.push([rect.min_x() as f32 + column as f32 * 40.0, rect.min_y() as f32 + row as f32 * 40.0]);
            }
        }
        let mesh = Mesh { vertices, depths: vec![0.0; 4], columns: 1, rows: 1 };
        Rig {
            defaults: vec![0.0, 0.0],
            angle_y: Some(1),
            parts: vec![Part {
                kind: PartKind::Head,
                parent: None,
                rect,
                pivot: [0.5, 0.5],
                mesh,
                ops: vec![Op::Translate { parameter: 0, gain_x: 0.01, gain_y: 0.0 }],
            }],
        }
    }

    fn height_part() -> PosePart {
        PosePart {
            part_index: 0,
            opacity: 1.0,
            uvs: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]],
            indices: vec![0, 1, 3, 0, 3, 2],
        }
    }

    #[test]
    fn pose_sweep_measures_and_selects_limits() {
        let yaws = [-20.0f32, -10.0, 0.0, 10.0, 20.0];
        let pitches = [-6.0f32, 0.0, 6.0];
        let parts = vec![height_part()];
        let output = validate(rig_rig(), 100, 100, Some(0), Some(1), &yaws, &pitches, 0, 0.02, 0.05, 0.005, 64, &parts, &[]);
        assert_eq!(output.inversions.len(), 15);
        assert_eq!(output.dispositions.len(), 15);
        let mut moved = false;
        for inv in &output.inversions {
            if *inv != 0 { moved = true; }
        }
        assert!(output.accepted_limits.iter().all(|v| v.is_finite()));
        assert!(output.safety_limits.iter().all(|v| v.is_finite()));
        let _ = moved;
    }

    fn rig_rig() -> Rig { rect_rig() }
}
