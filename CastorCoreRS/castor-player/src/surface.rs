//! `SurfaceGrip.hit` and its classification helpers
//! (ArilsPlayer/Model/SurfaceGrip.swift), plus the shared grip/pose types.

use std::ffi::c_void;

use crate::blink_fade;
use crate::math::{length2, smax, smin, smin3, sincos, V2, V3, SWIFT_PI};
use crate::rig::{Op, PartKind};
use crate::surface_patch::{anchor, Patch, Projection};
use crate::surface_rig::{SurfaceBlobError, SurfacePart, SurfaceRig, V3Slice};

/// Texture alpha callback passed from Swift across the C ABI.
pub type AlphaCallback = Option<unsafe extern "C" fn(*mut c_void, *const u8, usize, f32, f32) -> f32>;
/// `covers(part, point)` callback for `ClothGrip.grab`.
pub type CoversCallback = Option<unsafe extern "C" fn(*mut c_void, usize, f32, f32) -> u8>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Response {
    Head,
    Support,
    Fabric,
    Hair,
    LimbLeft,
    LimbRight,
}

impl Response {
    pub fn code(self) -> i32 {
        match self {
            Response::Head => 0,
            Response::Support => 1,
            Response::Fabric => 2,
            Response::Hair => 3,
            Response::LimbLeft => 4,
            Response::LimbRight => 5,
        }
    }

    pub fn from_code(code: i32) -> Option<Response> {
        Some(match code {
            0 => Response::Head,
            1 => Response::Support,
            2 => Response::Fabric,
            3 => Response::Hair,
            4 => Response::LimbLeft,
            5 => Response::LimbRight,
            _ => return None,
        })
    }

    pub fn uses_patch(self) -> bool {
        matches!(self, Response::Fabric | Response::Hair)
    }

    pub fn softness(self) -> f32 {
        match self {
            Response::Hair => 0.92,
            Response::Head | Response::Support | Response::Fabric | Response::LimbLeft | Response::LimbRight => 1.0,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Grip {
    pub part_index: usize,
    pub part_id: String,
    pub kind: PartKind,
    pub response: Response,
    pub separated: bool,
    pub start: V2,
    pub edge: f32,
    pub radius: f32,
    pub triangle: [i32; 3],
    pub weights: [f32; 3],
}

impl Grip {
    pub fn uses_patch(&self) -> bool {
        self.response.uses_patch()
    }

    pub fn softness(&self) -> f32 {
        self.response.softness()
    }
}

#[derive(Clone, Debug)]
pub struct Pose {
    pub grip: Grip,
    pub translation: V2,
    pub depth: f32,
    pub drape: V2,
}

const FREE_ACCESSORY_IDS: [&str; 5] = ["neckwearParts", "wingsParts", "tailParts", "objectsParts", "earwearParts"];
const ARM_IDS: [&str; 2] = ["armLeftParts", "armRightParts"];

fn is_separated_layer(part: &SurfacePart) -> bool {
    if part.kind == PartKind::HairBack || part.kind == PartKind::HairFront {
        return true;
    }
    if part.id == "hemParts" || ARM_IDS.contains(&part.id.as_str()) || FREE_ACCESSORY_IDS.contains(&part.id.as_str()) {
        return true;
    }
    part.kind == PartKind::Accessory && part.id != "neckSeam" && part.id != "eyebrowParts"
}

fn has_shoulder_pivot(rig: &SurfaceRig, part: &SurfacePart) -> bool {
    let target = if part.id == "armLeftParts" { "armLeftAngle" } else { "armRightAngle" };
    let target_index = rig.parameters.iter().position(|p| p.id == target);
    let Some(target_index) = target_index else { return false };
    part.ops.iter().any(|op| matches!(op, Op::Rotate { parameter, .. } if *parameter == target_index))
}

/// The arm mask can include the shirt or belt. Estimate the attached
/// region from the body *under* that mask, even on an older saved rig.
/// Work in the source image, before any head turn or body lean.
fn torso_clearance<A: FnMut(&str, V2) -> f32>(
    body: &SurfacePart,
    head: &SurfacePart,
    rest: V2,
    split: bool,
    alpha: &mut A,
) -> f32 {
    let h = body.rect.height() as f32;
    let w = body.rect.width() as f32;
    let neck = head.rect.max_y() as f32;
    let head_x = head.rect.mid_x() as f32;
    let body_min_y = body.rect.min_y() as f32;
    let body_max_y = body.rect.max_y() as f32;
    let head_height = head.rect.height() as f32;
    let waist = smin(body_max_y, neck + smax(0.27 * (body_max_y - neck), 0.75 * head_height));
    let dy = smax(0.0, rest[1] - waist);
    let mut center = head_x;
    let mut half_width = smax(0.145 * h, 0.48 * head.rect.width() as f32);
    if split && dy < 0.15 * h {
        let row = (smin(waist, rest[1]) - body_min_y) / h;
        let mut xs = [0.0f32; 80];
        let mut xs_count = 0usize;
        let body_min_x = body.rect.min_x() as f32;
        for col in 0..80 {
            let u = (col as f32 + 0.5) / 80.0;
            let x = body_min_x + u * w;
            if !((x - head_x).abs() < 1.5 * half_width) {
                continue;
            }
            let mut covered = 0;
            for v in [row - 0.02, row, row + 0.02] {
                if v >= 0.0 && v <= 1.0 && alpha(&body.id, [u, v]) > 0.35 {
                    covered += 1;
                }
            }
            if covered >= 2 {
                xs[xs_count] = x;
                xs_count += 1;
            }
        }
        if xs_count >= 6 {
            let left = xs[xs_count / 20];
            let right = xs[xs_count - 1 - xs_count / 20];
            let mid = (left + right) * 0.5;
            if (mid - head_x).abs() < 0.07 * h {
                center = mid;
                half_width = smax(0.085 * h, (right - left) * 0.5 + 0.018 * h);
            }
        }
    }
    length2([smax(0.0, (rest[0] - center).abs() - half_width), dy])
}

/// Classify the point in rest space so posture and pointer travel cannot
/// change its response halfway through a gesture. Limit the radius before
/// tessellation, keeping a smooth falloff near protected silhouettes.
fn response<A: FnMut(&str, V2) -> f32>(
    rig: &SurfaceRig,
    part: &SurfacePart,
    rest: V2,
    freedom: Option<f32>,
    hit_alpha: f32,
    radius: &mut f32,
    alpha: &mut A,
) -> Response {
    let base_radius = *radius;
    match part.kind {
        PartKind::Head | PartKind::EyeLeft | PartKind::EyeRight | PartKind::Mouth => return Response::Head,
        PartKind::HairFront => {
            if let Some((_, head)) = rig.first_part_of_kind(PartKind::Head) {
                if head.rect.width() > 0.0 && head.rect.height() > 0.0 {
                    let head_height = head.rect.height() as f32;
                    let crown_y = head.rect.min_y() as f32 + head_height * 0.48;
                    let crown_half_w = head.rect.width() as f32 * 0.36;
                    if rest[1] < crown_y && (rest[0] - head.rect.mid_x() as f32).abs() < crown_half_w {
                        return Response::Head;
                    }
                    *radius = smax(*radius * 0.78, head.rect.width() as f32 * 0.28);
                }
            }
            return Response::Hair;
        }
        PartKind::HairBack => return Response::Hair,
        PartKind::Body | PartKind::Accessory => {}
    }
    if part.id == "eyebrowParts" {
        return Response::Head;
    }
    if part.id == "neckSeam" {
        return Response::Support;
    }
    if FREE_ACCESSORY_IDS.contains(&part.id.as_str()) {
        if let Some(freedom) = freedom {
            if freedom <= 0.04 {
                return Response::Support;
            }
            *radius = smax(base_radius * 0.55, *radius * (0.62 + 0.38 * freedom));
        }
        return Response::Fabric;
    }
    let (Some((_, body)), Some((_, head))) =
        (rig.first_part_of_kind(PartKind::Body), rig.first_part_of_kind(PartKind::Head))
    else {
        return Response::Fabric;
    };
    if !(body.rect.height() > 0.0) || !(body.rect.width() > 0.0) {
        return Response::Fabric;
    }
    let h = body.rect.height() as f32;
    let w = body.rect.width() as f32;
    let y = (rest[1] - body.rect.min_y() as f32) / h;
    let neck = (head.rect.max_y() as f32 - body.rect.min_y() as f32) / h;
    let below_neck = y - neck;

    if part.id == "hemParts" {
        let rect_h = smax(1.0, part.rect.height() as f32);
        let below_waist = rest[1] - part.rect.min_y() as f32;
        let waist_band = smax(6.0, smin(rect_h * 0.18, head.rect.height() as f32 * 0.32));
        if below_waist < waist_band && freedom.unwrap_or(1.0) <= 0.08 {
            return Response::Support;
        }
        let effective_freedom: f32;
        if let Some(freedom) = freedom {
            if freedom <= 0.08 {
                let in_upper_skirt = below_waist >= waist_band && y < neck + (1.0 - neck) * 0.68;
                if in_upper_skirt && hit_alpha > 0.72 {
                    effective_freedom = 0.62;
                } else {
                    return Response::Support;
                }
            } else {
                effective_freedom = freedom;
            }
        } else {
            effective_freedom = 1.0;
        }
        *radius = smax(base_radius * 0.52, *radius * (0.58 + 0.42 * effective_freedom));
        *radius = smin(*radius, smax(base_radius * 0.45, below_waist + waist_band * 0.5));
        return Response::Fabric;
    }

    if ARM_IDS.contains(&part.id.as_str()) {
        let rect_h = smax(1.0, part.rect.height() as f32);
        let along_y = (rest[1] - part.rect.min_y() as f32) / rect_h;
        if below_neck < 0.025 || along_y < 0.06 {
            return Response::Support;
        }
        let torso = torso_clearance(body, head, rest, true, alpha);
        let waist = smin(
            body.rect.max_y() as f32,
            head.rect.max_y() as f32
                + smax(
                    0.27 * (body.rect.max_y() as f32 - head.rect.max_y() as f32),
                    0.75 * head.rect.height() as f32,
                ),
        );
        if rest[1] < waist && torso == 0.0 {
            let body_u = (rest[0] - body.rect.min_x() as f32) / w;
            let body_v = (rest[1] - body.rect.min_y() as f32) / h;
            let inner_core = (rest[0] - head.rect.mid_x() as f32).abs()
                < smax(0.062 * h, 0.30 * head.rect.width() as f32);
            if inner_core
                && body_u >= 0.0
                && body_u <= 1.0
                && body_v >= 0.0
                && body_v <= 1.0
                && alpha(&body.id, [body_u, body_v]) > 0.5
            {
                return Response::Support;
            }
        }
        let can_pivot = has_shoulder_pivot(rig, part);
        let limb_response = if part.id == "armLeftParts" { Response::LimbLeft } else { Response::LimbRight };
        if can_pivot && along_y >= 0.88 {
            return limb_response;
        }
        if let Some(freedom) = freedom {
            if freedom <= 0.14 {
                if along_y > 0.84 {
                    return if can_pivot { limb_response } else { Response::Support };
                }
                if along_y >= 0.14 && !can_pivot {
                    *radius = smax(base_radius * 0.55, *radius * 0.72);
                    return Response::Fabric;
                }
                return if can_pivot { limb_response } else { Response::Support };
            }
            *radius = smax(base_radius * 0.52, *radius * (0.58 + 0.42 * freedom));
        }
        if torso > 0.0 {
            *radius = smin(*radius, smax(base_radius * 0.52, torso + 0.025 * h));
        }
        return Response::Fabric;
    }

    if let Some(freedom) = freedom {
        if freedom <= 0.08 {
            return Response::Support;
        }
        *radius *= 0.48 + 0.52 * freedom;
    }
    if below_neck < (if freedom.is_none() { 0.085 } else { 0.035 }) {
        return Response::Support;
    }
    let torso = torso_clearance(body, head, rest, freedom.is_some(), alpha);
    if torso < smax(2.0, 0.012 * h) {
        return Response::Support;
    }
    *radius = smin3(*radius, below_neck * h, 0.9 * torso);

    if neck < 0.52 && y > 0.42 {
        let hips = neck + (1.0 - neck) * 0.42;
        let mut feet = [0.0f32; 240];
        let mut feet_count = 0usize;
        for row in [0.96f32, 0.925, 0.89] {
            for col in 0..80 {
                let u = (col as f32 + 0.5) / 80.0;
                if alpha(&body.id, [u, row]) > 0.35 {
                    feet[feet_count] = body.rect.min_x() as f32 + u * w;
                    feet_count += 1;
                }
            }
        }
        feet[..feet_count].sort_unstable_by(|a, b| {
            if a < b {
                std::cmp::Ordering::Less
            } else if b < a {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Equal
            }
        });
        let foot_x = if feet_count == 0 { body.rect.mid_x() as f32 } else { feet[feet_count / 2] };
        let progress = smin(
            1.0,
            smax(0.0, (y - hips) / smax(0.01, 0.91 - hips)),
        );
        let axis = foot_x + (head.rect.mid_x() as f32 - foot_x) * (1.0 - progress) * 0.55;
        let mut half_width = 0.093 * h;
        if feet_count >= 6 {
            let spread = feet[feet_count * 9 / 10] - feet[feet_count / 10];
            half_width = smin(0.15 * h, smax(half_width, spread * 0.5 + 0.018 * h));
        }
        let horizontal = smax(0.0, (rest[0] - axis).abs() - half_width);
        let vertical = smax(0.0, hips - y) * h;
        let clearance = length2([horizontal, vertical]);
        if clearance < 0.018 * h {
            if freedom.unwrap_or(0.0) < 0.35 {
                return Response::Support;
            }
            *radius = smin(*radius, 0.055 * h);
        } else {
            *radius = smin(*radius, clearance + 0.012 * h);
        }
    }
    Response::Fabric
}

struct Best {
    part_index: usize,
    uv: V2,
    alpha: f32,
    triangle: [i32; 3],
    weights: [f32; 3],
}

fn cross(a: V2, b: V2) -> f32 {
    a[0] * b[1] - a[1] * b[0]
}

/// `SurfaceGrip.hit`: `lookup` returns the displayed 3D vertices of a part
/// (`None` when absent), `parameters` is indexed by `rig.parameters` with
/// `None` for absent entries, and `alpha` samples a part's texture.
#[allow(clippy::too_many_arguments)]
pub fn hit<'a, L, A>(
    rig: &SurfaceRig,
    mut lookup: L,
    parameters: &[Option<f32>],
    pose: Option<&Pose>,
    point: V2,
    mut alpha: A,
) -> Result<Option<Grip>, SurfaceBlobError>
where
    L: FnMut(&str) -> Option<V3Slice<'a>>,
    A: FnMut(&str, V2) -> f32,
{
    if !point[0].is_finite() || !point[1].is_finite() {
        return Ok(None);
    }
    let projection = Projection::from_rig_dimensions(rig.image_width, rig.image_height);
    let patch = match pose {
        Some(pose) if pose.grip.uses_patch() => {
            let center = anchor(&pose.grip, &projection, |id| lookup(id));
            match center {
                Some(center)
                    if center[0].is_finite()
                        && center[1].is_finite()
                        && projection.camera_distance > 0.0 =>
                {
                    Some(Patch { center, radius: pose.grip.radius, pose, projection })
                }
                _ => None,
            }
        }
        _ => None,
    };
    let unwarped = match &patch {
        Some(patch) => patch.unproject(point),
        None => point,
    };
    let uses_depth = rig
        .parts
        .iter()
        .any(|part| part.mesh.depths.iter().any(|depth| depth.abs() > 0.0001));
    let mut best: Option<Best> = None;
    let mut nearest = f32::INFINITY;
    let draw_order = rig.parts_in_draw_order();
    for (order, &part_index) in draw_order.iter().enumerate() {
        let part = &rig.parts[part_index];
        let parameter = blink_fade::parameter_for(rig, part);
        let opacity = blink_fade::opacity(part.opacity, parameter, parameters);
        if !(opacity > 0.01) {
            continue;
        }
        let Some(verts) = lookup(&part.id) else { continue };
        if verts.count() != part.mesh.uvs.len() {
            continue;
        }
        let p = match &patch {
            Some(patch) if patch.affects(&part.id) => unwarped,
            _ => point,
        };
        let bias = projection.z_bias(order);
        let mut screen: Vec<V3> = Vec::new();
        screen.try_reserve_exact(verts.count()).map_err(|_| SurfaceBlobError::OutOfMemory)?;
        let raw = verts.as_slice();
        for k in 0..verts.count() {
            screen.push(projection.project([raw[k * 3], raw[k * 3 + 1], raw[k * 3 + 2]], bias));
        }
        let indices = &part.mesh.indices;
        let uv = &part.mesh.uvs;
        let mut t = 2usize;
        while t < indices.len() {
            let i = indices[t - 2] as usize;
            let j = indices[t - 1] as usize;
            let k = indices[t] as usize;
            if i >= screen.len() || j >= screen.len() || k >= screen.len() {
                t += 3;
                continue;
            }
            let a = screen[i];
            let b = screen[j];
            let c = screen[k];
            let ab = [b[0] - a[0], b[1] - a[1]];
            let ac = [c[0] - a[0], c[1] - a[1]];
            let ap = [p[0] - a[0], p[1] - a[1]];
            let det = cross(ab, ac);
            if !(det.abs() > 1e-6) {
                t += 3;
                continue;
            }
            let v = cross(ap, ac) / det;
            let w = cross(ab, ap) / det;
            let u = 1.0 - v - w;
            if !(smin3(u, v, w) >= -0.00001) {
                t += 3;
                continue;
            }
            let z = if uses_depth {
                a[2] * u + b[2] * v + c[2] * w
            } else {
                -(order as f32)
            };
            if !(z <= nearest) {
                t += 3;
                continue;
            }
            let coord = [
                uv[i][0] * u + uv[j][0] * v + uv[k][0] * w,
                uv[i][1] * u + uv[j][1] * v + uv[k][1] * w,
            ];
            if !coord[0].is_finite() || !coord[1].is_finite() {
                t += 3;
                continue;
            }
            let sampled_alpha = alpha(&part.id, coord);
            if !(sampled_alpha * opacity > 0.03) {
                t += 3;
                continue;
            }
            nearest = z;
            best = Some(Best {
                part_index,
                uv: coord,
                alpha: sampled_alpha,
                triangle: [i as i32, j as i32, k as i32],
                weights: [u, v, w],
            });
            t += 3;
        }
    }
    let Some(best) = best else { return Ok(None) };
    let part = &rig.parts[best.part_index];
    let size = [part.rect.width() as f32, part.rect.height() as f32];
    if !(size[0] > 0.0) || !(size[1] > 0.0) {
        return Ok(None);
    }
    let height = match rig.first_part_of_kind(PartKind::Body) {
        Some((_, body)) => body.rect.height() as f32,
        None => (rig.image_height as f64) as f32,
    };
    let separated = is_separated_layer(part);
    let radius = smax(
        4.0,
        smin(
            (rig.image_width as f32) * if separated { 0.32 } else { 0.29 },
            height * if separated { 0.165 } else { 0.145 },
        ),
    );
    let band = radius * if separated { 0.50 } else { 0.36 };
    let mut distance = band;
    for n in 0..16 {
        let angle = (n as f32) * SWIFT_PI / 8.0;
        let (sin_a, cos_a) = sincos(angle);
        let step = [
            (cos_a * (band / 10.0)) / size[0],
            (sin_a * (band / 10.0)) / size[1],
        ];
        let mut gap = false;
        for i in 1..=11 {
            let q = [best.uv[0] + step[0] * i as f32, best.uv[1] + step[1] * i as f32];
            let outside = if smin(q[0], q[1]) < 0.0 {
                true
            } else if smax(q[0], q[1]) > 1.0 {
                true
            } else {
                alpha(&part.id, q) < 0.16
            };
            if gap && outside {
                distance = smin(distance, ((i - 1) as f32) * band / 10.0);
                break;
            }
            gap = outside;
        }
    }
    let proximity = smin(1.0, (1.0 - distance / band) * 1.2);
    let edge = proximity * proximity * (3.0 - 2.0 * proximity);
    let mut rest = [0.0f32, 0.0f32];
    if part.mesh.vertices.len() != part.mesh.uvs.len() {
        return Ok(None);
    }
    for i in 0..3 {
        let index = best.triangle[i];
        if index < 0 || index as usize >= part.mesh.vertices.len() {
            return Ok(None);
        }
        let vertex = part.mesh.vertices[index as usize];
        let weight = best.weights[i];
        let term = [weight * vertex[0], weight * vertex[1]];
        rest[0] = rest[0] + term[0];
        rest[1] = rest[1] + term[1];
    }
    let mut freedom: Option<f32> = None;
    for op in &part.ops {
        let Op::ClothPinch(pinch) = op else { continue };
        if pinch.freedom.len() != part.mesh.vertices.len() {
            continue;
        }
        let mut f: f32 = 0.0;
        let mut valid = true;
        for i in 0..3 {
            let index = best.triangle[i];
            if index < 0 || index as usize >= pinch.freedom.len() {
                valid = false;
                break;
            }
            f += best.weights[i] * pinch.freedom[index as usize];
        }
        if !valid {
            continue;
        }
        if f.is_finite() {
            freedom = Some(smin(1.0, smax(0.0, f)));
        }
    }
    let mut reach = radius
        * ((if separated { 0.82 } else { 0.76 })
            + (if separated { 0.18 } else { 0.24 }) * edge);
    let response = response(rig, part, rest, freedom, best.alpha, &mut reach, &mut alpha);
    Ok(Some(Grip {
        part_index: best.part_index,
        part_id: part.id.clone(),
        kind: part.kind,
        response,
        separated,
        start: point,
        edge,
        radius: smax(1.0, reach),
        triangle: best.triangle,
        weights: best.weights,
    }))
}
