//! Ports of `SideHairRegion.subjectBlur`, `BackgroundDistance`,
//! `SideHairRegion.followWeight/detect/cut/blurredBacking/clearBacking` and
//! `HeadDisocclusionEnvelope.supported`.

use crate::depth::HeadProfile;
use crate::image::{alloc_copy, alloc_filled, alloc_with_capacity, dmax, smax, smin, Bitmap, BitmapRead, FloatPlane, Rect, V4};
use crate::layers::{Envelope, LayerPlan};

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

fn box_pass(values: &[V4], width: usize, height: usize, radius: i64) -> Vec<V4> {
    let (w, h, rad) = (width as i64, height as i64, radius);
    let mut horizontal = alloc_filled(width * height, [0.0f32; 4]);
    for y in 0..h {
        let mut sum = [0.0f32; 4];
        for x in 0..std::cmp::min(rad, w) {
            sum = add4(sum, values[y as usize * width + x as usize]);
        }
        for x in 0..w {
            if x + rad < w {
                sum = add4(sum, values[y as usize * width + (x + rad) as usize]);
            }
            if x - rad - 1 >= 0 {
                let v = values[y as usize * width + (x - rad - 1) as usize];
                sum = sub4(sum, v);
            }
            horizontal[y as usize * width + x as usize] = sum;
        }
    }
    let mut vertical = alloc_filled(width * height, [0.0f32; 4]);
    for x in 0..w {
        let mut sum = [0.0f32; 4];
        for y in 0..std::cmp::min(rad, h) {
            sum = add4(sum, horizontal[y as usize * width + x as usize]);
        }
        for y in 0..h {
            if y + rad < h {
                sum = add4(sum, horizontal[(y + rad) as usize * width + x as usize]);
            }
            if y - rad - 1 >= 0 {
                let v = horizontal[(y - rad - 1) as usize * width + x as usize];
                sum = sub4(sum, v);
            }
            vertical[y as usize * width + x as usize] = sum;
        }
    }
    vertical
}

/// `SideHairRegion.subjectBlur`.
pub fn subject_blur<S: BitmapRead + ?Sized>(
    source: &S,
    region: &Rect,
    radius: i64,
    mask: impl Fn(i64, i64) -> f32,
) -> Bitmap {
    let mut result = Bitmap {
        width: source.width(),
        height: source.height(),
        pixels: alloc_copy(source.pixels()),
    };
    let min_x = 0i64.max(region.min_x() as i64);
    let max_x = (source.width() as i64).min(region.max_x().ceil() as i64);
    let min_y = 0i64.max(region.min_y() as i64);
    let max_y = (source.height() as i64).min(region.max_y().ceil() as i64);
    if !(max_x > min_x && max_y > min_y && radius > 0) {
        return result;
    }
    let x0 = 0i64.max(min_x - radius);
    let x1 = (source.width() as i64).min(max_x + radius);
    let y0 = 0i64.max(min_y - radius);
    let y1 = (source.height() as i64).min(max_y + radius);
    let width = (x1 - x0) as usize;
    let height = (y1 - y0) as usize;
    let mut weighted = alloc_filled(width * height, [0.0f32; 4]);
    for y in 0..height as i64 {
        for x in 0..width as i64 {
            let sx = x0 + x;
            let sy = y0 + y;
            let pixel = source.rgba(sx, sy);
            let weight = smin(smax(mask(sx, sy), 0.0), 1.0) * if pixel[3] > 0.02 { 1.0 } else { 0.0 };
            if !(weight > 0.0) {
                continue;
            }
            weighted[y as usize * width + x as usize] = [
                (pixel[0] / pixel[3]) * weight,
                (pixel[1] / pixel[3]) * weight,
                (pixel[2] / pixel[3]) * weight,
                weight,
            ];
        }
    }
    let blurred = box_pass(&box_pass(&weighted, width, height, radius), width, height, radius);
    for y in (min_y - y0)..(max_y - y0) {
        for x in (min_x - x0)..(max_x - x0) {
            let sum = blurred[y as usize * width + x as usize];
            let color = if sum[3] > 0.001 {
                [sum[0] / sum[3], sum[1] / sum[3], sum[2] / sum[3], 1.0]
            } else {
                [0.0; 4]
            };
            result.set_rgba(x0 + x, y0 + y, color);
        }
    }
    result
}

/// `BackgroundDistance`: approximate chamfer distance to open background.
#[derive(Clone, Debug)]
pub struct BackgroundDistance {
    min_x: i64,
    min_y: i64,
    width: usize,
    height: usize,
    values: Vec<f32>,
}

fn relax(values: &mut [f32], width: usize, height: usize, x: i64, y: i64, dx: i64, dy: i64, cost: f32) {
    let nx = x + dx;
    let ny = y + dy;
    if nx < 0 || nx >= width as i64 || ny < 0 || ny >= height as i64 {
        return;
    }
    let candidate = values[ny as usize * width + nx as usize] + cost;
    let here = &mut values[y as usize * width + x as usize];
    if candidate < *here {
        *here = candidate;
    }
}

impl BackgroundDistance {
    pub fn new(rect: &Rect, mask: impl Fn(i64, i64) -> f32) -> Self {
        let min_x = rect.min_x() as i64;
        let min_y = rect.min_y() as i64;
        let width = std::cmp::max(0, rect.max_x() as i64 - min_x) as usize;
        let height = std::cmp::max(0, rect.max_y() as i64 - min_y) as usize;
        let far = (width + height) as f32 * 3.0;
        let count = width.checked_mul(height).expect("background distance size overflow");
        let mut values = alloc_filled(count, far);
        if width == 0 || height == 0 {
            return Self { min_x, min_y, width, height, values };
        }
        let mut queue: Vec<usize> = alloc_with_capacity(count);
        let mut clear = alloc_filled(count, false);
        for y in 0..height {
            for x in 0..width {
                clear[y * width + x] = mask(min_x + x as i64, min_y + y as i64) < 0.5;
            }
        }
        let gap = 3usize;
        let mut row_open = alloc_filled(count, false);
        for y in 0..height {
            for x in 0..width {
                let lo = x.saturating_sub(gap);
                let hi = std::cmp::min(width - 1, x + gap);
                row_open[y * width + x] = (lo..=hi).all(|xx| clear[y * width + xx]);
            }
        }
        let mut is_background = alloc_filled(count, false);
        for y in 0..height {
            for x in 0..width {
                let lo = y.saturating_sub(gap);
                let hi = std::cmp::min(height - 1, y + gap);
                if !(lo..=hi).all(|yy| row_open[yy * width + x]) {
                    continue;
                }
                is_background[y * width + x] = true;
                if x == 0 || y == 0 || x == width - 1 || y == height - 1 {
                    values[y * width + x] = 0.0;
                    queue.push(y * width + x);
                }
            }
        }
        let mut cursor = 0usize;
        while cursor < queue.len() {
            let index = queue[cursor];
            cursor += 1;
            let x = (index % width) as i64;
            let y = (index / width) as i64;
            for (dx, dy) in [(-1i64, 0i64), (1, 0), (0, -1), (0, 1)] {
                let nx = x + dx;
                let ny = y + dy;
                if nx < 0 || nx >= width as i64 || ny < 0 || ny >= height as i64 {
                    continue;
                }
                let next = ny as usize * width + nx as usize;
                if !is_background[next] || values[next] == 0.0 {
                    continue;
                }
                values[next] = 0.0;
                queue.push(next);
            }
        }
        for y in 0..height as i64 {
            for x in 0..width as i64 {
                relax(&mut values, width, height, x, y, -1, 0, 3.0);
                relax(&mut values, width, height, x, y, 0, -1, 3.0);
                relax(&mut values, width, height, x, y, -1, -1, 4.0);
                relax(&mut values, width, height, x, y, 1, -1, 4.0);
            }
        }
        for y in (0..height as i64).rev() {
            for x in (0..width as i64).rev() {
                relax(&mut values, width, height, x, y, 1, 0, 3.0);
                relax(&mut values, width, height, x, y, 0, 1, 3.0);
                relax(&mut values, width, height, x, y, 1, 1, 4.0);
                relax(&mut values, width, height, x, y, -1, 1, 4.0);
            }
        }
        for value in values.iter_mut() {
            *value /= 3.0;
        }
        Self { min_x, min_y, width, height, values }
    }

    pub fn get(&self, x: i64, y: i64) -> f32 {
        let lx = x - self.min_x;
        let ly = y - self.min_y;
        if lx < 0 || ly < 0 || lx as usize >= self.width || ly as usize >= self.height {
            return f32::INFINITY;
        }
        self.values[ly as usize * self.width + lx as usize]
    }
}

/// `SideHairRegion.followWeight(at:plan:)`.
pub fn follow_weight(point: (f32, f32), head: &Rect, mouth: &Rect) -> f32 {
    let reach = (head.width() * 0.4) as f32;
    let bottom_y = (head.max_y() + head.height() * 0.5) as f32;
    let vertical = 1.0 - smoothstep(mouth.max_y() as f32, bottom_y, point.1);
    let outside = smax(smax(head.min_x() as f32 - point.0, point.0 - head.max_x() as f32), 0.0);
    let horizontal = 1.0 - smoothstep(reach * 0.6, reach, outside);
    vertical * horizontal
}

/// The side hair region (only the fields clearBacking needs).
#[derive(Clone, Debug)]
pub struct SideHairRegion {
    pub rect: Rect,
    pub ownership: FloatPlane,
}

/// `SideHairRegion.clearBacking`.
pub fn clear_backing(
    body: &mut Bitmap,
    body_origin: (i64, i64),
    plan: &LayerPlan,
    mask: impl Fn(i64, i64) -> f32,
    head_moves: bool,
    side: Option<&SideHairRegion>,
    envelope: &Envelope,
) {
    let width = plan.image_width as f64;
    let height = plan.image_height as f64;
    let profile = HeadProfile::new(&plan.depth_plan());
    let image_rect = Rect { x: 0.0, y: 0.0, w: width, h: height };
    let eye_y = ((plan.eye_left.mid_y() + plan.eye_right.mid_y()) as f32) / 2.0;
    let reach = plan.head.width() * 0.4;
    let ghost = plan.head.inset(-reach, 0.0).intersection(&image_rect);
    if ghost.is_null() || ghost.is_empty() {
        return;
    }
    let distance_rect = ghost.inset(0.0, -plan.head.height() * 0.2).intersection(&image_rect);
    let background_distance = BackgroundDistance::new(&distance_rect, &mask);
    let pivot = (plan.head.mid_x() as f32, plan.neck_y() as f32);
    let base_reach = smax(envelope.horizontal_opaque_depth, envelope.vertical_opaque_depth);
    let min_x = ghost.min_x() as i64;
    let max_x = ghost.max_x() as i64;
    let min_y = ghost.min_y() as i64;
    let max_y = std::cmp::min(ghost.max_y() as i64, plan.neck_y() as i64);
    if !(max_y > min_y) {
        return;
    }
    let exposure = |follow: f32, distance: f32, motion: f32| -> f32 {
        if !(follow > 0.001) {
            return 0.0;
        }
        let travel = follow * motion;
        1.0 - smoothstep(travel * 0.7, travel, distance)
    };
    for source_y in min_y..max_y {
        let head_fade = if head_moves {
            1.0 - smoothstep(eye_y, plan.mouth.min_y() as f32, source_y as f32)
        } else {
            0.0
        };
        let side_fade = if side.is_none() {
            0.0
        } else {
            1.0 - smoothstep(plan.mouth.max_y() as f32, plan.neck_y() as f32, source_y as f32)
        };
        if !(head_fade > 0.0 || side_fade > 0.0) {
            continue;
        }
        for source_x in min_x..max_x {
            let x = source_x - body_origin.0;
            let y = source_y - body_origin.1;
            if x < 0 || y < 0 || x as usize >= body.width || y as usize >= body.height {
                continue;
            }
            if !(body.alpha(x, y) > 0.0) {
                continue;
            }
            let point = (source_x as f32 + 0.5, source_y as f32 + 0.5);
            let head_share = profile.ownership(source_x as f64, source_y as f64);
            let mut side_share = 0.0f32;
            let mut side_follow = 0.0f32;
            if let Some(side) = side {
                if side.rect.contains(source_x as f64, source_y as f64) {
                    side_share = side.ownership.get(
                        source_x - side.rect.min_x() as i64,
                        source_y - side.rect.min_y() as i64,
                    );
                    side_follow = side_share * follow_weight(point, &plan.head, &plan.mouth);
                }
            }
            if !((head_moves && head_share > 0.001) || side_follow > 0.001) {
                continue;
            }
            let offset = (point.0 - pivot.0, point.1 - pivot.1);
            let motion = base_reach + ((offset.0 * offset.0 + offset.1 * offset.1).sqrt() * 0.26);
            let distance = background_distance.get(source_x, source_y);
            let exposed = smax(
                if head_moves && head_share > 0.001 { head_fade * exposure(1.0, distance, motion) } else { 0.0 },
                side_fade * exposure(side_follow, distance, motion),
            );
            let uncovered = smax(0.0, (1.0 - head_share) - side_share);
            let keep = smax(uncovered, 1.0 - exposed);
            if keep < 0.999 {
                body.scale_alpha(x, y, keep);
            }
        }
    }
}

#[inline(always)]
fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline(always)]
fn length3(v: [f32; 3]) -> f32 {
    dot3(v, v).sqrt()
}

/// `SideHairRegion.reach(plan)`.
pub fn reach(plan: &LayerPlan) -> f64 {
    plan.head.width() * 0.4
}

/// `SideHairRegion.bottomY(plan)`.
fn bottom_y(plan: &LayerPlan) -> f64 {
    plan.neck_y() + plan.head.height() * 0.5
}

/// `BindingSynthesizer.recommendedHeadDepthCap(plan:)`.
fn recommended_head_depth_cap(plan: &LayerPlan) -> f32 {
    let head_width = plan.head.width() as f32;
    if !(head_width.is_finite() && head_width > 0.0) {
        return 0.0;
    }
    let eye_span = ((plan.eye_right.mid_x() - plan.eye_left.mid_x()) as f32).abs();
    let face_scale = if eye_span.is_finite() && eye_span > head_width * 0.15 {
        eye_span
    } else {
        head_width * 0.34
    };
    smin(head_width * 0.40, smax(head_width * 0.22, face_scale))
}

/// `HeadDisocclusionEnvelope.supported(plan:)`.
pub fn supported_envelope(plan: &LayerPlan) -> Envelope {
    let head_width = dmax(1.0, plan.head.width()) as f32;
    let head_height = dmax(1.0, plan.head.height()) as f32;
    let depth = recommended_head_depth_cap(plan);
    let maximum_yaw = 20.0f32;
    let maximum_pitch = 6.0f32;
    let yaw = maximum_yaw * castor_player::math::SWIFT_PI / 180.0;
    let pitch = maximum_pitch * castor_player::math::SWIFT_PI / 180.0;
    let strength = 0.5f32;
    let (sin_yaw, cos_yaw) = castor_player::math::sincos(yaw);
    let (sin_pitch, cos_pitch) = castor_player::math::sincos(pitch);
    let horizontal = (sin_yaw.abs() * depth + (1.0 - cos_yaw) * head_width * 0.5) * strength;
    let vertical = (sin_pitch.abs() * depth + (1.0 - cos_pitch) * head_height) * strength;
    let raster_margin = smin(4.0, head_width * 0.08);
    let safety = smin(9.0, smax(1.0, smax(raster_margin, head_width * 0.015)));
    let feather = smin(12.0, smax(1.0, smax(raster_margin, head_width * 0.02)));
    let horizontal_opaque_depth = horizontal + safety;
    let vertical_opaque_depth = vertical + safety;
    Envelope {
        horizontal_opaque_depth,
        vertical_opaque_depth,
        horizontal_extent: horizontal_opaque_depth + feather,
        vertical_extent: vertical_opaque_depth + feather,
    }
}

impl SideHairRegion {
    /// `SideHairRegion.detect(source:plan:mask:)`.
    pub fn detect(source: &Bitmap, plan: &LayerPlan, mask: impl Fn(i64, i64) -> f32) -> Option<SideHairRegion> {
        let head = plan.head;
        let reach = reach(plan);
        let min_x = 0i64.max((head.min_x() - reach).floor() as i64);
        let max_x = (source.width as i64).min((head.max_x() + reach).ceil() as i64);
        let min_y = 0i64.max(head.min_y().floor() as i64);
        let max_y = (source.height as i64).min(bottom_y(plan).ceil() as i64);
        let head_min_x = head.min_x().floor() as i64;
        let head_max_x = head.max_x().ceil() as i64;
        if !(max_x > min_x && max_y > min_y && (head_min_x > min_x || head_max_x < max_x)) {
            return None;
        }
        let width = (max_x - min_x) as usize;
        let height = (max_y - min_y) as usize;

        let color = |x: i64, y: i64| -> Option<[f32; 3]> {
            let pixel = source.rgba(x, y);
            if !(pixel[3] > 0.5 && mask(x, y) > 0.5) {
                return None;
            }
            Some([pixel[0] / pixel[3], pixel[1] / pixel[3], pixel[2] / pixel[3]])
        };

        let mut samples: Vec<[f32; 3]> = Vec::new();
        let crown_bottom = (head.min_y() + head.height() * 0.25) as i64;
        let mut y = min_y;
        while y < std::cmp::min(crown_bottom, source.height as i64) {
            let start_x = (head.min_x() + head.width() * 0.2) as i64;
            let end_x = (head.max_x() - head.width() * 0.2) as i64;
            let mut x = start_x;
            while x < end_x {
                if let Some(sample) = color(x, y) {
                    samples.push(sample);
                }
                x += 2;
            }
            y += 2;
        }
        if samples.len() < 8 {
            return None;
        }
        let mut mean = [0f32; 3];
        for s in &samples {
            mean = [mean[0] + s[0], mean[1] + s[1], mean[2] + s[2]];
        }
        let sample_count = samples.len() as f32;
        mean = [mean[0] / sample_count, mean[1] / sample_count, mean[2] / sample_count];
        let mut spread: Vec<f32> = samples
            .iter()
            .map(|s| length3([s[0] - mean[0], s[1] - mean[1], s[2] - mean[2]]))
            .collect();
        spread.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let tolerance = smin(0.35, smax(0.1, spread[spread.len() * 9 / 10] * 1.5));

        let mouth_y = plan.mouth.max_y() as i64;
        let head_profile = HeadProfile::new(&plan.depth_plan());
        let seam = head_profile.horizontal_feather.ceil() as i64 + 1;
        let is_candidate = |x: i64, y: i64| -> bool {
            if !(x < head_min_x + seam || x >= head_max_x - seam) {
                return false;
            }
            let Some(value) = color(x, y) else { return false };
            y < mouth_y || length3([value[0] - mean[0], value[1] - mean[1], value[2] - mean[2]]) <= tolerance
        };

        let mut owned = alloc_filled(width * height, false);
        let mut queue: Vec<(i64, i64)> = Vec::new();
        let seed_bottom = std::cmp::min(max_y, plan.neck_y() as i64);
        for y in min_y..seed_bottom {
            for x in [head_min_x, head_max_x - 1] {
                if x >= min_x && x < max_x && is_candidate(x, y) {
                    owned[(y - min_y) as usize * width + (x - min_x) as usize] = true;
                    queue.push((x, y));
                }
            }
        }
        let mut cursor = 0usize;
        while cursor < queue.len() {
            let (x, y) = queue[cursor];
            cursor += 1;
            for (nx, ny) in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)] {
                if nx >= min_x && nx < max_x && ny >= min_y && ny < max_y {
                    let index = (ny - min_y) as usize * width + (nx - min_x) as usize;
                    if owned[index] || !is_candidate(nx, ny) {
                        continue;
                    }
                    owned[index] = true;
                    queue.push((nx, ny));
                }
            }
        }
        if queue.len() <= 16 {
            return None;
        }

        let mut subject = alloc_filled(width * height, false);
        for sy in 0..height as i64 {
            for sx in 0..width as i64 {
                subject[sy as usize * width + sx as usize] = mask(min_x + sx, min_y + sy) > 0.5;
            }
        }
        let mut ownership = FloatPlane::filled(width, height, 0.0);
        let radius = 2i64;
        for y in 0..height as i64 {
            for x in 0..width as i64 {
                let mut sum = 0f32;
                let mut count = 0f32;
                for dy in -radius..=radius {
                    for dx in -radius..=radius {
                        let sx = x + dx;
                        let sy = y + dy;
                        if sx < 0 || sx >= width as i64 || sy < 0 || sy >= height as i64 {
                            continue;
                        }
                        let index = sy as usize * width + sx as usize;
                        if !(owned[index] || subject[index]) {
                            continue;
                        }
                        sum += if owned[index] { 1.0 } else { 0.0 };
                        count += 1.0;
                    }
                }
                if !(count > 0.0) {
                    continue;
                }
                let image_x = min_x + x;
                let point = (image_x as f32 + 0.5, (min_y + y) as f32 + 0.5);
                let reach_fade = smoothstep(0.0, 0.05, follow_weight(point, &plan.head, &plan.mouth));
                let head_share = head_profile.ownership(image_x as f64, (min_y + y) as f64);
                ownership.set(x, y, sum / count * reach_fade * (1.0 - head_share));
            }
        }
        Some(SideHairRegion {
            rect: Rect { x: min_x as f64, y: min_y as f64, w: width as f64, h: height as f64 },
            ownership,
        })
    }

    /// `SideHairRegion.blurredBacking`.
    pub fn blurred_backing(body: &Bitmap, region: &Rect, radius: i64) -> Bitmap {
        let mut result = body.clone();
        let min_x = 0i64.max(region.min_x() as i64);
        let max_x = (body.width as i64).min(region.max_x() as i64);
        let min_y = 0i64.max(region.min_y() as i64);
        let max_y = (body.height as i64).min(region.max_y() as i64);
        if !(max_x > min_x && max_y > min_y && radius > 0) {
            return result;
        }
        let width = (max_x - min_x) as usize;
        let height = (max_y - min_y) as usize;
        let mut horizontal = alloc_filled(width * height, [0.0f32; 4]);
        for y in 0..height {
            for x in 0..width {
                let mut sum = [0.0f32; 4];
                let mut count = 0f32;
                for dx in -radius..=radius {
                    let sx = min_x + x as i64 + dx;
                    if sx < 0 || sx >= body.width as i64 {
                        continue;
                    }
                    sum = add4(sum, body.rgba(sx, min_y + y as i64));
                    count += 1.0;
                }
                horizontal[y * width + x] = [
                    sum[0] / count,
                    sum[1] / count,
                    sum[2] / count,
                    sum[3] / count,
                ];
            }
        }
        for y in 0..height {
            for x in 0..width {
                let mut sum = [0.0f32; 4];
                let mut count = 0f32;
                for dy in -radius..=radius {
                    let sy = y as i64 + dy;
                    if sy < 0 || sy >= height as i64 {
                        continue;
                    }
                    sum = add4(sum, horizontal[sy as usize * width + x]);
                    count += 1.0;
                }
                let blurred = [sum[0] / count, sum[1] / count, sum[2] / count, sum[3] / count];
                let original = body.rgba(min_x + x as i64, min_y + y as i64);
                let alpha = original[3];
                let color = if blurred[3] > 0.001 {
                    let w = blurred[3];
                    [blurred[0] / w * alpha, blurred[1] / w * alpha, blurred[2] / w * alpha]
                } else {
                    [original[0], original[1], original[2]]
                };
                result.set_rgba(min_x + x as i64, min_y + y as i64, [color[0], color[1], color[2], alpha]);
            }
        }
        result
    }

    /// `SideHairRegion.cut(source:body:bodyOrigin:plan:)`.
    pub fn cut(
        &self,
        source: &Bitmap,
        body: &mut Bitmap,
        body_origin: (i64, i64),
        plan: &LayerPlan,
    ) -> Bitmap {
        let mut layer = source.cropped(&self.rect);
        let origin_x = self.rect.min_x() as i64;
        let origin_y = self.rect.min_y() as i64;
        for y in 0..layer.height as i64 {
            for x in 0..layer.width as i64 {
                let share = self.ownership.get(x, y);
                if share <= 0.001 {
                    layer.set_rgba(x, y, [0.0; 4]);
                } else if share < 1.0 {
                    layer.scale_alpha(x, y, share);
                }
            }
        }
        let backing_region = self.rect.offset(-(body_origin.0 as f64), -(body_origin.1 as f64));
        let radius = std::cmp::max(3, (plan.head.width() * 0.03) as i64);
        let blurred = Self::blurred_backing(body, &backing_region, radius);
        for y in 0..layer.height as i64 {
            for x in 0..layer.width as i64 {
                let body_x = origin_x + x - body_origin.0;
                let body_y = origin_y + y - body_origin.1;
                if !(self.ownership.get(x, y) > 0.001)
                    || body_x < 0
                    || body_y < 0
                    || body_x >= body.width as i64
                    || body_y >= body.height as i64
                {
                    continue;
                }
                let original = body.rgba(body_x, body_y);
                let front = layer.rgba(x, y);
                let denominator = smax(0.02, 1.0 - front[3]);
                let remainder = [
                    (original[0] - front[0]) / denominator,
                    (original[1] - front[1]) / denominator,
                    (original[2] - front[2]) / denominator,
                    (original[3] - front[3]) / denominator,
                ];
                let opaque = smoothstep(0.9, 0.98, front[3]);
                let blurred_pixel = blurred.rgba(body_x, body_y);
                let mut backing = [0f32; 4];
                for k in 0..4 {
                    backing[k] = remainder[k] + (blurred_pixel[k] - remainder[k]) * opaque;
                    backing[k] = smin(smax(backing[k], 0.0), 1.0);
                }
                body.set_rgba(body_x, body_y, backing);
            }
        }
        layer
    }
}
