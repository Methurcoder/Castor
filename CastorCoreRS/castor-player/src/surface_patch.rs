//! Port of ArilsPlayer's `SurfacePatch` (Evaluate/SurfacePatch.swift): the
//! local 3D warp on one deformable layer, its mesh refinement and shading,
//! and `RenderProjectionContract`'s projection math.

use std::collections::HashMap;

use crate::math::{
    add2, cos, distance_squared2, exp, length2, length_squared2, mul2, sin, smax, smin, sub2, V2, V3,
};
use crate::surface::{Grip, Pose, Response};
use crate::surface_rig::{SurfaceBlobError, V3Slice};

pub const CAMERA_DISTANCE_HEIGHT_MULTIPLIER: f32 = 6.35;
pub const DEPTH_RANGE_MAX_DIMENSION_MULTIPLIER: f32 = 4.0;
pub const DRAW_ORDER_BIAS_STEP: f32 = 0.008;
pub const MINIMUM_CAMERA_DENOMINATOR: f32 = 1.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Projection {
    pub image_size: V2,
    pub center: V2,
    pub camera_distance: f32,
    pub depth_range: f32,
}

impl Projection {
    /// `RenderProjectionContract(imageWidth:imageHeight:)`.
    pub fn from_rig_dimensions(image_width: i64, image_height: i64) -> Projection {
        let w = (if image_width > 0 { image_width } else { 0 }) as f32;
        let h = (if image_height > 0 { image_height } else { 0 }) as f32;
        Projection::from_image_size([w, h])
    }

    /// Projection fields as computed from a `RenderProjectionContract`'s
    /// current `imageSize` (no extra sanitizing).
    pub fn from_image_size(image_size: V2) -> Projection {
        Projection {
            image_size,
            center: mul2(image_size, 0.5),
            camera_distance: image_size[1] * CAMERA_DISTANCE_HEIGHT_MULTIPLIER,
            depth_range: smax(image_size[0], image_size[1]) * DEPTH_RANGE_MAX_DIMENSION_MULTIPLIER,
        }
    }

    pub fn z_bias(&self, draw_order_index: usize) -> f32 {
        (if draw_order_index > 0 { draw_order_index } else { 0 }) as f32 * DRAW_ORDER_BIAS_STEP
    }

    /// `RenderProjectionContract.project(_:zBias:)`.
    pub fn project(&self, vertex: V3, z_bias: f32) -> V3 {
        if !(self.camera_distance > 0.0) || !(self.depth_range > 0.0) {
            return [vertex[0], vertex[1], 0.5];
        }
        let denominator = smax(MINIMUM_CAMERA_DENOMINATOR, self.camera_distance - vertex[2]);
        let perspective = self.camera_distance / denominator;
        let projected = [
            self.center[0] + (vertex[0] - self.center[0]) * perspective,
            self.center[1] + (vertex[1] - self.center[1]) * perspective,
        ];
        let depth = smin(smax(0.5 - vertex[2] / self.depth_range - z_bias, 0.0), 1.0);
        [projected[0], projected[1], depth]
    }
}

/// `SurfacePatch.init` validation: returns the anchor center when the Swift
/// initializer guard would succeed, or `None` when it would return nil.
pub fn patch_center<'a, F>(pose: &Pose, projection: &Projection, lookup: F) -> Option<V2>
where
    F: FnMut(&str) -> Option<V3Slice<'a>>,
{
    if !pose.grip.uses_patch() {
        return None;
    }
    let center = anchor(&pose.grip, projection, lookup)?;
    if !center[0].is_finite() || !center[1].is_finite() || !(projection.camera_distance > 0.0) {
        return None;
    }
    Some(center)
}

/// Anchor of a grip on its part's displayed triangle, in image space.
pub fn anchor<'a, F>(grip: &Grip, projection: &Projection, mut lookup: F) -> Option<V2>
where
    F: FnMut(&str) -> Option<V3Slice<'a>>,
{
    let points = lookup(&grip.part_id)?;
    let mut result = [0.0f32, 0.0f32];
    for i in 0..3 {
        let index = grip.triangle[i];
        if index < 0 || index as usize >= points.count() {
            return None;
        }
        let at = index as usize * 3;
        let raw = points.as_slice();
        let p = projection.project([raw[at], raw[at + 1], raw[at + 2]], 0.0);
        let w = grip.weights[i];
        result[0] = result[0] + p[0] * w;
        result[1] = result[1] + p[1] * w;
    }
    Some(result)
}

#[derive(Clone, Debug, PartialEq)]
pub struct PatchMesh {
    pub positions: Vec<V3>,
    pub uvs: Vec<V2>,
    pub indices: Vec<u32>,
    pub light: Vec<f32>,
}

#[derive(Clone, Copy)]
pub struct Patch<'a> {
    pub center: V2,
    pub radius: f32,
    pub pose: &'a Pose,
    pub projection: Projection,
}

impl<'a> Patch<'a> {
    pub fn affects(&self, part_id: &str) -> bool {
        part_id == self.pose.grip.part_id
    }

    /// Normalized distances. The zero slope at the rim keeps the surrounding
    /// mesh pinned. The tail starts below the pinch, leaving the held point fixed.
    pub fn motion(&self, p: V2) -> V2 {
        let r2 = length_squared2(p);
        if !(r2 < 1.0) {
            return [0.0, 0.0];
        }
        let a = 1.0 - r2;
        let motion = self.pose.translation;
        let lateral = (p[1] * motion[0] - p[0] * motion[1]) / smax(0.04, length2(motion));
        let taper = 1.0 - 0.94 * self.pose.grip.edge * ((lateral * lateral + 0.0036).sqrt() - 0.06);
        let weight = a * a * a;
        let gather = mul2(p, self.pose.depth * 0.87);
        let tail = smax(0.0, p[1]);
        let sag = mul2(self.pose.drape, tail * tail * 6.0 * a * a);
        let mut moved = mul2(sub2(mul2(motion, taper), gather), weight);
        moved[0] = moved[0] + sag[0];
        moved[1] = moved[1] + sag[1];
        moved
    }

    pub fn unproject(&self, point: V2) -> V2 {
        let q = [
            (point[0] - self.center[0]) / self.radius,
            (point[1] - self.center[1]) / self.radius,
        ];
        let mut x = q;
        for _ in 0..14 {
            let motion = self.motion(x);
            x = [q[0] - motion[0], q[1] - motion[1]];
        }
        [
            self.center[0] + x[0] * self.radius,
            self.center[1] + x[1] * self.radius,
        ]
    }

    /// A raised, gathered cone. Folds turn with tension, and bend with the
    /// lagging mass below the pinch. Normals modulate the original art gently.
    pub fn height(&self, p: V2) -> f32 {
        let r2 = length_squared2(p);
        if !(r2 < 1.0) {
            return 0.0;
        }
        let r = r2.sqrt();
        let a = 1.0 - r2;
        let falloff = a * a * a;
        let slope = (r2 + 0.0064).sqrt() - 0.08;
        if self.pose.grip.response != Response::Fabric {
            return self.pose.depth * falloff;
        }
        let angle = p[1].atan2(p[0] - self.pose.drape[0] * smax(0.0, p[1]));
        let folds = sin(6.0 * angle + 1.4 * r + self.pose.translation[0] * 2.0)
            + 0.44 * cos(9.0 * angle - r);
        let ripples = (0.25 + 0.15 * smax(0.0, p[1])) * r2 * folds / (0.18 + r);
        self.pose.depth * falloff * (1.0 / (1.0 + 2.3 * slope) + ripples)
    }

    pub fn shade(&self, p: V2) -> f32 {
        let dx = [0.022f32, 0.0];
        let dy = [0.0f32, 0.022];
        let gx = (self.height(add2(p, dx)) - self.height(sub2(p, dx))) / 0.044;
        let gy = (self.height(add2(p, dy)) - self.height(sub2(p, dy))) / 0.044;
        let lit = (0.20 * gx + 0.29 * gy + 0.23) / (1.0 + gx * gx + gy * gy).sqrt();
        let tip = 0.22 * self.pose.depth * exp(-length_squared2(p) * 64.0);
        smax(0.68, smin(1.21, 0.77 + lit + tip))
    }

    fn score(xy: &[V2], a: usize, b: usize) -> f32 {
        let d2 = distance_squared2(xy[a], xy[b]);
        if !(d2 > 0.0064) {
            return 0.0;
        }
        let sum = add2(xy[a], xy[b]);
        let mid2 = length_squared2(mul2(sum, 0.5));
        if !(mid2 < 2.0 + d2 * 0.5) {
            return 0.0;
        }
        let spacing: f32 = if mid2 < 0.18 {
            0.08
        } else if mid2 < 0.64 {
            0.115
        } else {
            0.175
        };
        if d2 > spacing * spacing {
            d2
        } else {
            0.0
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn refine(
        xy: &mut Vec<V2>,
        z: &mut Vec<f32>,
        uv: &mut Vec<V2>,
        edges: &mut HashMap<u64, usize>,
        triangles: &mut Vec<u32>,
        limit: usize,
        a: usize,
        b: usize,
        c: usize,
        level: usize,
    ) -> Result<(), SurfaceBlobError> {
        let ab = Self::score(xy, a, b);
        let bc = Self::score(xy, b, c);
        let ca = Self::score(xy, c, a);
        let longest = smax(smax(ab, bc), ca);
        if longest > 0.0 && level < 24 && xy.len() < limit {
            let (i, j, k) = if longest == ab {
                (a, b, c)
            } else if longest == bc {
                (b, c, a)
            } else {
                (c, a, b)
            };
            let lo = if i < j { i } else { j };
            let hi = if i > j { i } else { j };
            let key = ((lo as u64) << 32) | (hi as u64);
            let m = if let Some(&existing) = edges.get(&key) {
                existing
            } else {
                let m = xy.len();
                edges.insert(key, m);
                let mid = mul2(add2(xy[i], xy[j]), 0.5);
                xy.push(mid);
                z.push((z[i] + z[j]) * 0.5);
                let mid_uv = mul2(add2(uv[i], uv[j]), 0.5);
                uv.push(mid_uv);
                m
            };
            Self::refine(xy, z, uv, edges, triangles, limit, i, m, k, level + 1)?;
            Self::refine(xy, z, uv, edges, triangles, limit, m, j, k, level + 1)?;
        } else {
            triangles.try_reserve(3).map_err(|_| SurfaceBlobError::OutOfMemory)?;
            triangles.push(a as u32);
            triangles.push(b as u32);
            triangles.push(c as u32);
        }
        Ok(())
    }

    /// Refine long edges just around the hand. Shared midpoint indices and
    /// an edge-only split criterion avoid cracks at changes of resolution.
    /// Work is bounded even for unusual, overlapping user meshes.
    pub fn deform(
        &self,
        vertices: &[V3],
        part_id: &str,
        uvs: &[V2],
        indices: &[u32],
    ) -> Result<Option<PatchMesh>, SurfaceBlobError> {
        if !self.affects(part_id) {
            return Ok(None);
        }
        if vertices.is_empty() || vertices.len() != uvs.len() {
            return Ok(None);
        }
        let mut xy: Vec<V2> = Vec::new();
        let mut z: Vec<f32> = Vec::new();
        xy.try_reserve_exact(vertices.len() + 8192).map_err(|_| SurfaceBlobError::OutOfMemory)?;
        z.try_reserve_exact(vertices.len() + 8192).map_err(|_| SurfaceBlobError::OutOfMemory)?;
        let mut lo = [f32::INFINITY, f32::INFINITY];
        let mut hi = [-lo[0], -lo[1]];
        for v in vertices {
            let projected = self.projection.project(*v, 0.0);
            let p = [
                (projected[0] - self.center[0]) / self.radius,
                (projected[1] - self.center[1]) / self.radius,
            ];
            if !p[0].is_finite() || !p[1].is_finite() || !v[2].is_finite() {
                return Ok(None);
            }
            xy.push(p);
            z.push(v[2]);
            lo = [smin(lo[0], p[0]), smin(lo[1], p[1])];
            hi = [smax(hi[0], p[0]), smax(hi[1], p[1])];
        }
        if !(smax(lo[0], lo[1]) < 1.0) || !(smin(hi[0], hi[1]) > -1.0) {
            return Ok(None);
        }
        let mut uv: Vec<V2> = Vec::new();
        uv.try_reserve_exact(vertices.len() + 8192).map_err(|_| SurfaceBlobError::OutOfMemory)?;
        uv.extend_from_slice(uvs);
        let mut edges: HashMap<u64, usize> = HashMap::new();
        edges.try_reserve(8192).map_err(|_| SurfaceBlobError::OutOfMemory)?;
        let mut triangles: Vec<u32> = Vec::new();
        let input_triangles = indices.len() / 3;
        triangles
            .try_reserve_exact(input_triangles + 8192)
            .map_err(|_| SurfaceBlobError::OutOfMemory)?;
        let limit = vertices.len() + 8192;
        let mut t = 2usize;
        while t < indices.len() {
            let a = indices[t - 2] as usize;
            let b = indices[t - 1] as usize;
            let c = indices[t] as usize;
            if a >= vertices.len() || b >= vertices.len() || c >= vertices.len() {
                return Ok(None);
            }
            Self::refine(&mut xy, &mut z, &mut uv, &mut edges, &mut triangles, limit, a, b, c, 0)?;
            t += 3;
        }
        if triangles.is_empty() || xy.len() >= limit {
            return Ok(None);
        }
        let mut positions: Vec<V3> = Vec::new();
        positions.try_reserve_exact(vertices.len() + 8192).map_err(|_| SurfaceBlobError::OutOfMemory)?;
        positions.extend_from_slice(vertices);
        let mut light: Vec<f32> = Vec::new();
        light.try_reserve_exact(xy.len()).map_err(|_| SurfaceBlobError::OutOfMemory)?;
        light.resize(xy.len(), 1.0);
        for i in 0..xy.len() {
            let p = xy[i];
            let inside = length_squared2(p) < 1.0;
            if !inside && i < vertices.len() {
                continue;
            }
            let m = self.motion(p);
            let scaled = mul2([p[0] + m[0], p[1] + m[1]], self.radius);
            let target = [self.center[0] + scaled[0], self.center[1] + scaled[1]];
            let depth = z[i] + self.height(p) * self.radius;
            let distance = self.projection.camera_distance;
            let factor = smax(MINIMUM_CAMERA_DENOMINATOR, distance - depth) / distance;
            let world = [
                self.projection.center[0] + (target[0] - self.projection.center[0]) * factor,
                self.projection.center[1] + (target[1] - self.projection.center[1]) * factor,
            ];
            let vertex = [world[0], world[1], depth];
            if i < vertices.len() {
                positions[i] = vertex;
            } else {
                positions.push(vertex);
            }
            if inside {
                light[i] = self.shade(p);
            }
        }
        Ok(Some(PatchMesh { positions, uvs: uv, indices: triangles, light }))
    }
}
