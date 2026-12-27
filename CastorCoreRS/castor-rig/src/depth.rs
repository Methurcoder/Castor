//! Ports of `SilhouetteDepthEstimator`, `ThicknessProfile.sample`,
//! `HeadRegionProfile` and `FaceAwareRibbonDepthEstimator`.

use crate::image::{alloc_filled, dmax, dmin, smax, smin, Bitmap, FloatPlane, Rect};

/// `Interpolation.smoothstep`.
fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    if !(e1 > e0) {
        return if x < e0 { 0.0 } else { 1.0 };
    }
    let t = smin(smax((x - e0) / (e1 - e0), 0.0), 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// FaceAwareRibbonDepthEstimator's private smoothstep (different degenerate case).
fn ribbon_smoothstep(e0: f32, e1: f32, v: f32) -> f32 {
    if !(e1 > e0) {
        return if v >= e1 { 1.0 } else { 0.0 };
    }
    let t = smin(smax((v - e0) / (e1 - e0), 0.0), 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The parts of a `PartPlan` the depth needs.
#[derive(Clone, Copy, Debug)]
pub struct Plan {
    pub head: Rect,
    pub eye_left: Rect,
    pub eye_right: Rect,
    pub mouth: Rect,
}

pub fn thickness_sample(rows: &[f32], v: f32) -> f32 {
    if rows.is_empty() {
        return 0.0;
    }
    let y = smin(smax(v, 0.0), 1.0) * (rows.len() - 1) as f32;
    let y0 = y.floor() as usize;
    let y1 = (y0 + 1).min(rows.len() - 1);
    rows[y0] + (rows[y1] - rows[y0]) * (y - y0 as f32)
}

/// `SilhouetteDepthEstimator.estimate`; `rows` None uses `default_thickness`.
pub fn silhouette(mask: &FloatPlane, rows: Option<&[f32]>, default_thickness: f32) -> FloatPlane {
    let (w, h) = (mask.width, mask.height);
    let mut result = FloatPlane::filled(w, h, 0.0);
    if w == 0 || h == 0 {
        return result;
    }
    for y in 0..h {
        let mut runs: Vec<(usize, usize)> = Vec::new();
        let mut start: Option<usize> = None;
        for x in 0..=w {
            let inside = x < w && mask.values[y * w + x] >= 0.5;
            if inside && start.is_none() {
                start = Some(x);
            }
            if !inside {
                if let Some(s) = start {
                    runs.push((s, s.max(x.saturating_sub(1))));
                    start = None;
                }
            }
        }
        let v = y as f32 / (h - 1).max(1) as f32;
        let thickness = smax(0.0, rows.map(|r| thickness_sample(r, v)).unwrap_or(default_thickness));
        for (lo, hi) in runs {
            let count = hi - lo + 1;
            let radius = (count - 1).max(1) as f32 * 0.5;
            let center = (lo + hi) as f32 * 0.5;
            for x in lo..=hi {
                let normalized = smax(0.0, 1.0 - (x as f32 - center).abs() / radius);
                let inverse = 1.0 - normalized;
                result.values[y * w + x] = 0.5 * thickness * smax(0.0, 1.0 - inverse * inverse).sqrt();
            }
        }
    }
    result
}

#[derive(Clone, Copy, Debug)]
pub struct HeadProfile {
    head: Rect,
    face_axis_x: f64,
    face_half_width: f64,
    side_rise: f64,
    pub lower_feather: f64,
    pub horizontal_feather: f64,
}

impl HeadProfile {
    pub fn new(plan: &Plan) -> Self {
        let (lx, ly) = (plan.eye_left.mid_x(), plan.eye_left.mid_y());
        let (rx, ry) = (plan.eye_right.mid_x(), plan.eye_right.mid_y());
        let (mx, my) = (plan.mouth.mid_x(), plan.mouth.mid_y());
        let eye_axis = (lx + rx) / 2.0;
        let eye_separation = (rx - lx).abs();
        let head_width = dmax(1.0, plan.head.width());
        let head_height = dmax(1.0, plan.head.height());
        let face_half_width = dmin(head_width * 0.38, dmax(dmax(head_width * 0.22, eye_separation * 0.92), plan.mouth.width() * 1.8));
        let eye_y = (ly + ry) / 2.0;
        let eye_to_mouth = dmax(1.0, my - eye_y);
        Self {
            head: plan.head,
            face_axis_x: eye_axis * 0.82 + mx * 0.18,
            face_half_width,
            side_rise: dmin(head_height * 0.15, dmax(head_height * 0.08, eye_to_mouth * 0.42)),
            lower_feather: dmin(10.0, dmax(2.0, head_height * 0.035)),
            horizontal_feather: dmin(8.0, dmax(2.0, head_width * 0.025)),
        }
    }

    pub fn lower_boundary_y(&self, x: f64) -> f64 {
        let half_rect = dmax(1.0, self.head.width() / 2.0);
        let transition = dmax(1.0, half_rect - self.face_half_width);
        let distance = (x - self.face_axis_x).abs();
        let t = dmin(dmax((distance - self.face_half_width) / transition, 0.0), 1.0) as f32;
        let curved = smoothstep(0.0, 1.0, t) as f64;
        self.head.max_y() - self.side_rise * curved
    }

    pub fn ownership(&self, x: f64, y: f64) -> f32 {
        if !(x >= self.head.min_x() && x < self.head.max_x() && y >= self.head.min_y() && y < self.head.max_y()) {
            return 0.0;
        }
        let lower_boundary = self.lower_boundary_y(x);
        let transparent_edge = lower_boundary - dmin(0.5, self.lower_feather * 0.25);
        let lower = 1.0 - smoothstep((transparent_edge - self.lower_feather) as f32, transparent_edge as f32, y as f32);
        let left = smoothstep(self.head.min_x() as f32, (self.head.min_x() + self.horizontal_feather) as f32, x as f32);
        let right = 1.0 - smoothstep((self.head.max_x() - self.horizontal_feather) as f32, self.head.max_x() as f32, x as f32);
        smin(smax(lower * left * right, 0.0), 1.0)
    }
}

#[derive(Clone, Copy, Debug)]
struct Face {
    center_x: f64,
    center_y: f64,
    radius_x: f64,
    radius_y: f64,
    eye_y: f64,
    nose_x: f64,
    nose_y: f64,
    nose_confidence: f32,
    eye_span: f64,
    eye_to_mouth: f64,
    fringe_bottom_y: f64,
}

impl Face {
    fn new(plan: &Plan) -> Self {
        let (lx, ly) = (plan.eye_left.mid_x(), plan.eye_left.mid_y());
        let (rx, ry) = (plan.eye_right.mid_x(), plan.eye_right.mid_y());
        let (mx, my) = (plan.mouth.mid_x(), plan.mouth.mid_y());
        let eye_y = (ly + ry) * 0.5;
        let eye_span = dmax(2.0, (rx - lx).abs());
        let eye_to_mouth = dmax(2.0, my - eye_y);
        let center_x = ((lx + rx) * 0.5) * 0.84 + mx * 0.16;
        Face {
            center_x,
            center_y: eye_y + eye_to_mouth * 0.12,
            radius_x: dmin(plan.head.width() * 0.39, dmax(eye_span * 1.12, plan.mouth.width() * 2.1)),
            radius_y: dmin(plan.head.height() * 0.48, dmax(eye_to_mouth * 1.72, plan.head.height() * 0.30)),
            eye_y,
            nose_x: center_x,
            nose_y: eye_y + eye_to_mouth * 0.52,
            nose_confidence: 0.0,
            eye_span,
            eye_to_mouth,
            fringe_bottom_y: eye_y + eye_to_mouth * 0.42,
        }
    }
}

type C3 = [f32; 3];

fn straight(source: &Bitmap, x: i64, y: i64) -> Option<C3> {
    source.straight_rgb(x, y, 0.5)
}

fn length3(c: C3) -> f32 {
    (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt()
}

/// (x, y, confidence)
pub fn nose_anchor(source: &Bitmap, plan: &Plan) -> (f64, f64, f32) {
    let g = Face::new(plan);
    let fallback = (g.center_x, g.nose_y, 0.0f32);
    if !(source.width > 2 && source.height > 2 && g.eye_span > 2.0 && g.eye_to_mouth > 2.0) {
        return fallback;
    }
    let half_width = dmax(2.0, dmin(g.eye_span * 0.24, plan.head.width() * 0.13));
    let min_y = g.eye_y + g.eye_to_mouth * 0.36;
    let max_y = g.eye_y + g.eye_to_mouth * 0.72;
    let min_x = dmax(1.0, g.center_x - half_width);
    let max_x = dmin((source.width - 2) as f64, g.center_x + half_width);
    let clamped_min_y = dmax(1.0, min_y);
    let clamped_max_y = dmin((source.height - 2) as f64, max_y);
    if !(min_x < max_x && clamped_min_y < clamped_max_y) {
        return fallback;
    }
    let inner = 1i64.max((g.eye_span * 0.012).round() as i64);
    let outer = (inner + 2).max((g.eye_span * 0.055).round() as i64);
    let step = 1i64.max((g.eye_span / 96.0).floor() as i64);
    let patch_mean = |x: i64, y: i64, r: i64| -> Option<C3> {
        let mut sum = [0f32; 3];
        let mut count = 0f32;
        for yy in (y - r)..=(y + r) {
            for xx in (x - r)..=(x + r) {
                if let Some(s) = straight(source, xx, yy) {
                    sum = [sum[0] + s[0], sum[1] + s[1], sum[2] + s[2]];
                    count += 1.0;
                }
            }
        }
        (count > 0.0).then(|| [sum[0] / count, sum[1] / count, sum[2] / count])
    };
    let directions: [(i64, i64); 8] = [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)];
    let mut best = (fallback.0 as f32, fallback.1 as f32);
    let (mut best_score, mut best_salience, mut salience_sum, mut samples) = (0f32, 0f32, 0f32, 0f32);
    let scale = 3f32.sqrt();
    let mut y = clamped_min_y.ceil() as i64;
    let y_end = clamped_max_y.floor() as i64;
    while y <= y_end {
        let mut x = min_x.ceil() as i64;
        let x_end = max_x.floor() as i64;
        while x <= x_end {
            let (px, py) = (x as f64, y as f64);
            let usable = plan.head.contains(px, py) && !plan.eye_left.contains(px, py) && !plan.eye_right.contains(px, py) && !plan.mouth.contains(px, py);
            if let (true, Some(center)) = (usable, if usable { patch_mean(x, y, inner) } else { None }) {
                let mut surround = [0f32; 3];
                let mut surround_count = 0f32;
                for (dx, dy) in directions {
                    if let Some(s) = patch_mean(x + dx * outer, y + dy * outer, inner) {
                        surround = [surround[0] + s[0], surround[1] + s[1], surround[2] + s[2]];
                        surround_count += 1.0;
                    }
                }
                if surround_count >= 4.0 {
                    let mean = [surround[0] / surround_count, surround[1] / surround_count, surround[2] / surround_count];
                    let salience = length3([center[0] - mean[0], center[1] - mean[1], center[2] - mean[2]]) / scale;
                    let dx = ((px - g.center_x) / half_width) as f32;
                    let dy = ((py - g.nose_y) / dmax(1.0, g.eye_to_mouth * 0.20)) as f32;
                    let prior = (-(dx * dx + dy * dy) * 1.35).exp();
                    let score = salience * (0.30 + 0.70 * prior);
                    salience_sum += salience;
                    samples += 1.0;
                    if score > best_score {
                        best_score = score;
                        best_salience = salience;
                        best = (x as f32, y as f32);
                    }
                }
            }
            x += step;
        }
        y += step;
    }
    if !(samples > 0.0) {
        return fallback;
    }
    let mean_salience = salience_sum / samples;
    let contrast = ribbon_smoothstep(0.025, 0.12, best_salience);
    let prominence = best_salience / smax(0.015, mean_salience);
    let prominence_confidence = ribbon_smoothstep(1.15, 2.4, prominence);
    let confidence = contrast * prominence_confidence;
    if !(confidence >= 0.12) {
        return fallback;
    }
    let blend = smin(0.85, confidence * 0.85) as f64;
    (fallback.0 + (best.0 as f64 - fallback.0) * blend, fallback.1 + (best.1 as f64 - fallback.1) * blend, confidence)
}

fn face_reference(source: &Bitmap, g: &Face) -> Option<C3> {
    let centers = [
        (g.center_x - g.eye_span * 0.28, g.eye_y + g.eye_to_mouth * 0.48),
        (g.center_x + g.eye_span * 0.28, g.eye_y + g.eye_to_mouth * 0.48),
        (g.center_x, g.eye_y + g.eye_to_mouth * 0.30),
    ];
    let radius = 1i64.max((g.eye_span * 0.055).round() as i64);
    let mut sum = [0f32; 3];
    let mut count = 0f32;
    for (cx, cy) in centers {
        let (cx, cy) = (cx as i64, cy as i64);
        for y in (cy - radius)..=(cy + radius) {
            for x in (cx - radius)..=(cx + radius) {
                if let Some(s) = straight(source, x, y) {
                    sum = [sum[0] + s[0], sum[1] + s[1], sum[2] + s[2]];
                    count += 1.0;
                }
            }
        }
    }
    (count > 0.0).then(|| [sum[0] / count, sum[1] / count, sum[2] / count])
}

fn fringe_likelihood(source: &Bitmap, x: f64, y: f64, g: &Face, reference: Option<C3>, plan: &Plan) -> f32 {
    if !(y <= g.fringe_bottom_y && (x - g.center_x).abs() <= g.radius_x * 1.08) {
        return 0.0;
    }
    let exclusion = plan.eye_left.union(&plan.eye_right).inset(-g.eye_span * 0.09, -g.eye_to_mouth * 0.10);
    if exclusion.contains(x, y) || plan.mouth.contains(x, y) {
        return 0.0;
    }
    let Some(reference) = reference else {
        return if y < g.eye_y - g.eye_to_mouth * 0.2 { 0.35 } else { 0.0 };
    };
    let Some(color) = straight(source, x.round() as i64, y.round() as i64) else { return 0.0 };
    let distance = length3([color[0] - reference[0], color[1] - reference[1], color[2] - reference[2]]) / 3f32.sqrt();
    let color_cue = ribbon_smoothstep(0.10, 0.30, distance);
    let top = 1.0 - ribbon_smoothstep((g.eye_y - g.eye_to_mouth * 0.28) as f32, g.fringe_bottom_y as f32, y as f32);
    smin(smax(color_cue * (0.42 + 0.58 * top), 0.0), 1.0)
}

fn is_boundary(x: i64, y: i64, m: &FloatPlane) -> bool {
    if !(m.get(x, y) >= 0.5) {
        return false;
    }
    x == 0 || y == 0 || x + 1 == m.width as i64 || y + 1 == m.height as i64
        || m.get(x - 1, y) < 0.5 || m.get(x + 1, y) < 0.5 || m.get(x, y - 1) < 0.5 || m.get(x, y + 1) < 0.5
}

fn inside_boundary_distance(m: &FloatPlane) -> Vec<f32> {
    let (w, h) = (m.width, m.height);
    if w == 0 || h == 0 {
        return Vec::new();
    }
    let far = (w + h) as f32;
    let mut d = alloc_filled(w.checked_mul(h).expect("depth size overflow"), 0f32);
    for y in 0..h {
        for x in 0..w {
            if m.values[y * w + x] >= 0.5 {
                d[y * w + x] = if is_boundary(x as i64, y as i64, m) { 0.0 } else { far };
            }
        }
    }
    let diagonal = 2f32.sqrt();
    for y in 0..h {
        for x in 0..w {
            if !(m.values[y * w + x] >= 0.5) {
                continue;
            }
            let i = y * w + x;
            if x > 0 {
                d[i] = smin(d[i], d[i - 1] + 1.0);
            }
            if y > 0 {
                d[i] = smin(d[i], d[i - w] + 1.0);
            }
            if x > 0 && y > 0 {
                d[i] = smin(d[i], d[i - w - 1] + diagonal);
            }
            if x + 1 < w && y > 0 {
                d[i] = smin(d[i], d[i - w + 1] + diagonal);
            }
        }
    }
    for y in (0..h).rev() {
        for x in (0..w).rev() {
            if !(m.values[y * w + x] >= 0.5) {
                continue;
            }
            let i = y * w + x;
            if x + 1 < w {
                d[i] = smin(d[i], d[i + 1] + 1.0);
            }
            if y + 1 < h {
                d[i] = smin(d[i], d[i + w] + 1.0);
            }
            if x + 1 < w && y + 1 < h {
                d[i] = smin(d[i], d[i + w + 1] + diagonal);
            }
            if x > 0 && y + 1 < h {
                d[i] = smin(d[i], d[i + w - 1] + diagonal);
            }
        }
    }
    d
}

fn depth_profile(plan: &Plan, sw: usize, sh: usize, dw: usize, dh: usize) -> HeadProfile {
    let mut p = HeadProfile::new(plan);
    // CGFloat(max(1, n - 1)) for each Int size.
    let per_x = (sw as i64 - 1).max(1) as f64 / (dw as i64 - 1).max(1) as f64;
    let per_y = (sh as i64 - 1).max(1) as f64 / (dh as i64 - 1).max(1) as f64;
    p.horizontal_feather = dmax(p.horizontal_feather, per_x * 2.0);
    p.lower_feather = dmax(p.lower_feather, per_y * 2.0);
    p
}

#[derive(Clone, Copy, Debug)]
pub struct Ribbon {
    pub default_thickness: f32,
    pub boundary_ribbon_pixels: f32,
}

/// `FaceAwareRibbonDepthEstimator.estimate`.
pub fn face_aware(e: &Ribbon, mask: &FloatPlane, rows: Option<&[f32]>, plan: &Plan, source: &Bitmap) -> FloatPlane {
    let baseline = silhouette(mask, rows, e.default_thickness);
    if mask.width == 0 || mask.height == 0 || source.width == 0 || source.height == 0 {
        return baseline;
    }
    let boundary = inside_boundary_distance(mask);
    let mut face = Face::new(plan);
    let nose = nose_anchor(source, plan);
    face.nose_x = nose.0;
    face.nose_y = nose.1;
    face.nose_confidence = nose.2;
    let reference = face_reference(source, &face);
    let profile = depth_profile(plan, source.width, source.height, mask.width, mask.height);
    let mut result = baseline.clone();
    let (w, h) = (mask.width, mask.height);
    for y in 0..h {
        let v = y as f32 / (h as i64 - 1).max(1) as f32;
        let image_y = v as f64 * (source.height as i64 - 1) as f64;
        let row_thickness = smax(rows.map(|r| thickness_sample(r, v)).unwrap_or(e.default_thickness), 0.0);
        for x in 0..w {
            if !(mask.values[y * w + x] >= 0.5) {
                continue;
            }
            let u = x as f32 / (w as i64 - 1).max(1) as f32;
            let image_x = u as f64 * (source.width as i64 - 1) as f64;
            let ownership = profile.ownership(image_x, image_y);
            if !(ownership > 0.0) {
                continue;
            }
            let edge = ribbon_smoothstep(0.0, e.boundary_ribbon_pixels, boundary[y * w + x]);
            let nx = ((image_x - face.center_x) / dmax(1.0, face.radius_x)) as f32;
            let ny = ((image_y - face.center_y) / dmax(1.0, face.radius_y)) as f32;
            let radial = nx * nx + ny * ny;
            let envelope = if radial < 1.0 { smax(0.0, 1.0 - radial).sqrt() } else { 0.0 };
            let plate = 0.5 * row_thickness * (0.48 + 0.42 * envelope);
            let nose_rx = face.eye_span * (0.23 - 0.07 * face.nose_confidence as f64);
            let nose_ry = face.eye_to_mouth * (0.32 - 0.10 * face.nose_confidence as f64);
            let ndx = ((image_x - face.nose_x) / dmax(1.0, nose_rx)) as f32;
            let ndy = ((image_y - face.nose_y) / dmax(1.0, nose_ry)) as f32;
            let relief = (0.055 + 0.015 * face.nose_confidence) * row_thickness * (-(ndx * ndx + ndy * ndy) * 1.8).exp();
            let fringe = fringe_likelihood(source, image_x, image_y, &face, reference, plan);
            let base_value = baseline.values[y * w + x];
            let facial = smax(base_value * 0.72, plate + relief);
            let fringe_relief = 0.14 * row_thickness * fringe;
            let semantic = facial + fringe_relief;
            let semantic_depth = semantic * edge;
            result.values[y * w + x] = base_value + (semantic_depth - base_value) * ownership;
        }
    }
    result
}

/// `diagnostics`: (boundary depth, fringe-face separation, fringe coverage).
pub fn diagnostics(e: &Ribbon, depth: &FloatPlane, mask: &FloatPlane, plan: &Plan, source: &Bitmap, rows: Option<&[f32]>, includes_fringe_relief: bool) -> (f32, f32, f32) {
    if !(depth.width == mask.width && depth.height == mask.height && depth.width > 0 && depth.height > 0) {
        return (0.0, 0.0, 0.0);
    }
    let face = Face::new(plan);
    let reference = face_reference(source, &face);
    let profile = depth_profile(plan, source.width, source.height, mask.width, mask.height);
    let (mut bs, mut bw, mut rs, mut rw, mut fw, mut hw) = (0f32, 0f32, 0f32, 0f32, 0f32, 0f32);
    let boundary = if includes_fringe_relief { inside_boundary_distance(mask) } else { Vec::new() };
    let (w, h) = (mask.width, mask.height);
    for y in 0..h {
        let image_y = y as f64 / (h as i64 - 1).max(1) as f64 * (source.height as i64 - 1) as f64;
        for x in 0..w {
            if !(mask.values[y * w + x] >= 0.5) {
                continue;
            }
            let image_x = x as f64 / (w as i64 - 1).max(1) as f64 * (source.width as i64 - 1) as f64;
            let ownership = profile.ownership(image_x, image_y);
            if !(ownership > 0.0) {
                continue;
            }
            hw += ownership;
            if is_boundary(x as i64, y as i64, mask) {
                bs += depth.values[y * w + x].abs() * ownership;
                bw += ownership;
            }
            let fringe = fringe_likelihood(source, image_x, image_y, &face, reference, plan);
            fw += fringe * ownership;
            if includes_fringe_relief && fringe > 0.05 {
                let v = y as f32 / (h as i64 - 1).max(1) as f32;
                let row_thickness = smax(rows.map(|r| thickness_sample(r, v)).unwrap_or(e.default_thickness), 0.0);
                let edge = ribbon_smoothstep(0.0, e.boundary_ribbon_pixels, boundary[y * w + x]);
                rs += 0.14 * row_thickness * fringe * edge * ownership;
                rw += ownership;
            }
        }
    }
    (
        if bw > 0.0 { bs / bw } else { 0.0 },
        if rw > 0.0 { rs / rw } else { 0.0 },
        if hw > 0.0 { fw / hw } else { 0.0 },
    )
}
