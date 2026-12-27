//! Port of `PupilSplit.split`.

use crate::image::{alloc_filled, alloc_with_capacity, smax, smin, Bitmap, V4};
use crate::layers::{closed_catmull_rom, EyeShape};

pub struct PupilSplit {
    pub white: Bitmap,
    pub iris: Bitmap,
    pub overlay: Bitmap,
    pub travel: [f32; 2],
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

pub fn split(eye_layer: &Bitmap, origin: (i64, i64), landmarks: &[(f64, f64)]) -> Option<PupilSplit> {
    let (width, height) = (eye_layer.width, eye_layer.height);
    if landmarks.len() != 6
        || !landmarks.iter().all(|p| p.0.is_finite() && p.1.is_finite())
        || width < 8
        || height < 6
    {
        return None;
    }
    let mut local = [(0.0f64, 0.0f64); 6];
    for (i, p) in landmarks.iter().enumerate() {
        local[i] = (p.0 - origin.0 as f64, p.1 - origin.1 as f64);
    }
    let mut upper = [local[0], local[1], local[2]];
    upper.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    let mut lower = [local[3], local[4], local[5]];
    lower.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
    let controls = [upper[0], upper[1], upper[2], lower[0], lower[1], lower[2]];
    let outline = closed_catmull_rom(&controls, 8);
    let opening = EyeShape { outline, feather: 1.0 };

    let total = width.checked_mul(height).expect("pupil size overflow");
    let mut inside = alloc_filled(total, false);
    let mut opening_count = 0usize;
    for y in 0..height {
        for x in 0..width {
            if eye_layer.alpha(x as i64, y as i64) > 0.9
                && opening.signed_distance(x as f64 + 0.5, y as f64 + 0.5) > 0.0
            {
                inside[y * width + x] = true;
                opening_count += 1;
            }
        }
    }
    if opening_count < 24 {
        return None;
    }

    let mut luminance = alloc_filled(total, 0.0f32);
    let mut saturation = alloc_filled(total, 0.0f32);
    for y in 0..height {
        for x in 0..width {
            let i = y * width + x;
            luminance[i] = eye_layer.luminance(x as i64, y as i64);
            saturation[i] = eye_layer.saturation(x as i64, y as i64);
        }
    }
    let mut opening_luminance: Vec<f32> = alloc_with_capacity(opening_count);
    for (i, is_inside) in inside.iter().enumerate() {
        if *is_inside {
            opening_luminance.push(luminance[i]);
        }
    }
    opening_luminance.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let percentile = |p: f32| -> f32 {
        let index = std::cmp::min(
            opening_luminance.len() - 1,
            ((opening_luminance.len() - 1) as f32 * p) as usize,
        );
        opening_luminance[index]
    };

    let lash_luminance = smin(0.38, percentile(0.12) + 0.12);
    let mut lid = alloc_filled(total, false);
    let mut column_top = alloc_filled(width, -1i64);
    let mut column_bottom = alloc_filled(width, -1i64);
    for x in 0..width {
        let mut top: Option<i64> = None;
        let mut bottom = -1i64;
        for y in 0..height {
            if inside[y * width + x] {
                if top.is_none() {
                    top = Some(y as i64);
                }
                bottom = y as i64;
            }
        }
        let Some(top) = top else { continue };
        column_top[x] = top;
        column_bottom[x] = bottom;
        let span = bottom - top + 1;
        let top_cap = std::cmp::max(1i64, ((span as f32) * 0.25) as i64);
        let mut y = top;
        while y <= bottom
            && y - top < top_cap
            && (y - top < 1 || luminance[y as usize * width + x] < lash_luminance)
        {
            lid[y as usize * width + x] = true;
            y += 1;
        }
        let bottom_cap = std::cmp::max(1i64, ((span as f32) * 0.15) as i64);
        y = bottom;
        while y >= top
            && bottom - y < bottom_cap
            && (bottom - y < 1 || luminance[y as usize * width + x] < lash_luminance)
        {
            lid[y as usize * width + x] = true;
            y -= 1;
        }
    }

    let white_luminance = smax(0.62, percentile(0.92) - 0.18);
    let mut candidate = alloc_filled(total, false);
    let mut free = 0usize;
    for i in 0..total {
        if inside[i] && !lid[i] {
            free += 1;
            candidate[i] = luminance[i] >= white_luminance && saturation[i] <= 0.16;
        }
    }
    if free < 16 {
        return None;
    }
    let mut seed_left: Option<usize> = None;
    let mut seed_right: Option<usize> = None;
    for x in 0..width {
        if (0..height).any(|y| inside[y * width + x]) {
            if seed_left.is_none() {
                seed_left = Some(x);
            }
            seed_right = Some(x);
        }
    }
    let (Some(seed_left), Some(seed_right)) = (seed_left, seed_right) else { return None };
    let corner_reach = std::cmp::max(1, (seed_right - seed_left + 1) / 4);
    let mut white = alloc_filled(total, false);
    let mut stack: Vec<usize> = alloc_with_capacity(total);
    for i in 0..total {
        if candidate[i] {
            let x = i % width;
            if x < seed_left + corner_reach || x > seed_right - corner_reach {
                white[i] = true;
                stack.push(i);
            }
        }
    }
    while let Some(i) = stack.pop() {
        let x = (i % width) as i64;
        let y = (i / width) as i64;
        for (nx, ny) in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)] {
            if nx >= 0 && nx < width as i64 && ny >= 0 && ny < height as i64 {
                let n = ny as usize * width + nx as usize;
                if candidate[n] && !white[n] {
                    white[n] = true;
                    stack.push(n);
                }
            }
        }
    }

    let mut not_white = alloc_filled(width, 0usize);
    let mut free_count = alloc_filled(width, 0usize);
    for y in 0..height {
        for x in 0..width {
            let i = y * width + x;
            if !(inside[i] && !lid[i]) {
                continue;
            }
            free_count[x] += 1;
            if !white[i] {
                not_white[x] += 1;
            }
        }
    }
    let mut seed = 0usize;
    let mut best = not_white[0];
    for x in 1..width {
        if not_white[x] > best {
            best = not_white[x];
            seed = x;
        }
    }
    if !(not_white[seed] > 0) {
        return None;
    }
    let is_iris_column = |x: usize| -> bool {
        free_count[x] > 0 && (not_white[x] as f32) >= 0.45f32 * (free_count[x] as f32)
    };
    let mut first = seed;
    while first > 0 && is_iris_column(first - 1) {
        first -= 1;
    }
    let mut last = seed;
    while last < width - 1 && is_iris_column(last + 1) {
        last += 1;
    }
    let touches_iris = |x: usize| -> bool {
        free_count[x] > 0 && (not_white[x] as f32) >= 0.12f32 * (free_count[x] as f32)
    };
    let rim = std::cmp::max(2, (last - first + 1) * 12 / 100);
    let core_first = first;
    let core_last = last;
    while first > 0 && core_first - first < rim && touches_iris(first - 1) {
        first -= 1;
    }
    while last < width - 1 && last - core_last < rim && touches_iris(last + 1) {
        last += 1;
    }
    first = first.saturating_sub(2);
    last = std::cmp::min(width - 1, last + 2);

    let mut opening_left: Option<usize> = None;
    let mut opening_right: Option<usize> = None;
    for x in 0..width {
        if column_top[x] >= 0 {
            if opening_left.is_none() {
                opening_left = Some(x);
            }
            opening_right = Some(x);
        }
    }
    let (Some(opening_left), Some(opening_right)) = (opening_left, opening_right) else { return None };
    let opening_width = opening_right - opening_left + 1;
    let iris_width = last - first + 1;
    if opening_width < 20
        || iris_width < std::cmp::max(3, opening_width / 5)
        || iris_width > opening_width * 85 / 100
    {
        return None;
    }

    let mut iris_mask = alloc_filled(total, false);
    let mut visible_white = 0usize;
    let mut iris_top = height;
    let mut iris_bottom = 0usize;
    for y in 0..height {
        for x in 0..width {
            let i = y * width + x;
            if !inside[i] {
                continue;
            }
            if x >= first && x <= last {
                iris_mask[i] = true;
                if !lid[i] {
                    iris_top = std::cmp::min(iris_top, y);
                    iris_bottom = std::cmp::max(iris_bottom, y);
                }
            }
            if white[i] && !lid[i] && (x < core_first || x > core_last) {
                visible_white += 1;
            }
        }
    }
    if !((visible_white as f32) >= 0.06f32 * (free as f32)) || iris_bottom < iris_top {
        return None;
    }

    let mut row_ends: Vec<(Option<V4>, Option<V4>)> = alloc_filled(height, (None, None));
    for y in 0..height {
        let nearest = |start: i64, step: i64| -> Option<V4> {
            let mut x = start;
            while x >= 0 && x < width as i64 {
                if inside[y * width + x as usize] {
                    return Some(eye_layer.rgba(x, y as i64));
                }
                x += step;
            }
            None
        };
        row_ends[y] = (nearest(first as i64 - 1, -1), nearest(last as i64 + 1, 1));
    }
    let mut rows_with_ends: Vec<usize> = alloc_with_capacity(height);
    for (y, ends) in row_ends.iter().enumerate() {
        if ends.0.is_some() || ends.1.is_some() {
            rows_with_ends.push(y);
        }
    }
    if rows_with_ends.is_empty() {
        return None;
    }

    let mut white_layer = Bitmap::empty(width, height);
    let mut iris_layer = Bitmap::empty(width, height);
    let mut overlay = eye_layer.clone();
    for y in 0..height {
        let mut source = rows_with_ends[0];
        let mut best_diff = (source as i64 - y as i64).abs();
        for &row in &rows_with_ends[1..] {
            let diff = (row as i64 - y as i64).abs();
            if diff < best_diff {
                best_diff = diff;
                source = row;
            }
        }
        let (left, right) = row_ends[source];
        for x in 0..width {
            let i = y * width + x;
            if !inside[i] {
                continue;
            }
            let pixel = eye_layer.rgba(x as i64, y as i64);
            if iris_mask[i] {
                let edge = ((std::cmp::min(x - first, last - x) + 1) as f32) / 3.0f32;
                iris_layer.set_rgba(x as i64, y as i64, mul4(pixel, smin(1.0, edge)));
                let t = ((x - first + 1) as f32) / ((iris_width + 1) as f32);
                let fill = match (left, right) {
                    (Some(l), Some(r)) => add4(l, mul4(sub4(r, l), t)),
                    (Some(l), None) => l,
                    (None, Some(r)) => r,
                    (None, None) => pixel,
                };
                white_layer.set_rgba(x as i64, y as i64, fill);
                overlay.set_rgba(x as i64, y as i64, [0.0; 4]);
            } else {
                white_layer.set_rgba(x as i64, y as i64, pixel);
                if white[i] && !lid[i] {
                    overlay.set_rgba(x as i64, y as i64, [0.0; 4]);
                }
            }
        }
    }
    Some(PupilSplit {
        white: white_layer,
        iris: iris_layer,
        overlay,
        travel: [
            iris_width as f32 * 0.28f32,
            (iris_bottom - iris_top + 1) as f32 * 0.05f32,
        ],
    })
}
