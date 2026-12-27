//! Port of `ClothGrip.grab` / `offset` / `isPullable`
//! (ArilsPlayer/Model/ClothGrip.swift).

use crate::math::{distance2, mul2, smax, sub2, V2};
use crate::rig::{ClothPinch, Op};
use crate::surface_rig::{SurfaceBlobError, SurfacePart, SurfaceRig};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClothGrip {
    pub part_index: usize,
    pub grab: usize,
    pub grab_y: usize,
    pub pull: usize,
    pub pull_x: usize,
    pub pull_y: usize,
    pub grab_value: V2,
    pub start: V2,
    pub reach: V2,
}

impl ClothGrip {
    pub fn offset(&self, point: V2) -> V2 {
        let d = sub2(point, self.start);
        [
            d[0] / smax(self.reach[0], 1.0),
            d[1] / smax(self.reach[1], 1.0),
        ]
    }
}

pub fn pinch(part: &SurfacePart) -> Option<&ClothPinch> {
    for op in &part.ops {
        if let Op::ClothPinch(pinch) = op {
            return Some(pinch);
        }
    }
    None
}

pub fn is_pullable(part: &SurfacePart) -> bool {
    pinch(part).is_some()
}

/// The pullable piece under `point` (picture pixels), the nearest the
/// viewer first, or nil. `covers` says whether the part's own picture shows
/// at the point (its texture's alpha at rest).
pub fn grab<F>(rig: &SurfaceRig, point: V2, mut covers: F) -> Result<Option<ClothGrip>, SurfaceBlobError>
where
    F: FnMut(usize, V2) -> bool,
{
    if !point[0].is_finite() || !point[1].is_finite() {
        return Ok(None);
    }
    let mut order: Vec<usize> = Vec::new();
    order.try_reserve_exact(rig.parts.len()).map_err(|_| SurfaceBlobError::OutOfMemory)?;
    order.extend(0..rig.parts.len());
    order.sort_by(|&a, &b| rig.parts[b].z_order.cmp(&rig.parts[a].z_order));
    for part_index in order {
        let part = &rig.parts[part_index];
        if !part.rect.contains(point[0] as f64, point[1] as f64) {
            continue;
        }
        let Some(pinch) = pinch(part) else { continue };
        if !covers(part_index, point) {
            continue;
        }
        if !(part.rect.width() > 0.0) || !(part.rect.height() > 0.0) {
            continue;
        }
        if part.mesh.vertices.is_empty() || pinch.freedom.len() < part.mesh.vertices.len() {
            continue;
        }
        let mut nearest: Vec<(f32, usize)> = Vec::new();
        nearest
            .try_reserve_exact(part.mesh.vertices.len())
            .map_err(|_| SurfaceBlobError::OutOfMemory)?;
        for (index, vertex) in part.mesh.vertices.iter().enumerate() {
            nearest.push((distance2(*vertex, point), index));
        }
        nearest.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        let mut weight: f32 = 0.0;
        let mut free: f32 = 0.0;
        for &(distance, index) in nearest.iter().take(4) {
            let w = 1.0 / smax(distance, 0.5);
            weight += w;
            free += w * pinch.freedom[index];
        }
        free /= smax(weight, 1e-6);
        if !(free > 0.15) {
            continue;
        }
        let scaled = mul2(pinch.reach, smax(free, 0.35));
        let reach = [smax(1.0, scaled[0]), smax(1.0, scaled[1])];
        let held = [
            (point[0] - part.rect.min_x() as f32) / part.rect.width() as f32,
            (point[1] - part.rect.min_y() as f32) / part.rect.height() as f32,
        ];
        return Ok(Some(ClothGrip {
            part_index,
            grab: pinch.held_x,
            grab_y: pinch.held_y,
            pull: pinch.pull,
            pull_x: pinch.lean_x,
            pull_y: pinch.lean_y,
            grab_value: held,
            start: point,
            reach,
        }));
    }
    Ok(None)
}
