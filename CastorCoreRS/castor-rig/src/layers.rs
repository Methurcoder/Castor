//! Ports of `LayerFactory.extract` / `occlusionRepairMask`, `EyeShape` and
//! `HeadRegionProfile.seamWeight` (ArilsRigPortable). The disocclusion
//! envelope (which depends on the binding's head depth) arrives precomputed.

use crate::depth::{HeadProfile, Plan};
use crate::hole_filler::{fill_hole, Region, Settings};
use crate::image::{alloc_copy, alloc_filled, alloc_with_capacity, dmax, dmin, smax, smin, Bitmap, BitmapRef, FloatPlaneRef, Rect, V4};
use crate::pupil::PupilSplit;
use crate::side_hair;

pub const HOLE_SETTINGS: Settings = Settings { working_max_dimension: 128, iterations: 170 };

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    if !(e1 > e0) {
        return if x < e0 { 0.0 } else { 1.0 };
    }
    let t = smin(smax((x - e0) / (e1 - e0), 0.0), 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline(always)]
fn add4(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}
#[inline(always)]
fn sub4(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}
#[inline(always)]
fn mul4(a: V4, s: f32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// Everything `LayerFactory` reads from a `PartPlan`.
#[derive(Clone, Debug)]
pub struct LayerPlan {
    pub image_width: usize,
    pub image_height: usize,
    pub subject: Rect,
    pub head: Rect,
    pub eye_left: Rect,
    pub eye_right: Rect,
    pub mouth: Rect,
    pub collar_height: f64,
    pub eye_left_landmarks: Vec<(f64, f64)>,
    pub eye_right_landmarks: Vec<(f64, f64)>,
    pub eye_left_hidden: bool,
    pub eye_right_hidden: bool,
}

impl LayerPlan {
    pub(crate) fn depth_plan(&self) -> Plan {
        Plan { head: self.head, eye_left: self.eye_left, eye_right: self.eye_right, mouth: self.mouth }
    }
    pub(crate) fn neck_y(&self) -> f64 {
        self.head.max_y()
    }
    fn neck_seam_rect(&self) -> Rect {
        let half = dmax(12.0, dmin(40.0, self.head.height() * 0.11));
        Rect { x: self.head.min_x(), y: self.neck_y() - half, w: self.head.width(), h: half * 2.0 }
            .intersection(&Rect { x: 0.0, y: 0.0, w: self.image_width as f64, h: self.image_height as f64 })
    }
}

/// `HeadDisocclusionEnvelope`'s derived distances.
#[derive(Clone, Copy, Debug)]
pub struct Envelope {
    pub horizontal_opaque_depth: f32,
    pub vertical_opaque_depth: f32,
    pub horizontal_extent: f32,
    pub vertical_extent: f32,
}

fn underpaint_weights(x: i64, y: i64, plan: &LayerPlan, envelope: &Envelope) -> (f32, f32) {
    let (px, py) = (x as f32, y as f32);
    let min_x = plan.head.min_x() as f32;
    let max_x = plan.head.max_x() as f32;
    let min_y = plan.head.min_y() as f32;
    let neck_y = plan.neck_y() as f32;
    if !(px >= min_x && px < max_x && py >= min_y && py < neck_y) {
        return (0.0, 0.0);
    }
    let head_width = smax(1.0, max_x - min_x);
    let edge_distance = smin(px - min_x, max_x - px);
    let side = if edge_distance <= envelope.horizontal_opaque_depth {
        1.0
    } else if edge_distance < envelope.horizontal_extent {
        1.0 - smoothstep(envelope.horizontal_opaque_depth, envelope.horizontal_extent, edge_distance)
    } else {
        0.0
    };
    let collar_height = smax(2.0, plan.collar_height as f32);
    let depth = neck_y - py;
    let half_width = smin(head_width * 0.34, smax(plan.mouth.width() as f32 * 1.35, head_width * 0.20));
    let horizontal_distance = (px - plan.head.mid_x() as f32).abs();
    let horizontal = smax(0.0, 1.0 - horizontal_distance / smax(1.0, half_width));
    let horizontal_fade = smoothstep(0.0, 0.28, horizontal);
    let original_height = collar_height * (0.60 + 0.40 * horizontal);
    let local_extent = smax(original_height, envelope.vertical_extent);
    let vertical = if depth <= local_extent { smoothstep(0.0, 0.35, 1.0 - depth / smax(1.0, local_extent)) } else { 0.0 };
    (horizontal_fade * vertical, side)
}

/// `HeadRegionProfile.seamWeight`.
fn seam_weight(profile: &HeadProfile, head: &Rect, x: f64, y: f64) -> f32 {
    let boundary = profile.lower_boundary_y(x) - profile.lower_feather * 0.45;
    let distance = (y - boundary).abs();
    let band = 1.0 - smoothstep((profile.lower_feather * 0.55) as f32, (profile.lower_feather * 2.8) as f32, distance as f32);
    let horizontal = if x >= head.min_x() && x < head.max_x() {
        let left = smoothstep(head.min_x() as f32, (head.min_x() + profile.horizontal_feather) as f32, x as f32);
        let right = 1.0 - smoothstep((head.max_x() - profile.horizontal_feather) as f32, head.max_x() as f32, x as f32);
        smin(left, right)
    } else {
        0.0
    };
    smin(smax(band * horizontal, 0.0), 1.0)
}

// -------------------------------------------------------------- EyeShape ---

#[derive(Clone, Debug)]
pub struct EyeShape {
    pub outline: Vec<(f64, f64)>,
    pub feather: f64,
}

impl EyeShape {
    pub fn from_landmarks(l: &[(f64, f64)]) -> Option<EyeShape> {
        if l.len() != 6 || !l.iter().all(|p| p.0.is_finite() && p.1.is_finite()) {
            return None;
        }
        let mut upper = alloc_copy(&l[0..3]);
        upper.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        let mut lower = alloc_copy(&l[3..6]);
        lower.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        let mut min_x = l[0].0;
        let mut max_x = l[0].0;
        for p in &l[1..] {
            if p.0 < min_x {
                min_x = p.0;
            }
            if max_x < p.0 {
                max_x = p.0;
            }
        }
        let width = max_x - min_x;
        if !(width > 2.0) {
            return None;
        }
        let top = 0.24 * width;
        let side = 0.18 * width;
        let bottom = 0.12 * width;
        let left_corner = ((upper[0].0 + lower[0].0) / 2.0 - side, (upper[0].1 + lower[0].1) / 2.0);
        let right_corner = ((upper[2].0 + lower[2].0) / 2.0 + side, (upper[2].1 + lower[2].1) / 2.0);
        let controls = [
            left_corner,
            (upper[0].0 - side * 0.4, upper[0].1 - top * 0.7),
            (upper[1].0, upper[1].1 - top),
            (upper[2].0 + side * 0.4, upper[2].1 - top * 0.7),
            right_corner,
            (lower[2].0 + side * 0.3, lower[2].1 + bottom * 0.7),
            (lower[1].0, lower[1].1 + bottom),
            (lower[0].0 - side * 0.3, lower[0].1 + bottom * 0.7),
        ];
        Some(EyeShape { outline: closed_catmull_rom(&controls, 10), feather: dmax(1.5, 0.08 * width) })
    }

    pub fn shape(landmarks: &[(f64, f64)], within: &Rect) -> Option<EyeShape> {
        let shape = Self::from_landmarks(landmarks)?;
        let slack = within.inset(-2.0, -2.0);
        shape.outline.iter().all(|p| slack.contains(p.0, p.1)).then_some(shape)
    }

    pub fn bounds(&self) -> Rect {
        let mut rect = Rect::null();
        for &(x, y) in &self.outline {
            rect = rect.union(&Rect { x, y, w: 0.0, h: 0.0 });
        }
        rect
    }

    pub fn signed_distance(&self, x: f64, y: f64) -> f64 {
        let mut nearest = f64::MAX;
        let mut inside = false;
        let n = self.outline.len();
        let mut j = n.wrapping_sub(1);
        for i in 0..n {
            let a = self.outline[j];
            let b = self.outline[i];
            if (b.1 > y) != (a.1 > y) && x < (a.0 - b.0) * (y - b.1) / (a.1 - b.1) + b.0 {
                inside = !inside;
            }
            let ab = (b.0 - a.0, b.1 - a.1);
            let length_squared = ab.0 * ab.0 + ab.1 * ab.1;
            let mut t = 0.0;
            if length_squared > 0.0 {
                t = dmin(dmax(((x - a.0) * ab.0 + (y - a.1) * ab.1) / length_squared, 0.0), 1.0);
            }
            let dx = x - (a.0 + ab.0 * t);
            let dy = y - (a.1 + ab.1 * t);
            nearest = dmin(nearest, dx * dx + dy * dy);
            j = i;
        }
        let distance = nearest.sqrt();
        if inside {
            distance
        } else {
            -distance
        }
    }

    pub fn coverage(&self, x: f64, y: f64) -> f32 {
        let d = self.signed_distance(x, y);
        let t = dmin(dmax((d + self.feather / 2.0) / self.feather, 0.0), 1.0) as f32;
        t * t * (3.0 - 2.0 * t)
    }

    pub fn hole_contains(&self, x: f64, y: f64) -> bool {
        self.signed_distance(x, y) >= self.feather / 2.0
    }
}

pub(crate) fn closed_catmull_rom(points: &[(f64, f64)], samples: usize) -> Vec<(f64, f64)> {
    let count = points.len();
    let mut result = alloc_with_capacity(count.checked_mul(samples).expect("outline size overflow"));
    for i in 0..count {
        let p0 = points[(i + count - 1) % count];
        let p1 = points[i];
        let p2 = points[(i + 1) % count];
        let p3 = points[(i + 2) % count];
        for step in 0..samples {
            let t = step as f64 / samples as f64;
            let t2 = t * t;
            let t3 = t2 * t;
            let blend = |a: f64, b: f64, c: f64, d: f64| {
                0.5 * (2.0 * b + (-a + c) * t + (2.0 * a - 5.0 * b + 4.0 * c - d) * t2 + (-a + 3.0 * b - 3.0 * c + d) * t3)
            };
            result.push((blend(p0.0, p1.0, p2.0, p3.0), blend(p0.1, p1.1, p2.1, p3.1)));
        }
    }
    result
}

/// `HoleFiller.fillHole(in:region:hole:)` with its CGRect bounds.
pub fn fill_hole_in_rect(bitmap: &mut Bitmap, region: &Rect, hole: impl Fn(usize, usize) -> bool) {
    let min_x = 0i64.max(region.min_x() as i64);
    let min_y = 0i64.max(region.min_y() as i64);
    let max_x = (bitmap.width as i64 - 1).min(region.max_x().ceil() as i64);
    let max_y = (bitmap.height as i64 - 1).min(region.max_y().ceil() as i64);
    if !(max_x > min_x && max_y > min_y) {
        return;
    }
    let (rw, rh) = ((max_x - min_x + 1) as usize, (max_y - min_y + 1) as usize);
    let mut mask = alloc_filled(rw.checked_mul(rh).expect("hole mask size overflow"), 0u8);
    for y in 0..rh {
        for x in 0..rw {
            if hole(x, y) {
                mask[y * rw + x] = 1;
            }
        }
    }
    let region = Region { min_x: min_x as usize, min_y: min_y as usize, max_x: max_x as usize, max_y: max_y as usize };
    let (w, h) = (bitmap.width, bitmap.height);
    let _ = fill_hole(&mut bitmap.pixels, w, h, region, &mask, HOLE_SETTINGS);
}

// ------------------------------------------------------------- extraction ---

pub struct ExtractedPupil {
    pub white: Bitmap,
    pub iris: Bitmap,
    pub travel: [f32; 2],
}

pub struct Extracted {
    pub body: Bitmap,
    pub neck_seam: Bitmap,
    pub head: Bitmap,
    pub eye_left: Bitmap,
    pub eye_right: Bitmap,
    pub mouth: Bitmap,
    pub mouth_cavity: Bitmap,
    pub eye_left_pupil: Option<ExtractedPupil>,
    pub eye_right_pupil: Option<ExtractedPupil>,
}

fn mask_value(mask: &FloatPlaneRef<'_>, width: usize, height: usize, sharpen: bool, x: i64, y: i64) -> f32 {
    if !(width > 1 && height > 1) {
        return 0.0;
    }
    let raw = if mask.width == width && mask.height == height {
        mask.get(x, y)
    } else {
        mask.sample(x as f32 / (width - 1) as f32, y as f32 / (height - 1) as f32)
    };
    if sharpen {
        smoothstep(0.55, 0.9, raw)
    } else {
        raw
    }
}

fn cap_alpha(bitmap: &mut Bitmap, x: i64, y: i64, mask: f32) {
    let current = bitmap.alpha(x, y);
    let target = smin(current, smin(smax(mask, 0.0), 1.0));
    if target <= 0.0 {
        bitmap.set_rgba(x, y, [0.0; 4]);
    } else if target < current && current > 0.0 {
        bitmap.scale_alpha(x, y, target / current);
    }
}

pub fn occlusion_repair_mask(source: &BitmapRef<'_>, subject_mask: &FloatPlaneRef<'_>, plan: &LayerPlan, sharpen: bool, envelope: &Envelope) -> Option<Bitmap> {
    if !(source.width > 1 && source.height > 1) {
        return None;
    }
    let profile = HeadProfile::new(&plan.depth_plan());
    let mut out = Bitmap::empty(source.width, source.height);
    let mut contains = false;
    for y in 0..source.height as i64 {
        for x in 0..source.width as i64 {
            let subject = mask_value(subject_mask, source.width, source.height, sharpen, x, y);
            let (collar, side) = underpaint_weights(x, y, plan, envelope);
            let ownership = profile.ownership(x as f64, y as f64);
            let repair = subject > 0.08 && ownership > 0.02 && smax(collar, side) > 0.02;
            out.set_rgba(x, y, if repair { [1.0; 4] } else { [0.0, 0.0, 0.0, 1.0] });
            contains = contains || repair;
        }
    }
    contains.then_some(out)
}

pub fn extract(
    source: &BitmapRef<'_>,
    subject_mask: &FloatPlaneRef<'_>,
    plan: &LayerPlan,
    sharpen: bool,
    inpainted: Option<&BitmapRef<'_>>,
    envelope: &Envelope,
) -> Extracted {
    let (width, height) = (source.width, source.height);
    let (width_i, height_i) = (width as i64, height as i64);
    let mv = |x: i64, y: i64| mask_value(subject_mask, width, height, sharpen, x, y);
    let neck_y = plan.neck_y() as i64;
    let profile = HeadProfile::new(&plan.depth_plan());
    let mut body = source.cropped(&plan.subject);
    let body_x = 0i64.max(plan.subject.min_x() as i64);
    let body_y = 0i64.max(plan.subject.min_y() as i64);

    let averaged = |rect: Rect, fallback: V4| -> V4 {
        let min_x = 0i64.max(rect.min_x() as i64);
        let min_y = 0i64.max(rect.min_y() as i64);
        let max_x = (width_i).min(rect.max_x().ceil() as i64);
        let max_y = (height_i).min(rect.max_y().ceil() as i64);
        if !(min_x < max_x && min_y < max_y) {
            return fallback;
        }
        let mut sum = [0f32; 4];
        let mut count = 0f32;
        for yy in min_y..max_y {
            for xx in min_x..max_x {
                if !(mv(xx, yy) > 0.3) {
                    continue;
                }
                let p = source.rgba(xx, yy);
                if !(p[3] > 0.02) {
                    continue;
                }
                sum = add4(sum, [p[0] / p[3], p[1] / p[3], p[2] / p[3], 1.0]);
                count += 1.0;
            }
        }
        if count > 0.0 {
            [sum[0] / count, sum[1] / count, sum[2] / count, sum[3] / count]
        } else {
            fallback
        }
    };
    let head = plan.head;
    let broad = averaged(
        Rect {
            x: head.mid_x() - head.width() * 0.28,
            y: plan.neck_y() - plan.collar_height,
            w: head.width() * 0.56,
            h: plan.collar_height * 2.5,
        },
        [0.5, 0.5, 0.5, 1.0],
    );
    let center = averaged(
        Rect {
            x: head.mid_x() - dmax(plan.mouth.width(), head.width() * 0.18),
            y: plan.neck_y(),
            w: dmax(plan.mouth.width() * 2.0, head.width() * 0.36),
            h: plan.collar_height * 1.5,
        },
        broad,
    );
    let side_width = dmax(4.0, head.width() * 0.16);
    let left_palette = averaged(Rect { x: head.min_x(), y: head.min_y(), w: side_width, h: head.height() }, broad);
    let right_palette = averaged(Rect { x: head.max_x() - side_width, y: head.min_y(), w: side_width, h: head.height() }, broad);
    let premultiplied = |c: V4, alpha: f32| -> V4 {
        let source_alpha = smax(0.001, c[3]);
        let safe = smin(smax(alpha, 0.0), 1.0);
        [c[0] / source_alpha * safe, c[1] / source_alpha * safe, c[2] / source_alpha * safe, safe]
    };

    let mut diffused_backing: Option<Bitmap> = None;
    let reach = head
        .inset(-head.width() * 0.2, -plan.collar_height)
        .intersection(&Rect { x: 0.0, y: 0.0, w: width as f64, h: height as f64 });
    if !reach.is_null() && !reach.is_empty() {
        let radius = std::cmp::max(4, (head.width() * 0.08) as i64);
        diffused_backing = Some(side_hair::subject_blur(source, &reach, radius, &mv));
    }

    for y in 0..body.height as i64 {
        let sy = body_y + y;
        for x in 0..body.width as i64 {
            let sx = body_x + x;
            let mask = mv(sx, sy);
            cap_alpha(&mut body, x, y, mask);
            if !(body.alpha(x, y) > 0.0) {
                continue;
            }
            let ownership = profile.ownership(sx as f64, sy as f64);
            if !(ownership > 0.001) {
                continue;
            }
            let original = body.rgba(x, y);
            let backing = smoothstep(0.01, 0.10, ownership);
            let (collar, side) = underpaint_weights(sx, sy, plan, envelope);
            let interior_backing = |alpha: f32| -> V4 {
                let t = ((sx as f64 - plan.head.min_x()) / dmax(1.0, plan.head.width())) as f32;
                let palette = add4(
                    left_palette,
                    mul4(sub4(right_palette, left_palette), smin(smax(t, 0.0), 1.0)),
                );
                let color = match &diffused_backing {
                    Some(b) => {
                        let d = b.rgba(sx, sy);
                        if d[3] > 0.05 { d } else { palette }
                    }
                    None => palette,
                };
                premultiplied(color, alpha)
            };
            if !(collar > 0.001 || side > 0.001) {
                let ib = interior_backing(original[3]);
                body.set_rgba(x, y, add4(original, mul4(sub4(ib, original), backing)));
                continue;
            }
            let below_y = (height_i - 1).min(neck_y + 1);
            let below_mask = mv(sx, below_y);
            let collar_support = if below_mask > 0.3 { below_mask } else { mask };
            let repair_alpha = smax(collar * collar_support, side * mask);
            if !(repair_alpha > 0.01) {
                let ib = interior_backing(original[3]);
                body.set_rgba(x, y, add4(original, mul4(sub4(ib, original), backing)));
                continue;
            }
            let side_palette = if sx < plan.head.mid_x() as i64 { left_palette } else { right_palette };
            let fallback_mix = collar / smax(0.001, collar + side);
            let fallback = add4(side_palette, mul4(sub4(center, side_palette), fallback_mix));
            let from_diffused = || match &diffused_backing {
                Some(d) => {
                    let c = d.rgba(sx, sy);
                    if c[3] > 0.05 { Some(c) } else { None }
                }
                None => None,
            };
            let generated = match inpainted {
                Some(i) if i.width == width && i.height == height => Some(i.rgba(sx, sy)),
                _ => from_diffused(),
            };
            let repaired = premultiplied(generated.unwrap_or(fallback), repair_alpha);
            let interior_share = (1.0 - repaired[3]) * (1.0 - smin(1.0, collar));
            let ib = interior_backing(original[3]);
            let backed = add4(repaired, mul4(ib, interior_share));
            body.set_rgba(x, y, add4(original, mul4(sub4(backed, original), backing)));
        }
    }

    side_hair::clear_backing(&mut body, (body_x, body_y), plan, &mv, true, None, envelope);

    let mut head_layer = source.cropped(&head);
    let head_x = 0i64.max(head.min_x() as i64);
    let head_y = 0i64.max(head.min_y() as i64);
    for y in 0..head_layer.height as i64 {
        let sy = head_y + y;
        for x in 0..head_layer.width as i64 {
            let sx = head_x + x;
            let ownership = profile.ownership(sx as f64, sy as f64);
            if ownership <= 0.001 {
                head_layer.set_rgba(x, y, [0.0; 4]);
                continue;
            }
            cap_alpha(&mut head_layer, x, y, mv(sx, sy));
            if ownership < 0.999 {
                head_layer.scale_alpha(x, y, ownership);
            }
        }
    }

    let seam_rect = plan.neck_seam_rect();
    let mut neck_seam = source.cropped(&seam_rect);
    let seam_x = 0i64.max(seam_rect.min_x() as i64);
    let seam_y = 0i64.max(seam_rect.min_y() as i64);
    for y in 0..neck_seam.height as i64 {
        let v = if neck_seam.height > 1 { y as f32 / (neck_seam.height - 1) as f32 } else { 0.0 };
        for x in 0..neck_seam.width as i64 {
            let u = if neck_seam.width > 1 { x as f32 / (neck_seam.width - 1) as f32 } else { 0.0 };
            let subject = mv(seam_x + x, seam_y + y);
            let band = seam_weight(&profile, &head, (seam_x + x) as f64, (seam_y + y) as f64);
            let edge_fade = smoothstep(0.0, 0.06, u) * smoothstep(0.0, 0.06, 1.0 - u) * smoothstep(0.0, 0.10, v) * smoothstep(0.0, 0.10, 1.0 - v);
            cap_alpha(&mut neck_seam, x, y, subject);
            let edge_factor = edge_fade * band;
            if edge_factor < 1.0 {
                neck_seam.scale_alpha(x, y, edge_factor);
            }
        }
    }

    let (hw, hh) = (head_layer.width, head_layer.height);
    let layer_bounds = Rect { x: 0.0, y: 0.0, w: hw as f64, h: hh as f64 };
    let inpaint_ellipse = |layer: &mut Bitmap, full: &Rect| {
        let rect = full.inset(full.width() * 0.075, full.height() * 0.075);
        let local = Rect { x: rect.min_x() - head_x as f64, y: rect.min_y() - head_y as f64, w: rect.width(), h: rect.height() };
        let context = local.inset(-local.width() * 0.4, -local.height() * 0.4).intersection(&layer_bounds);
        if context.is_null() || context.is_empty() {
            return;
        }
        let ox = (context.min_x() as i64) as f32;
        let oy = (context.min_y() as i64) as f32;
        let cx = local.mid_x() as f32 - ox;
        let cy = local.mid_y() as f32 - oy;
        let rx = local.width() as f32 / 2.0;
        let ry = local.height() as f32 / 2.0;
        if !(rx > 1.0 && ry > 1.0) {
            return;
        }
        fill_hole_in_rect(layer, &context, |x, y| {
            let dx = (x as f32 - cx) / rx;
            let dy = (y as f32 - cy) / ry;
            dx * dx + dy * dy <= 1.0
        });
    };
    let left_shape = EyeShape::shape(&plan.eye_left_landmarks, &plan.eye_left);
    let right_shape = EyeShape::shape(&plan.eye_right_landmarks, &plan.eye_right);
    let inpaint_eye = |layer: &mut Bitmap, rect: &Rect, shape: &Option<EyeShape>| {
        let Some(shape) = shape else {
            inpaint_ellipse(layer, rect);
            return;
        };
        let bounds = shape.bounds().offset(-(head_x as f64), -(head_y as f64));
        let context = bounds.inset(-bounds.width() * 0.4, -bounds.height() * 0.4).intersection(&layer_bounds);
        if context.is_null() || context.is_empty() {
            return;
        }
        let ox = (context.min_x() as i64) as f64 + head_x as f64;
        let oy = (context.min_y() as i64) as f64 + head_y as f64;
        fill_hole_in_rect(layer, &context, |x, y| shape.hole_contains(ox + x as f64 + 0.5, oy + y as f64 + 0.5));
    };
    if !plan.eye_left_hidden {
        inpaint_eye(&mut head_layer, &plan.eye_left, &left_shape);
    }
    if !plan.eye_right_hidden {
        inpaint_eye(&mut head_layer, &plan.eye_right, &right_shape);
    }
    inpaint_ellipse(&mut head_layer, &plan.mouth);

    let feature_layer = |rect: &Rect, feather: f32, shape: &Option<EyeShape>| -> Bitmap {
        let mut layer = source.cropped(rect);
        let ox = 0i64.max(rect.min_x() as i64);
        let oy = 0i64.max(rect.min_y() as i64);
        for y in 0..layer.height as i64 {
            let v = if layer.height > 1 { y as f32 / (layer.height - 1) as f32 } else { 0.0 };
            for x in 0..layer.width as i64 {
                let u = if layer.width > 1 { x as f32 / (layer.width - 1) as f32 } else { 0.0 };
                let mask = mv(ox + x, oy + y);
                let edge_fade = match shape {
                    Some(s) => s.coverage((ox + x) as f64 + 0.5, (oy + y) as f64 + 0.5),
                    None => smoothstep(0.0, feather, u) * smoothstep(0.0, feather, 1.0 - u) * smoothstep(0.0, feather, v) * smoothstep(0.0, feather, 1.0 - v),
                };
                cap_alpha(&mut layer, x, y, mask);
                if edge_fade < 1.0 {
                    layer.scale_alpha(x, y, edge_fade);
                }
            }
        }
        layer
    };

    let mouth_cavity_layer = || -> Bitmap {
        let rect = crate::plan::mouth_cavity_rect(&plan.mouth);
        let width = std::cmp::max(2, rect.width().ceil() as i64) as usize;
        let height = std::cmp::max(2, rect.height().ceil() as i64) as usize;
        let mut layer = Bitmap::empty(width, height);
        let throat = [0.10f32, 0.02, 0.035];
        let tongue = [0.52f32, 0.16, 0.18];
        for y in 0..height {
            for x in 0..width {
                let dx = (x as f32 + 0.5) / width as f32 * 2.0 - 1.0;
                let dy = (y as f32 + 0.5) / height as f32 * 2.0 - 1.0;
                let distance = (dx * dx + dy * dy).sqrt();
                let alpha = 0.96 * (1.0 - smoothstep(0.8, 1.0, distance));
                if !(alpha > 0.0) {
                    continue;
                }
                let tone_t = smoothstep(0.1, 0.9, dy);
                let tone = [
                    throat[0] + (tongue[0] - throat[0]) * tone_t,
                    throat[1] + (tongue[1] - throat[1]) * tone_t,
                    throat[2] + (tongue[2] - throat[2]) * tone_t,
                ];
                layer.set_rgba(x as i64, y as i64, [tone[0] * alpha, tone[1] * alpha, tone[2] * alpha, alpha]);
            }
        }
        layer
    };
    let eye_layer = |rect: &Rect, shape: &Option<EyeShape>, hidden: bool| -> Bitmap {
        let layer = feature_layer(rect, 0.16, shape);
        if hidden { Bitmap::empty(layer.width, layer.height) } else { layer }
    };
    let mut eye_left = eye_layer(&plan.eye_left, &left_shape, plan.eye_left_hidden);
    let mut eye_right = eye_layer(&plan.eye_right, &right_shape, plan.eye_right_hidden);

    let pupil = |layer: &Bitmap, rect: &Rect, landmarks: &[(f64, f64)], has_shape: bool, hidden: bool| -> Option<Option<PupilSplit>> {
        if hidden {
            return Some(None);
        }
        if !has_shape {
            return None;
        }
        let origin = (0i64.max(rect.min_x() as i64), 0i64.max(rect.min_y() as i64));
        match crate::pupil::split(layer, origin, landmarks) {
            Some(split) => Some(Some(split)),
            None => None,
        }
    };
    let left_result = pupil(&eye_left, &plan.eye_left, &plan.eye_left_landmarks, left_shape.is_some(), plan.eye_left_hidden);
    let right_result = pupil(&eye_right, &plan.eye_right, &plan.eye_right_landmarks, right_shape.is_some(), plan.eye_right_hidden);
    let mut eye_left_pupil: Option<ExtractedPupil> = None;
    let mut eye_right_pupil: Option<ExtractedPupil> = None;
    if let (Some(left), Some(right)) = (left_result, right_result) {
        if left.is_some() || right.is_some() {
            if let Some(split) = left {
                eye_left = split.overlay;
                eye_left_pupil = Some(ExtractedPupil { white: split.white, iris: split.iris, travel: split.travel });
            }
            if let Some(split) = right {
                eye_right = split.overlay;
                eye_right_pupil = Some(ExtractedPupil { white: split.white, iris: split.iris, travel: split.travel });
            }
        }
    }

    Extracted {
        body,
        neck_seam,
        head: head_layer,
        eye_left,
        eye_right,
        mouth: feature_layer(&plan.mouth, 0.2, &None),
        mouth_cavity: mouth_cavity_layer(),
        eye_left_pupil,
        eye_right_pupil,
    }
}
