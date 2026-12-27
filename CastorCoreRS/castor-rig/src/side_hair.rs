//! Ports of `SideHairRegion.subjectBlur`, `BackgroundDistance`,
//! `SideHairRegion.followWeight` and `SideHairRegion.clearBacking`.

use crate::depth::HeadProfile;
use crate::image::{alloc_filled, alloc_with_capacity, dmax, dmin, smax, smin, Bitmap, FloatPlane, Rect, V4};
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
pub fn subject_blur(
    source: &Bitmap,
    region: &Rect,
    radius: i64,
    mask: impl Fn(i64, i64) -> f32,
) -> Bitmap {
    let mut result = source.clone();
    let min_x = 0i64.max(region.min_x() as i64);
    let max_x = (source.width as i64).min(region.max_x().ceil() as i64);
    let min_y = 0i64.max(region.min_y() as i64);
    let max_y = (source.height as i64).min(region.max_y().ceil() as i64);
    if !(max_x > min_x && max_y > min_y && radius > 0) {
        return result;
    }
    let x0 = 0i64.max(min_x - radius);
    let x1 = (source.width as i64).min(max_x + radius);
    let y0 = 0i64.max(min_y - radius);
    let y1 = (source.height as i64).min(max_y + radius);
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

#[allow(dead_code)]
fn _use_helpers() {
    let _ = dmax(0.0, 0.0);
    let _ = dmin(0.0, 0.0);
}
