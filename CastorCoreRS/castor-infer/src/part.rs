//! Part decomposition, ported from `PartDecomposer.swift` (14d2755).
//!
//! The three networks stay on the platform: a `PartSession` is a small state
//! machine that asks the caller for the body student, optionally the head
//! student, then batches of refiner tiles. Inputs are written by Rust into
//! caller storage; answers are lent back pointer-wise and consumed in the
//! same call. All arithmetic mirrors Swift operation for operation (stable
//! comparisons, `smin`/`smax` argument order, explicit rounding modes, no
//! fused multiply-add) and every model answer is checked for its expected
//! length and finite values before its bytes are used.

use std::ffi::{CStr, CString};

use castor_rig::image::{dmin, smax, smin};

use crate::description::{PartModelDescription, Refiner, Student};
use crate::limits::{self, LimitError};
use crate::resampler::{self, Filter};

pub const EMPTY_IMAGE: &str = "The picture has no visible pixels.";
pub const HEAD_PART_TAG: &str = "head";
pub const FACE_PART_TAG: &str = "face";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartError {
    InvalidArgument,
    InvalidState,
    Allocation,
    EmptyImage,
}

impl From<LimitError> for PartError {
    fn from(error: LimitError) -> Self {
        match error {
            LimitError::InvalidArgument => PartError::InvalidArgument,
            LimitError::Allocation => PartError::Allocation,
        }
    }
}

pub struct StudentSpec {
    pub model: String,
    pub onnx: Option<String>,
    pub input: String,
    pub output: String,
    pub height: usize,
    pub width: usize,
    pub tags: Vec<String>,
    pub crop_threshold: Option<f32>,
}

pub struct RefinerSpec {
    pub model: String,
    pub onnx: Option<String>,
    pub input: String,
    pub output: String,
    pub tile: usize,
    pub overlap: usize,
    pub factor: f32,
    pub cull: f32,
}

pub struct PartSpec {
    pub format: i64,
    pub name: String,
    pub version: String,
    pub precision: Option<String>,
    pub canvas_long_side: usize,
    pub canvas_multiple: usize,
    pub body: StudentSpec,
    pub head: StudentSpec,
    pub refiner: RefinerSpec,
    pub draw_order: Vec<String>,
}

/// Owned and validated `PartModelDescription`. Model, input and output names
/// are kept NUL-terminated for the C request getters.
pub struct OwnedDescription {
    pub body_model: CString,
    pub body_input: CString,
    pub body_output: CString,
    pub body_height: usize,
    pub body_width: usize,
    pub body_tags: usize,
    pub body_crop_threshold: Option<f32>,
    pub canvas_long_side: usize,
    pub canvas_multiple: usize,
    pub head_model: CString,
    pub head_input: CString,
    pub head_output: CString,
    pub head_height: usize,
    pub head_width: usize,
    pub head_tags: usize,
    pub head_crop_threshold: Option<f32>,
    pub refiner_model: CString,
    pub refiner_input: CString,
    pub refiner_output: CString,
    pub tile: usize,
    pub overlap: usize,
    pub factor: f32,
    pub cull: f32,
    pub tags: Vec<String>,
    pub draw_order: Vec<String>,
}

fn cstring(value: &str) -> Result<CString, LimitError> {
    CString::new(value).map_err(|_| LimitError::InvalidArgument)
}

impl OwnedDescription {
    pub fn new(spec: PartSpec) -> Result<Self, PartError> {
        {
            let body_tags: Vec<&str> = spec.body.tags.iter().map(String::as_str).collect();
            let head_tags: Vec<&str> = spec.head.tags.iter().map(String::as_str).collect();
            let draw_order: Vec<&str> = spec.draw_order.iter().map(String::as_str).collect();
            let body = Student {
                model: &spec.body.model,
                onnx: spec.body.onnx.as_deref(),
                input: &spec.body.input,
                output: &spec.body.output,
                height: spec.body.height,
                width: spec.body.width,
                tags: &body_tags,
                crop_threshold: spec.body.crop_threshold,
            };
            let head = Student {
                model: &spec.head.model,
                onnx: spec.head.onnx.as_deref(),
                input: &spec.head.input,
                output: &spec.head.output,
                height: spec.head.height,
                width: spec.head.width,
                tags: &head_tags,
                crop_threshold: spec.head.crop_threshold,
            };
            let refiner = Refiner {
                model: &spec.refiner.model,
                onnx: spec.refiner.onnx.as_deref(),
                input: &spec.refiner.input,
                output: &spec.refiner.output,
                tile: spec.refiner.tile,
                overlap: spec.refiner.overlap,
                factor: spec.refiner.factor,
                cull: spec.refiner.cull,
            };
            let description = PartModelDescription {
                format: spec.format,
                name: &spec.name,
                version: &spec.version,
                precision: spec.precision.as_deref(),
                canvas_long_side: spec.canvas_long_side,
                canvas_multiple: spec.canvas_multiple,
                body,
                head,
                refiner,
                draw_order: &draw_order,
            };
            description.validate()?;
        }
        let body_tags = spec.body.tags.len();
        let head_tags = spec.head.tags.len();
        if limits::check_part_counts(body_tags, head_tags)? > limits::MAX_PARTS {
            return Err(PartError::InvalidArgument);
        }
        let mut tags = Vec::new();
        limits::reserve_exact(&mut tags, body_tags + head_tags)?;
        tags.extend(spec.body.tags.iter().cloned());
        tags.extend(spec.head.tags.iter().cloned());
        Ok(Self {
            body_model: cstring(&spec.body.model)?,
            body_input: cstring(&spec.body.input)?,
            body_output: cstring(&spec.body.output)?,
            body_height: spec.body.height,
            body_width: spec.body.width,
            body_tags,
            body_crop_threshold: spec.body.crop_threshold,
            canvas_long_side: spec.canvas_long_side,
            canvas_multiple: spec.canvas_multiple,
            head_model: cstring(&spec.head.model)?,
            head_input: cstring(&spec.head.input)?,
            head_output: cstring(&spec.head.output)?,
            head_height: spec.head.height,
            head_width: spec.head.width,
            head_tags,
            head_crop_threshold: spec.head.crop_threshold,
            refiner_model: cstring(&spec.refiner.model)?,
            refiner_input: cstring(&spec.refiner.input)?,
            refiner_output: cstring(&spec.refiner.output)?,
            tile: spec.refiner.tile,
            overlap: spec.refiner.overlap,
            factor: spec.refiner.factor,
            cull: spec.refiner.cull,
            tags,
            draw_order: spec.draw_order,
        })
    }
}

fn filled_f32(len: usize) -> Result<Vec<f32>, LimitError> {
    limits::check_model_values(len)?;
    let mut values = limits::alloc_values::<f32>(len)?;
    values.resize(len, 0.0);
    Ok(values)
}

fn filled_f32_value(len: usize, value: f32) -> Result<Vec<f32>, LimitError> {
    let mut values = filled_f32(len)?;
    values.fill(value);
    Ok(values)
}

fn copy_f32(slice: &[f32]) -> Result<Vec<f32>, LimitError> {
    limits::check_model_values(slice.len())?;
    let mut values = limits::alloc_values::<f32>(slice.len())?;
    values.extend_from_slice(slice);
    Ok(values)
}

fn filled_u8(len: usize) -> Result<Vec<u8>, LimitError> {
    limits::check_model_values(len)?;
    let mut values = limits::alloc_values::<u8>(len)?;
    values.resize(len, 0);
    Ok(values)
}

fn checked_plane(width: usize, height: usize) -> Result<usize, LimitError> {
    limits::check_image_dimensions(width, height)
}

pub fn check_part_description_inputs(width: usize, height: usize, len: usize) -> Result<usize, LimitError> {
    if width == 0 || height == 0 {
        return Err(LimitError::InvalidArgument);
    }
    let pixels = checked_plane(width, height)?;
    let bytes = limits::checked_mul(pixels, 4)?;
    if len != bytes {
        return Err(LimitError::InvalidArgument);
    }
    Ok(pixels)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PartMapping {
    pub source_width: i64,
    pub source_height: i64,
    pub crop_x: i64,
    pub crop_y: i64,
    pub pad_x: i64,
    pub pad_y: i64,
    pub padded_width: i64,
    pub padded_height: i64,
    pub canvas_width: i64,
    pub canvas_height: i64,
}

#[derive(Debug, Clone, Copy)]
pub struct Region {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

struct Letterbox {
    frame: Vec<f32>,
    scale: f64,
    offset_x: usize,
    offset_y: usize,
    width: usize,
    height: usize,
}

#[derive(Clone, Copy)]
struct HeadContext {
    x1: usize,
    y1: usize,
    x2: usize,
    y2: usize,
    crop_width: usize,
    crop_height: usize,
    side: usize,
    off_x: usize,
    off_y: usize,
}

fn floor_div(a: i64, b: i64) -> i64 {
    let q = a / b;
    if a % b != 0 && (a < 0) != (b < 0) {
        q - 1
    } else {
        q
    }
}

fn premultiplied(rgba: &[u8], width: usize, height: usize) -> Result<Vec<f32>, LimitError> {
    let plane = checked_plane(width, height)?;
    let bytes = limits::checked_mul(plane, 4)?;
    if rgba.len() != bytes {
        return Err(LimitError::InvalidArgument);
    }
    let mut out = filled_f32(limits::checked_mul(4, plane)?)?;
    for i in 0..plane {
        let a = rgba[i * 4 + 3] as i32;
        for c in 0..3 {
            let t = rgba[i * 4 + c] as i32 * a + 128;
            out[c * plane + i] = ((t + (t >> 8)) >> 8) as f32;
        }
        out[3 * plane + i] = a as f32;
    }
    Ok(out)
}

fn straight(planes: &[f32], width: usize, height: usize) -> Result<Vec<u8>, LimitError> {
    let plane = checked_plane(width, height)?;
    let values = limits::checked_mul(4, plane)?;
    if planes.len() != values {
        return Err(LimitError::InvalidArgument);
    }
    let mut out = filled_u8(limits::checked_mul(plane, 4)?)?;
    for i in 0..plane {
        let a = smin(smax(planes[3 * plane + i], 0.0), 255.0) as i32;
        for c in 0..3 {
            let v = smin(smax(planes[c * plane + i], 0.0), 255.0) as i32;
            let value = if a == 0 || a == 255 {
                v
            } else {
                (255 * v / a).min(255)
            };
            out[i * 4 + c] = value as u8;
        }
        out[i * 4 + 3] = a as u8;
    }
    Ok(out)
}

fn planar_float(rgba: &[u8], width: usize, height: usize) -> Result<Vec<f32>, LimitError> {
    let plane = checked_plane(width, height)?;
    let bytes = limits::checked_mul(plane, 4)?;
    if rgba.len() != bytes {
        return Err(LimitError::InvalidArgument);
    }
    let mut out = filled_f32(limits::checked_mul(4, plane)?)?;
    for i in 0..plane {
        for c in 0..4 {
            out[c * plane + i] = rgba[i * 4 + c] as f32 / 255.0;
        }
    }
    Ok(out)
}

fn unpremultiplied(planes: Vec<f32>, count: usize, clip_color: bool) -> Result<Vec<f32>, LimitError> {
    let values = limits::checked_mul(4, count)?;
    if planes.len() != values {
        return Err(LimitError::InvalidArgument);
    }
    let mut out = planes;
    for i in 0..count {
        let a = smin(smax(out[3 * count + i], 0.0), 1.0);
        let original = [out[i], out[count + i], out[2 * count + i]];
        out[3 * count + i] = a;
        for c in 0..3 {
            let mut v = original[c];
            if a > 1.0e-3 {
                v /= smax(a, 1.0e-3);
            }
            out[c * count + i] = if clip_color { smin(smax(v, 0.0), 1.0) } else { v };
        }
    }
    Ok(out)
}

fn factor_down(layer: &[f32], width: usize, height: usize, to_width: usize, to_height: usize) -> Result<Vec<f32>, LimitError> {
    let plane = checked_plane(width, height)?;
    let values = limits::checked_mul(4, plane)?;
    if layer.len() != values {
        return Err(LimitError::InvalidArgument);
    }
    let mut premult = copy_f32(layer)?;
    for i in 0..plane {
        let a = layer[3 * plane + i];
        for c in 0..3 {
            premult[c * plane + i] = layer[c * plane + i] * a;
        }
    }
    let small = resampler::resample(premult, 4, width, height, to_width, to_height, Filter::Box, false)?;
    let count = checked_plane(to_width, to_height)?;
    unpremultiplied(small, count, false)
}

fn factor_up(small: &[f32], width: usize, height: usize, to_width: usize, to_height: usize) -> Result<Vec<f32>, LimitError> {
    let plane = checked_plane(width, height)?;
    if small.len() != limits::checked_mul(4, plane)? {
        return Err(LimitError::InvalidArgument);
    }
    let mut up = resampler::resample_slice(
        small,
        4,
        width,
        height,
        to_width,
        to_height,
        Filter::Bilinear,
        false,
    )?;
    for value in &mut up {
        *value = smin(smax(*value, 0.0), 1.0);
    }
    Ok(up)
}

fn factor_up_alpha(small: &[f32], width: usize, height: usize, to_width: usize, to_height: usize) -> Result<Vec<f32>, LimitError> {
    let plane = checked_plane(width, height)?;
    let values = limits::checked_mul(4, plane)?;
    if small.len() != values {
        return Err(LimitError::InvalidArgument);
    }
    let alpha = &small[3 * plane..4 * plane];
    let mut up = resampler::resample_slice(alpha, 1, width, height, to_width, to_height, Filter::Bilinear, false)?;
    for value in &mut up {
        *value = smin(smax(*value, 0.0), 1.0);
    }
    Ok(up)
}

fn resize_layer(
    grid: &[f32],
    part: usize,
    grid_width: usize,
    grid_height: usize,
    region: Region,
    to_width: usize,
    to_height: usize,
) -> Result<Vec<f32>, LimitError> {
    let plane = checked_plane(grid_width, grid_height)?;
    if region.width == 0
        || region.height == 0
        || region.x > grid_width
        || region.y > grid_height
        || region.width > grid_width - region.x
        || region.height > grid_height - region.y
    {
        return Err(LimitError::InvalidArgument);
    }
    let part_planes = limits::checked_add(limits::checked_mul(part, 4)?, 4)?;
    let needed = limits::checked_mul(part_planes, plane)?;
    if grid.len() < needed {
        return Err(LimitError::InvalidArgument);
    }
    let cut = limits::checked_mul(region.width, region.height)?;
    let cut_values = limits::checked_mul(4, cut)?;
    let mut premult = filled_f32(cut_values)?;
    for y in 0..region.height {
        for x in 0..region.width {
            let g = (y + region.y) * grid_width + x + region.x;
            let i = y * region.width + x;
            let a = grid[(part * 4 + 3) * plane + g];
            for c in 0..3 {
                premult[c * cut + i] = grid[(part * 4 + c) * plane + g] * a;
            }
            premult[3 * cut + i] = a;
        }
    }
    let up = resampler::resample(
        premult,
        4,
        region.width,
        region.height,
        to_width,
        to_height,
        Filter::Bilinear,
        false,
    )?;
    let count = checked_plane(to_width, to_height)?;
    unpremultiplied(up, count, true)
}

fn frame_alpha(layer: &[f32], width: usize, height: usize, box_: &Letterbox, frame_width: usize, frame_height: usize) -> Result<Vec<u8>, LimitError> {
    let plane = checked_plane(width, height)?;
    if layer.len() != limits::checked_mul(4, plane)? {
        return Err(LimitError::InvalidArgument);
    }
    let frame_pixels = checked_plane(frame_width, frame_height)?;
    let mut out = filled_u8(frame_pixels)?;
    let alpha = &layer[3 * plane..4 * plane];
    let fitted = resampler::resample_slice(alpha, 1, width, height, box_.width, box_.height, Filter::Box, false)?;
    for y in 0..box_.height {
        for x in 0..box_.width {
            let value = (smin(smax(fitted[y * box_.width + x], 0.0), 1.0) * 255.0).round_ties_even();
            let index = (y + box_.offset_y) * frame_width + x + box_.offset_x;
            out[index] = value as u8;
        }
    }
    Ok(out)
}

fn head_crop_rule(image_width: i64, image_height: i64, x: i64, y: i64, w: i64, h: i64) -> (i64, i64, i64, i64) {
    let mut x1 = x;
    let mut y1 = y;
    let mut x2 = x + w;
    let mut y2 = y + h;
    if w < image_width / 2 {
        let px = (image_width - x - w).min(x).min(w / 5);
        x1 -= px;
        x2 += px;
    }
    if h < image_height / 2 {
        let py = (image_height - y - h).min(y).min(h / 5);
        y1 -= py;
        y2 += py;
    }
    x1 = x1.max(0).min(image_width);
    x2 = x2.max(0).min(image_width);
    y1 = y1.max(0).min(image_height);
    y2 = y2.max(0).min(image_height);
    (x1, y1, x2, y2)
}

fn tile_positions(length: usize, tile: usize, overlap: usize) -> Result<Vec<usize>, LimitError> {
    if tile == 0 || overlap == 0 || overlap >= tile {
        return Err(LimitError::InvalidArgument);
    }
    if length <= tile {
        let mut positions = Vec::new();
        limits::reserve_exact(&mut positions, 1)?;
        positions.push(0);
        return Ok(positions);
    }
    let end = length - tile;
    let step = tile - overlap;
    let estimate = end / step + 2;
    let mut positions = Vec::new();
    limits::reserve_exact(&mut positions, estimate)?;
    let mut position = 0usize;
    while position < end {
        positions.push(position);
        position = limits::checked_add(position, step)?;
    }
    if positions.last() != Some(&end) {
        positions.push(end);
    }
    Ok(positions)
}

fn feather(tile: usize, overlap: usize, top: bool, bottom: bool, left: bool, right: bool) -> Result<Vec<f32>, LimitError> {
    let tile_values = limits::check_model_tensor(1, tile, tile)?;
    let mut ramp = filled_f32(overlap)?;
    for i in 0..overlap {
        ramp[i] = ((i + 1) as f32) / ((overlap + 1) as f32);
    }
    let mut wy = filled_f32_value(tile, 1.0)?;
    let mut wx = filled_f32_value(tile, 1.0)?;
    for i in 0..overlap {
        if !top {
            wy[i] = ramp[i];
        }
        if !bottom {
            wy[tile - overlap + i] = ramp[overlap - 1 - i];
        }
        if !left {
            wx[i] = ramp[i];
        }
        if !right {
            wx[tile - overlap + i] = ramp[overlap - 1 - i];
        }
    }
    let mut out = filled_f32(tile_values)?;
    for y in 0..tile {
        for x in 0..tile {
            out[y * tile + x] = wy[y] * wx[x];
        }
    }
    Ok(out)
}

fn mix_visible(
    fine: &[f32],
    source: &[f32],
    transmission: &[f32],
    visible: &[f32],
    width: usize,
    height: usize,
) -> Result<Vec<u8>, LimitError> {
    let plane = checked_plane(width, height)?;
    let values = limits::checked_mul(4, plane)?;
    if fine.len() != values || source.len() != values || transmission.len() != plane || visible.len() != plane {
        return Err(LimitError::InvalidArgument);
    }
    let mut out = filled_u8(limits::checked_mul(plane, 4)?)?;
    let f1 = plane;
    let f2 = 2 * plane;
    let f3 = 3 * plane;
    for i in 0..plane {
        let w = transmission[i] * visible[i];
        let iw = 1.0 - w;
        let o = i * 4;
        let r = (w * source[i] + iw * fine[i]) * 255.0 + 0.5;
        let g = (w * source[plane + i] + iw * fine[f1 + i]) * 255.0 + 0.5;
        let b = (w * source[f2 + i] + iw * fine[f2 + i]) * 255.0 + 0.5;
        let a = fine[f3 + i] * 255.0 + 0.5;
        out[o] = smin(smax(r, 0.0), 255.0) as u8;
        out[o + 1] = smin(smax(g, 0.0), 255.0) as u8;
        out[o + 2] = smin(smax(b, 0.0), 255.0) as u8;
        out[o + 3] = smin(smax(a, 0.0), 255.0) as u8;
    }
    Ok(out)
}

fn compute_canvas(
    rgba: &[u8],
    width: usize,
    height: usize,
    long_side: usize,
    multiple: usize,
) -> Result<(Vec<u8>, PartMapping), PartError> {
    check_part_description_inputs(width, height, rgba.len())?;
    let mut min_x = width;
    let mut min_y = height;
    let mut max_x: i64 = -1;
    let mut max_y: i64 = -1;
    for y in 0..height {
        for x in 0..width {
            if rgba[(y * width + x) * 4 + 3] > 0 {
                if x < min_x {
                    min_x = x;
                }
                if x as i64 > max_x {
                    max_x = x as i64;
                }
                if y < min_y {
                    min_y = y;
                }
                if y as i64 > max_y {
                    max_y = y as i64;
                }
            }
        }
    }
    if max_x < 0 {
        return Err(PartError::EmptyImage);
    }
    let max_x = max_x as usize;
    let max_y = max_y as usize;
    let m = (0.02 * height.max(width) as f64) as i64;
    let min_x = min_x as i64;
    let min_y = min_y as i64;
    let max_x = max_x as i64;
    let max_y = max_y as i64;
    let width_i = width as i64;
    let height_i = height as i64;
    let x0 = (min_x - m).max(0);
    let y0 = (min_y - m).max(0);
    let x1 = (max_x + 1 + m).min(width_i);
    let y1 = (max_y + 1 + m).min(height_i);
    let crop_height = y1 - y0;
    let crop_width = x1 - x0;
    let max_crop = crop_height.max(crop_width);
    let scale = max_crop as f64 / long_side as f64;
    let multiple_i = multiple as i64;
    let h_units = (crop_height as f64 / scale / multiple_i as f64).ceil();
    let w_units = (crop_width as f64 / scale / multiple_i as f64).ceil();
    if !h_units.is_finite() || !w_units.is_finite() || h_units < 0.0 || w_units < 0.0 {
        return Err(PartError::InvalidArgument);
    }
    let h_cells = h_units as i64;
    let w_cells = w_units as i64;
    let h_mul = h_cells.checked_mul(multiple_i).ok_or(PartError::InvalidArgument)?;
    let w_mul = w_cells.checked_mul(multiple_i).ok_or(PartError::InvalidArgument)?;
    let canvas_h_i = h_mul.max(multiple_i);
    let canvas_w_i = w_mul.max(multiple_i);
    if canvas_h_i <= 0 || canvas_w_i <= 0 {
        return Err(PartError::InvalidArgument);
    }
    let canvas_w = canvas_w_i as usize;
    let canvas_h = canvas_h_i as usize;
    checked_plane(canvas_w, canvas_h)?;
    limits::check_model_tensor(4, canvas_h, canvas_w)?;
    let padded_h_f = (canvas_h as f64 * scale).round_ties_even();
    let padded_w_f = (canvas_w as f64 * scale).round_ties_even();
    if !padded_h_f.is_finite() || !padded_w_f.is_finite() {
        return Err(PartError::InvalidArgument);
    }
    let padded_h_i = (padded_h_f as i64).max(1);
    let padded_w_i = (padded_w_f as i64).max(1);
    if padded_h_i <= 0 || padded_w_i <= 0 {
        return Err(PartError::InvalidArgument);
    }
    let padded_w = padded_w_i as usize;
    let padded_h = padded_h_i as usize;
    checked_plane(padded_w, padded_h)?;
    let pad_x = floor_div(padded_w_i - crop_width, 2);
    let pad_y = floor_div(padded_h_i - crop_height, 2);
    let padded_pixels = checked_plane(padded_w, padded_h)?;
    let mut padded = filled_u8(limits::checked_mul(padded_pixels, 4)?)?;
    for row in 0..crop_height {
        let py = row + pad_y;
        if py < 0 || py >= padded_h_i {
            continue;
        }
        for col in 0..crop_width {
            let px = col + pad_x;
            if px < 0 || px >= padded_w_i {
                continue;
            }
            let s = ((y0 + row) as usize * width + (x0 + col) as usize) * 4;
            let d = (py as usize * padded_w + px as usize) * 4;
            padded[d..d + 4].copy_from_slice(&rgba[s..s + 4]);
        }
    }
    let premult = premultiplied(&padded, padded_w, padded_h)?;
    let filter = if scale > 1.0 { Filter::Lanczos } else { Filter::Bilinear };
    let resampled = resampler::resample(premult, 4, padded_w, padded_h, canvas_w, canvas_h, filter, true)?;
    let canvas = straight(&resampled, canvas_w, canvas_h)?;
    let mapping = PartMapping {
        source_width: width_i,
        source_height: height_i,
        crop_x: x0,
        crop_y: y0,
        pad_x,
        pad_y,
        padded_width: padded_w_i,
        padded_height: padded_h_i,
        canvas_width: canvas_w_i,
        canvas_height: canvas_h_i,
    };
    Ok((canvas, mapping))
}

fn letterbox(canvas: &[u8], width: usize, height: usize, to_height: usize, to_width: usize) -> Result<Letterbox, PartError> {
    let plane = checked_plane(width, height)?;
    if canvas.len() != limits::checked_mul(plane, 4)? || to_height == 0 || to_width == 0 {
        return Err(PartError::InvalidArgument);
    }
    limits::check_model_tensor(4, to_height, to_width)?;
    let width_f = width as f64;
    let height_f = height as f64;
    let s = dmin(to_height as f64 / height_f, to_width as f64 / width_f);
    if !s.is_finite() || s <= 0.0 {
        return Err(PartError::InvalidArgument);
    }
    let nw_f = (width_f * s).round_ties_even();
    let nh_f = (height_f * s).round_ties_even();
    if !nw_f.is_finite() || !nh_f.is_finite() {
        return Err(PartError::InvalidArgument);
    }
    let nw = (nw_f as i64).max(1) as usize;
    let nh = (nh_f as i64).max(1) as usize;
    if nw > to_width || nh > to_height || nw == 0 || nh == 0 {
        return Err(PartError::InvalidArgument);
    }
    let ox = (to_width - nw) / 2;
    let oy = (to_height - nh) / 2;
    let premult = premultiplied(canvas, width, height)?;
    let resized_planes = resampler::resample(premult, 4, width, height, nw, nh, Filter::Lanczos, true)?;
    let resized = straight(&resized_planes, nw, nh)?;
    let frame_values = limits::check_model_tensor(4, to_height, to_width)?;
    let mut frame = filled_f32(frame_values)?;
    let frame_plane = to_width * to_height;
    for y in 0..nh {
        for x in 0..nw {
            for c in 0..4 {
                frame[c * frame_plane + (y + oy) * to_width + x + ox] =
                    resized[(y * nw + x) * 4 + c] as f32 / 255.0;
            }
        }
    }
    Ok(Letterbox {
        frame,
        scale: s,
        offset_x: ox,
        offset_y: oy,
        width: nw,
        height: nh,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RefineKind {
    Order,
    BodyHead,
    Missing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sequence {
    Order(usize),
    BodyHead(bool),
    Missing(usize),
    Done,
}

struct RefinerJob {
    x0: usize,
    y0: usize,
    feather: Vec<f32>,
}

struct RefinerRun {
    part: usize,
    kind: RefineKind,
    coarse: Vec<f32>,
    other: Vec<f32>,
    phase_x: Vec<f32>,
    phase_y: Vec<f32>,
    padded_w: usize,
    padded_h: usize,
    weights: Vec<f32>,
    jobs: Vec<RefinerJob>,
    accumulated: Vec<f32>,
}

struct RefinerStage {
    top1: Vec<f32>,
    top2: Vec<f32>,
    sum: Vec<f32>,
    source: Vec<f32>,
    transmission: Vec<f32>,
    visible: Vec<f32>,
    output: Vec<Vec<u8>>,
    order: Vec<usize>,
    transmission_at_face: Option<Vec<f32>>,
    tiles: usize,
    sequence: Sequence,
    run: Option<RefinerRun>,
}

enum PreparedRefine {
    Culled { coarse: Vec<f32> },
    Running(RefinerRun),
}

enum Phase {
    BodyInput,
    BodyAnswer,
    HeadInput,
    HeadAnswer,
    RefinerInput { batch_start: usize, batch_count: usize, next_item: usize },
    RefinerAnswer { batch_start: usize, batch_count: usize },
    Done,
}

/// Active model request described by the part session.
#[derive(Debug, Clone, Copy)]
pub struct PartRequest<'a> {
    pub model: &'a CStr,
    pub input: &'a CStr,
    pub output: &'a CStr,
    pub shape: [u32; 4],
    pub rank: usize,
    pub batch_count: u32,
}

/// Metadata copied out when the session finishes (`CastorInferPartInfo`).
#[derive(Debug, Clone, Copy)]
pub struct PartInfo {
    pub canvas_width: u32,
    pub canvas_height: u32,
    pub part_count: u32,
    pub has_head_box: bool,
    pub head_box: [i64; 4],
    pub mapping: PartMapping,
    pub refiner_tiles: u32,
    pub has_depth_input: bool,
    pub depth_frame_width: u32,
    pub depth_frame_height: u32,
    pub depth_offset_x: i64,
    pub depth_offset_y: i64,
    pub depth_fitted_width: u32,
    pub depth_fitted_height: u32,
    pub depth_canvas_width: u32,
    pub depth_canvas_height: u32,
}

pub struct PartSession {
    desc: OwnedDescription,
    tags: Vec<String>,
    body_head_index: usize,
    w: usize,
    h: usize,
    mapping: PartMapping,
    canvas: Vec<u8>,
    box_: Letterbox,
    keeps_depth_input: bool,
    refiner_batch: usize,
    small_w: usize,
    small_h: usize,
    small: Vec<Vec<f32>>,
    depth_alphas: Vec<Vec<u8>>,
    head_box: Option<[i64; 4]>,
    head_ctx: Option<HeadContext>,
    phase: Phase,
    refiner: Option<RefinerStage>,
}

impl PartSession {
    pub fn begin(
        desc: OwnedDescription,
        rgba: &[u8],
        width: usize,
        height: usize,
        keeps_depth_input: bool,
        refiner_batch: usize,
    ) -> Result<Self, PartError> {
        check_part_description_inputs(width, height, rgba.len())?;
        let batch = refiner_batch.max(1);
        if batch > limits::MAX_TILES {
            return Err(PartError::InvalidArgument);
        }
        let (canvas, mapping) = compute_canvas(
            rgba,
            width,
            height,
            desc.canvas_long_side,
            desc.canvas_multiple,
        )?;
        let w = mapping.canvas_width as usize;
        let h = mapping.canvas_height as usize;
        let box_ = letterbox(&canvas, w, h, desc.body_height, desc.body_width)?;
        let tags = desc.tags.clone_fallible()?;
        let body_head_index = desc.tags[..desc.body_tags]
            .iter()
            .position(|tag| tag == HEAD_PART_TAG)
            .ok_or(PartError::InvalidArgument)?;
        Ok(Self {
            desc,
            tags,
            body_head_index,
            w,
            h,
            mapping,
            canvas,
            box_,
            keeps_depth_input,
            refiner_batch: batch,
            small_w: 0,
            small_h: 0,
            small: Vec::new(),
            depth_alphas: Vec::new(),
            head_box: None,
            head_ctx: None,
            phase: Phase::BodyInput,
            refiner: None,
        })
    }

    pub fn request(&self) -> Option<PartRequest<'_>> {
        match self.phase {
            Phase::BodyInput => Some(PartRequest {
                model: self.desc.body_model.as_c_str(),
                input: self.desc.body_input.as_c_str(),
                output: self.desc.body_output.as_c_str(),
                shape: [1, 4, self.desc.body_height as u32, self.desc.body_width as u32],
                rank: 4,
                batch_count: 1,
            }),
            Phase::HeadInput => Some(PartRequest {
                model: self.desc.head_model.as_c_str(),
                input: self.desc.head_input.as_c_str(),
                output: self.desc.head_output.as_c_str(),
                shape: [1, 4, self.desc.head_height as u32, self.desc.head_width as u32],
                rank: 4,
                batch_count: 1,
            }),
            Phase::RefinerInput { batch_count, .. } => Some(PartRequest {
                model: self.desc.refiner_model.as_c_str(),
                input: self.desc.refiner_input.as_c_str(),
                output: self.desc.refiner_output.as_c_str(),
                shape: [1, 12, self.desc.tile as u32, self.desc.tile as u32],
                rank: 4,
                batch_count: batch_count as u32,
            }),
            _ => None,
        }
    }

    pub fn is_done(&self) -> bool {
        matches!(self.phase, Phase::Done)
    }

    pub fn write_body_input(&mut self, out: &mut [f32]) -> Result<(), PartError> {
        if !matches!(self.phase, Phase::BodyInput) {
            return Err(PartError::InvalidState);
        }
        let expected = limits::check_model_tensor(4, self.desc.body_height, self.desc.body_width)?;
        if out.len() != expected {
            return Err(PartError::InvalidArgument);
        }
        out.copy_from_slice(&self.box_.frame);
        self.phase = Phase::BodyAnswer;
        Ok(())
    }

    pub fn body_finish(&mut self, answer: &[f32]) -> Result<(), PartError> {
        if !matches!(self.phase, Phase::BodyAnswer) {
            return Err(PartError::InvalidState);
        }
        let expected = limits::check_model_tensor(4 * self.desc.body_tags, self.desc.body_height, self.desc.body_width)?;
        if answer.len() != expected {
            return Err(PartError::InvalidArgument);
        }
        if answer.iter().any(|value| !value.is_finite()) {
            return Err(PartError::InvalidArgument);
        }
        let w = self.w;
        let h = self.h;
        let factor = self.desc.factor;
        if !factor.is_finite() || factor <= 0.0 {
            return Err(PartError::InvalidArgument);
        }
        let small_w = (((w as f64) / (factor as f64)).round_ties_even() as i64).max(1) as usize;
        let small_h = (((h as f64) / (factor as f64)).round_ties_even() as i64).max(1) as usize;
        checked_plane(small_w, small_h)?;
        limits::check_model_tensor(4, small_h, small_w)?;
        self.small_w = small_w;
        self.small_h = small_h;
        let total_tags = self.tags.len();
        let mut small: Vec<Vec<f32>> = Vec::new();
        limits::reserve_exact(&mut small, total_tags)?;
        let mut depth_alphas: Vec<Vec<u8>> = Vec::new();
        if self.keeps_depth_input {
            limits::reserve_exact(&mut depth_alphas, total_tags)?;
        }
        let body_region = Region {
            x: self.box_.offset_x,
            y: self.box_.offset_y,
            width: self.box_.width,
            height: self.box_.height,
        };
        for k in 0..self.desc.body_tags {
            let layer = resize_layer(
                answer,
                k,
                self.desc.body_width,
                self.desc.body_height,
                body_region,
                w,
                h,
            )?;
            if self.keeps_depth_input {
                depth_alphas.push(frame_alpha(
                    &layer,
                    w,
                    h,
                    &self.box_,
                    self.desc.body_width,
                    self.desc.body_height,
                )?);
            }
            small.push(factor_down(&layer, w, h, small_w, small_h)?);
        }
        let body_plane = limits::checked_mul(self.desc.body_width, self.desc.body_height)?;
        let alpha_base = limits::checked_mul(self.body_head_index * 4 + 3, body_plane)?;
        let threshold = self.desc.head_crop_threshold.unwrap_or(15.0f32 / 255.0f32);
        let mut min_x = usize::MAX;
        let mut min_y = usize::MAX;
        let mut max_x: i64 = -1;
        let mut max_y: i64 = -1;
        let mut count = 0usize;
        for y in 0..self.box_.height {
            for x in 0..self.box_.width {
                let index = alpha_base + (y + self.box_.offset_y) * self.desc.body_width + x + self.box_.offset_x;
                let value = answer[index];
                if value > threshold {
                    count += 1;
                    min_x = min_x.min(x);
                    max_x = max_x.max(x as i64);
                    min_y = min_y.min(y);
                    max_y = max_y.max(y as i64);
                }
            }
        }
        let mut head_started = false;
        if count >= 4 {
            let s = self.box_.scale;
            let x = (min_x as f64 / s) as i64;
            let y = (min_y as f64 / s) as i64;
            let bw = ((max_x + 1 - min_x as i64) as f64 / s) as i64;
            let bh = ((max_y + 1 - min_y as i64) as f64 / s) as i64;
            let (x1, y1, x2, y2) = head_crop_rule(w as i64, h as i64, x, y, bw, bh);
            let crop_width = x2 - x1;
            let crop_height = y2 - y1;
            if crop_width > 0 && crop_height > 0 {
                let side = crop_width.max(crop_height);
                let off_x = (side - crop_width) / 2;
                let off_y = (side - crop_height) / 2;
                if side <= 0
                    || x1 < 0
                    || y1 < 0
                    || x2 > w as i64
                    || y2 > h as i64
                    || x1 + crop_width > w as i64
                    || y1 + crop_height > h as i64
                {
                    return Err(PartError::InvalidArgument);
                }
                let side_u = side as usize;
                checked_plane(side_u, side_u)?;
                limits::check_rgba_bytes(side_u, side_u)?;
                let ctx = HeadContext {
                    x1: x1 as usize,
                    y1: y1 as usize,
                    x2: x2 as usize,
                    y2: y2 as usize,
                    crop_width: crop_width as usize,
                    crop_height: crop_height as usize,
                    side: side_u,
                    off_x: off_x as usize,
                    off_y: off_y as usize,
                };
                self.head_ctx = Some(ctx);
                self.phase = Phase::HeadInput;
                head_started = true;
            }
        }
        self.small = small;
        self.depth_alphas = depth_alphas;
        if head_started {
            return Ok(());
        }
        // No head model: the head parts start as zeros.
        for _ in 0..self.desc.head_tags {
            self.small.push(filled_f32(limits::checked_mul(4, small_w * small_h)?)?);
        }
        self.init_refiner()
    }

    pub fn write_head_input(&mut self, out: &mut [f32]) -> Result<(), PartError> {
        if !matches!(self.phase, Phase::HeadInput) {
            return Err(PartError::InvalidState);
        }
        let expected = limits::check_model_tensor(4, self.desc.head_height, self.desc.head_width)?;
        if out.len() != expected {
            return Err(PartError::InvalidArgument);
        }
        let ctx = self.head_ctx.ok_or(PartError::InvalidState)?;
        let head_w = self.desc.head_width;
        let head_h = self.desc.head_height;
        let side = ctx.side;
        let square_pixels = checked_plane(side, side)?;
        let mut square = filled_u8(limits::checked_mul(square_pixels, 4)?)?;
        if ctx.x1 + ctx.crop_width > self.w || ctx.y1 + ctx.crop_height > self.h {
            return Err(PartError::InvalidArgument);
        }
        if ctx.off_x + ctx.crop_width > side || ctx.off_y + ctx.crop_height > side {
            return Err(PartError::InvalidArgument);
        }
        for row in 0..ctx.crop_height {
            let src = ((ctx.y1 + row) * self.w + ctx.x1) * 4;
            let dst = ((ctx.off_y + row) * side + ctx.off_x) * 4;
            let count = ctx.crop_width * 4;
            square[dst..dst + count].copy_from_slice(&self.canvas[src..src + count]);
        }
        let premult = premultiplied(&square, side, side)?;
        let resampled = resampler::resample(premult, 4, side, side, head_w, head_h, Filter::Lanczos, true)?;
        let resized = straight(&resampled, head_w, head_h)?;
        let planar = planar_float(&resized, head_w, head_h)?;
        out.copy_from_slice(&planar);
        self.phase = Phase::HeadAnswer;
        Ok(())
    }

    pub fn head_finish(&mut self, answer: &[f32]) -> Result<(), PartError> {
        if !matches!(self.phase, Phase::HeadAnswer) {
            return Err(PartError::InvalidState);
        }
        let expected = limits::check_model_tensor(4 * self.desc.head_tags, self.desc.head_height, self.desc.head_width)?;
        if answer.len() != expected {
            return Err(PartError::InvalidArgument);
        }
        if answer.iter().any(|value| !value.is_finite()) {
            return Err(PartError::InvalidArgument);
        }
        let ctx = self.head_ctx.take().ok_or(PartError::InvalidState)?;
        let w = self.w;
        let h = self.h;
        let plane = checked_plane(w, h)?;
        let full = Region {
            x: 0,
            y: 0,
            width: self.desc.head_width,
            height: self.desc.head_height,
        };
        let mut head_small: Vec<Vec<f32>> = Vec::new();
        limits::reserve_exact(&mut head_small, self.desc.head_tags)?;
        for k in 0..self.desc.head_tags {
            let up = resize_layer(
                answer,
                k,
                self.desc.head_width,
                self.desc.head_height,
                full,
                ctx.side,
                ctx.side,
            )?;
            let mut layer = filled_f32(limits::checked_mul(4, plane)?)?;
            for c in 0..4 {
                for row in 0..ctx.crop_height {
                    let src = c * ctx.side * ctx.side + (ctx.off_y + row) * ctx.side + ctx.off_x;
                    let dst = c * w * h + (ctx.y1 + row) * w + ctx.x1;
                    for i in 0..ctx.crop_width {
                        layer[dst + i] = up[src + i];
                    }
                }
            }
            if self.keeps_depth_input {
                self.depth_alphas.push(frame_alpha(
                    &layer,
                    w,
                    h,
                    &self.box_,
                    self.desc.body_width,
                    self.desc.body_height,
                )?);
            }
            head_small.push(factor_down(&layer, w, h, self.small_w, self.small_h)?);
        }
        for small in head_small {
            self.small.push(small);
        }
        self.head_box = Some([ctx.x1 as i64, ctx.y1 as i64, ctx.x2 as i64, ctx.y2 as i64]);
        self.init_refiner()
    }

    fn init_refiner(&mut self) -> Result<(), PartError> {
        let w = self.w;
        let h = self.h;
        let plane = checked_plane(w, h)?;
        let tags_count = self.tags.len();
        if self.small.len() != tags_count {
            return Err(PartError::InvalidState);
        }
        let mut top1 = filled_f32(plane)?;
        let mut top2 = filled_f32(plane)?;
        let mut sum = filled_f32(plane)?;
        for k in 0..tags_count {
            if k == self.body_head_index {
                continue;
            }
            let alpha = factor_up_alpha(&self.small[k], self.small_w, self.small_h, w, h)?;
            for i in 0..plane {
                let a = alpha[i];
                sum[i] += a;
                if a > top1[i] {
                    top2[i] = top1[i];
                    top1[i] = a;
                } else if a > top2[i] {
                    top2[i] = a;
                }
            }
        }
        let source = planar_float(&self.canvas, w, h)?;
        let transmission = filled_f32_value(plane, 1.0)?;
        let mut visible = filled_f32(plane)?;
        for i in 0..plane {
            let value = (source[3 * plane + i] - 0.3) / 0.4;
            visible[i] = smin(smax(value, 0.0), 1.0);
        }
        let mut output: Vec<Vec<u8>> = Vec::new();
        limits::reserve_exact(&mut output, tags_count)?;
        output.resize_with(tags_count, Vec::new);
        let mut order: Vec<usize> = Vec::new();
        limits::reserve_exact(&mut order, self.desc.draw_order.len())?;
        for tag in self.desc.draw_order.iter().rev() {
            if let Some(index) = self.tags.iter().position(|t| t == tag) {
                order.push(index);
            }
        }
        self.refiner = Some(RefinerStage {
            top1,
            top2,
            sum,
            source,
            transmission,
            visible,
            output,
            order,
            transmission_at_face: None,
            tiles: 0,
            sequence: Sequence::Order(0),
            run: None,
        });
        self.pump_refiner()
    }

    fn prepare_refine(&self, part: usize, kind: RefineKind) -> Result<PreparedRefine, PartError> {
        let stage = self.refiner.as_ref().ok_or(PartError::InvalidState)?;
        let w = self.w;
        let h = self.h;
        let plane = checked_plane(w, h)?;
        let small = self.small.get(part).ok_or(PartError::InvalidArgument)?;
        let coarse = factor_up(small, self.small_w, self.small_h, w, h)?;
        let mut other = filled_f32(plane)?;
        let mut max_alpha = 0.0f32;
        let is_body_head = kind == RefineKind::BodyHead;
        for i in 0..plane {
            let a = coarse[3 * plane + i];
            if a > max_alpha {
                max_alpha = a;
            }
            if is_body_head {
                other[i] = stage.top1[i];
            } else {
                let t1 = stage.top1[i];
                let diff = (t1 - a).abs();
                other[i] = if diff <= 1.0e-8f32 + 1.0e-5f32 * a.abs() {
                    stage.top2[i]
                } else {
                    t1
                };
            }
        }
        if !(max_alpha >= self.desc.cull) {
            return Ok(PreparedRefine::Culled { coarse });
        }
        let tile = self.desc.tile;
        let overlap = self.desc.overlap;
        let padded_h = h + if tile > h { tile - h } else { 0 };
        let padded_w = w + if tile > w { tile - w } else { 0 };
        checked_plane(padded_w, padded_h)?;
        limits::check_model_values(limits::checked_mul(4, limits::checked_mul(padded_w, padded_h)?)?)?;
        let factor = self.desc.factor;
        let mut phase_y = filled_f32(padded_h)?;
        for y in 0..padded_h {
            let v = (y as f32 + 0.5) / factor;
            phase_y[y] = (v - v.floor()) * 2.0 - 1.0;
        }
        let mut phase_x = filled_f32(padded_w)?;
        for x in 0..padded_w {
            let v = (x as f32 + 0.5) / factor;
            phase_x[x] = (v - v.floor()) * 2.0 - 1.0;
        }
        let padded_plane = limits::checked_mul(padded_w, padded_h)?;
        let mut weights = filled_f32(padded_plane)?;
        let ys = tile_positions(padded_h, tile, overlap)?;
        let xs = tile_positions(padded_w, tile, overlap)?;
        let candidate_count = limits::checked_mul(ys.len(), xs.len())?;
        if candidate_count > limits::MAX_TILES {
            return Err(PartError::InvalidArgument);
        }
        let mut jobs: Vec<RefinerJob> = Vec::new();
        limits::reserve_exact(&mut jobs, candidate_count)?;
        let mut job_feather_error = None;
        for (yi, &y0) in ys.iter().enumerate() {
            for (xi, &x0) in xs.iter().enumerate() {
                let feather_values = feather(
                    tile,
                    overlap,
                    yi == 0,
                    yi + 1 == ys.len(),
                    xi == 0,
                    xi + 1 == xs.len(),
                );
                let feather = match feather_values {
                    Ok(value) => value,
                    Err(error) => {
                        job_feather_error = Some(error);
                        break;
                    }
                };
                let mut tile_max = 0.0f32;
                for ty in 0..tile {
                    let py = y0 + ty;
                    let weight_row = py * padded_w + x0;
                    let f_row = ty * tile;
                    let alpha_row = py.min(h - 1) * w;
                    for tx in 0..tile {
                        weights[weight_row + tx] += feather[f_row + tx];
                        let v = coarse[3 * plane + alpha_row + (x0 + tx).min(w - 1)];
                        if v > tile_max {
                            tile_max = v;
                        }
                    }
                }
                if tile_max < self.desc.cull {
                    continue;
                }
                let total_tiles = limits::checked_add(stage.tiles, jobs.len())?;
                if total_tiles >= limits::MAX_TILES {
                    return Err(PartError::InvalidArgument);
                }
                jobs.push(RefinerJob { x0, y0, feather });
            }
            if job_feather_error.is_some() {
                break;
            }
        }
        if let Some(error) = job_feather_error {
            return Err(error.into());
        }
        let accumulated_len = limits::checked_mul(4, padded_plane)?;
        let accumulated = filled_f32(accumulated_len)?;
        Ok(PreparedRefine::Running(RefinerRun {
            part,
            kind,
            coarse,
            other,
            phase_x,
            phase_y,
            padded_w,
            padded_h,
            weights,
            jobs,
            accumulated,
        }))
    }

    fn compute_fine(run: &RefinerRun, width: usize, height: usize) -> Result<Vec<f32>, PartError> {
        let plane = checked_plane(width, height)?;
        let padded_plane = limits::checked_mul(run.padded_w, run.padded_h)?;
        let mut fine = filled_f32(limits::checked_mul(4, plane)?)?;
        for y in 0..height {
            let p_row = y * run.padded_w;
            let d_row = y * width;
            for x in 0..width {
                let p = p_row + x;
                let weight = run.weights[p];
                let denom = if weight > 1.0e-6f32 { weight } else { 1.0e-6f32 };
                let d = d_row + x;
                for c in 0..4 {
                    fine[c * plane + d] = run.accumulated[c * padded_plane + p] / denom;
                }
            }
        }
        Ok(fine)
    }

    fn apply_refine_result(
        &mut self,
        part: usize,
        kind: RefineKind,
        fine: Vec<f32>,
        ran: usize,
    ) -> Result<(), PartError> {
        let w = self.w;
        let h = self.h;
        let plane = checked_plane(w, h)?;
        let stage = self.refiner.as_mut().ok_or(PartError::InvalidState)?;
        stage.tiles = limits::checked_add(stage.tiles, ran)?;
        if stage.tiles > limits::MAX_TILES {
            return Err(PartError::InvalidArgument);
        }
        let mixed = match kind {
            RefineKind::Order => {
                let result = mix_visible(&fine, &stage.source, &stage.transmission, &stage.visible, w, h)?;
                let alpha_offset = 3 * plane;
                for i in 0..plane {
                    stage.transmission[i] *= 1.0 - fine[alpha_offset + i];
                }
                result
            }
            RefineKind::BodyHead => {
                let zeros;
                let transmission: &[f32] = if let Some(snapshot) = stage.transmission_at_face.as_deref() {
                    snapshot
                } else {
                    zeros = filled_f32(plane)?;
                    &zeros
                };
                mix_visible(&fine, &stage.source, transmission, &stage.visible, w, h)?
            }
            RefineKind::Missing => {
                let zeros = filled_f32(plane)?;
                mix_visible(&fine, &stage.source, &zeros, &stage.visible, w, h)?
            }
        };
        stage.output[part] = mixed;
        Ok(())
    }

    fn pump_refiner(&mut self) -> Result<(), PartError> {
        loop {
            let next: Option<(usize, RefineKind)> = {
                let stage = self.refiner.as_mut().ok_or(PartError::InvalidState)?;
                if stage.run.is_some() {
                    return Ok(());
                }
                let mut chosen = None;
                loop {
                    match stage.sequence {
                        Sequence::Order(pos) => {
                            if pos >= stage.order.len() {
                                stage.sequence = Sequence::BodyHead(false);
                                continue;
                            }
                            let k = stage.order[pos];
                            stage.sequence = Sequence::Order(pos + 1);
                            if k == self.body_head_index {
                                continue;
                            }
                            if self.tags.get(k).map(String::as_str) == Some(FACE_PART_TAG) {
                                stage.transmission_at_face = Some(copy_f32(&stage.transmission)?);
                            }
                            chosen = Some((k, RefineKind::Order));
                            break;
                        }
                        Sequence::BodyHead(done) => {
                            if done {
                                stage.sequence = Sequence::Missing(0);
                                continue;
                            }
                            stage.sequence = Sequence::BodyHead(true);
                            chosen = Some((self.body_head_index, RefineKind::BodyHead));
                            break;
                        }
                        Sequence::Missing(pos) => {
                            let mut p = pos;
                            while p < self.tags.len() && !stage.output[p].is_empty() {
                                p += 1;
                            }
                            if p >= self.tags.len() {
                                stage.sequence = Sequence::Done;
                                break;
                            }
                            stage.sequence = Sequence::Missing(p + 1);
                            chosen = Some((p, RefineKind::Missing));
                            break;
                        }
                        Sequence::Done => break,
                    }
                }
                chosen
            };
            let Some((part, kind)) = next else {
                self.phase = Phase::Done;
                return Ok(());
            };
            match self.prepare_refine(part, kind)? {
                PreparedRefine::Culled { coarse } => {
                    self.apply_refine_result(part, kind, coarse, 0)?;
                }
                PreparedRefine::Running(run) => {
                    if run.jobs.is_empty() {
                        let fine = Self::compute_fine(&run, self.w, self.h)?;
                        self.apply_refine_result(part, kind, fine, 0)?;
                        continue;
                    }
                    let batch_count = run.jobs.len().min(self.refiner_batch);
                    self.refiner.as_mut().ok_or(PartError::InvalidState)?.run = Some(run);
                    self.phase = Phase::RefinerInput { batch_start: 0, batch_count, next_item: 0 };
                    return Ok(());
                }
            }
        }
    }

    pub fn write_refiner_input(&mut self, item: u32, out: &mut [f32]) -> Result<(), PartError> {
        let (batch_start, batch_count, next_item) = match self.phase {
            Phase::RefinerInput { batch_start, batch_count, next_item } => (batch_start, batch_count, next_item),
            _ => return Err(PartError::InvalidState),
        };
        let item = item as usize;
        if item != next_item || item >= batch_count {
            return Err(PartError::InvalidArgument);
        }
        let tile = self.desc.tile;
        let expected = limits::check_model_tensor(12, tile, tile)?;
        if out.len() != expected {
            return Err(PartError::InvalidArgument);
        }
        let job_index = batch_start + item;
        let w = self.w;
        let h = self.h;
        let plane = checked_plane(w, h)?;
        {
            let stage = self.refiner.as_ref().ok_or(PartError::InvalidState)?;
            let run = stage.run.as_ref().ok_or(PartError::InvalidState)?;
            let job = run.jobs.get(job_index).ok_or(PartError::InvalidState)?;
            fill_tile_input(
                out,
                &stage.source,
                &run.coarse,
                &run.other,
                &stage.sum,
                &run.phase_x,
                &run.phase_y,
                job,
                w,
                h,
                plane,
                tile,
            )?;
        }
        let next = next_item + 1;
        if next == batch_count {
            self.phase = Phase::RefinerAnswer { batch_start, batch_count };
        } else {
            self.phase = Phase::RefinerInput { batch_start, batch_count, next_item: next };
        }
        Ok(())
    }

    pub fn refiner_finish(&mut self, answers: &[&[f32]]) -> Result<(), PartError> {
        let (batch_start, batch_count) = match self.phase {
            Phase::RefinerAnswer { batch_start, batch_count } => (batch_start, batch_count),
            _ => return Err(PartError::InvalidState),
        };
        if answers.len() > batch_count {
            return Err(PartError::InvalidArgument);
        }
        let tile = self.desc.tile;
        let tile_plane = limits::check_model_tensor(1, tile, tile)?;
        let expected = limits::checked_mul(4, tile_plane)?;
        for answer in answers {
            if answer.len() != expected || answer.iter().any(|value| !value.is_finite()) {
                return Err(PartError::InvalidArgument);
            }
        }
        let w = self.w;
        let h = self.h;
        let batch_len = {
            let stage = self.refiner.as_mut().ok_or(PartError::InvalidState)?;
            let run = stage.run.as_mut().ok_or(PartError::InvalidState)?;
            if batch_start + batch_count > run.jobs.len() {
                return Err(PartError::InvalidState);
            }
            let padded_plane = limits::checked_mul(run.padded_w, run.padded_h)?;
            for (offset, answer) in answers.iter().enumerate() {
                let job = &run.jobs[batch_start + offset];
                for c in 0..4 {
                    let out_plane = c * tile_plane;
                    let acc_plane = c * padded_plane;
                    for ty in 0..tile {
                        let f_row = ty * tile;
                        let out_row = out_plane + ty * tile;
                        let acc_row = acc_plane + (job.y0 + ty) * run.padded_w + job.x0;
                        for tx in 0..tile {
                            run.accumulated[acc_row + tx] += answer[out_row + tx] * job.feather[f_row + tx];
                        }
                    }
                }
            }
            let next_start = batch_start + batch_count;
            if next_start < run.jobs.len() {
                let remaining = run.jobs.len() - next_start;
                let next_count = remaining.min(self.refiner_batch);
                self.phase = Phase::RefinerInput { batch_start: next_start, batch_count: next_count, next_item: 0 };
                return Ok(());
            }
            run.jobs.len()
        };
        let run = self.refiner.as_mut().ok_or(PartError::InvalidState)?.run.take().ok_or(PartError::InvalidState)?;
        let part = run.part;
        let kind = run.kind;
        let ran = batch_len;
        let fine = Self::compute_fine(&run, w, h)?;
        // `run` (coarse, other, phase, weights, jobs, accumulated) is dropped
        // here before mixing, like Swift's refine returning.
        drop(run);
        self.apply_refine_result(part, kind, fine, ran)?;
        self.pump_refiner()
    }

    pub fn info(&self) -> Result<PartInfo, PartError> {
        if !self.is_done() {
            return Err(PartError::InvalidState);
        }
        let has_depth = self.keeps_depth_input;
        let (head_box, has_head_box) = match self.head_box {
            Some(values) => (values, true),
            None => ([0, 0, 0, 0], false),
        };
        let tiles = self
            .refiner
            .as_ref()
            .map(|stage| stage.tiles)
            .unwrap_or(0);
        let tiles_u32 = u32::try_from(tiles).map_err(|_| PartError::InvalidArgument)?;
        Ok(PartInfo {
            canvas_width: self.w as u32,
            canvas_height: self.h as u32,
            part_count: self.tags.len() as u32,
            has_head_box,
            head_box,
            mapping: self.mapping,
            refiner_tiles: tiles_u32,
            has_depth_input: has_depth,
            depth_frame_width: self.desc.body_width as u32,
            depth_frame_height: self.desc.body_height as u32,
            depth_offset_x: self.box_.offset_x as i64,
            depth_offset_y: self.box_.offset_y as i64,
            depth_fitted_width: self.box_.width as u32,
            depth_fitted_height: self.box_.height as u32,
            depth_canvas_width: self.w as u32,
            depth_canvas_height: self.h as u32,
        })
    }

    pub fn take_layer(&mut self, index: usize, out: &mut [u8]) -> Result<(), PartError> {
        if !self.is_done() {
            return Err(PartError::InvalidState);
        }
        let expected = limits::checked_mul(checked_plane(self.w, self.h)?, 4)?;
        if out.len() != expected {
            return Err(PartError::InvalidArgument);
        }
        let stage = self.refiner.as_mut().ok_or(PartError::InvalidState)?;
        let layer = stage.output.get_mut(index).ok_or(PartError::InvalidArgument)?;
        if layer.len() != expected {
            return Err(PartError::InvalidState);
        }
        out.copy_from_slice(layer);
        *layer = Vec::new();
        Ok(())
    }

    pub fn take_canvas(&mut self, out: &mut [u8]) -> Result<(), PartError> {
        if !self.is_done() {
            return Err(PartError::InvalidState);
        }
        let expected = limits::checked_mul(checked_plane(self.w, self.h)?, 4)?;
        if out.len() != expected || self.canvas.len() != expected {
            return Err(PartError::InvalidArgument);
        }
        out.copy_from_slice(&self.canvas);
        self.canvas = Vec::new();
        Ok(())
    }

    pub fn take_depth_picture(&mut self, out: &mut [f32]) -> Result<(), PartError> {
        if !self.is_done() || !self.keeps_depth_input {
            return Err(PartError::InvalidState);
        }
        let expected = limits::check_model_tensor(4, self.desc.body_height, self.desc.body_width)?;
        if out.len() != expected || self.box_.frame.len() != expected {
            return Err(PartError::InvalidArgument);
        }
        out.copy_from_slice(&self.box_.frame);
        self.box_.frame = Vec::new();
        Ok(())
    }

    pub fn take_depth_alpha(&mut self, index: usize, out: &mut [u8]) -> Result<(), PartError> {
        if !self.is_done() || !self.keeps_depth_input {
            return Err(PartError::InvalidState);
        }
        let pixels = limits::check_model_tensor(1, self.desc.body_height, self.desc.body_width)?;
        if out.len() != pixels || index >= self.tags.len() {
            return Err(PartError::InvalidArgument);
        }
        if self.depth_alphas.len() < self.tags.len() {
            let mut zeros = filled_u8(pixels)?;
            zeros.resize(pixels, 0);
            self.depth_alphas.push(zeros);
            let missing = self.tags.len() - self.depth_alphas.len();
            if missing > 0 {
                limits::reserve_exact(&mut self.depth_alphas, missing)?;
                for _ in 0..missing {
                    let mut zeros = filled_u8(pixels)?;
                    zeros.resize(pixels, 0);
                    self.depth_alphas.push(zeros);
                }
            }
        }
        let alpha = self.depth_alphas.get_mut(index).ok_or(PartError::InvalidArgument)?;
        if alpha.len() != pixels {
            return Err(PartError::InvalidState);
        }
        out.copy_from_slice(alpha);
        *alpha = Vec::new();
        Ok(())
    }
}

trait CloneTags {
    fn clone_fallible(&self) -> Result<Vec<String>, PartError>;
}

impl CloneTags for Vec<String> {
    fn clone_fallible(&self) -> Result<Vec<String>, PartError> {
        let mut out = Vec::new();
        limits::reserve_exact(&mut out, self.len())?;
        out.extend(self.iter().cloned());
        Ok(out)
    }
}

fn fill_tile_input(
    out: &mut [f32],
    source: &[f32],
    coarse: &[f32],
    other: &[f32],
    sum: &[f32],
    phase_x: &[f32],
    phase_y: &[f32],
    job: &RefinerJob,
    w: usize,
    h: usize,
    plane: usize,
    tile: usize,
) -> Result<(), PartError> {
    let tile_plane = limits::check_model_tensor(1, tile, tile)?;
    let expected = limits::checked_mul(12, tile_plane)?;
    if out.len() != expected
        || source.len() != limits::checked_mul(4, plane)?
        || coarse.len() != limits::checked_mul(4, plane)?
        || other.len() != plane
        || sum.len() != plane
        || phase_y.len() < job.y0 + tile
        || phase_x.len() < job.x0 + tile
    {
        return Err(PartError::InvalidArgument);
    }
    let copy_w = (w as i64 - job.x0 as i64).clamp(0, tile as i64) as usize;
    for c in 0..4 {
        for ty in 0..tile {
            let sy = (job.y0 + ty).min(h - 1);
            let s_row = c * plane + sy * w + job.x0;
            let c_row = c * plane + sy * w + job.x0;
            let s_dst = c * tile_plane + ty * tile;
            let c_dst = (4 + c) * tile_plane + ty * tile;
            if copy_w > 0 {
                out[s_dst..s_dst + copy_w].copy_from_slice(&source[s_row..s_row + copy_w]);
                out[c_dst..c_dst + copy_w].copy_from_slice(&coarse[c_row..c_row + copy_w]);
                if copy_w < tile {
                    let s_last = source[s_row + copy_w - 1];
                    let c_last = coarse[c_row + copy_w - 1];
                    for tx in copy_w..tile {
                        out[s_dst + tx] = s_last;
                        out[c_dst + tx] = c_last;
                    }
                }
            } else {
                let s_zero = source[s_row];
                let c_zero = coarse[c_row];
                for tx in 0..tile {
                    out[s_dst + tx] = s_zero;
                    out[c_dst + tx] = c_zero;
                }
            }
        }
    }
    for ty in 0..tile {
        let sy = (job.y0 + ty).min(h - 1);
        let o_row = sy * w + job.x0;
        let o_dst = 8 * tile_plane + ty * tile;
        let sum_dst = 9 * tile_plane + ty * tile;
        if copy_w > 0 {
            out[o_dst..o_dst + copy_w].copy_from_slice(&other[o_row..o_row + copy_w]);
            out[sum_dst..sum_dst + copy_w].copy_from_slice(&sum[o_row..o_row + copy_w]);
            if copy_w < tile {
                let o_last = other[o_row + copy_w - 1];
                let s_last = sum[o_row + copy_w - 1];
                for tx in copy_w..tile {
                    out[o_dst + tx] = o_last;
                    out[sum_dst + tx] = s_last;
                }
            }
        } else {
            let o_zero = other[o_row];
            let s_zero = sum[o_row];
            for tx in 0..tile {
                out[o_dst + tx] = o_zero;
                out[sum_dst + tx] = s_zero;
            }
        }
    }
    for ty in 0..tile {
        let v = phase_y[job.y0 + ty];
        let row = 10 * tile_plane + ty * tile;
        for tx in 0..tile {
            out[row + tx] = v;
        }
    }
    for tx in 0..tile {
        let v = phase_x[job.x0 + tx];
        for ty in 0..tile {
            out[11 * tile_plane + ty * tile + tx] = v;
        }
    }
    Ok(())
}
