//! Port of `FollowingHair.apply` (ArilsRigPortable/SideHairRegion.swift),
//! including `SideHairRegion.detect/cut/clearBacking` and the warp keyforms
//! measured with `castor-player`'s deformation evaluator.

use crate::image::{alloc_copy, alloc_with_capacity, dmax, smax, smin, Bitmap, Rect};
use crate::layers::LayerPlan;
use crate::side_hair::{self, SideHairRegion};
use castor_player::math::{add2, sub2};
use castor_player::rig::{Op, PartKind};
use castor_player::{Evaluator, Rig};

/// Descriptor fields and parameter-table index for one standard parameter.
#[derive(Clone, Copy, Debug)]
pub struct ParamSpec {
    /// (minimum, maximum, defaultValue) when the rig declares a descriptor.
    pub descriptor: Option<(f32, f32, f32)>,
    /// Index into the rig's parameter table (`Rig.defaults`), if present.
    pub index: Option<usize>,
}

#[derive(Clone, Debug)]
pub struct KeyOp {
    pub key_count: usize,
    pub vertex_count: usize,
    /// Per key: x, y, then `vertex_count` pairs of offsets.
    pub values: Vec<f32>,
}

#[derive(Clone, Debug)]
pub struct HairResult {
    pub changed: bool,
    pub has_side: bool,
    pub side_rect: Option<Rect>,
    pub side_layer: Option<Bitmap>,
    pub body_layer: Option<Bitmap>,
    pub side_keys: Option<[KeyOp; 2]>,
    pub body_keys: Option<[KeyOp; 2]>,
    pub neck_keys: Option<[KeyOp; 2]>,
    pub body_mesh_replaced: bool,
}

impl HairResult {
    fn unchanged() -> Self {
        Self {
            changed: false,
            has_side: false,
            side_rect: None,
            side_layer: None,
            body_layer: None,
            side_keys: None,
            body_keys: None,
            neck_keys: None,
            body_mesh_replaced: false,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct AffineFit {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub t: [f32; 2],
}

impl AffineFit {
    fn from(source: &[[f32; 2]], target: &[[f32; 2]]) -> Option<Self> {
        if source.len() != target.len() || source.len() < 3 {
            return None;
        }
        let count = source.len() as f32;
        let mut source_sum = [0f32; 2];
        let mut target_sum = [0f32; 2];
        for p in source {
            source_sum = add2(source_sum, *p);
        }
        for q in target {
            target_sum = add2(target_sum, *q);
        }
        let source_mean = [source_sum[0] / count, source_sum[1] / count];
        let target_mean = [target_sum[0] / count, target_sum[1] / count];
        let (mut sxx, mut sxy, mut syy) = (0f32, 0f32, 0f32);
        let (mut qxpx, mut qxpy, mut qypx, mut qypy) = (0f32, 0f32, 0f32, 0f32);
        for (p, q) in source.iter().zip(target.iter()) {
            let ps = sub2(*p, source_mean);
            let qs = sub2(*q, target_mean);
            sxx += ps[0] * ps[0];
            sxy += ps[0] * ps[1];
            syy += ps[1] * ps[1];
            qxpx += qs[0] * ps[0];
            qxpy += qs[0] * ps[1];
            qypx += qs[1] * ps[0];
            qypy += qs[1] * ps[1];
        }
        let determinant = sxx * syy - sxy * sxy;
        if !(determinant.abs() > 1e-6) {
            return None;
        }
        let i11 = syy / determinant;
        let i12 = -sxy / determinant;
        let i22 = sxx / determinant;
        let a = qxpx * i11 + qxpy * i12;
        let b = qxpx * i12 + qxpy * i22;
        let c = qypx * i11 + qypy * i12;
        let d = qypx * i12 + qypy * i22;
        let mut result = AffineFit { a, b, c, d, t: [0.0, 0.0] };
        let linear = result.linear(source_mean);
        result.t = [target_mean[0] - linear[0], target_mean[1] - linear[1]];
        Some(result)
    }

    fn inverse(&self) -> Option<Self> {
        let determinant = self.a * self.d - self.b * self.c;
        if !(determinant.abs() > 1e-8) {
            return None;
        }
        let mut result = AffineFit {
            a: self.d / determinant,
            b: -self.b / determinant,
            c: -self.c / determinant,
            d: self.a / determinant,
            t: [0.0, 0.0],
        };
        let t = result.linear(self.t);
        result.t = [-t[0], -t[1]];
        Some(result)
    }

    fn linear(&self, v: [f32; 2]) -> [f32; 2] {
        [self.a * v[0] + self.b * v[1], self.c * v[0] + self.d * v[1]]
    }

    fn apply(&self, point: [f32; 2]) -> [f32; 2] {
        add2(self.linear(point), self.t)
    }
}

fn grid_vertices(rect: &Rect, columns: i64, rows: i64) -> Vec<[f32; 2]> {
    let columns = columns.max(1);
    let rows = rows.max(1);
    let count = ((columns + 1) as usize).saturating_mul((rows + 1) as usize);
    let mut vertices = alloc_with_capacity(count);
    for row in 0..=rows {
        let v = row as f32 / rows as f32;
        for column in 0..=columns {
            let u = column as f32 / columns as f32;
            vertices.push([
                rect.min_x() as f32 + u * rect.width() as f32,
                rect.min_y() as f32 + v * rect.height() as f32,
            ]);
        }
    }
    vertices
}

fn follow_weights(vertices: &[[f32; 2]], plan: &LayerPlan) -> Vec<f32> {
    let mut weights = alloc_with_capacity(vertices.len());
    for v in vertices {
        weights.push(side_hair::follow_weight((v[0], v[1]), &plan.head, &plan.mouth));
    }
    weights
}

fn descriptor_values(spec: &ParamSpec) -> Vec<f32> {
    let Some((minimum, maximum, default_value)) = spec.descriptor else {
        return Vec::new();
    };
    if !(maximum > minimum) {
        return Vec::new();
    }
    let mut values: Vec<f32> = Vec::with_capacity(6);
    for i in 0..=4 {
        let v = minimum + (maximum - minimum) * i as f32 / 4.0;
        values.push(v);
    }
    values.push(default_value);
    let mut unique: Vec<f32> = Vec::new();
    for v in values {
        if !unique.iter().any(|o| *o == v) {
            unique.push(v);
        }
    }
    unique.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    unique
}

enum MotionData {
    Zeros,
    Ready { local: Vec<[f32; 2]>, head_motion: AffineFit },
}

fn evaluate_motion(
    rig: &Rig,
    evaluator: &Evaluator,
    defaults: &[f32],
    head_index: usize,
    body_index: usize,
    x_index: Option<usize>,
    y_index: Option<usize>,
    x_value: f32,
    y_value: f32,
) -> MotionData {
    let mut values = alloc_copy(defaults);
    if let Some(i) = x_index {
        if i < values.len() {
            values[i] = x_value;
        }
    }
    if let Some(i) = y_index {
        if i < values.len() {
            values[i] = y_value;
        }
    }
    let evaluated = evaluator.evaluate(&values);
    let Some(head_now) = evaluated.get(head_index) else { return MotionData::Zeros };
    let Some(body_now) = evaluated.get(body_index) else { return MotionData::Zeros };
    let head = &rig.parts[head_index];
    let body = &rig.parts[body_index];
    if head_now.len() != head.mesh.vertices.len() || body_now.len() != body.mesh.vertices.len() {
        return MotionData::Zeros;
    }
    let mut body_xy = alloc_with_capacity(body_now.len());
    for v in body_now {
        body_xy.push([v[0], v[1]]);
    }
    let Some(body_motion) = AffineFit::from(&body.mesh.vertices, &body_xy) else {
        return MotionData::Zeros;
    };
    let Some(to_body) = body_motion.inverse() else { return MotionData::Zeros };
    let mut local = alloc_with_capacity(head_now.len());
    for v in head_now {
        local.push(to_body.apply([v[0], v[1]]));
    }
    let upper_rows = (head.mesh.rows as f32 * 0.75) as i64;
    let head_columns = head.mesh.columns + 1;
    if upper_rows < 0 || head_columns <= 0 {
        return MotionData::Zeros;
    }
    let Some(upper_count) = (upper_rows + 1).checked_mul(head_columns) else {
        return MotionData::Zeros;
    };
    if upper_count < 0 || upper_count as usize > head.mesh.vertices.len() || upper_count as usize > local.len() {
        return MotionData::Zeros;
    }
    let n = upper_count as usize;
    let Some(head_motion) = AffineFit::from(&head.mesh.vertices[..n], &local[..n]) else {
        return MotionData::Zeros;
    };
    MotionData::Ready { local, head_motion }
}

struct EvalCache {
    entries: Vec<(u8, u32, u32, MotionData)>,
}

impl EvalCache {
    fn new() -> Self {
        Self { entries: Vec::new() }
    }

    fn motion(
        &mut self,
        op: u8,
        rig: &Rig,
        evaluator: &Evaluator,
        defaults: &[f32],
        head_index: usize,
        body_index: usize,
        x_index: Option<usize>,
        y_index: Option<usize>,
        x_value: f32,
        y_value: f32,
    ) -> usize {
        let xb = x_value.to_bits();
        let yb = y_value.to_bits();
        if let Some(i) = self.entries.iter().position(|(o, x, y, _)| *o == op && *x == xb && *y == yb) {
            return i;
        }
        let data = evaluate_motion(
            rig, evaluator, defaults, head_index, body_index, x_index, y_index, x_value, y_value,
        );
        self.entries.push((op, xb, yb, data));
        self.entries.len() - 1
    }
}

fn append_offsets(
    flat: &mut Vec<f32>,
    x_value: f32,
    y_value: f32,
    rig: &Rig,
    head_index: usize,
    mesh_vertices: &[[f32; 2]],
    weights: &[f32],
    motion: &MotionData,
) {
    flat.push(x_value);
    flat.push(y_value);
    match motion {
        MotionData::Zeros => {
            for _ in mesh_vertices {
                flat.push(0.0);
                flat.push(0.0);
            }
        }
        MotionData::Ready { local, head_motion } => {
            let head = &rig.parts[head_index];
            let head_rect = head.rect;
            let min_x = head_rect.min_x() as f32;
            let max_x = head_rect.max_x() as f32;
            let min_y = head_rect.min_y() as f32;
            let max_y = head_rect.max_y() as f32;
            let width = dmax(1.0, head_rect.width()) as f32;
            let height = dmax(1.0, head_rect.height()) as f32;
            let columns = head.mesh.columns;
            let rows = head.mesh.rows;
            let columns_f = columns as f32;
            let rows_f = rows as f32;
            let head_columns = (columns + 1) as usize;
            let moved = |anchor: [f32; 2]| -> [f32; 2] {
                let u = smin(smax((anchor[0] - min_x) / width, 0.0), 1.0) * columns_f;
                let v = smin(smax((anchor[1] - min_y) / height, 0.0), 1.0) * rows_f;
                let column = std::cmp::min(u as i64, columns - 1);
                let row = std::cmp::min(v as i64, rows - 1);
                let fu = u - column as f32;
                let fv = v - row as f32;
                let a = (row * (columns + 1) + column) as usize;
                let b = a + head_columns;
                let displaced = |index: usize| -> [f32; 2] {
                    sub2(local[index], head.mesh.vertices[index])
                };
                let top = add2(
                    displaced(a),
                    [
                        (displaced(a + 1)[0] - displaced(a)[0]) * fu,
                        (displaced(a + 1)[1] - displaced(a)[1]) * fu,
                    ],
                );
                let bottom = add2(
                    displaced(b),
                    [
                        (displaced(b + 1)[0] - displaced(b)[0]) * fu,
                        (displaced(b + 1)[1] - displaced(b)[1]) * fu,
                    ],
                );
                let diff = [
                    (bottom[0] - top[0]) * fv,
                    (bottom[1] - top[1]) * fv,
                ];
                add2(add2(anchor, top), diff)
            };
            for (point, &weight) in mesh_vertices.iter().zip(weights.iter()) {
                if !(weight > 0.001) {
                    flat.push(0.0);
                    flat.push(0.0);
                    continue;
                }
                let anchor = [
                    smin(smax(point[0], min_x), max_x),
                    smin(smax(point[1], min_y), max_y),
                ];
                let mut follow = sub2(moved(anchor), anchor);
                if point[1] <= max_y {
                    let d = sub2(*point, anchor);
                    let linear = head_motion.linear(d);
                    let correction = sub2(linear, d);
                    follow = add2(follow, correction);
                }
                flat.push(follow[0] * weight);
                flat.push(follow[1] * weight);
            }
        }
    }
}

fn head_follow_keyforms(
    rig: &Rig,
    head_index: usize,
    body_index: usize,
    mesh_vertices: &[[f32; 2]],
    weights: &[f32],
    params: &[ParamSpec; 4],
    evaluator: &Evaluator,
    defaults: &[f32],
    cache: &mut EvalCache,
) -> Option<[KeyOp; 2]> {
    let head = rig.parts.get(head_index)?;
    if head.kind != PartKind::Head {
        return None;
    }
    let _body = rig.parts.get(body_index)?;
    if !(head.mesh.columns > 0 && head.mesh.rows > 0) {
        return None;
    }
    if weights.len() != mesh_vertices.len() {
        return None;
    }
    let expected = (head.mesh.columns + 1).checked_mul(head.mesh.rows + 1)?;
    if expected != head.mesh.vertices.len() as i64 {
        return None;
    }
    let vertex_count = mesh_vertices.len();
    let vertex_count_f32 = vertex_count as f32;
    let build_op = |op: u8,
                    x_param: &ParamSpec,
                    y_param: &ParamSpec,
                    cache: &mut EvalCache,
                    flat: &mut Vec<f32>|
     -> usize {
        let xs = descriptor_values(x_param);
        let ys = descriptor_values(y_param);
        let mut keys = 0usize;
        for &vx in &xs {
            for &vy in &ys {
                let index = cache.motion(
                    op, rig, evaluator, defaults, head_index, body_index,
                    x_param.index, y_param.index, vx, vy,
                );
                let motion = &cache.entries[index].3;
                append_offsets(flat, vx, vy, rig, head_index, mesh_vertices, weights, motion);
                keys += 1;
            }
        }
        keys
    };
    let op_count = |x: &ParamSpec, y: &ParamSpec| descriptor_values(x).len() * descriptor_values(y).len();
    let keys0 = op_count(&params[0], &params[2]);
    let keys1 = op_count(&params[1], &params[3]);
    let per_key = 2usize.checked_add(vertex_count.checked_mul(2)?)?;
    let flat0_cap = keys0.checked_mul(per_key)?;
    let flat1_cap = keys1.checked_mul(per_key)?;
    if flat0_cap > (1usize << 28) || flat1_cap > (1usize << 28) {
        return None;
    }
    let mut flat0: Vec<f32> = alloc_with_capacity(flat0_cap);
    let keys0_actual = build_op(0, &params[0], &params[2], cache, &mut flat0);
    let mut flat1: Vec<f32> = alloc_with_capacity(flat1_cap);
    let keys1_actual = build_op(1, &params[1], &params[3], cache, &mut flat1);
    let _ = (vertex_count_f32, keys0, keys1);
    Some([
        KeyOp { key_count: keys0_actual, vertex_count, values: flat0 },
        KeyOp { key_count: keys1_actual, vertex_count, values: flat1 },
    ])
}

/// `FollowingHair.apply`'s core computation. `neck_index` is the index of the
/// part whose id is `neckSeam` (the Rust rig blob does not carry ids).
pub fn apply(
    rig: &Rig,
    image_width: usize,
    image_height: usize,
    has_side_hair: bool,
    neck_index: Option<usize>,
    head_layer: Option<&Bitmap>,
    body_layer: Option<&Bitmap>,
    params: &[ParamSpec; 4],
) -> HairResult {
    if has_side_hair {
        return HairResult::unchanged();
    }
    let head_index = match rig.parts.iter().position(|p| p.kind == PartKind::Head) {
        Some(i) => i,
        None => return HairResult::unchanged(),
    };
    let body_index = match rig.parts[head_index].parent {
        Some(i) if i < rig.parts.len() => i,
        _ => return HairResult::unchanged(),
    };
    let (Some(head_layer), Some(body_layer)) = (head_layer, body_layer) else {
        return HairResult::unchanged();
    };
    if !rig.parts.iter().any(|p| p.kind == PartKind::EyeLeft)
        || !rig.parts.iter().any(|p| p.kind == PartKind::EyeRight)
        || !rig.parts.iter().any(|p| p.kind == PartKind::Mouth)
    {
        return HairResult::unchanged();
    }
    if rig.parts[body_index]
        .ops
        .iter()
        .any(|op| matches!(op, Op::WarpKeyform { .. }))
    {
        return HairResult::unchanged();
    }
    let head = rig.parts[head_index].rect;
    let body = rig.parts[body_index].rect;
    let eye_left = rig.parts.iter().find(|p| p.kind == PartKind::EyeLeft).unwrap().rect;
    let eye_right = rig.parts.iter().find(|p| p.kind == PartKind::EyeRight).unwrap().rect;
    let mouth = rig.parts.iter().find(|p| p.kind == PartKind::Mouth).unwrap().rect;
    let plan = LayerPlan {
        image_width,
        image_height,
        subject: Rect { x: body.x, y: body.y, w: body.w, h: body.h },
        head: Rect { x: head.x, y: head.y, w: head.w, h: head.h },
        eye_left: Rect { x: eye_left.x, y: eye_left.y, w: eye_left.w, h: eye_left.h },
        eye_right: Rect { x: eye_right.x, y: eye_right.y, w: eye_right.w, h: eye_right.h },
        mouth: Rect { x: mouth.x, y: mouth.y, w: mouth.w, h: mouth.h },
        collar_height: head.height() * 0.14,
        eye_left_landmarks: Vec::new(),
        eye_right_landmarks: Vec::new(),
        eye_left_hidden: false,
        eye_right_hidden: false,
    };

    let mut picture = Bitmap::empty(image_width, image_height);
    let body_origin = (
        std::cmp::max(0, body.min_x() as i64),
        std::cmp::max(0, body.min_y() as i64),
    );
    let head_origin = (
        std::cmp::max(0, head.min_x() as i64),
        std::cmp::max(0, head.min_y() as i64),
    );
    for y in 0..body_layer.height as i64 {
        if body_origin.1 + y < image_height as i64 {
            for x in 0..body_layer.width as i64 {
                if body_origin.0 + x < image_width as i64 {
                    picture.set_rgba(body_origin.0 + x, body_origin.1 + y, body_layer.rgba(x, y));
                }
            }
        }
    }
    for y in 0..head_layer.height as i64 {
        if head_origin.1 + y < image_height as i64 {
            for x in 0..head_layer.width as i64 {
                if head_origin.0 + x < image_width as i64 {
                    let front = head_layer.rgba(x, y);
                    let back = picture.rgba(head_origin.0 + x, head_origin.1 + y);
                    let one_minus = 1.0 - front[3];
                    picture.set_rgba(
                        head_origin.0 + x,
                        head_origin.1 + y,
                        [
                            front[0] + back[0] * one_minus,
                            front[1] + back[1] * one_minus,
                            front[2] + back[2] * one_minus,
                            front[3] + back[3] * one_minus,
                        ],
                    );
                }
            }
        }
    }
    let picture_mask = |x: i64, y: i64| -> f32 {
        if x >= 0 && y >= 0 && x < image_width as i64 && y < image_height as i64 {
            picture.alpha(x, y)
        } else {
            0.0
        }
    };

    let evaluator = Evaluator::new(rig.clone());
    let defaults = alloc_copy(&rig.defaults);
    let mut cache = EvalCache::new();
    let mut result = HairResult::unchanged();
    let mut body_work = body_layer.clone();

    if let Some(region) = SideHairRegion::detect(&picture, &plan, |x, y| picture_mask(x, y)) {
        let side_vertices = grid_vertices(&region.rect, 16, 12);
        let side_weights = follow_weights(&side_vertices, &plan);
        if let Some(ops) = head_follow_keyforms(
            rig, head_index, body_index, &side_vertices, &side_weights, params, &evaluator, &defaults, &mut cache,
        ) {
            let side_layer = region.cut(&picture, &mut body_work, body_origin, &plan);
            let envelope = side_hair::supported_envelope(&plan);
            side_hair::clear_backing(
                &mut body_work,
                body_origin,
                &plan,
                |x, y| picture_mask(x, y),
                false,
                Some(&region),
                &envelope,
            );
            result.has_side = true;
            result.side_rect = Some(region.rect);
            result.side_layer = Some(side_layer);
            result.side_keys = Some(ops);
            result.changed = true;
        }
    }

    for (role, index) in [(1u8, Some(body_index)), (2u8, neck_index)] {
        let Some(index) = index else { continue };
        if index >= rig.parts.len() {
            continue;
        }
        let part = &rig.parts[index];
        let replace_mesh = role == 1 && part.mesh.depths.iter().all(|&d| d == 0.0);
        let vertices = if replace_mesh {
            grid_vertices(&Rect { x: part.rect.x, y: part.rect.y, w: part.rect.w, h: part.rect.h }, 24, 48)
        } else {
            let mut copied = alloc_with_capacity(part.mesh.vertices.len());
            copied.extend_from_slice(&part.mesh.vertices);
            copied
        };
        let weights = follow_weights(&vertices, &plan);
        if !weights.iter().any(|&w| w > 0.001) {
            continue;
        }
        if let Some(ops) = head_follow_keyforms(
            rig, head_index, body_index, &vertices, &weights, params, &evaluator, &defaults, &mut cache,
        ) {
            if role == 1 {
                result.body_keys = Some(ops);
                result.body_mesh_replaced = replace_mesh;
            } else {
                result.neck_keys = Some(ops);
            }
            result.changed = true;
        }
    }

    if result.changed {
        result.body_layer = Some(body_work);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use castor_player::rig::{Mesh, Part};
    use castor_player::math::Rect as PlayerRect;

    fn mesh(rect: PlayerRect, columns: i64, rows: i64) -> Mesh {
        let mut vertices = Vec::new();
        for row in 0..=rows {
            let v = row as f32 / rows as f32;
            for column in 0..=columns {
                let u = column as f32 / columns as f32;
                vertices.push([rect.min_x() as f32 + u * rect.width() as f32, rect.min_y() as f32 + v * rect.height() as f32]);
            }
        }
        let depths = vec![0.0; vertices.len()];
        Mesh { vertices, depths, columns, rows }
    }

    fn synthetic_layers() -> (Bitmap, Bitmap) {
        let width = 140usize;
        let height = 180usize;
        let mut picture = Bitmap::empty(width, height);
        let hair = [0.28f32, 0.16, 0.20, 1.0];
        let skin = [0.96f32, 0.84, 0.74, 1.0];
        let body_color = [0.35f32, 0.42, 0.7, 1.0];
        for y in 0..height as i64 {
            for x in 0..width as i64 {
                let fx = x as f32 + 0.5;
                let fy = y as f32 + 0.5;
                let dx = (fx - 70.0) / 26.0;
                let dy = (fy - 56.0) / 34.0;
                let face = dx * dx + dy * dy <= 1.0;
                let hair_outer = (fx - 70.0) / 46.0;
                let hair_dy = (fy - 78.0) / 76.0;
                let side_hair = hair_outer * hair_outer + hair_dy * hair_dy <= 1.0
                    && (fy < 46.0 || (fx < 42.0 || fx > 98.0));
                let torso = (fx - 70.0) / 38.0;
                let torso_dy = (fy - 140.0) / 45.0;
                let body = (torso * torso + torso_dy * torso_dy <= 1.0) && fy > 82.0;
                let color = if face {
                    skin
                } else if side_hair || (hair_outer * hair_outer + ((fy - 56.0) / 40.0) * ((fy - 56.0) / 40.0) <= 1.0 && fy < 40.0) {
                    hair
                } else if body {
                    body_color
                } else {
                    [0.0, 0.0, 0.0, 0.0]
                };
                picture.set_rgba(x, y, color);
            }
        }
        let subject = Rect { x: 5.0, y: 5.0, w: 130.0, h: 170.0 };
        let head = Rect { x: 28.0, y: 20.0, w: 84.0, h: 76.0 };
        let body_layer = picture.cropped(&subject);
        let head_layer = picture.cropped(&head);
        (head_layer, body_layer)
    }

    fn synthetic_rig() -> Rig {
        let body_rect = PlayerRect { x: 5.0, y: 5.0, w: 130.0, h: 170.0 };
        let head_rect = PlayerRect { x: 28.0, y: 20.0, w: 84.0, h: 76.0 };
        let eye_l = PlayerRect { x: 45.0, y: 48.0, w: 20.0, h: 12.0 };
        let eye_r = PlayerRect { x: 75.0, y: 48.0, w: 20.0, h: 12.0 };
        let mouth = PlayerRect { x: 59.0, y: 72.0, w: 22.0, h: 9.0 };
        let neck = PlayerRect { x: 24.0, y: 88.0, w: 92.0, h: 20.0 };
        let parts = vec![
            Part {
                kind: PartKind::Body,
                parent: None,
                rect: body_rect,
                pivot: [0.5, 1.0],
                mesh: mesh(body_rect, 12, 16),
                ops: vec![Op::Translate { parameter: 0, gain_x: 0.003, gain_y: 0.0 }],
            },
            Part {
                kind: PartKind::Head,
                parent: Some(0),
                rect: head_rect,
                pivot: [0.5, 0.98],
                mesh: mesh(head_rect, 12, 12),
                ops: vec![
                    Op::Translate { parameter: 0, gain_x: 0.0032, gain_y: 0.0 },
                    Op::Translate { parameter: 1, gain_x: 0.0, gain_y: -0.0028 },
                ],
            },
            Part { kind: PartKind::EyeLeft, parent: Some(1), rect: eye_l, pivot: [0.5, 0.5], mesh: mesh(eye_l, 4, 4), ops: vec![] },
            Part { kind: PartKind::EyeRight, parent: Some(1), rect: eye_r, pivot: [0.5, 0.5], mesh: mesh(eye_r, 4, 4), ops: vec![] },
            Part { kind: PartKind::Mouth, parent: Some(1), rect: mouth, pivot: [0.5, 0.5], mesh: mesh(mouth, 4, 4), ops: vec![] },
            Part { kind: PartKind::Accessory, parent: Some(0), rect: neck, pivot: [0.5, 0.5], mesh: mesh(neck, 16, 8), ops: vec![] },
        ];
        Rig { defaults: vec![0.0, 0.0, 0.0, 0.0], angle_y: Some(1), parts }
    }

    fn params() -> [ParamSpec; 4] {
        [
            ParamSpec { descriptor: Some((-20.0, 20.0, 0.0)), index: Some(0) },
            ParamSpec { descriptor: Some((-6.0, 6.0, 0.0)), index: Some(1) },
            ParamSpec { descriptor: Some((-10.0, 10.0, 0.0)), index: Some(2) },
            ParamSpec { descriptor: Some((0.0, 1.0, 0.0)), index: Some(3) },
        ]
    }

    #[test]
    fn following_hair_adds_side_hair_and_body_keyforms() {
        let rig = synthetic_rig();
        let (head, body) = synthetic_layers();
        let result = apply(&rig, 140, 180, false, Some(5), Some(&head), Some(&body), &params());
        assert!(result.changed);
        assert!(result.has_side, "side hair should be detected");
        assert!(result.side_keys.is_some());
        assert!(result.body_keys.is_some());
        assert!(result.neck_keys.is_some());
        assert!(result.body_mesh_replaced);
        let side = result.side_keys.unwrap();
        assert_eq!(side[0].vertex_count, 17 * 13);
        assert_eq!(side[0].key_count, 25);
        assert_eq!(side[1].key_count, 25);
        assert_eq!(result.body_keys.as_ref().unwrap()[0].vertex_count, 25 * 49);
        assert_eq!(result.body_keys.as_ref().unwrap()[0].key_count, 25);
    }

    #[test]
    fn following_hair_is_idempotent_on_already_applied_rig() {
        let rig = synthetic_rig();
        let (head, body) = synthetic_layers();
        let result = apply(&rig, 140, 180, true, Some(5), Some(&head), Some(&body), &params());
        assert!(!result.changed && result.side_keys.is_none() && result.body_keys.is_none());
    }
}
