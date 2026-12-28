//! Anime character segmentation preprocessing and postprocessing, ported
//! from `AnimeSegmentationPipeline.swift` (14d2755).
//!
//! The Swift arithmetic is mirrored exactly: `downsample` accumulates in
//! `f64`, `resize_crop` and the model input stay in `f32`, `min`/`max` keep
//! Swift's NaN and tie rules, and `rounded()` rounds half away from zero.

use castor_rig::image::{dmax, dmin, smax, smin};

use crate::limits::{self, LimitError};

/// Model name the pipeline expects (Swift `AnimeSegmentationPipeline.modelName`).
pub const MODEL_NAME: &str = "AnimeSegmentation";
/// NUL-terminated forms returned across the C ABI.
pub const MODEL_NAME_C: &[u8] = b"AnimeSegmentation\0";
pub const INPUT_NAME_C: &[u8] = b"image\0";
pub const OUTPUT_NAME_C: &[u8] = b"probability\0";
/// Fixed network input side (Swift `inputSize`).
pub const INPUT_SIZE: usize = 1024;
/// Network input channels (RGB).
pub const INPUT_CHANNELS: usize = 3;
/// Shape requested for the model input: `[1, 3, 1024, 1024]`.
pub const INPUT_SHAPE: [u32; 4] = [1, INPUT_CHANNELS as u32, INPUT_SIZE as u32, INPUT_SIZE as u32];

/// Where the source image sits inside the letterboxed network input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Letterbox {
    pub top: usize,
    pub left: usize,
    pub height: usize,
    pub width: usize,
}

/// `AnimeSegmentationLetterbox(sourceWidth:sourceHeight:size:)`: aspect fit
/// to `size`, centred with floor division.
pub fn letterbox(source_width: usize, source_height: usize, size: usize) -> Result<Letterbox, LimitError> {
    if source_width == 0 || source_height == 0 || size == 0 {
        return Err(LimitError::InvalidArgument);
    }
    limits::check_image_dimensions(source_width, source_height)?;
    limits::check_image_dimensions(size, size)?;
    let (height, width) = if source_height > source_width {
        let width = ((size as f64) * (source_width as f64) / (source_height as f64)) as usize;
        (size, width.max(1))
    } else {
        let height = ((size as f64) * (source_height as f64) / (source_width as f64)) as usize;
        (height.max(1), size)
    };
    let result = Letterbox {
        top: (size - height) / 2,
        left: (size - width) / 2,
        height,
        width,
    };
    validate_box(result, size)?;
    Ok(result)
}

/// Checks that a letterbox crop lies completely inside a `size` square, with
/// every multiplication bounded by the shared image limits.
pub fn validate_box(box_: Letterbox, size: usize) -> Result<(), LimitError> {
    if size == 0 {
        return Err(LimitError::InvalidArgument);
    }
    limits::check_image_dimensions(size, size)?;
    if box_.width == 0 || box_.height == 0 || box_.width > size || box_.height > size {
        return Err(LimitError::InvalidArgument);
    }
    if limits::checked_add(box_.top, box_.height)? > size
        || limits::checked_add(box_.left, box_.width)? > size
    {
        return Err(LimitError::InvalidArgument);
    }
    Ok(())
}

/// Writes the letterboxed RGBA8 pixels as the model's `[1, 3, size, size]`
/// RGB planes (`byte / 255`) with zero padding. All checks run before `out`
/// is touched.
pub fn prepare_input(
    letterboxed: &[u8],
    box_: Letterbox,
    size: usize,
    out: &mut [f32],
) -> Result<(), LimitError> {
    validate_box(box_, size)?;
    let plane = limits::check_image_dimensions(size, size)?;
    let input_values = limits::check_model_tensor(INPUT_CHANNELS, size, size)?;
    let box_pixels = limits::checked_mul(box_.width, box_.height)?;
    let needed_bytes = limits::checked_mul(box_pixels, 4)?;
    if letterboxed.len() != needed_bytes || out.len() != input_values {
        return Err(LimitError::InvalidArgument);
    }
    out.fill(0.0);
    for y in 0..box_.height {
        for x in 0..box_.width {
            let source = (y * box_.width + x) * 4;
            let target = (y + box_.top) * size + (x + box_.left);
            out[target] = letterboxed[source] as f32 / 255.0;
            out[plane + target] = letterboxed[source + 1] as f32 / 255.0;
            out[2 * plane + target] = letterboxed[source + 2] as f32 / 255.0;
        }
    }
    Ok(())
}

/// Bilinear resize of the letterboxed crop back to the source size
/// (cv2.resize's pixel-centre convention), written directly into `out`.
/// All checks run before `out` is touched.
pub fn resize_crop_into(
    values: &[f32],
    size: usize,
    box_: Letterbox,
    width: usize,
    height: usize,
    out: &mut [f32],
) -> Result<(), LimitError> {
    validate_box(box_, size)?;
    let plane = limits::check_image_dimensions(size, size)?;
    if values.len() != plane || width == 0 || height == 0 {
        return Err(LimitError::InvalidArgument);
    }
    let pixels = limits::check_image_dimensions(width, height)?;
    if out.len() != pixels {
        return Err(LimitError::InvalidArgument);
    }
    let scale_x = box_.width as f32 / width as f32;
    let scale_y = box_.height as f32 / height as f32;
    let max_x = (box_.width - 1) as f32;
    let max_y = (box_.height - 1) as f32;
    for y in 0..height {
        let sy = smin(smax((y as f32 + 0.5) * scale_y - 0.5, 0.0), max_y);
        let y0 = sy as usize;
        let y1 = (y0 + 1).min(box_.height - 1);
        let fy = sy - y0 as f32;
        for x in 0..width {
            let sx = smin(smax((x as f32 + 0.5) * scale_x - 0.5, 0.0), max_x);
            let x0 = sx as usize;
            let x1 = (x0 + 1).min(box_.width - 1);
            let fx = sx - x0 as f32;
            let at = |px: usize, py: usize| values[(py + box_.top) * size + px + box_.left];
            let top = at(x0, y0) + (at(x1, y0) - at(x0, y0)) * fx;
            let bottom = at(x0, y1) + (at(x1, y1) - at(x0, y1)) * fx;
            out[y * width + x] = smin(smax(top + (bottom - top) * fy, 0.0), 1.0);
        }
    }
    Ok(())
}

/// Allocating wrapper around `resize_crop_into` for Rust callers and tests.
pub fn resize_crop(
    values: &[f32],
    size: usize,
    box_: Letterbox,
    width: usize,
    height: usize,
) -> Result<Vec<f32>, LimitError> {
    if width == 0 || height == 0 {
        return Err(LimitError::InvalidArgument);
    }
    let mut out = limits::alloc_plane(width, height)?;
    resize_crop_into(values, size, box_, width, height, &mut out)?;
    Ok(out)
}

/// Validates the `probability` model answer and resizes it to the source
/// image. A non-finite value is a failure (never written to `out`).
pub fn finish_probability(
    answer: &[f32],
    box_: Letterbox,
    source_width: usize,
    source_height: usize,
    out: &mut [f32],
) -> Result<(), LimitError> {
    let size = INPUT_SIZE;
    let plane = limits::check_image_dimensions(size, size)?;
    if answer.len() != plane || answer.iter().any(|value| !value.is_finite()) {
        return Err(LimitError::InvalidArgument);
    }
    resize_crop_into(answer, size, box_, source_width, source_height, out)
}

/// `downsample`: area averaging when shrinking (both axes at least 1), or
/// bilinear when enlarging, with `f64` accumulation and weights. Writes into
/// the first `to_width * to_height * 4` bytes of `out`; all checks run before
/// `out` is touched.
pub fn downsample_into(
    rgba: &[u8],
    width: usize,
    height: usize,
    to_width: usize,
    to_height: usize,
    out: &mut [u8],
) -> Result<(), LimitError> {
    if width == 0 || height == 0 || to_width == 0 || to_height == 0 {
        return Err(LimitError::InvalidArgument);
    }
    let source_bytes = limits::check_rgba_bytes(width, height)?;
    let out_bytes = limits::check_rgba_bytes(to_width, to_height)?;
    if rgba.len() < source_bytes || out.len() < out_bytes {
        return Err(LimitError::InvalidArgument);
    }
    let rgba = &rgba[..source_bytes];
    let out = &mut out[..out_bytes];
    let sx = width as f64 / to_width as f64;
    let sy = height as f64 / to_height as f64;
    for y in 0..to_height {
        for x in 0..to_width {
            let mut sum0 = 0.0f64;
            let mut sum1 = 0.0f64;
            let mut sum2 = 0.0f64;
            let mut sum3 = 0.0f64;
            let mut weight = 0.0f64;
            if sx >= 1.0 && sy >= 1.0 {
                let x0 = x as f64 * sx;
                let x1 = x0 + sx;
                let y0 = y as f64 * sy;
                let y1 = y0 + sy;
                let py_start = y0 as usize;
                let py_end = height.min(y1.ceil() as usize);
                let px_start = x0 as usize;
                let px_end = width.min(x1.ceil() as usize);
                for py in py_start..py_end {
                    let wy = dmin((py as f64) + 1.0, y1) - dmax(py as f64, y0);
                    for px in px_start..px_end {
                        let w = wy * (dmin((px as f64) + 1.0, x1) - dmax(px as f64, x0));
                        let i = (py * width + px) * 4;
                        sum0 += w * rgba[i] as f64;
                        sum1 += w * rgba[i + 1] as f64;
                        sum2 += w * rgba[i + 2] as f64;
                        sum3 += w * rgba[i + 3] as f64;
                        weight += w;
                    }
                }
            } else {
                let fx = dmin(dmax((x as f64 + 0.5) * sx - 0.5, 0.0), (width - 1) as f64);
                let fy = dmin(dmax((y as f64 + 0.5) * sy - 0.5, 0.0), (height - 1) as f64);
                let x0 = fx as usize;
                let y0 = fy as usize;
                let x1 = (x0 + 1).min(width - 1);
                let y1 = (y0 + 1).min(height - 1);
                let dx = fx - x0 as f64;
                let dy = fy - y0 as f64;
                let samples = [
                    (x0, y0, (1.0 - dx) * (1.0 - dy)),
                    (x1, y0, dx * (1.0 - dy)),
                    (x0, y1, (1.0 - dx) * dy),
                    (x1, y1, dx * dy),
                ];
                for (px, py, w) in samples {
                    let i = (py * width + px) * 4;
                    sum0 += w * rgba[i] as f64;
                    sum1 += w * rgba[i + 1] as f64;
                    sum2 += w * rgba[i + 2] as f64;
                    sum3 += w * rgba[i + 3] as f64;
                    weight += w;
                }
            }
            let o = (y * to_width + x) * 4;
            let k = if weight > 0.0 { 1.0 / weight } else { 0.0 };
            out[o] = rounded_byte(sum0 * k);
            out[o + 1] = rounded_byte(sum1 * k);
            out[o + 2] = rounded_byte(sum2 * k);
            out[o + 3] = rounded_byte(sum3 * k);
        }
    }
    Ok(())
}

/// Allocating wrapper around `downsample_into` for Rust callers and tests.
pub fn downsample(
    rgba: &[u8],
    width: usize,
    height: usize,
    to_width: usize,
    to_height: usize,
) -> Result<Vec<u8>, LimitError> {
    if width == 0 || height == 0 || to_width == 0 || to_height == 0 {
        return Err(LimitError::InvalidArgument);
    }
    let source_bytes = limits::check_rgba_bytes(width, height)?;
    if rgba.len() < source_bytes {
        return Err(LimitError::InvalidArgument);
    }
    let mut out = limits::alloc_rgba(to_width, to_height)?;
    downsample_into(rgba, width, height, to_width, to_height, &mut out)?;
    Ok(out)
}

/// Swift's `UInt8(min(255, value.rounded()))` for the non-negative sums above.
fn rounded_byte(value: f64) -> u8 {
    let rounded = value.round();
    if rounded <= 0.0 {
        0
    } else if rounded >= 255.0 {
        255
    } else {
        rounded as u8
    }
}
