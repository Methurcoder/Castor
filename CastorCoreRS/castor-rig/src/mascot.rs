//! Port of `MascotFaceEstimator.layout` (ArilsRigPortable/MascotFaceEstimator.swift).

use crate::face::box_blurred;
use crate::image::{alloc_filled, dmax, dmin, smax, smin, Bitmap, FloatPlane, Rect};

const MAXIMUM_ASPECT: f32 = 1.6;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub head: Rect,
    pub eye_left: Rect,
    pub eye_right: Rect,
    pub mouth: Rect,
    pub confidence: f32,
    pub eye_left_landmarks: [(f64, f64); 6],
    pub eye_right_landmarks: [(f64, f64); 6],
}

#[derive(Clone, Copy, Debug)]
struct Blob {
    min_x: i64,
    min_y: i64,
    max_x: i64,
    max_y: i64,
    count: i64,
    sum_x: f32,
    sum_y: f32,
}

impl Blob {
    fn width(&self) -> i64 {
        self.max_x - self.min_x + 1
    }
    fn height(&self) -> i64 {
        self.max_y - self.min_y + 1
    }
    fn center_x(&self) -> f32 {
        self.sum_x / self.count as f32
    }
    fn center_y(&self) -> f32 {
        self.sum_y / self.count as f32
    }
    fn fill(&self) -> f32 {
        self.count as f32 / (self.width() * self.height()) as f32
    }
}

/// 4-connected components of `mask`, row-major.
fn components(mask: &[bool], width: usize, height: usize) -> Vec<Blob> {
    let mut seen = alloc_filled(mask.len(), false);
    let mut blobs: Vec<Blob> = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    for start in 0..mask.len() {
        if !mask[start] || seen[start] {
            continue;
        }
        let mut blob = Blob {
            min_x: width as i64,
            min_y: height as i64,
            max_x: -1,
            max_y: -1,
            count: 0,
            sum_x: 0.0,
            sum_y: 0.0,
        };
        seen[start] = true;
        stack.push(start);
        while let Some(i) = stack.pop() {
            let x = (i % width) as i64;
            let y = (i / width) as i64;
            blob.min_x = blob.min_x.min(x);
            blob.max_x = blob.max_x.max(x);
            blob.min_y = blob.min_y.min(y);
            blob.max_y = blob.max_y.max(y);
            blob.count += 1;
            blob.sum_x += x as f32;
            blob.sum_y += y as f32;
            let neighbours = [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)];
            for (nx, ny) in neighbours {
                if nx >= 0 && nx < width as i64 && ny >= 0 && ny < height as i64 {
                    let n = ny as usize * width + nx as usize;
                    if mask[n] && !seen[n] {
                        seen[n] = true;
                        stack.push(n);
                    }
                }
            }
        }
        blobs.push(blob);
    }
    blobs
}

#[inline(always)]
fn sub3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[inline(always)]
fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn color(bitmap: &Bitmap, x: i64, y: i64) -> [f32; 3] {
    let c = bitmap.rgba(x, y);
    if c[3] > 0.001 {
        [c[0] / c[3], c[1] / c[3], c[2] / c[3]]
    } else {
        [0.0; 3]
    }
}

fn source_rect(rect: &Rect, padding: f64, scale_x: f64, scale_y: f64, bounds: &Rect) -> Rect {
    let scaled = Rect {
        x: rect.min_x() * scale_x,
        y: rect.min_y() * scale_y,
        w: rect.width() * scale_x,
        h: rect.height() * scale_y,
    };
    let pad_x = -rect.width() * scale_x * padding;
    let pad_y = -rect.height() * scale_y * padding;
    scaled.inset(pad_x, pad_y).intersection(bounds)
}

fn lids(blob: &Blob, scale_x: f64, scale_y: f64) -> [(f64, f64); 6] {
    let center_x = ((blob.min_x as f64 + blob.max_x as f64) + 1.0) / 2.0 * scale_x;
    let center_y = ((blob.min_y as f64 + blob.max_y as f64) + 1.0) / 2.0 * scale_y;
    let radius_x = blob.width() as f64 / 2.0 * scale_x;
    let radius_y = blob.height() as f64 / 2.0 * scale_y;
    let offsets = [-0.8f64, 0.0, 0.8];
    let mut result = [(0.0, 0.0); 6];
    for (i, off) in offsets.iter().enumerate() {
        let dx = off * radius_x;
        let dy = radius_y * (1.0 - off * off).sqrt();
        result[i] = (center_x + dx, center_y - dy);
        result[i + 3] = (center_x + dx, center_y + dy);
    }
    result
}

/// `MascotFaceEstimator.layout`. `scale_y` is `scaleYToOriginal ?? scaleX`.
pub fn layout(
    bitmap: &Bitmap,
    subject_mask: &FloatPlane,
    scale_x: f64,
    scale_y: Option<f64>,
    image_width: i64,
    image_height: i64,
) -> Option<Layout> {
    let width = bitmap.width;
    let height = bitmap.height;
    if width < 16 || height < 16 || subject_mask.width != width || subject_mask.height != height {
        return None;
    }
    let (w_i, h_i) = (width as i64, height as i64);

    // --- Subject and its interior --------------------------------------
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (w_i, h_i, -1i64, -1i64);
    let mut subject_area = 0i64;
    for y in 0..height {
        for x in 0..width {
            if subject_mask.values[y * width + x] > 0.5 {
                let (xi, yi) = (x as i64, y as i64);
                min_x = min_x.min(xi);
                max_x = max_x.max(xi);
                min_y = min_y.min(yi);
                max_y = max_y.max(yi);
                subject_area += 1;
            }
        }
    }
    if subject_area < 256 {
        return None;
    }
    let subject_width = max_x - min_x + 1;
    let subject_height = max_y - min_y + 1;
    if !((subject_height as f32) <= MAXIMUM_ASPECT * (subject_width as f32)) {
        return None;
    }
    let inset = 2i64.max(((std::cmp::min(subject_width, subject_height) as f32) * 0.025).round() as i64);
    let interior = box_blurred(subject_mask, inset);

    let mut interior_luminance: Vec<f32> = Vec::new();
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            if interior.get(x, y) > 0.98 {
                interior_luminance.push(bitmap.luminance(x, y));
            }
        }
    }
    if interior_luminance.len() < 128 {
        return None;
    }
    interior_luminance.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let body_luminance = interior_luminance[interior_luminance.len() / 2];
    let dark_limit = smin(0.42, body_luminance * 0.55);
    if !(body_luminance - dark_limit > 0.2) {
        return None;
    }

    let mut body_sum = [0f32; 3];
    let mut body_count = 0f32;
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            if interior.get(x, y) > 0.98 && (bitmap.luminance(x, y) - body_luminance).abs() < 0.06 {
                let c = color(bitmap, x, y);
                body_sum = [body_sum[0] + c[0], body_sum[1] + c[1], body_sum[2] + c[2]];
                body_count += 1.0;
            }
        }
    }
    if !(body_count > 0.0) {
        return None;
    }
    let body_color = [
        body_sum[0] / body_count,
        body_sum[1] / body_count,
        body_sum[2] / body_count,
    ];

    // --- Eye candidates -------------------------------------------------
    let mut dark = alloc_filled(width * height, false);
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            if interior.get(x, y) > 0.98 && bitmap.luminance(x, y) < dark_limit {
                dark[y as usize * width + x as usize] = true;
            }
        }
    }
    let minimum_blob = std::cmp::max(4, subject_area / 5000);
    let maximum_blob = subject_area / 25;
    let mut candidates: Vec<Blob> = Vec::new();
    for blob in components(&dark, width, height) {
        let aspect = blob.width() as f32 / blob.height() as f32;
        if blob.count >= minimum_blob
            && blob.count <= maximum_blob
            && blob.width() <= subject_width / 4
            && blob.height() <= subject_height * 3 / 10
            && aspect >= 0.4
            && aspect <= 2.5
            && blob.fill() >= 0.45
        {
            candidates.push(blob);
        }
    }
    if candidates.len() < 2 {
        return None;
    }

    // --- The pair -------------------------------------------------------
    let subject_center_x = (min_x + max_x) as f32 / 2.0;
    let subject_width_f = subject_width as f32;
    let subject_height_f = subject_height as f32;
    let min_y_f = min_y as f32;
    let mut best: Option<(Blob, Blob, f32, f32)> = None;
    for i in 0..candidates.len() {
        for j in 0..candidates.len() {
            if j == i {
                continue;
            }
            let left = candidates[i];
            let right = candidates[j];
            if !(left.center_x() < right.center_x()) {
                continue;
            }
            let size_ratio =
                std::cmp::min(left.count, right.count) as f32 / std::cmp::max(left.count, right.count) as f32;
            let mean_width = (left.width() + right.width()) as f32 / 2.0;
            let mean_height = (left.height() + right.height()) as f32 / 2.0;
            let dy = (left.center_y() - right.center_y()).abs();
            let dx = right.center_x() - left.center_x();
            let middle_x = (left.center_x() + right.center_x()) / 2.0;
            let off_center = (middle_x - subject_center_x).abs() / subject_width_f;
            let middle_y = (left.center_y() + right.center_y()) / 2.0;
            if !(size_ratio >= 0.45
                && dy <= 0.5 * mean_height
                && dx >= 1.6 * mean_width
                && dx <= 9.0 * mean_width
                && dx <= 0.8 * subject_width_f
                && off_center <= 0.25
                && middle_y <= min_y_f + 0.8 * subject_height_f)
            {
                continue;
            }
            let level = 1.0 - dy / mean_height;
            let centred = 1.0 - 2.0 * off_center;
            let quality = size_ratio * level * centred;
            let score = (left.count as f32 * right.count as f32).sqrt()
                * quality
                * (left.fill() + right.fill())
                / 2.0;
            let best_score = best.as_ref().map(|b| b.2).unwrap_or(0.0);
            if score > best_score {
                best = Some((left, right, score, quality));
            }
        }
    }
    let Some((left, right, _score, quality)) = best else {
        return None;
    };
    let eye_distance = right.center_x() - left.center_x();
    let eye_bottom = std::cmp::max(left.max_y, right.max_y) as f32;

    // --- The mouth: off-body colour between and below the eyes ---------
    let mouth_min_x = (left.center_x() + eye_distance * 0.2) as i64;
    let mouth_max_x = (right.center_x() - eye_distance * 0.2) as i64;
    let mouth_min_y = eye_bottom as i64;
    let raw_mouth_max_y = (eye_bottom + eye_distance * 0.8) as i64;
    let mouth_max_y = max_y.min(raw_mouth_max_y);
    let mut feature = alloc_filled(width * height, false);
    if mouth_max_x > mouth_min_x && mouth_max_y > mouth_min_y {
        for y in mouth_min_y..=mouth_max_y {
            for x in mouth_min_x..=mouth_max_x {
                if interior.get(x, y) > 0.5 {
                    let difference = sub3(color(bitmap, x, y), body_color);
                    if dot3(difference, difference).sqrt() > 0.18 {
                        feature[y as usize * width + x as usize] = true;
                    }
                }
            }
        }
    }
    let mut mouth_blob: Option<Blob> = None;
    for blob in components(&feature, width, height) {
        if blob.count < 3 {
            continue;
        }
        match mouth_blob {
            Some(current) if !(current.count < blob.count) => {}
            _ => mouth_blob = Some(blob),
        }
    }
    let mouth_box = match mouth_blob {
        Some(blob) => Rect {
            x: blob.min_x as f64,
            y: blob.min_y as f64,
            w: blob.width() as f64,
            h: blob.height() as f64,
        },
        None => {
            let middle_x = (left.center_x() + right.center_x()) as f64 / 2.0;
            let size = eye_distance as f64 * 0.3;
            Rect {
                x: middle_x - size / 2.0,
                y: eye_bottom as f64 + size * 0.4,
                w: size,
                h: size * 0.5,
            }
        }
    };

    // --- Back to source pixels -----------------------------------------
    let scale_x = scale_x;
    let scale_y = scale_y.unwrap_or(scale_x);
    let bounds = Rect { x: 0.0, y: 0.0, w: image_width as f64, h: image_height as f64 };
    let eye_rect = |blob: &Blob| {
        source_rect(
            &Rect {
                x: blob.min_x as f64,
                y: blob.min_y as f64,
                w: blob.width() as f64,
                h: blob.height() as f64,
            },
            0.3,
            scale_x,
            scale_y,
            &bounds,
        )
    };
    let mouth_bottom = mouth_box.max_y();
    let max_y_plus_one = (max_y + 1) as f64;
    let neck = dmin(max_y_plus_one, mouth_bottom + (max_y_plus_one - mouth_bottom) * 0.55);
    let head = source_rect(
        &Rect {
            x: min_x as f64,
            y: min_y as f64,
            w: subject_width as f64,
            h: neck - min_y as f64,
        },
        0.0,
        scale_x,
        scale_y,
        &bounds,
    );
    Some(Layout {
        head,
        eye_left: eye_rect(&left),
        eye_right: eye_rect(&right),
        mouth: source_rect(&mouth_box, 0.25, scale_x, scale_y, &bounds),
        confidence: 0.45 + 0.3 * quality,
        eye_left_landmarks: lids(&left, scale_x, scale_y),
        eye_right_landmarks: lids(&right, scale_x, scale_y),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mochi(body: [f32; 3], eyes: bool) -> (Bitmap, FloatPlane) {
        let (width, height) = (240usize, 160usize);
        let mut bitmap = Bitmap::empty(width, height);
        let mut mask = FloatPlane::filled(width, height, 0.0);
        let ellipse = |x: i64, y: i64, cx: f32, cy: f32, rx: f32, ry: f32| -> f32 {
            let dx = (x as f32 + 0.5 - cx) / rx;
            let dy = (y as f32 + 0.5 - cy) / ry;
            dx * dx + dy * dy
        };
        for y in 0..height as i64 {
            for x in 0..width as i64 {
                let d = ellipse(x, y, 120.0, 85.0, 100.0, 65.0);
                if d > 1.0 {
                    bitmap.set_rgba(x, y, [0.93, 0.9, 0.88, 1.0]);
                    continue;
                }
                mask.set(x, y, 1.0);
                let mut color = if d > 0.9 { [0.35, 0.22, 0.18, 1.0] } else { [body[0], body[1], body[2], 1.0] };
                if ellipse(x, y, 70.0, 92.0, 12.0, 8.0) <= 1.0 || ellipse(x, y, 170.0, 92.0, 12.0, 8.0) <= 1.0 {
                    color = [0.98, 0.78, 0.78, 1.0];
                }
                if eyes {
                    for cx in [90.0f32, 150.0] {
                        if ellipse(x, y, cx, 75.0, 8.0, 9.0) <= 1.0 {
                            color = if ellipse(x, y, cx - 2.0, 72.0, 2.5, 2.5) <= 1.0 {
                                [1.0, 1.0, 1.0, 1.0]
                            } else {
                                [0.25, 0.15, 0.12, 1.0]
                            };
                        }
                    }
                    if ellipse(x, y, 120.0, 92.0, 7.0, 5.0) <= 1.0 {
                        color = [0.9, 0.5, 0.5, 1.0];
                    }
                }
                bitmap.set_rgba(x, y, color);
            }
        }
        (bitmap, mask)
    }

    #[test]
    fn finds_dot_eyes_and_mouth_of_a_mascot() {
        let (bitmap, mask) = mochi([0.98, 0.95, 0.9], true);
        let l = layout(&bitmap, &mask, 2.0, None, 480, 320).expect("mascot layout");
        assert!(l.eye_left.contains(180.0, 150.0));
        assert!(l.eye_right.contains(300.0, 150.0));
        assert!(l.mouth.contains(240.0, 184.0));
        assert!(!l.mouth.contains(140.0, 184.0));
        assert!(l.head.contains(240.0, 184.0));
        assert!(l.confidence > 0.6);
        let (blank, blank_mask) = mochi([0.98, 0.95, 0.9], false);
        assert!(layout(&blank, &blank_mask, 1.0, None, 240, 160).is_none());
        let (dark, dark_mask) = mochi([0.2, 0.2, 0.22], true);
        assert!(layout(&dark, &dark_mask, 1.0, None, 240, 160).is_none());
    }

    #[test]
    fn fixed_seed_mascot_layouts_are_stable_for_twenty_variants() {
        let mut state: u64 = 0x51A7_C002;
        let mut next = || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (state >> 11) as f64 / (1u64 << 53) as f64
        };
        let mut found = 0;
        for trial in 0..20 {
            let rx = 52.0 + (next() * 18.0) as f32;
            let ry = 34.0 + (next() * 12.0) as f32;
            let cx = rx + 12.0 + (next() * 16.0) as f32;
            let cy = ry + 12.0 + (next() * 14.0) as f32;
            let width = (cx + rx + 30.0) as usize;
            let height = (cy + ry + 18.0) as usize;
            let mut bitmap = Bitmap::empty(width, height);
            let mut mask = FloatPlane::filled(width, height, 0.0);
            let eye_y = cy - ry * 0.15;
            let eye_dx = rx * 0.36;
            let eye_rx = 6.0 + trial as f32 * 0.1;
            let eye_ry = 7.0 + (trial % 4) as f32 * 0.2;
            let body = [0.94 + (trial % 3) as f32 * 0.01, 0.93, 0.9];
            for y in 0..height as i64 {
                for x in 0..width as i64 {
                    let dx = (x as f32 + 0.5 - cx) / rx;
                    let dy = (y as f32 + 0.5 - cy) / ry;
                    let d = dx * dx + dy * dy;
                    let mut c = [0.92, 0.9, 0.88, 1.0];
                    if d <= 1.0 {
                        mask.set(x, y, 1.0);
                        c = if d > 0.9 { [0.35, 0.22, 0.18, 1.0] } else { [body[0], body[1], body[2], 1.0] };
                        for side in [-1.0f32, 1.0] {
                            let ex = (x as f32 + 0.5 - (cx + side * eye_dx)) / eye_rx;
                            let ey = (y as f32 + 0.5 - eye_y) / eye_ry;
                            if ex * ex + ey * ey <= 1.0 {
                                c = [0.25, 0.15, 0.12, 1.0];
                            }
                        }
                        let mx = (x as f32 + 0.5 - cx) / (rx * 0.12);
                        let my = (y as f32 + 0.5 - (eye_y + ry * 0.34)) / (ry * 0.1);
                        if mx * mx + my * my <= 1.0 {
                            c = [0.9, 0.5, 0.5, 1.0];
                        }
                    }
                    bitmap.set_rgba(x, y, c);
                }
            }
            let scale = 1.0 + (trial % 3) as f64 * 0.25;
            if let Some(l) = layout(&bitmap, &mask, scale, Some(scale * 1.1), (width as f64 * scale) as i64, (height as f64 * scale) as i64) {
                assert!(l.head.width() > 0.0 && l.head.height() > 0.0);
                assert!(l.eye_left.width() > 0.0 && l.eye_right.width() > 0.0);
                assert!(l.eye_left.mid_x() < l.eye_right.mid_x());
                assert!(l.mouth.mid_y() >= l.eye_left.mid_y());
                assert!(l.confidence >= 0.45 && l.confidence <= 0.76);
                found += 1;
            }
        }
        assert!(found >= 10, "only {found} variants found a layout");
    }
}
