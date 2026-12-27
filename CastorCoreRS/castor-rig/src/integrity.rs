//! Port of `RigIntegrityAnalyzer` (ArilsRigPortable/RigIntegrityMetrics.swift):
//! mesh inversions and coverage hole / ghost / unknown-exposure areas.

use crate::image::{alloc_filled, smax, smin, FloatPlane};

type V2 = [f32; 2];

/// One part in draw order. `evaluated` / `reference` None = absent from the dictionary.
pub struct IntegrityPart<'a> {
    pub uvs: &'a [V2],
    pub indices: &'a [u32],
    pub opacity: f32,
    pub evaluated: Option<&'a [V2]>,
    pub reference: Option<&'a [V2]>,
    pub alpha: Option<&'a FloatPlane>,
    pub unknown: Option<&'a FloatPlane>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Integrity {
    pub mesh_inversion_count: i64,
    pub hole_area: f32,
    pub ghost_area: f32,
    pub unknown_exposure: f32,
}

#[inline(always)]
fn signed_double_area(a: V2, b: V2, c: V2) -> f32 {
    let ab = [b[0] - a[0], b[1] - a[1]];
    let ac = [c[0] - a[0], c[1] - a[1]];
    ab[0] * ac[1] - ab[1] * ac[0]
}

fn canvas_dimensions(w: i64, h: i64, resolution: i64) -> (usize, usize) {
    if !(w > 0 && h > 0 && resolution > 0) {
        return (0, 0);
    }
    if w >= h {
        return (resolution as usize, 1i64.max((h as f32 / w as f32 * resolution as f32).round() as i64) as usize);
    }
    (1i64.max((w as f32 / h as f32 * resolution as f32).round() as i64) as usize, resolution as usize)
}

struct Canvas {
    accumulated: Vec<f32>,
    union: Vec<f32>,
    visible_unknown: Vec<f32>,
}

fn rasterize(parts: &[IntegrityPart], use_reference: bool, use_unknown: bool, image: (i64, i64), size: (usize, usize)) -> Canvas {
    let n = size.0 * size.1;
    let mut canvas = Canvas { accumulated: alloc_filled(n, 0.0), union: alloc_filled(n, 0.0), visible_unknown: alloc_filled(n, 0.0) };
    let scale = [size.0 as f32 / image.0.max(1) as f32, size.1 as f32 / image.1.max(1) as f32];
    for part in parts {
        let Some(vertices) = (if use_reference { part.reference } else { part.evaluated }) else { continue };
        let mut coverage = alloc_filled(n, 0f32);
        let mut unknown_cov = alloc_filled(n, 0f32);
        let unknown_plane = if use_unknown { part.unknown } else { None };
        let indices = part.indices;
        let usable = indices.len() - indices.len() % 3;
        let mut offset = 0;
        while offset < usable {
            let (i0, i1, i2) = (indices[offset] as usize, indices[offset + 1] as usize, indices[offset + 2] as usize);
            offset += 3;
            if !(i0 < vertices.len() && i1 < vertices.len() && i2 < vertices.len() && i0 < part.uvs.len() && i1 < part.uvs.len() && i2 < part.uvs.len()) {
                continue;
            }
            let p = [
                [vertices[i0][0] * scale[0], vertices[i0][1] * scale[1]],
                [vertices[i1][0] * scale[0], vertices[i1][1] * scale[1]],
                [vertices[i2][0] * scale[0], vertices[i2][1] * scale[1]],
            ];
            let uv = [part.uvs[i0], part.uvs[i1], part.uvs[i2]];
            let area = signed_double_area(p[0], p[1], p[2]);
            if !(area.abs() > 1e-7) {
                continue;
            }
            let min_x = 0i64.max(smin(p[0][0], smin(p[1][0], p[2][0])).floor() as i64);
            let max_x = (size.0 as i64 - 1).min(smax(p[0][0], smax(p[1][0], p[2][0])).ceil() as i64);
            let min_y = 0i64.max(smin(p[0][1], smin(p[1][1], p[2][1])).floor() as i64);
            let max_y = (size.1 as i64 - 1).min(smax(p[0][1], smax(p[1][1], p[2][1])).ceil() as i64);
            if !(min_x <= max_x && min_y <= max_y) {
                continue;
            }
            for y in min_y..=max_y {
                for x in min_x..=max_x {
                    let point = [x as f32 + 0.5, y as f32 + 0.5];
                    let w0 = signed_double_area(p[1], p[2], point) / area;
                    let w1 = signed_double_area(p[2], p[0], point) / area;
                    let w2 = 1.0 - w0 - w1;
                    let e: f32 = -1e-5;
                    if !(w0 >= e && w1 >= e && w2 >= e) {
                        continue;
                    }
                    let u = uv[0][0] * w0 + uv[1][0] * w1 + uv[2][0] * w2;
                    let v = uv[0][1] * w0 + uv[1][1] * w1 + uv[2][1] * w2;
                    let texture_alpha = part.alpha.map(|a| a.sample(u, v)).unwrap_or(1.0);
                    let alpha = smin(smax(texture_alpha * part.opacity, 0.0), 1.0);
                    if !(alpha > 0.0) {
                        continue;
                    }
                    let index = y as usize * size.0 + x as usize;
                    coverage[index] = smax(coverage[index], alpha);
                    if let Some(plane) = unknown_plane {
                        let unknown = smin(smax(plane.sample(u, v), 0.0), 1.0);
                        unknown_cov[index] = smax(unknown_cov[index], alpha * unknown);
                    }
                }
            }
        }
        for i in 0..n {
            let alpha = smin(smax(coverage[i], 0.0), 1.0);
            let unknown = smin(smax(unknown_cov[i], 0.0), alpha);
            canvas.accumulated[i] += alpha;
            canvas.union[i] = alpha + canvas.union[i] * (1.0 - alpha);
            canvas.visible_unknown[i] = unknown + canvas.visible_unknown[i] * (1.0 - alpha);
        }
    }
    canvas
}

/// `RigIntegrityAnalyzer.measure`; `parts` must be in draw order.
pub fn measure(parts: &[IntegrityPart], image_width: i64, image_height: i64, resolution: i64) -> Integrity {
    let size = canvas_dimensions(image_width, image_height, resolution);
    if size.0 == 0 || size.1 == 0 {
        return Integrity { mesh_inversion_count: 0, hole_area: 0.0, ghost_area: 0.0, unknown_exposure: 0.0 };
    }
    let reference = rasterize(parts, true, false, (image_width, image_height), size);
    let evaluated = rasterize(parts, false, true, (image_width, image_height), size);
    let pixel_count = (size.0 * size.1).max(1) as f32;
    let (mut hole, mut ghost, mut unknown) = (0f32, 0f32, 0f32);
    for i in 0..reference.union.len() {
        hole += smax(0.0, reference.union[i] - evaluated.union[i]);
        ghost += smax(0.0, evaluated.accumulated[i] - reference.accumulated[i]);
        unknown += evaluated.visible_unknown[i];
    }
    let mut inversions = 0i64;
    for part in parts {
        let (Some(e), Some(r)) = (part.evaluated, part.reference) else { continue };
        let usable = part.indices.len() - part.indices.len() % 3;
        let mut offset = 0;
        while offset < usable {
            let (i0, i1, i2) = (part.indices[offset] as usize, part.indices[offset + 1] as usize, part.indices[offset + 2] as usize);
            offset += 3;
            if !(i0 < e.len() && i1 < e.len() && i2 < e.len() && i0 < r.len() && i1 < r.len() && i2 < r.len()) {
                continue;
            }
            let rest = signed_double_area(r[i0], r[i1], r[i2]);
            let now = signed_double_area(e[i0], e[i1], e[i2]);
            let epsilon = smax(1e-6, rest.abs() * 1e-6);
            if rest.abs() > epsilon && rest * now < -epsilon * epsilon {
                inversions += 1;
            }
        }
    }
    Integrity { mesh_inversion_count: inversions, hole_area: hole / pixel_count, ghost_area: ghost / pixel_count, unknown_exposure: unknown / pixel_count }
}
