//! Ports of `BorderBackgroundSubjectMaskProvider.analysisMask` and
//! `SubjectMaskResampling.guidedUpsampled` (ArilsRigPortable/SubjectMask.swift).

use crate::image::{alloc_filled, alloc_with_capacity, smax, smin, Bitmap, FloatPlane};

#[inline(always)]
fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    // simd_dot and SIMD3.sum(): (x + y) + z
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline(always)]
fn sub3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// Flood-fills a near-uniform border colour; None when the border is busy
/// or the foreground coverage is implausible.
pub fn border_background_mask(bitmap: &Bitmap) -> Option<FloatPlane> {
    let (w, h) = (bitmap.width as i64, bitmap.height as i64);
    if w < 8 || h < 8 {
        return None;
    }
    let straight = |x: i64, y: i64| bitmap.straight_rgb(x, y, 0.98);
    let mut border: Vec<[f32; 3]> = alloc_with_capacity(((w + h) * 2) as usize);
    for x in 0..w {
        if let Some(c) = straight(x, 0) {
            border.push(c);
        }
        if let Some(c) = straight(x, h - 1) {
            border.push(c);
        }
    }
    if h > 2 {
        for y in 1..h - 1 {
            if let Some(c) = straight(0, y) {
                border.push(c);
            }
            if let Some(c) = straight(w - 1, y) {
                border.push(c);
            }
        }
    }
    if border.len() < 16 {
        return None;
    }
    let n = border.len() as f32;
    let mut sum = [0f32; 3];
    for c in &border {
        sum = [sum[0] + c[0], sum[1] + c[1], sum[2] + c[2]];
    }
    let mean = [sum[0] / n, sum[1] / n, sum[2] / n];
    let mut variance_sum = 0f32;
    for c in &border {
        let d = sub3(*c, mean);
        variance_sum += dot3(d, d);
    }
    let variance = variance_sum / n;
    let deviation = smax(0.0, variance).sqrt();
    if !(deviation <= 0.10) {
        return None;
    }
    let threshold = smin(0.18, smax(0.055, 0.055 + deviation * 2.5));

    let total = (w * h) as usize;
    let mut is_background = alloc_filled(total, false);
    let mut queue: Vec<usize> = alloc_with_capacity(total / 2);
    let is_background_color = |x: i64, y: i64| match straight(x, y) {
        Some(c) => {
            let d = sub3(c, mean);
            dot3(d, d).sqrt() <= threshold
        }
        None => false,
    };
    let enqueue = |x: i64, y: i64, is_background: &mut Vec<bool>, queue: &mut Vec<usize>| {
        if x < 0 || x >= w || y < 0 || y >= h {
            return;
        }
        let index = (y * w + x) as usize;
        if is_background[index] || !is_background_color(x, y) {
            return;
        }
        is_background[index] = true;
        queue.push(index);
    };
    for x in 0..w {
        enqueue(x, 0, &mut is_background, &mut queue);
        enqueue(x, h - 1, &mut is_background, &mut queue);
    }
    for y in 0..h {
        enqueue(0, y, &mut is_background, &mut queue);
        enqueue(w - 1, y, &mut is_background, &mut queue);
    }
    let mut cursor = 0;
    while cursor < queue.len() {
        let index = queue[cursor] as i64;
        cursor += 1;
        let (x, y) = (index % w, index / w);
        enqueue(x - 1, y, &mut is_background, &mut queue);
        enqueue(x + 1, y, &mut is_background, &mut queue);
        enqueue(x, y - 1, &mut is_background, &mut queue);
        enqueue(x, y + 1, &mut is_background, &mut queue);
    }
    let mut result = FloatPlane::filled(w as usize, h as usize, 0.0);
    let mut foreground = 0usize;
    for (i, background) in is_background.iter().enumerate() {
        if !background {
            result.values[i] = 1.0;
            foreground += 1;
        }
    }
    let coverage = foreground as f32 / total.max(1) as f32;
    if !(coverage >= 0.02 && coverage <= 0.90) {
        return None;
    }
    Some(result)
}

/// Edge-aware upsampling of a low-resolution mask to the full guide size.
pub fn guided_upsampled(source: &FloatPlane, low: &Bitmap, full: &Bitmap) -> FloatPlane {
    let (width, height) = (full.width, full.height);
    if width == 0 || height == 0 || source.width == 0 || source.height == 0 {
        return FloatPlane::filled(0, 0, 0.0);
    }
    if source.width == width && source.height == height {
        return source.clone();
    }
    if low.width != source.width || low.height != source.height {
        return source.resized(width, height);
    }
    let mut result = source.resized(width, height);
    let radius: i64 = 2;
    let spatial_sigma: f32 = 1.15;
    let inverse_spatial_variance = 1.0 / (2.0 * spatial_sigma * spatial_sigma);
    let range_sigma: f32 = 0.12;
    let inverse_range_variance = 1.0 / (2.0 * range_sigma * range_sigma);
    let (sw, sh) = (source.width as i64, source.height as i64);
    let mut support = FloatPlane::filled(source.width, source.height, 0.0);
    for y in 0..sh {
        for x in 0..sw {
            let mut minimum = source.get(x, y);
            let mut maximum = minimum;
            for oy in -radius..=radius {
                let sy = (y + oy).max(0).min(sh - 1);
                for ox in -radius..=radius {
                    let sx = (x + ox).max(0).min(sw - 1);
                    let value = source.get(sx, sy);
                    minimum = smin(minimum, value);
                    maximum = smax(maximum, value);
                }
            }
            if maximum - minimum > 0.001 {
                support.set(x, y, 1.0);
            }
        }
    }
    let straight = |b: &Bitmap, x: i64, y: i64| b.straight_rgb(x, y, 0.001).unwrap_or([0.0; 3]);
    for y in 0..height as i64 {
        let v = if height > 1 { y as f32 / (height - 1) as f32 } else { 0.0 };
        let low_y = v * (sh - 1) as f32;
        let center_y = low_y.round() as i64;
        for x in 0..width as i64 {
            let baseline = result.get(x, y);
            let u = if width > 1 { x as f32 / (width - 1) as f32 } else { 0.0 };
            let low_x = u * (sw - 1) as f32;
            let center_x = low_x.round() as i64;
            if baseline <= 0.001 || baseline >= 0.999 {
                if !(support.get(center_x, center_y) > 0.0) {
                    continue;
                }
            }
            let target = straight(full, x, y);
            let mut weighted_mask = 0f32;
            let mut total_weight = 0f32;
            for oy in -radius..=radius {
                let sy = (center_y + oy).max(0).min(sh - 1);
                for ox in -radius..=radius {
                    let sx = (center_x + ox).max(0).min(sw - 1);
                    let dx = sx as f32 - low_x;
                    let dy = sy as f32 - low_y;
                    let spatial = (-(dx * dx + dy * dy) * inverse_spatial_variance).exp();
                    let delta = sub3(straight(low, sx, sy), target);
                    let range = (-dot3(delta, delta) * inverse_range_variance).exp();
                    let weight = spatial * range;
                    weighted_mask += source.get(sx, sy) * weight;
                    total_weight += weight;
                }
            }
            if total_weight > 0.000_001 {
                result.set(x, y, smin(smax(weighted_mask / total_weight, 0.0), 1.0));
            }
        }
    }
    result
}
