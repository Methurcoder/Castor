//! Canvas planes and layer operations for `PartParallax`, ported from
//! `PartParallax.swift`'s `CanvasPlanes` (14d2755, with the deterministic
//! `pulledTags` removal order).
//!
//! The canvas is built once from borrowed part layers (`layer != copied`) and
//! holds every premultiplied plane, visibility plane, pulled-piece plane,
//! exposed-leg plane and depth grid statistic until the Swift `apply` ends.
//! Layer cutting, hair/pulled removal, batched mesh depth and exposed-leg
//! coverage run through the session's C ABI.

use castor_rig::depth::HeadProfile;
use castor_rig::image::{alloc_filled, alloc_with_capacity, smax, smin, Bitmap};

use crate::limits::{self, LimitError};
use crate::part::PartMapping;
use crate::resampler::{self, Filter};

pub const GRID_STEP: usize = 4;
pub const UNKNOWN_DEPTH: f32 = 0.6;
pub const UNKNOWN_WEIGHT: f32 = 0.2;
/// Pulled clothing/accessory tags, in the order used for deterministic float
/// accumulation (`PartParallax.pulledTags`).
pub const PULLED_TAGS: [&str; 6] = [
    "bottomwear",
    "handwear",
    "neckwear",
    "wings",
    "tail",
    "objects",
];
pub const PULLED_EDGE: usize = 2;

const FRONT_TAGS: [&str; 2] = ["front hair", "headwear"];
const BACK_TAGS: [&str; 1] = ["back hair"];
const EYEBROW_TAGS: [&str; 1] = ["eyebrow"];
const FEATURE_TAGS: [&str; 5] = ["eyewhite", "irides", "eyelash", "mouth", "eyebrow"];
const EXCLUDED_FROM_BACKING: [&str; 2] = ["wings", "tail"];
const HEAD_PARTS: [&str; 13] = [
    "front hair",
    "head",
    "headwear",
    "face",
    "irides",
    "eyebrow",
    "eyewhite",
    "eyelash",
    "eyewear",
    "ears",
    "earwear",
    "nose",
    "mouth",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParallaxError {
    InvalidArgument,
    InvalidState,
    Allocation,
}

impl From<LimitError> for ParallaxError {
    fn from(error: LimitError) -> Self {
        match error {
            LimitError::InvalidArgument => ParallaxError::InvalidArgument,
            LimitError::Allocation => ParallaxError::Allocation,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Front = 0,
    Back = 1,
    Eyebrow = 2,
    Rest = 3,
}

impl Group {
    pub fn from_u32(value: u32) -> Result<Self, ParallaxError> {
        match value {
            0 => Ok(Group::Front),
            1 => Ok(Group::Back),
            2 => Ok(Group::Eyebrow),
            3 => Ok(Group::Rest),
            _ => Err(ParallaxError::InvalidArgument),
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Replacement {
    Head = 0,
    Body = 1,
    All = 2,
}

impl Replacement {
    pub fn from_u32(value: u32) -> Result<Self, ParallaxError> {
        match value {
            0 => Ok(Replacement::Head),
            1 => Ok(Replacement::Body),
            2 => Ok(Replacement::All),
            _ => Err(ParallaxError::InvalidArgument),
        }
    }
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    if !(e1 > e0) {
        return if x < e0 { 0.0 } else { 1.0 };
    }
    let t = smin(smax((x - e0) / (e1 - e0), 0.0), 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn motion_weight(tag: &str) -> f32 {
    if tag == "head"
        || tag == "ears"
        || tag == "earwear"
        || tag == "face"
        || tag == "nose"
        || tag == "mouth"
        || tag == "eyewhite"
        || tag == "irides"
        || tag == "eyelash"
        || tag == "eyebrow"
        || tag == "eyewear"
        || tag == "front hair"
        || tag == "headwear"
        || tag == "back hair"
    {
        1.0
    } else if tag == "neck" {
        0.6
    } else if tag == "neckwear" {
        0.4
    } else {
        0.2
    }
}

fn float_to_int_trunc(value: f32) -> Result<i64, ParallaxError> {
    if !value.is_finite() {
        return Err(ParallaxError::InvalidArgument);
    }
    const LIMIT: f32 = 9223372036854775808.0; // 2^63, not representable as i64
    if value < -LIMIT || value >= LIMIT {
        return Err(ParallaxError::InvalidArgument);
    }
    Ok(value as i64)
}

fn float_to_int_floor(value: f32) -> Result<i64, ParallaxError> {
    float_to_int_trunc(value.floor())
}

fn float_to_int_ceil(value: f32) -> Result<i64, ParallaxError> {
    float_to_int_trunc(value.ceil())
}

/// Borrowed premultiplied RGBA8 bitmap (same accessors as `Bitmap`).
#[derive(Debug, Clone, Copy)]
pub struct BitmapView<'a> {
    pub width: usize,
    pub height: usize,
    pub pixels: &'a [u8],
}

impl<'a> BitmapView<'a> {
    pub fn new(pixels: &'a [u8], width: usize, height: usize) -> Result<Self, ParallaxError> {
        if width == 0 || height == 0 {
            return Err(ParallaxError::InvalidArgument);
        }
        let size = limits::check_image_dimensions(width, height)?;
        let bytes = limits::checked_mul(size, 4)?;
        if pixels.len() != bytes {
            return Err(ParallaxError::InvalidArgument);
        }
        Ok(Self { width, height, pixels })
    }

    #[inline]
    pub fn contains(&self, x: i64, y: i64) -> bool {
        x >= 0 && (x as usize) < self.width && y >= 0 && (y as usize) < self.height
    }

    #[inline]
    pub fn rgba(&self, x: i64, y: i64) -> [f32; 4] {
        if !self.contains(x, y) {
            return [0.0; 4];
        }
        let i = (y as usize * self.width + x as usize) * 4;
        [
            self.pixels[i] as f32 / 255.0,
            self.pixels[i + 1] as f32 / 255.0,
            self.pixels[i + 2] as f32 / 255.0,
            self.pixels[i + 3] as f32 / 255.0,
        ]
    }

    #[inline]
    pub fn alpha(&self, x: i64, y: i64) -> f32 {
        if !self.contains(x, y) {
            return 0.0;
        }
        self.pixels[(y as usize * self.width + x as usize) * 4 + 3] as f32 / 255.0
    }
}

#[inline]
fn set_rgba_bytes(pixels: &mut [u8], width: usize, x: i64, y: i64, value: [f32; 4]) {
    if x < 0 || y < 0 {
        return;
    }
    let (x, y) = (x as usize, y as usize);
    if x >= width {
        return;
    }
    let i = (y * width + x) * 4;
    if i + 4 > pixels.len() {
        return;
    }
    for c in 0..4 {
        let clamped = smin(smax(value[c], 0.0), 1.0);
        pixels[i + c] = (clamped * 255.0 + 0.5) as u8;
    }
}

/// Depth map input for the canvas build. `means` is aligned with `tags`
/// (`depth.means[tag] ?? unknownDepth` resolved by Swift when the map was
/// built). When `planes` is present, `frame` must be present too.
pub struct DepthSource<'a> {
    pub tags: &'a [String],
    pub means: &'a [f32],
    pub frame: Option<DepthFrame>,
    pub planes: Option<&'a [&'a [f32]]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DepthFrame {
    pub width: usize,
    pub height: usize,
    pub offset_x: i64,
    pub offset_y: i64,
    pub fitted_width: usize,
    pub fitted_height: usize,
    #[allow(dead_code)]
    pub canvas_width: usize,
    #[allow(dead_code)]
    pub canvas_height: usize,
}

/// One cut layer: its picture rectangle and premultiplied pixels.
pub struct LayerOutput {
    pub x: i64,
    pub y: i64,
    pub bitmap: Bitmap,
}

struct PulledPlanes {
    visible: Vec<f32>,
    behind: Vec<f32>,
}

pub struct CanvasPlanes {
    width: usize,
    height: usize,
    mapping: PartMapping,
    front: Vec<f32>,
    back: Vec<f32>,
    eyebrow: Vec<f32>,
    rest: Vec<f32>,
    rest_head: Vec<f32>,
    rest_backing: Vec<f32>,
    visible_front: Vec<f32>,
    visible_back: Vec<f32>,
    visible_eyebrow: Vec<f32>,
    near_shown: Vec<f32>,
    pulled: [Option<PulledPlanes>; 6],
    exposed_legs: Option<Vec<f32>>,
    grid_width: usize,
    grid_height: usize,
    stats: [Vec<[f32; 3]>; 4],
    fallback: [(f32, f32); 4],
}

pub struct ParallaxSession {
    pub canvas: CanvasPlanes,
    pub ownership: Option<HeadProfile>,
    pub pending: Option<LayerOutput>,
}

impl ParallaxSession {
    pub fn new(canvas: CanvasPlanes, ownership: Option<HeadProfile>) -> Self {
        Self { canvas, ownership, pending: None }
    }
}

/// `CanvasPlanes.hiddenColoursFromShown`.
pub fn hidden_colours_from_shown(
    layers: &[&[u8]],
    width: usize,
    height: usize,
) -> Result<Vec<Vec<u8>>, LimitError> {
    let n = limits::check_image_dimensions(width, height)?;
    if width == 0 || height == 0 {
        return Err(LimitError::InvalidArgument);
    }
    let bytes = limits::checked_mul(n, 4)?;
    let mut result: Vec<Vec<u8>> = Vec::new();
    limits::reserve_exact(&mut result, layers.len())?;
    for layer in layers {
        if layer.len() != bytes {
            return Err(LimitError::InvalidArgument);
        }
        let mut copy = alloc_with_capacity(bytes);
        copy.extend_from_slice(layer);
        result.push(copy);
    }
    let mut through = alloc_filled(n, 1.0f32);
    let radius = (height / 24).max(2);
    for k in (0..layers.len()).rev() {
        let layer = layers[k];
        let mut shown_fraction = alloc_filled(n, 0.0f32);
        let mut weighted = alloc_filled(limits::checked_mul(n, 4)?, 0.0f32);
        let mut hidden = false;
        for i in 0..n {
            let a = layer[i * 4 + 3] as f32 / 255.0;
            if !(a > 0.0) {
                continue;
            }
            let f = through[i];
            shown_fraction[i] = f;
            through[i] *= 1.0 - a;
            if f < 0.95 {
                hidden = true;
            }
            if !(f > 0.5) {
                continue;
            }
            let w = a * f;
            for c in 0..3 {
                weighted[i * 4 + c] = layer[i * 4 + c] as f32 / 255.0 * w;
            }
            weighted[i * 4 + 3] = w;
        }
        if !hidden {
            continue;
        }
        for _ in 0..2 {
            weighted = box_blur(&weighted, width, height, 4, radius)?;
        }
        let mut out = alloc_with_capacity(bytes);
        out.extend_from_slice(layer);
        for i in 0..n {
            if layer[i * 4 + 3] > 0 && shown_fraction[i] < 0.999 {
                let w = weighted[i * 4 + 3];
                if !(w > 0.001) {
                    continue;
                }
                let f = shown_fraction[i];
                for c in 0..3 {
                    let own = layer[i * 4 + c] as f32 / 255.0;
                    let spread = weighted[i * 4 + c] / w;
                    let value = (own * f + spread * (1.0 - f)) * 255.0 + 0.5;
                    out[i * 4 + c] = smin(smax(value, 0.0), 255.0) as u8;
                }
            }
        }
        result[k] = out;
    }
    Ok(result)
}

/// `CanvasPlanes.boxBlur`: separable box blur matching the Swift arithmetic
/// order for one channel and for the four-channel sliding SIMD path.
pub fn box_blur(
    plane: &[f32],
    width: usize,
    height: usize,
    channels: usize,
    radius: usize,
) -> Result<Vec<f32>, LimitError> {
    if radius == 0 || width == 0 || height == 0 || channels == 0 {
        let mut out = Vec::new();
        limits::reserve_exact(&mut out, plane.len())?;
        out.extend_from_slice(plane);
        return Ok(out);
    }
    limits::check_image_dimensions(width, height)?;
    let stride_row = limits::checked_mul(width, channels)?;
    let count = limits::checked_mul(height, stride_row)?;
    if plane.len() != count {
        return Err(LimitError::InvalidArgument);
    }
    let mut inv_x = alloc_filled(width, 0.0f32);
    for x in 0..width {
        let lo = x.saturating_sub(radius);
        let hi = x.saturating_add(radius).saturating_add(1).min(width);
        inv_x[x] = 1.0 / (hi - lo) as f32;
    }
    let mut inv_y = alloc_filled(height, 0.0f32);
    for y in 0..height {
        let lo = y.saturating_sub(radius);
        let hi = y.saturating_add(radius).saturating_add(1).min(height);
        inv_y[y] = 1.0 / (hi - lo) as f32;
    }
    let mut rows = alloc_filled(count, 0.0f32);
    let mut out = alloc_filled(count, 0.0f32);
    let first_high_x = width.min(radius.saturating_add(1));
    let first_high_y = height.min(radius.saturating_add(1));
    if channels == 4 {
        for y in 0..height {
            let row_base = y * stride_row;
            let mut sum = [0.0f32; 4];
            for x in 0..first_high_x {
                let i = row_base + x * 4;
                for c in 0..4 {
                    sum[c] += plane[i + c];
                }
            }
            let inverse = inv_x[0];
            for c in 0..4 {
                rows[row_base + c] = sum[c] * inverse;
            }
            for x in 1..width {
                if let Some(add) = x.checked_add(radius) {
                    if add < width {
                        let i = row_base + add * 4;
                        for c in 0..4 {
                            sum[c] += plane[i + c];
                        }
                    }
                }
                if x >= radius + 1 {
                    let remove = x - radius - 1;
                    let i = row_base + remove * 4;
                    for c in 0..4 {
                        sum[c] -= plane[i + c];
                    }
                }
                let inverse = inv_x[x];
                let o = row_base + x * 4;
                for c in 0..4 {
                    rows[o + c] = sum[c] * inverse;
                }
            }
        }
        let mut column_sums = alloc_filled(width * 4, 0.0f32);
        for y in 0..first_high_y {
            let base = y * stride_row;
            for x in 0..width {
                let i = base + x * 4;
                let s = x * 4;
                for c in 0..4 {
                    column_sums[s + c] += rows[i + c];
                }
            }
        }
        for y in 0..height {
            if y > 0 {
                if let Some(add) = y.checked_add(radius) {
                    if add < height {
                        let base = add * stride_row;
                        for x in 0..width {
                            let i = base + x * 4;
                            let s = x * 4;
                            for c in 0..4 {
                                column_sums[s + c] += rows[i + c];
                            }
                        }
                    }
                }
                if y >= radius + 1 {
                    let remove = y - radius - 1;
                    let base = remove * stride_row;
                    for x in 0..width {
                        let i = base + x * 4;
                        let s = x * 4;
                        for c in 0..4 {
                            column_sums[s + c] -= rows[i + c];
                        }
                    }
                }
            }
            let w = inv_y[y];
            let base = y * stride_row;
            for x in 0..width {
                let i = base + x * 4;
                let s = x * 4;
                for c in 0..4 {
                    out[i + c] = column_sums[s + c] * w;
                }
            }
        }
        return Ok(out);
    }
    for y in 0..height {
        let base = y * stride_row;
        for c in 0..channels {
            let mut sum = 0.0f32;
            for x in 0..first_high_x {
                sum += plane[base + x * channels + c];
            }
            rows[base + c] = sum * inv_x[0];
            for x in 1..width {
                if let Some(add) = x.checked_add(radius) {
                    if add < width {
                        sum += plane[base + add * channels + c];
                    }
                }
                if x >= radius + 1 {
                    let remove = x - radius - 1;
                    sum -= plane[base + remove * channels + c];
                }
                rows[base + x * channels + c] = sum * inv_x[x];
            }
        }
    }
    let mut column_sums = alloc_filled(stride_row, 0.0f32);
    for y in 0..first_high_y {
        let base = y * stride_row;
        for i in 0..stride_row {
            column_sums[i] += rows[base + i];
        }
    }
    for y in 0..height {
        if y > 0 {
            if let Some(add) = y.checked_add(radius) {
                if add < height {
                    let base = add * stride_row;
                    for i in 0..stride_row {
                        column_sums[i] += rows[base + i];
                    }
                }
            }
            if y >= radius + 1 {
                let remove = y - radius - 1;
                let base = remove * stride_row;
                for i in 0..stride_row {
                    column_sums[i] -= rows[base + i];
                }
            }
        }
        let w = inv_y[y];
        let base = y * stride_row;
        for i in 0..stride_row {
            out[base + i] = column_sums[i] * w;
        }
    }
    Ok(out)
}

/// `CanvasPlanes.keepingMainRegions`.
pub fn keeping_main_regions(
    plane: &[f32],
    width: usize,
    height: usize,
) -> Result<Vec<f32>, LimitError> {
    let n = limits::check_image_dimensions(width, height)?;
    if width == 0 || height == 0 || plane.len() != n {
        return Err(LimitError::InvalidArgument);
    }
    let mut label = alloc_filled(n, -1i32);
    let mut regions: Vec<(usize, i64, i64, i64, i64)> = Vec::new();
    let mut stack = alloc_with_capacity::<usize>(n);
    let out_of_memory_reserve = |vec: &mut Vec<(usize, i64, i64, i64, i64)>| -> Result<(), LimitError> {
        if vec.len() == vec.capacity() {
            let extra = vec.capacity().max(16);
            limits::reserve_exact(vec, extra)?;
        }
        Ok(())
    };
    for start in 0..n {
        if !(plane[start] > 0.05) || label[start] >= 0 {
            continue;
        }
        let id = i32::try_from(regions.len()).map_err(|_| LimitError::InvalidArgument)?;
        let mut region = (0usize, width as i64, height as i64, -1i64, -1i64);
        label[start] = id;
        stack.push(start);
        while let Some(i) = stack.pop() {
            let x = (i % width) as i64;
            let y = (i / width) as i64;
            region.0 += 1;
            if x < region.1 {
                region.1 = x;
            }
            if x > region.3 {
                region.3 = x;
            }
            if y < region.2 {
                region.2 = y;
            }
            if y > region.4 {
                region.4 = y;
            }
            for dy in -1i64..=1 {
                for dx in -1i64..=1 {
                    if dx == 0 && dy == 0 {
                        continue;
                    }
                    let nx = x + dx;
                    let ny = y + dy;
                    if nx < 0 || ny < 0 || nx >= width as i64 || ny >= height as i64 {
                        continue;
                    }
                    let j = ny as usize * width + nx as usize;
                    if plane[j] > 0.05 && label[j] < 0 {
                        label[j] = id;
                        stack.push(j);
                    }
                }
            }
        }
        out_of_memory_reserve(&mut regions)?;
        regions.push(region);
    }
    let largest = match regions.iter().map(|r| r.0).max() {
        Some(value) if regions.len() > 1 => value,
        _ => return Ok(plane.to_vec()),
    };
    let large_regions: Vec<(usize, i64, i64, i64, i64)> = regions
        .iter()
        .copied()
        .filter(|r| r.0.saturating_mul(5) >= largest)
        .collect();
    let reach = (width.max(height) * 4 / 100) as i64;
    let keep: Vec<bool> = regions
        .iter()
        .map(|region| {
            large_regions.iter().any(|other| {
                let gap_x = (other.1 - region.3).max(region.1 - other.3).max(0);
                let gap_y = (other.2 - region.4).max(region.2 - other.4).max(0);
                gap_x <= reach && gap_y <= reach
            })
        })
        .collect();
    if !keep.contains(&false) {
        return Ok(plane.to_vec());
    }
    let mut out = alloc_with_capacity(n);
    out.extend_from_slice(plane);
    for i in 0..n {
        let l = label[i];
        if l >= 0 && !keep[l as usize] {
            out[i] = 0.0;
        }
    }
    Ok(out)
}

/// `CanvasPlanes.maxFiltered`.
pub fn max_filtered(
    plane: &[f32],
    width: usize,
    height: usize,
    radius: usize,
) -> Result<Vec<f32>, LimitError> {
    if radius == 0 {
        let mut out = Vec::new();
        limits::reserve_exact(&mut out, plane.len())?;
        out.extend_from_slice(plane);
        return Ok(out);
    }
    let n = limits::check_image_dimensions(width, height)?;
    if width == 0 || height == 0 || plane.len() != n {
        return Err(LimitError::InvalidArgument);
    }
    let mut rows = alloc_filled(n, 0.0f32);
    for line in 0..height {
        for i in 0..width {
            let mut m = 0.0f32;
            let lo = i.saturating_sub(radius);
            let hi = (i + radius).min(width - 1);
            for j in lo..=hi {
                m = smax(m, plane[line * width + j]);
            }
            rows[line * width + i] = m;
        }
    }
    let mut out = alloc_filled(n, 0.0f32);
    for line in 0..width {
        for i in 0..height {
            let mut m = 0.0f32;
            let lo = i.saturating_sub(radius);
            let hi = (i + radius).min(height - 1);
            for j in lo..=hi {
                m = smax(m, rows[j * width + line]);
            }
            out[i * width + line] = m;
        }
    }
    Ok(out)
}

/// `CanvasPlanes.dilated`.
pub fn dilated(
    plane: &[f32],
    width: usize,
    height: usize,
    radius: usize,
) -> Result<Vec<f32>, LimitError> {
    let n = limits::check_image_dimensions(width, height)?;
    if width == 0 || height == 0 || plane.len() != n {
        return Err(LimitError::InvalidArgument);
    }
    let radius_i = i64::try_from(radius).map_err(|_| LimitError::InvalidArgument)?;
    let pass = |input: &[f32], count: usize, lines: usize, row_major: bool| -> Result<Vec<f32>, LimitError> {
        let mut out = alloc_filled(input.len(), 0.0f32);
        let mut nearest = alloc_filled(count, i64::MAX / 2);
        let index = |line: usize, i: usize| -> usize {
            if row_major {
                line * width + i
            } else {
                i * width + line
            }
        };
        for line in 0..lines {
            let mut last = -(i64::MAX / 2);
            for i in 0..count {
                if input[index(line, i)] > 0.0 {
                    last = i as i64;
                }
                nearest[i] = i as i64 - last;
            }
            last = i64::MAX / 2;
            for i in (0..count).rev() {
                if input[index(line, i)] > 0.0 {
                    last = i as i64;
                }
                let candidate = last - i as i64;
                if candidate < nearest[i] {
                    nearest[i] = candidate;
                }
            }
            for i in 0..count {
                out[index(line, i)] = if nearest[i] <= radius_i { 1.0 } else { 0.0 };
            }
        }
        Ok(out)
    };
    let rows = pass(plane, width, height, true)?;
    pass(&rows, height, width, false)
}

impl CanvasPlanes {
    fn sample(&self, plane: &[f32], channels: usize, c: [f32; 2]) -> [f32; 4] {
        let width_f = self.width as f32;
        let height_f = self.height as f32;
        if !(c[0] > -1.0 && c[1] > -1.0 && c[0] < width_f && c[1] < height_f) {
            return [0.0; 4];
        }
        let x0 = c[0].floor() as i64;
        let y0 = c[1].floor() as i64;
        let fx = c[0] - x0 as f32;
        let fy = c[1] - y0 as f32;
        let mut out = [0.0f32; 4];
        let max_x = self.width as i64 - 1;
        let max_y = self.height as i64 - 1;
        for (dy, wy) in [(0i64, 1.0f32 - fy), (1i64, fy)] {
            let yy = (y0 + dy).max(0).min(max_y) as usize;
            for (dx, wx) in [(0i64, 1.0f32 - fx), (1i64, fx)] {
                let xx = (x0 + dx).max(0).min(max_x) as usize;
                let w = wx * wy;
                if !(w > 0.0) {
                    continue;
                }
                let i = (yy * self.width + xx) * channels;
                for k in 0..channels {
                    out[k] += plane[i + k] * w;
                }
            }
        }
        out
    }

    fn canvas_point(&self, p: [f32; 2]) -> [f32; 2] {
        let x = ((p[0] - self.mapping.crop_x as f32) + self.mapping.pad_x as f32)
            * self.mapping.canvas_width as f32
            / self.mapping.padded_width as f32
            - 0.5;
        let y = ((p[1] - self.mapping.crop_y as f32) + self.mapping.pad_y as f32)
            * self.mapping.canvas_height as f32
            / self.mapping.padded_height as f32
            - 0.5;
        [x, y]
    }

    /// `CanvasPlanes.depth`: depth and motion weight around one picture point.
    pub fn depth(
        &self,
        group: Group,
        source_point: [f32; 2],
        reach: f32,
    ) -> Result<(f32, f32), ParallaxError> {
        if !source_point[0].is_finite() || !source_point[1].is_finite() || !reach.is_finite() {
            return Err(ParallaxError::InvalidArgument);
        }
        let c = self.canvas_point(source_point);
        let scale = self.mapping.canvas_width as f32
            / self.mapping.padded_width as f32
            / GRID_STEP as f32;
        let gx = (c[0] + 0.5) / GRID_STEP as f32 - 0.5;
        let gy = (c[1] + 0.5) / GRID_STEP as f32 - 0.5;
        let r = smax(0.5, reach * scale);
        let x0 = float_to_int_floor(gx - r)?.max(0);
        let x1 = float_to_int_ceil(gx + r)?.min(self.grid_width as i64 - 1);
        let y0 = float_to_int_floor(gy - r)?.max(0);
        let y1 = float_to_int_ceil(gy + r)?.min(self.grid_height as i64 - 1);
        let values = &self.stats[group.index()];
        let mut sum = [0.0f32; 3];
        if x0 <= x1 && y0 <= y1 {
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let v = values[y as usize * self.grid_width + x as usize];
                    sum[0] += v[0];
                    sum[1] += v[1];
                    sum[2] += v[2];
                }
            }
        }
        let fallback = self.fallback[group.index()];
        if !(sum[2] > 0.05) {
            return Ok(fallback);
        }
        let t = smin(1.0, sum[2] / 1.0);
        Ok((
            fallback.0 + (sum[0] / sum[2] - fallback.0) * t,
            fallback.1 + (sum[1] / sum[2] - fallback.1) * t,
        ))
    }

    pub fn depth_batch(
        &self,
        group: Group,
        points: &[f32],
        reach: f32,
        out_z: &mut [f32],
        out_weight: &mut [f32],
    ) -> Result<(), ParallaxError> {
        if points.len() % 2 != 0 {
            return Err(ParallaxError::InvalidArgument);
        }
        let count = points.len() / 2;
        if out_z.len() != count || out_weight.len() != count {
            return Err(ParallaxError::InvalidArgument);
        }
        if !reach.is_finite() {
            return Err(ParallaxError::InvalidArgument);
        }
        // Compute into temporary storage first so a failure on a later point
        // leaves the caller's output buffers untouched.
        let mut z = alloc_filled(count, 0.0f32);
        let mut weight = alloc_filled(count, 0.0f32);
        for i in 0..count {
            let (sample_z, sample_weight) =
                self.depth(group, [points[i * 2], points[i * 2 + 1]], reach)?;
            z[i] = sample_z;
            weight[i] = sample_weight;
        }
        out_z.copy_from_slice(&z);
        out_weight.copy_from_slice(&weight);
        Ok(())
    }

    /// `CanvasPlanes.exposedLegCover`.
    pub fn exposed_leg_cover(&self, point: [f32; 2]) -> Result<f32, ParallaxError> {
        if !point[0].is_finite() || !point[1].is_finite() {
            return Err(ParallaxError::InvalidArgument);
        }
        let Some(exposed_legs) = &self.exposed_legs else {
            return Ok(0.0);
        };
        let c = self.canvas_point(point);
        let value = self.sample(exposed_legs, 1, c)[0];
        Ok(smin(smax(value, 0.0), 1.0))
    }

    pub fn exposed_leg_cover_batch(&self, points: &[f32]) -> Result<Vec<f32>, ParallaxError> {
        if points.len() % 2 != 0 {
            return Err(ParallaxError::InvalidArgument);
        }
        let count = points.len() / 2;
        let mut out = alloc_filled(count, 0.0f32);
        for i in 0..count {
            out[i] = self.exposed_leg_cover([points[i * 2], points[i * 2 + 1]])?;
        }
        Ok(out)
    }

    /// `CanvasPlanes.removingHair`.
    pub fn removing_hair_into(
        &self,
        texture: &BitmapView<'_>,
        origin_x: i64,
        origin_y: i64,
        source: &BitmapView<'_>,
        kind: Replacement,
        removing_front: bool,
        removing_back: bool,
        removing_eyebrow: bool,
        ownership: Option<&HeadProfile>,
        out: &mut [u8],
    ) -> Result<(), ParallaxError> {
        if out.len() != texture.pixels.len() {
            return Err(ParallaxError::InvalidArgument);
        }
        out.copy_from_slice(texture.pixels);
        for ty in 0..texture.height {
            for tx in 0..texture.width {
                let p = texture.rgba(tx as i64, ty as i64);
                if !(p[3] > 0.0) {
                    continue;
                }
                let sx = origin_x
                    .checked_add(tx as i64)
                    .ok_or(ParallaxError::InvalidArgument)?;
                let sy = origin_y
                    .checked_add(ty as i64)
                    .ok_or(ParallaxError::InvalidArgument)?;
                let source_alpha = source.alpha(sx, sy);
                if !(source_alpha > 0.02) {
                    continue;
                }
                let c = self.canvas_point([sx as f32 + 0.5, sy as f32 + 0.5]);
                let mut v: f32 = 0.0;
                if removing_front {
                    v += self.sample(&self.visible_front, 1, c)[0];
                }
                if removing_back {
                    v += self.sample(&self.visible_back, 1, c)[0];
                }
                if kind == Replacement::Head && removing_eyebrow {
                    v += self.sample(&self.visible_eyebrow, 1, c)[0];
                }
                let near = self.sample(&self.near_shown, 1, c)[0];
                let mut behind: [f32; 4];
                match kind {
                    Replacement::Head => {
                        let s = self.sample(&self.rest_head, 4, c);
                        behind = [s[0] * near, s[1] * near, s[2] * near, s[3] * near];
                    }
                    Replacement::All => {
                        let s = self.sample(&self.rest, 4, c);
                        behind = [s[0] * near, s[1] * near, s[2] * near, s[3] * near];
                    }
                    Replacement::Body => {
                        let s = self.sample(&self.rest, 4, c);
                        behind = [s[0] * near, s[1] * near, s[2] * near, s[3] * near];
                        let weight = match ownership {
                            Some(profile) => profile.ownership(sx as f64, sy as f64),
                            None => 0.0,
                        };
                        let own = smoothstep(0.01, 0.10, weight);
                        if own > 0.0 {
                            v += (1.0 - v) * own;
                            let backing = self.sample(&self.rest_backing, 4, c);
                            for ch in 0..4 {
                                behind[ch] += (backing[ch] - behind[ch]) * own;
                            }
                        }
                    }
                }
                v = smin(smax(v, 0.0), 1.0);
                if !(v > 0.002) {
                    continue;
                }
                let coverage = smin(1.0, p[3] / source_alpha);
                let mut result = [0.0f32; 4];
                for ch in 0..4 {
                    result[ch] = p[ch] * (1.0 - v) + behind[ch] * (v * coverage);
                }
                set_rgba_bytes(out, texture.width, tx as i64, ty as i64, result);
            }
        }
        Ok(())
    }

    /// `CanvasPlanes.removingPulled`; planes are processed in `PULLED_TAGS`
    /// order (mask bit i corresponds to `PULLED_TAGS[i]`).
    pub fn removing_pulled_into(
        &self,
        texture: &BitmapView<'_>,
        tag_mask: u8,
        origin_x: i64,
        origin_y: i64,
        source: &BitmapView<'_>,
        out: &mut [u8],
    ) -> Result<(), ParallaxError> {
        if tag_mask & !0x3f != 0 {
            return Err(ParallaxError::InvalidArgument);
        }
        if out.len() != texture.pixels.len() {
            return Err(ParallaxError::InvalidArgument);
        }
        let mut planes: Vec<(&[f32], &[f32])> = Vec::new();
        for index in 0..PULLED_TAGS.len() {
            if tag_mask & (1 << index) == 0 {
                continue;
            }
            if let Some(pulled) = &self.pulled[index] {
                planes.push((&pulled.visible, &pulled.behind));
            }
        }
        if planes.is_empty() {
            out.copy_from_slice(texture.pixels);
            return Ok(());
        }
        out.copy_from_slice(texture.pixels);
        for ty in 0..texture.height {
            for tx in 0..texture.width {
                let p = texture.rgba(tx as i64, ty as i64);
                if !(p[3] > 0.0) {
                    continue;
                }
                let sx = origin_x
                    .checked_add(tx as i64)
                    .ok_or(ParallaxError::InvalidArgument)?;
                let sy = origin_y
                    .checked_add(ty as i64)
                    .ok_or(ParallaxError::InvalidArgument)?;
                let source_alpha = source.alpha(sx, sy);
                if !(source_alpha > 0.02) {
                    continue;
                }
                let c = self.canvas_point([sx as f32 + 0.5, sy as f32 + 0.5]);
                let mut share: f32 = 0.0;
                let mut behind = [0.0f32; 4];
                for (visible, under) in &planes {
                    let v = self.sample(visible, 1, c)[0];
                    if !(v > 0.002) {
                        continue;
                    }
                    share += v;
                    let u = self.sample(under, 4, c);
                    for ch in 0..4 {
                        behind[ch] += u[ch] * v;
                    }
                }
                if !(share > 0.002) {
                    continue;
                }
                if share > 1.0 {
                    for ch in 0..4 {
                        behind[ch] /= share;
                    }
                    share = 1.0;
                }
                let coverage = smin(1.0, p[3] / source_alpha);
                let mut result = [0.0f32; 4];
                for ch in 0..4 {
                    result[ch] = p[ch] * (1.0 - share) + behind[ch] * coverage;
                }
                set_rgba_bytes(out, texture.width, tx as i64, ty as i64, result);
            }
        }
        Ok(())
    }

    /// `CanvasPlanes.limitingPulledVisibility` applied to the session's own
    /// pulled plane (equivalent to the copy returned by Swift).
    pub fn limiting_pulled_visibility(
        &mut self,
        tag: &str,
        ranges: &[(f32, f32)],
    ) -> Result<(), ParallaxError> {
        let Some(index) = PULLED_TAGS.iter().position(|candidate| *candidate == tag) else {
            return Ok(());
        };
        if ranges.is_empty() {
            return Ok(());
        }
        for &(lower, upper) in ranges {
            if lower.is_nan() || upper.is_nan() || !(lower <= upper) {
                return Err(ParallaxError::InvalidArgument);
            }
        }
        let Some(pulled) = &mut self.pulled[index] else {
            return Ok(());
        };
        let sx = self.mapping.padded_width as f32 / self.mapping.canvas_width as f32;
        let n = limits::checked_mul(self.width, self.height)?;
        let mut limited = alloc_filled(n, 0.0f32);
        for x in 0..self.width {
            let px = ((x as f32 * sx - self.mapping.pad_x as f32) + self.mapping.crop_x as f32)
                + sx / 2.0;
            let inside = ranges
                .iter()
                .any(|&(lower, upper)| lower <= px && px <= upper);
            if !inside {
                continue;
            }
            for y in 0..self.height {
                let i = y * self.width + x;
                limited[i] = pulled.visible[i];
            }
        }
        pulled.visible = limited;
        Ok(())
    }

    /// `CanvasPlanes.layer` for the front hair, back hair or eyebrow group.
    pub fn layer(&self, group: Group, source: &BitmapView<'_>) -> Result<Option<LayerOutput>, ParallaxError> {
        let (plane, visible, min_mass): (&[f32], &[f32], f32) = match group {
            Group::Front => (&self.front, &self.visible_front, 64.0),
            Group::Back => (&self.back, &self.visible_back, 64.0),
            Group::Eyebrow => (&self.eyebrow, &self.visible_eyebrow, 12.0),
            Group::Rest => return Ok(None),
        };
        let n = self.width * self.height;
        let mut min_x = self.width as i64;
        let mut min_y = self.height as i64;
        let mut max_x = -1i64;
        let mut max_y = -1i64;
        let mut total = 0.0f32;
        let threshold = 2.0f32 / 255.0f32;
        for y in 0..self.height {
            for x in 0..self.width {
                let index = y * self.width + x;
                if plane[index * 4 + 3] > threshold {
                    let xi = x as i64;
                    let yi = y as i64;
                    if xi < min_x {
                        min_x = xi;
                    }
                    if xi > max_x {
                        max_x = xi;
                    }
                    if yi < min_y {
                        min_y = yi;
                    }
                    if yi > max_y {
                        max_y = yi;
                    }
                    total += plane[index * 4 + 3];
                }
            }
        }
        if !(max_x >= min_x) || !(total > min_mass) {
            return Ok(None);
        }
        let sx = self.mapping.padded_width as f32 / self.mapping.canvas_width as f32;
        let sy = self.mapping.padded_height as f32 / self.mapping.canvas_height as f32;
        let x0 = {
            let raw = ((min_x as f32 * sx) - self.mapping.pad_x as f32) + self.mapping.crop_x as f32;
            float_to_int_floor(raw)?
                .checked_sub(2)
                .ok_or(ParallaxError::InvalidArgument)?
                .max(0)
        };
        let y0 = {
            let raw = ((min_y as f32 * sy) - self.mapping.pad_y as f32) + self.mapping.crop_y as f32;
            float_to_int_floor(raw)?
                .checked_sub(2)
                .ok_or(ParallaxError::InvalidArgument)?
                .max(0)
        };
        let x1 = {
            let raw = (((max_x + 1) as f32 * sx) - self.mapping.pad_x as f32)
                + self.mapping.crop_x as f32;
            float_to_int_ceil(raw)?
                .checked_add(2)
                .ok_or(ParallaxError::InvalidArgument)?
                .min(source.width as i64)
        };
        let y1 = {
            let raw = (((max_y + 1) as f32 * sy) - self.mapping.pad_y as f32)
                + self.mapping.crop_y as f32;
            float_to_int_ceil(raw)?
                .checked_add(2)
                .ok_or(ParallaxError::InvalidArgument)?
                .min(source.height as i64)
        };
        if x1 - x0 < 4 || y1 - y0 < 4 || x1 <= x0 || y1 <= y0 {
            return Ok(None);
        }
        let width = (x1 - x0) as usize;
        let height = (y1 - y0) as usize;
        let pixels_count = limits::check_image_dimensions(width, height)?;
        let _ = n;
        let mut pixels = alloc_filled(limits::checked_mul(pixels_count, 4)?, 0u8);
        for y in 0..height {
            let py = y0 + y as i64;
            for x in 0..width {
                let px = x0 + x as i64;
                let c = self.canvas_point([px as f32 + 0.5, py as f32 + 0.5]);
                let mut p = self.sample(plane, 4, c);
                if !(p[3] > 0.002) {
                    continue;
                }
                let s = source.rgba(px, py);
                let shown = smin(smax(self.sample(visible, 1, c)[0] / p[3], 0.0), 1.0);
                if s[3] > 0.02 && shown > 0.0 {
                    let predicted = [p[0] / p[3], p[1] / p[3], p[2] / p[3]];
                    let picture = [s[0] / s[3], s[1] / s[3], s[2] / s[3]];
                    let mut rgb = [0.0f32; 3];
                    for ch in 0..3 {
                        rgb[ch] = (predicted[ch] + (picture[ch] - predicted[ch]) * shown) * p[3];
                    }
                    p = [rgb[0], rgb[1], rgb[2], p[3]];
                }
                set_rgba_bytes(&mut pixels, width, x as i64, y as i64, p);
            }
        }
        Ok(Some(LayerOutput { x: x0, y: y0, bitmap: Bitmap::new(width, height, pixels).ok_or(ParallaxError::InvalidArgument)? }))
    }

    /// `CanvasPlanes.pulledLayer`.
    pub fn pulled_layer(
        &self,
        tag: &str,
        source: &BitmapView<'_>,
        body: &BitmapView<'_>,
        body_origin_x: i64,
        body_origin_y: i64,
        x_range: Option<(f32, f32)>,
        min_area_divisor: f32,
    ) -> Result<Option<LayerOutput>, ParallaxError> {
        let Some(index) = PULLED_TAGS.iter().position(|candidate| *candidate == tag) else {
            return Ok(None);
        };
        let Some(pulled) = &self.pulled[index] else {
            return Ok(None);
        };
        let visible = &pulled.visible;
        if !min_area_divisor.is_finite() || !(min_area_divisor > 0.0) {
            return Err(ParallaxError::InvalidArgument);
        }
        if let Some((lower, upper)) = x_range {
            if lower.is_nan() || upper.is_nan() || !(lower <= upper) {
                return Err(ParallaxError::InvalidArgument);
            }
        }
        let sx = self.mapping.padded_width as f32 / self.mapping.canvas_width as f32;
        let sy = self.mapping.padded_height as f32 / self.mapping.canvas_height as f32;
        let picture_x = |x: i64| -> f32 {
            ((x as f32 * sx) - self.mapping.pad_x as f32) + self.mapping.crop_x as f32
        };
        let picture_y = |y: i64| -> f32 {
            ((y as f32 * sy) - self.mapping.pad_y as f32) + self.mapping.crop_y as f32
        };
        let mut min_x = self.width as i64;
        let mut min_y = self.height as i64;
        let mut max_x = -1i64;
        let mut max_y = -1i64;
        let mut total = 0.0f32;
        for y in 0..self.height {
            for x in 0..self.width {
                let value = visible[y * self.width + x];
                if !(value > 0.1) {
                    continue;
                }
                if let Some((lower, upper)) = x_range {
                    let center = picture_x(x as i64) + sx / 2.0;
                    if !(lower <= center && center <= upper) {
                        continue;
                    }
                }
                let xi = x as i64;
                let yi = y as i64;
                if xi < min_x {
                    min_x = xi;
                }
                if xi > max_x {
                    max_x = xi;
                }
                if yi < min_y {
                    min_y = yi;
                }
                if yi > max_y {
                    max_y = yi;
                }
                total += value;
            }
        }
        if !(max_x >= min_x) {
            return Ok(None);
        }
        let area = limits::checked_mul(self.width, self.height)?;
        if !(total > area as f32 / min_area_divisor) {
            return Ok(None);
        }
        let mut x0 = {
            let raw = picture_x(min_x);
            float_to_int_floor(raw)?
                .checked_sub(2)
                .ok_or(ParallaxError::InvalidArgument)?
                .max(0)
        };
        let mut x1 = {
            let raw = picture_x(max_x + 1);
            float_to_int_ceil(raw)?
                .checked_add(2)
                .ok_or(ParallaxError::InvalidArgument)?
                .min(source.width as i64)
        };
        if let Some((lower, upper)) = x_range {
            let lo = smax(lower, 0.0);
            let hi = smin(upper, source.width as f32);
            x0 = x0.max(float_to_int_floor(lo)?);
            x1 = x1.min(float_to_int_ceil(hi)?);
        }
        let y0 = {
            let raw = picture_y(min_y);
            float_to_int_floor(raw)?
                .checked_sub(2)
                .ok_or(ParallaxError::InvalidArgument)?
                .max(0)
        };
        let y1 = {
            let raw = picture_y(max_y + 1);
            float_to_int_ceil(raw)?
                .checked_add(2)
                .ok_or(ParallaxError::InvalidArgument)?
                .min(source.height as i64)
        };
        if x1 - x0 < 4 || y1 - y0 < 4 || x1 <= x0 || y1 <= y0 {
            return Ok(None);
        }
        let width = (x1 - x0) as usize;
        let height = (y1 - y0) as usize;
        let pixels_count = limits::check_image_dimensions(width, height)?;
        let mut pixels = alloc_filled(limits::checked_mul(pixels_count, 4)?, 0u8);
        for y in 0..height {
            let py = y0 + y as i64;
            let by = py
                .checked_sub(body_origin_y)
                .ok_or(ParallaxError::InvalidArgument)?;
            for x in 0..width {
                let px = x0 + x as i64;
                let bx = px
                    .checked_sub(body_origin_x)
                    .ok_or(ParallaxError::InvalidArgument)?;
                if bx < 0 || by < 0 || bx >= body.width as i64 || by >= body.height as i64 {
                    continue;
                }
                let p = body.rgba(bx, by);
                if !(p[3] > 0.002) || !(source.alpha(px, py) > 0.02) {
                    continue;
                }
                let c = self.canvas_point([px as f32 + 0.5, py as f32 + 0.5]);
                let v = smin(smax(self.sample(visible, 1, c)[0], 0.0), 1.0);
                if !(v > 0.002) {
                    continue;
                }
                let value = [p[0] * v, p[1] * v, p[2] * v, p[3] * v];
                set_rgba_bytes(&mut pixels, width, x as i64, y as i64, value);
            }
        }
        Ok(Some(LayerOutput { x: x0, y: y0, bitmap: Bitmap::new(width, height, pixels).ok_or(ParallaxError::InvalidArgument)? }))
    }
}

/// Builds `CanvasPlanes` once from borrowed layer pointers and depth data.
pub fn build_canvas(
    width: usize,
    height: usize,
    mapping: &PartMapping,
    part_tags: &[String],
    layers_input: &[&[u8]],
    draw_order: &[String],
    depth: &DepthSource<'_>,
) -> Result<CanvasPlanes, ParallaxError> {
    if width == 0 || height == 0 {
        return Err(ParallaxError::InvalidArgument);
    }
    let n = limits::check_image_dimensions(width, height)?;
    let bytes = limits::checked_mul(n, 4)?;
    if part_tags.len() > limits::MAX_PARTS
        || layers_input.len() != part_tags.len()
        || draw_order.len() > limits::MAX_PARTS
    {
        return Err(ParallaxError::InvalidArgument);
    }
    for layer in layers_input {
        if layer.len() != bytes {
            return Err(ParallaxError::InvalidArgument);
        }
    }
    if mapping.padded_width <= 0
        || mapping.padded_height <= 0
        || mapping.canvas_width <= 0
        || mapping.canvas_height <= 0
    {
        return Err(ParallaxError::InvalidArgument);
    }
    if depth.tags.len() > limits::MAX_PARTS || depth.means.len() != depth.tags.len() {
        return Err(ParallaxError::InvalidArgument);
    }
    if depth.means.iter().any(|v| !v.is_finite()) {
        return Err(ParallaxError::InvalidArgument);
    }
    if let Some(planes) = depth.planes {
        let frame = depth.frame.as_ref().ok_or(ParallaxError::InvalidArgument)?;
        if planes.len() != depth.tags.len() || frame.width == 0 || frame.height == 0 {
            return Err(ParallaxError::InvalidArgument);
        }
        let frame_pixels = limits::check_image_dimensions(frame.width, frame.height)?;
        if frame.fitted_width == 0
            || frame.fitted_height == 0
            || frame.offset_x < 0
            || frame.offset_y < 0
        {
            return Err(ParallaxError::InvalidArgument);
        }
        let right = frame
            .offset_x
            .checked_add(frame.fitted_width as i64)
            .ok_or(ParallaxError::InvalidArgument)?;
        let bottom = frame
            .offset_y
            .checked_add(frame.fitted_height as i64)
            .ok_or(ParallaxError::InvalidArgument)?;
        if right > frame.width as i64 || bottom > frame.height as i64 {
            return Err(ParallaxError::InvalidArgument);
        }
        for plane in planes {
            if plane.len() != frame_pixels || plane.iter().any(|value| !value.is_finite()) {
                return Err(ParallaxError::InvalidArgument);
            }
        }
    }

    let mut order: Vec<usize> = Vec::new();
    limits::reserve_exact(&mut order, draw_order.len())?;
    for name in draw_order {
        if name == "head" {
            continue;
        }
        if let Some(index) = part_tags.iter().position(|tag| tag == name) {
            order.push(index);
        }
    }
    let order_count = order.len();

    let mut order_layers: Vec<&[u8]> = Vec::new();
    limits::reserve_exact(&mut order_layers, order_count)?;
    for &index in &order {
        order_layers.push(layers_input[index]);
    }
    let layers = hidden_colours_from_shown(&order_layers, width, height)?;
    drop(order_layers);

    let mut is_front = Vec::new();
    let mut is_back = Vec::new();
    let mut is_eyebrow = Vec::new();
    let mut is_feature = Vec::new();
    let mut is_backing = Vec::new();
    for &index in &order {
        let tag = part_tags[index].as_str();
        is_front.push(FRONT_TAGS.contains(&tag));
        is_back.push(BACK_TAGS.contains(&tag));
        is_eyebrow.push(EYEBROW_TAGS.contains(&tag));
        is_feature.push(FEATURE_TAGS.contains(&tag));
        is_backing.push(!HEAD_PARTS.contains(&tag) && !EXCLUDED_FROM_BACKING.contains(&tag));
    }

    let plane_len = limits::checked_mul(n, 4)?;
    let mut front = alloc_filled(plane_len, 0.0f32);
    let mut back = alloc_filled(plane_len, 0.0f32);
    let mut eyebrow = alloc_filled(plane_len, 0.0f32);
    let mut rest = alloc_filled(plane_len, 0.0f32);
    let mut rest_head = alloc_filled(plane_len, 0.0f32);
    let mut rest_backing = alloc_filled(plane_len, 0.0f32);
    let mut visible_front = alloc_filled(n, 0.0f32);
    let mut visible_back = alloc_filled(n, 0.0f32);
    let mut visible_eyebrow = alloc_filled(n, 0.0f32);
    let mut near_shown = alloc_filled(n, 0.0f32);

    for i in 0..n {
        let mut f = [0.0f32; 4];
        let mut b = [0.0f32; 4];
        let mut eb = [0.0f32; 4];
        let mut r = [0.0f32; 4];
        let mut rh = [0.0f32; 4];
        let mut rb = [0.0f32; 4];
        for k in 0..order_count {
            let layer = &layers[k];
            let a = layer[i * 4 + 3] as f32 / 255.0;
            if !(a > 0.0) {
                continue;
            }
            let p = [
                layer[i * 4] as f32 / 255.0 * a,
                layer[i * 4 + 1] as f32 / 255.0 * a,
                layer[i * 4 + 2] as f32 / 255.0 * a,
                a,
            ];
            if is_front[k] {
                for c in 0..4 {
                    f[c] = p[c] + f[c] * (1.0 - a);
                }
                continue;
            }
            if is_back[k] {
                for c in 0..4 {
                    b[c] = p[c] + b[c] * (1.0 - a);
                }
                continue;
            }
            if is_eyebrow[k] {
                for c in 0..4 {
                    eb[c] = p[c] + eb[c] * (1.0 - a);
                }
            }
            for c in 0..4 {
                r[c] = p[c] + r[c] * (1.0 - a);
            }
            if !is_feature[k] {
                for c in 0..4 {
                    rh[c] = p[c] + rh[c] * (1.0 - a);
                }
            }
            if is_backing[k] {
                for c in 0..4 {
                    rb[c] = p[c] + rb[c] * (1.0 - a);
                }
            }
        }
        for c in 0..4 {
            front[i * 4 + c] = f[c];
            back[i * 4 + c] = b[c];
            eyebrow[i * 4 + c] = eb[c];
            rest[i * 4 + c] = r[c];
            rest_head[i * 4 + c] = rh[c];
            rest_backing[i * 4 + c] = rb[c];
        }
        let mut through: f32 = 1.0;
        let mut vf: f32 = 0.0;
        let mut vb: f32 = 0.0;
        let mut veb: f32 = 0.0;
        for k in (0..order_count).rev() {
            let a = layers[k][i * 4 + 3] as f32 / 255.0;
            if !(a > 0.0) {
                continue;
            }
            if is_front[k] {
                vf += through * a;
            }
            if is_back[k] {
                vb += through * a;
            }
            if is_eyebrow[k] {
                veb += through * a;
            }
            through *= 1.0 - a;
        }
        visible_front[i] = vf;
        visible_back[i] = vb;
        visible_eyebrow[i] = veb;
        near_shown[i] = if 1.0 - vf - vb - through > 0.5 { 1.0 } else { 0.0 };
    }

    let mut pulled: [Option<PulledPlanes>; 6] = [None, None, None, None, None, None];
    for (tag_index, tag) in PULLED_TAGS.iter().enumerate() {
        let Some(k_t) = order.iter().position(|&index| part_tags[index] == *tag) else {
            continue;
        };
        let mut visible = alloc_filled(n, 0.0f32);
        let mut behind = alloc_filled(plane_len, 0.0f32);
        let mut also_claims: Option<(usize, Vec<f32>)> = None;
        if *tag == "bottomwear" {
            if let Some(k_top) = order.iter().position(|&index| part_tags[index] == "topwear") {
                let mut row_sums = alloc_filled(height, 0.0f32);
                for y in 0..height {
                    for x in 0..width {
                        row_sums[y] += layers[k_t][(y * width + x) * 4 + 3] as f32;
                    }
                }
                let mut most = 0.0f32;
                for &value in &row_sums {
                    if value > most {
                        most = value;
                    }
                }
                let mut waist_index: Option<usize> = None;
                if most > 0.0 {
                    let threshold = most / 4.0;
                    for y in 0..height {
                        if row_sums[y] > threshold {
                            waist_index = Some(y);
                            break;
                        }
                    }
                }
                if let Some(waist) = waist_index {
                    let fade = (height / 30).max(2) as f32;
                    let mut rows = alloc_filled(height, 0.0f32);
                    for y in 0..height {
                        rows[y] = smoothstep(waist as f32, waist as f32 + fade, y as f32);
                    }
                    also_claims = Some((k_top, rows));
                }
            }
        }
        let (k_also, also_rows): (i64, Vec<f32>) = match also_claims {
            Some((k, rows)) => (k as i64, rows),
            None => (-1, Vec::new()),
        };
        for i in 0..n {
            let row = i / width;
            let also: f32 = if k_also >= 0 { also_rows[row] } else { 0.0 };
            let k_also_usize = k_also as usize;
            let primary = layers[k_t][i * 4 + 3] > 0;
            let secondary = k_also >= 0
                && also > 0.0
                && layers[k_also_usize][i * 4 + 3] > 0;
            if !(primary || secondary) {
                continue;
            }
            let mut through: f32 = 1.0;
            let mut mine: f32 = 0.0;
            for k in (0..order_count).rev() {
                let a = layers[k][i * 4 + 3] as f32 / 255.0;
                if !(a > 0.0) {
                    continue;
                }
                let claim: f32 = if k == k_t {
                    1.0
                } else if k_also >= 0 && k == k_also_usize {
                    also
                } else {
                    0.0
                };
                mine += through * a * claim;
                through *= 1.0 - a;
            }
            let share = mine / smax(1.0 - through, 1e-3);
            visible[i] = smoothstep(0.3, 0.7, share);
        }
        visible = keeping_main_regions(&visible, width, height)?;
        visible = max_filtered(&visible, width, height, PULLED_EDGE)?;
        for i in 0..n {
            if !(visible[i] > 0.0) {
                continue;
            }
            let mut p = [0.0f32; 4];
            for k in 0..k_t {
                if is_front[k] || is_back[k] || is_eyebrow[k] {
                    continue;
                }
                let name = part_tags[order[k]].as_str();
                if HEAD_PARTS.contains(&name) || EXCLUDED_FROM_BACKING.contains(&name) {
                    continue;
                }
                let a = layers[k][i * 4 + 3] as f32 / 255.0;
                if !(a > 0.0) {
                    continue;
                }
                let px = [
                    layers[k][i * 4] as f32 / 255.0 * a,
                    layers[k][i * 4 + 1] as f32 / 255.0 * a,
                    layers[k][i * 4 + 2] as f32 / 255.0 * a,
                    a,
                ];
                for c in 0..4 {
                    p[c] = px[c] + p[c] * (1.0 - a);
                }
            }
            for c in 0..4 {
                behind[i * 4 + c] = p[c];
            }
        }
        pulled[tag_index] = Some(PulledPlanes { visible, behind });
    }

    let leg_indices: Vec<usize> = order
        .iter()
        .enumerate()
        .filter(|(_, &index)| {
            let tag = part_tags[index].as_str();
            tag == "legwear" || tag == "footwear"
        })
        .map(|(k, _)| k)
        .collect();
    let bottom_index = order
        .iter()
        .position(|&index| part_tags[index] == "bottomwear");
    let mut exposed_legs: Option<Vec<f32>> = None;
    if !leg_indices.is_empty() {
        let mut exposed = alloc_filled(n, 0.0f32);
        for i in 0..n {
            let mut product = 1.0f32;
            for &k in &leg_indices {
                product *= 1.0 - layers[k][i * 4 + 3] as f32 / 255.0;
            }
            let leg_a = 1.0 - product;
            if !(leg_a > 0.1) {
                continue;
            }
            let skirt_a = match bottom_index {
                Some(k) => layers[k][i * 4 + 3] as f32 / 255.0,
                None => 0.0,
            };
            exposed[i] = if skirt_a > 0.7 { 0.0 } else { leg_a };
        }
        let radius = (width / 160).max(1);
        exposed_legs = Some(box_blur(&exposed, width, height, 1, radius)?);
    }

    let reach = (height / 28).max(2);
    let dilated_near = dilated(&near_shown, width, height, reach)?;
    near_shown = box_blur(&dilated_near, width, height, 1, (reach / 2).max(1))?;

    let grid_width = (width + GRID_STEP - 1) / GRID_STEP;
    let grid_height = (height + GRID_STEP - 1) / GRID_STEP;
    let gn = limits::checked_mul(grid_width, grid_height)?;
    let mut depth_planes: Vec<Vec<f32>> = Vec::new();
    limits::reserve_exact(&mut depth_planes, order_count)?;
    for &index in &order {
        let tag = part_tags[index].as_str();
        let depth_index = depth.tags.iter().position(|name| name == tag);
        let plane = match (depth_index, depth.frame.as_ref(), depth.planes) {
            (Some(index), Some(frame), Some(planes)) => {
                let fw = frame.fitted_width;
                let fh = frame.fitted_height;
                let fitted_len = limits::checked_mul(fw, fh)?;
                let mut fitted = alloc_filled(fitted_len, 0.0f32);
                let src = planes[index];
                for y in 0..fh {
                    for x in 0..fw {
                        let sy = frame.offset_y as usize + y;
                        let sx = frame.offset_x as usize + x;
                        fitted[y * fw + x] = src[sy * frame.width + sx];
                    }
                }
                resampler::resample(fitted, 1, fw, fh, grid_width, grid_height, Filter::Bilinear, false)?
            }
            (Some(index), _, _) => alloc_filled(gn, depth.means[index]),
            (None, _, _) => alloc_filled(gn, UNKNOWN_DEPTH),
        };
        depth_planes.push(plane);
    }
    let mut weights = Vec::new();
    limits::reserve_exact(&mut weights, order_count)?;
    for &index in &order {
        weights.push(motion_weight(part_tags[index].as_str()));
    }
    let mut fs = alloc_filled(gn, [0.0f32; 3]);
    let mut bs = alloc_filled(gn, [0.0f32; 3]);
    let mut ebs = alloc_filled(gn, [0.0f32; 3]);
    let mut rs = alloc_filled(gn, [0.0f32; 3]);
    for gy in 0..grid_height {
        for gx in 0..grid_width {
            let x = float_to_int_trunc(
                (gx as f32 + 0.5) * width as f32 / grid_width as f32,
            )?
            .min(width as i64 - 1);
            let y = float_to_int_trunc(
                (gy as f32 + 0.5) * height as f32 / grid_height as f32,
            )?
            .min(height as i64 - 1);
            let i = y as usize * width + x as usize;
            let g = gy * grid_width + gx;
            let mut tf = 1.0f32;
            let mut tb = 1.0f32;
            let mut teb = 1.0f32;
            let mut tr = 1.0f32;
            for k in (0..order_count).rev() {
                let a = layers[k][i * 4 + 3] as f32 / 255.0;
                if !(a > 0.0) {
                    continue;
                }
                let z = depth_planes[k][g];
                if is_front[k] {
                    let w = tf * a;
                    tf *= 1.0 - a;
                    fs[g][0] += w * z;
                    fs[g][1] += w * weights[k];
                    fs[g][2] += w;
                } else if is_back[k] {
                    let w = tb * a;
                    tb *= 1.0 - a;
                    bs[g][0] += w * z;
                    bs[g][1] += w * weights[k];
                    bs[g][2] += w;
                } else {
                    if is_eyebrow[k] {
                        let w = teb * a;
                        teb *= 1.0 - a;
                        ebs[g][0] += w * z;
                        ebs[g][1] += w * weights[k];
                        ebs[g][2] += w;
                    }
                    let w = tr * a;
                    tr *= 1.0 - a;
                    rs[g][0] += w * z;
                    rs[g][1] += w * weights[k];
                    rs[g][2] += w;
                }
            }
        }
    }
    let stats = [fs, bs, ebs, rs];
    let mut fallback = [(UNKNOWN_DEPTH, UNKNOWN_WEIGHT); 4];
    for group in 0..4 {
        let mut sum = [0.0f32; 3];
        for value in &stats[group] {
            sum[0] += value[0];
            sum[1] += value[1];
            sum[2] += value[2];
        }
        fallback[group] = if sum[2] > 0.0 {
            (sum[0] / sum[2], sum[1] / sum[2])
        } else {
            (UNKNOWN_DEPTH, UNKNOWN_WEIGHT)
        };
    }

    Ok(CanvasPlanes {
        width,
        height,
        mapping: *mapping,
        front,
        back,
        eyebrow,
        rest,
        rest_head,
        rest_backing,
        visible_front,
        visible_back,
        visible_eyebrow,
        near_shown,
        pulled,
        exposed_legs,
        grid_width,
        grid_height,
        stats,
        fallback,
    })
}

pub fn pulled_tag_index(tag: &str) -> Option<usize> {
    PULLED_TAGS.iter().position(|candidate| *candidate == tag)
}

pub fn pulled_tag_mask(tags: &[String]) -> Result<u8, ParallaxError> {
    let mut mask = 0u8;
    for tag in tags {
        let index = pulled_tag_index(tag).ok_or(ParallaxError::InvalidArgument)?;
        mask |= 1 << index;
    }
    Ok(mask)
}

/// Checks a list of float ranges (interleaved lower/upper pairs) as used by
/// `limitingPulledVisibility`.
pub fn parse_ranges(values: &[f32]) -> Result<Vec<(f32, f32)>, ParallaxError> {
    if values.len() % 2 != 0 {
        return Err(ParallaxError::InvalidArgument);
    }
    let mut ranges = Vec::new();
    limits::reserve_exact(&mut ranges, values.len() / 2)?;
    for pair in values.chunks_exact(2) {
        if pair[0].is_nan() || pair[1].is_nan() || !(pair[0] <= pair[1]) {
            return Err(ParallaxError::InvalidArgument);
        }
        ranges.push((pair[0], pair[1]));
    }
    Ok(ranges)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex_bits(values: &[f32]) -> String {
        values.iter().map(|v| format!("{:x}", v.to_bits())).collect::<Vec<_>>().join(",")
    }

    fn fnv(bytes: &[u8]) -> u64 {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for &byte in bytes {
            hash = (hash ^ byte as u64).wrapping_mul(0x100000001b3);
        }
        hash
    }

    #[test]
    fn box_blur_matches_swift_goldens_for_one_and_four_channels() {
        let plane: Vec<f32> = (0..35).map(|i| ((i * 13 + 5) % 29) as f32 / 29.0).collect();
        let blurred = box_blur(&plane, 7, 5, 1, 2).unwrap();
        assert_eq!(
            hex_bits(&blurred),
            "3ed9bf44,3ef72c23,3ef276e3,3f059740,3edfa1d8,3efd0eb8,3ee1980a,3ed2640c,3efa7b96,3ef3a433,3f062de8,3ef1e03a,3f05846a,3ee875b4,3edc19e5,3ef0fe3d,3eedfde3,3f035ac0,3ef6775b,3f03f8f0,3efab417,3eee5846,3f008d3e,3eed764c,3f0316f4,3eebb254,3ef1a7b9,3ed9bf45,3ef535f2,3f0234f8,3ef72c26,3f07f1e1,3f033ca0,3f052640,3efd0eb8"
        );
        let plane4: Vec<f32> = (0..(7 * 5 * 4)).map(|i| ((i * 13 + 5) % 29) as f32 / 29.0).collect();
        let blurred4 = box_blur(&plane4, 7, 5, 4, 2).unwrap();
        let swift4 = "3f0469ef,3f056507,3f066020,3ed5d2e2,3efe875b,3ee40bc6,3ef43ada,3ed9bf43,3f02a5f5,3efbe166,3ef276e0,3ee90c5c,3f00e1fd,3ef85976,3eeeeef0,3ee5846a,3efe3c08,3ef4d183,3eeb66fe,3ee1fc78,3eeb66fe,3efb9613,3ee11a7c,3ef14990,3eef5360,3f151690,3ef33fc3,3ef535f2,3f0b08d4,3efb9612,3f05e293,3ef14990,3f008d3e,3ee69ee6,3eec234f,3ef1a7b8,3ef8f01b,3ef80e1f,3ef72c22,3ef64a27,3ef5682b,3ef4862f,3ef3a432,3ef2c234,3ef1e039,3ef0fe3c,3ef01c40,3eef3a44,3ee34f73,3ee8d3de,3eee5847,3ef3dcb0,3eee5848,3efe875c,3f075b38,3ef43ad9,3f091f31,3f0469ef,3eff6958,3ef5fed3,3f03f8f0,3eed764a,3eec944d,3eebb250,3f008797,3ef0d10a,3ef50dc5,3ef94a82,3efd873d,3eed4918,3ef185d3,3ef5c28f,3ef9ff4b,3ee9c127,3eedfde2,3ef23a9f,3ee3c072,3ee2de77,3ee1fc78,3efab415,3ee1fc7a,3efab417,3ef14990,3f050097,3f02f14a,3f0b08d4,3efb9612,3f05e294,3efb9612,3f008d3e,3ee69ee4,3eec234e,3ef9d218,3ef8f01c,3ef80e1f,3ef72c24,3ef64a26,3ef5682b,3ef4862e,3ef3a430,3ef2c234,3ef1e039,3ef0fe3c,3ef01c41,3eddcb0a,3ee34f75,3ee8d3dc,3eee5847,3ede2934,3eee5848,3efe875a,3f075b38,3f0273be,3f036ed6,3f0469ef,3f056508,3f0469ef,3eee5848,3efe875a,3ee40bc3,3ef5fed3,3eec944e,3f02a5f5,3efbe167,3ef276e0,3ee90c5e,3f00e1fd,3ef85973,3eeeeeee,3ee5846b,3efe3c07,3ef4d184,3ecb08d6,3edb37eb,3eeb66fc,3efb9613,3eb28372,3eed5d30,3eef535e,3f15168f";
        assert_eq!(hex_bits(&blurred4), swift4);
    }

    fn boundary_layers(alpha: u8) -> (Vec<u8>, Vec<u8>) {
        let w = 8;
        let h = 8;
        let mut back = vec![0u8; w * h * 4];
        let mut front = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                back[i + 3] = 255;
                if x < 4 {
                    back[i] = 255;
                } else {
                    back[i + 1] = 255;
                    front[i + 2] = 255;
                    front[i + 3] = alpha;
                }
            }
        }
        (back, front)
    }

    /// Dedicated check of the 0.95 hidden-area skip boundary that the
    /// infer_compare mutation missed: 12/255 leaves 0.95294 (> 0.95, skip),
    /// 13/255 leaves 0.94902 (< 0.95, hidden colours spread from shown).
    #[test]
    fn hidden_colours_boundary_095_both_sides_match_swift() {
        let w = 8;
        let h = 8;
        // Above the threshold: the hidden pass is skipped, colours unchanged.
        let (back_above, front_above) = boundary_layers(12);
        let above = hidden_colours_from_shown(&[&back_above, &front_above], w, h).unwrap();
        assert_eq!(above[0], back_above);
        assert_eq!(fnv(&above[0]), 0x3905dfd67faaa3e5);
        assert_eq!(fnv(&above[1]), 0xfaaedd187a20b7a5);
        // Below the threshold: the hidden pass runs and spreads red/green.
        let (back_below, front_below) = boundary_layers(13);
        let below = hidden_colours_from_shown(&[&back_below, &front_below], w, h).unwrap();
        assert_eq!(fnv(&below[0]), 0xaf88c78de4e44d55);
        assert_eq!(fnv(&below[1]), 0xf306e0d24cdcf6a5);
        // The first hidden pixel of the top row changes from green to mostly
        // red: Swift's 14d2755 output at (x=4,y=0) is (5, 250, 0, 255).
        let i = 4 * 4;
        assert_eq!(&below[0][i..i + 4], &[5, 250, 0, 255]);
        // Shown pixels keep their colour and the front layer is untouched.
        assert_eq!(below[0][0], 255);
        assert_eq!(below[1], front_below);
    }

    #[test]
    fn hidden_colours_hidden_pass_does_not_touch_shown_pixels_or_front_layer() {
        let w = 8;
        let h = 8;
        let mut back = vec![0u8; w * h * 4];
        let mut front = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                back[i + 3] = 255;
                if x < 4 {
                    back[i] = 255;
                } else {
                    back[i + 1] = 255;
                    front[i + 2] = 255;
                }
                front[i + 3] = if x < 4 { 0 } else { 255 };
            }
        }
        let result = hidden_colours_from_shown(&[&back, &front], w, h).unwrap();
        assert_eq!(result[1], front);
        let hidden = (2 * w + 6) * 4;
        assert!(result[0][hidden] > 200 && result[0][hidden + 1] < 50);
        assert_eq!(result[0][(2 * w + 1) * 4], 255);
    }

    #[test]
    fn supporting_filters_match_swift_oracles() {
        // keepingMainRegions drops a small island far from the large regions
        // and keeps a jewel attached close by.
        let w = 32;
        let h = 16;
        let mut plane = vec![0.0f32; w * h];
        for y in 2..8 {
            for x in 2..8 {
                plane[y * w + x] = 1.0;
            }
        }
        plane[2 * w + 31] = 1.0; // far speck (reach is 1)
        plane[3 * w + 8] = 1.0; // near jewel (gap 1)
        let kept = keeping_main_regions(&plane, w, h).unwrap();
        assert_eq!(kept[2 * w + 31], 0.0);
        assert_eq!(kept[3 * w + 8], 1.0);
        assert_eq!(kept[4 * w + 4], 1.0);

        // maxFiltered is a rows-then-columns square maximum.
        let values: Vec<f32> = (0..35).map(|i| ((i * 7 + 3) % 17) as f32 / 17.0).collect();
        let filtered = max_filtered(&values, 7, 5, 1).unwrap();
        for y in 0usize..5 {
            for x in 0usize..7 {
                let mut expected = 0.0f32;
                for yy in y.saturating_sub(1)..=(y + 1).min(4) {
                    for xx in x.saturating_sub(1)..=(x + 1).min(6) {
                        expected = expected.max(values[yy * 7 + xx]);
                    }
                }
                assert_eq!(filtered[y * 7 + x].to_bits(), expected.to_bits());
            }
        }

        // dilated is a square Chebyshev radius around set pixels.
        let mut dots = vec![0.0f32; 81];
        dots[4 * 9 + 4] = 1.0;
        let grown = dilated(&dots, 9, 9, 2).unwrap();
        assert_eq!(grown[4 * 9 + 4], 1.0);
        assert_eq!(grown[2 * 9 + 6], 1.0);
        assert_eq!(grown[1 * 9 + 4], 0.0);
    }

    #[test]
    fn limits_reject_bad_shapes_and_nonfinite_depth_without_panics() {
        let width = 4;
        let height = 4;
        let mapping = PartMapping {
            source_width: 4,
            source_height: 4,
            crop_x: 0,
            crop_y: 0,
            pad_x: 0,
            pad_y: 0,
            padded_width: 4,
            padded_height: 4,
            canvas_width: 4,
            canvas_height: 4,
        };
        let tags = vec!["face".to_string(), "front hair".to_string()];
        let layer = vec![0u8; width * height * 4];
        let layers = [layer.as_slice(), layer.as_slice()];
        let order = vec!["face".to_string(), "front hair".to_string()];
        let means = [0.5f32, 0.2f32];
        let depth = DepthSource { tags: &tags, means: &means, frame: None, planes: None };
        let canvas = build_canvas(width, height, &mapping, &tags, &layers, &order, &depth).unwrap();
        // Rest group layer is nil.
        let source = BitmapView::new(&layer, width, height).unwrap();
        assert!(canvas.layer(Group::Rest, &source).unwrap().is_none());

        // Wrong layer length and zero mapping are rejected.
        let short = vec![0u8; 4];
        assert_eq!(
            build_canvas(width, height, &mapping, &tags, &[short.as_slice(), layer.as_slice()], &order, &depth).err(),
            Some(ParallaxError::InvalidArgument)
        );
        let mut bad_mapping = mapping;
        bad_mapping.padded_width = 0;
        assert_eq!(
            build_canvas(width, height, &bad_mapping, &tags, &layers, &order, &depth).err(),
            Some(ParallaxError::InvalidArgument)
        );
        // NaN depth mean or plane is rejected (causing Swift fallback).
        let nan_means = [f32::NAN, 0.2];
        let bad_depth = DepthSource { tags: &tags, means: &nan_means, frame: None, planes: None };
        assert_eq!(
            build_canvas(width, height, &mapping, &tags, &layers, &order, &bad_depth).err(),
            Some(ParallaxError::InvalidArgument)
        );
        let frame = DepthFrame {
            width: 4,
            height: 4,
            offset_x: 0,
            offset_y: 0,
            fitted_width: 4,
            fitted_height: 4,
            canvas_width: 4,
            canvas_height: 4,
        };
        let mut bad_planes = [0.0f32; 16];
        bad_planes[3] = f32::NAN;
        let planes = [&bad_planes[..], &bad_planes[..]];
        let bad_depth = DepthSource {
            tags: &tags,
            means: &means,
            frame: Some(frame),
            planes: Some(&planes),
        };
        assert_eq!(
            build_canvas(width, height, &mapping, &tags, &layers, &order, &bad_depth).err(),
            Some(ParallaxError::InvalidArgument)
        );
        // Non-finite points are rejected by batched depth and leg cover
        // without touching earlier caller outputs.
        let mut z = [7.0f32; 2];
        let mut weight = [8.0f32; 2];
        assert_eq!(
            canvas.depth_batch(Group::Front, &[1.0, 1.0, 0.0, f32::NAN], 1.0, &mut z, &mut weight),
            Err(ParallaxError::InvalidArgument)
        );
        assert_eq!(z, [7.0, 7.0]);
        assert_eq!(weight, [8.0, 8.0]);
        assert_eq!(canvas.exposed_leg_cover_batch(&[f32::NAN, 0.0]), Err(ParallaxError::InvalidArgument));
        // Limits: point arrays are bounded by the shared image/value limits.
        assert_eq!(limits::check_model_values((1 << 28) + 1), Err(LimitError::InvalidArgument));
    }

    #[test]
    fn pulled_order_is_deterministic() {
        assert_eq!(
            PULLED_TAGS,
            ["bottomwear", "handwear", "neckwear", "wings", "tail", "objects"]
        );
        let mask = pulled_tag_mask(&["objects".into(), "bottomwear".into(), "wings".into()]).unwrap();
        assert_eq!(mask, (1 << 0) | (1 << 3) | (1 << 5));
        assert_eq!(pulled_tag_mask(&["unknown".into()]), Err(ParallaxError::InvalidArgument));
        assert_eq!(
            parse_ranges(&[0.0, 1.0, -f32::INFINITY, 0.5]).unwrap(),
            vec![(0.0, 1.0), (-f32::INFINITY, 0.5)]
        );
        assert!(parse_ranges(&[f32::NAN, 1.0]).is_err());
        assert!(parse_ranges(&[2.0, 1.0]).is_err());
    }
}
