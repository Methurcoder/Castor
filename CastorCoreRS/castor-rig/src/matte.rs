//! Port of `MatteCleanup.apply` and `RigLayerBuilder.sourceBakingCleanedMask`
//! (ArilsRigPortable/MatteCleanup.swift, RigLayerBuilder.swift).

use crate::image::{alloc_copy, alloc_filled, smax, smin, Bitmap, FloatPlane, Rect, V4};
use crate::layers::fill_hole_in_rect;
use crate::side_hair::{subject_blur, BackgroundDistance};

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    if !(e1 > e0) {
        return if x < e0 { 0.0 } else { 1.0 };
    }
    let t = smin(smax((x - e0) / (e1 - e0), 0.0), 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline(always)]
fn sub3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[inline(always)]
fn add3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

#[inline(always)]
fn mul3(a: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

#[inline(always)]
fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    // SIMD3.sum() / simd_dot: (x + y) + z
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline(always)]
fn length3(v: [f32; 3]) -> f32 {
    dot3(v, v).sqrt()
}

fn colour(bitmap: &Bitmap, x: i64, y: i64) -> [f32; 3] {
    let pixel = bitmap.rgba(x, y);
    if pixel[3] > 0.001 {
        [pixel[0] / pixel[3], pixel[1] / pixel[3], pixel[2] / pixel[3]]
    } else {
        [0.0; 3]
    }
}

#[inline(always)]
fn clamp4(v: V4) -> V4 {
    [
        smin(smax(v[0], 0.0), 1.0),
        smin(smax(v[1], 0.0), 1.0),
        smin(smax(v[2], 0.0), 1.0),
        smin(smax(v[3], 0.0), 1.0),
    ]
}

/// `MatteCleanup.apply`. `head` is `plan.headRect`; `neck_y` is `plan.neckY`
/// (`head.maxY`). Returns the cleaned source and mask. The mask is either the
/// input mask (early exits) or a source-sized plane.
pub fn apply(source: &Bitmap, mask: &FloatPlane, head: &Rect) -> (Bitmap, FloatPlane) {
    let width = source.width;
    let height = source.height;
    if !(width > 2 && height > 2) {
        return (source.clone(), mask.clone());
    }
    let mut alpha = alloc_filled(width * height, 0f32);
    for y in 0..height {
        for x in 0..width {
            alpha[y * width + x] = if mask.width == width && mask.height == height {
                mask.values[y * width + x]
            } else {
                mask.sample(x as f32 / (width - 1) as f32, y as f32 / (height - 1) as f32)
            };
        }
    }

    if !alpha.iter().any(|&a| a < 0.15) {
        return (source.clone(), mask.clone());
    }
    let mut background = source.clone();
    let full = Rect { x: 0.0, y: 0.0, w: width as f64, h: height as f64 };
    fill_hole_in_rect(&mut background, &full, |x, y| alpha[y * width + x] > 0.15);

    let longest = std::cmp::max(width, height) as f32;
    let radius = std::cmp::max(3i64, (longest * 0.008) as i64);
    let mut solid = source.clone();
    for y in 0..height {
        for x in 0..width {
            if alpha[y * width + x] <= 0.9 {
                solid.set_rgba(x as i64, y as i64, [0.0; 4]);
            }
        }
    }
    let character = subject_blur(&solid, &full, radius, |x, y| solid.alpha(x, y));

    let outline = BackgroundDistance::new(&full, |x, y| {
        if x >= 0 && y >= 0 && x < width as i64 && y < height as i64 {
            alpha[y as usize * width + x as usize]
        } else {
            0.0
        }
    });
    let reach = longest * 0.04;
    let face_x = head.mid_x() as f32;
    let face_y = (head.min_y() + head.height() * 0.6) as f32;
    let face_rx = head.width() as f32 * 0.28;
    let face_ry = head.height() as f32 * 0.34;
    let in_face = |x: i64, y: i64| -> bool {
        let dx = (x as f32 - face_x) / face_rx;
        let dy = (y as f32 - face_y) / face_ry;
        dx * dx + dy * dy < 1.0
    };
    let side_reach = head.width() * 0.4;
    let moving = head.inset(-side_reach, 0.0);
    let moving_min_x = moving.min_x() as f32;
    let moving_max_x = moving.max_x() as f32;
    let moving_bottom = head.max_y() as f32;
    let in_moving_area = |x: i64, y: i64| -> bool {
        let fx = x as f32;
        let fy = y as f32;
        fx >= moving_min_x && fx < moving_max_x && fy < moving_bottom
    };

    let mut shared = 0i64;
    let mut solid_count = 0i64;
    let mut y = 0usize;
    while y < height {
        let mut x = 0usize;
        while x < width {
            if alpha[y * width + x] > 0.9 && in_moving_area(x as i64, y as i64) {
                solid_count += 1;
                let c = colour(source, x as i64, y as i64);
                let b = colour(&background, x as i64, y as i64);
                if length3(sub3(c, b)) < 0.07 {
                    shared += 1;
                }
            }
            x += 2;
        }
        y += 2;
    }
    let strength = 1.0 - smoothstep(0.04, 0.08, shared as f32 / std::cmp::max(1, solid_count) as f32);
    if !(strength > 0.01) {
        return (source.clone(), mask.clone());
    }

    let mut cleaned = alloc_copy(&alpha);
    for y in 0..height {
        for x in 0..width {
            let index = y * width + x;
            if !(alpha[index] > 0.02
                && outline.get(x as i64, y as i64) <= reach
                && in_moving_area(x as i64, y as i64)
                && !in_face(x as i64, y as i64)
                && character.alpha(x as i64, y as i64) > 0.5)
            {
                continue;
            }
            let c = colour(source, x as i64, y as i64);
            let b = colour(&background, x as i64, y as i64);
            let f = colour(&character, x as i64, y as i64);
            let to_background = length3(sub3(c, b));
            let to_character = length3(sub3(c, f));
            let background_like = (1.0 - smoothstep(0.03, 0.07, to_background))
                * (1.0 - smoothstep(0.3, 0.6, to_background / (to_character + 0.001)));
            cleaned[index] = alpha[index] * (1.0 - background_like * strength);
        }
    }

    let mut result = source.clone();
    for y in 0..height {
        for x in 0..width {
            let index = y * width + x;
            if !(cleaned[index] > 0.02
                && outline.get(x as i64, y as i64) <= reach
                && in_moving_area(x as i64, y as i64)
                && !in_face(x as i64, y as i64)
                && character.alpha(x as i64, y as i64) > 0.5)
            {
                continue;
            }
            let soft = alpha[index] < 0.95;
            let mut beside_gap = false;
            if !soft {
                'search: for dy in -2i64..=2 {
                    for dx in -2i64..=2 {
                        let nx = x as i64 + dx;
                        let ny = y as i64 + dy;
                        if nx < 0 || ny < 0 || nx >= width as i64 || ny >= height as i64 {
                            continue;
                        }
                        let neighbour = ny as usize * width + nx as usize;
                        if alpha[neighbour] >= 0.5 && cleaned[neighbour] < 0.5 {
                            beside_gap = true;
                            break 'search;
                        }
                    }
                }
            }
            if !(soft || beside_gap) {
                continue;
            }
            let c = colour(source, x as i64, y as i64);
            let b = colour(&background, x as i64, y as i64);
            let f = colour(&character, x as i64, y as i64);
            let span = sub3(f, b);
            let span_length = dot3(span, span);
            if !(span_length > 0.0225) {
                continue;
            }
            let mix = smin(smax(dot3(sub3(c, b), span) / span_length, 0.0), 1.0);
            let residual = sub3(c, add3(b, mul3(span, mix)));
            if !(mix < 0.97 && length3(residual) < 0.05) {
                continue;
            }
            let denominator = smax(mix, 0.2);
            let unmixed_v = [
                (c[0] - b[0] * (1.0 - mix)) / denominator,
                (c[1] - b[1] * (1.0 - mix)) / denominator,
                (c[2] - b[2] * (1.0 - mix)) / denominator,
                0.0,
            ];
            let unmixed = clamp4(unmixed_v);
            let opacity = result.alpha(x as i64, y as i64);
            let restored = [
                c[0] + (unmixed[0] - c[0]) * strength,
                c[1] + (unmixed[1] - c[1]) * strength,
                c[2] + (unmixed[2] - c[2]) * strength,
            ];
            result.set_rgba(
                x as i64,
                y as i64,
                [restored[0] * opacity, restored[1] * opacity, restored[2] * opacity, opacity],
            );
            if soft {
                let mixed = smin(cleaned[index], smoothstep(0.05, 0.6, mix));
                cleaned[index] += (mixed - cleaned[index]) * strength;
            }
        }
    }
    (result, FloatPlane { width, height, values: cleaned })
}

/// `RigLayerBuilder.sourceBakingCleanedMask`.
pub fn source_baking_cleaned_mask(source: &Bitmap, mask: &FloatPlane) -> Bitmap {
    if mask.width != source.width || mask.height != source.height {
        return source.clone();
    }
    let mut result = source.clone();
    for y in 0..source.height {
        for x in 0..source.width {
            let i = (y * source.width + x) * 4;
            let old_alpha = result.pixels[i + 3] as f32 / 255.0;
            if !(old_alpha > 0.0) {
                continue;
            }
            let sharpened = smoothstep(0.55, 0.9, mask.values[y * source.width + x]);
            let new_alpha = smin(old_alpha, smin(smax(sharpened, 0.0), 1.0));
            if !(new_alpha < old_alpha) {
                continue;
            }
            let factor = new_alpha / old_alpha;
            for c in 0..4 {
                result.pixels[i + c] = (result.pixels[i + c] as f32 * factor).round() as u8;
            }
        }
    }
    result
}
