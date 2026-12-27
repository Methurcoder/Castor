//! Ports of `QualityPairInspector.metrics` (the pixel pass),
//! `FaceLayoutReviewer.review` and `AnimeLandmarkLayout.layout`
//! (ArilsRigPortable). Every comparison keeps Swift's `min`/`max` order.

use crate::image::{alloc_with_capacity, dmax, smax, smin, Bitmap, FloatPlane, Rect};

pub const HISTOGRAM_BINS: usize = 64;

pub struct QualityMetrics {
    /// Normalized when any pixel contributed, raw (all zero) otherwise.
    pub histogram: [f32; HISTOGRAM_BINS],
    pub masked_pixel_count: f32,
}

fn axis_bin(value: f32) -> usize {
    let v = smin(smax(value, 0.0), 1.0) * 4.0;
    // Swift `Int(Float)` truncates toward zero; `v` is never negative here.
    let i = v as i64;
    (if i < 0 { 0 } else if i > 3 { 3 } else { i }) as usize
}

pub fn quality_metrics(bitmap: &Bitmap, mask: &FloatPlane) -> QualityMetrics {
    let mut histogram = [0f32; HISTOGRAM_BINS];
    let (mut masked, mut total) = (0f32, 0f32);
    for y in 0..bitmap.height as i64 {
        for x in 0..bitmap.width as i64 {
            let weight = mask.get(x, y);
            if weight >= 0.5 {
                masked += 1.0;
            }
            if !(weight > 0.01) {
                continue;
            }
            let Some(c) = bitmap.straight_rgb(x, y, 0.01) else { continue };
            let bin = (axis_bin(c[0]) * 4 + axis_bin(c[1])) * 4 + axis_bin(c[2]);
            histogram[bin] += weight;
            total += weight;
        }
    }
    if total > 0.0 {
        for v in histogram.iter_mut() {
            *v /= total;
        }
    }
    QualityMetrics { histogram, masked_pixel_count: masked }
}

/// Issue bits, in `FaceLayoutReviewIssue` declaration order.
pub mod issue {
    pub const LOW_ESTIMATOR_CONFIDENCE: u32 = 1 << 0;
    pub const HEAD_EXTENDS_TOO_LOW: u32 = 1 << 1;
    pub const HEAD_IS_TOO_LARGE: u32 = 1 << 2;
    pub const EYES_OUTSIDE_HEAD: u32 = 1 << 3;
    pub const EYES_MISALIGNED: u32 = 1 << 4;
    pub const EYES_TOO_CLOSE_OR_FAR: u32 = 1 << 5;
    pub const MOUTH_OUTSIDE_HEAD: u32 = 1 << 6;
    pub const MOUTH_NOT_BELOW_EYES: u32 = 1 << 7;
    pub const MOUTH_FAR_FROM_FACE_AXIS: u32 = 1 << 8;
}

fn subject_bounds(mask: &FloatPlane, image_width: i64, image_height: i64) -> Option<Rect> {
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (mask.width as i64, mask.height as i64, -1i64, -1i64);
    for y in 0..mask.height as i64 {
        for x in 0..mask.width as i64 {
            if mask.get(x, y) > 0.5 {
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            }
        }
    }
    if !(max_x >= min_x && max_y >= min_y) {
        return None;
    }
    let scale_x = image_width as f64 / (mask.width as i64).max(1) as f64;
    let scale_y = image_height as f64 / (mask.height as i64).max(1) as f64;
    Some(Rect {
        x: min_x as f64 * scale_x,
        y: min_y as f64 * scale_y,
        w: (max_x - min_x + 1) as f64 * scale_x,
        h: (max_y - min_y + 1) as f64 * scale_y,
    })
}

/// Returns (issue bits, reviewed confidence).
pub fn review(rects: &[Rect; 4], confidence: f32, mask: &FloatPlane, image_width: i64, image_height: i64) -> (u32, f32) {
    let image_rect = Rect { x: 0.0, y: 0.0, w: image_width as f64, h: image_height as f64 };
    let subject = subject_bounds(mask, image_width, image_height).unwrap_or(image_rect);
    let mut issues = 0u32;
    if confidence < 0.35 {
        issues |= issue::LOW_ESTIMATOR_CONFIDENCE;
    }
    let head = rects[0];
    let head_h = dmax(1.0, head.height());
    let head_w = dmax(1.0, head.width());
    let subject_h = dmax(1.0, subject.height());
    let subject_w = dmax(1.0, subject.width());
    if head.max_y() > subject.min_y() + subject_h * 0.48 {
        issues |= issue::HEAD_EXTENDS_TOO_LOW;
    }
    if head.height() > subject_h * 0.52 || head.width() > subject_w * 0.92 {
        issues |= issue::HEAD_IS_TOO_LARGE;
    }
    let (left, right, mouth) = (rects[1], rects[2], rects[3]);
    let bounds = head.inset(-head_w * 0.02, -head_h * 0.02);
    if !bounds.contains(left.mid_x(), left.mid_y()) || !bounds.contains(right.mid_x(), right.mid_y()) {
        issues |= issue::EYES_OUTSIDE_HEAD;
    }
    if (left.mid_y() - right.mid_y()).abs() > head_h * 0.14 {
        issues |= issue::EYES_MISALIGNED;
    }
    let separation = right.mid_x() - left.mid_x();
    if separation < head_w * 0.12 || separation > head_w * 0.65 {
        issues |= issue::EYES_TOO_CLOSE_OR_FAR;
    }
    if !bounds.contains(mouth.mid_x(), mouth.mid_y()) {
        issues |= issue::MOUTH_OUTSIDE_HEAD;
    }
    let eyes_mid_y = (left.mid_y() + right.mid_y()) / 2.0;
    if mouth.mid_y() <= eyes_mid_y + head_h * 0.04 {
        issues |= issue::MOUTH_NOT_BELOW_EYES;
    }
    let axis_x = (left.mid_x() + right.mid_x()) / 2.0;
    if (mouth.mid_x() - axis_x).abs() > dmax(head_w * 0.15, separation.abs() * 0.55) {
        issues |= issue::MOUTH_FAR_FROM_FACE_AXIS;
    }
    let geometry_count = (issues & !issue::LOW_ESTIMATOR_CONFIDENCE).count_ones();
    let multiplier = std::hint::black_box(0.78f32).powf(std::hint::black_box(geometry_count as f32));
    (issues, smin(smax(confidence * multiplier, 0.0), 1.0))
}

// ------------------------------------------------------- AnimeLandmarkLayout ---

struct Calibration {
    cx: f64,
    cy: f64,
    ws: f64,
    hs: f64,
}

impl Calibration {
    const fn new(cx: f64, cy: f64, ws: f64, hs: f64) -> Self {
        // `max(0.01, scale)` with constant scales above 0.01.
        Self { cx, cy, ws, hs }
    }
    fn apply(&self, s: &Rect) -> Rect {
        let width = s.width() * self.ws;
        let height = s.height() * self.hs;
        let centre_x = s.mid_x() + self.cx * s.width();
        let centre_y = s.mid_y() + self.cy * s.height();
        Rect { x: centre_x - width / 2.0, y: centre_y - height / 2.0, w: width, h: height }
    }
}

const HEAD: Calibration = Calibration::new(0.0443, -0.3656, 1.8395, 1.6966);
const EYE_LEFT: Calibration = Calibration::new(-0.0720, -0.5340, 1.9879, 2.5747);
const EYE_RIGHT: Calibration = Calibration::new(-0.1256, -0.5479, 1.8251, 2.5383);
const MOUTH: Calibration = Calibration::new(-0.0213, 0.0404, 1.7465, 2.6017);

pub const LANDMARK_COUNT: usize = 28;

pub struct LandmarkLayout {
    pub rects: [Rect; 4],
    pub confidence: f32,
    pub eye_left_hidden: bool,
    pub eye_right_hidden: bool,
}

pub const HIDDEN_EYE_SCORE: f32 = 0.72;
pub const VISIBLE_EYE_SCORE: f32 = 0.85;

/// `AnimeLandmarkLayout.hiddenEye(leftEyeScore:rightEyeScore:)`.
pub fn hidden_eye(left: f32, right: f32) -> (bool, bool) {
    if left < HIDDEN_EYE_SCORE && right >= VISIBLE_EYE_SCORE {
        return (true, false);
    }
    if right < HIDDEN_EYE_SCORE && left >= VISIBLE_EYE_SCORE {
        return (false, true);
    }
    (false, false)
}

/// `points` are 28 `(x, y, score)` triples of the chosen detection, the score
/// already defaulted to 1 where the detector gave none.
pub fn landmark_layout(width: f64, height: f64, bbox: [f64; 4], points: &[[f64; 3]]) -> Option<LandmarkLayout> {
    if !(width > 0.0 && height > 0.0) || points.len() != LANDMARK_COUNT {
        return None;
    }
    if points.iter().any(|p| !p[0].is_finite() || !p[1].is_finite()) {
        return None;
    }
    let face = Rect { x: bbox[0], y: bbox[1], w: bbox[2] - bbox[0], h: bbox[3] - bbox[1] };
    if !(face.width() > 1.0 && face.height() > 1.0) {
        return None;
    }
    let hull = |lo: usize, hi: usize| {
        let mut r = Rect { x: points[lo][0], y: points[lo][1], w: 0.0, h: 0.0 };
        for p in &points[lo + 1..=hi] {
            r = r.union(&Rect { x: p[0], y: p[1], w: 0.0, h: 0.0 });
        }
        Rect { x: r.min_x(), y: r.min_y(), w: dmax(r.width(), 1.0), h: dmax(r.height(), 1.0) }
    };
    let bounds = Rect { x: 0.0, y: 0.0, w: width, h: height };
    let head = HEAD.apply(&face).intersection(&bounds);
    if !(head.width() > 1.0 && head.height() > 1.0) {
        return None;
    }
    let mut scores: Vec<f32> = alloc_with_capacity(LANDMARK_COUNT);
    for p in points {
        scores.push(p[2] as f32);
    }
    let mut left_sum = 0f32;
    for s in &scores[11..=16] {
        left_sum += *s;
    }
    let mut right_sum = 0f32;
    for s in &scores[17..=22] {
        right_sum += *s;
    }
    let (hidden_left, hidden_right) = hidden_eye(left_sum / 6.0, right_sum / 6.0);
    let hidden_range = if hidden_left {
        Some(11..=16)
    } else if hidden_right {
        Some(17..=22)
    } else {
        None
    };
    let mut landmark_sum = 0f32;
    let mut read_count = 0f32;
    let mut weakest = f32::INFINITY;
    for (index, score) in scores.iter().enumerate() {
        if hidden_range.as_ref().is_some_and(|range| range.contains(&index)) {
            continue;
        }
        landmark_sum += *score;
        read_count += 1.0;
        if *score < weakest {
            weakest = *score;
        }
    }
    if read_count == 0.0 {
        weakest = 0.0;
    }
    let landmark_score = landmark_sum / read_count;
    let quality = 0.45 + 0.35 * smin(smax((landmark_score - 0.5) / 0.5, 0.0), 1.0)
        + 0.10 * smin(smax((weakest - 0.3) / 0.7, 0.0), 1.0);
    Some(LandmarkLayout {
        rects: [
            head,
            EYE_LEFT.apply(&hull(11, 16)).intersection(&bounds),
            EYE_RIGHT.apply(&hull(17, 22)).intersection(&bounds),
            MOUTH.apply(&hull(24, 27)).intersection(&bounds),
        ],
        confidence: smin(smax(quality, 0.0), 1.0),
        eye_left_hidden: hidden_left,
        eye_right_hidden: hidden_right,
    })
}

