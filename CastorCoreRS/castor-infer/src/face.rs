//! Anime face detection preprocessing and postprocessing, ported from
//! `AnimeFacePipeline.swift` and `AnimeFaceMath.swift` (14d2755).
//!
//! Everything between the three networks lives here: the keep-ratio
//! resize/normalize/pad before `AnimeFaceFeatures`, RPN anchors/decodes and
//! proposals with stable descending sort, per-level NMS then global top
//! 1000, RoIAlign into the `AnimeFaceBoxHead` input, box-head decoding and
//! multiclass NMS, the 1.1-scaled landmark box, the 256 crop/normalize and
//! DARK heatmap decoding. The arithmetic mirrors Swift operation for
//! operation (stable sorts, `smin`/`smax` tie rules, `rounded()` half away
//! from zero, no fused multiply-add), and model answers are checked against
//! the expected shape and finiteness before any value is read, so a wrong
//! answer returns an error instead of panicking or reading out of bounds.

use std::cmp::Ordering;

use castor_rig::image::{smin, smax};

use crate::limits::{self, LimitError};

pub const FEATURES_MODEL: &str = "AnimeFaceFeatures";
pub const BOX_HEAD_MODEL: &str = "AnimeFaceBoxHead";
pub const LANDMARKS_MODEL: &str = "AnimeFaceLandmarks";

pub const FEATURES_MODEL_C: &[u8] = b"AnimeFaceFeatures\0";
pub const BOX_HEAD_MODEL_C: &[u8] = b"AnimeFaceBoxHead\0";
pub const LANDMARKS_MODEL_C: &[u8] = b"AnimeFaceLandmarks\0";

pub const FEATURES_INPUT_C: &[u8] = b"image\0";
pub const BOX_HEAD_INPUT_C: &[u8] = b"roi_features\0";
pub const LANDMARKS_INPUT_C: &[u8] = b"crop\0";

/// Output names requested from `AnimeFaceFeatures`, in hand-off order.
pub const FEATURE_OUTPUT_NAMES: [&str; 14] = [
    "p2", "p3", "p4", "p5",
    "rpn_score0", "rpn_score1", "rpn_score2", "rpn_score3", "rpn_score4",
    "rpn_delta0", "rpn_delta1", "rpn_delta2", "rpn_delta3", "rpn_delta4",
];
pub static FEATURE_OUTPUTS_C: [&[u8]; 14] = [
    b"p2\0", b"p3\0", b"p4\0", b"p5\0",
    b"rpn_score0\0", b"rpn_score1\0", b"rpn_score2\0", b"rpn_score3\0", b"rpn_score4\0",
    b"rpn_delta0\0", b"rpn_delta1\0", b"rpn_delta2\0", b"rpn_delta3\0", b"rpn_delta4\0",
];
pub const BOX_HEAD_OUTPUT_NAMES: [&str; 2] = ["class_logits", "box_deltas"];
pub static BOX_HEAD_OUTPUTS_C: [&[u8]; 2] = [b"class_logits\0", b"box_deltas\0"];
pub const LANDMARK_OUTPUT_NAME: &str = "heatmaps";
pub const LANDMARK_OUTPUT_C: &[u8] = b"heatmaps\0";
pub static LANDMARK_OUTPUTS_C: [&[u8]; 1] = [b"heatmaps\0"];

/// Values written by the final landmark step: box x1, y1, x2, y2, score,
/// then 28 `(x, y, score)` triples.
pub const FACE_RESULT_FLOATS: usize = 5 + 28 * 3;

pub const IMAGE_MEAN: [f32; 3] = [123.675, 116.28, 103.53];
pub const IMAGE_STD: [f32; 3] = [58.395, 57.12, 57.375];
pub const CROP_MEAN: [f32; 3] = [0.485, 0.456, 0.406];
pub const CROP_STD: [f32; 3] = [0.229, 0.224, 0.225];

pub const MAX_PROPOSALS_PER_LEVEL: usize = 1000;
pub const MAX_ROIS: usize = 1000;
pub const MAX_FINAL_BOXES: usize = 100;
pub const RPN_NMS_THRESHOLD: f32 = 0.7;
pub const BOX_NMS_THRESHOLD: f32 = 0.5;
pub const BOX_SCORE_THRESHOLD: f32 = 0.05;
pub const RPN_LEVELS: usize = 5;
pub const FPN_LEVELS: usize = 4;
pub const ROI_CHANNELS: usize = 256;
pub const POOLED: usize = 7;
pub const LANDMARK_COUNT: usize = 28;
pub const LANDMARK_INPUT_SIDE: usize = 256;
pub const HEATMAP_SIZE: usize = 64;

const RPN_STRIDES: [usize; RPN_LEVELS] = [4, 8, 16, 32, 64];
const FPN_STRIDES: [usize; FPN_LEVELS] = [4, 8, 16, 32];

/// Failure from a face-kernel call. `InvalidArgument` covers limits, wrong
/// shapes, non-finite model answers and invalid pointers; `InvalidState` is a
/// call out of hand-off order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaceError {
    InvalidArgument,
    InvalidState,
    Allocation,
}

impl From<LimitError> for FaceError {
    fn from(error: LimitError) -> Self {
        match error {
            LimitError::InvalidArgument => FaceError::InvalidArgument,
            LimitError::Allocation => FaceError::Allocation,
        }
    }
}

/// One lent answer tensor: the caller's Float32 storage and its shape
/// (at most four dimensions, zero-padded).
#[derive(Clone, Copy)]
pub struct TensorRef<'a> {
    pub values: &'a [f32],
    pub rank: usize,
    pub dims: [usize; 4],
}

impl TensorRef<'_> {
    fn matches(&self, expected: &[usize]) -> bool {
        if self.rank != expected.len() || expected.len() > self.dims.len() {
            return false;
        }
        let mut count = 1usize;
        for (index, &dimension) in expected.iter().enumerate() {
            if self.dims[index] != dimension {
                return false;
            }
            let Some(next) = count.checked_mul(dimension) else {
                return false;
            };
            count = next;
        }
        self.values.len() == count
    }
}

/// Active model request described by the work handle.
#[derive(Debug, Clone, Copy)]
pub struct ModelRequest {
    pub model: &'static [u8],
    pub input: &'static [u8],
    pub outputs: &'static [&'static [u8]],
    pub shape: [u32; 4],
    pub rank: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FacePhase {
    FeaturesInput,
    FeaturesAnswer,
    BoxInput,
    BoxAnswer,
    LandmarkInput,
    LandmarkAnswer,
    NoFace,
    FaceReady,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeaturesOutcome {
    BoxHead,
    NoFace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoxOutcome {
    Landmarks,
    NoFace,
}

/// Where an axis-aligned box sits, in pixels (mmdet convention).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Box {
    pub x1: f32,
    pub y1: f32,
    pub x2: f32,
    pub y2: f32,
}

impl Box {
    pub fn width(self) -> f32 {
        self.x2 - self.x1
    }

    pub fn height(self) -> f32 {
        self.y2 - self.y1
    }

    pub fn area(self) -> f32 {
        self.width() * self.height()
    }
}

/// Keep-ratio resize plan shared by the features input and box rescale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImagePlan {
    pub width: usize,
    pub height: usize,
    pub new_width: usize,
    pub new_height: usize,
    pub pad_width: usize,
    pub pad_height: usize,
    pub scale_x: f32,
    pub scale_y: f32,
}

/// `AnimeFacePipeline.detectFaces` resize/normalize/pad arithmetic.
pub fn plan_image(width: usize, height: usize) -> Result<ImagePlan, LimitError> {
    if width == 0 || height == 0 {
        return Err(LimitError::InvalidArgument);
    }
    limits::check_image_dimensions(width, height)?;
    let max_side = width.max(height) as f32;
    let min_side = width.min(height) as f32;
    let factor = smin(1333.0 / max_side, 800.0 / min_side);
    let new_width_f = (width as f32) * factor + 0.5;
    let new_height_f = (height as f32) * factor + 0.5;
    if !new_width_f.is_finite() || !new_height_f.is_finite()
        || new_width_f <= 0.0 || new_height_f <= 0.0
        || new_width_f > 65_535.0 || new_height_f > 65_535.0
    {
        return Err(LimitError::InvalidArgument);
    }
    let new_width = new_width_f as usize;
    let new_height = new_height_f as usize;
    if new_width == 0 || new_height == 0 {
        return Err(LimitError::InvalidArgument);
    }
    let pad_width = (limits::checked_add(new_width, 31)? / 32) * 32;
    let pad_height = (limits::checked_add(new_height, 31)? / 32) * 32;
    limits::check_model_tensor(3, pad_height, pad_width)?;
    if pad_width == 0 || pad_height == 0 || pad_width > u32::MAX as usize || pad_height > u32::MAX as usize {
        return Err(LimitError::InvalidArgument);
    }
    Ok(ImagePlan {
        width,
        height,
        new_width,
        new_height,
        pad_width,
        pad_height,
        scale_x: new_width as f32 / width as f32,
        scale_y: new_height as f32 / height as f32,
    })
}

fn ceil_div(value: usize, divisor: usize) -> Result<usize, LimitError> {
    if divisor == 0 {
        return Err(LimitError::InvalidArgument);
    }
    Ok(limits::checked_add(value, divisor - 1)? / divisor)
}

/// Expected `(height, width)` of an FPN level p2..p5 (index 0..3).
fn fpn_dims(plan: &ImagePlan, level: usize) -> Result<(usize, usize), LimitError> {
    let stride = FPN_STRIDES[level];
    Ok((ceil_div(plan.pad_height, stride)?, ceil_div(plan.pad_width, stride)?))
}

/// Expected `(height, width)` of an RPN level 0..4.
fn rpn_dims(plan: &ImagePlan, level: usize) -> Result<(usize, usize), LimitError> {
    let stride = RPN_STRIDES[level];
    Ok((ceil_div(plan.pad_height, stride)?, ceil_div(plan.pad_width, stride)?))
}

fn filled<T: Clone>(count: usize, value: T) -> Result<Vec<T>, LimitError> {
    let mut values = Vec::new();
    limits::reserve_exact(&mut values, count)?;
    values.resize(count, value);
    Ok(values)
}

/// `AnimeFaceMath.baseAnchors(stride:)`.
pub fn base_anchors(stride: usize) -> [Box; 3] {
    let base = stride as f32;
    let ratios = [0.5f32, 1.0, 2.0];
    let mut anchors = [Box { x1: 0.0, y1: 0.0, x2: 0.0, y2: 0.0 }; 3];
    for (index, ratio) in ratios.iter().enumerate() {
        let height_ratio = ratio.sqrt();
        let width_ratio = 1.0 / height_ratio;
        let w = base * width_ratio * 8.0;
        let h = base * height_ratio * 8.0;
        anchors[index] = Box { x1: -0.5 * w, y1: -0.5 * h, x2: 0.5 * w, y2: 0.5 * h };
    }
    anchors
}

/// `AnimeFaceMath.decode`: `delta2bbox` with clipping.
pub fn decode_box(
    anchor: Box,
    deltas: (f32, f32, f32, f32),
    stds: (f32, f32, f32, f32),
    max_width: f32,
    max_height: f32,
) -> Box {
    let max_ratio = ((16.0f64 / 1000.0) as f32).ln().abs();
    let dx = deltas.0 * stds.0;
    let dy = deltas.1 * stds.1;
    let dw = smin(smax(deltas.2 * stds.2, -max_ratio), max_ratio);
    let dh = smin(smax(deltas.3 * stds.3, -max_ratio), max_ratio);
    let px = (anchor.x1 + anchor.x2) * 0.5;
    let py = (anchor.y1 + anchor.y2) * 0.5;
    let pw = anchor.x2 - anchor.x1;
    let ph = anchor.y2 - anchor.y1;
    let gx = px + pw * dx;
    let gy = py + ph * dy;
    let gw = pw * dw.exp();
    let gh = ph * dh.exp();
    Box {
        x1: smin(smax(gx - gw * 0.5, 0.0), max_width),
        y1: smin(smax(gy - gh * 0.5, 0.0), max_height),
        x2: smin(smax(gx + gw * 0.5, 0.0), max_width),
        y2: smin(smax(gy + gh * 0.5, 0.0), max_height),
    }
}

/// `AnimeFaceMath.iou`.
pub fn iou(a: Box, b: Box) -> f32 {
    let w = smax(0.0, smin(a.x2, b.x2) - smax(a.x1, b.x1));
    let h = smax(0.0, smin(a.y2, b.y2) - smax(a.y1, b.y1));
    let intersection = w * h;
    let union = a.area() + b.area() - intersection;
    if union > 0.0 {
        intersection / union
    } else {
        0.0
    }
}

fn descending(left: f32, right: f32) -> Ordering {
    if left > right {
        Ordering::Less
    } else if left < right {
        Ordering::Greater
    } else {
        Ordering::Equal
    }
}

/// `AnimeFaceMath.nms`: stable descending score order, drop a box when its
/// IoU with an already kept box is strictly greater than `threshold`.
pub fn nms(boxes: &[Box], scores: &[f32], threshold: f32) -> Result<Vec<usize>, LimitError> {
    if boxes.len() != scores.len() {
        return Err(LimitError::InvalidArgument);
    }
    if scores.iter().any(|score| !score.is_finite()) {
        return Err(LimitError::InvalidArgument);
    }
    let count = boxes.len();
    let mut order: Vec<usize> = Vec::new();
    limits::reserve_exact(&mut order, count)?;
    order.extend(0..count);
    order.sort_by(|&a, &b| descending(scores[a], scores[b]));
    let mut suppressed = filled(count, false)?;
    let mut keep: Vec<usize> = Vec::new();
    limits::reserve_exact(&mut keep, count)?;
    for (rank, &i) in order.iter().enumerate() {
        if suppressed[i] {
            continue;
        }
        keep.push(i);
        for &j in &order[rank + 1..] {
            if !suppressed[j] && iou(boxes[i], boxes[j]) > threshold {
                suppressed[j] = true;
            }
        }
    }
    Ok(keep)
}

/// `AnimeFaceMath.roiLevel`: `floor(log2(sqrt(w * h) / 56 + 1e-6))` clamped
/// to the four FPN levels.
pub fn roi_level(box_: Box) -> Result<usize, LimitError> {
    let scale = (box_.width() * box_.height()).sqrt();
    let raw = (scale / 56.0 + 1e-6).log2().floor();
    if !raw.is_finite() || raw.abs() > 1.0e12 {
        return Err(LimitError::InvalidArgument);
    }
    let level = raw as i64;
    Ok(level.clamp(0, (FPN_LEVELS - 1) as i64) as usize)
}

/// One bilinear tap into a channel plane.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tap {
    pub offset: usize,
    pub weight: f32,
}

/// `AnimeFaceMath.roiAlignTaps` with adaptive sampling and `aligned=True`.
/// The returned taps already include the `1 / count` averaging.
pub fn roi_align_taps(
    box_: Box,
    spatial_scale: f32,
    height: usize,
    width: usize,
    pooled: usize,
) -> Result<Vec<Vec<Tap>>, LimitError> {
    if height == 0 || width == 0 || pooled == 0 {
        return Err(LimitError::InvalidArgument);
    }
    if !box_.x1.is_finite() || !box_.y1.is_finite() || !box_.x2.is_finite() || !box_.y2.is_finite()
        || !spatial_scale.is_finite()
    {
        return Err(LimitError::InvalidArgument);
    }
    let start_x = box_.x1 * spatial_scale - 0.5;
    let start_y = box_.y1 * spatial_scale - 0.5;
    let roi_width = box_.x2 * spatial_scale - 0.5 - start_x;
    let roi_height = box_.y2 * spatial_scale - 0.5 - start_y;
    let pooled_f = pooled as f32;
    let bin_width = roi_width / pooled_f;
    let bin_height = roi_height / pooled_f;
    let grid_h_f = (roi_height / pooled_f).ceil();
    let grid_w_f = (roi_width / pooled_f).ceil();
    if !grid_h_f.is_finite() || !grid_w_f.is_finite() || grid_h_f.abs() > 1.0e9 || grid_w_f.abs() > 1.0e9 {
        return Err(LimitError::InvalidArgument);
    }
    // Swift: max(Int(ceil(...)), 0); Int() truncates toward zero.
    let grid_h = (grid_h_f as i64).max(0) as usize;
    let grid_w = (grid_w_f as i64).max(0) as usize;
    let sample_count = limits::checked_mul(grid_h, grid_w)?;
    let count = sample_count.max(1) as f32;
    let scale = 1.0 / count;
    let taps_per_bin = limits::checked_mul(sample_count.max(1), 4)?;
    let mut bins: Vec<Vec<Tap>> = Vec::new();
    limits::reserve_exact(&mut bins, limits::checked_mul(pooled, pooled)?)?;
    for ph in 0..pooled {
        for pw in 0..pooled {
            let mut taps: Vec<Tap> = Vec::new();
            limits::reserve_exact(&mut taps, taps_per_bin)?;
            for iy in 0..grid_h {
                let y = start_y
                    + (ph as f32) * bin_height
                    + ((iy as f32) + 0.5) * bin_height / (grid_h as f32);
                for ix in 0..grid_w {
                    let x = start_x
                        + (pw as f32) * bin_width
                        + ((ix as f32) + 0.5) * bin_width / (grid_w as f32);
                    append_bilinear(y, x, height, width, scale, &mut taps);
                }
            }
            bins.push(taps);
        }
    }
    Ok(bins)
}

fn append_bilinear(
    y_in: f32,
    x_in: f32,
    height: usize,
    width: usize,
    scale: f32,
    taps: &mut Vec<Tap>,
) {
    if y_in < -1.0 || y_in > height as f32 || x_in < -1.0 || x_in > width as f32 {
        return;
    }
    let mut y = smax(y_in, 0.0);
    let mut x = smax(x_in, 0.0);
    let mut y_low = y as i64;
    let mut x_low = x as i64;
    let height_i = height as i64;
    let width_i = width as i64;
    let y_high;
    let x_high;
    if y_low >= height_i - 1 {
        y_low = height_i - 1;
        y_high = y_low;
        y = y_low as f32;
    } else {
        y_high = y_low + 1;
    }
    if x_low >= width_i - 1 {
        x_low = width_i - 1;
        x_high = x_low;
        x = x_low as f32;
    } else {
        x_high = x_low + 1;
    }
    let ly = y - y_low as f32;
    let lx = x - x_low as f32;
    let hy = 1.0 - ly;
    let hx = 1.0 - lx;
    let y_low_u = y_low as usize;
    let y_high_u = y_high as usize;
    let x_low_u = x_low as usize;
    let x_high_u = x_high as usize;
    taps.push(Tap { offset: y_low_u * width + x_low_u, weight: hy * hx * scale });
    taps.push(Tap { offset: y_low_u * width + x_high_u, weight: hy * lx * scale });
    taps.push(Tap { offset: y_high_u * width + x_low_u, weight: ly * hx * scale });
    taps.push(Tap { offset: y_high_u * width + x_high_u, weight: ly * lx * scale });
}

/// `AnimeFaceMath.gaussianKernel`: cv2.getGaussianKernel(11, 0) in Float.
pub fn gaussian_kernel() -> [f32; 11] {
    let size = 11usize;
    let sigma: f32 = 0.3 * ((size - 1) as f32 * 0.5 - 1.0) + 0.8;
    let mut raw = [0.0f32; 11];
    for (i, value) in raw.iter_mut().enumerate() {
        let d = (i as i64 - (size / 2) as i64) as f32;
        *value = (-(d * d) / (2.0 * sigma * sigma)).exp();
    }
    let mut sum = 0.0f32;
    for &value in &raw {
        sum += value;
    }
    let mut kernel = [0.0f32; 11];
    for (i, value) in raw.iter().enumerate() {
        kernel[i] = *value / sum;
    }
    kernel
}

/// `AnimeFaceMath.blur`: separable 11-tap Gaussian with zero padding.
pub fn blur(plane: &[f32], size: usize) -> Result<Vec<f32>, LimitError> {
    if size == 0 {
        return Err(LimitError::InvalidArgument);
    }
    let count = limits::check_image_dimensions(size, size)?;
    if plane.len() != count {
        return Err(LimitError::InvalidArgument);
    }
    let kernel = gaussian_kernel();
    let radius: i64 = (kernel.len() / 2) as i64;
    let size_i = size as i64;
    let mut horizontal = filled(count, 0.0f32)?;
    for y in 0..size {
        for x in 0..size {
            let mut sum = 0.0f32;
            for (k, &weight) in kernel.iter().enumerate() {
                let xx = x as i64 + k as i64 - radius;
                if xx >= 0 && xx < size_i {
                    sum += plane[y * size + xx as usize] * weight;
                }
            }
            horizontal[y * size + x] = sum;
        }
    }
    let mut out = filled(count, 0.0f32)?;
    for y in 0..size {
        for x in 0..size {
            let mut sum = 0.0f32;
            for (k, &weight) in kernel.iter().enumerate() {
                let yy = y as i64 + k as i64 - radius;
                if yy >= 0 && yy < size_i {
                    sum += horizontal[yy as usize * size + x] * weight;
                }
            }
            out[y * size + x] = sum;
        }
    }
    Ok(out)
}

/// `AnimeFaceMath.decodeHeatmap`: argmax (first on ties) then DARK Taylor
/// refinement on the log of the zero-padded, max-preserving Gaussian blur.
pub fn decode_heatmap(heatmap: &[f32], size: usize) -> Result<(f32, f32, f32), LimitError> {
    if size == 0 {
        return Err(LimitError::InvalidArgument);
    }
    let count = limits::check_image_dimensions(size, size)?;
    if heatmap.len() != count {
        return Err(LimitError::InvalidArgument);
    }
    let mut max_value = f32::NEG_INFINITY;
    let mut max_index = 0usize;
    for (index, &value) in heatmap.iter().enumerate() {
        if value > max_value {
            max_value = value;
            max_index = index;
        }
    }
    if !(max_value > 0.0) {
        return Ok((-1.0, -1.0, max_value));
    }
    let mut x = (max_index % size) as f32;
    let mut y = (max_index / size) as f32;
    let blurred = blur(heatmap, size)?;
    let mut blurred_max = f32::NEG_INFINITY;
    for &value in &blurred {
        if value > blurred_max {
            blurred_max = value;
        }
    }
    // Swift blurred.max() ?? 0; the array is never empty (size >= 1).
    if blurred_max == f32::NEG_INFINITY {
        blurred_max = 0.0;
    }
    let gain = if blurred_max > 0.0 { max_value / blurred_max } else { 0.0 };
    let h = |yy: usize, xx: usize| -> f32 { smax(blurred[yy * size + xx] * gain, 1e-10).ln() };
    let px = x as usize;
    let py = y as usize;
    if size > 3 && px > 1 && px < size - 2 && py > 1 && py < size - 2 {
        let dx = 0.5 * (h(py, px + 1) - h(py, px - 1));
        let dy = 0.5 * (h(py + 1, px) - h(py - 1, px));
        let dxx = 0.25 * ((h(py, px + 2) - 2.0 * h(py, px)) + h(py, px - 2));
        let dxy = 0.25
            * (((h(py + 1, px + 1) - h(py - 1, px + 1)) - h(py + 1, px - 1)) + h(py - 1, px - 1));
        let dyy = 0.25 * ((h(py + 2, px) - 2.0 * h(py, px)) + h(py - 2, px));
        let determinant = dxx * dyy - dxy * dxy;
        if determinant != 0.0 {
            x -= (dyy * dx - dxy * dy) / determinant;
            y -= (-dxy * dx + dxx * dy) / determinant;
        }
    }
    Ok((x, y, max_value))
}

fn axis_taps(dst: usize, src: usize, scale: f32) -> (usize, usize, f32) {
    let mut f = (dst as f32 + 0.5) * scale - 0.5;
    let mut i = f.floor() as i64;
    f -= i as f32;
    if i < 0 {
        i = 0;
        f = 0.0;
    }
    if i >= src as i64 - 1 {
        i = src as i64 - 1;
        f = 0.0;
    }
    let i = i.max(0) as usize;
    (i, (i + 1).min(src - 1), f)
}

fn rounded_u8(value: f32) -> u8 {
    let rounded = value.round();
    let clamped = smin(smax(rounded, 0.0), 255.0);
    if clamped <= 0.0 {
        0
    } else if clamped >= 255.0 {
        255
    } else {
        clamped as u8
    }
}

/// `AnimeFaceMath.resize`: cv2.resize INTER_LINEAR on 8-bit RGB, result
/// rounded back to 8 bits.
pub fn resize_into(
    rgb: &[u8],
    width: usize,
    height: usize,
    to_width: usize,
    to_height: usize,
    out: &mut [u8],
) -> Result<(), LimitError> {
    if width == 0 || height == 0 || to_width == 0 || to_height == 0 {
        return Err(LimitError::InvalidArgument);
    }
    let pixels = limits::check_image_dimensions(width, height)?;
    let source_bytes = limits::checked_mul(pixels, 3)?;
    let target_pixels = limits::check_image_dimensions(to_width, to_height)?;
    let target_bytes = limits::checked_mul(target_pixels, 3)?;
    if rgb.len() != source_bytes || out.len() != target_bytes {
        return Err(LimitError::InvalidArgument);
    }
    let scale_x = width as f32 / to_width as f32;
    let scale_y = height as f32 / to_height as f32;
    let mut xs: Vec<(usize, usize, f32)> = Vec::new();
    limits::reserve_exact(&mut xs, to_width)?;
    for x in 0..to_width {
        xs.push(axis_taps(x, width, scale_x));
    }
    let mut ys: Vec<(usize, usize, f32)> = Vec::new();
    limits::reserve_exact(&mut ys, to_height)?;
    for y in 0..to_height {
        ys.push(axis_taps(y, height, scale_y));
    }
    for (y, &(y0, y1, fy)) in ys.iter().enumerate() {
        for (x, &(x0, x1, fx)) in xs.iter().enumerate() {
            for c in 0..3 {
                let a = rgb[(y0 * width + x0) * 3 + c] as f32;
                let b = rgb[(y0 * width + x1) * 3 + c] as f32;
                let d = rgb[(y1 * width + x0) * 3 + c] as f32;
                let e = rgb[(y1 * width + x1) * 3 + c] as f32;
                let top = a + (b - a) * fx;
                let bottom = d + (e - d) * fx;
                out[(y * to_width + x) * 3 + c] = rounded_u8(top + (bottom - top) * fy);
            }
        }
    }
    Ok(())
}

/// Allocating wrapper around `resize_into`.
pub fn resize(
    rgb: &[u8],
    width: usize,
    height: usize,
    to_width: usize,
    to_height: usize,
) -> Result<Vec<u8>, LimitError> {
    if to_width == 0 || to_height == 0 {
        return Err(LimitError::InvalidArgument);
    }
    let target_pixels = limits::check_image_dimensions(to_width, to_height)?;
    let target_bytes = limits::checked_mul(target_pixels, 3)?;
    let mut out = filled(target_bytes, 0u8)?;
    resize_into(rgb, width, height, to_width, to_height, &mut out)?;
    Ok(out)
}

/// `AnimeFaceMath.crop`: cv2.warpAffine with 1/32 sub-pixel quantization and
/// a constant zero border, output rounded back to 8 bits.
pub fn crop_into(
    rgb: &[u8],
    width: usize,
    height: usize,
    centre_x: f32,
    centre_y: f32,
    side: f32,
    output: usize,
    out: &mut [u8],
) -> Result<(), LimitError> {
    if width == 0 || height == 0 || output == 0 {
        return Err(LimitError::InvalidArgument);
    }
    let pixels = limits::check_image_dimensions(width, height)?;
    let source_bytes = limits::checked_mul(pixels, 3)?;
    let target_pixels = limits::check_image_dimensions(output, output)?;
    let target_bytes = limits::checked_mul(target_pixels, 3)?;
    if rgb.len() != source_bytes || out.len() != target_bytes {
        return Err(LimitError::InvalidArgument);
    }
    if !centre_x.is_finite() || !centre_y.is_finite() || !side.is_finite() {
        return Err(LimitError::InvalidArgument);
    }
    let scale = side / output as f32;
    let output_f = output as f32;
    let width_i = width as i64;
    let height_i = height as i64;
    for v in 0..output {
        let sy = (v as f32 - output_f * 0.5) * scale + centre_y;
        let qy = (sy * 32.0).round() / 32.0;
        let y0_f = qy.floor();
        if !y0_f.is_finite() || y0_f.abs() > 9.0e15 {
            return Err(LimitError::InvalidArgument);
        }
        let y0 = y0_f as i64;
        let fy = qy - y0 as f32;
        for u in 0..output {
            let sx = (u as f32 - output_f * 0.5) * scale + centre_x;
            let qx = (sx * 32.0).round() / 32.0;
            let x0_f = qx.floor();
            if !x0_f.is_finite() || x0_f.abs() > 9.0e15 {
                return Err(LimitError::InvalidArgument);
            }
            let x0 = x0_f as i64;
            let fx = qx - x0 as f32;
            for c in 0..3 {
                let pixel = |yy: i64, xx: i64| -> f32 {
                    if yy >= 0 && yy < height_i && xx >= 0 && xx < width_i {
                        rgb[(yy as usize * width + xx as usize) * 3 + c] as f32
                    } else {
                        0.0
                    }
                };
                let top = pixel(y0, x0) * (1.0 - fx) + pixel(y0, x0 + 1) * fx;
                let bottom = pixel(y0 + 1, x0) * (1.0 - fx) + pixel(y0 + 1, x0 + 1) * fx;
                out[(v * output + u) * 3 + c] = rounded_u8(top * (1.0 - fy) + bottom * fy);
            }
        }
    }
    Ok(())
}

/// Allocating wrapper around `crop_into`.
pub fn crop(
    rgb: &[u8],
    width: usize,
    height: usize,
    centre_x: f32,
    centre_y: f32,
    side: f32,
    output: usize,
) -> Result<Vec<u8>, LimitError> {
    if output == 0 {
        return Err(LimitError::InvalidArgument);
    }
    let target_pixels = limits::check_image_dimensions(output, output)?;
    let target_bytes = limits::checked_mul(target_pixels, 3)?;
    let mut out = filled(target_bytes, 0u8)?;
    crop_into(rgb, width, height, centre_x, centre_y, side, output, &mut out)?;
    Ok(out)
}

/// Resize/normalize/pad into the `[1, 3, pad_height, pad_width]` features
/// input. All checks run before `out` is touched.
pub fn prepare_features_input(
    plan: &ImagePlan,
    rgb: &[u8],
    out: &mut [f32],
) -> Result<(), LimitError> {
    let pixels = limits::check_image_dimensions(plan.width, plan.height)?;
    let rgb_bytes = limits::checked_mul(pixels, 3)?;
    let input_values = limits::check_model_tensor(3, plan.pad_height, plan.pad_width)?;
    if rgb.len() != rgb_bytes || out.len() != input_values {
        return Err(LimitError::InvalidArgument);
    }
    let resized = resize(rgb, plan.width, plan.height, plan.new_width, plan.new_height)?;
    out.fill(0.0);
    let pad_w = plan.pad_width;
    let pad_h = plan.pad_height;
    let new_w = plan.new_width;
    let new_h = plan.new_height;
    for c in 0..3 {
        let mean = IMAGE_MEAN[c];
        let std = IMAGE_STD[c];
        for y in 0..new_h {
            for x in 0..new_w {
                out[(c * pad_h + y) * pad_w + x] =
                    (resized[(y * new_w + x) * 3 + c] as f32 - mean) / std;
            }
        }
    }
    Ok(())
}

/// Crop/normalize into the `[1, 3, 256, 256]` landmark model input. All
/// checks run before `out` is touched.
pub fn prepare_landmark_input(
    rgb: &[u8],
    width: usize,
    height: usize,
    centre_x: f32,
    centre_y: f32,
    side: f32,
    out: &mut [f32],
) -> Result<(), LimitError> {
    let side_px = LANDMARK_INPUT_SIDE;
    let input_values = limits::check_model_tensor(3, side_px, side_px)?;
    if out.len() != input_values {
        return Err(LimitError::InvalidArgument);
    }
    let cropped = crop(rgb, width, height, centre_x, centre_y, side, side_px)?;
    for c in 0..3 {
        let mean = CROP_MEAN[c];
        let std = CROP_STD[c];
        for y in 0..side_px {
            for x in 0..side_px {
                out[(c * side_px + y) * side_px + x] =
                    (cropped[(y * side_px + x) * 3 + c] as f32 / 255.0 - mean) / std;
            }
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Candidate {
    score: f32,
    iy: usize,
    ix: usize,
    a: usize,
}

fn validate_features_answer(
    plan: &ImagePlan,
    tensors: &[TensorRef],
) -> Result<(), LimitError> {
    if tensors.len() != 14 {
        return Err(LimitError::InvalidArgument);
    }
    for level in 0..FPN_LEVELS {
        let (h, w) = fpn_dims(plan, level)?;
        if !tensors[level].matches(&[1, ROI_CHANNELS, h, w]) {
            return Err(LimitError::InvalidArgument);
        }
    }
    for level in 0..RPN_LEVELS {
        let (h, w) = rpn_dims(plan, level)?;
        if !tensors[4 + level].matches(&[1, 3, h, w]) {
            return Err(LimitError::InvalidArgument);
        }
        if !tensors[9 + level].matches(&[1, 12, h, w]) {
            return Err(LimitError::InvalidArgument);
        }
    }
    Ok(())
}

fn validate_p_answer(
    plan: &ImagePlan,
    tensors: &[TensorRef],
) -> Result<[(usize, usize); FPN_LEVELS], LimitError> {
    if tensors.len() != FPN_LEVELS {
        return Err(LimitError::InvalidArgument);
    }
    let mut dims = [(0usize, 0usize); FPN_LEVELS];
    for level in 0..FPN_LEVELS {
        let (h, w) = fpn_dims(plan, level)?;
        if !tensors[level].matches(&[1, ROI_CHANNELS, h, w]) {
            return Err(LimitError::InvalidArgument);
        }
        dims[level] = (h, w);
    }
    Ok(dims)
}

/// RPN proposals and batched NMS, returning at most 1000 RoIs in resized
/// image coordinates. `tensors` must have passed `validate_features_answer`
/// and the RPN tensors must be finite.
fn compute_proposals(plan: &ImagePlan, tensors: &[TensorRef]) -> Result<Vec<Box>, LimitError> {
    let mut proposal_boxes: Vec<Box> = Vec::new();
    let mut proposal_scores: Vec<f32> = Vec::new();
    let mut proposal_levels: Vec<usize> = Vec::new();
    let proposal_capacity = limits::checked_mul(RPN_LEVELS, MAX_PROPOSALS_PER_LEVEL)?;
    limits::reserve_exact(&mut proposal_boxes, proposal_capacity)?;
    limits::reserve_exact(&mut proposal_scores, proposal_capacity)?;
    limits::reserve_exact(&mut proposal_levels, proposal_capacity)?;
    let max_width = plan.new_width as f32;
    let max_height = plan.new_height as f32;

    for level in 0..RPN_LEVELS {
        let (score_h, score_w) = rpn_dims(plan, level)?;
        let scores_tensor = tensors[4 + level];
        let deltas_tensor = tensors[9 + level];
        let scores = scores_tensor.values;
        let deltas = deltas_tensor.values;
        let base = base_anchors(RPN_STRIDES[level]);
        let candidate_count = limits::checked_mul(limits::checked_mul(score_h, score_w)?, 3)?;
        limits::check_candidates(candidate_count)?;
        let mut candidates: Vec<Candidate> = Vec::new();
        limits::reserve_exact(&mut candidates, candidate_count)?;
        for iy in 0..score_h {
            for ix in 0..score_w {
                for a in 0..3 {
                    let s = scores[(a * score_h + iy) * score_w + ix];
                    let score = 1.0 / (1.0 + (-s).exp());
                    candidates.push(Candidate { score, iy, ix, a });
                }
            }
        }
        candidates.sort_by(|left, right| descending(left.score, right.score));
        let stride = RPN_STRIDES[level];
        for candidate in candidates.iter().take(MAX_PROPOSALS_PER_LEVEL) {
            let shift_x = (candidate.ix * stride) as f32;
            let shift_y = (candidate.iy * stride) as f32;
            let anchor = base[candidate.a];
            let shifted = Box {
                x1: anchor.x1 + shift_x,
                y1: anchor.y1 + shift_y,
                x2: anchor.x2 + shift_x,
                y2: anchor.y2 + shift_y,
            };
            let d = candidate.a * 4;
            let channel = |offset: usize| -> f32 {
                deltas[(offset * score_h + candidate.iy) * score_w + candidate.ix]
            };
            let box_ = decode_box(
                shifted,
                (channel(d), channel(d + 1), channel(d + 2), channel(d + 3)),
                (1.0, 1.0, 1.0, 1.0),
                max_width,
                max_height,
            );
            if box_.width() > 0.0 && box_.height() > 0.0 {
                proposal_boxes.push(box_);
                proposal_scores.push(candidate.score);
                proposal_levels.push(level);
            }
        }
    }

    let mut kept: Vec<usize> = Vec::new();
    limits::reserve_exact(&mut kept, limits::checked_mul(RPN_LEVELS, MAX_PROPOSALS_PER_LEVEL)?)?;
    for level in 0..RPN_LEVELS {
        let mut indices: Vec<usize> = Vec::new();
        limits::reserve_exact(&mut indices, MAX_PROPOSALS_PER_LEVEL)?;
        for (index, &proposal_level) in proposal_levels.iter().enumerate() {
            if proposal_level == level {
                indices.push(index);
            }
        }
        let mut level_boxes: Vec<Box> = Vec::new();
        let mut level_scores: Vec<f32> = Vec::new();
        limits::reserve_exact(&mut level_boxes, indices.len())?;
        limits::reserve_exact(&mut level_scores, indices.len())?;
        for &index in &indices {
            level_boxes.push(proposal_boxes[index]);
            level_scores.push(proposal_scores[index]);
        }
        let keep = nms(&level_boxes, &level_scores, RPN_NMS_THRESHOLD)?;
        for local in keep {
            kept.push(indices[local]);
        }
    }
    kept.sort_by(|&left, &right| descending(proposal_scores[left], proposal_scores[right]));
    let roi_count = kept.len().min(MAX_ROIS);
    let mut rois: Vec<Box> = Vec::new();
    limits::reserve_exact(&mut rois, roi_count)?;
    for &index in kept.iter().take(MAX_ROIS) {
        rois.push(proposal_boxes[index]);
    }
    Ok(rois)
}

/// Reusable per-image face work state: walks features -> box head ->
/// landmarks and holds only the small state between hand-offs (the plan,
/// proposal boxes, the scaled landmark box and crop parameters).
pub struct FaceSession {
    plan: ImagePlan,
    phase: FacePhase,
    rois: Vec<Box>,
    final_box: Box,
    score: f32,
    centre_x: f32,
    centre_y: f32,
    side: f32,
}

impl FaceSession {
    /// Starts the face pipeline for an RGB image of `width` x `height`.
    pub fn begin(width: usize, height: usize) -> Result<Self, LimitError> {
        let plan = plan_image(width, height)?;
        Ok(Self {
            plan,
            phase: FacePhase::FeaturesInput,
            rois: Vec::new(),
            final_box: Box { x1: 0.0, y1: 0.0, x2: 0.0, y2: 0.0 },
            score: 0.0,
            centre_x: 0.0,
            centre_y: 0.0,
            side: 0.0,
        })
    }

    pub fn phase(&self) -> FacePhase {
        self.phase
    }

    pub fn plan(&self) -> &ImagePlan {
        &self.plan
    }

    /// The active model request for the current phase, if a model should run
    /// next. Finished or no-face states have no request.
    pub fn request(&self) -> Option<ModelRequest> {
        match self.phase {
            FacePhase::FeaturesInput => Some(ModelRequest {
                model: FEATURES_MODEL_C,
                input: FEATURES_INPUT_C,
                outputs: &FEATURE_OUTPUTS_C,
                shape: [1, 3, self.plan.pad_height as u32, self.plan.pad_width as u32],
                rank: 4,
            }),
            FacePhase::BoxInput => Some(ModelRequest {
                model: BOX_HEAD_MODEL_C,
                input: BOX_HEAD_INPUT_C,
                outputs: &BOX_HEAD_OUTPUTS_C,
                shape: [self.rois.len() as u32, ROI_CHANNELS as u32, POOLED as u32, POOLED as u32],
                rank: 4,
            }),
            FacePhase::LandmarkInput => Some(ModelRequest {
                model: LANDMARKS_MODEL_C,
                input: LANDMARKS_INPUT_C,
                outputs: &LANDMARK_OUTPUTS_C,
                shape: [1, 3, LANDMARK_INPUT_SIDE as u32, LANDMARK_INPUT_SIDE as u32],
                rank: 4,
            }),
            _ => None,
        }
    }

    /// Writes the `[1, 3, pad_height, pad_width]` features input directly
    /// into `out`.
    pub fn write_features_input(&mut self, rgb: &[u8], out: &mut [f32]) -> Result<(), FaceError> {
        if self.phase != FacePhase::FeaturesInput {
            return Err(FaceError::InvalidState);
        }
        prepare_features_input(&self.plan, rgb, out)?;
        self.phase = FacePhase::FeaturesAnswer;
        Ok(())
    }

    /// Consumes the lent features answer: validates all 14 tensors, runs RPN
    /// proposals + batched NMS and records the RoIs for RoIAlign. With no
    /// proposals the pipeline finishes with no face and no box head runs.
    pub fn features_finish(&mut self, tensors: &[TensorRef]) -> Result<FeaturesOutcome, FaceError> {
        if self.phase != FacePhase::FeaturesAnswer {
            return Err(FaceError::InvalidState);
        }
        validate_features_answer(&self.plan, tensors)?;
        for tensor in &tensors[4..14] {
            if tensor.values.iter().any(|value| !value.is_finite()) {
                return Err(FaceError::InvalidArgument);
            }
        }
        let rois = compute_proposals(&self.plan, tensors)?;
        if rois.is_empty() {
            self.phase = FacePhase::NoFace;
            return Ok(FeaturesOutcome::NoFace);
        }
        self.rois = rois;
        self.phase = FacePhase::BoxInput;
        Ok(FeaturesOutcome::BoxHead)
    }

    /// Writes the `[N, 256, 7, 7]` box-head input by RoIAlign over the lent
    /// P2..P5 feature maps in the same call, so the feature maps are not
    /// retained.
    pub fn write_box_input(
        &mut self,
        tensors: &[TensorRef],
        out: &mut [f32],
    ) -> Result<(), FaceError> {
        if self.phase != FacePhase::BoxInput {
            return Err(FaceError::InvalidState);
        }
        let dims = validate_p_answer(&self.plan, tensors)?;
        for tensor in tensors {
            if tensor.values.iter().any(|value| !value.is_finite()) {
                return Err(FaceError::InvalidArgument);
            }
        }
        let roi_count = self.rois.len();
        let expected_output = limits::check_model_values(limits::checked_mul(
            limits::checked_mul(roi_count, ROI_CHANNELS)?,
            POOLED * POOLED,
        )?)?;
        if out.len() != expected_output {
            return Err(FaceError::InvalidArgument);
        }
        for (r, &roi) in self.rois.iter().enumerate() {
            let level = roi_level(roi)?;
            let (plane_h, plane_w) = dims[level];
            let plane = tensors[level].values;
            let spatial_scale = 1.0 / RPN_STRIDES[level] as f32;
            let bins = roi_align_taps(roi, spatial_scale, plane_h, plane_w, POOLED)?;
            let channel_size = plane_h * plane_w;
            for c in 0..ROI_CHANNELS {
                let channel = c * channel_size;
                for (bin, taps) in bins.iter().enumerate() {
                    let mut sum = 0.0f32;
                    for tap in taps {
                        // Validated: plane.len() == 256 * channel_size and every
                        // tap offset is inside one channel.
                        let value = unsafe { *plane.get_unchecked(channel + tap.offset) };
                        sum += value * tap.weight;
                    }
                    let index = ((r * ROI_CHANNELS + c) * POOLED + bin / POOLED) * POOLED + bin % POOLED;
                    // Validated: out.len() == roi_count * 256 * 7 * 7.
                    unsafe { *out.get_unchecked_mut(index) = sum };
                }
            }
        }
        self.phase = FacePhase::BoxAnswer;
        Ok(())
    }

    /// Consumes the lent box-head answer (`class_logits` then `box_deltas`):
    /// validates both tensors, decodes boxes, applies the score threshold and
    /// multiclass NMS, then prepares the 1.1-scaled landmark box. With no
    /// box left the pipeline finishes with no face and no landmarks run.
    pub fn box_finish(&mut self, tensors: &[TensorRef]) -> Result<BoxOutcome, FaceError> {
        if self.phase != FacePhase::BoxAnswer {
            return Err(FaceError::InvalidState);
        }
        if tensors.len() != 2 {
            return Err(FaceError::InvalidArgument);
        }
        let n = self.rois.len();
        let logits = &tensors[0];
        let deltas = &tensors[1];
        if !logits.matches(&[n, 2]) || !deltas.matches(&[n, 4]) {
            return Err(FaceError::InvalidArgument);
        }
        if logits.values.iter().any(|value| !value.is_finite())
            || deltas.values.iter().any(|value| !value.is_finite())
        {
            return Err(FaceError::InvalidArgument);
        }
        let mut boxes: Vec<Box> = Vec::new();
        let mut scores: Vec<f32> = Vec::new();
        limits::reserve_exact(&mut boxes, n)?;
        limits::reserve_exact(&mut scores, n)?;
        let max_width = self.plan.new_width as f32;
        let max_height = self.plan.new_height as f32;
        for r in 0..n {
            let face = logits.values[r * 2];
            let background = logits.values[r * 2 + 1];
            let top = smax(face, background);
            let ef = (face - top).exp();
            let eb = (background - top).exp();
            let score = ef / (ef + eb);
            if !(score > BOX_SCORE_THRESHOLD) {
                continue;
            }
            let decoded = decode_box(
                self.rois[r],
                (
                    deltas.values[r * 4],
                    deltas.values[r * 4 + 1],
                    deltas.values[r * 4 + 2],
                    deltas.values[r * 4 + 3],
                ),
                (0.1, 0.1, 0.2, 0.2),
                max_width,
                max_height,
            );
            boxes.push(Box {
                x1: decoded.x1 / self.plan.scale_x,
                y1: decoded.y1 / self.plan.scale_y,
                x2: decoded.x2 / self.plan.scale_x,
                y2: decoded.y2 / self.plan.scale_y,
            });
            scores.push(score);
        }
        if boxes.is_empty() {
            self.phase = FacePhase::NoFace;
            return Ok(BoxOutcome::NoFace);
        }
        let keep = nms(&boxes, &scores, BOX_NMS_THRESHOLD)?;
        let Some(&best) = keep.first() else {
            self.phase = FacePhase::NoFace;
            return Ok(BoxOutcome::NoFace);
        };
        let detection = boxes[best];
        let detection_score = scores[best];
        // LandmarkDetector._update_pred_box: scale by 1.1, with mmdet's +1 size.
        let w = detection.x2 - detection.x1 + 1.0;
        let h = detection.y2 - detection.y1 + 1.0;
        let cx = (detection.x1 + detection.x2) / 2.0;
        let cy = (detection.y1 + detection.y2) / 2.0;
        let w_scaled = w * 1.1;
        let h_scaled = h * 1.1;
        let x1 = cx - w_scaled / 2.0;
        let y1 = cy - h_scaled / 2.0;
        let scaled = Box { x1, y1, x2: x1 + w_scaled, y2: y1 + h_scaled };
        // LandmarkModel.detect crop box.
        let bw = scaled.x2 - scaled.x1;
        let bh = scaled.y2 - scaled.y1;
        let side = smax(bw, bh) * 1.25;
        let centre_x = scaled.x1 + bw * 0.5;
        let centre_y = scaled.y1 + bh * 0.5;
        if !scaled.x1.is_finite()
            || !scaled.y1.is_finite()
            || !scaled.x2.is_finite()
            || !scaled.y2.is_finite()
            || !side.is_finite()
            || !centre_x.is_finite()
            || !centre_y.is_finite()
        {
            return Err(FaceError::InvalidArgument);
        }
        self.final_box = scaled;
        self.score = detection_score;
        self.centre_x = centre_x;
        self.centre_y = centre_y;
        self.side = side;
        self.phase = FacePhase::LandmarkInput;
        Ok(BoxOutcome::Landmarks)
    }

    /// Writes the normalized `[1, 3, 256, 256]` landmark crop directly into
    /// `out`.
    pub fn write_landmark_input(&mut self, rgb: &[u8], out: &mut [f32]) -> Result<(), FaceError> {
        if self.phase != FacePhase::LandmarkInput {
            return Err(FaceError::InvalidState);
        }
        prepare_landmark_input(
            rgb,
            self.plan.width,
            self.plan.height,
            self.centre_x,
            self.centre_y,
            self.side,
            out,
        )?;
        self.phase = FacePhase::LandmarkAnswer;
        Ok(())
    }

    /// Consumes the lent landmarks heatmaps answer (`[1, 28, 64, 64]`),
    /// decodes all 28 heatmaps and writes the 89 result floats (box x1, y1,
    /// x2, y2, detection score, then 28 x/y/score triples) into `out`.
    pub fn landmark_finish(&mut self, tensors: &[TensorRef], out: &mut [f32]) -> Result<(), FaceError> {
        if self.phase != FacePhase::LandmarkAnswer {
            return Err(FaceError::InvalidState);
        }
        if tensors.len() != 1 {
            return Err(FaceError::InvalidArgument);
        }
        let heatmaps = &tensors[0];
        if !heatmaps.matches(&[1, LANDMARK_COUNT, HEATMAP_SIZE, HEATMAP_SIZE]) {
            return Err(FaceError::InvalidArgument);
        }
        if heatmaps.values.iter().any(|value| !value.is_finite()) {
            return Err(FaceError::InvalidArgument);
        }
        if out.len() != FACE_RESULT_FLOATS {
            return Err(FaceError::InvalidArgument);
        }
        let unit = self.side / HEATMAP_SIZE as f32;
        let mut result = [0.0f32; FACE_RESULT_FLOATS];
        result[0] = self.final_box.x1;
        result[1] = self.final_box.y1;
        result[2] = self.final_box.x2;
        result[3] = self.final_box.y2;
        result[4] = self.score;
        let map_size = HEATMAP_SIZE * HEATMAP_SIZE;
        for k in 0..LANDMARK_COUNT {
            let map = &heatmaps.values[k * map_size..(k + 1) * map_size];
            let (decoded_x, decoded_y, decoded_score) = decode_heatmap(map, HEATMAP_SIZE)?;
            result[5 + k * 3] = decoded_x * unit + self.centre_x - self.side * 0.5;
            result[6 + k * 3] = decoded_y * unit + self.centre_y - self.side * 0.5;
            result[7 + k * 3] = decoded_score;
        }
        out.copy_from_slice(&result);
        self.phase = FacePhase::FaceReady;
        Ok(())
    }
}
