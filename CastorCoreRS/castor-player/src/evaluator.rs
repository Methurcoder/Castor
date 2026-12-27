//! Ports of `DeformationEvaluator`, `DeformationEvaluator3D` and
//! `HeadPitchBoundaryProfile` (Arils/Sources/ArilsPlayer/Evaluate).
//!
//! Parameter values arrive as one float per parameter-table entry; NaN means
//! "absent", which the Swift code treats the same as a non-finite value.

use crate::math::*;
use crate::rig::{Axis3, ClothPinch, Op, Part, PartKind, Rig, SwayAxis, SwayProfile, WarpKey};

const YAW_PIVOT_ROW_TAPER_FRACTION: f32 = 0.5;
const PITCH_PIVOT_ROW_TAPER_FRACTION: f32 = 0.22;
/// `HeadPoseRendering.rotationParallaxStrength`.
const ROTATION_PARALLAX_STRENGTH: f32 = 0.5;

#[derive(Clone, Debug)]
struct HeadPitchBoundaryProfile {
    min_x: f32,
    max_x: f32,
    min_y: f32,
    height: f32,
    core_min_x: f32,
    core_max_x: f32,
}

impl HeadPitchBoundaryProfile {
    fn new(head_index: usize, rig: &Rig) -> Self {
        let head = &rig.parts[head_index];
        let min_x = head.rect.min_x() as f32;
        let max_x = head.rect.max_x() as f32;
        let min_y = head.rect.min_y() as f32;
        let height = smax_f64(1.0, head.rect.height()) as f32;
        let width = smax_f64(1.0, head.rect.width()) as f32;
        let eyes: Vec<&Part> = rig
            .parts
            .iter()
            .filter(|p| p.parent == Some(head_index) && matches!(p.kind, PartKind::EyeLeft | PartKind::EyeRight))
            .collect();
        let (core_min_x, core_max_x) = if eyes.len() >= 2 {
            // Sequence.min() / max(): the first extreme in order.
            let mut eye_min_x = eyes[0].rect.min_x() as f32;
            let mut eye_max_x = eyes[0].rect.max_x() as f32;
            for eye in &eyes[1..] {
                let lo = eye.rect.min_x() as f32;
                if lo < eye_min_x {
                    eye_min_x = lo;
                }
                let hi = eye.rect.max_x() as f32;
                if eye_max_x < hi {
                    eye_max_x = hi;
                }
            }
            (
                min_x + clamp((eye_min_x - min_x) / width, 0.18, 0.30) * width,
                min_x + clamp((eye_max_x - min_x) / width, 0.70, 0.82) * width,
            )
        } else {
            (min_x + width * 0.22, min_x + width * 0.78)
        };
        Self { min_x, max_x, min_y, height, core_min_x, core_max_x }
    }

    fn outer_boundary_weight(&self, point: V2) -> f32 {
        let horizontal = if point[0] <= self.min_x || point[0] >= self.max_x {
            0.0
        } else if point[0] < self.core_min_x {
            smoothstep(self.min_x, self.core_min_x, point[0])
        } else if point[0] > self.core_max_x {
            smoothstep(0.0, self.max_x - self.core_max_x, self.max_x - point[0])
        } else {
            1.0
        };
        let crown_band = self.height * 0.10;
        let crown = smoothstep(0.0, crown_band, point[1] - self.min_y);
        horizontal * crown
    }

    fn legacy_weight(&self, point: V2, pivot_y: f32) -> f32 {
        let neck_band = self.height * 0.22;
        let neck = smoothstep(0.0, neck_band, pivot_y - point[1]);
        self.outer_boundary_weight(point) * neck
    }
}

pub struct Evaluator {
    rig: Rig,
    order: Vec<usize>,
    profiles: Vec<Option<HeadPitchBoundaryProfile>>,
    pitch_depth: Vec<Option<f32>>,
    pitch_taper: Vec<Option<f32>>,
}

impl Evaluator {
    pub fn new(rig: Rig) -> Self {
        let n = rig.parts.len();
        let profiles: Vec<Option<HeadPitchBoundaryProfile>> = (0..n)
            .map(|i| (rig.parts[i].kind == PartKind::Head).then(|| HeadPitchBoundaryProfile::new(i, &rig)))
            .collect();

        // Topological order; cycles and missing parents keep declaration order.
        let mut order = Vec::with_capacity(n);
        let mut placed = vec![false; n];
        let mut placed_count = 0;
        let mut progressed = true;
        while progressed && placed_count < n {
            progressed = false;
            for index in 0..n {
                if placed[index] {
                    continue;
                }
                let parent = rig.parts[index].parent;
                if parent.is_none() || placed[parent.unwrap()] || parent == Some(index) {
                    order.push(index);
                    placed[index] = true;
                    placed_count += 1;
                    progressed = true;
                }
            }
        }
        for index in 0..n {
            if !placed[index] {
                order.push(index);
            }
        }

        let mut pitch_depth = vec![None; n];
        let mut pitch_taper = vec![None; n];
        for (i, head) in rig.parts.iter().enumerate() {
            if head.kind != PartKind::Head {
                continue;
            }
            let head_width = head.rect.width() as f32;
            let mut valid: Vec<f32> = head.mesh.depths.iter().copied().filter(|d| d.is_finite() && *d > 0.0).collect();
            valid.sort_by(|a, b| a.partial_cmp(b).unwrap());
            if head_width.is_finite() && head_width > 0.0 && !valid.is_empty() {
                let median = valid[valid.len() / 2];
                pitch_depth[i] = Some(smin(head_width * 0.35, smax(head_width * 0.18, median)));
            }
            let head_height = head.rect.height() as f32;
            let pitch_pivot = head.ops.iter().find_map(|op| match op {
                Op::Rotate3D { axis: Axis3::X, pivot, .. } => Some(*pivot),
                _ => None,
            });
            let mouth = rig.parts.iter().find(|p| p.kind == PartKind::Mouth && p.parent == Some(i));
            if head_height.is_finite() && head_height > 0.0 {
                if let (Some(pitch_pivot), Some(mouth)) = (pitch_pivot, mouth) {
                    let pivot_rest_y = head.rect.min_y() as f32 + pitch_pivot[1] * head_height;
                    let taper_start_y = mouth.rect.max_y() as f32 + head_height * 0.04;
                    let fraction = (pivot_rest_y - taper_start_y) / head_height;
                    if fraction.is_finite() {
                        pitch_taper[i] = Some(smin(0.24, smax(0.08, fraction)));
                    }
                }
            }
        }
        Self { rig, order, profiles, pitch_depth, pitch_taper }
    }

    pub fn rig(&self) -> &Rig {
        &self.rig
    }

    fn default_of(&self, parameter: usize) -> f32 {
        self.rig.defaults[parameter]
    }

    fn deviation(&self, parameter: usize, values: &[f32]) -> f32 {
        let fallback = self.default_of(parameter);
        let value = values[parameter];
        if !fallback.is_finite() || !value.is_finite() {
            return 0.0;
        }
        let result = value - fallback;
        if result.is_finite() {
            result
        } else {
            0.0
        }
    }

    fn parameter_value(&self, parameter: usize, values: &[f32]) -> f32 {
        let fallback = self.default_of(parameter);
        if !fallback.is_finite() {
            return 0.0;
        }
        let value = values[parameter];
        if value.is_finite() {
            value
        } else {
            fallback
        }
    }

    fn is_bounded_head_pitch_translation(&self, index: usize, parameter: usize, gain_x: f32, gain_y: f32) -> bool {
        self.rig.parts[index].kind == PartKind::Head
            && Some(parameter) == self.rig.angle_y
            && gain_x.abs() < 0.000_001
            && gain_y != 0.0
            && self.profiles[index].is_some()
    }

    fn affine_matrix(&self, index: usize, values: &[f32]) -> Mat3 {
        let part = &self.rig.parts[index];
        let mut matrix = Mat3::IDENTITY;
        let width = part.rect.width() as f32;
        let height = part.rect.height() as f32;
        for op in &part.ops {
            match *op {
                Op::Translate { parameter, gain_x, gain_y } => {
                    if self.is_bounded_head_pitch_translation(index, parameter, gain_x, gain_y) {
                        continue;
                    }
                    let dev = self.deviation(parameter, values);
                    if dev == 0.0 {
                        continue;
                    }
                    matrix = translation([gain_x * width * dev, gain_y * height * dev]).mul(&matrix);
                }
                Op::Rotate { parameter, pivot, degrees_per_unit } => {
                    let dev = self.deviation(parameter, values);
                    if dev == 0.0 {
                        continue;
                    }
                    let radians = degrees_per_unit * dev * SWIFT_PI / 180.0;
                    let pivot_image = pivot_in_image(pivot, part);
                    matrix = about_pivot(pivot_image, &rotation(radians)).mul(&matrix);
                }
                Op::Scale { parameter, pivot, gain_x, gain_y } => {
                    let dev = self.deviation(parameter, values);
                    if dev == 0.0 {
                        continue;
                    }
                    let pivot_image = pivot_in_image(pivot, part);
                    matrix = about_pivot(pivot_image, &scale([1.0 + gain_x * dev, 1.0 + gain_y * dev])).mul(&matrix);
                }
                _ => {}
            }
        }
        matrix
    }

    fn warp_displacement(&self, index: usize, point: V2, values: &[f32], for_inheritance: bool) -> V2 {
        let part = &self.rig.parts[index];
        let width = part.rect.width() as f32;
        let height = part.rect.height() as f32;
        if !(width > 0.0) || !(height > 0.0) {
            return [0.0, 0.0];
        }
        let u = (point[0] - part.rect.min_x() as f32) / width;
        let v = (point[1] - part.rect.min_y() as f32) / height;
        let mut displacement = [0f32; 2];
        for op in &part.ops {
            match op {
                &Op::Translate { parameter, gain_x, gain_y } => {
                    if !self.is_bounded_head_pitch_translation(index, parameter, gain_x, gain_y) {
                        continue;
                    }
                    let Some(profile) = &self.profiles[index] else { continue };
                    let dev = self.deviation(parameter, values);
                    if dev == 0.0 {
                        continue;
                    }
                    let pivot_y = part.rect.min_y() as f32 + part.pivot[1] * height;
                    let weight = profile.legacy_weight(point, pivot_y);
                    displacement[1] += gain_y * height * dev * weight;
                }
                &Op::PerspectiveShift { parameter_x, parameter_y, strength } => {
                    let turn_x = clamp(self.deviation(parameter_x, values) / 30.0, -1.0, 1.0);
                    let turn_y = clamp(self.deviation(parameter_y, values) / 30.0, -1.0, 1.0);
                    if !(turn_x != 0.0 || turn_y != 0.0) {
                        continue;
                    }
                    let cx = 2.0 * u - 1.0;
                    let cy = 2.0 * v - 1.0;
                    let bulge_x = smax(0.0, 1.0 - cx * cx);
                    let bulge_y = smax(0.0, 1.0 - cy * cy);
                    displacement[0] += turn_x * strength * width * bulge_x * (0.55 + 0.45 * bulge_y);
                    displacement[1] += -turn_y * strength * height * bulge_y * (0.55 + 0.45 * bulge_x);
                }
                &Op::RegionSway { parameter, region, axis, profile, gain } => {
                    if for_inheritance {
                        continue;
                    }
                    let dev = self.deviation(parameter, values);
                    if dev == 0.0 {
                        continue;
                    }
                    let r_width = region.width() as f32;
                    let r_height = region.height() as f32;
                    if !(r_width > 0.0) || !(r_height > 0.0) {
                        continue;
                    }
                    let ru = (u - region.min_x() as f32) / r_width;
                    let rv = (v - region.min_y() as f32) / r_height;
                    if !(ru >= 0.0 && ru <= 1.0 && rv >= 0.0 && rv <= 1.0) {
                        continue;
                    }
                    let vertical_weight = match profile {
                        SwayProfile::RampDown => smoothstep(0.0, 1.0, rv),
                        SwayProfile::RampUp => smoothstep(0.0, 1.0, 1.0 - rv),
                        SwayProfile::Bell => sin(SWIFT_PI * clamp(rv, 0.0, 1.0)),
                    };
                    let horizontal_fade = smoothstep(0.0, 0.2, ru) * smoothstep(0.0, 0.2, 1.0 - ru);
                    let weight = vertical_weight * horizontal_fade;
                    match axis {
                        SwayAxis::Horizontal => displacement[0] += gain * dev * width * weight,
                        SwayAxis::Vertical => displacement[1] += gain * dev * height * weight,
                    }
                }
                _ => {}
            }
        }
        displacement
    }

    /// Total non-affine vertex displacement: Swift `keyformBlends` runs first
    /// for every `warpKeyform` op, then `clothPinches` for every `clothPinch`
    /// op (both in declaration order), and the two sums are added in that order.
    fn field_displacement(&self, index: usize, vertex: usize, rest: V2, values: &[f32]) -> V2 {
        let part = &self.rig.parts[index];
        let mut displacement = [0f32; 2];
        for op in &part.ops {
            if let Op::WarpKeyform { parameter_x, parameter_y, keys } = op {
                if keys.is_empty() {
                    continue;
                }
                let x = self.parameter_value(*parameter_x, values);
                let y = self.parameter_value(*parameter_y, values);
                if let Some(offset) = keyform_offset(keys, x, y, vertex) {
                    displacement = add2(displacement, offset);
                }
            }
        }
        for op in &part.ops {
            let Op::ClothPinch(pinch) = op else { continue };
            let pull = clamp(self.parameter_value(pinch.pull, values), 0.0, 1.0);
            let lean = [
                clamp(self.parameter_value(pinch.lean_x, values), -1.0, 1.0),
                clamp(self.parameter_value(pinch.lean_y, values), -1.0, 1.0),
            ];
            if !pull.is_finite() || !lean[0].is_finite() || !lean[1].is_finite() {
                continue;
            }
            if !(pull != 0.0 || lean[0] != 0.0 || lean[1] != 0.0) {
                continue;
            }
            let held = [
                part.rect.min_x() as f32 + self.parameter_value(pinch.held_x, values) * part.rect.width() as f32,
                part.rect.min_y() as f32 + self.parameter_value(pinch.held_y, values) * part.rect.height() as f32,
            ];
            if !held[0].is_finite() || !held[1].is_finite() {
                continue;
            }
            displacement = add2(displacement, cloth_pinch_displacement(pinch, vertex, rest, held, pull, lean));
        }
        displacement
    }

    /// `DeformationEvaluator.evaluate`: planar vertices per part (declaration order).
    pub fn evaluate_planar(&self, values: &[f32]) -> Vec<Vec<V2>> {
        let n = self.rig.parts.len();
        let mut world = vec![Mat3::IDENTITY; n];
        let mut inherited_all = vec![[0f32; 2]; n];
        let mut result: Vec<Vec<V2>> = vec![Vec::new(); n];
        for &index in &self.order {
            let part = &self.rig.parts[index];
            let local = self.affine_matrix(index, values);
            let (w, inherited) = match part.parent {
                Some(parent) if parent != index => (
                    world[parent].mul(&local),
                    add2(inherited_all[parent], self.warp_displacement(parent, part.pivot_in_image(), values, true)),
                ),
                _ => (local, [0.0, 0.0]),
            };
            world[index] = w;
            inherited_all[index] = inherited;
            let mut vertices = Vec::with_capacity(part.mesh.vertices.len());
            for (vertex_index, &rest) in part.mesh.vertices.iter().enumerate() {
                let warped = add2(
                    add2(rest, self.warp_displacement(index, rest, values, false)),
                    self.field_displacement(index, vertex_index, rest, values),
                );
                vertices.push(add2(apply(&w, warped), inherited));
            }
            result[index] = vertices;
        }
        result
    }

    fn ancestry(&self, index: usize) -> Vec<usize> {
        let mut chain = vec![index];
        let mut visited = vec![false; self.rig.parts.len()];
        visited[index] = true;
        let mut cursor = index;
        while let Some(parent) = self.rig.parts[cursor].parent {
            if visited[parent] {
                break;
            }
            visited[parent] = true;
            chain.push(parent);
            cursor = parent;
        }
        chain.reverse();
        chain
    }

    fn transformed_pivot(&self, owner: usize, pivot: V3, planar: &[Vec<V2>]) -> V3 {
        let part = &self.rig.parts[owner];
        let rest = [
            part.rect.min_x() as f32 + pivot[0] * part.rect.width() as f32,
            part.rect.min_y() as f32 + pivot[1] * part.rect.height() as f32,
        ];
        let evaluated = &planar[owner];
        if part.mesh.vertices.is_empty() {
            return [rest[0], rest[1], pivot[2]];
        }
        let mut best = 0usize;
        for i in 1..part.mesh.vertices.len() {
            if distance_squared2(part.mesh.vertices[i], rest) < distance_squared2(part.mesh.vertices[best], rest) {
                best = i;
            }
        }
        if best >= evaluated.len() || best >= part.mesh.depths.len() {
            return [rest[0], rest[1], pivot[2]];
        }
        [evaluated[best][0], evaluated[best][1], pivot[2]]
    }

    /// `DeformationEvaluator3D.evaluate`: x, y, depth per vertex, per part.
    pub fn evaluate(&self, values: &[f32]) -> Vec<Vec<V3>> {
        let planar = self.evaluate_planar(values);
        let mut result: Vec<Vec<V3>> = Vec::with_capacity(self.rig.parts.len());
        for (index, part) in self.rig.parts.iter().enumerate() {
            let xy = &planar[index];
            let mut vertices: Vec<V3> = xy.iter().zip(&part.mesh.depths).map(|(p, &z)| [p[0], p[1], z]).collect();
            for owner in self.ancestry(index) {
                let owner_part = &self.rig.parts[owner];
                for op in &owner_part.ops {
                    let &Op::Rotate3D { parameter, axis, pivot, degrees_per_unit } = op else { continue };
                    let fallback = self.default_of(parameter);
                    let value = values[parameter];
                    if !fallback.is_finite() || !value.is_finite() {
                        continue;
                    }
                    let deviation = value - fallback;
                    if !deviation.is_finite() || deviation == 0.0 {
                        continue;
                    }
                    let local_pivot = self.transformed_pivot(owner, pivot, &planar);
                    let radians = deviation * degrees_per_unit * SWIFT_PI / 180.0;
                    let pivot_rest_y = owner_part.rect.min_y() as f32 + pivot[1] * owner_part.rect.height() as f32;
                    let taper = match axis {
                        Axis3::X => self.pitch_taper[owner].unwrap_or(PITCH_PIVOT_ROW_TAPER_FRACTION),
                        Axis3::Y | Axis3::Z => YAW_PIVOT_ROW_TAPER_FRACTION,
                    };
                    let band = taper * smax_f64(1.0, owner_part.rect.height()) as f32;
                    let is_head = owner_part.kind == PartKind::Head;
                    for i in 0..vertices.len() {
                        let vertex = vertices[i];
                        let rest = part.mesh.vertices[i];
                        let mut weight = smoothstep(0.0, band, pivot_rest_y - rest[1]);
                        if axis == Axis3::X && is_head {
                            if let Some(profile) = &self.profiles[owner] {
                                weight *= profile.outer_boundary_weight(rest);
                            }
                        }
                        if !(weight > 0.0) {
                            continue;
                        }
                        let rotation = rotation3(axis, radians * weight);
                        let rotation_vertex = match (axis, is_head, self.pitch_depth[owner]) {
                            (Axis3::X, true, Some(depth)) => [vertex[0], vertex[1], depth],
                            _ => vertex,
                        };
                        let rotated = add3(local_pivot, rotation.mul_vec(sub3(rotation_vertex, local_pivot)));
                        let strength = ROTATION_PARALLAX_STRENGTH;
                        let mut deformed = add3(vertex, mul3(sub3(rotated, rotation_vertex), strength));
                        if axis == Axis3::Y && is_head {
                            let cosine = cos(radians * weight);
                            let effective_scale = 1.0 - strength * (1.0 - cosine);
                            let planar_offset = rotation_vertex[0] - local_pivot[0];
                            deformed[0] += planar_offset * (1.0 - effective_scale);
                        }
                        vertices[i] = deformed;
                    }
                }
            }
            result.push(vertices);
        }
        self.bind_facial_feature_cards(&mut result, &planar);
        result
    }

    fn bind_facial_feature_cards(&self, result: &mut [Vec<V3>], planar: &[Vec<V2>]) {
        for (index, feature) in self.rig.parts.iter().enumerate() {
            if !matches!(feature.kind, PartKind::EyeLeft | PartKind::EyeRight | PartKind::Mouth) {
                continue;
            }
            let Some(head_index) = feature.parent else { continue };
            let head = &self.rig.parts[head_index];
            if head.kind != PartKind::Head || !head.ops.iter().any(|op| matches!(op, Op::Rotate3D { .. })) {
                continue;
            }
            let head3d = result[head_index].clone();
            let head2d = &planar[head_index];
            let feature2d = &planar[index];
            let columns = head.mesh.columns;
            let rows = head.mesh.rows;
            let sampleable = columns > 0 && rows > 0 && head3d.len() as i64 == (columns + 1) * (rows + 1);
            if feature2d.len() != feature.mesh.vertices.len() || !sampleable || head2d.len() != head3d.len() {
                continue;
            }
            result[index] = feature
                .mesh
                .vertices
                .iter()
                .enumerate()
                .map(|(i, &rest)| {
                    let surface3d = sample_grid3(head, &head3d, rest);
                    let surface2d = sample_grid2(head, head2d, rest);
                    let local = sub2(feature2d[i], surface2d);
                    add3(surface3d, [local[0], local[1], 0.0])
                })
                .collect();
        }
    }
}

fn pivot_in_image(pivot: V2, part: &Part) -> V2 {
    [
        part.rect.min_x() as f32 + pivot[0] * part.rect.width() as f32,
        part.rect.min_y() as f32 + pivot[1] * part.rect.height() as f32,
    ]
}

fn rotation3(axis: Axis3, radians: f32) -> Mat3 {
    let (s, c) = crate::math::sincos(radians);
    match axis {
        Axis3::X => Mat3::from_columns([1.0, 0.0, 0.0], [0.0, c, s], [0.0, -s, c]),
        Axis3::Y => Mat3::from_columns([c, 0.0, -s], [0.0, 1.0, 0.0], [s, 0.0, c]),
        Axis3::Z => Mat3::from_columns([c, s, 0.0], [-s, c, 0.0], [0.0, 0.0, 1.0]),
    }
}

struct GridSample {
    tl: usize,
    tr: usize,
    bl: usize,
    br: usize,
    tx: f32,
    ty: f32,
}

fn grid_sample(head: &Part, point: V2) -> GridSample {
    let columns = head.mesh.columns;
    let rows = head.mesh.rows;
    let width = smax_f64(1.0, head.rect.width()) as f32;
    let height = smax_f64(1.0, head.rect.height()) as f32;
    let min_x = head.rect.min_x() as f32;
    let min_y = head.rect.min_y() as f32;
    let grid_x = smin(smax((point[0] - min_x) / width, 0.0), 1.0) * columns as f32;
    let grid_y = smin(smax((point[1] - min_y) / height, 0.0), 1.0) * rows as f32;
    let column0 = (columns - 1).min(grid_x.floor() as i64);
    let row0 = (rows - 1).min(grid_y.floor() as i64);
    let column1 = columns.min(column0 + 1);
    let row1 = rows.min(row0 + 1);
    let stride = columns + 1;
    GridSample {
        tl: (row0 * stride + column0) as usize,
        tr: (row0 * stride + column1) as usize,
        bl: (row1 * stride + column0) as usize,
        br: (row1 * stride + column1) as usize,
        tx: grid_x - column0 as f32,
        ty: grid_y - row0 as f32,
    }
}

fn sample_grid3(head: &Part, values: &[V3], point: V2) -> V3 {
    let g = grid_sample(head, point);
    let top = add3(values[g.tl], mul3(sub3(values[g.tr], values[g.tl]), g.tx));
    let bottom = add3(values[g.bl], mul3(sub3(values[g.br], values[g.bl]), g.tx));
    add3(top, mul3(sub3(bottom, top), g.ty))
}

fn sample_grid2(head: &Part, values: &[V2], point: V2) -> V2 {
    let g = grid_sample(head, point);
    let top = add2(values[g.tl], mul2(sub2(values[g.tr], values[g.tl]), g.tx));
    let bottom = add2(values[g.bl], mul2(sub2(values[g.br], values[g.bl]), g.tx));
    add2(top, mul2(sub2(bottom, top), g.ty))
}

/// `ClothPinch.displacement`.
fn cloth_pinch_displacement(pinch: &ClothPinch, vertex: usize, rest: V2, held: V2, pull: f32, lean: V2) -> V2 {
    if vertex >= pinch.freedom.len() || !(pinch.radius > 0.0) {
        return [0.0, 0.0];
    }
    let free = pinch.freedom[vertex];
    if !(free > 0.0) {
        return [0.0, 0.0];
    }
    let d = sub2(rest, held);
    let length_squared = d[0] * d[0] + d[1] * d[1];
    let falloff = exp(-length_squared / (pinch.radius * pinch.radius));
    let gathered = [
        ((-pinch.gather[0]) * pull) * d[0],
        ((-pinch.gather[1]) * pull) * d[1],
    ];
    let leaned = [pinch.reach[0] * lean[0], pinch.reach[1] * lean[1]];
    let inner = add2(gathered, leaned);
    let scale = free * falloff;
    [scale * inner[0], scale * inner[1]]
}

fn squared_distance(key: &WarpKey, x: f32, y: f32) -> f32 {
    let dx = key.x_value - x;
    let dy = key.y_value - y;
    dx * dx + dy * dy
}

/// `DeformationEvaluator.keyformOffset`. `None` mirrors Swift emitting no
/// `KeyformBlend` for a vertex that no key's offsets cover.
fn keyform_offset(keys: &[WarpKey], x: f32, y: f32, vertex: usize) -> Option<V2> {
    let valid: Vec<&WarpKey> = keys.iter().filter(|k| vertex < k.offsets.len()).collect();
    if valid.is_empty() {
        return None;
    }
    let mut exact = valid[0];
    for key in &valid[1..] {
        if squared_distance(key, x, y) < squared_distance(exact, x, y) {
            exact = key;
        }
    }
    if squared_distance(exact, x, y) < 1e-10 {
        return Some(exact.offsets[vertex]);
    }

    let distinct_sorted = |values: Vec<f32>| -> Vec<f32> {
        let mut out: Vec<f32> = Vec::new();
        for v in values {
            if !out.iter().any(|o| *o == v) {
                out.push(v);
            }
        }
        out.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        out
    };
    let xs = distinct_sorted(valid.iter().map(|k| k.x_value).collect());
    let ys = distinct_sorted(valid.iter().map(|k| k.y_value).collect());
    let has_key = |kx: f32, ky: f32| valid.iter().any(|k| (k.x_value - kx).abs() < 1e-6 && (k.y_value - ky).abs() < 1e-6);

    let mut cell: Option<(f32, f32, f32, f32)> = None;
    let mut cell_area = 0f32;
    for &x0 in xs.iter().filter(|&&v| v <= x) {
        for &x1 in xs.iter().filter(|&&v| v >= x) {
            for &y0 in ys.iter().filter(|&&v| v <= y) {
                for &y1 in ys.iter().filter(|&&v| v >= y) {
                    if has_key(x0, y0) && has_key(x1, y0) && has_key(x0, y1) && has_key(x1, y1) {
                        let area = smax(1e-6, x1 - x0) * smax(1e-6, y1 - y0);
                        if cell.is_none() || area < cell_area {
                            cell = Some((x0, x1, y0, y1));
                            cell_area = area;
                        }
                    }
                }
            }
        }
    }
    let x0 = cell.map(|c| c.0).or_else(|| xs.iter().rev().find(|&&v| v <= x).copied()).unwrap_or(xs[0]);
    let x1 = cell.map(|c| c.1).or_else(|| xs.iter().find(|&&v| v >= x).copied()).unwrap_or(*xs.last().unwrap());
    let y0 = cell.map(|c| c.2).or_else(|| ys.iter().rev().find(|&&v| v <= y).copied()).unwrap_or(ys[0]);
    let y1 = cell.map(|c| c.3).or_else(|| ys.iter().find(|&&v| v >= y).copied()).unwrap_or(*ys.last().unwrap());
    let tx = if x1 == x0 { 0.0 } else { smin(smax((x - x0) / (x1 - x0), 0.0), 1.0) };
    let ty = if y1 == y0 { 0.0 } else { smin(smax((y - y0) / (y1 - y0), 0.0), 1.0) };

    let offset = |kx: f32, ky: f32| -> V2 {
        if let Some(key) = valid.iter().find(|k| (k.x_value - kx).abs() < 1e-6 && (k.y_value - ky).abs() < 1e-6) {
            return key.offsets[vertex];
        }
        let dist = |k: &WarpKey| (k.x_value - kx) * (k.x_value - kx) + (k.y_value - ky) * (k.y_value - ky);
        let mut nearest = valid[0];
        for key in &valid[1..] {
            if dist(key) < dist(nearest) {
                nearest = key;
            }
        }
        nearest.offsets[vertex]
    };
    let o00 = offset(x0, y0);
    let o10 = offset(x1, y0);
    let o01 = offset(x0, y1);
    let o11 = offset(x1, y1);
    let top = add2(o00, mul2(sub2(o10, o00), tx));
    let bottom = add2(o01, mul2(sub2(o11, o01), tx));
    Some(add2(top, mul2(sub2(bottom, top), ty)))
}
