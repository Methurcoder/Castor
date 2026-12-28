//! Pillow-compatible separable resampling, ported from
//! `PartResampler.swift` (14d2755).
//!
//! Coefficients are computed in `f64` and rounded to `f32` once, weights are
//! accumulated in `f32` in the same order as Swift, and 8-bit passes round
//! half away from zero and clamp to 0...255 between passes. The two passes
//! run vertical first only when the height shrinks by more than twice as much
//! as the width (Pillow's order), because intermediate 8-bit rounding makes
//! the order observable.

use castor_rig::image::{smax, smin};

use crate::limits::{self, LimitError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    Box,
    Bilinear,
    Lanczos,
}

impl Filter {
    fn support(self) -> f64 {
        match self {
            Filter::Box => 0.5,
            Filter::Bilinear => 1.0,
            Filter::Lanczos => 3.0,
        }
    }

    fn weight(self, x: f64) -> f64 {
        match self {
            Filter::Box => {
                if x > -0.5 && x <= 0.5 {
                    1.0
                } else {
                    0.0
                }
            }
            Filter::Bilinear => {
                let ax = x.abs();
                if ax < 1.0 {
                    1.0 - ax
                } else {
                    0.0
                }
            }
            Filter::Lanczos => {
                if !(x > -3.0 && x < 3.0) {
                    return 0.0;
                }
                sinc(x) * sinc(x / 3.0)
            }
        }
    }
}

fn sinc(x: f64) -> f64 {
    if x == 0.0 {
        return 1.0;
    }
    let p = x * std::f64::consts::PI;
    p.sin() / p
}

#[derive(Debug, Clone)]
pub struct Coefficients {
    pub starts: Vec<usize>,
    pub counts: Vec<usize>,
    pub weights: Vec<f32>,
    pub kernel: usize,
}

fn check_dimension(value: usize) -> Result<(), LimitError> {
    if value == 0 || value > limits::MAX_IMAGE_SIDE {
        return Err(LimitError::InvalidArgument);
    }
    Ok(())
}

/// Pillow's `precompute_coeffs`: starts, counts and normalized weights per
/// output sample, computed in Double and finally rounded to Float.
pub fn coefficients(in_size: usize, out_size: usize, filter: Filter) -> Result<Coefficients, LimitError> {
    check_dimension(in_size)?;
    check_dimension(out_size)?;
    let scale = in_size as f64 / out_size as f64;
    let filter_scale = if scale > 1.0 { scale } else { 1.0 };
    let support = filter.support() * filter_scale;
    let kernel_f = support.ceil();
    if !kernel_f.is_finite() || kernel_f < 0.0 || kernel_f > 1.0e7 {
        return Err(LimitError::InvalidArgument);
    }
    let kernel = (kernel_f as usize)
        .checked_mul(2)
        .and_then(|value| value.checked_add(1))
        .ok_or(LimitError::InvalidArgument)?;
    let weights_len = limits::checked_mul(out_size, kernel)?;
    limits::check_model_values(weights_len)?;

    let mut starts = limits::alloc_values::<usize>(out_size)?;
    starts.resize(out_size, 0);
    let mut counts = limits::alloc_values::<usize>(out_size)?;
    counts.resize(out_size, 0);
    let mut weights = limits::alloc_values::<f32>(weights_len)?;
    weights.resize(weights_len, 0.0);
    let ss = 1.0 / filter_scale;
    let in_size_i = in_size as i64;
    for xx in 0..out_size {
        let center = (xx as f64 + 0.5) * scale;
        // Swift's Int(...) truncates toward zero, as in Pillow's C cast.
        let mut xmin_i = (center - support + 0.5) as i64;
        if xmin_i < 0 {
            xmin_i = 0;
        }
        let mut xmax_i = (center + support + 0.5) as i64;
        if xmax_i > in_size_i {
            xmax_i = in_size_i;
        }
        xmax_i -= xmin_i;
        let row_len = if xmax_i > 0 { xmax_i as usize } else { 0 };
        if row_len > in_size {
            return Err(LimitError::InvalidArgument);
        }
        let mut row = limits::alloc_values::<f64>(row_len)?;
        row.resize(row_len, 0.0);
        let mut total = 0.0f64;
        for x in 0..row_len {
            let w = filter.weight((x as f64 + xmin_i as f64 - center + 0.5) * ss);
            row[x] = w;
            total += w;
        }
        for x in 0..row_len {
            weights[xx * kernel + x] = if total != 0.0 { row[x] / total } else { row[x] } as f32;
        }
        starts[xx] = xmin_i as usize;
        let count = if xmax_i > 0 { xmax_i as usize } else { 0 };
        counts[xx] = count.min(kernel);
    }
    Ok(Coefficients { starts, counts, weights, kernel })
}

fn check_values(channels: usize, width: usize, height: usize) -> Result<usize, LimitError> {
    if channels == 0 {
        return Err(LimitError::InvalidArgument);
    }
    let pixels = limits::check_image_dimensions(width, height)?;
    let values = limits::checked_mul(channels, pixels)?;
    limits::check_model_values(values)
}

fn filled_f32(len: usize) -> Result<Vec<f32>, LimitError> {
    limits::check_model_values(len)?;
    let mut values = limits::alloc_values::<f32>(len)?;
    values.resize(len, 0.0);
    Ok(values)
}

fn horizontal(
    planes: Vec<f32>,
    channels: usize,
    in_width: usize,
    out_width: usize,
    height: usize,
    filter: Filter,
    eight_bit: bool,
) -> Result<Vec<f32>, LimitError> {
    if out_width == in_width {
        return Ok(planes);
    }
    check_values(channels, in_width, height)?;
    check_values(channels, out_width, height)?;
    if planes.len() != channels * in_width * height {
        return Err(LimitError::InvalidArgument);
    }
    let c = coefficients(in_width, out_width, filter)?;
    let out_len = limits::checked_mul(limits::checked_mul(channels, out_width)?, height)?;
    let mut out = filled_f32(out_len)?;
    let rows = limits::checked_mul(channels, height)?;
    for row in 0..rows {
        let src_row = row * in_width;
        let dst_row = row * out_width;
        for x in 0..out_width {
            let start = c.starts[x];
            let count = c.counts[x];
            let base = x * c.kernel;
            let mut sum = 0.0f32;
            for k in 0..count {
                sum += planes[src_row + start + k] * c.weights[base + k];
            }
            out[dst_row + x] = if eight_bit {
                smin(smax(sum.round(), 0.0), 255.0)
            } else {
                sum
            };
        }
    }
    Ok(out)
}

fn vertical(
    planes: Vec<f32>,
    channels: usize,
    width: usize,
    in_height: usize,
    out_height: usize,
    filter: Filter,
    eight_bit: bool,
) -> Result<Vec<f32>, LimitError> {
    if out_height == in_height {
        return Ok(planes);
    }
    check_values(channels, width, in_height)?;
    check_values(channels, width, out_height)?;
    if planes.len() != channels * width * in_height {
        return Err(LimitError::InvalidArgument);
    }
    let c = coefficients(in_height, out_height, filter)?;
    let out_len = limits::checked_mul(limits::checked_mul(channels, width)?, out_height)?;
    let mut out = filled_f32(out_len)?;
    for plane in 0..channels {
        let src_plane = plane * width * in_height;
        let dst_plane = plane * width * out_height;
        for y in 0..out_height {
            let start = c.starts[y];
            let count = c.counts[y];
            let base = y * c.kernel;
            let dst_row = dst_plane + y * width;
            for x in 0..width {
                out[dst_row + x] = 0.0;
            }
            for k in 0..count {
                let weight = c.weights[base + k];
                let src_row = src_plane + (start + k) * width;
                for x in 0..width {
                    out[dst_row + x] += planes[src_row + x] * weight;
                }
            }
            if eight_bit {
                for x in 0..width {
                    out[dst_row + x] = smin(smax(out[dst_row + x].round(), 0.0), 255.0);
                }
            }
        }
    }
    Ok(out)
}

/// Resamples `channels` planes of `in_width` x `in_height` (planar,
/// row-major) to `out_width` x `out_height`. Takes ownership of the input
/// planes so the no-op (same size or same axis) path reuses them.
pub fn resample(
    planes: Vec<f32>,
    channels: usize,
    in_width: usize,
    in_height: usize,
    out_width: usize,
    out_height: usize,
    filter: Filter,
    eight_bit: bool,
) -> Result<Vec<f32>, LimitError> {
    let in_len = check_values(channels, in_width, in_height)?;
    let _out_len = check_values(channels, out_width, out_height)?;
    if planes.len() != in_len {
        return Err(LimitError::InvalidArgument);
    }
    if in_width == out_width && in_height == out_height {
        return Ok(planes);
    }
    let shrink_y = in_height as i64 - out_height as i64;
    let shrink_x = in_width as i64 - out_width as i64;
    let double_x = shrink_x.checked_mul(2).ok_or(LimitError::InvalidArgument)?;
    if shrink_y > 0 && shrink_y > double_x {
        let tall = vertical(planes, channels, in_width, in_height, out_height, filter, eight_bit)?;
        horizontal(tall, channels, in_width, out_width, out_height, filter, eight_bit)
    } else {
        let wide = horizontal(planes, channels, in_width, out_width, in_height, filter, eight_bit)?;
        vertical(wide, channels, out_width, in_height, out_height, filter, eight_bit)
    }
}

/// Convenience wrapper that clones `planes` before resampling.
pub fn resample_slice(
    planes: &[f32],
    channels: usize,
    in_width: usize,
    in_height: usize,
    out_width: usize,
    out_height: usize,
    filter: Filter,
    eight_bit: bool,
) -> Result<Vec<f32>, LimitError> {
    let in_len = check_values(channels, in_width, in_height)?;
    if planes.len() != in_len {
        return Err(LimitError::InvalidArgument);
    }
    let mut copy = filled_f32(in_len)?;
    copy.copy_from_slice(planes);
    resample(copy, channels, in_width, in_height, out_width, out_height, filter, eight_bit)
}
